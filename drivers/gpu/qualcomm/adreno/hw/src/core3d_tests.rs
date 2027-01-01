// SPDX-License-Identifier: BSD-2-Clause
//! The ring and the core's start against a model written from the same chapter (03): a command
//! processor that takes packets once it is started, checks their headers, stays in secure mode
//! until the zap shader is authenticated, and the ways each step can fail to happen.

#![allow(clippy::cast_possible_truncation)] // Test addresses are split by hand.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::vec::Vec;

use crate::core3d::{self as core, Addresses, Error, Secure};
use crate::gmu::{self, Io, Reg};
use crate::ring::{self, Buffer, Full, Memory, Ring, Table};

const fn c(word: u32) -> Reg {
    Reg::Core(word * 4)
}
const TO_UNIT_SET: Reg = Reg::Unit(0x1_4650);
const TO_HOST: Reg = Reg::Unit(0x1_4648);
const AT: Addresses = Addresses {
    microcode: 0x1_0000_0010_0000,
    ring: 0x1_0000_0020_0000,
    shadow: 0x1_0000_0030_0000,
};

#[derive(Default)]
struct State {
    regs: BTreeMap<Reg, u32>,
    writes: Vec<(Reg, u32)>,
    ring: Vec<u32>,
    shadow: u32,
    fence: u32,
    /// Where the command processor reads next, and the packets it took.
    read: u32,
    taken: Vec<Vec<u32>>,
    bad_headers: u32,
    zap: bool,
    secure: bool,
    allowed: Option<u8>,
    no_hold: bool,
    absent: bool,
    stuck: bool,
    waited_us: u64,
}

struct Model(RefCell<State>);

impl Model {
    fn new() -> Self {
        Self(RefCell::new(State {
            ring: std::vec![0; ring::WORDS as usize],
            secure: true,
            ..State::default()
        }))
    }

    fn get(&self, r: Reg) -> u32 {
        self.0.borrow().regs.get(&r).copied().unwrap_or(0)
    }

    fn position(&self, r: Reg) -> Option<usize> {
        self.0.borrow().writes.iter().position(|&(w, _)| w == r)
    }

    /// The command processor: takes whole packets up to the write pointer.
    fn run(s: &mut State, write: u32) {
        if s.regs.get(&c(0x0808)) != Some(&1) || s.stuck {
            return;
        }
        while s.read != write {
            let header = s.ring[s.read as usize];
            let count = match header >> 28 {
                4 => header & 0x7F,
                7 => header & 0x7FFF,
                _ => {
                    s.bad_headers += 1;
                    0
                }
            };
            let packet: Vec<u32> = (0..=count)
                .map(|i| s.ring[((s.read + i) % ring::WORDS) as usize])
                .collect();
            s.read = (s.read + count + 1) % ring::WORDS;
            if packet[0] == ring::command(ring::CP_SET_SECURE_MODE, 1) {
                if !s.zap {
                    // Without the authenticated image it never leaves, and takes no more.
                    s.stuck = true;
                    return;
                }
                s.secure = false;
            }
            if packet[0] == ring::command(ring::CP_EVENT_WRITE, 4) {
                s.fence = packet[4];
            }
            s.taken.push(packet);
        }
        s.shadow = s.read;
    }
}

impl Io for Model {
    fn read(&self, r: Reg) -> u32 {
        let s = self.0.borrow();
        if s.absent && matches!(r, Reg::Core(_)) {
            return u32::MAX;
        }
        if r == TO_HOST && !s.no_hold {
            return 1 << 31;
        }
        s.regs.get(&r).copied().unwrap_or(0)
    }

    fn write(&self, r: Reg, v: u32) {
        let mut s = self.0.borrow_mut();
        s.writes.push((r, v));
        s.regs.insert(r, v);
        if r == c(0x0807) {
            Self::run(&mut s, v);
        }
    }

    fn barrier(&self) {}

    fn delay_us(&self, us: u32) {
        self.0.borrow_mut().waited_us += u64::from(us);
    }
}

