// SPDX-License-Identifier: BSD-2-Clause
//! The power sequence against a model of the two clock controllers, written from the same
//! chapter (01 §3) and started from the values read on the board at boot.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::vec::Vec;

use crate::power::{Error, Io, Reg, down, is_up, up};

const G: fn(u32) -> Reg = Reg::Global;
const C: fn(u32) -> Reg = Reg::Graphics;

#[derive(Default)]
struct State {
    regs: BTreeMap<Reg, u32>,
    writes: Vec<(Reg, u32)>,
    /// The domain does not come on.
    dead_domain: bool,
    /// This branch never runs.
    dead_branch: Option<Reg>,
    /// An access that would have reset the machine.
    fatal: Option<&'static str>,
    waited_us: u64,
}

struct Model(RefCell<State>);

/// Branches that report whether they run.
const REPORTING: [Reg; 7] = [
    Reg::Global(0x17_1004),
    Reg::Global(0x17_1010),
    Reg::Global(0x17_1020),
    Reg::Graphics(0x109C),
    Reg::Graphics(0x1078),
    Reg::Graphics(0x1098),
    Reg::Graphics(0x1204),
];

impl Model {
    fn boot() -> Self {
        let mut s = State::default();
        s.regs.insert(G(0x15_2000), 0x00A0_057F);
        s.regs.insert(C(0x106C), 0x0022_2001);
        s.regs.insert(C(0x100C), 0x0022_2001);
        for r in REPORTING {
            s.regs.insert(r, 0x8000_0000);
        }
        s.regs.insert(G(0x17_1010), 0x8000_4220);
        Self(RefCell::new(s))
    }

    fn get(&self, r: Reg) -> u32 {
        self.0.borrow().regs.get(&r).copied().unwrap_or(0)
    }
}

impl State {
    fn get(&self, r: Reg) -> u32 {
        self.regs.get(&r).copied().unwrap_or(0)
    }

    fn bus_runs(&self) -> bool {
        self.get(G(0x17_1004)) & 0x8000_0001 == 1
    }

    fn domain_on(&self) -> bool {
        self.get(C(0x1540)) >> 31 == 1
    }

    fn check(&mut self, r: Reg) {
        if matches!(r, Reg::Graphics(_)) && !self.bus_runs() {
            self.fatal = Some("the clock controller touched without its bus clock");
        }
    }
}

impl Io for Model {
    fn read(&self, r: Reg) -> u32 {
        let mut s = self.0.borrow_mut();
        s.check(r);
        s.get(r)
    }

    fn write(&self, r: Reg, mut v: u32) {
        let mut s = self.0.borrow_mut();
        s.check(r);
        s.writes.push((r, v));
        if r == C(0x106C) {
            let on = v & 1 == 0 && !s.dead_domain;
            v = (v & 0x7FFF_FFFF) | u32::from(on) << 31;
            s.regs.insert(C(0x1540), if on { 0x8000_1FE0 } else { 0 });
        } else if r == C(0x1120) || r == C(0x117C) {
            // The update bit clears itself.
            v &= !1;
        } else if REPORTING.contains(&r) {
            let needs_domain = r != G(0x17_1004);
            let runs = v & 1 == 1 && s.dead_branch != Some(r) && (!needs_domain || s.domain_on());
            v = (v & 0x7FFF_FFFF) | u32::from(!runs) << 31;
        }
        s.regs.insert(r, v);
    }

    fn delay_us(&self, us: u32) {
        self.0.borrow_mut().waited_us += u64::from(us);
    }
}

