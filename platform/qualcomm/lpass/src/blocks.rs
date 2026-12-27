// SPDX-License-Identifier: BSD-2-Clause
//! The sound hardware's register blocks, their power and their clocks (specification 05 §3.4,
//! §5.1, §5.2).

use core::cell::Cell;

use qcom_spf::gpr::Error;
use qcom_spf::resource::{self, Clock, Resource};

/// A register window, in the order the platform description lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Block {
    Playback,
    PlaybackLink,
    Recording,
    PlaybackLinkReset,
    RecordingLink,
    /// Makes the frame clock of all blocks, and the recording block's link's.
    Voice,
    Pins,
    RecordingLinkReset,
    PinSlew,
}

/// How many there are.
pub const BLOCKS: usize = 9;

/// The registers, for this module and its tests: what makes one must not hand it out.
pub trait Io {
    fn read(&self, block: Block, at: usize) -> u32;
    fn write(&self, block: Block, at: usize, v: u32);
    /// Waits, asleep if it is long.
    fn wait_us(&self, us: u64);
    /// Whether the DSP, which keeps the power on, still runs.
    fn alive(&self) -> bool;
}

/// Why the hardware is not in use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// The DSP refused this, or did not answer.
    NoPower(Resource, Error),
    /// The DSP went down, and the power with it.
    Gone,
    /// The clocks are off.
    Asleep,
    /// Not a link controller this driver knows: its version.
    Version(u32),
    /// The link makes no frames.
    NoFrames,
    /// No device answers on the link.
    NoDevice,
    /// The link takes no more commands.
    Stuck,
    /// The device did not answer a read.
    NoAnswer,
    /// A register of the device does not keep what is written: its address, and what it holds.
    NotKept(u16, u8),
}

/// 19.2 MHz, the rate of every clock.
const RATE: u32 = 19_200_000;

/// What the DSP is asked for, in this order.
pub const SUPPLIES: [Resource; 6] = [
    Resource::Block(resource::Block::Core),
    Resource::Block(resource::Block::Codec),
    Resource::Clock(Clock::Record, RATE),
    Resource::Clock(Clock::RecordDouble, RATE),
    Resource::Clock(Clock::PlaybackRecord, RATE),
    Resource::Clock(Clock::PlaybackRecordDouble, RATE),
];

/// How many of them are kept for good: they keep the settings of the blocks and of the chip, and
/// let the chip ask for its link's clock.
const KEPT: usize = 2;

/// Bits of a register: those to clear, and those to set.
type Change = (Block, usize, u32, u32);

/// The blocks' clocks. The frame clock starts from zero in the voice block, which hands it to the
/// others.
const CLOCKS: [Change; 10] = [
    (Block::Voice, 0x00, 0, 1),
    (Block::Voice, 0x04, 0, 3),
    (Block::Voice, 0x04, 2, 0),
    (Block::Voice, 0x80, 0, 2),
    (Block::Playback, 0x100, 0, 3),
    (Block::Playback, 0x104, 2, 0),
    (Block::Playback, 0x104, 0, 1),
    (Block::Recording, 0x90, 0, 1),
    (Block::Recording, 0x00, 0, 1),
    (Block::Recording, 0x04, 0, 1),
];

/// The links' clocks. The first time, the links are held in reset while they start.
const LINKS: [(Block, usize); 3] = [
    (Block::Playback, 0x108),
    (Block::Recording, 0x08),
    (Block::Voice, 0x08),
];

/// All of them off, after those of the links.
const CLOCKS_OFF: [Change; 8] = [
    (Block::Recording, 0x04, 1, 0),
    (Block::Recording, 0x00, 1, 0),
    (Block::Playback, 0x104, 1, 0),
    (Block::Playback, 0x104, 0, 2),
    (Block::Playback, 0x100, 3, 0),
    (Block::Voice, 0x00, 1, 0),
    (Block::Voice, 0x04, 1, 0),
    (Block::Voice, 0x80, 2, 0),
];

/// The way of 48 kHz stereo through the playback block to the headphones' ports: a register, its
/// value when on, and its value when off. The digital volume is left alone, at 0 dB.
const PATHS: [(usize, u32, u32); 30] = [
    (0x028, 0x80, 0x00),
    (0x03c, 0x80, 0x00),
    (0x07c, 0x08, 0x00),
    (0x08c, 0x08, 0x00),
    (0x200, 0x01, 0x00),
    (0x208, 0x00, 0x02),
    (0x21c, 0x00, 0x01),
    (0x220, 0xc0, 0x00),
    (0x81c, 0x08, 0x28),
    (0x85c, 0x08, 0x28),
    (0xa2c, 0x50, 0x00),
    (0xaac, 0x50, 0x00),
    // Left is the first channel the DSP sends, right the second.
    (0x180, 0x05, 0x00),
    (0x188, 0x06, 0x00),
    (0x404, 0x4c, 0x00),
    (0x408, 0x65, 0x64),
    (0x410, 0x03, 0x00),
    (0x424, 0x0c, 0x08),
    (0x42c, 0x14, 0x00),
    (0x434, 0x02, 0x00),
    (0x440, 0x09, 0x08),
    (0x484, 0x4c, 0x00),
    (0x488, 0x65, 0x64),
    (0x490, 0x03, 0x00),
    (0x4a4, 0x0c, 0x08),
    (0x4ac, 0x14, 0x00),
    (0x4b4, 0x02, 0x00),
    (0x4c0, 0x09, 0x08),
    // Their clocks, at 48 kHz.
    (0x400, 0x24, 0x04),
    (0x480, 0x24, 0x04),
];

