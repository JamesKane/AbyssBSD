// SPDX-License-Identifier: BSD-2-Clause
//! The graphics SMMU's sequences against a model written from the same chapter (01 §4): the
//! registers as the board left them, a hypervisor that notes every write it would have reset
//! the machine for, and a walk of the tables as the unit would do it.

#![allow(clippy::cast_possible_truncation)] // Test data is small.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::vec::Vec;

use pt::indirect;

use crate::smmu::{
    self, CORE_BANK, Error, Fault, Io, KERNEL_BASE, Map, Tables, UNIT_BANK, Unit, VA_BITS, page,
};

const BANKS_AT: u32 = 0x1_0000;

#[derive(Default)]
struct State {
    regs: BTreeMap<u32, u32>,
    writes: Vec<(u32, u32)>,
    /// A write the hypervisor refuses.
    fatal: Option<&'static str>,
    /// The sync of this status register never ends.
    stuck: Option<u32>,
    /// Faults still to come for bank 0, after each acknowledgement.
    faults: u32,
    tables: BTreeMap<u64, Vec<u64>>,
}

struct Model(RefCell<State>);

impl Model {
    /// As read on the board once the domain was on, with rubbish in the banks.
    fn board() -> Self {
        let mut s = State::default();
        s.regs.insert(0x000, 0x0024_0406);
        s.regs.insert(0x010, 0x1C);
        s.regs.insert(0x020, 0x4C01_7E09);
        s.regs.insert(0x024, 0x3000_0007);
        s.regs.insert(0x028, 0x5511);
        for n in 0..7 {
            let b = BANKS_AT + 0x1000 * n;
            s.regs.insert(b, 0x0A9F_00E0);
            s.regs.insert(b + 0x30, 0xDEAD_BEEF);
            s.regs.insert(b + 0x20, 0x1234_5000);
        }
        Self(RefCell::new(s))
    }

    fn get(&self, at: u32) -> u32 {
        self.0.borrow().regs.get(&at).copied().unwrap_or(0)
    }

    fn writes(&self) -> Vec<(u32, u32)> {
        self.0.borrow().writes.clone()
    }

    fn fatal(&self) -> Option<&'static str> {
        self.0.borrow().fatal
    }

    /// What the unit does with an access of `stream` to `va`: the physical address, or why not.
    fn access(
        &self,
        stream: u16,
        va: u64,
        privileged: bool,
        write: bool,
    ) -> Result<u64, &'static str> {
        let s = self.0.borrow();
        let get = |at: u32| s.regs.get(&at).copied().unwrap_or(0);
        let bank = (0..9)
            .find_map(|m| {
                let smr = get(0x800 + 4 * m);
                let (id, mask) = (smr & 0x7FFF, smr >> 16 & 0x7FFF);
                (smr >> 31 == 1 && (u32::from(stream) ^ id) & !mask == 0)
                    .then(|| get(0xC00 + 4 * m))
            })
            .ok_or("no match")?;
        if bank & 0x3_0000 != 0 {
            return Err("fault entry");
        }
        let b = BANKS_AT + 0x1000 * bank;
        if get(b) & 1 == 0 {
            return Err("bank off");
        }
        let tcr = get(b + 0x30);
        let upper = va >> 48 != 0;
        if upper && va >> 48 != 1 {
            return Err("no such address");
        }
        let root = if upper {
            if tcr & 1 << 23 != 0 {
                return Err("upper half off");
            }
            u64::from(get(b + 0x28)) | u64::from(get(b + 0x2C)) << 32
        } else {
            if tcr & 1 << 7 != 0 {
                return Err("lower half off");
            }
            (u64::from(get(b + 0x20)) | u64::from(get(b + 0x24)) << 32) & indirect::ADDRESS
        };
        let d = indirect::walk(&Mem(&s.tables), root, VA_BITS, va & (KERNEL_BASE - 1));
        if d & 3 != 3 {
            return Err("translation");
        }
        if !privileged && d & 1 << 6 == 0 || write && d & 1 << 7 != 0 {
            return Err("permission");
        }
        Ok(d & indirect::ADDRESS | va & 0xFFF)
    }
}

struct Mem<'a>(&'a BTreeMap<u64, Vec<u64>>);

