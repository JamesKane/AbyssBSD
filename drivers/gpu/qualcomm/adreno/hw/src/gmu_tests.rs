// SPDX-License-Identifier: BSD-2-Clause
//! The management unit's sequences against a model of it written from the same chapter (02):
//! registers, the two memories its firmware is loaded into, a firmware that reports its start
//! and answers messages, and the ways each of those can fail to happen.

#![allow(clippy::cast_possible_truncation)] // Test data is small.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::vec::Vec;

use crate::gmu::{self, Buffers, Core, Error, Hold, Io, Reg, Start};
use crate::gmu_fw::Buffer;
use crate::hfi::{self, BusResources, Header, Level, Shared};

const U: fn(u32) -> Reg = Reg::Unit;
const QUEUES_AT: u32 = 0x6000_5000;
const LOG_AT: u32 = 0x6000_1000;

#[derive(Default)]
struct State {
    regs: BTreeMap<Reg, u32>,
    writes: Vec<(Reg, u32)>,
    shared: Vec<u32>,
    copies: Vec<(Buffer, u32, usize)>,
    /// The firmware's version word, which loading puts in the data memory.
    running: bool,
    /// Commands the firmware took, by number.
    taken: Vec<u32>,
    /// What does not happen.
    no_wake: bool,
    no_start: bool,
    no_queues: bool,
    /// The command of this number gets no answer, or this error.
    silent: Option<u32>,
    refuse: Option<(u32, u32)>,
    /// An error report and a stale answer come before each answer.
    noisy: bool,
    no_sleep: bool,
    waited_us: u64,
}

struct Model(RefCell<State>);

impl Model {
    fn new() -> Self {
        let m = Self(RefCell::new(State {
            shared: std::vec![0; hfi::BYTES / 4],
            ..State::default()
        }));
        hfi::init(&m, QUEUES_AT);
        m
    }

    fn get(&self, r: Reg) -> u32 {
        self.0.borrow().regs.get(&r).copied().unwrap_or(0)
    }

    fn writes(&self) -> Vec<(Reg, u32)> {
        self.0.borrow().writes.clone()
    }

    fn wrote(&self, r: Reg, v: u32) -> bool {
        self.0.borrow().writes.contains(&(r, v))
    }

    fn set(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.0.borrow_mut());
    }
}

impl State {
    /// The firmware reads the command ring and answers in the response ring.
    fn serve(&mut self) {
        let (cmd_hdr, rsp_hdr) = (6usize, 18usize);
        let (cmd_ring, rsp_ring) = (1024usize, 2048usize);
        let mut read = self.shared[cmd_hdr + 10] as usize;
        let write = self.shared[cmd_hdr + 11] as usize;
        while read != write {
            let h = Header(self.shared[cmd_ring + read]);
            self.taken.push(h.id());
            read = (read + h.words() as usize).next_multiple_of(4) % 1024;
            if self.silent == Some(h.id()) {
                continue;
            }
            let mut out = Vec::new();
            if self.noisy {
                out.extend([100 | 4 << 8 | 1 << 16, 7, 0, 0]);
                out.extend([126 | 3 << 8 | 1 << 16, 0xFFE << 20, 0, hfi_pad()]);
            }
            let error = self
                .refuse
                .filter(|&(id, _)| id == h.id())
                .map_or(0, |(_, e)| e);
            out.extend([126 | 3 << 8 | 1 << 16, h.0, error, hfi_pad()]);
            let mut w = self.shared[rsp_hdr + 11] as usize;
            for v in out {
                self.shared[rsp_ring + w] = v;
                w = (w + 1) % 1024;
            }
            self.shared[rsp_hdr + 11] = w as u32;
            *self.regs.entry(U(0x1_4648)).or_default() |= 1;
        }
        self.shared[cmd_hdr + 10] = read as u32;
    }
}

const fn hfi_pad() -> u32 {
    0xFAFA_FAFA
}