#[test]
fn the_sequence_is_the_one_that_ran_on_the_board() {
    let m = Model::boot();
    assert_eq!(up(&m), Ok(()));
    assert_eq!(m.0.borrow().fatal, None);
    let writes = m.0.borrow().writes.clone();
    let expected = [
        (G(0x15_2000), 0x00A1_857F),
        (G(0x17_1004), 0x8000_0001),
        (G(0x17_115C), 1),
        (C(0x106C), 0x0028_2001),
        (C(0x106C), 0x0028_2000),
        (C(0x106C), 0x8028_2800),
        (C(0x1124), 0x602),
        (C(0x1120), 1),
        (C(0x1180), 0x505),
        (C(0x117C), 1),
        (G(0x17_1010), 0x8000_4221),
        (G(0x17_1020), 0x8000_0001),
        (C(0x1170), 1),
        (C(0x109C), 0x8000_0001),
        (C(0x1078), 0x8000_0001),
        (C(0x1098), 0x8000_0001),
        (C(0x1204), 0x8000_0001),
        (C(0x5000), 1),
    ];
    assert_eq!(writes, expected);
    assert!(is_up(&m));
    // Every reporting branch runs.
    for r in REPORTING {
        assert_eq!(m.get(r) >> 31, 0, "{r:?}");
    }
}

#[test]
fn down_is_the_reverse() {
    let m = Model::boot();
    up(&m).unwrap();
    m.0.borrow_mut().writes.clear();
    down(&m);
    let s = m.0.borrow();
    assert_eq!(s.fatal, None);
    let order: Vec<Reg> = s.writes.iter().map(|w| w.0).collect();
    assert_eq!(
        order,
        [
            C(0x5000),
            C(0x1204),
            C(0x1098),
            C(0x1078),
            C(0x109C),
            C(0x1170),
            G(0x17_1020),
            G(0x17_1010),
            C(0x106C),
            G(0x17_115C),
            G(0x17_1004),
            G(0x15_2000),
        ]
    );
    // The switch asks for off and no longer keeps its state; the sources are as at boot.
    assert_eq!(s.get(C(0x106C)) & 0x801, 1);
    assert_eq!(s.get(G(0x15_2000)), 0x00A0_057F);
    assert!(s.waited_us >= 500);
}

#[test]
fn a_domain_that_stays_off_is_given_up() {
    let m = Model::boot();
    m.0.borrow_mut().dead_domain = true;
    assert_eq!(up(&m), Err(Error::Timeout("the always-on power domain")));
    let s = m.0.borrow();
    assert_eq!(s.fatal, None);
    // Asked off again, the bus clocks stopped, no branch or generator touched.
    assert_eq!(s.get(C(0x106C)) & 1, 1);
    assert_eq!(s.get(G(0x17_1004)) & 1, 0);
    assert_eq!(s.get(G(0x15_2000)), 0x00A0_057F);
    assert!(
        !s.writes
            .iter()
            .any(|w| w.0 == C(0x1120) || w.0 == C(0x5000))
    );
    assert!(s.waited_us >= 2000);
}

#[test]
fn a_branch_that_stays_off_takes_the_rest_back() {
    let m = Model::boot();
    m.0.borrow_mut().dead_branch = Some(C(0x1098));
    assert_eq!(up(&m), Err(Error::Timeout("the management unit's clock")));
    let s = m.0.borrow();
    assert_eq!(s.fatal, None);
    for r in [C(0x1098), C(0x1078), C(0x109C), C(0x1170), G(0x17_1010)] {
        assert_eq!(s.get(r) & 1, 0, "{r:?}");
    }
    // Later branches were never enabled.
    assert!(
        !s.writes
            .iter()
            .any(|w| w.0 == C(0x1204) || w.0 == C(0x5000))
    );
    assert_eq!(s.get(C(0x106C)) & 1, 1);
}

#[test]
fn a_bus_clock_that_stays_off_ends_before_the_controller_is_touched() {
    let m = Model::boot();
    m.0.borrow_mut().dead_branch = Some(G(0x17_1004));
    assert_eq!(
        up(&m),
        Err(Error::Timeout("the graphics configuration bus clock"))
    );
    let s = m.0.borrow();
    assert_eq!(s.fatal, None);
    assert!(!s.writes.iter().any(|w| matches!(w.0, Reg::Graphics(_))));
}

#[test]
fn a_controller_of_all_ones_is_absent() {
    let m = Model::boot();
    m.0.borrow_mut().regs.insert(C(0x106C), u32::MAX);
    assert_eq!(up(&m), Err(Error::Absent));
    assert!(!m.0.borrow().writes.iter().any(|w| w.0 == C(0x106C)));
}
