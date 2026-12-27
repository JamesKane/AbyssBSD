// SPDX-License-Identifier: BSD-2-Clause
//! Qualcomm's SoundWire controller, version 1.6 (specification 05 §5.3, §6), as far as reading
//! the registers of the device on a link. The controller numbers the devices itself; each link
//! here has one, number 1.

use core::cell::Cell;
use core::fmt;

use crate::blocks::{Block, Io, Powered, Trouble};

const VERSION: usize = 0x0;
const CONFIG: usize = 0x4;
const STATUS: usize = 0x14;
const PARAMETERS: usize = 0x100;
const INTERRUPT_MASK: usize = 0x204;
const INTERRUPT_CLEAR: usize = 0x208;
const READ_COMMAND: usize = 0x304;
const FIFO_STATUS: usize = 0x30c;
const FIFO_CONFIG: usize = 0x314;
const ANSWER: usize = 0x318;
const ENUMERATOR: usize = 0x500;
/// Of device 1.
const DEVICE_ID: usize = 0x538;
const FRAME: usize = 0x101c;
const BUS_CONTROL: usize = 0x1044;
const BUS_CONFIG: usize = 0x1048;
const DEVICES: usize = 0x1090;

const VERSION_1_6: u32 = 0x0106_0000;
/// 50 rows by 16 columns.
const FRAME_50_16: u32 = 0x0f;
/// Every interrupt; none is delivered to a processor, but the status shows them.
const INTERRUPTS: u32 = 0x1_ffff;
/// Carry on after a command no device took, and try it seven times.
const FIFO_SETTINGS: u32 = 1 << 31 | 7;
const DEVICE: u32 = 1;
/// The numbers of read commands. The next one is a broadcast's.
const NUMBERS: u32 = 15;

/// The device registers that hold its identity, the highest byte first (`SCP_DevId_0`..`5`).
pub const SCP_DEVICE_ID: u16 = 0x50;

/// Where a link's parts are.
#[derive(Debug)]
pub struct Place {
    controller: Block,
    reset: Block,
    /// The pins, and what the low nine bits of each one's register get: bias, function, drive.
    pins: [(usize, u32); 3],
    /// The pins' fields of the slew rates.
    slew: (u32, u32),
}

/// The link the chip gets its samples on.
pub const PLAYBACK: Place = Place {
    controller: Block::PlaybackLink,
    reset: Block::PlaybackLinkReset,
    pins: [(3, CLOCK_PIN), (4, DATA_PIN), (5, DATA_PIN)],
    slew: (0x3f00, 0x1500),
};

/// The link the chip's registers are on.
pub const RECORDING: Place = Place {
    controller: Block::RecordingLink,
    reset: Block::RecordingLinkReset,
    pins: [(0, CLOCK_PIN), (1, DATA_PIN), (2, DATA_PIN)],
    slew: (0x3f, 0x15),
};

/// The link's function, 2 mA, no bias; and the same with a bias that keeps the level.
const CLOCK_PIN: u32 = 0x4;
const DATA_PIN: u32 = 0x6;
const PIN_BITS: u32 = 0x1ff;

/// A SoundWire device's identity, 48 bits.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct DeviceId([u8; 6]);

impl DeviceId {
    /// As the controller keeps it, in two words.
    pub(crate) fn of_controller(low: u32, high: u32) -> Self {
        let [a, b, c, d] = low.to_le_bytes();
        let [e, f, _, _] = high.to_le_bytes();
        Self([a, b, c, d, e, f])
    }

    /// Its maker, by MIPI's numbers.
    #[must_use]
    pub fn maker(self) -> u16 {
        u16::from_be_bytes([self.0[1], self.0[2]])
    }

    /// The maker's number for it.
    #[must_use]
    pub fn part(self) -> u16 {
        u16::from_be_bytes([self.0[3], self.0[4]])
    }
}

impl fmt::Display for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("0x")?;
        self.0.iter().try_for_each(|b| write!(f, "{b:02x}"))
    }
}

impl fmt::Debug for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// A link that runs, with a device on it.
#[derive(Debug)]
pub struct Link<'a, I> {
    hw: &'a Powered<I>,
    controller: Block,
    /// Commands the controller holds.
    depth: u32,
    number: Cell<u32>,
}

