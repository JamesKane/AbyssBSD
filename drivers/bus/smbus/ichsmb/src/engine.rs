// SPDX-License-Identifier: BSD-2-Clause
//! The controller's transfers, by its registers and interrupts alone.
//!
//! [`Engine::start`] writes a transfer's registers and starts it;
//! [`Engine::interrupt`] carries it on, a byte at a time for a block, until
//! [`Engine::take`] has its result.
//!
//! Two things differ from FreeBSD's `ichsmb`. A transfer the firmware is
//! running is left alone ([`SmbError::Busy`]), and the status it left is
//! cleared before ours starts, so that its completion is not taken for
//! ours. And a transfer that did not end in time is stopped
//! ([`Engine::kill`]): the controller would otherwise still be at it when
//! the next one starts.
//!
//! Behavior reference: sys/dev/ichsmb/ichsmb.c.

use smbus::{Address, Block, Reply, Request, SmbError};

/// The I/O registers (`ichsmb_reg.h`).
pub mod reg {
    /// Host status: write 1 to clear.
    pub const STATUS: u16 = 0x00;
    /// Host control.
    pub const CONTROL: u16 = 0x02;
    /// The command byte.
    pub const COMMAND: u16 = 0x03;
    /// The target's address and the direction.
    pub const ADDRESS: u16 = 0x04;
    /// The first data byte; a block's count.
    pub const DATA0: u16 = 0x05;
    /// The second data byte.
    pub const DATA1: u16 = 0x06;
    /// A block's bytes, one after another.
    pub const BLOCK: u16 = 0x07;
    /// Auxiliary control.
    pub const AUX_CONTROL: u16 = 0x0d;

    /// `STATUS`: a byte of a block was sent or came.
    pub const BYTE_DONE: u8 = 0x80;
    /// `STATUS`: software's lock on the controller, which a read takes.
    pub const IN_USE: u8 = 0x40;
    /// `STATUS`: a target asks for attention.
    pub const ALERT: u8 = 0x20;
    /// `STATUS`: the transfer was killed.
    pub const FAILED: u8 = 0x10;
    /// `STATUS`: lost the bus to another host.
    pub const BUS_ERROR: u8 = 0x08;
    /// `STATUS`: no target answered, or it stopped answering.
    pub const DEVICE_ERROR: u8 = 0x04;
    /// `STATUS`: the transfer is complete.
    pub const COMPLETE: u8 = 0x02;
    /// `STATUS`: a transfer is running.
    pub const BUSY: u8 = 0x01;

    /// `CONTROL`: start.
    pub const START: u8 = 0x40;
    /// `CONTROL`: the next byte of the block is its last.
    pub const LAST_BYTE: u8 = 0x20;
    /// `CONTROL`: stop the transfer.
    pub const KILL: u8 = 0x02;
    /// `CONTROL`: interrupt.
    pub const INTERRUPT: u8 = 0x01;

    /// `AUX_CONTROL`: a block goes through a 32-byte buffer.
    pub const BUFFER_32: u8 = 0x02;
}

/// `CONTROL`'s protocols.
mod protocol {
    pub(super) const QUICK: u8 = 0x00;
    pub(super) const BYTE: u8 = 0x04;
    pub(super) const BYTE_DATA: u8 = 0x08;
    pub(super) const WORD_DATA: u8 = 0x0c;
    pub(super) const PROCESS_CALL: u8 = 0x10;
    pub(super) const BLOCK: u8 = 0x14;
}

/// The controller's byte-wide registers.
pub trait Ports {
    /// Reads the register at `offset`.
    fn read(&self, offset: u16) -> u8;
    /// Writes the register at `offset`.
    fn write(&self, offset: u16, v: u8);
}

/// What a completed transfer's reply is read from.
#[derive(Clone, Copy, Debug)]
enum Answer {
    None,
    Byte,
    Word,
    /// The bytes collected on the way.
    Collected,
}

/// The transfer that is running.
#[derive(Debug)]
struct Run {
    protocol: u8,
    answer: Answer,
    /// A block that goes byte by byte: which way, and how far it is.
    block: Option<Bytes>,
    killed: bool,
}

/// A block that goes byte by byte.
#[derive(Debug)]
struct Bytes {
    write: bool,
    data: [u8; 32],
    count: usize,
    index: usize,
}

#[derive(Debug)]
enum State {
    Idle,
    Running(Run),
    Done(Result<Reply, SmbError>),
}

/// What an interrupt was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Not this controller's.
    Stray,
    /// Its own, with the transfer still to end, or none running.
    Progress,
    /// The transfer ended.
    Finished,
}

