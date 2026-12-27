// SPDX-License-Identifier: BSD-2-Clause
//! The registers' decoding, over the SC8280XP's values.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use core::cell::RefCell;

use crate::context::Write;
use crate::hw::{Fate, Features, Registers, matches, state};

struct Fake {
    regs: BTreeMap<usize, u32>,
    span: usize,
    read: RefCell<Vec<usize>>,
}

impl Fake {
    fn new(span: usize, regs: &[(usize, u32)]) -> Self {
        Self {
            regs: regs.iter().copied().collect(),
            span,
            read: RefCell::default(),
        }
    }
}

impl Registers for Fake {
    fn read(&self, at: usize) -> u32 {
        assert!(at + 4 <= self.span, "{at:#x}");
        self.read.borrow_mut().push(at);
        self.regs.get(&at).copied().unwrap_or(0)
    }
    fn span(&self) -> usize {
        self.span
    }
    fn write(&self, w: Write) {
        panic!("{w:x?}");
    }
    fn barrier(&self) {}
    fn now_ns(&self) -> u64 {
        0
    }
}

/// The graphics processor's unit, as captured
/// (docs/hardware/radxa-dragon-q8b/dumps/freebsd/smmu-out.txt).
const GPU: [(usize, u32); 3] = [(0x20, 0x4c01_7e09), (0x24, 0x3000_0007), (0x28, 0x5511)];

#[test]
fn the_graphics_units_features() {
    let f = Features::read(&Fake::new(0x2_0000, &GPU)).unwrap();
    let want = Features {
        stage1: true,
        stage2: false,
        coherent_walk: true,
        small_pages: true,
        matches: 9,
        banks: 7,
        stage2_banks: 0,
        page: 0x1000,
        global_pages: 16,
        input_bits: 48,
        output_bits: 36,
    };
    assert_eq!(f, want);
}

#[test]
fn a_unit_that_does_not_fit_or_is_off_is_refused() {
    assert!(Features::read(&Fake::new(0x1_6000, &GPU)).is_err());
    let off = [(0x20, u32::MAX), (0x24, u32::MAX), (0x28, u32::MAX)];
    assert!(Features::read(&Fake::new(0x10_0000, &off)).is_err());
}

#[test]
fn stream_matches_past_the_architectures_room_are_not_read() {
    // 162 of them, as Linux reports the SC8280XP's main unit.
    let r = Fake::new(0x10_0000, &[(0x20, 0x4c01_7ea2), (0x24, 0x6000_006e)]);
    let f = Features::read(&r).unwrap();
    assert_eq!((f.matches, f.banks, f.global_pages), (128, 110, 128));
    assert!(matches(&r, &f).is_empty());
    assert!(!r.read.borrow().contains(&0xa00));
}

#[test]
fn the_state_shows_streams_and_reads_only_their_banks() {
    let mut regs = GPU.to_vec();
    regs.extend([
        (0x808, 0x8000_04e0),
        (0xc08, 0x0000_0002),
        (0x80c, 0x8402_1000),
        (0xc0c, 0x0001_0000),
        // Not valid.
        (0x810, 0x0000_0820),
    ]);
    let r = Fake::new(0x2_0000, &regs);
    let f = Features::read(&r).unwrap();
    let m = matches(&r, &f);
    assert_eq!(m.len(), 2);
    assert_eq!((m[0].id, m[0].mask, m[0].fate), (0x4e0, 0, Fate::Bank(2)));
    assert_eq!(
        (m[1].id, m[1].mask, m[1].fate),
        (0x1000, 0x402, Fate::Bypass)
    );
    let s = state(&r, &f);
    assert!(
        s.contains("match 2: stream 0x4e0 mask 0x0 S2CR 00000002 Bank(2)"),
        "{s}"
    );
    assert!(s.contains("bank 2:") && !s.contains("bank 0:"), "{s}");
    let banks: Vec<usize> = r
        .read
        .borrow()
        .iter()
        .filter(|&&a| a >= 0x1_0000)
        .map(|a| a >> 12)
        .collect();
    assert!(banks.iter().all(|&p| p == 0x12), "{banks:x?}");
}
