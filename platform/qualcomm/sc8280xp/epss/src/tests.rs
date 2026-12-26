// SPDX-License-Identifier: BSD-2-Clause
//! Both groups of a Radxa Dragon Q8B, and tables no board should have.

extern crate std;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::format;
use std::vec::Vec;

use crate::hw::{CONTROL, Domain, ENABLE, ROWS, Refused, Registers, STATE, Step, clock, vote};
use crate::hw::{CORES, voltage};

const DUMP: &str =
    include_str!("../../../../../docs/hardware/radxa-dragon-q8b/dumps/freebsd/qcpeek-out.txt");

/// A group's registers. Writing any but a vote is a failure.
struct Fake {
    regs: RefCell<BTreeMap<usize, u32>>,
    writes: RefCell<Vec<(usize, u32)>>,
}

impl Registers for Fake {
    fn read(&self, at: usize) -> u32 {
        *self
            .regs
            .borrow()
            .get(&at)
            .unwrap_or_else(|| panic!("read of {at:#x}, which the dump does not have"))
    }
    fn write(&self, at: usize, v: u32) {
        assert!((0..CORES).any(|c| vote(c) == at), "write to {at:#x}");
        self.regs.borrow_mut().insert(at, v);
        self.writes.borrow_mut().push((at, v));
    }
}

fn hex(s: &str) -> u32 {
    u32::from_str_radix(s, 16).unwrap()
}

/// Group `n` as the dump has it, and the dump's own reading of its rows:
/// kHz and millivolts.
fn board(n: usize) -> (Fake, Vec<(u32, u32)>) {
    let mut regs = BTreeMap::new();
    let mut rows = Vec::new();
    let head = format!("epss{n}: ");
    for l in DUMP.lines().filter_map(|l| l.strip_prefix(head.as_str())) {
        let w: Vec<&str> = l.split_whitespace().collect();
        if w[0] == "en" {
            regs.insert(ENABLE, hex(w[1]));
            regs.insert(STATE, hex(w[3]));
            regs.insert(CONTROL, hex(w[5]));
        } else if w[0] == "perf" {
            for c in 0..CORES {
                regs.insert(vote(c), hex(w[1 + c]));
            }
        } else {
            let (_, row) = l.split_once("] ").unwrap();
            let w: Vec<&str> = row.split_whitespace().collect();
            let volt = w.iter().position(|&x| x == "volt").unwrap();
            let i = rows.len();
            regs.insert(clock(i), hex(w[0]));
            regs.insert(voltage(i), hex(w[volt + 1]));
            rows.push((
                w[volt - 2].parse().unwrap(),
                w[volt + 2].trim_start_matches('(').parse().unwrap(),
            ));
        }
    }
    assert_eq!(rows.len(), ROWS);
    let fake = Fake {
        regs: RefCell::new(regs),
        writes: RefCell::default(),
    };
    (fake, rows)
}

#[test]
fn the_boards_tables() {
    for (n, slow, fast) in [(0, 300, 2438), (1, 825, 2995)] {
        let (f, rows) = board(n);
        let d = Domain::read(&f, 4).unwrap();
        let got: Vec<(u32, u32)> = d.steps.iter().map(|s| (s.khz, s.millivolts)).collect();
        assert_eq!(got, rows[..21]);
        assert_eq!(d.steps[0].mhz(), slow);
        assert_eq!(d.steps.last().map(Step::mhz), Some(fast));
        // It ran at its fastest when dumped.
        assert_eq!(d.current(&f), Some(fast));
        assert!(f.writes.borrow().is_empty(), "reading writes nothing");
    }
}

