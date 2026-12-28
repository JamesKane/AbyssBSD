// SPDX-License-Identifier: BSD-2-Clause
//! The command response buffer interface of a TPM 2.0 (TCG PC Client
//! Platform TPM Profile): a command goes into a buffer in memory, a bit in
//! the control area starts it, and the response comes in a buffer too.
//! Processors' own firmware TPMs have it.
//!
//! - Some firmware has to be told besides ([`Hardware::notify`]). It does
//!   not acknowledge the idle and ready states, so those are left out.
//! - Locality registers before the control area are used where there are
//!   any: the system's locality is 0, claimed for each command.
//! - Each wait has a limit and sleeps a millisecond between looks. A command
//!   that takes too long is cancelled.
//!
//! Behavior reference: sys/dev/tpm/tpm_crb.c (FreeBSD 16-CURRENT; 15.2's has
//! no ACPI start method).

use alloc::vec;
use alloc::vec::Vec;

use crate::command::{self, HEADER};

/// The control area.
pub mod reg {
    pub const REQUEST: usize = 0x00;
    pub const STATUS: usize = 0x04;
    pub const CANCEL: usize = 0x08;
    pub const START: usize = 0x0c;
    pub const INT_ENABLE: usize = 0x10;
    pub const COMMAND_SIZE: usize = 0x18;
    pub const COMMAND_LOW: usize = 0x1c;
    pub const COMMAND_HIGH: usize = 0x20;
    pub const RESPONSE_SIZE: usize = 0x24;
    pub const RESPONSE_LOW: usize = 0x28;
    pub const RESPONSE_HIGH: usize = 0x2c;
    /// Its length.
    pub const LEN: usize = 0x30;

    /// `REQUEST`: get ready for a command.
    pub const GO_READY: u32 = 1 << 0;
    /// `REQUEST`: go idle.
    pub const GO_IDLE: u32 = 1 << 1;
    /// `STATUS`: broken until the next reset.
    pub const ERROR: u32 = 1 << 0;
    /// `STATUS`: idle.
    pub const IDLE: u32 = 1 << 1;
    /// `INT_ENABLE`: any interrupt at all.
    pub const GLOBAL_ENABLE: u32 = 1 << 31;
}

/// The registers of locality 0, which come before the control area.
pub mod loc {
    pub const STATE: usize = 0x00;
    pub const CONTROL: usize = 0x08;
    pub const INTERFACE: usize = 0x30;
    /// How far before the control area they start.
    pub const LEN: usize = 0x40;

    /// `STATE`: a locality has the TPM.
    pub const ASSIGNED: u32 = 1 << 1;
    /// `STATE`: the other bits hold.
    pub const VALID: u32 = 1 << 7;
    /// `CONTROL`: asks for the locality.
    pub const REQUEST: u32 = 1 << 0;
    /// `CONTROL`: gives it up.
    pub const RELINQUISH: u32 = 1 << 1;
}

/// Limits, in milliseconds (`TPM_TIMEOUT_B` and `_C`).
const TIMEOUT_B: u64 = 2000;
const TIMEOUT_C: u64 = 200;

/// The registers and buffers, and the waits between looks at them.
pub trait Hardware {
    /// Reads a register of the control area.
    fn read(&self, offset: usize) -> u32;
    /// Writes one.
    fn write(&self, offset: usize, v: u32);
    /// Reads a locality register; none if there are none.
    fn read_locality(&self, offset: usize) -> Option<u32>;
    /// Writes one, if there are any.
    fn write_locality(&self, offset: usize, v: u32);
    /// Whether the TPM acknowledges the idle and ready states.
    fn has_states(&self) -> bool;
    /// Tells firmware that `START` or `CANCEL` was written, if it wants to
    /// be told. False if that failed.
    fn notify(&self) -> bool;
    /// Sleeps a millisecond.
    fn sleep(&self);
    /// Prints a message.
    fn say(&self, what: core::fmt::Arguments<'_>);
}

/// Where commands go and responses come from.
pub trait Buffers {
    /// How long a command may be.
    fn command_len(&self) -> usize;
    /// How long a response may be.
    fn response_len(&self) -> usize;
    /// Writes a command, no longer than there is room for.
    fn put(&self, command: &[u8]);
    /// Reads the response from byte `at` on; `out` ends within the buffer.
    fn get(&self, at: usize, out: &mut [u8]);
}

/// Where a command, or the attach, failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrbError {
    Absent,
    TooBig,
    Short,
    Locality,
    Broken,
    Idle,
    Ready,
    Cancel,
    BrokenAfter,
    Size(u32),
    BufferSizes(u32, u32),
}

