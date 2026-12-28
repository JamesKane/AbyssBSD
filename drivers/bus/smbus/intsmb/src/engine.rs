// SPDX-License-Identifier: BSD-2-Clause
//! The controller's transfers, by its registers alone.
//!
//! Two things differ from FreeBSD's `intsmb`. The wait for a transfer's end
//! sleeps instead of reading the status without a pause. And a transfer that
//! does not end in time is stopped: the controller would otherwise still be
//! at it when the next one starts.
//!
//! Behavior reference: sys/dev/intpm/intpm.c, intpmreg.h.

use smbus::{Address, Block, Reply, Request, SmbError};

/// The registers (`PIIX4_SMB*`).
pub mod reg {
    /// Host status: write 1 to clear.
    pub const STATUS: u16 = 0x00;
    /// Host control. Reading it starts a block's bytes over.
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
    /// The controller's part as a target.
    pub const SLAVE_CONTROL: u16 = 0x08;
    /// How many registers there are.
    pub const COUNT: u16 = 0x10;

    /// `STATUS`: the transfer was stopped.
    pub const FAILED: u8 = 0x10;
    /// `STATUS`: lost the bus to another host.
    pub const COLLISION: u8 = 0x08;
    /// `STATUS`: no target answered, or it stopped answering.
    pub const ERROR: u8 = 0x04;
    /// `STATUS`: the transfer is complete.
    pub const COMPLETE: u8 = 0x02;
    /// `STATUS`: a transfer is running.
    pub const BUSY: u8 = 0x01;
    /// `STATUS`: all that says a transfer has ended.
    pub const ENDED: u8 = FAILED | COLLISION | ERROR | COMPLETE;

    /// `CONTROL`: start.
    pub const START: u8 = 0x40;
    /// `CONTROL`: stop the transfer.
    pub const KILL: u8 = 0x02;
    /// `CONTROL`: the bits that are not a transfer's.
    pub const KEEP: u8 = 0xe0;
}

/// `CONTROL`'s protocols.
mod protocol {
    pub(super) const QUICK: u8 = 0x00;
    pub(super) const BYTE: u8 = 0x04;
    pub(super) const BYTE_DATA: u8 = 0x08;
    pub(super) const WORD_DATA: u8 = 0x0c;
    pub(super) const BLOCK: u8 = 0x14;
}

/// How long a started transfer has to show that it runs: this many short
/// waits, then this many long ones.
const START_SPINS: u32 = 100;
const START_SLEEPS: u32 = 30;
/// How many long waits it has to end. The slowest, a block of 32 bytes at
/// 10 kHz, takes some 40 ms.
const END_SLEEPS: u32 = 250;

/// The controller's byte-wide registers, and the waits between looks at
/// them.
pub trait Registers {
    /// Reads the register at `offset`.
    fn read(&self, offset: u16) -> u8;
    /// Writes the register at `offset`.
    fn write(&self, offset: u16, v: u8);
    /// Busy-waits a few microseconds.
    fn spin(&self);
    /// Sleeps a millisecond.
    fn sleep(&self);
}

/// Runs `r` with the target at `a`, to its end. One at a time.
///
/// # Errors
///
/// [`SmbError::Busy`] if the firmware is using the controller; else what
/// ended the transfer.
pub fn transfer(p: &dyn Registers, a: Address, r: &Request) -> Result<Reply, SmbError> {
    if matches!(r, Request::ProcessCall { .. }) {
        return Err(SmbError::Unsupported);
    }
    if p.read(reg::STATUS) & reg::BUSY != 0 {
        return Err(SmbError::Busy);
    }
    p.write(reg::SLAVE_CONTROL, 0);
    p.write(reg::STATUS, reg::ENDED);
    let protocol = set_up(p, a, r);
    let kept = p.read(reg::CONTROL) & reg::KEEP;
    p.write(reg::CONTROL, kept | protocol | reg::START);
    finish(p)?;
    answer(p, r)
}

