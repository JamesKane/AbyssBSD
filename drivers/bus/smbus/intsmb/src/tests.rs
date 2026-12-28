// SPDX-License-Identifier: BSD-2-Clause
//! Where chipsets put the controller, and transfers against a model of it
//! with one target on its bus: 256 bytes.

use alloc::vec::Vec;
use core::cell::RefCell;

use smbus::Block;

use super::*;

/// The target's address: a DDR5 module's hub.
const TARGET: u8 = 0xa0;

#[derive(Default)]
struct Chip {
    regs: [u8; 16],
    memory: Vec<u8>,
    /// The block's bytes, and which is next.
    block: Vec<u8>,
    next: usize,
    /// Looks at the status until the transfer is seen to run, and to end.
    lag: u32,
    run: u32,
    /// The status it will end with.
    end: u8,
    hung: bool,
    /// Never shows that it ran.
    silent: bool,
    fail: u8,
    slept: u32,
    kills: u32,
}

struct Model(RefCell<Chip>);

impl Model {
    fn new() -> Self {
        Self(RefCell::new(Chip {
            memory: (0..=255).collect(),
            ..Chip::default()
        }))
    }
}

impl Chip {
    fn start(&mut self, control: u8) {
        assert_eq!(self.regs[0], 0, "started over old status");
        (self.lag, self.run) = (2, 4);
        self.end = self.outcome(control);
        if self.silent {
            (self.lag, self.run, self.end) = (0, 0, 0);
        }
    }

    fn outcome(&mut self, control: u8) -> u8 {
        if self.fail != 0 {
            return self.fail;
        }
        let [_, _, _, command, address, data0, data1, ..] = self.regs;
        if address & !1 != TARGET {
            return reg::ERROR;
        }
        let (read, at) = (address & 1 != 0, usize::from(command));
        match control & 0x1c {
            0x04 if read => self.regs[5] = self.memory[0],
            0x00 | 0x04 => {}
            0x08 if read => self.regs[5] = self.memory[at],
            0x08 => self.memory[at] = data0,
            0x0c if read => self.regs[5..7].copy_from_slice(&self.memory[at..at + 2]),
            0x0c => self.memory[at..at + 2].copy_from_slice(&[data0, data1]),
            0x14 if read => {
                self.regs[5] = self.memory[at];
                self.block = self.memory[at + 1..].to_vec();
            }
            0x14 => {
                let n = usize::from(data0);
                assert_eq!(self.block.len(), n, "the count is not the bytes'");
                self.memory[at] = data0;
                self.memory[at + 1..=at + n].copy_from_slice(&self.block[..n]);
            }
            p => panic!("protocol {p:#x}"),
        }
        reg::COMPLETE
    }
}

impl Registers for Model {
    fn read(&self, offset: u16) -> u8 {
        let c = &mut *self.0.borrow_mut();
        match offset {
            reg::STATUS if c.lag > 0 => {
                c.lag -= 1;
                0
            }
            reg::STATUS if c.run > 0 => {
                if !c.hung {
                    c.run -= 1;
                }
                if c.run == 0 {
                    c.regs[0] = c.end;
                }
                c.regs[0] | reg::BUSY
            }
            reg::CONTROL => {
                c.next = 0;
                c.regs[2]
            }
            reg::BLOCK => {
                c.next += 1;
                c.block[c.next - 1]
            }
            _ => c.regs[usize::from(offset)],
        }
    }

    fn write(&self, offset: u16, v: u8) {
        let c = &mut *self.0.borrow_mut();
        match offset {
            reg::STATUS => c.regs[0] &= !v,
            reg::CONTROL if v & reg::KILL != 0 => {
                assert_eq!(v & reg::START, 0);
                c.kills += 1;
                (c.hung, c.run) = (false, 0);
                c.regs[0] = reg::FAILED;
            }
            reg::CONTROL => {
                c.regs[2] = v & !reg::START;
                if v & reg::START != 0 {
                    c.start(v);
                }
            }
            reg::BLOCK => {
                c.block.truncate(c.next);
                c.block.push(v);
                c.next += 1;
            }
            _ => c.regs[usize::from(offset)] = v,
        }
    }