impl Shared for Model {
    fn read(&self, word: usize) -> u32 {
        self.0.borrow().shared[word]
    }
    fn write(&self, word: usize, value: u32) {
        self.0.borrow_mut().shared[word] = value;
    }
    fn barrier(&self) {}
}

impl Buffers for Model {
    fn copy(&self, which: Buffer, at: u32, data: &[u8]) {
        self.0.borrow_mut().copies.push((which, at, data.len()));
    }
}

impl Io for Model {
    fn read(&self, r: Reg) -> u32 {
        let s = self.0.borrow();
        match r {
            // The sequencer rests once it was woken.
            Reg::Sequencer(0x0404) => 0,
            Reg::Sequencer(0x0D18 | 0x0FB8 | 0x1258 | 0x14F8) => 1,
            _ => s.regs.get(&r).copied().unwrap_or(0),
        }
    }

    fn write(&self, r: Reg, v: u32) {
        let mut s = self.0.borrow_mut();
        s.writes.push((r, v));
        match r {
            // Sleep and wake requests, and their acknowledgements.
            Reg::Unit(0x2_4C1C) => {
                let asleep = v == 1 && !s.no_sleep;
                let state = s.regs.entry(Reg::Sequencer(0x0010)).or_default();
                *state = *state & !(1 << 16) | u32::from(asleep) << 16;
                let woke = v == 2 && !s.no_wake;
                s.regs.insert(U(0x2_4C20), u32::from(woke) << 1);
            }
            // The processor leaves reset: the firmware reports its start.
            Reg::Unit(0x1_4000) => {
                let loaded = s.regs.contains_key(&U(0x3000));
                s.running = v == 0 && loaded && !s.no_start;
                if s.running {
                    let new = s.regs.get(&U(0x0_AFE0)).copied().unwrap_or(0) > 0x2001_0004;
                    s.regs
                        .insert(U(0x1_4070), if new { 0x0000_0100 } else { 0xBABE_FACE });
                }
            }
            Reg::Unit(0x1_4618) => {
                let up = s.running && !s.no_queues;
                s.regs.insert(U(0x1_4600), u32::from(up));
            }
            // Requests by interrupt bit.
            Reg::Unit(0x1_4650) => {
                if s.running {
                    if v & 1 != 0 {
                        s.serve();
                    }
                    let acks = (v >> 30 & 1) << 31 | (v >> 28 & 1) << 30;
                    *s.regs.entry(U(0x1_4648)).or_default() |= acks;
                }
            }
            Reg::Unit(0x1_4644) => {
                *s.regs.entry(U(0x1_4648)).or_default() &= !v;
            }
            Reg::Unit(0x2_4C10) => {
                *s.regs.entry(U(0x2_4C14)).or_default() &= !v;
            }
            // The core's bus acknowledges a halt.
            Reg::Core(0xF114) => {
                s.regs.insert(Reg::Core(0xF118), v);
            }
            Reg::Core(0x58) => {
                s.regs.insert(Reg::Core(0x5C), v);
            }
            _ => {
                s.regs.insert(r, v);
            }
        }
    }

    fn barrier(&self) {}

    fn delay_us(&self, us: u32) {
        self.0.borrow_mut().waited_us += u64::from(us);
    }
}

/// An image: instruction memory, data memory with the version word, cached code, and a block
/// for nowhere.
fn image(version: u32) -> Vec<u8> {
    let mut f = Vec::new();
    let mut block = |addr: u32, data: &[u8]| {
        for w in [addr, data.len() as u32, 0, 0] {
            f.extend(w.to_le_bytes());
        }
        f.extend(data);
    };
    block(0, &[0x11; 8]);
    block(0x1000_4000 + 0x3FE0, &version.to_le_bytes());
    block(0x4000, &[0x22; 100]);
    block(0x6000_0000, &[0x33; 6]);
    block(0x6040_0000, &[0x44; 8]);
    f
}

