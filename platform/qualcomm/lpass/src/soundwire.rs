// SPDX-License-Identifier: BSD-2-Clause
//! Qualcomm's SoundWire controller, version 1.6 (specification 05 §5.3, §6): a link's start, the
//! registers of the device on it, and the ports that carry samples to it. The controller numbers
//! the devices itself; each link here has one, number 1.

use core::cell::Cell;
use core::fmt;

use crate::blocks::{Block, Io, Powered, Trouble};

const VERSION: usize = 0x0;
const CONFIG: usize = 0x4;
const STATUS: usize = 0x14;
const PARAMETERS: usize = 0x100;
const INTERRUPT_STATUS: usize = 0x200;
const INTERRUPT_MASK: usize = 0x204;
const INTERRUPT_CLEAR: usize = 0x208;
const WRITE_COMMAND: usize = 0x300;
const READ_COMMAND: usize = 0x304;
const FIFO_STATUS: usize = 0x30c;
const FIFO_CONFIG: usize = 0x314;
const ANSWER: usize = 0x318;
const ENUMERATOR: usize = 0x500;
/// Of device 1.
const DEVICE_ID: usize = 0x538;
/// Of bank 0; bank 1's is [`BANK`] on, as for the ports' registers.
const FRAME: usize = 0x101c;
/// Written when ports are set up; its meaning is not known.
const PORTS_SET: usize = 0x102c;
const BUS_CONTROL: usize = 0x1044;
const BUS_CONFIG: usize = 0x1048;
const DEVICES: usize = 0x1090;
/// The ports' registers, those of port 1 in bank 0, and what lies between two banks' and two ports'.
const PORT_CONTROL: usize = 0x1124;
const PORT_LANE: usize = 0x1128;
const PORT_WORD: usize = 0x112c;
const PORT_COLUMNS: usize = 0x1134;
const BANK: usize = 0x40;
const PORT: usize = 0x100;

const VERSION_1_6: u32 = 0x0106_0000;
/// 50 rows by 16 columns.
const FRAME_50_16: u8 = 0x0f;
/// Every interrupt; none is delivered to a processor, but the status shows them.
const INTERRUPTS: u32 = 0x1_ffff;
/// Carry on after a command no device took, and try it seven times.
const FIFO_SETTINGS: u32 = 1 << 31 | 7;
const DEVICE: u32 = 1;
const EVERY_DEVICE: u32 = 15;
/// A broadcast's number, and the interrupt that says it was done.
const BROADCAST: u32 = 15;
const BROADCAST_DONE: u32 = 1 << 10;
/// The numbers of read commands. The next one is a broadcast's.
const NUMBERS: u32 = 15;

/// The device registers that hold its identity, the highest byte first (`SCP_DevId_0`..`5`).
pub const SCP_DEVICE_ID: u16 = 0x50;

/// Of the device: the clock is about to stop.
const SCP_CONTROL: u16 = 0x44;
const STOP_NOW: u8 = 2;
/// The controller's word of it: the bus clashed, as it may when the clock comes back.
const CLASH: u32 = 1 << 3;

/// Of the device, for bank 0; bank 1's are 0x10 on. The first makes the bank the active one.
const SCP_FRAME: u16 = 0x60;
const SCP_CLOCK_SCALE: u16 = 0xe0;
/// Its port 1's, bank 0; another port's are 0x100 on.
const DP_MODE: u16 = 0x102;
const DP_WORD: u16 = 0x103;
const DP_ENABLE: u16 = 0x120;
const DP_INTERVAL: u16 = 0x122;
const DP_OFFSET: u16 = 0x124;
const DP_LANE: u16 = 0x128;

/// How a port takes its samples out of the frames: the same for the controller and the device.
struct PortSetting {
    number: u16,
    /// The channels it has, a bit each.
    channels: u8,
    /// Bits in a sample, less one. The device's port 4 has no such setting in the controller.
    word: u8,
    /// Between two samples, less one.
    interval: u8,
    offset: u8,
    lane: u8,
    columns: u32,
}

