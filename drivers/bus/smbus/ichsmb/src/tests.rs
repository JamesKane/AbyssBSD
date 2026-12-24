// SPDX-License-Identifier: BSD-2-Clause
//! Transfers against a model of the controller, with one target on its
//! bus: 256 bytes, as the EEPROMs of memory modules are.

use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;

use smbus::Block;

use super::*;

/// The target's address.
const TARGET: u8 = 0xa0;

#[derive(Default)]
struct Chip {
    regs: [u8; 16],
    /// Every `CONTROL` written.
    control: Vec<u8>,
    memory: Vec<u8>,
    /// The bytes on their way in (a read) or collected (a write).
    queue: Vec<u8>,
    /// Bytes of a block still to come or go.
    left: usize,
    /// Reports the last byte of a block read with the completion alone.
    quiet_last: bool,
    /// Never completes anything.
    hung: bool,
    /// Ends every transfer with this status.
    fail: u8,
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
    fn raise(&mut self, bits: u8) {
        self.regs[usize::from(reg::STATUS)] |= bits;
    }

    fn start(&mut self, control: u8) {
        let status = usize::from(reg::STATUS);
        assert_eq!(
            self.regs[status] & !reg::IN_USE,
            0,
            "started over old status"
        );
        if self.hung {
            return self.raise(reg::BUSY);
        }
        if self.fail != 0 {
            return self.raise(self.fail);
        }
        let [_, _, _, command, address, data0, data1, first, ..] = self.regs;
        if address & !1 != TARGET {
            return self.raise(reg::DEVICE_ERROR);
        }
        let (read, at) = (address & 1 != 0, usize::from(command));
        match control & 0x1c {
            0x00 => {}
            0x04 if read => self.regs[5] = self.memory[0],
            0x04 => {}
            0x08 if read => self.regs[5] = self.memory[at],
            0x08 => self.memory[at] = data0,
            0x0c if read => self.regs[5..7].copy_from_slice(&self.memory[at..at + 2]),
            0x0c => self.memory[at..at + 2].copy_from_slice(&[data0, data1]),
            // The call's answer: its word, inverted.
            0x10 => (self.regs[5], self.regs[6]) = (!data0, !data1),
            0x14 if read => {
                assert_eq!(self.regs[usize::from(reg::AUX_CONTROL)] & reg::BUFFER_32, 0);
                let n = self.memory[at];
                self.regs[5] = n;
                self.left = usize::from(n);
                self.queue = self.memory[at + 1..].to_vec();
                self.regs[7] = self.queue.remove(0);
                return self.raise(reg::BYTE_DONE);
            }
            0x14 => {
                assert_eq!(self.regs[usize::from(reg::AUX_CONTROL)] & reg::BUFFER_32, 0);
                self.left = usize::from(data0);
                self.queue = vec![first];
                return self.raise(reg::BYTE_DONE);
            }
            p => panic!("protocol {p:#x}"),
        }
        self.raise(reg::COMPLETE);
    }

    /// The byte's status was cleared: the next one.
    fn next(&mut self) {
        self.left -= 1;
        if self.left == 0 {
            return self.raise(reg::COMPLETE);
        }
        if self.regs[4] & 1 != 0 {
            self.regs[7] = self.queue.remove(0);
            if self.quiet_last && self.left == 1 {
                return self.raise(reg::COMPLETE);
            }
        } else {
            self.queue.push(self.regs[7]);
        }
        self.raise(reg::BYTE_DONE);
    }
}

impl Ports for Model {
    fn read(&self, offset: u16) -> u8 {
        let c = &mut *self.0.borrow_mut();
        match offset {
            // A read takes the lock.
            reg::STATUS => {
                let v = c.regs[0];
                c.regs[0] |= reg::IN_USE;
                v
            }
            _ => c.regs[usize::from(offset)],
        }
    }

    fn write(&self, offset: u16, v: u8) {
        let c = &mut *self.0.borrow_mut();
        match offset {
            reg::STATUS => {
                let was = c.regs[0];
                c.regs[0] = was & !(v & !reg::BUSY);
                if was & v & reg::BYTE_DONE != 0 && c.left > 0 {
                    c.next();
                }
            }
            reg::CONTROL => {
                c.control.push(v);
                c.regs[2] = v & !reg::START;
                if v & reg::KILL != 0 {
                    c.left = 0;
                    c.regs[0] = c.regs[0] & !reg::BUSY | reg::FAILED;
                } else if v & reg::START != 0 {
                    c.start(v);
                }
            }
            _ => c.regs[usize::from(offset)] = v,
        }
    }
}

/// Runs `r` to its end, one interrupt after another.
fn run(m: &Model, e: &mut Engine, address: u8, r: &Request) -> Result<Reply, SmbError> {
    e.start(m, Address::new(address.into()).unwrap(), r)?;
    for _ in 0..40 {
        match e.interrupt(m) {
            Event::Finished => return e.take(),
            Event::Progress => {}
            Event::Stray => break,
        }
    }
    panic!("{r:?} did not end");
}

fn block(b: &[u8]) -> Block {
    Block::new(b).unwrap()
}

#[test]
fn bytes_and_words() {
    let (m, mut e) = (Model::new(), Engine::new(true));
    let mut go = |r| run(&m, &mut e, TARGET, &r);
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
        Ok(Reply::Word(!word))
    );
}

