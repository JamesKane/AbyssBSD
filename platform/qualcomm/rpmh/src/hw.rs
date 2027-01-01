// SPDX-License-Identifier: BSD-2-Clause
//! The coordinator's registers, without hardware: one request of up to sixteen writes, sent
//! at once and waited for (specification chapter 03 §4).

/// The coordinator's registers, and time.
pub trait Io {
    fn read(&self, at: usize) -> u32;
    fn write(&self, at: usize, v: u32);
    fn delay_us(&self, us: u32);
}

/// The registers of the voter the operating system is (the devicetree's `drv-2`).
pub const WINDOW: usize = 0x1_0000;

/// The voter's version: the major number in bits 23 to 16, the minor in bits 15 to 8.
const ID: usize = 0;
/// The only major version whose register layout this is.
const MAJOR: u32 = 2;

/// The sets of commands begin here: three registers for all of them, then each set's own.
const SETS: usize = 0xD00;
const DONE_ENABLE: usize = SETS;
const DONE: usize = SETS + 0x4;
const DONE_CLEAR: usize = SETS + 0x8;
const SET_LEN: usize = 0x2A0;
const CONTROL: usize = 0x14;
const IDLE: usize = 0x18;
const SLOTS_ENABLED: usize = 0x1C;
const SLOT: usize = 0x30;
const SLOT_LEN: usize = 0x14;
const SLOT_HEADER: usize = 0x0;
const SLOT_ADDR: usize = 0x4;
const SLOT_DATA: usize = 0x8;

/// A set's control: sent when asked to and not by the hardware's own sequences, and the
/// asking.
const SEND_BY_HAND: u32 = 1 << 16;
const SEND: u32 = 1 << 24;

/// A command's header: eight bytes of it, a write, and an answer wanted.
const WRITE_AND_ANSWER: u32 = 8 | 1 << 8 | 1 << 16;

/// The set used: the first of the two that are sent at once. Nothing else in this system
/// sends any, and one request is sent at a time.
const SET: usize = 0;

/// The commands a set has room for.
pub const SLOTS: usize = 16;

/// How often a control register is read for the value written, a microsecond apart.
const SETTLE_TRIES: u32 = 1000;
/// How long a request is waited for: a rail that rises takes milliseconds.
const ANSWER_TRIES: u32 = 5000;
const ANSWER_STEP_US: u32 = 100;

/// A write to a resource of the power manager.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Command {
    /// The resource's 20-bit address.
    pub addr: u32,
    pub data: u32,
}

/// Why nothing was sent, or what became of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The version register's value: not the layout this is written for, or nothing there.
    Version(u32),
    /// No commands, or more than a set holds.
    Count,
    /// The set is in use, by a request nobody here sent.
    Busy,
    /// The set's control register does not take what is written to it.
    Stuck,
    /// The power manager did not answer. The set is left as it is: the request may still be
    /// carried out.
    Silent,
}

fn set(at: usize) -> usize {
    SETS + SET * SET_LEN + at
}

/// The voter's major and minor version.
pub fn version(io: &dyn Io) -> Result<(u32, u32), Error> {
    let id = io.read(ID);
    let (major, minor) = (id >> 16 & 0xFF, id >> 8 & 0xFF);
    if id == u32::MAX || major != MAJOR {
        return Err(Error::Version(id));
    }
    Ok((major, minor))
}

/// Writes `v` to the set's control register and waits until it reads so.
fn control(io: &dyn Io, v: u32) -> Result<(), Error> {
    io.write(set(CONTROL), v);
    for _ in 0..SETTLE_TRIES {
        if io.read(set(CONTROL)) == v {
            return Ok(());
        }
        io.delay_us(1);
    }
    Err(Error::Stuck)
}

/// Sends `commands` as one request and waits for the power manager's answer to all of them.
pub fn send(io: &dyn Io, commands: &[Command]) -> Result<(), Error> {
    if commands.is_empty() || commands.len() > SLOTS {
        return Err(Error::Count);
    }
    let bit = 1u32 << SET;
    if io.read(set(IDLE)) != 1 || io.read(set(SLOTS_ENABLED)) != 0 || io.read(DONE) & bit != 0 {
        return Err(Error::Busy);
    }
    // An answer shows in the register only while its interrupt is enabled.
    io.write(DONE_ENABLE, io.read(DONE_ENABLE) | bit);
    for (j, c) in commands.iter().enumerate() {
        let at = set(SLOT + j * SLOT_LEN);
        io.write(at + SLOT_HEADER, WRITE_AND_ANSWER);
        io.write(at + SLOT_ADDR, c.addr);
        io.write(at + SLOT_DATA, c.data);
    }
    io.write(set(SLOTS_ENABLED), (1 << commands.len()) - 1);
    // The asking is an edge: both bits off, one after the other, then on in the same order.
    let was = io.read(set(CONTROL));
    control(io, was & !SEND)?;
    control(io, was & !SEND & !SEND_BY_HAND)?;
    control(io, SEND_BY_HAND)?;
    io.write(set(CONTROL), SEND_BY_HAND | SEND);
    let mut answered = false;
    for _ in 0..ANSWER_TRIES {
        if io.read(DONE) & bit != 0 {
            answered = true;
            break;
        }
        io.delay_us(ANSWER_STEP_US);
    }
    if !answered {
        return Err(Error::Silent);
    }
    control(io, SEND_BY_HAND)?;
    control(io, 0)?;
    io.write(set(SLOTS_ENABLED), 0);
    io.write(DONE_CLEAR, bit);
    Ok(())
}
