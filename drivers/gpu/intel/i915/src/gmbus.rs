// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! The chipset's I2C controller for monitors' data channels
//! (`intel_gmbus.c`). One transfer at a time; the caller sees to that.

use alloc::vec::Vec;

use crate::{Registers, Write};

/// The chipset's display clock gates, and the controller's.
const CLOCK_GATES: u32 = 0xc_2020;
const UNGATED: u32 = 1 << 31;
/// Which pins, and how fast: 100 kHz is 0.
const SELECT: u32 = 0xc_5100;
const COMMAND: u32 = 0xc_5104;
const STATUS: u32 = 0xc_5108;
const DATA: u32 = 0xc_510c;
const INTERRUPTS: u32 = 0xc_5110;
const INDEX2: u32 = 0xc_5120;

const CLEAR: u32 = 1 << 31;
const GO: u32 = 1 << 30;
const STOP: u32 = 4 << 25;
const INDEXED: u32 = 2 << 25;
/// Hold the bus after the transfer, for the next or a stop.
const HOLD: u32 = 1 << 25;
const READ: u32 = 1;

const HOLDING: u32 = 1 << 14;
const READY: u32 = 1 << 11;
const NO_ANSWER: u32 = 1 << 10;
const ACTIVE: u32 = 1 << 9;

/// The longest transfer; ours are a block of 128 at most.
const MOST: usize = 256;

/// Why a transfer failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Nothing answered at the address.
    NoAnswer,
    TimedOut,
    /// The bytes do not add up, however often they are read.
    Corrupt,
    /// More bytes than a transfer takes, or none.
    Length,
    /// The registers are outside the window.
    Window,
}

/// One part of a transfer. The bus is held between parts.
enum Part<'a> {
    Write(&'a [u8]),
    /// Reads from an offset, which is written first.
    ReadAt(u8, &'a mut [u8]),
}

/// A monitor's bus: the controller, on one pair of pins.
pub struct Bus<'a, W> {
    pub registers: &'a W,
    /// The pin pair, as the Video BIOS Table numbers them on this chipset.
    pub pins: u8,
    pub pause_us: &'a dyn Fn(u32),
}

impl<W> core::fmt::Debug for Bus<'_, W> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Bus(pins {})", self.pins)
    }
}

