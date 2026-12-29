// SPDX-License-Identifier: BSD-2-Clause
//! TLB invalidation by address range (`FEAT_TLBIRANGE`): what one instruction
//! covers, and its operand (Arm ARM C5.5, "TLBI RVAE1IS").

/// The operand's granule field for 4 KiB pages.
const GRANULE_4K: u64 = 0b01 << 46;

/// Whether `ID_AA64ISAR0_EL1` tells of the range instructions (`TLB`, bits
/// 59:56, 2 or more).
#[must_use]
pub const fn has_ranges(isar0: u64) -> bool {
    (isar0 >> 56) & 0xf >= 2
}

/// One invalidation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Of one page, by its number.
    Page(u64),
    /// Of a range: the instruction's operand, but for the address space.
    Range(u64),
}

/// The invalidations that cover `pages` pages from number `page` on, and no
/// other.
pub fn steps(mut page: u64, mut pages: u64) -> impl Iterator<Item = Step> {
    core::iter::from_fn(move || {
        if pages <= 1 {
            let last = (pages == 1).then_some(Step::Page(page));
            pages = 0;
            return last;
        }
        // One covers `num + 1` times 2, 64, 2048 or 65536 pages.
        let scale = (pages.ilog2() - 1).checked_div(5).unwrap_or(0).min(3);
        let unit = 1 << (5 * scale + 1);
        let units = (pages / unit).min(32);
        let base = page & ((1 << 37) - 1);
        let step = GRANULE_4K | u64::from(scale) << 44 | (units - 1) << 39 | base;
        page += units * unit;
        pages -= units * unit;
        Some(Step::Range(step))
    })
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;

    #[test]
    fn ranges_are_told_from_the_outer_shareable_instructions() {
        assert!(!has_ranges(0));
        assert!(!has_ranges(1 << 56));
        assert!(has_ranges(2 << 56));
        assert!(!has_ranges(0xf << 60));
    }

    #[test]
    fn one_instruction_covers_what_a_large_mapping_does() {
        let page = 0x12_3450;
        let of = |n| steps(page, n).collect::<std::vec::Vec<_>>();
        assert_eq!(of(0), []);
        assert_eq!(of(1), [Step::Page(page)]);
        // 8 times 2 pages, and 8 times 64.
        assert_eq!(of(16), [Step::Range(1 << 46 | 7 << 39 | page)]);
        assert_eq!(of(512), [Step::Range(1 << 46 | 1 << 44 | 7 << 39 | page)]);
    }

    #[test]
    fn steps_cover_every_page_once() {
        let kernel = 0xffff_c000_0d41_0000u64 >> 12;
        for first in [0, 0x7_ffff, kernel] {
            for pages in (0..5000).chain([65535, 65536, 65537, 3 << 21, (3 << 21) + 77]) {
                let mut next = first;
                for step in steps(first, pages) {
                    match step {
                        Step::Page(p) => {
                            assert_eq!(p, next);
                            next += 1;
                        }
                        Step::Range(r) => {
                            assert_eq!(r & ((1 << 37) - 1), next & ((1 << 37) - 1));
                            assert_eq!(r >> 46, 1, "no address space, 4 KiB");
                            assert_eq!((r >> 37) & 3, 0, "any level");
                            let (num, scale) = ((r >> 39) & 0x1f, (r >> 44) & 3);
                            next += (num + 1) << (5 * scale + 1);
                        }
                    }
                }
                assert_eq!(next, first + pages);
            }
        }
    }
}