impl indirect::Tables for Mem<'_> {
    fn alloc(&mut self) -> Option<u64> {
        None
    }
    fn read(&self, table: u64, index: usize) -> u64 {
        self.0.get(&table).map_or(0, |t| t[index])
    }
    fn write(&mut self, _: u64, _: usize, _: u64) {}
}

impl indirect::Tables for Model {
    fn alloc(&mut self) -> Option<u64> {
        let t = &mut self.0.get_mut().tables;
        let pa = 0x1_0000_0000 + 0x1000 * t.len() as u64;
        t.insert(pa, std::vec![0; 512]);
        Some(pa)
    }
    fn read(&self, table: u64, index: usize) -> u64 {
        self.0.borrow().tables[&table][index]
    }
    fn write(&mut self, table: u64, index: usize, desc: u64) {
        self.0.get_mut().tables.get_mut(&table).unwrap()[index] = desc;
    }
}

impl Io for Model {
    fn read(&self, at: u32) -> u32 {
        let s = self.0.borrow();
        if !at.is_multiple_of(4) || at >= 0x2_0000 {
            return u32::MAX;
        }
        if s.stuck == Some(at) {
            return 1;
        }
        s.regs.get(&at).copied().unwrap_or(0)
    }

    fn write(&self, at: u32, v: u32) {
        let mut s = self.0.borrow_mut();
        s.writes.push((at, v));
        let refuse = match at {
            0x000 => Some("the global configuration was written"),
            0x800..0x824 if ![0, 0x8C00_0000, 0x8C00_0001, 0x8C00_0005].contains(&v) => {
                Some("a stream match the hypervisor does not accept")
            }
            0x1000..0x101C if v != 0x0001_F300 => Some("a bank of another type"),
            _ if at >= 0x2_0000 || !at.is_multiple_of(4) => Some("a write outside the unit"),
            _ if (0x2000..BANKS_AT).contains(&at) => {
                Some("a write between the global pages and the banks")
            }
            _ => None,
        };
        if s.fatal.is_none() {
            s.fatal = refuse;
        }
        // Writing a status bit clears it; bank 0 may fault again at once.
        if at == BANKS_AT + 0x58 {
            let now = s.regs.get(&at).copied().unwrap_or(0) & !v;
            let again = if s.faults > 0 && now == 0 && v != 0 {
                s.faults -= 1;
                1 << 1
            } else {
                0
            };
            s.regs.insert(at, now | again);
            return;
        }
        if at == 0x048 {
            let now = s.regs.get(&at).copied().unwrap_or(0) & !v;
            s.regs.insert(at, now);
            return;
        }
        s.regs.insert(at, v);
    }

    fn read64(&self, at: u32) -> u64 {
        u64::from(self.read(at)) | u64::from(self.read(at + 4)) << 32
    }

    fn write64(&self, at: u32, v: u64) {
        // Recorded as its two words, low first.
        self.write(at, v as u32);
        self.write(at + 4, (v >> 32) as u32);
    }

    fn delay_us(&self, _: u32) {}
}

fn unit(m: &Model) -> Unit {
    smmu::identify(m).unwrap()
}

#[test]
fn the_board_unit_is_identified() {
    let m = Model::board();
    let u = unit(&m);
    assert_eq!((u.matches, u.banks, u.banks_at), (9, 7, BANKS_AT));
    // As the firmware's description of it says.
    assert_eq!(u.span(), 0x1_7000);
    assert!(u.span() <= 0x2_0000);
    assert!(m.writes().is_empty());
}

#[test]
fn a_unit_that_is_not_the_boards_is_refused() {
    let set = |at, v| {
        let m = Model::board();
        m.0.borrow_mut().regs.insert(at, v);
        smmu::identify(&m)
    };
    assert_eq!(
        set(0x000, 0x0024_0407),
        Err(Error::Unexpected("the unit is not enabled"))
    );
    assert!(matches!(set(0x020, 0x0401_7E09), Err(Error::Unexpected(_))));
    assert!(matches!(set(0x020, 0x4C01_7E02), Err(Error::Unexpected(_))));
    assert!(matches!(set(0x024, 0xB000_0007), Err(Error::Unexpected(_))));
    assert!(matches!(set(0x024, 0x3000_0001), Err(Error::Unexpected(_))));
    // Without power.
    let m = Model::board();
    for at in [0x000, 0x020, 0x024] {
        m.0.borrow_mut().regs.insert(at, u32::MAX);
    }
    assert_eq!(smmu::identify(&m), Err(Error::Absent));
}

