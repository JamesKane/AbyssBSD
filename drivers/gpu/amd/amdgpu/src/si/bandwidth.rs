// SPDX-License-Identifier: MIT
// Copyright 2015 Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! A display controller's share of video memory for the mode it runs
//! (`dce_v6_0_bandwidth_update`): how long it can wait for a line at the
//! memory's high and low clocks, and from how full a buffer on its reads go
//! before the engines'.
//!
//! One controller is on, unscaled, with 32-bit pixels. The line buffer it
//! shares with its neighbour is split in halves: the firmware leaves it so,
//! and so does the reference, whose test for a neighbour that is off never
//! holds.

use kms_check::Mode;

use super::survey::DISPLAY_OFFSETS;
use crate::regs::Window;

/// Dword indices: `MC_SHARED_CHMAP`, those of the first controller, and of
/// the first pipe's buffers, whose next are eight on.
mod reg {
    pub(super) const CHANNELS: u32 = 0x801;
    /// `DC_LB_MEMORY_SPLIT`.
    pub(super) const LINE_SPLIT: u32 = 0x1ac3;
    pub(super) const PRIORITY_A: u32 = 0x1ac6;
    pub(super) const PRIORITY_B: u32 = 0x1ac7;
    pub(super) const WATERMARK_SELECT: u32 = 0x1b32;
    pub(super) const WATERMARK: u32 = 0x1b33;
    pub(super) const BUFFERS: u32 = 0x328;
}

/// Pixels in half a line buffer.
const LINE_BUFFER: u32 = 4096 * 2;
const PIXEL_BYTES: u32 = 4;
/// Every other device's requests go first for so long, in nanoseconds.
const MEMORY_LATENCY_NS: u32 = 2_000;
/// The displays that are on.
const HEADS: u32 = 1;

const PRIORITY_ALWAYS: u32 = 1 << 20;
const PRIORITY_MARK: u32 = 0x7fff;
const SELECT_MASK: u32 = 3 << 16;
const SELECT_HIGH: u32 = 1 << 16;
const SELECT_LOW: u32 = 2 << 16;
const BUFFERS_GIVEN: u32 = 1 << 4;

/// A level's clocks, in kHz.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clocks {
    pub engine: u32,
    pub memory: u32,
}

/// What a mode asks, in the units of the reference: kHz and nanoseconds.
struct Need {
    pixel_khz: u32,
    width: u32,
    active_ns: u32,
    line_ns: u32,
}

/// What is written for a mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Share {
    line_ns: u32,
    /// How long the controller must bear to wait, at the high clocks and the
    /// low ones.
    wait_ns: [u32; 2],
    /// The priority registers for the same.
    priority: [u32; 2],
}

impl Need {
    fn of(mode: &Mode) -> Self {
        let khz = mode.clock_khz.max(1);
        let ns = |pixels: u16| {
            let ns = u64::from(pixels) * 1_000_000 / u64::from(khz);
            u32::try_from(ns).unwrap_or(u32::MAX).clamp(1, 0xffff)
        };
        Self {
            pixel_khz: khz,
            width: mode.hdisplay.into(),
            active_ns: ns(mode.hdisplay),
            line_ns: ns(mode.htotal),
        }
    }

    /// In megabytes a second, as those below: over a line.
    fn average(&self) -> u32 {
        self.width * PIXEL_BYTES * 1_000 / self.line_ns
    }

    /// What there is for a while: the least of what memory gives, what the
    /// way back carries, and what the display asks for.
    fn available(&self, at: Clocks, channels: u32) -> u32 {
        let memory = channels * 4 * (at.memory / 1_000) * 7 / 10;
        let back = 32 * (at.engine / 1_000) * 8 / 10;
        let asked = 32 * (self.pixel_khz / 1_000) * 8 / 10;
        memory.min(back).min(asked).max(1)
    }

