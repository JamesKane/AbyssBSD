// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! The errata of this chip's engines (`intel_workarounds.c`, `intel_gtt.c`),
//! and what its render engine is made of (`intel_sseu.c`).

use crate::engine::{clear, set};
use crate::{Registers, Write, commands::Commands};

/// A change to a register, and the bits that then read back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Fix {
    register: u32,
    clear: u32,
    set: u32,
}

const fn fix(register: u32, clear: u32, set: u32) -> Fix {
    Fix {
        register,
        clear,
        set,
    }
}

/// For the whole chip. The steering register comes first, by [`Shape`].
const CHIP: [Fix; 5] = [
    // WaCompressedResourceSamplerPbeMediaNewHashMode
    fix(0x4ddc, 0, 1 << 31 | 1 << 27),
    // WaDisableHDCInvalidation
    fix(0x4090, 0, 1 << 25),
    // WaDisableGafsUnitClkGating
    fix(0x940c, 0, 1 << 14),
    // WaInPlaceDecompressionHang
    fix(0x4ab0, 0, 1 << 18),
    // WAC6entrylatency
    fix(0x9044, 0, 1 << 30),
];

/// For the display engine (`intel_clock_gating.c`), less what is about
/// compressing the picture on its way, which the driver does not do.
const DISPLAY: [Fix; 3] = [
    // WaCompressedResourceDisplayNewHashMode, or it reads the engines'
    // compressed pictures wrong; and number 828.
    fix(0x4_2080, 0, 1 << 15 | 1 << 3),
    // WaEnableChickenDCPR
    fix(0x4_6430, 0, 1 << 13),
    // WaSouthDisplayDisablePWMCGEGating
    fix(0xc_2020, 0, 1 << 13),
];

/// For the render engine, whose upper halves say which bits are meant.
const RENDER_MASKED: [(u32, u32); 2] = [
    // Programs say how finely they may be interrupted, each for itself.
    (0x20e0, 1 << 14),
    // WaContextSwitchWithConcurrentTLBInvalidate
    (0x20d4, 1 << 2),
];
const RENDER: [Fix; 4] = [
    // WaEnableGapsTsvCreditFix
    fix(0xb004, 0, 1 << 7),
    // WaEnableLbsSlaRetryTimerDecrement, and no eviction fix
    fix(0xb11c, 1 << 8, 1 << 2),
    // WaOCLCoherentLineFlush, and no atomics in this cache: they hang it
    fix(0xb118, 1 << 22, 1 << 21),
    fix(0xb008, 1 << 0, 0),
];

/// What a program may write on the render engine: workarounds that are its own
/// business. The last is four counters, to be read.
pub const PROGRAMS_MAY: [u32; 5] = [0x2248, 0x2580, 0x7304, 0x7014, 0x2348 | 1 << 28 | 1];

/// What every context of the render engine starts with.
const CONTEXT: [(u32, u32); 10] = [
    (0x7014, set(1 << 13 | 1 << 8)),
    (0xe194, set(1 << 8 | 1 << 4 | 1 << 2)),
    (0xe4f0, set(1 << 15 | 1 << 8)),
    (0x7004, set(1 << 6 | 1 << 1)),
    (0xe188, clear(1 << 3)),
    (0x7300, set(1 << 5 | 1 << 15 | 1 << 4)),
    (0xe184, set(1 << 1)),
    (0xe180, set(1 << 13)),
    // Interrupted between commands only, unless a program knows better.
    (0x2580, clear(0b111) | 1 << 2),
    (0xe100, set(1 << 4)),
];

/// Commands for a new context of the render engine.
#[must_use]
pub fn context() -> Commands {
    let mut c = Commands::default();
    c.load(&CONTEXT);
    c
}

fn apply(w: &(impl Registers + Write), fixes: &[Fix]) {
    for f in fixes {
        let now = w.read(f.register).unwrap_or(0);
        w.write(f.register, now & !f.clear | f.set);
    }
}

/// The first register that did not take its fix.
fn lost(r: &impl Registers, fixes: &[Fix]) -> Option<u32> {
    let holds = |f: &&Fix| {
        r.read(f.register)
            .is_some_and(|v| v & (f.clear | f.set) == f.set)
    };
    fixes.iter().find(|f| !holds(f)).map(|f| f.register)
}