#[test]
fn reset_takes_everything_out_of_use() {
    let m = Model::board();
    let u = unit(&m);
    m.0.borrow_mut().regs.insert(0x048, 0x2);
    smmu::reset(&m, &u).unwrap();
    let w = m.writes();
    // Each match is cleared before its entry is made a fault.
    assert_eq!(
        &w[..4],
        &[(0x800, 0), (0xC00, 0x2_0000), (0x804, 0), (0xC04, 0x2_0000)]
    );
    assert_eq!(w[18], (BANKS_AT, 0));
    assert_eq!(w[19], (BANKS_AT + 0x58, 0xC000_01FE));
    assert_eq!(&w[32..], &[(0x048, 0x2), (0x068, 0), (0x070, 0)]);
    assert_eq!(m.get(0x048), 0);
    assert_eq!(m.fatal(), None);
    // No bank attribute is written.
    assert!(w.iter().all(|&(at, _)| !(0x1000..0x2000).contains(&at)));
    assert_eq!(m.access(0, 0, true, false), Err("no match"));

    m.0.borrow_mut().stuck = Some(0x074);
    assert_eq!(smmu::reset(&m, &u), Err(Error::Timeout));
}

#[test]
fn the_management_units_bank_is_programmed_in_order() {
    let m = Model::board();
    let u = unit(&m);
    smmu::program(&m, &u, UNIT_BANK, Tables::Single(0x1_2345_6000)).unwrap();
    let b = BANKS_AT + 0x1000;
    assert_eq!(
        m.writes(),
        [
            (b, 0),
            (0x1804, 1),
            (0x1004, 0x0001_F300),
            (b + 0x10, 0x0003_8001),
            (b + 0x30, 0x0080_3510),
            (b + 0x34, 1),
            (b + 0x20, 0x2345_6000),
            (b + 0x24, 0x0001_0001),
            (b + 0x38, 0xBBFF_4400),
            (b + 0x3C, 0x0044_F004),
            (b + 0x58, 0xC000_01FE),
            (b, 0x1027),
            (b + 0x610, 1),
            (b + 0x7F0, 0),
        ]
    );
    assert_eq!(m.fatal(), None);
}

#[test]
fn the_cores_bank_has_two_tables() {
    let m = Model::board();
    let u = unit(&m);
    smmu::program(
        &m,
        &u,
        CORE_BANK,
        Tables::Split {
            kernel: 0x8_0000_1000,
        },
    )
    .unwrap();
    let b = BANKS_AT;
    let w = m.writes();
    assert_eq!(
        &w[4..10],
        &[
            (b + 0x30, 0xB510_3590),
            (b + 0x34, 0),
            (b + 0x20, 0),
            (b + 0x24, 0),
            (b + 0x28, 0x0000_1000),
            (b + 0x2C, 0x8),
        ]
    );
    let before = w.len();
    smmu::set_process_table(&m, &u, CORE_BANK, Some(0x9_0000_2000)).unwrap();
    assert_eq!(
        &m.writes()[before..],
        &[
            (b + 0x20, 0x0000_2000),
            (b + 0x24, 0x9),
            (b + 0x30, 0xB510_3510),
            (b + 0x610, 0),
            (b + 0x7F0, 0),
        ]
    );
    smmu::set_process_table(&m, &u, CORE_BANK, None).unwrap();
    assert_eq!(m.get(b + 0x30), 0xB510_3590);
    assert_eq!((m.get(b + 0x20), m.get(b + 0x24)), (0, 0));
    assert_eq!(m.fatal(), None);
}

#[test]
fn what_the_unit_cannot_do_is_refused_before_a_write() {
    let m = Model::board();
    let u = unit(&m);
    for t in [
        Tables::Single(0),
        Tables::Single(0x1800),
        Tables::Single(1 << 36),
        Tables::Split { kernel: 1 << 40 },
    ] {
        assert!(matches!(
            smmu::program(&m, &u, UNIT_BANK, t),
            Err(Error::Unexpected(_))
        ));
    }
    assert!(matches!(
        smmu::program(&m, &u, 7, Tables::Single(0x1000)),
        Err(Error::Unexpected(_))
    ));
    assert!(matches!(
        smmu::set_process_table(&m, &u, 7, None),
        Err(Error::Unexpected(_))
    ));
    assert!(matches!(
        smmu::set_process_table(&m, &u, 0, Some(0x123)),
        Err(Error::Unexpected(_))
    ));
    assert!(m.writes().is_empty());
    m.0.borrow_mut().stuck = Some(BANKS_AT + 0x1000 + 0x7F4);
    assert_eq!(
        smmu::program(&m, &u, UNIT_BANK, Tables::Single(0x1000)),
        Err(Error::Timeout)
    );
}