#[test]
fn a_vote_is_a_steps_number_for_every_core() {
    let (f, _) = board(1);
    let d = Domain::read(&f, 4).unwrap();
    for (n, s) in d.steps.iter().enumerate() {
        assert!(d.set(&f, s.mhz()));
        let n = u32::try_from(n).unwrap();
        let want: Vec<(usize, u32)> = (0..4).map(|c| (vote(c), n)).collect();
        assert_eq!(f.writes.take(), want);
    }
    // No step's clock: nothing is written.
    for mhz in [0, -1, 1, 826, 2994, 2996, i32::MAX, i32::MIN] {
        assert!(!d.set(&f, mhz), "{mhz}");
    }
    assert!(f.writes.borrow().is_empty());
    // The firmware's votes were not all the same.
    d.restore(&f);
    assert_eq!(
        f.writes.take(),
        [(vote(0), 8), (vote(1), 20), (vote(2), 20), (vote(3), 20)]
    );
}

#[test]
fn one_vote_where_the_cores_share_it() {
    let (f, _) = board(0);
    f.regs.borrow_mut().insert(CONTROL, 0x530);
    let d = Domain::read(&f, 4).unwrap();
    assert!(d.set(&f, 300));
    assert_eq!(f.writes.take(), [(vote(0), 0)]);
}

#[test]
fn a_vote_that_is_no_step_is_restored_as_the_fastest() {
    let (f, _) = board(0);
    f.regs.borrow_mut().insert(vote(2), 21);
    f.regs.borrow_mut().insert(vote(3), u32::MAX);
    let d = Domain::read(&f, 4).unwrap();
    d.restore(&f);
    assert!(f.writes.take().iter().all(|w| w.1 == 20));
}

#[test]
fn the_clock_the_hardware_chose() {
    let (f, _) = board(1);
    let d = Domain::read(&f, 4).unwrap();
    let at = |state: u32| {
        f.regs.borrow_mut().insert(STATE, state);
        d.current(&f)
    };
    // Between two steps, as when it holds the clock down.
    assert_eq!(at(0x43c0_1493), Some(2822));
    assert_eq!(at(0), None);
    assert_eq!(at(u32::MAX), None);
    let (f, _) = board(0);
    let d = Domain::read(&f, 4).unwrap();
    f.regs.borrow_mut().insert(STATE, 15);
    assert_eq!(d.current(&f), Some(300));
}

/// Each of these must leave the group alone.
#[test]
fn a_table_that_makes_no_sense_is_refused() {
    let refused = |changes: &[(usize, u32)]| {
        let (f, _) = board(0);
        f.regs.borrow_mut().extend(changes.iter().copied());
        let r = Domain::read(&f, 4);
        assert!(f.writes.borrow().is_empty());
        r.expect_err("refused")
    };
    let off = Refused("the firmware left the domain off");
    assert_eq!(refused(&[(ENABLE, 2)]), off);
    assert_eq!(refused(&[(ENABLE, u32::MAX)]), off);
    // A slower step after a faster one, and a lower voltage.
    let falls = Refused("the steps do not rise");
    assert_eq!(refused(&[(clock(5), 0x4004_0015)]), falls);
    assert_eq!(refused(&[(voltage(9), 0x0009_023c)]), falls);
    assert_eq!(refused(&[(clock(0), 0x4004_0000)]), falls);
    assert_eq!(refused(&[(voltage(0), 0)]), falls);
    assert_eq!(
        refused(&[(clock(3), 0x4003_001f)]),
        Refused("a step is for another number of cores")
    );
    assert_eq!(
        refused(&[(voltage(3), 0x0004_023c)]),
        Refused("a step's voltage is another's")
    );
    let same: Vec<(usize, u32)> = (0..ROWS).map(|i| (clock(i), 0x4004_0015)).collect();
    assert_eq!(refused(&same), Refused("there is nothing to choose from"));
    // Nothing there at all, and all zeros.
    let blank = |v: u32| -> Vec<(usize, u32)> { (0..ROWS).map(|i| (clock(i), v)).collect() };
    refused(&blank(u32::MAX));
    refused(&blank(0));
    let (f, _) = board(0);
    assert!(Domain::read(&f, 3).is_err());
}
