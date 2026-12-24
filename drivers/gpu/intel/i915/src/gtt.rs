// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! The global page table: 64-bit entries, one for each 4 KiB of the address
//! space the display and the driver use, in the upper half of BAR 0.

use alloc::vec::Vec;
use core::ops::Range;

use crate::display::Plane;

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

/// The entry for the page at `address`; `None` if the entry cannot hold it.
/// The display does not look in the processor's caches, whatever the entry.
#[must_use]
pub const fn entry(address: u64) -> Option<u64> {
    if address & !ADDRESS == 0 {
        Some(address | VALID)
    } else {
        None
    }
}

/// How to take the table over from firmware.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Handover {
    /// The pages of the live surfaces, whose entries stay.
    pub keep: Range<u32>,
    /// What every other entry is to be: a page of stolen memory after them,
    /// which nobody else has and which stays when the driver goes.
    pub scratch: u64,
}

/// Why the table is left to firmware.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Nothing is shown.
    NothingShown,
    /// The surfaces are not where firmware's memory is mapped in order.
    NotFirmwares,
}

/// Plans the handover from the planes that are on, the `stolen` memory and
/// the table's entries. Past firmware's own the table holds whatever memory
/// did at power-on, valid or not in looks, so nothing of it is kept.
///
/// # Errors
///
/// [`Refused`].
pub fn handover<'a>(
    planes: impl Iterator<Item = &'a Plane>,
    stolen: Range<u64>,
    entry_at: impl Fn(u32) -> Option<u64>,
) -> Result<Handover, Refused> {
    let pages = planes.map(|p| {
        let end = u64::from(p.surface) + u64::from(p.pitch) * u64::from(p.height);
        (u64::from(p.surface) / PAGE, end.div_ceil(PAGE))
    });
    let (start, end) = pages
        .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
        .ok_or(Refused::NothingShown)?;
    let last = u32::try_from(end).map_err(|_| Refused::NotFirmwares)?;
    let start = u32::try_from(start).map_err(|_| Refused::NotFirmwares)?;
    // With the scratch page, which is the next.
    let firmwares = |n: u32| {
        let page = stolen.start + u64::from(n) * PAGE;
        page + PAGE <= stolen.end && entry_at(n) == entry(page)
    };
    if !(start..=last).all(firmwares) {
        return Err(Refused::NotFirmwares);
    }
    Ok(Handover {
        keep: start..last,
        scratch: stolen.start + end * PAGE,
    })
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

    const STOLEN: Range<u64> = 0xbd80_0000..0xbf80_0000;

    fn firmwares(n: u32) -> Option<u64> {
        entry(STOLEN.start + u64::from(n) * PAGE)
    }

    fn plane(surface: u32) -> Plane {
        Plane {
            index: 0,
            control: 0,
            width: 1920,
            height: 1080,
            pitch: 7680,
            surface,
            buffer: (0, 446),
        }
    }

    #[test]
    fn the_live_surface_is_kept_and_nothing_else() {
        let h = handover([plane(0)].iter(), STOLEN, firmwares).unwrap();
        assert_eq!(h.keep, 0..2025);
        assert_eq!(h.scratch, 0xbd80_0000 + 2025 * PAGE);
        let two = [plane(0x10_0000), plane(0)];
        let h = handover(two.iter(), STOLEN, firmwares).unwrap();
        assert_eq!(h.keep, 0..2025 + 256);
        assert!(entry(1 << 39).is_none() && entry(0x1008).is_none());
    }

    #[test]
    fn a_surface_elsewhere_is_left_to_firmware() {
        let refused = |p: Plane, stolen, at: &dyn Fn(u32) -> Option<u64>| {
            handover([p].iter(), stolen, at).unwrap_err()
        };
        let none: [Plane; 0] = [];
        assert_eq!(
            handover(none.iter(), STOLEN, firmwares),
            Err(Refused::NothingShown)
        );
        // Too little stolen memory for the scratch page, and an entry that
        // is not in order.
        let small = STOLEN.start..STOLEN.start + 2025 * PAGE;
        assert_eq!(refused(plane(0), small, &firmwares), Refused::NotFirmwares);
        let odd = |n| if n == 9 { Some(1) } else { firmwares(n) };
        assert_eq!(refused(plane(0), STOLEN, &odd), Refused::NotFirmwares);
        assert_eq!(
            refused(plane(0xffff_f000), STOLEN, &firmwares),
            Refused::NotFirmwares
        );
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