    /// How long the display may have to wait for what it asks for.
    fn wait_ns(&self, at: Clocks, channels: u32) -> u32 {
        /// Two lines of the picture for each on the screen.
        const LINES: u32 = 2;
        let available = self.available(at, channels);
        let chunk = 512 * 8 * 1_000 / available;
        let pointer = 128 * 4 * 1_000 / available;
        let others = (HEADS + 1) * chunk + HEADS * pointer;
        let latency = MEMORY_LATENCY_NS + others + 40_000_000 / self.pixel_khz;
        // What fills the line buffer.
        let fill = (available / HEADS)
            .min(self.pixel_khz.saturating_mul(PIXEL_BYTES) / 1_000)
            .max(1);
        let filled = LINES * self.width * PIXEL_BYTES * 1_000 / fill;
        latency + filled.saturating_sub(self.active_ns)
    }

    /// Whether the display can wait its turn at these clocks. If not, it
    /// always goes first.
    fn bears(&self, at: Clocks, channels: u32) -> bool {
        // Three tenths of the memory's bandwidth is the least a display gets.
        let its = channels * 4 * (at.memory / 1_000) * 3 / 10;
        let lines = if LINE_BUFFER / self.width.max(1) <= 2 {
            1
        } else {
            2
        };
        let hidden = lines * self.line_ns + (self.line_ns - self.active_ns);
        self.average() <= its / HEADS
            && self.average() <= self.available(at, channels) / HEADS
            && self.wait_ns(at, channels) <= hidden
    }

    /// `dce_v6_0_program_watermarks`, up to the writing.
    fn share(&self, high: Clocks, low: Clocks, channels: u32) -> Share {
        let wait_ns = [high, low].map(|at| self.wait_ns(at, channels).min(0xffff));
        let always = if [high, low].iter().all(|at| self.bears(*at, channels)) {
            0
        } else {
            PRIORITY_ALWAYS
        };
        let priority = wait_ns.map(|ns| {
            // In sixteens of the pixels shown meanwhile.
            let mark = u64::from(ns) * u64::from(self.pixel_khz) / 16_000_000;
            always | u32::try_from(mark).unwrap_or(u32::MAX) & PRIORITY_MARK
        });
        Share {
            line_ns: self.line_ns,
            wait_ns,
            priority,
        }
    }
}

/// `si_get_number_of_dram_channels`.
fn channels(registers: &dyn Window) -> u32 {
    match registers.read32(reg::CHANNELS as usize * 4) >> 12 & 0xf {
        1 => 2,
        2 => 4,
        3 => 8,
        4 => 3,
        5 => 6,
        6 => 10,
        7 => 12,
        8 => 16,
        _ => 1,
    }
}

/// Gives controller `controller`, which is off, what `mode` needs while the
/// GPU's clocks are between `low` and `high`.
pub fn give(
    registers: &dyn Window,
    delay_us: &dyn Fn(u64),
    controller: u8,
    mode: &Mode,
    high: Clocks,
    low: Clocks,
) {
    const BUFFERS: u32 = 2;
    const WAITS: u32 = 1_000;
    let pipe = usize::from(controller) % DISPLAY_OFFSETS.len();
    let offset = DISPLAY_OFFSETS[pipe];
    let put = |r: u32, value| registers.write32(r as usize * 4, value);
    let get = |r: u32| registers.read32(r as usize * 4);

    // Halves.
    put(reg::LINE_SPLIT + offset, 0);
    let buffers = reg::BUFFERS + 8 * u32::from(controller % 6);
    put(buffers, BUFFERS);
    for _ in 0..WAITS {
        if get(buffers) & BUFFERS_GIVEN != 0 {
            break;
        }
        delay_us(1);
    }

    let share = Need::of(mode).share(high, low, channels(registers));
    let selected = get(reg::WATERMARK_SELECT + offset);
    for (select, wait) in [SELECT_HIGH, SELECT_LOW].into_iter().zip(share.wait_ns) {
        put(
            reg::WATERMARK_SELECT + offset,
            selected & !SELECT_MASK | select,
        );
        put(reg::WATERMARK + offset, wait | share.line_ns << 16);
    }
    put(reg::WATERMARK_SELECT + offset, selected);
    put(reg::PRIORITY_A + offset, share.priority[0]);
    put(reg::PRIORITY_B + offset, share.priority[1]);
}