/// The ports that carry 48 kHz stereo to the headphones.
const PORTS: [PortSetting; 3] = [
    PortSetting {
        number: 1,
        channels: 3,
        word: 1,
        interval: 0x03,
        offset: 0,
        lane: 1,
        columns: 0xf0,
    },
    PortSetting {
        number: 2,
        channels: 1,
        word: 7,
        interval: 0x1f,
        offset: 0,
        lane: 0,
        columns: 0x63,
    },
    PortSetting {
        number: 4,
        channels: 1,
        word: NO_WORD,
        interval: 0x07,
        offset: 1,
        lane: 0,
        columns: 0xf0,
    },
];
const NO_WORD: u8 = 0xff;

impl PortSetting {
    /// The controller's register `at` for this port in `bank`.
    fn register(&self, at: usize, bank: usize) -> usize {
        at + PORT * usize::from(self.number - 1) + BANK * bank
    }

    /// The device's.
    fn of_device(&self, at: u16, bank: usize) -> u16 {
        at + 0x100 * (self.number - 1) + if bank == 0 { 0 } else { 0x10 }
    }

    fn control(&self, on: bool) -> u32 {
        let channels = if on { self.channels } else { 0 };
        u32::from_le_bytes([self.interval, self.offset, 0, channels])
    }
}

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

/// Resets what gates a controller's clock.
fn pulse<I: Io>(hw: &Powered<I>, reset: Block) -> Result<(), Trouble> {
    hw.update(reset, 0, 0, 2)?;
    hw.wait_us(1);
    hw.update(reset, 0, 2, 0)
}

