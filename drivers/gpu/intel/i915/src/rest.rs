// SPDX-License-Identifier: MIT
// Copyright (c) 2019-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! The engines' deepest sleep, "RC6" (`intel_rc6.c`): they lose their power,
//! and the hardware keeps their registers in stolen memory meanwhile.
//!
//! On these chips it could go there by itself between two jobs, but a program
//! that then reads certain registers can spoil what was kept. So it may only
//! while no engine has work, and is told to each time.

use crate::engine::Engine;
use crate::{Registers, Write};

const CONTROL: u32 = 0xa090;
const STATE: u32 = 0xa094;
const GATES: u32 = 0xa210;
/// Where what is kept lies; 0 once it is spoilt.
const KEPT: u32 = 0x8504;
/// How long they slept, in units of 1.28 us. No part has to be awake for it.
const SLEPT: u32 = 0x13_8108;

const DEEP: u32 = 1 << 18;

/// Whether what was kept is spoilt: they must not sleep again then.
#[must_use]
pub fn is_spoilt(r: &impl Registers) -> bool {
    r.read(KEPT).is_none_or(|v| v == 0 || v == u32::MAX)
}

/// Prepares for sleep (`gen9_rc6_enable`); it does not come before
/// [`begin`]. All parts must be awake.
pub fn enable(w: &impl Write) {
    // Units of 1.28 us.
    w.write(0xa09c, 54 << 16);
    w.write(0xa0a8, 125_000);
    w.write(0xa0ac, 25);
    for e in Engine::ALL {
        w.write(e.base() + 0x54, 10);
    }
    w.write(0xc3e4, 10);
    w.write(0xa0b0, 0);
    // Render and media also sleep one without the other, each after so long.
    w.write(0xa0c4, 250);
    w.write(0xa0c8, 250);
    w.write(0xa0b8, 37_500);
    w.write(CONTROL, 0);
    w.write(GATES, 3);
}

/// They may sleep, from when no part is held awake. The general part must
/// still be.
pub fn begin(w: &impl Write) {
    w.write(CONTROL, DEEP);
    w.write(STATE, 4 << 16);
}

/// No sleep any more. The general part must be awake.
pub fn end(w: &impl Write) {
    w.write(CONTROL, 0);
}

/// Back to how it was before [`enable`]. All parts must be awake.
pub fn disable(w: &impl Write) {
    w.write(GATES, 0);
    w.write(CONTROL, 0);
    w.write(STATE, 0);
}

/// A count of the time asleep, which starts over at 2^32: see [`micros`].
#[must_use]
pub fn slept(r: &impl Registers) -> Option<u32> {
    r.read(SLEPT)
}

/// The time between two counts.
#[must_use]
pub const fn micros(before: u32, now: u32) -> u64 {
    now.wrapping_sub(before) as u64 * 128 / 100
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Model;

    #[test]
    fn only_when_told() {
        let m = Model::default();
        assert!(is_spoilt(&m));
        m.set(KEPT, 0x1000);
        assert!(!is_spoilt(&m));
        enable(&m);
        assert_eq!((m.get(CONTROL), m.get(GATES)), (0, 3));
        assert_eq!((m.get(0x2054), m.get(0x1_a054)), (10, 10));
        begin(&m);
        assert_eq!((m.get(CONTROL), m.get(STATE)), (0x4_0000, 0x4_0000));
        end(&m);
        assert_eq!(m.get(CONTROL), 0);
        disable(&m);
        assert_eq!((m.get(GATES), m.get(STATE)), (0, 0));
        assert_eq!(micros(u32::MAX - 49, 50), 128);
    }
}
