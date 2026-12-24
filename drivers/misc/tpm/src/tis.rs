// SPDX-License-Identifier: BSD-2-Clause
//! The FIFO interface of a TPM 2.0 (TCG PC Client Platform TPM Profile):
//! a command goes byte by byte into a FIFO, a bit starts it, and the
//! response comes out of the same FIFO.
//!
//! - The TPM serves one of five localities at a time. The system's is 0,
//!   claimed for each command and given up after it, so that firmware can
//!   use the TPM in between.
//! - Each wait has a limit and sleeps a millisecond between looks. A TPM
//!   that stops answering costs time and an error, never a hang.
//!
//! Behavior reference: sys/dev/tpm/tpm_tis_core.c.

use alloc::vec::Vec;

use crate::command::{self, HEADER, MAX};

/// Registers of locality 0.
pub mod reg {
    pub const ACCESS: usize = 0x00;
    pub const INT_ENABLE: usize = 0x08;
    pub const INT_STATUS: usize = 0x10;
    pub const STATUS: usize = 0x18;
    pub const FIFO: usize = 0x24;

    /// `ACCESS`: asks for the locality.
    pub const REQUEST: u8 = 1 << 1;
    /// `ACCESS`: the locality is active; writing it gives it up.
    pub const ACTIVE: u8 = 1 << 5;
    /// `ACCESS`: the other bits hold.
    pub const ACCESS_VALID: u8 = 1 << 7;

    /// `INT_ENABLE`: any interrupt at all.
    pub const GLOBAL_ENABLE: u32 = 1 << 31;

    /// `STATUS`: `EXPECT` and `AVAILABLE` hold.
    pub const VALID: u32 = 1 << 7;
    /// `STATUS`: ready for a command; writing it makes it so.
    pub const READY: u32 = 1 << 6;
    /// `STATUS`: starts the command.
    pub const GO: u32 = 1 << 5;
    /// `STATUS`: there is a response to read.
    pub const AVAILABLE: u32 = 1 << 4;
    /// `STATUS`: the command is not complete.
    pub const EXPECT: u32 = 1 << 3;
}

/// Limits, in milliseconds (`TPM_TIMEOUT_A` to `_C`).
const TIMEOUT_A: u64 = 750;
const TIMEOUT_B: u64 = 2000;
const TIMEOUT_C: u64 = 200;

/// The registers, and the waits between looks at them.
pub trait Hardware {
    fn read8(&self, offset: usize) -> u8;
    fn write8(&self, offset: usize, v: u8);
    fn read32(&self, offset: usize) -> u32;
    fn write32(&self, offset: usize, v: u32);
    /// Sleeps a millisecond.
    fn sleep(&self);
    /// Busy-waits a microsecond.
    fn spin(&self);
}

/// Where a command failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TisError {
    Locality,
    Ready,
    Write,
    Valid,
    Expect,
    Timeout,
    Header,
    Size(u32),
    Response,
}

impl core::fmt::Display for TisError {
    /// FreeBSD's messages.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::Locality => "Failed to obtain locality",
            Self::Ready => "Failed to switch to ready state",
            Self::Write => "Failed to write cmd to device",
            Self::Valid => "Timeout while waiting for valid bit",
            Self::Expect => {
                "Device expects more data even though we already sent everything we had"
            }
            Self::Timeout => "Timeout while waiting for device to process cmd",
            Self::Header => "Failed to read response header",
            Self::Size(n) => return write!(f, "Incorrect response size: {n}"),
            Self::Response => "Failed to read response",
        })
    }
}

/// Looks until `cond` holds, for `ms` sleeps.
fn wait(hw: &dyn Hardware, ms: u64, cond: impl Fn() -> bool) -> bool {
    for _ in 0..ms {
        if cond() {
            return true;
        }
        hw.sleep();
    }
    cond()
}

fn wait_status(hw: &dyn Hardware, ms: u64, bits: u32) -> bool {
    wait(hw, ms, || hw.read32(reg::STATUS) & bits == bits)
}

/// Claims locality 0.
fn claim(hw: &dyn Hardware) -> Result<(), TisError> {
    const OURS: u8 = reg::ACTIVE | reg::ACCESS_VALID;
    hw.write8(reg::ACCESS, reg::REQUEST);
    if wait(hw, TIMEOUT_A, || hw.read8(reg::ACCESS) & OURS == OURS) {
        return Ok(());
    }
    // Otherwise a later grant would leave it claimed.
    release(hw);
    Err(TisError::Locality)
}