impl<W: Registers + Write> Bus<'_, W> {
    /// Reads `into` from `offset` of the device at `address`. With `segment`,
    /// that 256-byte part of a monitor's identification.
    ///
    /// # Errors
    ///
    /// [`Error`].
    pub fn read(
        &self,
        address: u8,
        segment: Option<u8>,
        offset: u8,
        into: &mut [u8],
    ) -> Result<(), Error> {
        /// Where a monitor takes the segment (E-DDC).
        const SEGMENT: u8 = 0x30;
        self.retried(|b| {
            if let Some(s) = segment {
                b.part(SEGMENT, &mut Part::Write(&[s]))?;
            }
            b.part(address, &mut Part::ReadAt(offset, into))
        })
    }

    /// The identification (EDID) of the monitor on the bus: its first block
    /// and those that follow, as many as are read whole.
    ///
    /// # Errors
    ///
    /// [`Error`] if the first block cannot be read.
    pub fn identification(&self) -> Result<Vec<u8>, Error> {
        identification(Error::Corrupt, |device, segment, offset, into| {
            self.read(device, segment, offset, into)
        })
    }

    /// The fastest clock through the adaptor in a DisplayPort connector, in
    /// kHz (`drm_dp_dual_mode_detect`); `None` if nothing says it is one.
    pub fn adaptor(&self) -> Option<u32> {
        const ADAPTOR: u8 = 0x40;
        /// Of its second kind, which says how fast it is.
        const SECOND: u8 = 0xa0;
        const SLOWEST_KHZ: u32 = 165_000;
        // Some know no offsets: always from the start.
        let mut b = [0; 0x1e];
        self.read(ADAPTOR, None, 0, &mut b[..0x11]).ok()?;
        if b[0x10] != SECOND || self.read(ADAPTOR, None, 0, &mut b).is_err() {
            return Some(SLOWEST_KHZ);
        }
        Some(match b[0x1d] {
            0 | 0xff => SLOWEST_KHZ,
            n => u32::from(n) * 2500,
        })
    }

    /// Writes `bytes` to the device at `address`.
    ///
    /// # Errors
    ///
    /// [`Error`].
    pub fn write(&self, address: u8, bytes: &[u8]) -> Result<(), Error> {
        self.retried(|b| b.part(address, &mut Part::Write(bytes)))
    }

    /// Runs `f` with the controller on; twice if nothing answers the first
    /// time, as some passive adaptors do.
    fn retried(&self, mut f: impl FnMut(&Self) -> Result<(), Error>) -> Result<(), Error> {
        let w = self.registers;
        // The controller loses its clock in the middle of a transfer
        // otherwise (display workaround 0868).
        let gates = w.read(CLOCK_GATES).ok_or(Error::Window)?;
        w.write(CLOCK_GATES, gates | UNGATED);
        let mut result = Err(Error::NoAnswer);
        for _ in 0..2 {
            w.write(INTERRUPTS, 0);
            w.write(SELECT, u32::from(self.pins));
            result = f(self);
            match result {
                Ok(()) => {
                    w.write(COMMAND, STOP | GO);
                    result = self.idle();
                }
                Err(Error::NoAnswer) => {
                    // Cleared while the bus is active, the error stays.
                    if self.idle().is_err() {
                        result = Err(Error::TimedOut);
                    }
                    w.write(COMMAND, CLEAR);
                    w.write(COMMAND, 0);
                }
                Err(_) => {
                    w.write(COMMAND, CLEAR);
                    w.write(COMMAND, 0);
                }
            }
            w.write(SELECT, 0);
            if result != Err(Error::NoAnswer) {
                break;
            }
        }
        w.write(CLOCK_GATES, gates);
        result
    }

    fn part(&self, address: u8, part: &mut Part<'_>) -> Result<(), Error> {
        let w = self.registers;
        let command = |len: usize| {
            let len = u32::try_from(len)
                .ok()
                .filter(|l| (1..=MOST).contains(&(*l as usize)));
            let len = len.ok_or(Error::Length)?;
            Ok(HOLD | GO | len << 16 | u32::from(address) << 1)
        };
        w.write(INDEX2, 0);
        match part {
            Part::Write(bytes) => {
                let go = command(bytes.len())?;
                let mut words = bytes.chunks(4).map(word);
                w.write(DATA, words.next().unwrap_or(0));
                w.write(COMMAND, go);
                for word in words {
                    w.write(DATA, word);
                    self.wait(READY)?;
                }
            }
            Part::ReadAt(offset, into) => {
                let go = command(into.len())?;
                w.write(COMMAND, go | INDEXED | u32::from(*offset) << 8 | READ);
                for chunk in into.chunks_mut(4) {
                    self.wait(READY)?;
                    let word = w.read(DATA).ok_or(Error::Window)?.to_le_bytes();
                    chunk.copy_from_slice(&word[..chunk.len()]);
                }
            }
        }
        self.wait(HOLDING)
    }

    /// Waits for `bit`; four bytes take 0.4 ms, and a slow monitor may
    /// stretch the clock.
    fn wait(&self, bit: u32) -> Result<(), Error> {
        self.poll(|status| {
            if status & NO_ANSWER != 0 {
                Some(Err(Error::NoAnswer))
            } else {
                (status & bit != 0).then_some(Ok(()))
            }
        })
    }

    fn idle(&self) -> Result<(), Error> {
        self.poll(|status| (status & ACTIVE == 0).then_some(Ok(())))
    }

    fn poll(&self, done: impl Fn(u32) -> Option<Result<(), Error>>) -> Result<(), Error> {
        const LIMIT_US: u32 = 50_000;
        const STEP_US: u32 = 500;
        for _ in 0..LIMIT_US / STEP_US {
            let status = self.registers.read(STATUS).ok_or(Error::Window)?;
            if let Some(r) = done(status) {
                return r;
            }
            (self.pause_us)(STEP_US);
        }
        Err(Error::TimedOut)
    }
}