/// The hardware before the DSP was asked for its power.
#[derive(Debug)]
pub struct Unpowered<I>(I);

/// The hardware with its power on. Its registers are reached only while its clocks run too.
#[derive(Debug)]
pub struct Powered<I> {
    io: I,
    clocked: Cell<bool>,
}

impl<I: Io> Unpowered<I> {
    pub fn new(io: I) -> Self {
        Self(io)
    }

    /// Asks the DSP for each supply with `request`. They are not given back: the power keeps the
    /// blocks' and the chip's settings.
    pub fn power(
        self,
        mut request: impl FnMut(Resource) -> Result<(), Error>,
    ) -> Result<Powered<I>, Trouble> {
        for r in SUPPLIES {
            request(r).map_err(|e| Trouble::NoPower(r, e))?;
        }
        Ok(Powered {
            io: self.0,
            clocked: Cell::new(true),
        })
    }
}

impl<I: Io> Powered<I> {
    fn reachable(&self) -> Result<(), Trouble> {
        if !self.io.alive() {
            Err(Trouble::Gone)
        } else if self.clocked.get() {
            Ok(())
        } else {
            Err(Trouble::Asleep)
        }
    }

    /// A register, if the hardware still has its power.
    pub(crate) fn read(&self, block: Block, at: usize) -> Result<u32, Trouble> {
        self.reachable()?;
        Ok(self.io.read(block, at))
    }

    pub(crate) fn write(&self, block: Block, at: usize, v: u32) -> Result<(), Trouble> {
        self.reachable()?;
        self.io.write(block, at, v);
        Ok(())
    }

    /// Clears and sets bits of a register, leaving the others.
    pub(crate) fn update(
        &self,
        block: Block,
        at: usize,
        clear: u32,
        set: u32,
    ) -> Result<(), Trouble> {
        let v = self.read(block, at)?;
        self.write(block, at, v & !clear | set)
    }

    pub(crate) fn wait_us(&self, us: u64) {
        self.io.wait_us(us);
    }

    /// Looks at a register at most `tries` times, `us` apart, until `done` accepts it: its value.
    pub(crate) fn poll(
        &self,
        (block, at): (Block, usize),
        (tries, us): (u32, u64),
        done: impl Fn(u32) -> bool,
    ) -> Result<Option<u32>, Trouble> {
        for _ in 0..tries {
            let v = self.read(block, at)?;
            if done(v) {
                return Ok(Some(v));
            }
            self.wait_us(us);
        }
        let v = self.read(block, at)?;
        Ok(done(v).then_some(v))
    }

    /// Opens the way through the playback block.
    pub fn paths_on(&self) -> Result<(), Trouble> {
        for (at, on, _) in PATHS {
            self.write(Block::Playback, at, on)?;
        }
        Ok(())
    }

    /// Closes it, in the reverse order.
    pub fn paths_off(&self) -> Result<(), Trouble> {
        for (at, _, off) in PATHS.into_iter().rev() {
            self.write(Block::Playback, at, off)?;
        }
        Ok(())
    }

    /// Starts the clocks of the blocks, and those of the links, for the first time.
    pub fn start_clocks(&self) -> Result<(), Trouble> {
        self.change(&CLOCKS)?;
        self.links(0, 2)?;
        self.links(0, 1)?;
        self.links(2, 0)
    }

    fn change(&self, all: &[Change]) -> Result<(), Trouble> {
        for &(block, at, clear, set) in all {
            self.update(block, at, clear, set)?;
        }
        Ok(())
    }

    fn links(&self, clear: u32, set: u32) -> Result<(), Trouble> {
        for (block, at) in LINKS {
            self.update(block, at, clear, set)?;
        }
        Ok(())
    }

    /// Stops the clocks, the links having stopped, and gives them back with `release`. No register
    /// can be reached afterwards.
    pub fn stop_clocks(
        &self,
        mut release: impl FnMut(Resource) -> Result<(), Error>,
    ) -> Result<(), Trouble> {
        self.links(1, 0)?;
        self.change(&CLOCKS_OFF)?;
        self.clocked.set(false);
        for r in SUPPLIES.into_iter().skip(KEPT).rev() {
            // One that is not taken back runs on, and does no harm.
            let _ = release(r);
        }
        Ok(())
    }

    /// Starts them again: the blocks have kept their settings.
    pub fn restart_clocks(
        &self,
        mut request: impl FnMut(Resource) -> Result<(), Error>,
    ) -> Result<(), Trouble> {
        self.clocked.set(false);
        for r in SUPPLIES.into_iter().skip(KEPT) {
            request(r).map_err(|e| Trouble::NoPower(r, e))?;
        }
        self.clocked.set(true);
        self.change(&CLOCKS)?;
        self.links(0, 1)
    }
}
