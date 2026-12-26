// SPDX-License-Identifier: MIT
// Copyright 2012-15 Advanced Micro Devices, Inc.
// Copyright 2016-2020 Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! The display across a reset of the whole chip, which leaves nothing of what
//! the firmware set up. The registers of the first pipe that no mode changes
//! are read while it runs ([`Kept::read`]) and written back after the reset
//! ([`Kept::put_back`]), once the display is powered and its clocks are on
//! ([`power_on`], [`set_clocks_up`]: `dcn30_init_hw`, `dcn20_enable_plane`).
//!
//! They are those that the reference's register lists have for each part of
//! the pipe (`dcn30_hubp.h`, `dcn30_dpp.h`, `dcn30_mpc.h`, `dcn30_opp.h`,
//! `dcn30_optc.h`, `dcn30_hubbub.h`), without the ones that report, that
//! interrupt, that a mode or a frame sets anyway, and the colour tables: those
//! are not used, and the reset turns them off.

use alloc::vec::Vec;

use super::fresh;
use crate::regs::Window;

/// Registers in a row, by the first one's byte address and how many.
const RUNS: &[(usize, usize)] = &[
    // The pixel pipes' clock ratio.
    (0x5d8, 1),
    (0x564, 1),
    // The hub: where memory is, how much it asks for, its watermarks.
    (0xe54c, 6),
    (0xe714, 2),
    (0xe720, 21),
    (0xe7fc, 8),
    // The plane: its format, the part shown, requests, deadlines, fetch times.
    (0xea94, 3),
    (0xeaa4, 10),
    (0xead8, 2),
    (0xeb1c, 3),
    (0xeb68, 1),
    (0xeb70, 1),
    (0xeba4, 11),
    (0xebd4, 2),
    (0xec0c, 28),
    (0xec8c, 6),
    (0xecb0, 1),
    // The pixel pipe: conversion, scaler, colours.
    (0x1_063c, 13),
    (0x1_0674, 18),
    (0x1_06ec, 4),
    (0x1_0700, 9),
    (0x1_0730, 10),
    (0x1_075c, 1),
    (0x1_0768, 1),
    (0x1_0780, 29),
    (0x1_0a44, 2),
    (0x1_0a54, 1),
    (0x1_0b38, 1),
    // The blender and its output.
    (0x2_4000, 13),
    (0x2_4528, 14),
    (0x2_5600, 4),
    (0x2_5660, 14),
    // The output's format, its test pattern, its buffer.
    (0x1_33fc, 7),
    (0x1_341c, 1),
    (0x1_3424, 1),
    (0x1_3450, 7),
    (0x1_3510, 3),
    (0x1_3e30, 3),
    (0x1_3e40, 1),
    // The timing generator.
    (0x1_3fa8, 8),
    (0x1_3fc8, 2),
    (0x1_3fd8, 3),
    (0x1_4078, 2),
    (0x1_411c, 3),
    (0x1_413c, 4),
    (0x1_4150, 1),
];

/// Registers of which some bits report, start something or acknowledge: the
/// byte address, the bits that are kept, and those set whatever they were.
const PARTS: &[(usize, u32, u32)] = &[
    // `OTG0_PIXEL_RATE_CNTL`: not the pixels added or dropped, nor errors.
    (0x500, 0x833, 0),
    // `DCHUBBUB_GLOBAL_TIMER_CNTL`: the divider and that it counts.
    (0xe77c, 0x100f, 0),
    // `HUBP0_DCHUBP_CNTL`: blank until a mode is shown.
    (0xeacc, 0x0300_f3f4, 1),
    // `HUBPREQ0_DCSURF_FLIP_CONTROL`: neither locked nor pending.
    (0xeb6c, 0x3ff7_30f2, 0),
    // `OTG0_OTG_CONTROL`, `VTG0_CONTROL`: off.
    (0x1_4004, 0x0010_7300, 0),
    (0xe7a0, 0x7fff_ffff, 0),
    // `OTG0_OTG_DOUBLE_BUFFER_CONTROL`.
    (0x1_406c, 0x0300_0100, 0),
    // `OTG0_OTG_STATIC_SCREEN_CONTROL`: without its interrupt.
    (0x1_4108, 0xc0ff_ffff, 0),
];