/// The identification (EDID) of a monitor whose I2C device `read` reads, by
/// device, segment and offset: its first block and those that follow, as many
/// as are read whole. `corrupt` is the error for one that does not add up.
///
/// # Errors
///
/// `read`'s, or `corrupt`, if the first block cannot be read.
pub fn identification<E>(
    corrupt: E,
    read: impl Fn(u8, Option<u8>, u8, &mut [u8]) -> Result<(), E>,
) -> Result<Vec<u8>, E>
where
    E: Copy,
{
    const MONITOR: u8 = 0x50;
    const BLOCK: usize = 128;
    /// Of more a monitor tells in a way of its own (HF-EEODB).
    const BLOCKS: u8 = 4;
    // A block that does not add up is read again: wires are long.
    const TRIES: usize = 4;
    let block = |n: u8| {
        let mut last = Err(corrupt);
        for _ in 0..TRIES {
            let mut b = [0; BLOCK];
            let segment = (n >= 2).then_some(n / 2);
            match read(MONITOR, segment, (n % 2) * 128, &mut b) {
                Ok(()) if b.iter().fold(0u8, |a, b| a.wrapping_add(*b)) == 0 => return Ok(b),
                Ok(()) => last = Err(corrupt),
                Err(e) => return Err(e),
            }
        }
        last
    };
    let first = block(0)?;
    let mut all = Vec::from(first);
    for n in 1..=first[126].min(BLOCKS - 1) {
        let Ok(b) = block(n) else { break };
        all.extend_from_slice(&b);
    }
    Ok(all)
}

fn word(bytes: &[u8]) -> u32 {
    let mut w = [0; 4];
    w[..bytes.len()].copy_from_slice(bytes);
    u32::from_le_bytes(w)
}

#[cfg(test)]
mod tests {
    use core::cell::{Cell, RefCell};
    use std::collections::BTreeMap;
    use std::vec::Vec;

    use super::*;

    /// The controller, with devices of 256 bytes to a segment on one bus.
    #[derive(Default)]
    struct Controller {
        devices: BTreeMap<u8, Vec<u8>>,
        /// How many first addresses go unanswered.
        deaf: Cell<u32>,
        silent: bool,
        gates: Cell<u32>,
        select: Cell<u32>,
        status: Cell<u32>,
        data: Cell<u32>,
        segment: Cell<usize>,
        /// Device, position, bytes left.
        reading: Cell<Option<(u8, usize, usize)>>,
        written: RefCell<Vec<(u8, u32, u32)>>,
    }

    impl Registers for Controller {
        fn read(&self, offset: u32) -> Option<u32> {
            Some(match offset {
                CLOCK_GATES => self.gates.get(),
                STATUS => self.status.get(),
                DATA => {
                    let (device, at, left) = self.reading.get().expect("a read under way");
                    let n = left.min(4);
                    let v = word(&self.devices[&device][at..at + n]);
                    let left = left - n;
                    self.reading
                        .set((left > 0).then_some((device, at + n, left)));
                    if left == 0 {
                        self.status.set(HOLDING | ACTIVE);
                    }
                    v
                }
                _ => 0,
            })
        }
    }

    impl Write for Controller {
        fn write(&self, offset: u32, value: u32) {
            match offset {
                CLOCK_GATES => self.gates.set(value),
                SELECT => self.select.set(value),
                DATA => self.data.set(value),
                COMMAND if value & CLEAR != 0 => self.status.set(0),
                COMMAND if value & GO != 0 => {
                    assert_ne!(self.gates.get() & UNGATED, 0);
                    if self.silent {
                        return;
                    }
                    if value & STOP != 0 {
                        self.segment.set(0);
                        self.status.set(0);
                        return;
                    }
                    let address = (value >> 1 & 0x7f).to_le_bytes()[0];
                    let deaf = self.deaf.get();
                    self.deaf.set(deaf.saturating_sub(1));
                    if deaf > 0 || self.select.get() != 2 || !self.devices.contains_key(&address) {
                        self.status.set(NO_ANSWER);
                        return;
                    }
                    let len = (value >> 16 & 0x1ff) as usize;
                    if value & READ != 0 {
                        assert_ne!(value & INDEXED, 0);
                        let at = self.segment.get() * 256 + (value >> 8 & 0xff) as usize;
                        self.reading.set(Some((address, at, len)));
                        self.status.set(READY | ACTIVE);
                    } else {
                        if address == 0x30 {
                            self.segment.set((self.data.get() & 0xff) as usize);
                        }
                        let n = u32::try_from(len).unwrap();
                        self.written
                            .borrow_mut()
                            .push((address, n, self.data.get()));
                        self.status.set(READY | HOLDING | ACTIVE);
                    }
                }
                _ => {}
            }
        }
    }