impl Memory for Model {
    fn write(&self, index: u32, value: u32) {
        self.0.borrow_mut().ring[index as usize] = value;
    }
    fn shadow(&self) -> u32 {
        self.0.borrow().shadow
    }
    fn set_shadow(&self, value: u32) {
        let mut s = self.0.borrow_mut();
        s.shadow = value;
        s.read = value;
    }
    fn fence(&self) -> u32 {
        self.0.borrow().fence
    }
    fn set_fence(&self, value: u32) {
        self.0.borrow_mut().fence = value;
    }
    fn barrier(&self) {}
}

/// The secure world, as the model's.
struct World<'a>(&'a Model, bool);

impl Secure for World<'_> {
    fn allow_table_switches(&mut self, bank: u8) {
        self.0.0.borrow_mut().allowed = Some(bank);
    }
    fn load_zap(&mut self) {
        self.0.0.borrow_mut().zap = self.1;
    }
}

#[test]
fn headers_carry_odd_parity() {
    assert_eq!(ring::command(ring::CP_SET_SECURE_MODE, 1), 0x70E6_0001);
    assert_eq!(ring::command(ring::CP_ME_INIT, 8), 0x70C8_0008);
    assert_eq!(ring::register_write(0x0885, 1), 0x4808_8501);
}

#[test]
fn a_submission_is_laid_out_as_the_chapter_has_it() {
    let book = 0x1_0000_0040_0000;
    let buffers = [Buffer {
        at: 0x1_2345_6000,
        words: 100,
    }];
    let plain = ring::submission(70, book, None, &buffers);
    // Counters into record 70 mod 64 = 6, fields one and three.
    let record = book + 0x10 + 6 * 32;
    assert_eq!(
        plain[..8],
        [
            ring::command(ring::CP_REG_TO_MEM, 3),
            0x4008_0400,
            record as u32,
            (record >> 32) as u32,
            ring::command(ring::CP_REG_TO_MEM, 3),
            0x4008_0980,
            (record + 16) as u32,
            (record >> 32) as u32,
        ]
    );
    assert_eq!(
        plain[12..16],
        [
            ring::command(ring::CP_INDIRECT_BUFFER, 3),
            0x2345_6000,
            1,
            100
        ]
    );
    assert_eq!(plain[18], (record + 8) as u32);
    assert_eq!(plain[22], (record + 24) as u32);
    assert_eq!(
        plain[24..],
        [
            0x4808_8501,
            70,
            ring::command(ring::CP_EVENT_WRITE, 4),
            0x8000_0004,
            (book + 4) as u32,
            (book >> 32) as u32,
            70,
        ]
    );

    let table = Table {
        root: 0x1_7AEB_3000,
        context: 9,
    };
    let switched = ring::submission(70, book, Some(table), &buffers);
    assert_eq!(switched.len(), plain.len() + 26);
    assert_eq!(
        switched[..2],
        [ring::command(ring::CP_SET_PROTECTED_MODE, 1), 0]
    );
    assert_eq!(switched[2..4], [ring::register_write(0x050E, 1), 1]);
    assert_eq!(
        switched[4..9],
        [
            ring::command(ring::CP_SMMU_TABLE_UPDATE, 4),
            0x7AEB_3000,
            1,
            0,
            0
        ]
    );
    assert_eq!(
        switched[9..15],
        [
            ring::command(ring::CP_MEM_WRITE, 5),
            (book + 0x810) as u32,
            (book >> 32) as u32,
            0x7AEB_3000,
            1,
            9
        ]
    );
    assert_eq!(
        switched[15..17],
        [ring::command(ring::CP_EVENT_WRITE, 1), 49]
    );
    assert_eq!(
        switched[17..24],
        [
            ring::command(ring::CP_WAIT_REG_MEM, 6),
            3,
            0x050F,
            0,
            1,
            1,
            0
        ]
    );
    assert_eq!(
        switched[24..26],
        [ring::command(ring::CP_SET_PROTECTED_MODE, 1), 1]
    );
    assert_eq!(switched[26..], plain[..]);
}