impl core::fmt::Display for CrbError {
    /// FreeBSD's messages.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::Absent => "No CRB interface at the ACPI address",
            Self::TooBig => "Requested transfer is bigger than buffer size",
            Self::Short => "Command is shorter than its header says",
            Self::Locality => "Failed to obtain locality",
            Self::Broken => "Device has Error bit set",
            Self::Idle => "Failed to transition to idle state",
            Self::Ready => "Failed to transition to ready state",
            Self::Cancel => "Device failed to cancel command",
            Self::BrokenAfter => "Device has Error bit set after command",
            Self::Size(n) => return write!(f, "Incorrect response size: {n}"),
            Self::BufferSizes(c, r) => return write!(f, "Invalid CRB buffer sizes ({c}, {r})"),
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

/// Whether the locality's state is valid, and it is assigned or not.
fn assigned(hw: &dyn Hardware, yes: bool) -> bool {
    const MASK: u32 = loc::VALID | loc::ASSIGNED;
    let want = if yes { MASK } else { loc::VALID };
    hw.read_locality(loc::STATE)
        .is_none_or(|v| v & MASK == want)
}

fn claim(hw: &dyn Hardware) -> Result<(), CrbError> {
    hw.write_locality(loc::CONTROL, loc::REQUEST);
    if wait(hw, TIMEOUT_C, || assigned(hw, true)) {
        return Ok(());
    }
    // Otherwise a later grant would leave it claimed.
    hw.write_locality(loc::CONTROL, loc::RELINQUISH);
    Err(CrbError::Locality)
}

/// Gives the locality up, and waits until it is: the next claim could take
/// the old assignment for its own.
fn release(hw: &dyn Hardware) {
    hw.write_locality(loc::CONTROL, loc::RELINQUISH);
    if !wait(hw, TIMEOUT_C, || assigned(hw, false)) {
        hw.say(format_args!("Failed to relinquish locality"));
    }
}

/// Asks for a state; the TPM clears the bit when it is there.
fn go(hw: &dyn Hardware, state: u32) -> bool {
    if !hw.has_states() {
        return true;
    }
    hw.write(reg::REQUEST, state);
    wait(hw, TIMEOUT_C, || hw.read(reg::REQUEST) & state == 0)
}

fn started(hw: &dyn Hardware) -> bool {
    hw.read(reg::START) != 0
}

/// Cancels the command that is running. It ends with a response that says
/// so, or with its own if it was just done.
fn cancel(hw: &dyn Hardware) -> Result<(), CrbError> {
    hw.write(reg::CANCEL, 1);
    hw.notify();
    if !wait(hw, TIMEOUT_B, || !started(hw)) {
        return Err(CrbError::Cancel);
    }
    hw.write(reg::CANCEL, 0);
    Ok(())
}

/// Where the TPM says its buffers are: address and length of the command's
/// and of the response's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Places {
    pub command: (u64, u32),
    pub response: (u64, u32),
}

/// Makes the TPM's acquaintance: turns its interrupts off, which firmware
/// may have left on, and asks where its buffers are.
pub fn identify(hw: &dyn Hardware) -> Result<Places, CrbError> {
    // Firmware can describe a TPM that is not there.
    if hw.read_locality(loc::INTERFACE) == Some(u32::MAX) {
        return Err(CrbError::Absent);
    }
    claim(hw)?;
    let r = if go(hw, reg::GO_READY) {
        places(hw)
    } else {
        Err(CrbError::Ready)
    };
    let idle = go(hw, reg::GO_IDLE);
    release(hw);
    let places = r?;
    if idle {
        Ok(places)
    } else {
        Err(CrbError::Idle)
    }
}

fn places(hw: &dyn Hardware) -> Result<Places, CrbError> {
    let enabled = hw.read(reg::INT_ENABLE);
    hw.write(reg::INT_ENABLE, enabled & !reg::GLOBAL_ENABLE);
    let address = |low, high| u64::from(hw.read(high)) << 32 | u64::from(hw.read(low));
    let p = Places {
        command: (
            address(reg::COMMAND_LOW, reg::COMMAND_HIGH),
            hw.read(reg::COMMAND_SIZE),
        ),
        response: (
            address(reg::RESPONSE_LOW, reg::RESPONSE_HIGH),
            hw.read(reg::RESPONSE_SIZE),
        ),
    };
    let (c, r) = (p.command.1, p.response.1);
    let short = (c.min(r) as usize) < HEADER;
    // One buffer for both has one size.
    if short || (p.command.0 == p.response.0 && c != r) {
        return Err(CrbError::BufferSizes(c, r));
    }
    Ok(p)
}