    fn monitor() -> Controller {
        let bytes = (0..1024u32).map(|n| (n % 251).to_le_bytes()[0]).collect();
        Controller {
            devices: BTreeMap::from([(0x50, bytes), (0x30, Vec::new())]),
            gates: Cell::new(5),
            ..Controller::default()
        }
    }

    fn bus(c: &Controller, pins: u8) -> Bus<'_, Controller> {
        Bus {
            registers: c,
            pins,
            pause_us: &|_| (),
        }
    }

    #[test]
    fn blocks_of_a_monitors_identification() {
        let c = monitor();
        let mut b = [0; 128];
        bus(&c, 2).read(0x50, None, 128, &mut b).unwrap();
        assert_eq!(b[..], c.devices[&0x50][128..256]);
        bus(&c, 2).read(0x50, Some(1), 0, &mut b).unwrap();
        assert_eq!(b[..], c.devices[&0x50][256..384]);
        let mut odd = [0; 7];
        bus(&c, 2).read(0x50, None, 3, &mut odd).unwrap();
        assert_eq!(odd, [3, 4, 5, 6, 7, 8, 9]);
        // Everything as it was.
        assert_eq!((c.gates.get(), c.select.get()), (5, 0));
    }

    #[test]
    fn a_whole_identification() {
        let mut c = monitor();
        // Four blocks that add up, the first saying that three follow.
        let mut bytes: Vec<u8> = (0..512u32).map(|n| (n % 7).to_le_bytes()[0]).collect();
        bytes[126] = 3;
        for b in bytes.chunks_mut(128) {
            b[127] = 0;
            b[127] = 0u8.wrapping_sub(b.iter().fold(0, |a, b| a.wrapping_add(*b)));
        }
        c.devices.insert(0x50, bytes.clone());
        assert_eq!(bus(&c, 2).identification(), Ok(bytes.clone()));
        // A bad third block ends it, a bad first is an error.
        bytes[300] ^= 1;
        c.devices.insert(0x50, bytes.clone());
        assert_eq!(bus(&c, 2).identification(), Ok(bytes[..256].to_vec()));
        bytes[3] ^= 1;
        c.devices.insert(0x50, bytes);
        assert_eq!(bus(&c, 2).identification(), Err(Error::Corrupt));
        assert_eq!(bus(&c, 4).identification(), Err(Error::NoAnswer));
    }

    #[test]
    fn a_first_silence_is_forgiven_a_second_not() {
        let c = monitor();
        let mut b = [0; 4];
        c.deaf.set(1);
        assert_eq!(bus(&c, 2).read(0x50, None, 0, &mut b), Ok(()));
        c.deaf.set(2);
        assert_eq!(bus(&c, 2).read(0x50, None, 0, &mut b), Err(Error::NoAnswer));
        assert_eq!(bus(&c, 4).read(0x50, None, 0, &mut b), Err(Error::NoAnswer));
        assert_eq!((c.gates.get(), c.select.get()), (5, 0));
    }

    #[test]
    fn a_dead_controller_and_bad_lengths() {
        let c = Controller {
            silent: true,
            ..monitor()
        };
        let mut b = [0; 4];
        assert_eq!(bus(&c, 2).read(0x50, None, 0, &mut b), Err(Error::TimedOut));
        let c = monitor();
        assert_eq!(bus(&c, 2).read(0x50, None, 0, &mut []), Err(Error::Length));
        assert_eq!(bus(&c, 2).write(0x50, &[0; 257]), Err(Error::Length));
        bus(&c, 2).write(0x50, &[0x20, 0]).unwrap();
        assert_eq!(*c.written.borrow(), [(0x50, 2, 0x20)]);
    }
}