/// A link that runs, with a device on it.
#[derive(Debug)]
pub struct Link<'a, I> {
    hw: &'a Powered<I>,
    controller: Block,
    reset: Block,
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
        pulse(hw, place.reset)?;

        let c = place.controller;
        let version = hw.read(c, VERSION)?;
        if version != VERSION_1_6 {
            return Err(Trouble::Version(version));
        }
        hw.write(c, FRAME, FRAME_50_16.into())?;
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
            reset: place.reset,
            depth,
            number: Cell::new(0),
        })
    }

    /// Stops the link's clock. The device keeps its number and its settings.
    pub fn stop(&self) -> Result<(), Trouble> {
        self.waiting(|n| n == 0)?;
        self.broadcast(SCP_CONTROL, STOP_NOW)?;
        self.hw.wait_us(300);
        Ok(())
    }

    /// Starts it again, the blocks' clocks running.
    pub fn restart(&self) -> Result<(), Trouble> {
        let (hw, c) = (self.hw, self.controller);
        pulse(hw, self.reset)?;
        hw.write(c, BUS_CONTROL, 2)?;
        hw.write(c, INTERRUPT_CLEAR, CLASH)?;
        hw.write(c, INTERRUPT_MASK, INTERRUPTS)?;
        hw.wait_us(100);
        hw.poll((c, STATUS), (100, 500), |v| v & 1 != 0)?
            .ok_or(Trouble::NoFrames)?;
        // The device needs a while to follow the clock again.
        let mut last = Trouble::NoAnswer;
        for _ in 0..20 {
            match self.read(SCP_DEVICE_ID) {
                Ok(_) => return Ok(()),
                Err(e @ (Trouble::NoAnswer | Trouble::Stuck)) => last = e,
                Err(e) => return Err(e),
            }
        }
        Err(last)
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

    /// The next command's number, once the controller has room for it.
    fn next(&self) -> Result<u32, Trouble> {
        let number = self.number.get();
        self.number.set((number + 1) % NUMBERS);
        self.room()?;
        Ok(number)
    }

    fn room(&self) -> Result<(), Trouble> {
        self.waiting(|n| n < self.depth)
    }

    fn waiting(&self, ok: impl Fn(u32) -> bool) -> Result<(), Trouble> {
        self.hw
            .poll((self.controller, FIFO_STATUS), (30, 500), |v| {
                ok(v >> 8 & 0x1f)
            })?
            .ok_or(Trouble::Stuck)?;
        Ok(())
    }

    /// Waits `us` from when the device has got all that was written.
    pub fn settle(&self, us: u64) -> Result<(), Trouble> {
        self.waiting(|n| n == 0)?;
        self.hw.wait_us(us);
        Ok(())
    }

    /// Writes register `at` of the device. Nothing tells whether it took it.
    pub fn write(&self, at: u16, v: u8) -> Result<(), Trouble> {
        let number = self.next()?;
        let command = u32::from(v) << 24 | DEVICE << 20 | number << 16 | u32::from(at);
        self.hw.write(self.controller, WRITE_COMMAND, command)
    }

    /// Writes it for every device, and waits until that is done.
    fn broadcast(&self, at: u16, v: u8) -> Result<(), Trouble> {
        let c = self.controller;
        self.hw.write(c, INTERRUPT_CLEAR, BROADCAST_DONE)?;
        self.room()?;
        let command = u32::from(v) << 24 | EVERY_DEVICE << 20 | BROADCAST << 16 | u32::from(at);
        self.hw.write(c, WRITE_COMMAND, command)?;
        let done = |v: u32| v & BROADCAST_DONE != 0;
        let seen = self
            .hw
            .poll((c, INTERRUPT_STATUS), (100, 500), done)?
            .ok_or(Trouble::Stuck)?;
        self.hw.write(c, INTERRUPT_CLEAR, seen)
    }

    /// Sets the ports up in `bank`, with no channel on.
    fn set_ports(&self, bank: usize) -> Result<(), Trouble> {
        let c = self.controller;
        for p in &PORTS {
            self.write(p.of_device(DP_MODE, 0), 0)?;
            self.write(p.of_device(DP_WORD, 0), p.word)?;
            self.write(p.of_device(DP_INTERVAL, bank), p.interval)?;
            self.write(p.of_device(DP_OFFSET, bank), p.offset)?;
            self.write(p.of_device(DP_LANE, bank), p.lane)?;
            self.settle(400)?;
        }
        for p in &PORTS {
            let write = |at, v| self.hw.write(c, p.register(at, bank), v);
            write(PORT_CONTROL, p.control(false))?;
            write(PORT_LANE, u32::from(p.lane))?;
            write(PORT_COLUMNS, p.columns)?;
            if p.word != NO_WORD {
                self.hw
                    .write(c, p.register(PORT_WORD, 0), u32::from(p.word))?;
            }
        }
        self.hw.write(c, PORTS_SET, u32::MAX)?;
        self.write(
            if bank == 0 {
                SCP_CLOCK_SCALE
            } else {
                SCP_CLOCK_SCALE + 0x10
            },
            1,
        )
    }

    /// Turns the ports' channels on or off in `bank`: the device's, then the controller's.
    fn channels(&self, bank: usize, on: bool) -> Result<(), Trouble> {
        for p in &PORTS {
            let channels = if on { p.channels } else { 0 };
            self.write(p.of_device(DP_ENABLE, bank), channels)?;
        }
        for p in &PORTS {
            let at = p.register(PORT_CONTROL, bank);
            self.hw.write(self.controller, at, p.control(on))?;
        }
        Ok(())
    }

    /// Has both ends go over to `bank` at the next frame.
    fn switch(&self, bank: usize) -> Result<(), Trouble> {
        self.hw
            .write(self.controller, FRAME + BANK * bank, FRAME_50_16.into())?;
        let at = if bank == 0 {
            SCP_FRAME
        } else {
            SCP_FRAME + 0x10
        };
        self.broadcast(at, FRAME_50_16)
    }

    /// Has the link carry samples: the ports come on with a change from bank 1 to bank 0.
    pub fn ports_on(&self) -> Result<(), Trouble> {
        self.set_ports(1)?;
        self.switch(1)?;
        self.settle(900)?;
        self.set_ports(0)?;
        self.channels(0, true)?;
        self.switch(0)
    }

    /// Ends that, with a change to bank 1, where the channels are off.
    pub fn ports_off(&self) -> Result<(), Trouble> {
        self.channels(1, false)?;
        self.set_ports(1)?;
        self.switch(1)?;
        self.settle(1000)?;
        self.channels(0, false)
    }

    /// Reads register `at` of the device.
    pub fn read(&self, at: u16) -> Result<u8, Trouble> {
        let c = self.controller;
        let number = self.next()?;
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