/// Sends `command` and returns the TPM's response, whatever it says.
pub fn transmit(
    hw: &dyn Hardware,
    buffers: &dyn Buffers,
    command: &[u8],
) -> Result<Vec<u8>, CrbError> {
    if command.len() > buffers.command_len() {
        return Err(CrbError::TooBig);
    }
    // The TPM would take the rest from the command before it.
    if command::be32(command, 2).is_none_or(|n| n as usize > command.len()) {
        return Err(CrbError::Short);
    }
    claim(hw)?;
    let r = exchange(hw, buffers, command);
    if !go(hw, reg::GO_IDLE) {
        hw.say(format_args!("Failed to transition to idle state post-send"));
    }
    release(hw);
    r
}

fn exchange(hw: &dyn Hardware, buffers: &dyn Buffers, command: &[u8]) -> Result<Vec<u8>, CrbError> {
    // Only now: without the locality some read all ones.
    if hw.read(reg::STATUS) & reg::ERROR != 0 {
        return Err(CrbError::Broken);
    }
    hw.write(reg::CANCEL, 0);
    if hw.read(reg::STATUS) & reg::IDLE == 0 && !go(hw, reg::GO_IDLE) {
        return Err(CrbError::Idle);
    }
    if !go(hw, reg::GO_READY) {
        return Err(CrbError::Ready);
    }
    let code = command::be32(command, 6).unwrap_or(0);
    buffers.put(command);
    hw.write(reg::START, 1);
    if !hw.notify() {
        hw.say(format_args!("Start method failed (cmd={code:#x})"));
        cancel(hw)?;
    }
    let ms = command::timeout_ms(command);
    if !wait(hw, ms, || !started(hw)) {
        hw.say(format_args!(
            "Timeout while waiting for device to process cmd (cmd={code:#x} timeout={} us)",
            ms * 1000
        ));
        hw.say(format_args!(
            "CRB req={:#x} sts={:#x} start={:#x} cancel={:#x}",
            hw.read(reg::REQUEST),
            hw.read(reg::STATUS),
            hw.read(reg::START),
            hw.read(reg::CANCEL)
        ));
        cancel(hw)?;
    }
    if hw.read(reg::STATUS) & reg::ERROR != 0 {
        return Err(CrbError::BrokenAfter);
    }
    let mut header = [0; HEADER];
    buffers.get(0, &mut header);
    let size = command::be32(&header, 2).unwrap_or(0);
    let len = size as usize;
    if !(HEADER..=buffers.response_len()).contains(&len) {
        return Err(CrbError::Size(size));
    }
    let mut response = vec![0; len];
    response[..HEADER].copy_from_slice(&header);
    buffers.get(HEADER, &mut response[HEADER..]);
    Ok(response)
}

#[cfg(test)]
mod tests {
    use core::cell::RefCell;

    use super::*;