#[test]
fn the_streams_are_the_three_the_hypervisor_accepts() {
    let m = Model::board();
    let u = unit(&m);
    smmu::reset(&m, &u).unwrap();
    let before = m.writes().len();
    smmu::attach_streams(&m, &u).unwrap();
    assert_eq!(
        &m.writes()[before..],
        &[
            (0xC00, 0),
            (0x800, 0x8C00_0000),
            (0xC04, 0),
            (0x804, 0x8C00_0001),
            (0xC08, 1),
            (0x808, 0x8C00_0005),
        ]
    );
    assert_eq!(m.fatal(), None);

    // A register in use is passed over; with too few left nothing more is attached.
    let m = Model::board();
    m.0.borrow_mut().regs.insert(0x800, 0x8000_0123);
    smmu::attach_streams(&m, &u).unwrap();
    assert_eq!(m.get(0x800), 0x8000_0123);
    assert_eq!((m.get(0x804), m.get(0x80C)), (0x8C00_0000, 0x8C00_0005));
    let m = Model::board();
    for n in 0..7 {
        m.0.borrow_mut().regs.insert(0x800 + 4 * n, 0x8000_0100 + n);
    }
    assert_eq!(smmu::attach_streams(&m, &u), Err(Error::Busy));
}

#[test]
fn each_master_reaches_what_it_was_given() {
    let mut m = Model::board();
    let u = unit(&m);
    smmu::reset(&m, &u).unwrap();
    let (unit_root, kernel_root, process_root) = {
        use indirect::Tables as _;
        (m.alloc().unwrap(), m.alloc().unwrap(), m.alloc().unwrap())
    };
    // The management unit's code, privileged; its log, not.
    let code = page(Map {
        privileged: true,
        cached: false,
        read_only: false,
    });
    let data = page(Map::default());
    indirect::map(
        &mut m,
        unit_root,
        VA_BITS,
        0x4000,
        0x8_1000_0000,
        0x2000,
        code,
    )
    .unwrap();
    indirect::map(
        &mut m,
        unit_root,
        VA_BITS,
        0x6000_1000,
        0x8_2000_0000,
        0x1000,
        data,
    )
    .unwrap();
    // The driver's own buffer for the core, and a process's, read-only.
    let ring = page(Map {
        cached: true,
        ..Map::default()
    });
    let constant = page(Map {
        read_only: true,
        cached: true,
        privileged: false,
    });
    indirect::map(
        &mut m,
        kernel_root,
        VA_BITS,
        0x10_0000,
        0x8_3000_0000,
        0x1000,
        ring,
    )
    .unwrap();
    indirect::map(
        &mut m,
        process_root,
        VA_BITS,
        0x1_0000_0000,
        0x8_4000_0000,
        0x1000,
        constant,
    )
    .unwrap();

    smmu::program(
        &m,
        &u,
        CORE_BANK,
        Tables::Split {
            kernel: kernel_root,
        },
    )
    .unwrap();
    smmu::program(&m, &u, UNIT_BANK, Tables::Single(unit_root)).unwrap();
    smmu::attach_streams(&m, &u).unwrap();
    assert_eq!(m.fatal(), None);

    // The unit, stream 5: it executes as a privileged master.
    assert_eq!(m.access(5, 0x4010, true, false), Ok(0x8_1000_0010));
    assert_eq!(m.access(5, 0x4010, false, false), Err("permission"));
    assert_eq!(m.access(5, 0x6000_1008, false, true), Ok(0x8_2000_0008));
    assert_eq!(m.access(5, 0x6000_3000, false, true), Err("translation"));
    // Nothing of the core's.
    assert_eq!(m.access(5, 0x10_0000, true, false), Err("translation"));
    // The mask takes in the forms of its stream that a narrower one let through as faults.
    assert_eq!(m.access(0x805, 0x4010, true, false), Ok(0x8_1000_0010));
    assert_eq!(m.access(0xC05, 0x4010, true, false), Ok(0x8_1000_0010));
    assert_eq!(m.access(0x1005, 0x4010, true, false), Err("no match"));
    assert_eq!(m.access(0x004, 0x4010, true, false), Err("no match"));

    // The core, streams 0 and 1: the upper half, and no lower one yet.
    for stream in [0, 1] {
        assert_eq!(
            m.access(stream, KERNEL_BASE + 0x10_0004, false, true),
            Ok(0x8_3000_0004)
        );
        assert_eq!(
            m.access(stream, 0x1_0000_0000, false, false),
            Err("lower half off")
        );
    }
    smmu::set_process_table(&m, &u, CORE_BANK, Some(process_root)).unwrap();
    assert_eq!(m.access(0, 0x1_0000_0000, false, false), Ok(0x8_4000_0000));
    assert_eq!(m.access(0, 0x1_0000_0000, false, true), Err("permission"));
    assert_eq!(
        m.access(0, KERNEL_BASE + 0x10_0004, false, true),
        Ok(0x8_3000_0004)
    );
    smmu::set_process_table(&m, &u, CORE_BANK, None).unwrap();
    assert_eq!(
        m.access(0, 0x1_0000_0000, false, false),
        Err("lower half off")
    );

    smmu::reset(&m, &u).unwrap();
    assert_eq!(
        m.access(0, KERNEL_BASE + 0x10_0004, false, true),
        Err("no match")
    );
    assert_eq!(m.fatal(), None);
}