fn release(hw: &dyn Hardware) {
    hw.write8(reg::ACCESS, reg::ACTIVE);
}

/// Turns the TPM's interrupts off, which firmware may have left on.
/// Returns whether they are.
#[must_use]
pub fn quiet(hw: &dyn Hardware) -> bool {
    let off = || hw.read32(reg::INT_ENABLE) & reg::GLOBAL_ENABLE == 0;
    if claim(hw).is_err() {
        // The register can be read without the locality.
        return off();
    }
    hw.write32(
        reg::INT_ENABLE,
        hw.read32(reg::INT_ENABLE) & !reg::GLOBAL_ENABLE,
    );
    let done = off();
    hw.write32(reg::INT_STATUS, hw.read32(reg::INT_STATUS));
    release(hw);
    done
}

/// How many bytes the FIFO takes or gives now, once that is not none.
/// Usually it is at once, so the first looks are close together.
fn burst(hw: &dyn Hardware) -> Option<usize> {
    let count = || (hw.read32(reg::STATUS) >> 8 & 0xffff) as usize;
    for _ in 0..100 {
        match count() {
            0 => hw.spin(),
            n => return Some(n),
        }
    }
    wait(hw, TIMEOUT_A, || count() != 0);
    Some(count()).filter(|&n| n != 0)
}

fn put(hw: &dyn Hardware, mut bytes: &[u8]) -> Option<()> {
    while !bytes.is_empty() {
        let (now, rest) = bytes.split_at(burst(hw)?.min(bytes.len()));
        now.iter().for_each(|&b| hw.write8(reg::FIFO, b));
        bytes = rest;
    }
    Some(())
}

/// Reads until `to` holds `len` bytes.
fn get(hw: &dyn Hardware, to: &mut Vec<u8>, len: usize) -> Option<()> {
    while to.len() < len {
        let n = burst(hw)?.min(len - to.len());
        to.extend((0..n).map(|_| hw.read8(reg::FIFO)));
    }
    Some(())
}

fn ready(hw: &dyn Hardware) -> bool {
    hw.write32(reg::STATUS, reg::READY);
    wait_status(hw, TIMEOUT_B, reg::READY)
}

/// Sends `command` and returns the TPM's response, whatever it says.
pub fn transmit(hw: &dyn Hardware, command: &[u8]) -> Result<Vec<u8>, TisError> {
    claim(hw)?;
    let r = exchange(hw, command);
    // Drops what is left in the FIFO, and frees what the command used.
    hw.write32(reg::STATUS, reg::READY);
    release(hw);
    r
}

fn exchange(hw: &dyn Hardware, command: &[u8]) -> Result<Vec<u8>, TisError> {
    const ANSWERED: u32 = reg::AVAILABLE | reg::VALID;
    if !ready(hw) {
        return Err(TisError::Ready);
    }
    put(hw, command).ok_or(TisError::Write)?;
    if !wait_status(hw, TIMEOUT_C, reg::VALID) {
        return Err(TisError::Valid);
    }
    if hw.read32(reg::STATUS) & reg::EXPECT != 0 {
        return Err(TisError::Expect);
    }
    hw.write32(reg::STATUS, reg::GO);
    // Making it ready again cancels the command. It may still have ended
    // just then, with a response.
    if !wait_status(hw, command::timeout_ms(command), ANSWERED)
        && !(ready(hw) && wait_status(hw, TIMEOUT_C, ANSWERED))
    {
        return Err(TisError::Timeout);
    }
    let mut response = Vec::new();
    get(hw, &mut response, HEADER).ok_or(TisError::Header)?;
    let size = command::be32(&response, 2).unwrap_or(0);
    let len = size as usize;
    if !(HEADER..=MAX).contains(&len) {
        return Err(TisError::Size(size));
    }
    get(hw, &mut response, len).ok_or(TisError::Response)?;
    Ok(response)
}

#[cfg(test)]
mod tests {
    use alloc::vec;
    use core::cell::RefCell;

    use super::*;

