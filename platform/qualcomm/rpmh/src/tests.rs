// SPDX-License-Identifier: BSD-2-Clause
//! A coordinator that answers as the specification says the Radxa Dragon Q8B's does, and the
//! rails of a Command DB with the levels read there.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::vec;
use std::vec::Vec;

use qcom_cmddb::Table;

use crate::bandwidth::{self, Manager, Unknown, commands, halves};
use crate::hw::{self, Command, Error, Io};
use crate::rails::{Rail, Rails, Refused};

const CONTROL: usize = 0xD14;
const IDLE: usize = 0xD18;
const ENABLED: usize = 0xD1C;
const DONE_ENABLE: usize = 0xD00;
const DONE: usize = 0xD04;
const DONE_CLEAR: usize = 0xD08;

/// The first set of the coordinator, which carries a request out when both control bits are
/// written after the enabling one alone.
struct Fake {
    regs: RefCell<BTreeMap<usize, u32>>,
    /// The requests carried out: the commands enabled when each was sent.
    carried: RefCell<Vec<Vec<Command>>>,
    answers: bool,
    takes_control: bool,
    writes: RefCell<Vec<(usize, u32)>>,
}

impl Fake {
    fn new() -> Self {
        let regs = BTreeMap::from([(0, 0x0002_0400), (IDLE, 1)]);
        Self {
            regs: RefCell::new(regs),
            carried: RefCell::new(Vec::new()),
            answers: true,
            takes_control: true,
            writes: RefCell::new(Vec::new()),
        }
    }

    fn get(&self, at: usize) -> u32 {
        self.regs.borrow().get(&at).copied().unwrap_or(0)
    }
}

impl Io for Fake {
    fn read(&self, at: usize) -> u32 {
        self.get(at)
    }

    fn write(&self, at: usize, v: u32) {
        self.writes.borrow_mut().push((at, v));
        match at {
            CONTROL => {
                if !self.takes_control {
                    return;
                }
                let was = self.get(CONTROL);
                if was == 1 << 16 && v == 1 << 16 | 1 << 24 {
                    let enabled = self.get(ENABLED);
                    let commands = (0..16usize)
                        .filter(|j| enabled >> j & 1 != 0)
                        .map(|j| {
                            let slot = 0xD30 + j * 0x14;
                            assert_eq!(self.get(slot), 0x0001_0108);
                            Command {
                                addr: self.get(slot + 4),
                                data: self.get(slot + 8),
                            }
                        })
                        .collect();
                    self.carried.borrow_mut().push(commands);
                    if self.answers && self.get(DONE_ENABLE) & 1 != 0 {
                        self.regs.borrow_mut().insert(DONE, 1);
                    }
                }
            }
            DONE_CLEAR => {
                let now = self.get(DONE) & !v;
                self.regs.borrow_mut().insert(DONE, now);
                return;
            }
            _ => {}
        }
        self.regs.borrow_mut().insert(at, v);
    }

    fn delay_us(&self, _: u32) {}
}

#[test]
fn the_boards_version_is_taken() {
    let f = Fake::new();
    assert_eq!(hw::version(&f), Ok((2, 4)));
    f.regs.borrow_mut().insert(0, 0x0003_0000);
    assert_eq!(hw::version(&f), Err(Error::Version(0x0003_0000)));
    f.regs.borrow_mut().insert(0, u32::MAX);
    assert_eq!(hw::version(&f), Err(Error::Version(u32::MAX)));
}

#[test]
fn a_request_is_sent_and_the_set_left_free() {
    let f = Fake::new();
    let two = [
        Command {
            addr: 0x3_0010,
            data: 5,
        },
        Command {
            addr: 0x3_0080,
            data: 6,
        },
    ];
    assert_eq!(hw::send(&f, &two), Ok(()));
    assert_eq!(*f.carried.borrow(), vec![two.to_vec()]);
    assert_eq!(f.get(CONTROL), 0);
    assert_eq!(f.get(ENABLED), 0);
    assert_eq!(f.get(DONE), 0);
    // And so a second one goes out.
    assert_eq!(hw::send(&f, &two[..1]), Ok(()));
    assert_eq!(f.carried.borrow().len(), 2);
}