/// One controller.
#[derive(Debug)]
pub struct Engine {
    buffer: bool,
    state: State,
}

impl Engine {
    /// An idle controller; `buffer` says whether it has the 32-byte buffer.
    #[must_use]
    pub const fn new(buffer: bool) -> Self {
        Self {
            buffer,
            state: State::Idle,
        }
    }

    /// Clears what the status holds from before the driver.
    pub fn reset(&mut self, p: &dyn Ports) {
        p.write(reg::STATUS, 0xff);
        self.state = State::Idle;
    }

    /// Turns the 32-byte buffer off, which firmware may have left on: the
    /// blocks here go byte by byte.
    fn no_buffer(&self, p: &dyn Ports) {
        if self.buffer {
            let v = p.read(reg::AUX_CONTROL);
            p.write(reg::AUX_CONTROL, v & !reg::BUFFER_32);
        }
    }

    /// Starts `r` with the target at `a`.
    pub fn start(&mut self, p: &dyn Ports, a: Address, r: &Request) -> Result<(), SmbError> {
        let status = p.read(reg::STATUS);
        if status & reg::BUSY != 0 {
            return Err(SmbError::Busy);
        }
        p.write(reg::STATUS, status & !(reg::IN_USE | reg::ALERT));
        let mut block = None;
        let (protocol, answer) = match *r {
            Request::QuickWrite => {
                p.write(reg::ADDRESS, a.write());
                (protocol::QUICK, Answer::None)
            }
            Request::QuickRead => {
                p.write(reg::ADDRESS, a.read());
                (protocol::QUICK, Answer::None)
            }
            Request::SendByte(byte) => {
                p.write(reg::ADDRESS, a.write());
                p.write(reg::COMMAND, byte);
                (protocol::BYTE, Answer::None)
            }
            Request::ReceiveByte => {
                p.write(reg::ADDRESS, a.read());
                (protocol::BYTE, Answer::Byte)
            }
            Request::WriteByte { command, byte } => {
                p.write(reg::ADDRESS, a.write());
                p.write(reg::COMMAND, command);
                p.write(reg::DATA0, byte);
                (protocol::BYTE_DATA, Answer::None)
            }
            Request::WriteWord { command, word } => {
                p.write(reg::ADDRESS, a.write());
                p.write(reg::COMMAND, command);
                write_word(p, word);
                (protocol::WORD_DATA, Answer::None)
            }
            Request::ReadByte { command } => {
                p.write(reg::ADDRESS, a.read());
                p.write(reg::COMMAND, command);
                (protocol::BYTE_DATA, Answer::Byte)
            }
            Request::ReadWord { command } => {
                p.write(reg::ADDRESS, a.read());
                p.write(reg::COMMAND, command);
                (protocol::WORD_DATA, Answer::Word)
            }
            Request::ProcessCall { command, word } => {
                p.write(reg::ADDRESS, a.write());
                p.write(reg::COMMAND, command);
                write_word(p, word);
                (protocol::PROCESS_CALL, Answer::Word)
            }
            Request::BlockWrite { command, ref data } => {
                self.no_buffer(p);
                p.write(reg::ADDRESS, a.write());
                p.write(reg::COMMAND, command);
                p.write(reg::DATA0, data.count());
                p.write(reg::BLOCK, data.bytes()[0]);
                let mut bytes = [0; 32];
                bytes[..data.bytes().len()].copy_from_slice(data.bytes());
                block = Some(Bytes {
                    write: true,
                    data: bytes,
                    count: data.bytes().len(),
                    index: 1,
                });
                (protocol::BLOCK, Answer::None)
            }
            Request::BlockRead { command } => {
                self.no_buffer(p);
                p.write(reg::ADDRESS, a.read());
                p.write(reg::COMMAND, command);
                block = Some(Bytes {
                    write: false,
                    data: [0; 32],
                    count: 0,
                    index: 0,
                });
                (protocol::BLOCK, Answer::Collected)
            }
        };
        self.state = State::Running(Run {
            protocol,
            answer,
            block,
            killed: false,
        });
        p.write(reg::CONTROL, reg::START | reg::INTERRUPT | protocol);
        Ok(())
    }