/// Applies what the whole chip needs, once and after each full reset; the
/// register that does not take it, if one does not.
pub fn chip(w: &(impl Registers + Write), shape: &Shape) -> Option<u32> {
    // Which part answers for registers that every part has.
    let steer = [fix(
        0xfdc,
        3 << 26 | 3 << 24,
        shape.slices.trailing_zeros() << 26 | shape.subslices.trailing_zeros() << 24,
    )];
    apply(w, &steer);
    apply(w, &CHIP);
    // How page tables say that memory is cached, eight ways: in the shared
    // cache; for tables; for the display; not at all; and by age.
    w.write(0x40e0, 0x0003_0907);
    w.write(0x40e4, 0x3b2b_1b0b);
    // WaIncreaseDefaultTLBEntries, WaGttCachingOffByDefault
    w.write(0x4dd4, 0x67f1_427f);
    w.write(0x4024, 0);
    lost(w, &steer).or_else(|| lost(w, &CHIP))
}

/// Applies what the render engine needs after each of its resets; the register
/// that does not take it, if one does not.
pub fn render(w: &(impl Registers + Write)) -> Option<u32> {
    for (register, bits) in RENDER_MASKED {
        w.write(register, set(bits));
    }
    apply(w, &RENDER);
    let masked = RENDER_MASKED
        .iter()
        .find(|(at, bits)| w.read(*at).is_none_or(|v| v & bits != *bits));
    masked.map(|(at, _)| *at).or_else(|| lost(w, &RENDER))
}

/// The most slices, subslices of one, and execution units of those.
pub const SLICES: usize = 3;
pub const SUBSLICES: usize = 4;
pub const UNITS: u8 = 8;

/// What was not fused off in the render engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
    /// One bit each.
    pub slices: u32,
    /// The same in every slice.
    pub subslices: u32,
    pub units: [[u8; SUBSLICES]; SLICES],
}

/// Applies the display engine's.
pub fn display(w: &(impl Registers + Write)) {
    for f in &DISPLAY {
        let old = w.read(f.register).unwrap_or(0);
        w.write(f.register, old & !f.clear | f.set);
    }
}

impl Shape {
    /// `None` when the GPU is gone or has none.
    pub fn read(r: &impl Registers) -> Option<Self> {
        let fuses = r.read(0x9120).filter(|f| *f != u32::MAX)?;
        let slices = (fuses >> 25) & 7;
        let subslices = !(fuses >> 20) & 0xf;
        if slices == 0 || subslices == 0 {
            return None;
        }
        let mut units = [[0; SUBSLICES]; SLICES];
        for (s, units) in units.iter_mut().enumerate() {
            if slices & 1 << s == 0 {
                continue;
            }
            let off = r.read(0x9134 + 4 * u32::try_from(s).ok()?)?.to_le_bytes();
            for (n, (units, off)) in units.iter_mut().zip(off).enumerate() {
                if subslices & 1 << n != 0 {
                    *units = !off;
                }
            }
        }
        Some(Self {
            slices,
            subslices,
            units,
        })
    }

    /// All execution units.
    #[must_use]
    pub fn count(&self) -> u32 {
        self.units.iter().flatten().map(|u| u.count_ones()).sum()
    }

    /// What a context asks to have on: all of it (`intel_sseu_make_rpcs`).
    #[must_use]
    pub fn power(&self) -> u32 {
        const EXPLICIT: u32 = 1 << 31;
        const BY_SLICES: u32 = 1 << 18;
        let slices = self.slices.count_ones();
        let by_slices = if slices > 1 {
            BY_SLICES | slices << 15
        } else {
            0
        };
        EXPLICIT | by_slices | u32::from(UNITS) << 4 | u32::from(UNITS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Model;

    #[test]
    fn the_fuses_of_an_i3_8100() {
        let m = Model::default();
        m.set(0x9120, 1 << 25 | 1 << 23);
        m.set(0x9134, 0x0000_0100);
        let s = Shape::read(&m).unwrap();
        assert_eq!((s.slices, s.subslices, s.count()), (1, 7, 23));
        assert_eq!(s.units[0], [0xff, 0xfe, 0xff, 0]);
        assert_eq!(s.power(), 0x8000_0088);
        assert_eq!(chip(&m, &s), None);
        assert_eq!((m.get(0x40e0), m.get(0x40e4)), (0x0003_0907, 0x3b2b_1b0b));
        m.set(0xb118, 1 << 22 | 5);
        m.set(0x20e0, 0);
        m.set(0x4_2080, 1);
        display(&m);
        assert_eq!(m.get(0x4_2080), 0x8009);
        // The model keeps what is written, the upper half too.
        assert_eq!(render(&m), None);
        assert_eq!(m.get(0xb118), 1 << 21 | 5);
    }
}