const CORE: [Level; 2] = [
    Level { vote: 0, khz: 0 },
    Level {
        vote: 0x0040_0201,
        khz: 270_000,
    },
];
const UNIT: [Level; 2] = [
    Level { vote: 0, khz: 0 },
    Level {
        vote: 0x0040_0202,
        khz: 200_000,
    },
];

fn params(image: &[u8]) -> Start<'_> {
    Start {
        image,
        queues_at: QUEUES_AT,
        log_at: LOG_AT,
        core_levels: &CORE,
        unit_levels: &UNIT,
        bus: BusResources {
            memory: [0x5_0004, 0x5_0000, 0x5_00AC],
            config: 0x5_003C,
        },
    }
}

#[test]
fn setup_programs_the_sequencer_in_order_and_sleeps() {
    let m = Model::new();
    gmu::setup(&m).unwrap();
    let w = m.writes();
    assert_eq!(w.len(), 19 + 2);
    assert_eq!(w[0], (Reg::Sequencer(0x10), 0x0100_0000));
    assert_eq!(w[12], (Reg::Sequencer(0x600), 0xEAAA_E5A0));
    assert_eq!(
        &w[17..],
        &[
            (Reg::Domains(0x1C), 0),
            (Reg::Domains(0), 0x8000_0001),
            (U(0x2_4C1C), 1),
            (U(0x2_4C1C), 0),
        ]
    );

    let m = Model::new();
    m.set(|s| s.no_sleep = true);
    assert_eq!(gmu::setup(&m), Err(Error::Timeout("the sequencer's sleep")));
    // The request is withdrawn all the same, within the limit.
    assert_eq!(m.writes().last(), Some(&(U(0x2_4C1C), 0)));
    assert_eq!(m.0.borrow().waited_us, 10_000);
}

#[test]
fn a_start_loads_the_firmware_and_sends_the_four_messages() {
    for version in [0x2001_0004, 0x4001_0000] {
        let m = Model::new();
        let f = image(version);
        let (mut messages, v) = gmu::start(&m, &m, &m, &params(&f)).unwrap();
        assert_eq!(v.0, version);
        // The instruction memory word by word, the version in the data memory.
        assert_eq!(m.get(U(0x3000)), 0x1111_1111);
        assert_eq!(m.get(U(0x3004)), 0x1111_1111);
        assert_eq!(m.get(U(0x0_AFE0)), version);
        // The cached code and the scratch block are copied; the block for the third buffer is not.
        assert_eq!(
            m.0.borrow().copies,
            [(Buffer::Icache, 0, 100), (Buffer::Dummy, 0, 6)]
        );
        assert_eq!(m.get(U(0x1_4614)), QUEUES_AT);
        assert_eq!(m.get(U(0x1_4400)), LOG_AT | 3);
        assert_eq!(m.get(U(0x1_4608)), 0x0609_0000);
        assert_eq!(m.get(U(0x1_43A0)), 0xF11);
        assert_eq!(m.get(U(0x1_4300)), 0x09C4_0400);
        assert_eq!(m.get(U(0x2_4C18)), 0xFFFF_FFD6);
        assert_eq!(m.0.borrow().taken, [4, 3, 14, 10]);
        // The wake request is withdrawn before the firmware is loaded.
        let w = m.writes();
        let at = |x: (Reg, u32)| w.iter().position(|&y| y == x).unwrap();
        assert!(at((U(0x2_4C1C), 0)) < at((U(0x3000), 0x1111_1111)));
        // The processor is released only after everything it reads at its start is written.
        let released = w.iter().rposition(|&y| y == (U(0x1_4000), 0)).unwrap();
        assert!(w[..released].contains(&(U(0x1_4000), 1)));
        assert_eq!(w[released - 1], (U(0x1_4404), 0));
        assert!(at((U(0x1_43A0), 0xF11)) < released);
        // No hysteresis register is written.
        assert!(!w.iter().any(|&(r, _)| r == U(0x1_4304) || r == U(0x1_4308)));

        gmu::unmask(&m);
        assert_eq!(m.get(U(0x1_464C)), 0xFF7F_FFFF);
        gmu::set_level(&m, &m, &mut messages, 1).unwrap();
        assert_eq!(m.0.borrow().taken.last(), Some(&30));
    }
}