/// `HPD0_DC_HPD_CONTROL`, and from one plug line to the next: whether the line
/// is sensed, and for how long it has to hold.
const PLUG: usize = 0x1_4f58;
const PLUG_LINES: usize = 6;
const PLUG_KEPT: u32 = 0x13ff_1fff;
/// Sensed (`dcn10_link_encoder_enable_hpd`), and to hold as long as the
/// firmware has it.
const PLUG_SENSED: u32 = 0x10fa_09c4;

/// Every register that is kept, with the bits kept and those set.
fn all() -> impl Iterator<Item = (usize, u32, u32)> {
    let runs = RUNS
        .iter()
        .flat_map(|(first, count)| (0..*count).map(move |n| (first + 4 * n, u32::MAX, 0)));
    let plugs = (0..PLUG_LINES).map(|n| {
        let at = PLUG + n * crate::rdna2::hpd::LINE_STRIDE;
        (at, PLUG_KEPT, 0)
    });
    runs.chain(PARTS.iter().copied()).chain(plugs)
}

/// The value of a register that [`super::fresh`] knows.
fn fresh_value<W: Window + ?Sized>(w: &W, at: usize) -> Option<u32> {
    if let Some((_, hub)) = fresh::MEMORY.iter().find(|(ours, _)| *ours == at) {
        return Some(w.read32(*hub));
    }
    fresh::VALUES.iter().find_map(|(first, values)| {
        let n = at.checked_sub(*first)? / 4;
        values.get(n).copied()
    })
}

/// What the registers were.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept(Vec<u32>);

impl Kept {
    /// Reads them, while the pipe is as it is to be again.
    pub fn read<W: Window + ?Sized>(w: &W) -> Self {
        Self(all().map(|(at, ..)| w.read32(at)).collect())
    }

    /// What they are to be where the firmware set no pipe up
    /// ([`super::fresh`]), with the display powered, its clocks on, and the
    /// memory hub set up.
    pub fn fresh<W: Window + ?Sized>(w: &W) -> Self {
        let mut kept = Self::read(w);
        for ((at, ..), value) in all().zip(&mut kept.0) {
            if let Some(known) = fresh_value(w, at) {
                *value = known;
            }
            if (0..PLUG_LINES).any(|n| at == PLUG + n * crate::rdna2::hpd::LINE_STRIDE) {
                *value = PLUG_SENSED;
            }
        }
        kept
    }

    /// Writes them back. The pipe is stopped, its plane blank. `differs` is
    /// told of each that did not take its value: where, what was written and
    /// what is there. How many there are.
    pub fn put_back<W: Window + ?Sized>(
        &self,
        w: &W,
        differs: &mut dyn FnMut(usize, u32, u32),
    ) -> usize {
        let values = || {
            all()
                .zip(&self.0)
                .map(|((at, kept, set), was)| (at, kept | set, was & kept | set))
        };
        for (at, _, value) in values() {
            w.write32(at, value);
        }
        for (at, mask, value) in values() {
            let now = w.read32(at);
            if now & mask != value {
                differs(at, value, now);
            }
        }
        self.0.len()
    }
}

fn change<W: Window + ?Sized>(w: &W, at: usize, mask: u32, value: u32) {
    w.write32(at, w.read32(at) & !mask | value);
}