#[test]
fn page_descriptors_are_the_chapters() {
    assert_eq!(page(Map::default()), 0xF47);
    assert_eq!(
        page(Map {
            privileged: true,
            ..Map::default()
        }),
        0xF07
    );
    assert_eq!(
        page(Map {
            cached: true,
            ..Map::default()
        }),
        0xF4B
    );
    assert_eq!(
        page(Map {
            read_only: true,
            cached: true,
            privileged: false
        }),
        0xFCB
    );
    // No address, and no execute-never bit.
    assert_eq!(
        page(Map {
            privileged: true,
            read_only: true,
            cached: true
        }) >> 12,
        0
    );
}

#[test]
fn faults_are_read_until_there_are_none() {
    let m = Model::board();
    let u = unit(&m);
    let b = BANKS_AT;
    {
        let mut s = m.0.borrow_mut();
        s.regs.insert(b + 0x58, 1 << 1);
        s.regs.insert(b + 0x60, 0x0000_5000);
        s.regs.insert(b + 0x64, 0x1);
        s.regs.insert(b + 0x68, 0x13);
        s.regs.insert(b + 0x6C, 0x0000_0207);
        s.regs.insert(b + 0x20, 0x9000_2000);
        s.regs.insert(b + 0x24, 0);
        s.regs.insert(0x1400, 0x0003_0001);
        s.faults = 2;
    }
    let mut seen = Vec::new();
    smmu::take_faults(&m, &u, CORE_BANK, &mut |f| seen.push(f));
    assert_eq!(seen.len(), 3);
    assert_eq!(
        seen[0],
        Fault {
            status: 2,
            address: 0x1_0000_5000,
            write: true,
            source: 7,
            stream: 1,
            table: 0x9000_2000,
        }
    );
    assert_eq!(seen[0].kind(), "no translation");
    assert_eq!(m.get(b + 0x58), 0);

    // One that never stops is silenced after sixteen rounds.
    m.0.borrow_mut().faults = 1000;
    m.0.borrow_mut().regs.insert(b + 0x58, 1 << 3);
    let mut n = 0;
    smmu::take_faults(&m, &u, CORE_BANK, &mut |_| n += 1);
    assert_eq!(n, 16);
    assert_eq!(m.writes().last(), Some(&(b + 0x58, 0xC000_01FE)));

    // A unit that lost its power reports nothing.
    m.0.borrow_mut().regs.insert(b + 0x58, u32::MAX);
    smmu::take_faults(&m, &u, CORE_BANK, &mut |_| {
        panic!("a fault from a dead unit")
    });

    smmu::report_faults(&m, &u, UNIT_BANK);
    assert_eq!(m.get(b + 0x1000), 0x1067);
}