    /// The interrupt's work. The line may be shared.
    pub fn interrupt(&mut self, p: &dyn Ports) -> Event {
        let mut event = Event::Stray;
        // Bounded, for a controller that never lets its status go.
        for _ in 0..16 {
            let status = p.read(reg::STATUS) & !(reg::IN_USE | reg::BUSY | reg::ALERT);
            if status == 0 {
                return event;
            }
            event = Event::Progress;
            if let State::Running(run) = &mut self.state
                && let Some(r) = run.step(p, status)
            {
                self.state = State::Done(r);
                p.write(reg::STATUS, status);
                return Event::Finished;
            }
            p.write(reg::STATUS, status);
        }
        event
    }

    /// Whether the transfer has ended.
    #[must_use]
    pub fn finished(&self) -> bool {
        matches!(self.state, State::Done(_))
    }

    /// The ended transfer's result; [`SmbError::Timeout`] for one that has
    /// not ended, which [`Engine::kill`] must then stop.
    pub fn take(&mut self) -> Result<Reply, SmbError> {
        match core::mem::replace(&mut self.state, State::Idle) {
            State::Done(r) => r,
            State::Idle | State::Running(_) => Err(SmbError::Timeout),
        }
    }

    /// Stops what the controller is doing, without an interrupt.
    /// [`Engine::killed`] follows once it has had time to.
    pub fn kill(&mut self, p: &dyn Ports) {
        self.state = State::Idle;
        p.write(reg::CONTROL, reg::KILL);
    }

    /// Ends [`Engine::kill`]: the controller is ready for the next.
    pub fn killed(&mut self, p: &dyn Ports) {
        p.write(reg::CONTROL, 0);
        let status = p.read(reg::STATUS);
        p.write(reg::STATUS, status & !(reg::IN_USE | reg::ALERT));
    }
}

fn write_word(p: &dyn Ports, word: u16) {
    let [low, high] = word.to_le_bytes();
    p.write(reg::DATA0, low);
    p.write(reg::DATA1, high);
}

impl Run {
    /// Carries the transfer on by what `status` reports; its result if it
    /// has ended.
    fn step(&mut self, p: &dyn Ports, status: u8) -> Option<Result<Reply, SmbError>> {
        if self.killed {
            // Lets the kill bit go.
            p.write(reg::CONTROL, reg::INTERRUPT);
        }
        if status & reg::FAILED != 0 {
            return Some(Err(SmbError::Aborted));
        }
        if status & reg::BUS_ERROR != 0 {
            return Some(Err(SmbError::Collision));
        }
        if status & reg::DEVICE_ERROR != 0 {
            return Some(Err(SmbError::NoAck));
        }
        if status & reg::BYTE_DONE != 0
            && let Some(b) = &mut self.block
            && !b.step(p, self.protocol)
        {
            self.killed = true;
        }
        (status & reg::COMPLETE != 0).then(|| {
            // Intel's controllers report every byte of a block; QEMU's
            // gives the last one with the completion alone.
            if let Some(b) = &mut self.block
                && !b.write
                && b.index + 1 == b.count
            {
                let _ = b.step(p, self.protocol);
            }
            self.reply(p)
        })
    }

    /// The completed transfer's reply.
    fn reply(&self, p: &dyn Ports) -> Result<Reply, SmbError> {
        Ok(match self.answer {
            Answer::None => Reply::None,
            Answer::Byte => Reply::Byte(p.read(reg::DATA0)),
            Answer::Word => {
                Reply::Word(u16::from_le_bytes([p.read(reg::DATA0), p.read(reg::DATA1)]))
            }
            Answer::Collected => {
                let whole = self.block.as_ref().filter(|b| b.index == b.count);
                let data = whole.map(|b| &b.data[..b.index]);
                Reply::Block(data.and_then(Block::new).ok_or(SmbError::Bus)?)
            }
        })
    }
}

impl Bytes {
    /// A byte went or came: on to the next. False if the target gave a
    /// count no block has, and the transfer was killed.
    fn step(&mut self, p: &dyn Ports, protocol: u8) -> bool {
        if self.write {
            if self.index < self.count {
                p.write(reg::BLOCK, self.data[self.index]);
                self.index += 1;
            }
            return true;
        }
        if self.index == 0 {
            // The count came with the first byte.
            let n = usize::from(p.read(reg::DATA0));
            if n == 0 || n > self.data.len() {
                p.write(reg::CONTROL, reg::KILL | reg::INTERRUPT);
                return false;
            }
            self.count = n;
        }
        if self.index < self.count {
            self.data[self.index] = p.read(reg::BLOCK);
            self.index += 1;
            if self.index + 1 == self.count {
                p.write(reg::CONTROL, reg::LAST_BYTE | reg::INTERRUPT | protocol);
            }
        }
        true
    }
}