    fn spin(&self) {}

    fn sleep(&self) {
        self.0.borrow_mut().slept += 1;
    }
}

fn run(m: &Model, address: u8, r: &Request) -> Result<Reply, SmbError> {
    engine::transfer(m, Address::new(address.into()).unwrap(), r)
}

#[test]
fn bytes_and_words() {
    let m = Model::new();
    // The slave part's and the reserved bits stay.
    m.0.borrow_mut().regs[2] = 0x81;
    let go = |r| run(&m, TARGET, &r);
    assert_eq!(go(Request::QuickWrite), Ok(Reply::None));
    assert_eq!(go(Request::QuickRead), Ok(Reply::None));
    assert_eq!(go(Request::SendByte(3)), Ok(Reply::None));
    assert_eq!(go(Request::ReceiveByte), Ok(Reply::Byte(0)));
    let command = 0x40;
    assert_eq!(go(Request::ReadByte { command }), Ok(Reply::Byte(0x40)));
    assert_eq!(go(Request::ReadWord { command }), Ok(Reply::Word(0x4140)));
    let word = 0xbeef;
    assert_eq!(go(Request::WriteWord { command, word }), Ok(Reply::None));
    assert_eq!(go(Request::ReadWord { command }), Ok(Reply::Word(word)));
    let byte = 0x5a;
    assert_eq!(go(Request::WriteByte { command, byte }), Ok(Reply::None));
    assert_eq!(go(Request::ReadWord { command }), Ok(Reply::Word(0xbe5a)));
    assert_eq!(
        go(Request::ProcessCall { command, word }),
        Err(SmbError::Unsupported)
    );
    assert_eq!(m.0.borrow().regs[2] & reg::KEEP, 0x80);
}

#[test]
fn blocks() {
    let m = Model::new();
    for n in [1_u8, 2, 31, 32] {
        let command = n;
        let want: Vec<u8> = (n + 1..=n + n).collect();
        let data = Block::new(&want).unwrap();
        assert_eq!(
            run(&m, TARGET, &Request::BlockRead { command }),
            Ok(Reply::Block(data))
        );
        // At a place of its own, and back.
        let r = Request::BlockWrite {
            command: 0x80,
            data,
        };
        assert_eq!(run(&m, TARGET, &r), Ok(Reply::None));
        assert_eq!(
            run(&m, TARGET, &Request::BlockRead { command: 0x80 }),
            Ok(Reply::Block(data))
        );
    }
    // Counts no block has.
    for command in [0, 33, 255] {
        m.0.borrow_mut().memory[usize::from(command)] = command;
        assert_eq!(
            run(&m, TARGET, &Request::BlockRead { command }),
            Err(SmbError::Bus)
        );
    }
}

#[test]
fn errors_end_the_transfer() {
    let m = Model::new();
    let r = Request::ReadByte { command: 1 };
    assert_eq!(run(&m, 0x30, &r), Err(SmbError::NoAck));
    m.0.borrow_mut().fail = reg::COLLISION;
    assert_eq!(run(&m, TARGET, &r), Err(SmbError::Collision));
    m.0.borrow_mut().fail = reg::FAILED;
    assert_eq!(run(&m, TARGET, &r), Err(SmbError::Aborted));
    m.0.borrow_mut().fail = 0;
    assert_eq!(run(&m, TARGET, &r), Ok(Reply::Byte(1)));
}

