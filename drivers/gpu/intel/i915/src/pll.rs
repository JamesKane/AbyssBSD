// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! The dividers of a port's PLL for a pixel clock over HDMI
//! (`skl_ddi_calculate_wrpll`). An oscillator near one of three frequencies
//! runs at the link's bit clock, five times the pixel clock, times a divider
//! that is a product of three.

/// The reference clock, the same on every chip of the generation but one.
pub const REFERENCE_KHZ: u32 = 24_000;
/// The oscillator's three centres, in hertz, with their codes.
const CENTRES: [(u64, u32); 3] = [(8_400_000_000, 3), (9_000_000_000, 1), (9_600_000_000, 0)];
/// How far from its centre it may run, in ten thousandths: above, below.
const ABOVE: u64 = 100;
const BELOW: u64 = 600;
const EVEN: [u32; 36] = [
    4, 6, 8, 10, 12, 14, 16, 18, 20, 24, 28, 30, 32, 36, 40, 42, 44, 48, 52, 54, 56, 60, 64, 66,
    68, 70, 72, 76, 78, 80, 84, 88, 90, 92, 96, 98,
];
const ODD: [u32; 7] = [3, 5, 7, 9, 15, 21, 35];

/// The two divider registers of a PLL (`DPLL_CFGCR1`, `DPLL_CFGCR2`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dividers {
    pub first: u32,
    pub second: u32,
}

/// The dividers for a pixel clock of `khz`; `None` if the PLL cannot make it.
#[must_use]
pub fn hdmi(khz: u32) -> Option<Dividers> {
    let bit_clock = u64::from(khz) * 5000;
    // An even divider if there is one: its duty cycle is even too.
    let (centre, divider) = nearest(bit_clock, &EVEN).or_else(|| nearest(bit_clock, &ODD))?;
    let (p, q, k) = factors(divider)?;
    let p = match p {
        1 => 0,
        2 => 1,
        3 => 2,
        7 => 4,
        _ => return None,
    };
    let k = match k {
        5 => 0,
        2 => 1,
        3 => 2,
        1 => 3,
        _ => return None,
    };
    let oscillator = bit_clock * u64::from(divider);
    let reference = u64::from(REFERENCE_KHZ) * 1000;
    let whole = u32::try_from(oscillator / reference).ok()?;
    // The rest in millionths, then in 32768ths, each rounded down.
    let millionths = oscillator % reference * 1_000_000 / reference;
    let part = u32::try_from(millionths * 0x8000 / 1_000_000).ok()?;
    Some(Dividers {
        first: 1 << 31 | part << 9 | whole,
        second: q << 8 | u32::from(q != 1) << 7 | k << 5 | p << 2 | centre,
    })
}

/// The divider that puts the oscillator nearest a centre, with that centre's
/// code; of equals the first.
fn nearest(bit_clock: u64, dividers: &[u32]) -> Option<(u32, u32)> {
    let mut best = None;
    let mut least = u64::MAX;
    for (centre, code) in CENTRES {
        for d in dividers {
            let oscillator = u64::from(*d) * bit_clock;
            let off = 10_000 * oscillator.abs_diff(centre) / centre;
            let limit = if oscillator >= centre { ABOVE } else { BELOW };
            if off < limit && off < least {
                least = off;
                best = Some((code, *d));
            }
        }
    }
    best
}

/// `divider` as the product of the three stages, in the order P, Q, K.
fn factors(divider: u32) -> Option<(u32, u32, u32)> {
    let half = divider / 2;
    Some(match divider {
        3 | 9 => (3, 1, divider / 3),
        // The reference gives 5 to the first stage, which has no such
        // setting; the third has.
        5 => (1, 1, 5),
        7 => (7, 1, 1),
        15 => (3, 1, 5),
        21 => (7, 1, 3),
        35 => (7, 1, 5),
        _ if !divider.is_multiple_of(2) => return None,
        _ if matches!(half, 1 | 2 | 3 | 5) => (2, 1, half),
        _ if half.is_multiple_of(2) => (2, half / 2, 2),
        _ if half.is_multiple_of(3) => (3, half / 3, 2),
        _ if half.is_multiple_of(7) => (7, half / 7, 2),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pixel clock the registers make, in hertz (`skl_ddi_wrpll_get_freq`).
    fn made(d: Dividers) -> u64 {
        let p = [1, 2, 3, 0, 7][(d.second >> 2 & 7) as usize];
        let k = [5, 2, 3, 1][(d.second >> 5 & 3) as usize];
        let q = if d.second & 1 << 7 != 0 {
            d.second >> 8 & 0xff
        } else {
            1
        };
        let steps = u64::from(d.first & 0x1ff) * 0x8000 + u64::from(d.first >> 9 & 0x7fff);
        steps * u64::from(REFERENCE_KHZ) * 1000 / 0x8000 / u64::from(p * q * k * 5)
    }

    #[test]
    fn as_firmware_and_the_reference_set_it() {
        // What firmware left on the OptiPlex for its monitor.
        let d = hdmi(148_500).unwrap();
        assert_eq!((d.first, d.second), (0x8040_0173, 0x0000_03a5));
    }

    #[test]
    fn every_standard_clock_is_made() {
        for khz in [
            25_175, 25_200, 27_000, 27_027, 31_500, 40_000, 49_500, 54_000, 65_000, 74_176, 74_250,
            83_500, 85_500, 106_500, 108_000, 119_000, 135_000, 146_250, 148_352, 148_500, 154_000,
            162_000, 185_625, 193_250, 216_000, 241_500, 268_500, 296_703, 297_000, 300_000,
        ] {
            let got = made(hdmi(khz).unwrap());
            let want = u64::from(khz) * 1000;
            // Within 10 millionths: HDMI allows 5000.
            assert!(got.abs_diff(want) * 100_000 <= want, "{khz}: {got}");
        }
    }

    /// HDMI's whole range up to 300 MHz, and nothing past the PLL.
    #[test]
    fn the_clocks_in_between() {
        let missing: std::vec::Vec<u32> = (25_000..=300_000)
            .step_by(50)
            .filter(|k| hdmi(*k).is_none())
            .collect();
        assert!(missing.is_empty(), "{missing:?}");
        assert_eq!(hdmi(0), None);
        assert_eq!(hdmi(1_000_000), None);
    }

    #[test]
    fn stages_multiply_to_the_divider() {
        for d in EVEN.iter().chain(&ODD) {
            let (p, q, k) = factors(*d).unwrap();
            assert_eq!(p * q * k, *d);
            // The second stage works only with the third at 2.
            assert!(q == 1 || k == 2, "{d}");
        }
    }
}