#[test]
fn a_start_that_fails_leaves_the_unit_asleep_and_silent() {
    type Break = fn(&mut State);
    let cases: [(Break, Error); 5] = [
        (|s| s.no_wake = true, Error::Timeout("the sequencer's wake")),
        (
            |s| s.no_start = true,
            Error::Timeout("the firmware's start"),
        ),
        (|s| s.no_queues = true, Error::Timeout("the message queues")),
        (|s| s.silent = Some(3), Error::Timeout("an answer")),
        (|s| s.refuse = Some((14, 9)), Error::Refused(14, 9)),
    ];
    for (break_it, want) in cases {
        let m = Model::new();
        m.set(break_it);
        let f = image(0x2001_0004);
        assert_eq!(gmu::start(&m, &m, &m, &params(&f)).err(), Some(want));
        let w = m.writes();
        assert_eq!(
            &w[w.len() - 5..],
            &[
                (U(0x2_4C18), u32::MAX),
                (U(0x1_464C), u32::MAX),
                (U(0x1_4000), 1),
                (U(0x2_4C1C), 1),
                (U(0x2_4C1C), 0),
            ]
        );
        // A wait ends: none is longer than the longest limit.
        assert!(m.0.borrow().waited_us <= 1_000_000 + 20_000, "{want:?}");
    }
    // An image that is none fails before the processor is touched.
    let m = Model::new();
    let mut f = image(1);
    f.truncate(20);
    assert!(matches!(
        gmu::start(&m, &m, &m, &params(&f)),
        Err(Error::Image(_))
    ));
    assert!(!m.wrote(U(0x1_4000), 0));
    // A unit without power.
    let m = Model::new();
    let f = image(u32::MAX);
    assert_eq!(
        gmu::start(&m, &m, &m, &params(&f)).err(),
        Some(Error::Absent)
    );
    assert!(!m.wrote(U(0x1_4000), 0));
}

#[test]
fn reports_and_stale_answers_are_passed_over() {
    let m = Model::new();
    m.set(|s| s.noisy = true);
    let f = image(0x2001_0004);
    let (messages, _) = gmu::start(&m, &m, &m, &params(&f)).unwrap();
    assert_eq!((messages.faults, messages.stale), (4, 4));
}

#[test]
fn holds_are_requested_acknowledged_and_released() {
    let m = Model::new();
    // A unit that does not run acknowledges nothing.
    assert_eq!(
        gmu::hold(&m, Hold::Core),
        Err(Error::Timeout("the unit's acknowledgement"))
    );
    let f = image(0x2001_0004);
    gmu::start(&m, &m, &m, &params(&f)).unwrap();
    let before = m.writes().len();
    gmu::hold(&m, Hold::Core).unwrap();
    gmu::release(&m, Hold::Core);
    gmu::hold(&m, Hold::Counter).unwrap();
    gmu::release(&m, Hold::Counter);
    assert_eq!(
        &m.writes()[before..],
        &[
            (U(0x1_4650), 1 << 30),
            (U(0x1_4644), 1 << 31),
            (U(0x1_4650), 1 << 31),
            (U(0x1_4650), 1 << 28),
            (U(0x1_4644), 1 << 30),
            (U(0x1_4650), 1 << 29),
        ]
    );
    assert_eq!(m.get(U(0x1_4648)) >> 30, 0);
}