/// Gives the first pipe's plane and pixel pipe their power, and has the
/// display's own clocks run as the reference does. After the display
/// microcontroller was told [`crate::rdna2::dmcub::initialise_pipes`]. Whether both
/// say that they have it.
pub fn power_on<W: Window + ?Sized>(w: &W, pause_us: &dyn Fn(u32)) -> bool {
    /// `DC_IP_REQUEST_CNTL`: power may be changed.
    const REQUEST: usize = 0xd5c8;
    /// `DOMAIN0_PG_CONFIG` and `DOMAIN1_PG_CONFIG`: bit 0 forces the power on,
    /// bit 8 takes it away; what it is, is in the next register's top bits.
    const DOMAINS: [usize; 2] = [0xd500, 0xd508];
    const OFF: u32 = 1 << 8;
    /// `D1VGA_CONTROL` to `D6VGA_CONTROL`.
    const VGA: [usize; 6] = [0x330, 0x338, 0x3e0, 0x3e4, 0x3e8, 0x3ec];
    // `MICROSECOND_TIME_BASE_DIV`, `MILLISECOND_TIME_BASE_DIV` for a
    // reference of 100 MHz, `DISPCLK_FREQ_CHANGE_CNTL`.
    for (at, value) in [(0x4ec, 0x12_0264), (0x4c0, 0x1_86a0), (0x4c4, 0x0e01_003c)] {
        w.write32(at, value);
    }
    for at in VGA {
        w.write32(at, 0);
    }
    let allowed = w.read32(REQUEST);
    w.write32(REQUEST, 1);
    let powered = DOMAINS.map(|domain| {
        change(w, domain, OFF, 0);
        (0..1000).any(|_| {
            w.read32(domain + 4) >> 30 == 0 || {
                pause_us(1);
                false
            }
        })
    });
    w.write32(REQUEST, allowed & 1);
    // `DIO_MEM_PWR_CTRL`: the encoders' memories; `DCCG_GATE_DISABLE_CNTL`
    // and its second: clocks rest when they are not used.
    for at in [0x1_4e78, 0x4d0, 0x4f0] {
        w.write32(at, 0);
    }
    powered == [true; 2]
}