/// Writes all of `r` but its start; its protocol.
fn set_up(p: &dyn Registers, a: Address, r: &Request) -> u8 {
    let command = |address, command| {
        p.write(reg::ADDRESS, address);
        p.write(reg::COMMAND, command);
    };
    match *r {
        Request::QuickWrite => {
            p.write(reg::ADDRESS, a.write());
            protocol::QUICK
        }
        Request::QuickRead => {
            p.write(reg::ADDRESS, a.read());
            protocol::QUICK
        }
        Request::SendByte(byte) => {
            command(a.write(), byte);
            protocol::BYTE
        }
        Request::ReceiveByte => {
            p.write(reg::ADDRESS, a.read());
            protocol::BYTE
        }
        Request::WriteByte { command: c, byte } => {
            command(a.write(), c);
            p.write(reg::DATA0, byte);
            protocol::BYTE_DATA
        }
        Request::ReadByte { command: c } => {
            command(a.read(), c);
            protocol::BYTE_DATA
        }
        Request::WriteWord { command: c, word } | Request::ProcessCall { command: c, word } => {
            let [low, high] = word.to_le_bytes();
            command(a.write(), c);
            p.write(reg::DATA0, low);
            p.write(reg::DATA1, high);
            protocol::WORD_DATA
        }
        Request::ReadWord { command: c } => {
            command(a.read(), c);
            protocol::WORD_DATA
        }
        Request::BlockWrite {
            command: c,
            ref data,
        } => {
            // Starts the bytes over.
            p.read(reg::CONTROL);
            command(a.write(), c);
            data.bytes().iter().for_each(|&b| p.write(reg::BLOCK, b));
            p.write(reg::DATA0, data.count());
            protocol::BLOCK
        }
        Request::BlockRead { command: c } => {
            command(a.read(), c);
            protocol::BLOCK
        }
    }
}

/// Waits for the transfer's end.
fn finish(p: &dyn Registers) -> Result<(), SmbError> {
    // It may not be busy yet, and one that failed at once may not have been
    // seen busy at all.
    let begun = || p.read(reg::STATUS) & (reg::BUSY | reg::ENDED) != 0;
    let mut waits = 0;
    while !begun() && waits < START_SPINS + START_SLEEPS {
        if waits < START_SPINS {
            p.spin();
        } else {
            p.sleep();
        }
        waits += 1;
    }
    for _ in 0..END_SLEEPS {
        let status = p.read(reg::STATUS);
        if status & reg::BUSY == 0 {
            return result(status);
        }
        p.sleep();
    }
    let kept = p.read(reg::CONTROL) & reg::KEEP & !reg::START;
    p.write(reg::CONTROL, kept | reg::KILL);
    p.sleep();
    p.write(reg::CONTROL, kept);
    p.write(reg::STATUS, reg::ENDED);
    Err(SmbError::Timeout)
}

/// What an ended transfer's status says (`intsmb_error`).
fn result(status: u8) -> Result<(), SmbError> {
    if status & reg::FAILED != 0 {
        Err(SmbError::Aborted)
    } else if status & reg::COLLISION != 0 {
        Err(SmbError::Collision)
    } else if status & reg::ERROR != 0 {
        Err(SmbError::NoAck)
    } else {
        Ok(())
    }
}

/// What the completed `r` brought.
fn answer(p: &dyn Registers, r: &Request) -> Result<Reply, SmbError> {
    Ok(match r {
        Request::ReceiveByte | Request::ReadByte { .. } => Reply::Byte(p.read(reg::DATA0)),
        Request::ReadWord { .. } => {
            Reply::Word(u16::from_le_bytes([p.read(reg::DATA0), p.read(reg::DATA1)]))
        }
        Request::BlockRead { .. } => {
            let mut bytes = [0; 32];
            let n = usize::from(p.read(reg::DATA0));
            // A count no block has: the target's fault.
            let bytes = bytes.get_mut(..n).ok_or(SmbError::Bus)?;
            // Starts the bytes over.
            p.read(reg::CONTROL);
            bytes.fill_with(|| p.read(reg::BLOCK));
            Reply::Block(Block::new(bytes).ok_or(SmbError::Bus)?)
        }
        _ => Reply::None,
    })
}
