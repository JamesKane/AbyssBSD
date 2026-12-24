// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! The power controller's mailbox: a command and an answer
//! (`intel_pcode.c`). One command at a time; the caller sees to that.

use crate::{Registers, Write};

const MAILBOX: u32 = 0x13_8124;
const DATA: u32 = 0x13_8128;
const DATA1: u32 = 0x13_812c;
/// Set by us to start a command, cleared by the controller when it is done.
const BUSY: u32 = 1 << 31;
const LIMIT_US: u32 = 1000;

/// Memory's latencies, four to an answer.
pub const MEMORY_LATENCY: u32 = 0x06;
/// Asks for, or tells of, a change of the display's clock.
pub const DISPLAY_CLOCK: u32 = 0x07;
/// Lets memory's voltage and clock change with load, or not.
pub const MEMORY_CLOCK: u32 = 0x21;

/// Why a command failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// It is still at an earlier command.
    Busy,
    TimedOut,
    /// It refused, with this code.
    Refused(u8),
    /// The registers are outside the window.
    Window,
}

/// Sends `command` with `data`; the answer.
///
/// # Errors
///
/// [`Error`].
pub fn read(
    w: &(impl Registers + Write),
    command: u32,
    data: u32,
    pause_us: &dyn Fn(u32),
) -> Result<u32, Error> {
    if w.read(MAILBOX).ok_or(Error::Window)? & BUSY != 0 {
        return Err(Error::Busy);
    }
    w.write(DATA, data);
    w.write(DATA1, 0);
    w.write(MAILBOX, BUSY | command);
    for _ in 0..LIMIT_US / 10 {
        let status = w.read(MAILBOX).ok_or(Error::Window)?;
        if status & BUSY == 0 {
            return match status.to_le_bytes()[0] {
                0 => w.read(DATA).ok_or(Error::Window),
                code => Err(Error::Refused(code)),
            };
        }
        pause_us(10);
    }
    Err(Error::TimedOut)
}

/// Lets memory's clock change with load, or has it stay (`skl_sagv_enable`,
/// `skl_sagv_disable`).
///
/// # Errors
///
/// [`Error`].
pub fn memory_clock_may_change(
    w: &(impl Registers + Write),
    may: bool,
    pause_us: &dyn Fn(u32),
) -> Result<(), Error> {
    const STAY: u32 = 0;
    const CHANGE: u32 = 3;
    const STAYS: u32 = 1 << 0;
    if may {
        return read(w, MEMORY_CLOCK, CHANGE, pause_us).map(|_| ());
    }
    // It answers at once, and says when it is so.
    for _ in 0..30 {
        if read(w, MEMORY_CLOCK, STAY, pause_us)? & STAYS != 0 {
            return Ok(());
        }
        pause_us(100);
    }
    Err(Error::TimedOut)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Model;

    #[test]
    fn commands() {
        let m = Model::default();
        m.answer(MEMORY_LATENCY, 1, 77);
        assert_eq!(read(&m, MEMORY_LATENCY, 1, &|_| ()), Ok(77));
        m.refuse(MEMORY_LATENCY);
        assert_eq!(read(&m, MEMORY_LATENCY, 1, &|_| ()), Err(Error::Refused(1)));
        assert_eq!(
            memory_clock_may_change(&m, false, &|_| ()),
            Err(Error::Refused(1))
        );
        m.answer(MEMORY_CLOCK, 0, 0);
        m.answer(MEMORY_CLOCK, 3, 0);
        assert_eq!(memory_clock_may_change(&m, true, &|_| ()), Ok(()));
        assert_eq!(
            memory_clock_may_change(&m, false, &|_| ()),
            Err(Error::TimedOut)
        );
        m.answer(MEMORY_CLOCK, 0, 1);
        assert_eq!(memory_clock_may_change(&m, false, &|_| ()), Ok(()));
        m.set(MAILBOX, BUSY);
        assert_eq!(read(&m, MEMORY_LATENCY, 1, &|_| ()), Err(Error::Busy));
    }
}