    /// What is wrong with the model.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Fault {
        None,
        /// Another locality keeps the TPM.
        Taken,
        NeverReady,
        /// The FIFO never has room.
        Full,
        /// The command never ends.
        Stuck,
        /// The response stops after its header.
        Short,
        /// The response says it is this long.
        Size(u32),
        /// Interrupts cannot be turned off.
        Loud,
    }

    #[derive(Debug, PartialEq, Eq)]
    enum State {
        Idle,
        Ready,
        Receiving,
        Running,
        Answering,
    }

    /// A TPM behind its registers.
    struct Model {
        fault: Fault,
        active: bool,
        state: State,
        /// Bytes the FIFO moves before the burst count must be read again.
        burst: usize,
        room: usize,
        command: Vec<u8>,
        /// Looks at the status until the command has ended.
        delay: u32,
        response: Vec<u8>,
        out: usize,
        interrupts: u32,
        pending: u32,
        slept: u64,
        /// Accesses to the FIFO or the status without the locality.
        strays: u32,
    }

    struct Tpm(RefCell<Model>);

    const RESPONSE: [u8; 14] = [0x80, 1, 0, 0, 0, 14, 0, 0, 0, 0, 0, 2, 7, 8];

    fn tpm(fault: Fault) -> Tpm {
        let mut response = RESPONSE.to_vec();
        match fault {
            Fault::Short => response.truncate(HEADER),
            Fault::Size(n) => response[2..6].copy_from_slice(&n.to_be_bytes()),
            _ => {}
        }
        Tpm(RefCell::new(Model {
            fault,
            active: false,
            state: State::Idle,
            burst: 5,
            room: 5,
            command: vec![],
            delay: 3,
            response,
            out: 0,
            interrupts: reg::GLOBAL_ENABLE | 0x81,
            pending: 0x80,
            slept: 0,
            strays: 0,
        }))
    }

    impl Model {
        fn status(&mut self) -> u32 {
            if self.state == State::Running && self.fault != Fault::Stuck {
                self.delay = self.delay.saturating_sub(1);
                if self.delay == 0 {
                    self.state = State::Answering;
                }
            }
            self.room = self.burst;
            let mut burst = if self.fault == Fault::Full {
                0
            } else {
                u32::try_from(self.burst).unwrap()
            };
            let bits = match self.state {
                State::Idle => 0,
                State::Ready => reg::READY,
                State::Receiving => {
                    let want = command::be32(&self.command, 2).unwrap_or(u32::MAX);
                    let more = self.command.len() < want as usize;
                    reg::VALID | if more { reg::EXPECT } else { 0 }
                }
                State::Running => 0,
                State::Answering if self.out < self.response.len() => reg::VALID | reg::AVAILABLE,
                State::Answering => {
                    burst = 0;
                    reg::VALID
                }
            };
            bits | burst << 8
        }
    }

    impl Hardware for Tpm {
        fn read8(&self, offset: usize) -> u8 {
            let mut m = self.0.borrow_mut();
            match offset {
                reg::ACCESS => reg::ACCESS_VALID | if m.active { reg::ACTIVE } else { 0 },
                reg::FIFO => {
                    m.strays += u32::from(!m.active);
                    assert!(m.room > 0, "read past the burst count");
                    m.room -= 1;
                    let b = m.response.get(m.out).copied().unwrap_or(0xff);
                    m.out += 1;
                    b
                }
                _ => panic!("byte read at {offset:#x}"),
            }
        }

        fn write8(&self, offset: usize, v: u8) {
            let mut m = self.0.borrow_mut();
            match (offset, v) {
                (reg::ACCESS, reg::REQUEST) => m.active = m.fault != Fault::Taken,
                (reg::ACCESS, reg::ACTIVE) => m.active = false,
                (reg::FIFO, b) => {
                    m.strays += u32::from(!m.active);
                    assert!(matches!(m.state, State::Ready | State::Receiving));
                    assert!(m.room > 0, "wrote past the burst count");
                    m.room -= 1;
                    m.state = State::Receiving;
                    m.command.push(b);
                }
                _ => panic!("byte write at {offset:#x}: {v:#x}"),
            }
        }

        fn read32(&self, offset: usize) -> u32 {
            let mut m = self.0.borrow_mut();
            match offset {
                reg::STATUS => {
                    m.strays += u32::from(!m.active);
                    m.status()
                }
                reg::INT_ENABLE => m.interrupts,
                reg::INT_STATUS => m.pending,
                _ => panic!("read at {offset:#x}"),
            }
        }

        fn write32(&self, offset: usize, v: u32) {
            let mut m = self.0.borrow_mut();
            match offset {
                reg::STATUS if v == reg::READY => {
                    m.strays += u32::from(!m.active);
                    // From an answer it takes two: one drops the answer.
                    m.state = match m.state {
                        State::Answering => State::Idle,
                        _ if m.fault == Fault::NeverReady => State::Idle,
                        _ => State::Ready,
                    };
                    m.command.clear();
                    m.out = 0;
                }
                reg::STATUS if v == reg::GO => {
                    assert_eq!(m.state, State::Receiving);
                    m.state = State::Running;
                }
                reg::INT_ENABLE if m.fault == Fault::Loud => {}
                reg::INT_ENABLE => m.interrupts = v,
                reg::INT_STATUS => m.pending &= !v,
                _ => panic!("write at {offset:#x}: {v:#x}"),
            }
        }

        fn sleep(&self) {
            self.0.borrow_mut().slept += 1;
        }

        fn spin(&self) {}
    }

    /// Sends a command to a TPM with `fault`; what came of it, and how
    /// long the driver slept. The TPM must be left to others.
    fn send(fault: Fault, command: &[u8]) -> (Result<Vec<u8>, TisError>, u64) {
        let t = tpm(fault);
        let r = transmit(&t, command);
        let m = t.0.borrow();
        assert!(!m.active, "the locality was kept");
        assert_eq!(m.strays, 0, "used without the locality");
        (r, m.slept)
    }

    #[test]
    fn a_command_is_answered() {
        let (r, slept) = send(Fault::None, &command::get_random(2));
        assert_eq!(r.as_deref(), Ok(&RESPONSE[..]));
        assert!(slept <= 3);
    }

    #[test]
    fn commands_follow_one_another() {
        let t = tpm(Fault::None);
        for _ in 0..3 {
            t.0.borrow_mut().delay = 2;
            assert_eq!(
                transmit(&t, &command::get_random(2)).as_deref(),
                Ok(&RESPONSE[..])
            );
        }
    }

    #[test]
    fn each_failure_ends_in_time() {
        let c = command::get_random(2);
        for (fault, error, limit) in [
            (Fault::Taken, TisError::Locality, TIMEOUT_A),
            (Fault::NeverReady, TisError::Ready, TIMEOUT_B),
            (Fault::Full, TisError::Write, TIMEOUT_A),
            // The command's own limit, then the wait for one that ended
            // while it was cancelled.
            (Fault::Stuck, TisError::Timeout, 2000 + TIMEOUT_C),
            (Fault::Short, TisError::Response, TIMEOUT_A + 3),
            (Fault::Size(9), TisError::Size(9), 3),
            (Fault::Size(4097), TisError::Size(4097), 3),
            (Fault::Size(u32::MAX), TisError::Size(u32::MAX), 3),
        ] {
            let (r, slept) = send(fault, &c);
            assert_eq!(r, Err(error), "{fault:?}");
            assert!(slept <= limit, "{fault:?}: {slept} ms");
        }
    }

    #[test]
    fn a_command_shorter_than_it_says_is_not_started() {
        let mut c = command::get_random(2);
        c[5] = 13;
        assert_eq!(send(Fault::None, &c).0, Err(TisError::Expect));
    }

    #[test]
    fn a_failed_command_leaves_the_next_one_alone() {
        let t = tpm(Fault::Stuck);
        assert!(transmit(&t, &command::get_random(2)).is_err());
        t.0.borrow_mut().fault = Fault::None;
        assert_eq!(
            transmit(&t, &command::get_random(2)).as_deref(),
            Ok(&RESPONSE[..])
        );
    }

    #[test]
    fn interrupts_go_off() {
        let t = tpm(Fault::None);
        assert!(quiet(&t));
        let m = t.0.borrow();
        assert_eq!((m.interrupts, m.pending, m.active), (0x81, 0, false));
        assert!(!quiet(&tpm(Fault::Loud)));
        // Without the locality, it is enough that they are off already.
        assert!(!quiet(&tpm(Fault::Taken)));
        let t = tpm(Fault::Taken);
        t.0.borrow_mut().interrupts = 0;
        assert!(quiet(&t));
    }
}