#[test]
fn the_ring_wraps_and_refuses_what_does_not_fit() {
    let m = Model::new();
    let mut r = Ring::default();
    r.restart(&m);
    assert_eq!(r.free(&m), ring::WORDS - 1);
    assert!(r.drained(&m));
    let most = std::vec![ring::command(0x10, 0); ring::WORDS as usize - 2];
    r.put(&m, &most).unwrap();
    assert_eq!(r.free(&m), 1);
    assert_eq!(r.put(&m, &[1, 2]), Err(Full));
    assert_eq!(r.write_pointer(), ring::WORDS - 2);
    // The command processor takes them; the next packet goes round the end.
    m.set_shadow(ring::WORDS - 2);
    r.put(&m, &[ring::command(0x10, 3), 7, 8, 9]).unwrap();
    assert_eq!(r.write_pointer(), 2);
    assert_eq!(m.0.borrow().ring[..2], [8, 9]);
    // A read pointer from outside the ring does not make room that is not there.
    m.set_shadow(u32::MAX);
    assert!(r.free(&m) < ring::WORDS);
}

#[test]
fn fences_compare_in_wrapping_arithmetic() {
    let m = Model::new();
    m.set_fence(5);
    assert!(Ring::finished(&m, 5));
    assert!(Ring::finished(&m, 4));
    assert!(!Ring::finished(&m, 6));
    m.set_fence(2);
    assert!(Ring::finished(&m, u32::MAX - 1));
    assert!(!Ring::finished(&m, 3));

    // A fence ahead of what the host gave out is taken back at a start.
    let mut r = Ring::default();
    r.sequence = 10;
    m.set_fence(12);
    r.restart(&m);
    assert_eq!(m.fence(), 10);
    m.set_fence(8);
    r.restart(&m);
    assert_eq!(m.fence(), 8);
    assert_eq!(r.next_sequence(), 11);
}

#[test]
fn the_core_starts_and_leaves_secure_mode() {
    let m = Model::new();
    let mut r = Ring::default();
    r.loaded = Some(3);
    core::start(&m, &mut r, &m, &AT, &mut World(&m, true)).unwrap();

    let s = m.0.borrow();
    assert_eq!(s.taken, [ring::me_init(), ring::leave_secure_mode()]);
    assert_eq!(s.bad_headers, 0);
    assert!(!s.secure);
    assert_eq!(s.allowed, Some(0));
    assert_eq!(r.loaded, None);
    // The hold comes before anything of the core's, its release after everything.
    assert_eq!(s.writes[0], (TO_UNIT_SET, 1 << 30));
    assert_eq!(s.writes.last(), Some(&(TO_UNIT_SET, 1 << 31)));
    drop(s);

    assert_eq!(m.get(c(0x0830)), AT.microcode as u32);
    assert_eq!(m.get(c(0x0831)), (AT.microcode >> 32) as u32);
    assert_eq!(m.get(c(0x0800)), AT.ring as u32);
    assert_eq!(m.get(c(0x0802)), 0x20C);
    assert_eq!(m.get(c(0x0804)), AT.shadow as u32);
    assert_eq!(m.get(c(0x0038)), 0x03D0_E242);
    assert_eq!(m.get(c(0x0844)), 0x6E);
    assert_eq!(m.get(c(0x084F)), 0xB);
    assert_eq!(m.get(c(0x0850)), 0x13FC_0000);
    assert_eq!(m.get(c(0x0871)), 0x7FFC_FC00);
    assert_eq!(m.get(c(0x087F)), 0x8001_1C00);
    assert_eq!(m.position(c(0x0872)), None);
    assert_eq!(m.get(c(0x00AE)), 0x8AA8_AA82);
    assert_eq!(m.get(c(0x011A)), 0x555);
    assert_eq!(m.get(c(0x0E06)), 0x0001_FFFF);
    assert_eq!(m.get(c(0x0011)), 0);
    assert_eq!(m.get(Reg::Unit(0x2_4C38)), 0xFF00_0000);
    assert_eq!(m.get(Reg::Unit(0x1_4104)), 0x20);
    assert_eq!(m.get(Reg::Unit(0x0_0200)), 1);
    // The words of two of the unit's registers, taken as the core's, are not written.
    assert_eq!(m.position(c(0x930A)), None);
    // The ring's registers are written before the command processor starts, the protection
    // before the ring.
    assert!(m.position(c(0x084F)) < m.position(c(0x0800)));
    assert!(m.position(c(0x0800)) < m.position(c(0x0808)));
    assert!(m.position(c(0x0808)) < m.position(c(0x0807)));
}