#[cfg(test)]
mod tests {
    use core::cell::RefCell;
    use std::vec::Vec;

    use super::*;

    /// A D700's highest and lowest level.
    const HIGH: Clocks = Clocks {
        engine: 850_000,
        memory: 1_370_000,
    };
    const LOW: Clocks = Clocks {
        engine: 300_000,
        memory: 150_000,
    };

    fn quad(clock_khz: u32, htotal: u16) -> Mode {
        Mode {
            clock_khz,
            hdisplay: 2560,
            htotal,
            vdisplay: 1440,
            ..Mode::default()
        }
    }

    #[test]
    fn a_fast_mode_goes_first_and_the_firmwares_waits_its_turn() {
        let slow = Need::of(&quad(241_500, 2720)).share(HIGH, LOW, 12);
        assert_eq!(slow.line_ns, 11_262);
        // Low: 5,040 MB/s of memory's. 2,000 + 2 x 812 + 101 + 165, and the
        // buffer's two lines take as long again as one is shown.
        assert_eq!(slow.wait_ns[1], 14_490);
        assert_eq!(slow.priority[1], 14_490 * 2_415 / 160_000);
        assert!(slow.wait_ns[0] < slow.wait_ns[1]);

        // At 144 a second the low clocks' three tenths, 2,160 MB/s, are less
        // than the 2,274 it reads.
        let fast = Need::of(&quad(592_000, 2666)).share(HIGH, LOW, 12);
        assert_eq!(fast.line_ns, 4_503);
        assert_ne!(fast.priority[0] & PRIORITY_ALWAYS, 0);
        assert_ne!(fast.priority[1] & PRIORITY_ALWAYS, 0);
        let alone = Need::of(&quad(592_000, 2666)).share(HIGH, HIGH, 12);
        assert_eq!(alone.priority[0] & PRIORITY_ALWAYS, 0);
    }

    #[test]
    fn no_mode_or_clock_stops_it() {
        let modes = [Mode::default(), quad(1, 1), quad(u32::MAX, u16::MAX)];
        let none = Clocks {
            engine: 0,
            memory: 0,
        };
        for mode in modes {
            for at in [none, LOW, HIGH] {
                let share = Need::of(&mode).share(at, at, 16);
                assert!(share.wait_ns[0] <= 0xffff);
            }
        }
    }

    #[test]
    fn both_watermarks_are_written_and_the_selection_is_left() {
        struct Log(RefCell<Vec<(u32, u32)>>);
        impl Window for Log {
            fn read32(&self, offset: usize) -> u32 {
                match u32::try_from(offset / 4).unwrap() {
                    // Twelve channels.
                    0x801 => 7 << 12,
                    0x4732 => 0x3_0000,
                    0x348 => BUFFERS_GIVEN | 2,
                    _ => 0,
                }
            }
            fn write32(&self, offset: usize, value: u32) {
                let register = u32::try_from(offset / 4).unwrap();
                self.0.borrow_mut().push((register, value));
            }
        }
        let log = Log(RefCell::default());
        let mode = quad(241_500, 2720);
        give(&log, &|_| panic!("waited"), 4, &mode, HIGH, LOW);
        let share = Need::of(&mode).share(HIGH, LOW, 12);
        let line = 11_262 << 16;
        // The fifth controller's, as the Mac's log names them.
        assert_eq!(
            log.0.take(),
            [
                (0x46c3, 0),
                (0x348, 2),
                (0x4732, 0x1_0000),
                (0x4733, share.wait_ns[0] | line),
                (0x4732, 0x2_0000),
                (0x4733, share.wait_ns[1] | line),
                (0x4732, 0x3_0000),
                (0x46c6, share.priority[0]),
                (0x46c7, share.priority[1]),
            ]
        );
    }
}