#[test]
fn a_set_in_use_is_left_alone() {
    for (at, v) in [(IDLE, 0), (ENABLED, 1), (DONE, 1)] {
        let f = Fake::new();
        f.regs.borrow_mut().insert(at, v);
        let c = Command {
            addr: 0x3_0010,
            data: 5,
        };
        assert_eq!(hw::send(&f, &[c]), Err(Error::Busy));
        assert!(f.writes.borrow().is_empty());
    }
}

#[test]
fn counts_a_set_cannot_hold_are_refused() {
    let f = Fake::new();
    let c = Command { addr: 0, data: 0 };
    assert_eq!(hw::send(&f, &[]), Err(Error::Count));
    assert_eq!(hw::send(&f, &[c; 17]), Err(Error::Count));
    assert!(f.writes.borrow().is_empty());
}

#[test]
fn a_silent_power_manager_ends_the_wait() {
    let mut f = Fake::new();
    f.answers = false;
    let c = Command {
        addr: 0x3_0010,
        data: 5,
    };
    assert_eq!(hw::send(&f, &[c]), Err(Error::Silent));
    // The request is left in the set.
    assert_eq!(f.get(ENABLED), 1);
    assert_eq!(f.get(CONTROL), 1 << 16 | 1 << 24);
}

#[test]
fn a_control_register_that_takes_nothing_ends_the_wait() {
    let mut f = Fake::new();
    f.takes_control = false;
    f.regs.borrow_mut().insert(CONTROL, 1 << 24);
    let c = Command {
        addr: 0x3_0010,
        data: 5,
    };
    assert_eq!(hw::send(&f, &[c]), Err(Error::Stuck));
    assert!(f.carried.borrow().is_empty());
}

/// A Command DB of the specification's layout: one group of rails and one of bus managers.
fn table(rails: &[(&str, u32, &[u16])]) -> Vec<u8> {
    let mut out = vec![0u8; 0x90];
    out[4..8].copy_from_slice(&[0xDB, 0x30, 0x03, 0x0C]);
    let count = u16::try_from(rails.len()).unwrap();
    out[8..10].copy_from_slice(&3u16.to_le_bytes());
    out[12..14].copy_from_slice(&(count * 24).to_le_bytes());
    out[14..16].copy_from_slice(&count.to_le_bytes());
    let mut pool = Vec::new();
    for (name, addr, levels) in rails {
        let mut e = [0u8; 24];
        e[..name.len()].copy_from_slice(name.as_bytes());
        e[16..20].copy_from_slice(&addr.to_le_bytes());
        e[20..22].copy_from_slice(&32u16.to_le_bytes());
        e[22..24].copy_from_slice(&u16::try_from(pool.len()).unwrap().to_le_bytes());
        out.extend_from_slice(&e);
        let mut aux = [0u8; 32];
        for (i, v) in levels.iter().enumerate() {
            aux[2 * i..2 * i + 2].copy_from_slice(&v.to_le_bytes());
        }
        pool.extend_from_slice(&aux);
    }
    out.extend_from_slice(&pool);
    out
}

const MX: &[u16] = &[0, 16, 128, 192, 224, 256, 320, 384, 416, 480];
const MMCX: &[u16] = &[0, 16, 64, 128, 192, 256, 384, 416];

#[test]
fn a_rail_is_raised_by_the_index_of_its_level() {
    let bytes = table(&[("mx.lvl", 0x3_0010, MX), ("mmcx.lvl", 0x3_0080, MMCX)]);
    let mut rails = Rails::new(&Table::new(&bytes).unwrap());
    assert_eq!(rails.asked(Rail::Mx), None);
    let (c, index) = rails.raise(Rail::Mx, 256).unwrap().unwrap();
    assert_eq!(
        (c, index),
        (
            Command {
                addr: 0x3_0010,
                data: 5
            },
            5
        )
    );
    // Nothing is noted until it was sent.
    assert!(rails.raise(Rail::Mx, 256).unwrap().is_some());
    rails.sent(Rail::Mx, index);
    assert_eq!(rails.asked(Rail::Mx), Some(256));
    // The same level and lower ones need nothing; a higher one does.
    assert_eq!(rails.raise(Rail::Mx, 256), Ok(None));
    assert_eq!(rails.raise(Rail::Mx, 128), Ok(None));
    assert_eq!(rails.raise(Rail::Mx, 384).unwrap().unwrap().1, 7);
    // A level between two is the one above.
    assert_eq!(rails.raise(Rail::Mmcx, 300).unwrap().unwrap().0.data, 6);
    assert_eq!(rails.raise(Rail::Mmcx, 417), Err(Refused::NoLevel));
}