#[test]
fn clock_gating_already_set_is_left() {
    let m = Model::new();
    m.0.borrow_mut().regs.insert(c(0x00AE), 0x8AA8_AA82);
    let mut r = Ring::default();
    core::start(&m, &mut r, &m, &AT, &mut World(&m, true)).unwrap();
    assert_eq!(m.position(c(0x00B0)), None);
    assert_eq!(m.position(Reg::Unit(0x0_0200)), None);
    assert_eq!(m.get(Reg::Unit(0x2_4C24)), 0x0002_0200);
}

#[test]
fn without_the_hold_the_core_is_not_touched() {
    let m = Model::new();
    m.0.borrow_mut().no_hold = true;
    let mut r = Ring::default();
    let e = core::start(&m, &mut r, &m, &AT, &mut World(&m, true)).unwrap_err();
    assert!(matches!(e, Error::Hold(gmu::Error::Timeout(_))));
    assert!(
        m.0.borrow()
            .writes
            .iter()
            .all(|&(w, _)| !matches!(w, Reg::Core(_)))
    );
}

#[test]
fn a_core_that_reads_all_ones_is_absent() {
    let m = Model::new();
    m.0.borrow_mut().absent = true;
    let mut r = Ring::default();
    let e = core::start(&m, &mut r, &m, &AT, &mut World(&m, true)).unwrap_err();
    assert_eq!(e, Error::Absent);
    assert_eq!(m.0.borrow().writes.last(), Some(&(TO_UNIT_SET, 1 << 31)));
    assert_eq!(m.position(c(0x0808)), None);
}

#[test]
fn without_the_zap_shader_the_start_fails_in_a_second() {
    let m = Model::new();
    let mut r = Ring::default();
    let e = core::start(&m, &mut r, &m, &AT, &mut World(&m, false)).unwrap_err();
    assert_eq!(e, Error::Timeout("the ring to drain"));
    let s = m.0.borrow();
    assert!(s.secure);
    assert!((1_000_000..1_100_000).contains(&s.waited_us));
    assert_eq!(s.writes.last(), Some(&(TO_UNIT_SET, 1 << 31)));
}

#[test]
fn a_busy_core_is_not_idle() {
    let m = Model::new();
    let mut r = Ring::default();
    r.restart(&m);
    m.0.borrow_mut().regs.insert(c(0x0210), 1);
    core::wait_idle(&m, &r, &m).unwrap();
    m.0.borrow_mut().regs.insert(c(0x0210), 2);
    assert_eq!(
        core::wait_idle(&m, &r, &m),
        Err(Error::Timeout("the core to rest"))
    );
    m.0.borrow_mut().regs.insert(c(0x0210), 0);
    m.0.borrow_mut().regs.insert(c(0x0201), core::INT_HANG);
    assert!(core::wait_idle(&m, &r, &m).is_err());
}

#[test]
fn interrupts_are_acknowledged() {
    let m = Model::new();
    assert_eq!(core::take_interrupts(&m), 0);
    assert_eq!(m.position(c(0x0037)), None);
    m.0.borrow_mut()
        .regs
        .insert(c(0x0201), core::INT_FENCE | core::INT_CP_ERROR);
    assert_eq!(
        core::take_interrupts(&m),
        core::INT_FENCE | core::INT_CP_ERROR
    );
    assert_eq!(m.get(c(0x0037)), core::INT_FENCE | core::INT_CP_ERROR);
    m.0.borrow_mut().regs.insert(c(0x0823), 1 << 4);
    m.0.borrow_mut().regs.insert(c(0x0824), 1 << 20 | 0x0800);
    let e = core::command_error(&m);
    assert_eq!((e.status, e.protect), (1 << 4, 1 << 20 | 0x0800));
    m.0.borrow_mut().absent = true;
    assert_eq!(core::take_interrupts(&m), 0);
}