#[test]
fn blocks_go_byte_by_byte() {
    let (m, mut e) = (Model::new(), Engine::new(true));
    // Firmware left the buffer on.
    m.0.borrow_mut().regs[usize::from(reg::AUX_CONTROL)] = reg::BUFFER_32 | 1;
    for n in [1_u8, 2, 31, 32] {
        let command = n;
        let want: Vec<u8> = (n + 1..=n + n).collect();
        m.0.borrow_mut().control.clear();
        assert_eq!(
            run(&m, &mut e, TARGET, &Request::BlockRead { command }),
            Ok(Reply::Block(block(&want)))
        );
        // The last byte is announced before it comes.
        let last = reg::LAST_BYTE | reg::INTERRUPT | 0x14;
        let announced = m.0.borrow().control.contains(&last);
        assert_eq!(announced, n > 1, "{n}");
        let data = block(&want);
        let r = Request::BlockWrite { command, data };
        assert_eq!(run(&m, &mut e, TARGET, &r), Ok(Reply::None));
        assert_eq!(m.0.borrow().queue, want);
    }
    // The rest of the auxiliary register is kept.
    assert_eq!(m.0.borrow().regs[usize::from(reg::AUX_CONTROL)], 1);
}

#[test]
fn a_block_of_a_wrong_length_is_killed() {
    for command in [0, 33] {
        let (m, mut e) = (Model::new(), Engine::new(true));
        assert_eq!(
            run(&m, &mut e, TARGET, &Request::BlockRead { command }),
            Err(SmbError::Aborted)
        );
        // The kill bit is let go, and the next transfer works.
        assert_eq!(m.0.borrow().control.last(), Some(&reg::INTERRUPT));
        assert_eq!(
            run(&m, &mut e, TARGET, &Request::ReadByte { command: 9 }),
            Ok(Reply::Byte(9))
        );
    }
}

#[test]
fn a_last_byte_with_only_the_completion_counts() {
    // As QEMU's controller has it.
    let (m, mut e) = (Model::new(), Engine::new(true));
    m.0.borrow_mut().quiet_last = true;
    for n in [2_u8, 32] {
        let want: Vec<u8> = (n + 1..=n + n).collect();
        assert_eq!(
            run(&m, &mut e, TARGET, &Request::BlockRead { command: n }),
            Ok(Reply::Block(block(&want)))
        );
    }
}

#[test]
fn errors_end_the_transfer() {
    let (m, mut e) = (Model::new(), Engine::new(true));
    let r = Request::ReadByte { command: 1 };
    assert_eq!(run(&m, &mut e, 0x30, &r), Err(SmbError::NoAck));
    m.0.borrow_mut().fail = reg::BUS_ERROR;
    assert_eq!(run(&m, &mut e, TARGET, &r), Err(SmbError::Collision));
    m.0.borrow_mut().fail = 0;
    assert_eq!(run(&m, &mut e, TARGET, &r), Ok(Reply::Byte(1)));
}

#[test]
fn an_interrupt_that_is_not_ours_changes_nothing() {
    let (m, mut e) = (Model::new(), Engine::new(true));
    assert_eq!(e.interrupt(&m), Event::Stray);
    // An alert, the lock, and a running transfer interrupt nobody.
    m.0.borrow_mut().regs[0] = reg::ALERT | reg::IN_USE | reg::BUSY;
    assert_eq!(e.interrupt(&m), Event::Stray);
    // A completion with nothing running, the firmware's: cleared.
    m.0.borrow_mut().regs[0] = reg::COMPLETE;
    assert_eq!(e.interrupt(&m), Event::Progress);
    assert_eq!(e.interrupt(&m), Event::Stray);
    assert!(!e.finished());
}

#[test]
fn the_firmwares_transfers_are_kept_apart() {
    let (m, mut e) = (Model::new(), Engine::new(true));
    let (a, r) = (
        Address::new(0xa0).unwrap(),
        Request::ReadByte { command: 8 },
    );
    m.0.borrow_mut().regs[0] = reg::BUSY;
    assert_eq!(e.start(&m, a, &r), Err(SmbError::Busy));
    // What it left is cleared first (the model checks at the start).
    m.0.borrow_mut().regs[0] = reg::COMPLETE;
    assert_eq!(run(&m, &mut e, TARGET, &r), Ok(Reply::Byte(8)));
}

#[test]
fn a_transfer_that_hangs_is_killed() {
    let (m, mut e) = (Model::new(), Engine::new(true));
    let r = Request::ReadByte { command: 8 };
    m.0.borrow_mut().hung = true;
    e.start(&m, Address::new(0xa0).unwrap(), &r).unwrap();
    assert_eq!(e.interrupt(&m), Event::Stray);
    assert!(!e.finished());
    e.kill(&m);
    e.killed(&m);
    m.0.borrow_mut().hung = false;
    assert_eq!(run(&m, &mut e, TARGET, &r), Ok(Reply::Byte(8)));
}

#[test]
fn the_host_configuration_keeps_what_is_not_ours() {
    // The memory modules' write lock, and a reserved bit.
    assert_eq!(host_configuration(0x90), 0x91);
    assert_eq!(host_configuration(0x17), 0x11);
}

#[test]
fn the_names_are_freebsds() {
    let at = |device| KNOWN.iter().find(|k| k.0 == device).map(|k| k.1);
    assert_eq!(at(0xa323), Some("Cannon Lake"));
    assert_eq!(at(0x2930), Some("82801I (ICH9)"));
    let mut ids: Vec<u16> = KNOWN.iter().map(|k| k.0).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), KNOWN.len());
}