impl<'a, I: Io> Link<'a, I> {
    /// Starts the link at `place` for the first time, the blocks' clocks running and the chip out
    /// of reset, and waits for its device.
    pub fn start(hw: &'a Powered<I>, place: &Place) -> Result<Self, Trouble> {
        for (pin, bits) in place.pins {
            hw.update(Block::Pins, 0x1000 * pin, PIN_BITS, bits)?;
        }
        hw.update(Block::PinSlew, 0, place.slew.0, place.slew.1)?;
        hw.update(place.reset, 0, 0, 2)?;
        hw.wait_us(1);
        hw.update(place.reset, 0, 2, 0)?;

        let c = place.controller;
        let version = hw.read(c, VERSION)?;
        if version != VERSION_1_6 {
            return Err(Trouble::Version(version));
        }
        hw.write(c, FRAME, FRAME_50_16)?;
        hw.write(c, ENUMERATOR, 1)?;
        hw.write(c, INTERRUPT_MASK, INTERRUPTS)?;
        // Commands allowed between two looks at the devices.
        hw.update(c, BUS_CONFIG, 0x1f << 17, 0x1f << 17)?;
        hw.write(c, BUS_CONTROL, 2)?;
        hw.write(c, FIFO_CONFIG, FIFO_SETTINGS)?;
        // Enabled only with its interrupts as pulses.
        hw.write(c, CONFIG, 1)?;
        hw.write(c, CONFIG, 2)?;
        hw.write(c, INTERRUPT_CLEAR, u32::MAX)?;
        hw.write(c, CONFIG, 3)?;
        hw.poll((c, STATUS), (100, 500), |v| v & 1 != 0)?
            .ok_or(Trouble::NoFrames)?;
        let depth = hw.read(c, PARAMETERS)? >> 10 & 0x1f;
        // Two bits a device: attached, or attached and asking for attention.
        let there = |v: u32| matches!(v >> (2 * DEVICE) & 3, 1 | 2);
        hw.poll((c, DEVICES), (50, 10_000), there)?
            .ok_or(Trouble::NoDevice)?;
        Ok(Self {
            hw,
            controller: c,
            depth,
            number: Cell::new(0),
        })
    }

    /// The device's identity as the controller saw it.
    pub fn device(&self) -> Result<DeviceId, Trouble> {
        let low = self.hw.read(self.controller, DEVICE_ID)?;
        let high = self.hw.read(self.controller, DEVICE_ID + 4)?;
        Ok(DeviceId::of_controller(low, high))
    }

    /// Its identity as it tells it itself.
    pub fn ask_device(&self) -> Result<DeviceId, Trouble> {
        let mut id = [0; 6];
        for (b, at) in id.iter_mut().zip(SCP_DEVICE_ID..) {
            *b = self.read(at)?;
        }
        Ok(DeviceId(id))
    }

    /// Reads register `at` of the device.
    pub fn read(&self, at: u16) -> Result<u8, Trouble> {
        let c = self.controller;
        let number = self.number.get();
        self.number.set((number + 1) % NUMBERS);
        self.hw
            .poll((c, FIFO_STATUS), (30, 500), |v| v >> 8 & 0x1f < self.depth)?
            .ok_or(Trouble::Stuck)?;
        // An answer that came too late for its own command must not be taken for this one's.
        self.drain(|_| None::<()>)?;
        let command = 1 << 24 | DEVICE << 20 | number << 16 | u32::from(at);
        self.hw.write(c, READ_COMMAND, command)?;
        for _ in 0..40 {
            let mine = self.drain(|v| (v >> 8 & 0xf == number).then_some((v & 0xff) as u8))?;
            if let Some(v) = mine {
                return Ok(v);
            }
            self.hw.wait_us(250);
        }
        Err(Trouble::NoAnswer)
    }

    /// Takes the answers that are there, up to the first that `want` wants. Reading one removes it.
    fn drain<T>(&self, want: impl Fn(u32) -> Option<T>) -> Result<Option<T>, Trouble> {
        let there = self.hw.read(self.controller, FIFO_STATUS)? >> 16 & 0x1f;
        for _ in 0..there {
            let v = self.hw.read(self.controller, ANSWER)?;
            if let Some(t) = want(v) {
                return Ok(Some(t));
            }
        }
        Ok(None)
    }
}