#[test]
fn what_is_no_rail_is_never_written() {
    // Listed at a bus manager's address, and not listed at all.
    let bytes = table(&[("mx.lvl", 0x5_0010, MX)]);
    let rails = Rails::new(&Table::new(&bytes).unwrap());
    assert_eq!(rails.raise(Rail::Mx, 256), Err(Refused::NoRail));
    assert_eq!(rails.raise(Rail::Mmcx, 256), Err(Refused::NoRail));
    assert!(rails.known(Rail::Mx).is_none());
}

/// The memory bus's manager as the board's Command DB has it (unit 9,000,000, width 128,
/// clock domain 1), and others made up around it.
fn managers(name: &str) -> Option<Manager> {
    let (addr, unit, width, domain) = match name {
        "MC0" => (0x5_0000, 1_000_000, 4, 0),
        "SH0" => (0x5_0004, 9_000_000, 128, 1),
        "ACV" => (0x5_0008, 1, 1, 0),
        "MM1" => (0x5_0010, 1_000, 32, 2),
        _ => return None,
    };
    Some(Manager {
        addr,
        unit,
        width,
        domain,
    })
}

#[test]
fn a_ports_share_of_a_bandwidth() {
    let sh0 = managers("SH0").unwrap();
    // 1,000 kB/s over 16 bytes and 8 channels at a manager 128 wide: 1,000 on the average,
    // 8,000 at the peak, each less than one step of 9,000 kB/s.
    assert_eq!(halves(1000, 1000, 16, 8, &sh0), (1, 1));
    assert_eq!(halves(0, 0, 16, 8, &sh0), (0, 0));
    assert_eq!(halves(2_403_000, 2_403_000, 16, 8, &sh0), (267, 2136));
    // No more than 14 bits.
    assert_eq!(halves(u64::MAX, u64::MAX, 1, 1, &sh0), (0x3FFF, 0x3FFF));
}

#[test]
fn a_paths_votes_are_one_a_manager_by_clock_domain() {
    let got = commands(bandwidth::VIDEO_MEMORY, 1000, 1000, &managers).unwrap();
    let words: Vec<(u32, u32)> = got.iter().map(|c| (c.addr, c.data)).collect();
    assert_eq!(
        words,
        [
            // Domain 0: the memory controller's, then the mask, which ends it.
            (0x5_0000, 1 << 29 | 1 << 14 | 1),
            (0x5_0008, 1 << 30 | 1 << 29 | 8),
            (0x5_0004, 1 << 30 | 1 << 29 | 1 << 14 | 1),
            // The larger of its two ports: 1,000 kB/s in steps of 1,000.
            (0x5_0010, 1 << 30 | 1 << 29 | 1000 << 14 | 1000),
        ]
    );
    // Nothing carried: no vote is valid, and the mask is clear.
    let none = commands(bandwidth::VIDEO_MEMORY, 0, 0, &managers).unwrap();
    assert!(none.iter().all(|c| c.data & !(1 << 30) == 0));
    assert_eq!(
        commands(bandwidth::VIDEO_REGISTERS, 1000, 1000, &managers),
        Err(Unknown("SH2"))
    );
}

#[test]
fn a_manager_is_read_from_the_command_db() {
    let mut db = table(&[]);
    let t = Table::new(&db).unwrap();
    assert_eq!(Manager::find(&t, "SH0"), None);
    db = table(&[("mx.lvl", 0x3_0010, MX)]);
    let t = Table::new(&db).unwrap();
    // A rail is not a manager.
    assert_eq!(Manager::find(&t, "mx.lvl"), None);
}