    /// What is wrong with the model.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Fault {
        None,
        Taken,
        NeverReady,
        /// The command ends only when cancelled.
        Slow,
        /// Not even then.
        Stuck,
        Broken,
        /// Breaks while it runs the command.
        Breaks,
        /// The response says it is this long.
        Size(u32),
        /// The start method fails.
        Refuses,
        Absent,
    }

    const RESPONSE: [u8; 14] = [0x80, 1, 0, 0, 0, 14, 0, 0, 0, 0, 0, 2, 7, 8];
    const CANCELED: [u8; 10] = [0x80, 1, 0, 0, 0, 10, 0, 0, 9, 9];

    struct Model {
        fault: Fault,
        /// Starts by ACPI, without states and localities.
        acpi: bool,
        control: [u32; reg::LEN / 4],
        active: bool,
        ready: bool,
        delay: u32,
        buffer: Vec<u8>,
        commands: Vec<Vec<u8>>,
        notified: u32,
        slept: u64,
        said: Vec<alloc::string::String>,
    }

    struct Tpm(RefCell<Model>);

    fn tpm(fault: Fault, acpi: bool) -> Tpm {
        let mut control = [0; reg::LEN / 4];
        control[reg::STATUS / 4] = if fault == Fault::Broken { 1 } else { 0 };
        control[reg::INT_ENABLE / 4] = reg::GLOBAL_ENABLE | 3;
        // The X870E's: two buffers of 16 KiB.
        control[reg::COMMAND_SIZE / 4] = 0x4000;
        control[reg::COMMAND_LOW / 4] = 0x8e23_b000;
        control[reg::RESPONSE_SIZE / 4] = 0x4000;
        control[reg::RESPONSE_LOW / 4] = 0x8e23_f000;
        Tpm(RefCell::new(Model {
            fault,
            acpi,
            control,
            active: false,
            ready: false,
            delay: 0,
            buffer: vec![0; 64],
            commands: vec![],
            notified: 0,
            slept: 0,
            said: vec![],
        }))
    }

    impl Model {
        fn end(&mut self, response: &[u8]) {
            self.buffer[..response.len()].copy_from_slice(response);
            if let Fault::Size(n) = self.fault {
                self.buffer[2..6].copy_from_slice(&n.to_be_bytes());
            }
            if self.fault == Fault::Breaks {
                self.control[reg::STATUS / 4] |= reg::ERROR;
            }
            self.control[reg::START / 4] = 0;
        }

        /// The TPM runs what was started, once firmware was told of it.
        fn step(&mut self) {
            let told = !self.acpi || self.notified > 0;
            if self.control[reg::START / 4] == 0 || !told || self.fault == Fault::Stuck {
                return;
            }
            if self.control[reg::CANCEL / 4] != 0 {
                return self.end(&CANCELED);
            }
            if self.fault != Fault::Slow {
                self.delay = self.delay.saturating_sub(1);
                if self.delay == 0 {
                    self.end(&RESPONSE);
                }
            }
        }
    }

    impl Hardware for Tpm {
        fn read(&self, offset: usize) -> u32 {
            let mut m = self.0.borrow_mut();
            assert!(m.acpi || m.active, "read without the locality");
            m.step();
            m.control[offset / 4]
        }
        fn write(&self, offset: usize, v: u32) {
            let mut m = self.0.borrow_mut();
            assert!(m.acpi || m.active, "write without the locality");
            m.control[offset / 4] = v;
            match offset {
                reg::REQUEST => {
                    assert!(!m.acpi, "this firmware has no states");
                    m.ready = v == reg::GO_READY;
                    if !(m.ready && m.fault == Fault::NeverReady) {
                        m.control[0] = 0;
                    }
                }
                reg::START => {
                    assert!(m.ready || m.acpi);
                    m.delay = 3;
                    m.notified = 0;
                    let b = m.buffer.clone();
                    m.commands.push(b);
                }
                _ => {}
            }
        }
        fn read_locality(&self, offset: usize) -> Option<u32> {
            let m = self.0.borrow();
            (!m.acpi).then(|| match offset {
                loc::STATE => loc::VALID | if m.active { loc::ASSIGNED } else { 0 },
                loc::INTERFACE if m.fault == Fault::Absent => u32::MAX,
                loc::INTERFACE => 1,
                _ => panic!("read at {offset:#x}"),
            })
        }
        fn write_locality(&self, offset: usize, v: u32) {
            let mut m = self.0.borrow_mut();
            assert_eq!(offset, loc::CONTROL);
            m.active = v == loc::REQUEST && m.fault != Fault::Taken;
        }
        fn has_states(&self) -> bool {
            !self.0.borrow().acpi
        }
        fn notify(&self) -> bool {
            let mut m = self.0.borrow_mut();
            m.notified += 1;
            m.fault != Fault::Refuses
        }
        fn sleep(&self) {
            self.0.borrow_mut().slept += 1;
        }
        fn say(&self, what: core::fmt::Arguments<'_>) {
            self.0.borrow_mut().said.push(alloc::format!("{what}"));
        }
    }

    impl Buffers for Tpm {
        fn command_len(&self) -> usize {
            64
        }
        fn response_len(&self) -> usize {
            64
        }
        fn put(&self, command: &[u8]) {
            self.0.borrow_mut().buffer[..command.len()].copy_from_slice(command);
        }
        fn get(&self, at: usize, out: &mut [u8]) {
            let m = self.0.borrow();
            out.copy_from_slice(&m.buffer[at..at + out.len()]);
        }
    }

    fn send(t: &Tpm) -> Result<Vec<u8>, CrbError> {
        let r = transmit(t, t, &command::get_random(2));
        assert!(!t.0.borrow().active, "kept the locality");
        r
    }

    #[test]
    fn a_command_is_answered() {
        for acpi in [false, true] {
            let t = tpm(Fault::None, acpi);
            for _ in 0..2 {
                assert_eq!(send(&t), Ok(RESPONSE.to_vec()));
            }
            let m = t.0.borrow();
            assert_eq!(m.commands.len(), 2);
            assert!(m.commands[0].starts_with(&command::get_random(2)));
            assert_eq!(m.notified, 1, "told once of each");
            assert!(m.said.is_empty(), "{:?}", m.said);
        }
    }

    #[test]
    fn the_buffers_are_where_it_says() {
        for acpi in [false, true] {
            let t = tpm(Fault::None, acpi);
            let p = identify(&t).unwrap();
            assert_eq!(p.command, (0x8e23_b000, 0x4000));
            assert_eq!(p.response, (0x8e23_f000, 0x4000));
            assert_eq!(t.0.borrow().control[reg::INT_ENABLE / 4], 3);
            assert!(!t.0.borrow().active);
        }
        let sizes = |command, response, one| {
            let t = tpm(Fault::None, true);
            let mut m = t.0.borrow_mut();
            m.control[reg::COMMAND_SIZE / 4] = command;
            m.control[reg::RESPONSE_SIZE / 4] = response;
            if one {
                m.control[reg::RESPONSE_LOW / 4] = m.control[reg::COMMAND_LOW / 4];
            }
            drop(m);
            identify(&t).map(|_| ())
        };
        assert_eq!(sizes(64, 128, false), Ok(()));
        assert_eq!(sizes(128, 128, true), Ok(()));
        let wrong = |c, r| Err(CrbError::BufferSizes(c, r));
        assert_eq!(sizes(64, 128, true), wrong(64, 128));
        assert_eq!(sizes(9, 128, false), wrong(9, 128));
        assert_eq!(sizes(128, 0, false), wrong(128, 0));
    }

    #[test]
    fn a_tpm_that_is_not_there_is_said_to_be() {
        assert_eq!(identify(&tpm(Fault::Absent, false)), Err(CrbError::Absent));
        let e = identify(&tpm(Fault::NeverReady, false));
        assert_eq!(e, Err(CrbError::Ready));
    }

    #[test]
    fn a_command_that_takes_too_long_is_cancelled() {
        for acpi in [false, true] {
            let t = tpm(Fault::Slow, acpi);
            assert_eq!(send(&t), Ok(CANCELED.to_vec()));
            assert_eq!(t.0.borrow().control[reg::CANCEL / 4], 0);
            assert!(t.0.borrow().said[0].starts_with("Timeout"));
            // The next is not.
            t.0.borrow_mut().fault = Fault::None;
            assert_eq!(send(&t), Ok(RESPONSE.to_vec()));
        }
        let t = tpm(Fault::Refuses, true);
        assert_eq!(send(&t), Ok(CANCELED.to_vec()));
        assert_eq!(t.0.borrow().said[0], "Start method failed (cmd=0x17b)");
    }

    #[test]
    fn every_failure_ends() {
        for (fault, acpi, e) in [
            (Fault::Taken, false, CrbError::Locality),
            (Fault::NeverReady, false, CrbError::Ready),
            (Fault::Stuck, false, CrbError::Cancel),
            (Fault::Stuck, true, CrbError::Cancel),
            (Fault::Broken, true, CrbError::Broken),
            (Fault::Breaks, true, CrbError::BrokenAfter),
            (Fault::Size(9), true, CrbError::Size(9)),
            (Fault::Size(65), true, CrbError::Size(65)),
            (Fault::Size(u32::MAX), true, CrbError::Size(u32::MAX)),
        ] {
            let t = tpm(fault, acpi);
            assert_eq!(send(&t), Err(e), "{fault:?}");
            assert!(t.0.borrow().slept < 5000, "{fault:?}");
        }
        let t = tpm(Fault::None, true);
        assert_eq!(transmit(&t, &t, &[0; 65]), Err(CrbError::TooBig));
        let mut short = command::get_random(2);
        short[5] += 1;
        assert_eq!(transmit(&t, &t, &short), Err(CrbError::Short));
        assert_eq!(transmit(&t, &t, &short[..5]), Err(CrbError::Short));
        assert!(t.0.borrow().commands.is_empty());
    }
}
