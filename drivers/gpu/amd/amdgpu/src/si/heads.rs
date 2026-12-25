// SPDX-License-Identifier: MIT
// Copyright 2015 Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! What a display controller and the plugs tell by interrupt
//! (`dce_v6_0.c`), and the mode a controller runs. The entries come through
//! the interrupt ring ([`super::interrupt_ring`]).

use kms_check::Mode;

use super::interrupt_ring::Entry;
use super::survey::DISPLAY_OFFSETS;
use crate::regs::Window;

/// Dword indices: of the first controller, and of the first plug, whose next
/// is three on.
mod reg {
    pub(super) const HORIZONTAL_TOTAL: u32 = 0x1b80;
    pub(super) const VERTICAL_TOTAL: u32 = 0x1b87;
    pub(super) const BLANK_MASK: u32 = 0x1ad0;
    pub(super) const BLANK_STATUS: u32 = 0x1aef;
    pub(super) const FLIP_STATUS: u32 = 0x1a16;
    pub(super) const FLIP_MASK: u32 = 0x1a17;
    pub(super) const PLUG_STATUS: u32 = 0x1807;
    pub(super) const PLUG_INTERRUPT: u32 = 0x1808;
    pub(super) const PLUG_CONTROL: u32 = 0x1809;
}

const TOTAL: u32 = 0x1fff;
const BLANK_INTERRUPT: u32 = 1 << 0;
const BLANK_ACKNOWLEDGE: u32 = 1 << 4;
const FLIP_INTERRUPT: u32 = 1 << 0;
const FLIP_ACKNOWLEDGE: u32 = 1 << 8;
const PLUG_SENSE: u32 = 1 << 1;
const PLUG_ENABLE: u32 = 1 << 28;
/// Of the interrupt: acknowledged, told when plugged in (else when pulled
/// out), and on.
const ACKNOWLEDGE: u32 = 1 << 0;
const WHEN_PLUGGED: u32 = 1 << 8;
const INTERRUPT: u32 = 1 << 16;

/// The plugs a GPU can have.
pub const PLUGS: u8 = 6;

/// What a display's interrupt says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Told {
    /// A controller's vertical blank began.
    Blank(u8),
    /// A controller took the surface it was last given. It does so after the
    /// blank's interrupt: then the surface still waits.
    Flip(u8),
    /// Something was plugged in at a pin, or pulled out.
    Plug(u8),
}

impl Told {
    /// From an entry of the ring; `None` if it is something else's.
    #[must_use]
    pub fn of(entry: &Entry) -> Option<Self> {
        const PLUG: u8 = 42;
        match (entry.source, entry.data) {
            (source @ 1..=6, 0) => Some(Self::Blank(source - 1)),
            (8 | 10 | 12 | 14 | 16 | 18, _) => Some(Self::Flip((entry.source - 8) / 2)),
            (PLUG, pin @ 0..=5) => Some(Self::Plug(pin.to_le_bytes()[0])),
            _ => None,
        }
    }

    /// Lets the hardware tell the next.
    pub fn acknowledge(self, registers: &dyn Window) {
        match self {
            Self::Blank(controller) => {
                let register = reg::BLANK_STATUS + offset(controller);
                registers.write32(register as usize * 4, BLANK_ACKNOWLEDGE);
            }
            Self::Flip(controller) => {
                let register = reg::FLIP_STATUS + offset(controller);
                registers.write32(register as usize * 4, FLIP_ACKNOWLEDGE);
            }
            Self::Plug(pin) => arm(registers, pin),
        }
    }
}

fn offset(controller: u8) -> u32 {
    DISPLAY_OFFSETS[usize::from(controller) % DISPLAY_OFFSETS.len()]
}

/// Has a controller tell of each vertical blank and each surface it takes, or
/// not.
pub fn tell_frames(registers: &dyn Window, controller: u8, on: bool) {
    if on {
        // Not of one long gone.
        Told::Blank(controller).acknowledge(registers);
        Told::Flip(controller).acknowledge(registers);
    }
    for (mask, bit) in [
        (reg::BLANK_MASK, BLANK_INTERRUPT),
        (reg::FLIP_MASK, FLIP_INTERRUPT),
    ] {
        let at = (mask + offset(controller)) as usize * 4;
        let others = registers.read32(at) & !bit;
        registers.write32(at, if on { others | bit } else { others });
    }
}

fn plug_register(register: u32, pin: u8) -> usize {
    (register + 3 * u32::from(pin % PLUGS)) as usize * 4
}

/// Acknowledges a plug's interrupt, and has the next tell of the other thing.
fn arm(registers: &dyn Window, pin: u8) {
    let at = plug_register(reg::PLUG_INTERRUPT, pin);
    registers.write32(at, registers.read32(at) | ACKNOWLEDGE);
    let there = registers.read32(plug_register(reg::PLUG_STATUS, pin)) & PLUG_SENSE != 0;
    let rest = registers.read32(at) & !(WHEN_PLUGGED | ACKNOWLEDGE);
    registers.write32(at, rest | if there { 0 } else { WHEN_PLUGGED });
}

