// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! The global page table: 64-bit entries, one for each 4 KiB of the address
//! space the display and the driver use, in the upper half of BAR 0.

use alloc::vec::Vec;

/// Where the entries start in BAR 0.
pub const TABLE: u32 = 0x80_0000;
pub const PAGE: u64 = 4096;
const VALID: u64 = 1;
const ADDRESS: u64 = 0x7f_ffff_f000;

/// The number of entries, from the configuration register `GMCH_CTRL`.
#[must_use]
pub const fn entries(gmch: u16) -> u32 {
    match (gmch >> 6) & 3 {
        0 => 0,
        // 2, 4 or 8 MiB of 8-byte entries.
        n => (1 << n) << 17,
    }
}

/// The bytes of memory firmware took for the GPU, from the same register.
#[must_use]
pub const fn stolen_bytes(gmch: u16) -> u64 {
    let n = (gmch >> 8) as u64;
    // Units of 32 MiB, and above 0xf0 of 4 MiB.
    if n < 0xf0 {
        n << 25
    } else {
        (n - 0xf0 + 1) << 22
    }
}

/// What a run of entries points at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// Nothing: not valid.
    Invalid,
    /// Memory from this address on, one page after the other.
    Range(u64),
    /// The same page every time.
    Page(u64),
}

/// Entries that follow each other and belong together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub first: u32,
    pub count: u32,
    pub target: Target,
}

/// The table's contents as runs, at most `limit` of them; whether that was
/// all.
pub fn runs(entries: impl Iterator<Item = u64>, limit: usize) -> (Vec<Run>, bool) {
    let mut out: Vec<Run> = Vec::new();
    for (index, entry) in (0u32..).zip(entries) {
        let address = entry & ADDRESS;
        let valid = entry & VALID != 0;
        if let Some(run) = out.last_mut() {
            let next = match run.target {
                Target::Invalid => (!valid).then_some(Target::Invalid),
                Target::Range(base) if valid => {
                    if address == base + u64::from(run.count) * PAGE {
                        Some(run.target)
                    } else if run.count == 1 && address == base {
                        Some(Target::Page(base))
                    } else {
                        None
                    }
                }
                Target::Page(base) if valid && address == base => Some(run.target),
                Target::Range(_) | Target::Page(_) => None,
            };
            if let Some(target) = next {
                run.target = target;
                run.count += 1;
                continue;
            }
        }
        if out.len() == limit {
            return (out, false);
        }
        out.push(Run {
            first: index,
            count: 1,
            target: if valid {
                Target::Range(address)
            } else {
                Target::Invalid
            },
        });
    }
    (out, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec;

    #[test]
    fn the_optiplex_3060s_sizes() {
        assert_eq!(entries(0x01c1), 1 << 20);
        assert_eq!(stolen_bytes(0x01c1), 32 << 20);
        assert_eq!(entries(0), 0);
        assert_eq!(stolen_bytes(0xf000), 4 << 20);
    }

    #[test]
    fn runs_of_each_kind() {
        let run = |first, count, target| Run {
            first,
            count,
            target,
        };
        let t = [0x5001, 0x6001, 0x7001, 0x9001, 0x9001, 0x9001, 0, 0, 0x1001];
        let (r, all) = runs(t.into_iter(), 9);
        assert!(all);
        assert_eq!(
            r,
            vec![
                run(0, 3, Target::Range(0x5000)),
                run(3, 3, Target::Page(0x9000)),
                run(6, 2, Target::Invalid),
                run(8, 1, Target::Range(0x1000)),
            ]
        );
        let (r, all) = runs(t.into_iter(), 2);
        assert_eq!((r.len(), all), (2, false));
    }
}