/// Has the clocks of the pipe's parts run, without which their registers take
/// nothing.
pub fn set_clocks_up<W: Window + ?Sized>(w: &W, pause_us: &dyn Fn(u32)) {
    for (at, on) in [
        // `HUBP0_HUBP_CLK_CNTL`, `DPP_TOP0_DPP_CONTROL`.
        (0xead0, 1),
        (0x1_0614, 1 << 4),
        // `OPP_PIPE0_OPP_PIPE_CONTROL`, `ODM0_OPTC_INPUT_CLOCK_CONTROL`,
        // `OTG0_OTG_CLOCK_CONTROL`.
        (0x1_3530, 1),
        (0x1_3e3c, 3),
        (0x1_4118, 3),
    ] {
        change(w, at, on, on);
    }
    pause_us(10);
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::RefCell;
    use std::collections::{BTreeMap, BTreeSet};

    #[derive(Default)]
    struct Chip {
        registers: RefCell<BTreeMap<usize, u32>>,
        /// It takes no write.
        stuck: Option<usize>,
    }

    impl Window for Chip {
        fn read32(&self, at: usize) -> u32 {
            self.registers.borrow().get(&at).copied().unwrap_or(0)
        }
        fn write32(&self, at: usize, value: u32) {
            if self.stuck != Some(at) {
                self.registers.borrow_mut().insert(at, value);
            }
        }
    }

    fn running() -> Chip {
        let chip = Chip::default();
        for (n, (at, ..)) in all().enumerate() {
            chip.write32(at, 0xffff_0000 | u32::try_from(n).unwrap());
        }
        chip
    }

    #[test]
    fn no_register_is_kept_twice() {
        let mut seen = BTreeSet::new();
        for (at, ..) in all() {
            assert!(at.is_multiple_of(4) && at < super::super::WINDOW_BYTES);
            assert!(seen.insert(at), "{at:#x}");
        }
        // Not the surface's address: a frame sets it.
        assert!(!seen.contains(&crate::rdna2::flip::SURFACE_ADDRESS));
    }

    #[test]
    fn a_pipe_that_was_reset_is_as_it_was_and_off() {
        let before = running();
        before.write32(0x1_4004, 0x0001_1301);
        before.write32(0xe7a0, 0x8000_1234);
        before.write32(0xeacc, 0x7010_0002);
        let kept = Kept::read(&before);
        let after = Chip::default();
        let mut wrong = 0;
        assert_eq!(
            kept.put_back(&after, &mut |_, _, _| wrong += 1),
            all().count()
        );
        assert_eq!(wrong, 0);
        assert_eq!(after.read32(0x2_4000), before.read32(0x2_4000));
        assert_eq!(after.read32(0xec74), before.read32(0xec74));
        // The generators are off, the plane blank, and nothing is cleared.
        assert_eq!(after.read32(0x1_4004), 0x1300);
        assert_eq!(after.read32(0xe7a0), 0x1234);
        assert_eq!(after.read32(0xeacc), 1);
    }

    /// The registers as a firmware with a monitor left them.
    fn captured() -> BTreeMap<usize, u32> {
        let hex = |s: &str| u32::from_str_radix(s.trim_start_matches("0x"), 16).ok();
        include_str!("../../../../../../tests/corpus/z690a/abyssbsd/navi22-as-found.txt")
            .lines()
            .filter_map(|line| {
                let (at, value) = line.split_once(" @")?.1.split_once(" = ")?;
                Some((usize::try_from(hex(at)?).ok()?, hex(value.trim())?))
            })
            .collect()
    }

    #[test]
    fn a_pipe_nobody_set_up_gets_what_the_firmware_sets_with_a_monitor() {
        let captured = captured();
        let chip = Chip::default();
        for (_, hub) in fresh::MEMORY {
            chip.write32(hub, captured[&hub]);
        }
        let kept = Kept::fresh(&chip);
        let mut compared = 0;
        for ((at, mask, set), value) in all().zip(&kept.0) {
            let Some(was) = captured.get(&at) else {
                continue;
            };
            compared += 1;
            let was = match at {
                // The pitch, less one.
                0xeb1c => was - 1,
                _ => was & mask | set,
            };
            assert_eq!(value & mask | set, was, "{at:#x}");
        }
        // And the six plug lines.
        assert_eq!(compared, 92 + 6);
        // The generator is off, and every plug is sensed.
        kept.put_back(&chip, &mut |at, _, _| panic!("{at:#x}"));
        assert_eq!(chip.read32(0x1_4004) & 1, 0);
        assert_eq!(chip.read32(PLUG), PLUG_SENSED);
    }

    #[test]
    fn what_is_known_of_a_fresh_pipe_is_kept_and_the_rest_left_alone() {
        let kept: BTreeSet<usize> = all().map(|(at, ..)| at).collect();
        let mut seen = BTreeSet::new();
        for (first, values) in fresh::VALUES {
            for n in 0..values.len() {
                assert!(kept.contains(&(first + 4 * n)), "{first:#x} + {n}");
                assert!(seen.insert(first + 4 * n), "{first:#x} + {n}");
            }
        }
        // `HUBPREQ0_DCSURF_FLIP_CONTROL2`: nothing tells of it.
        let chip = Chip::default();
        chip.write32(0xeb70, 0x1234);
        Kept::fresh(&chip).put_back(&chip, &mut |_, _, _| {});
        assert_eq!(chip.read32(0xeb70), 0x1234);
    }

    #[test]
    fn a_register_that_takes_nothing_is_told_of() {
        let kept = Kept::read(&running());
        let after = Chip {
            stuck: Some(0x2_4000),
            ..Chip::default()
        };
        let mut told = Vec::new();
        kept.put_back(&after, &mut |at, _, now| told.push((at, now)));
        assert_eq!(told, [(0x2_4000, 0)]);
    }

    #[test]
    fn the_first_pipe_has_its_power() {
        let chip = Chip::default();
        chip.write32(0xd500, 0x101);
        chip.write32(0xd508, 0x100);
        assert!(power_on(&chip, &|_| {}));
        assert_eq!((chip.read32(0xd500), chip.read32(0xd508)), (1, 0));
        assert_eq!(chip.read32(0xd5c8), 0);
        // One that stays off.
        chip.write32(0xd50c, 2 << 30);
        assert!(!power_on(&chip, &|_| {}));
    }
}