/// Has a plug tell when something is plugged in or pulled out, or not.
pub fn tell_plugs(registers: &dyn Window, pin: u8, on: bool) {
    let at = plug_register(reg::PLUG_INTERRUPT, pin);
    if !on {
        registers.write32(at, registers.read32(at) & !INTERRUPT);
        return;
    }
    let control = plug_register(reg::PLUG_CONTROL, pin);
    registers.write32(control, registers.read32(control) | PLUG_ENABLE);
    arm(registers, pin);
    registers.write32(at, registers.read32(at) | INTERRUPT);
}

/// Which of a monitor's `modes` a controller that shows `width` by `height`
/// runs: the one with its totals. The pixel clock is in no register, so it is
/// the monitor's word. Reads only.
#[must_use]
pub fn running(
    registers: &dyn Window,
    controller: u8,
    (width, height): (u32, u32),
    modes: &[Mode],
) -> Option<Mode> {
    let total = |register: u32| {
        let register = (register + offset(controller)) as usize * 4;
        (registers.read32(register) & TOTAL) + 1
    };
    let ours = (
        width,
        height,
        total(reg::HORIZONTAL_TOTAL),
        total(reg::VERTICAL_TOTAL),
    );
    let theirs = |m: &Mode| {
        let [a, b, c, d] = [m.hdisplay, m.vdisplay, m.htotal, m.vtotal].map(u32::from);
        (a, b, c, d)
    };
    modes.iter().find(|m| theirs(m) == ours).copied()
}

#[cfg(test)]
mod tests {
    use core::cell::RefCell;
    use std::collections::BTreeMap;

    use super::*;

    #[derive(Default)]
    struct Model(RefCell<BTreeMap<u32, u32>>);

    impl Model {
        fn get(&self, r: u32) -> u32 {
            self.0.borrow().get(&r).copied().unwrap_or(0)
        }
        fn set(&self, r: u32, value: u32) {
            self.0.borrow_mut().insert(r, value);
        }
    }

    impl Window for Model {
        fn read32(&self, offset: usize) -> u32 {
            self.get(u32::try_from(offset / 4).unwrap())
        }
        fn write32(&self, offset: usize, value: u32) {
            self.set(u32::try_from(offset / 4).unwrap(), value);
        }
    }

    const SIXTH: u32 = DISPLAY_OFFSETS[5];

    #[test]
    fn entries_say_which_controller_and_which_plug() {
        let entry = |source, data| Entry {
            source,
            ring: 0,
            context: 0,
            data,
        };
        assert_eq!(Told::of(&entry(6, 0)), Some(Told::Blank(5)));
        assert_eq!(Told::of(&entry(42, 5)), Some(Told::Plug(5)));
        assert_eq!(Told::of(&entry(8, 0)), Some(Told::Flip(0)));
        assert_eq!(Told::of(&entry(18, 0)), Some(Told::Flip(5)));
        // A line's, a pin that is none, a wake, between flips, a fence.
        for (source, data) in [(6, 1), (42, 6), (42, 7), (9, 0), (20, 0), (181, 0), (0, 0)] {
            assert_eq!(Told::of(&entry(source, data)), None);
        }
    }

    #[test]
    fn frames_are_told_of_and_no_more() {
        let m = Model::default();
        m.set(0x1ad0 + SIXTH, 0x10);
        m.set(0x1a17 + SIXTH, 0x100);
        tell_frames(&m, 5, true);
        assert_eq!(m.get(0x1ad0 + SIXTH), 0x11);
        assert_eq!(m.get(0x1aef + SIXTH), 0x10);
        assert_eq!(m.get(0x1a17 + SIXTH), 0x101);
        assert_eq!(m.get(0x1a16 + SIXTH), 0x100);
        tell_frames(&m, 5, false);
        assert_eq!(m.get(0x1ad0 + SIXTH), 0x10);
        assert_eq!(m.get(0x1a17 + SIXTH), 0x100);
    }

    #[test]
    fn a_plug_is_armed_for_the_other_thing() {
        let m = Model::default();
        // `mmDC_HPD6_*`: something is plugged in.
        m.set(0x1816, PLUG_SENSE);
        m.set(0x1818, 0x9c4);
        tell_plugs(&m, 5, true);
        assert_eq!(m.get(0x1818), PLUG_ENABLE | 0x9c4);
        assert_eq!(m.get(0x1817), INTERRUPT);
        m.set(0x1816, 0);
        Told::Plug(5).acknowledge(&m);
        assert_eq!(m.get(0x1817), INTERRUPT | WHEN_PLUGGED);
        tell_plugs(&m, 5, false);
        assert_eq!(m.get(0x1817), WHEN_PLUGGED);
    }

    #[test]
    fn the_mode_that_runs_is_the_monitors_with_those_totals() {
        let mode = |htotal, clock_khz| Mode {
            clock_khz,
            hdisplay: 2560,
            vdisplay: 1440,
            htotal,
            vtotal: 1481,
            ..Mode::default()
        };
        let modes = [mode(2640, 497_750), mode(2720, 241_500)];
        let m = Model::default();
        m.set(0x1b80 + SIXTH, 2719);
        m.set(0x1b87 + SIXTH, 1480);
        assert_eq!(running(&m, 5, (2560, 1440), &modes), Some(modes[1]));
        assert_eq!(running(&m, 5, (1920, 1080), &modes), None);
        assert_eq!(running(&m, 4, (2560, 1440), &modes), None);
    }
}