#[test]
fn a_stop_has_the_unit_slumber_and_the_sequencer_sleep() {
    let m = Model::new();
    let f = image(0x2001_0004);
    let (mut messages, _) = gmu::start(&m, &m, &m, &params(&f)).unwrap();
    let before = m.writes().len();
    gmu::stop(&m, &m, &mut messages, Core::Started).unwrap();
    assert_eq!(m.0.borrow().taken.last(), Some(&33));
    let w = m.writes()[before..].to_vec();
    assert_eq!(
        &w[..4],
        &[
            (Reg::Core(0xF114), 1),
            (Reg::Core(0xF114), 2),
            (Reg::Core(0xF114), 0),
            (U(0x1_4100), 0),
        ]
    );
    assert_eq!(
        &w[w.len() - 5..],
        &[
            (U(0x2_4C40), 0),
            (U(0x2_4C18), u32::MAX),
            (U(0x1_464C), u32::MAX),
            (U(0x2_4C1C), 1),
            (U(0x2_4C1C), 0),
        ]
    );
    // Both rings are empty again.
    for header in [6, 18] {
        assert_eq!(
            (Shared::read(&m, header + 10), Shared::read(&m, header + 11)),
            (0, 0)
        );
    }

    // One already in slumber is only put to sleep.
    let m = Model::new();
    m.set(|s| {
        s.regs.insert(U(0x1_43B0), 0xF);
    });
    gmu::stop(&m, &m, &mut gmu::Messages::default(), Core::Started).unwrap();
    assert!(!m.writes().iter().any(|&(r, _)| matches!(r, Reg::Core(_))));

    // One that does not answer is reported, for the forced way.
    let m = Model::new();
    let (mut messages, _) = gmu::start(&m, &m, &m, &params(&f)).unwrap();
    m.set(|s| s.silent = Some(33));
    assert_eq!(
        gmu::stop(&m, &m, &mut messages, Core::Started),
        Err(Error::Timeout("an answer"))
    );
    let before = m.writes().len();
    gmu::force_off(&m, &m, Core::Hung);
    let w = m.writes()[before..].to_vec();
    assert_eq!(w[0], (U(0x1_430C), 0));
    let reset = w.iter().position(|&x| x == (U(0x1_4000), 1)).unwrap();
    assert_eq!(&w[reset - 2..reset], &[(U(0x2_4C50), 7), (U(0x2_4C40), 0)]);
    assert_eq!(
        &w[reset + 1..],
        &[
            (Reg::Core(0x58), 1),
            (Reg::Core(0xF114), 1),
            (Reg::Core(0xF114), 2),
            (Reg::Core(0xF114), 0),
            (Reg::Core(0x10C), 1),
        ]
    );
}

#[test]
fn a_core_never_started_is_not_touched() {
    let m = Model::new();
    let f = image(0x2001_0004);
    let (mut messages, _) = gmu::start(&m, &m, &m, &params(&f)).unwrap();
    gmu::stop(&m, &m, &mut messages, Core::Untouched).unwrap();
    assert_eq!(m.0.borrow().taken.last(), Some(&33));
    gmu::force_off(&m, &m, Core::Untouched);
    assert_eq!(m.writes().last(), Some(&(U(0x1_4000), 1)));
    assert!(!m.writes().iter().any(|&(r, _)| matches!(r, Reg::Core(_))));
}

#[test]
fn alarms_are_acknowledged_as_read() {
    let m = Model::new();
    m.set(|s| {
        s.regs
            .insert(U(0x2_4C14), gmu::AO_WATCHDOG | gmu::AO_BUS_ERROR);
        s.regs.insert(U(0x1_4648), gmu::TO_HOST_FAULT);
    });
    assert_eq!(gmu::take_alarms(&m), 0x21);
    assert_eq!(m.get(U(0x2_4C14)), 0);
    assert_eq!(gmu::take_events(&m), 1 << 23);
    assert_eq!(m.get(U(0x1_4648)), 0);
    // A unit without power reports nothing, and is not written.
    m.set(|s| {
        s.regs.insert(U(0x2_4C14), u32::MAX);
        s.writes.clear();
    });
    assert_eq!(gmu::take_alarms(&m), 0);
    assert!(m.writes().is_empty());
}