#[test]
fn the_firmwares_transfer_is_left_alone() {
    let m = Model::new();
    let r = Request::ReadByte { command: 8 };
    m.0.borrow_mut().regs[0] = reg::BUSY;
    m.0.borrow_mut().regs[8] = 7;
    assert_eq!(run(&m, TARGET, &r), Err(SmbError::Busy));
    assert_eq!(m.0.borrow().regs[8], 7, "wrote to a busy controller");
    // What an earlier one left is cleared (the model checks at the start).
    m.0.borrow_mut().regs[0] = reg::COMPLETE | reg::ERROR;
    assert_eq!(run(&m, TARGET, &r), Ok(Reply::Byte(8)));
}

#[test]
fn a_transfer_that_hangs_is_killed() {
    let m = Model::new();
    let r = Request::ReadByte { command: 8 };
    m.0.borrow_mut().hung = true;
    assert_eq!(run(&m, TARGET, &r), Err(SmbError::Timeout));
    assert_eq!(m.0.borrow().kills, 1);
    assert!(m.0.borrow().slept < 300);
    assert_eq!(run(&m, TARGET, &r), Ok(Reply::Byte(8)));
}

#[test]
fn one_that_is_never_seen_to_run_ends_as_on_freebsd() {
    let m = Model::new();
    m.0.borrow_mut().silent = true;
    assert_eq!(run(&m, TARGET, &Request::QuickWrite), Ok(Reply::None));
    assert!(m.0.borrow().slept < 40);
}

/// A controller that is gone reads all ones.
#[test]
fn a_missing_controller_is_busy() {
    struct Gone;
    impl Registers for Gone {
        fn read(&self, _: u16) -> u8 {
            0xff
        }
        fn write(&self, _: u16, _: u8) {
            panic!("a write");
        }
        fn spin(&self) {}
        fn sleep(&self) {}
    }
    let a = Address::new(0xa0).unwrap();
    assert_eq!(
        engine::transfer(&Gone, a, &Request::ReceiveByte),
        Err(SmbError::Busy)
    );
}

#[test]
fn each_revision_has_its_generation() {
    let amd = |device, revision| generation(0x1022, device, revision);
    // The X870E's, as stock FreeBSD reads it.
    assert_eq!(amd(0x790b, 0x71), Some(Generation::Fch51));
    assert_eq!(amd(0x790b, 0x51), Some(Generation::Fch51));
    assert_eq!(amd(0x790b, 0x50), Some(Generation::Fch41));
    assert_eq!(amd(0x790b, 0x49), Some(Generation::Fch41));
    assert_eq!(amd(0x790b, 0x48), Some(Generation::Sb8));
    assert_eq!(amd(0x780b, 0x41), Some(Generation::Fch41));
    assert_eq!(amd(0x780b, 0x40), Some(Generation::Sb8));
    assert_eq!(generation(0x1d94, 0x790b, 0x51), Some(Generation::Fch41));
    assert_eq!(generation(0x1002, 0x4385, 0x40), Some(Generation::Sb8));
    // An SB700.
    assert_eq!(generation(0x1002, 0x4385, 0x3d), None);
    assert_eq!(generation(0x8086, 0x7113, 0), None);
}

#[test]
fn the_chipset_says_where_the_controller_is() {
    let pm = |set: &'static [(u8, u8)]| move |i| set.iter().find(|r| r.0 == i).map_or(0, |r| r.1);
    let sb8 = |v| locate(Generation::Sb8, pm(v));
    assert_eq!(sb8(&[(0x2c, 0x01), (0x2d, 0x0b)]), Some(Place::Port(0xb00)));
    assert_eq!(sb8(&[(0x2c, 0x00), (0x2d, 0x0b)]), None);
    let fch = |v| locate(Generation::Fch41, pm(v));
    assert_eq!(fch(&[(0, 0x10), (1, 0x0b)]), Some(Place::Port(0xb00)));
    assert_eq!(fch(&[(0, 0xef), (1, 0x0b)]), None);
    let new = |v| locate(Generation::Fch51, pm(v));
    assert_eq!(new(&[(0, 0x10)]), Some(Place::Memory(0xfed8_0a00)));
    assert_eq!(new(&[(0, 0)]), None);
}
