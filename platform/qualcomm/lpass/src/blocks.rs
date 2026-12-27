// SPDX-License-Identifier: BSD-2-Clause
//! The sound hardware's register blocks, their power and their clocks (specification 05 §3.4,
//! §5.1, §5.2).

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

/// The blocks' clocks: the register, the bits to clear, those to set. The frame clock starts
/// from zero in the voice block, which hands it to the others; the links are held in reset
/// while their clocks start.
const CLOCKS: [(Block, usize, u32, u32); 19] = [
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
    (Block::Playback, 0x108, 0, 2),
    (Block::Recording, 0x08, 0, 2),
    (Block::Voice, 0x08, 0, 2),
    (Block::Playback, 0x108, 0, 1),
    (Block::Recording, 0x08, 0, 1),
    (Block::Voice, 0x08, 0, 1),
    (Block::Playback, 0x108, 2, 0),
    (Block::Recording, 0x08, 2, 0),
    (Block::Voice, 0x08, 2, 0),
];

/// The hardware before the DSP was asked for its power.
#[derive(Debug)]
pub struct Unpowered<I>(I);

/// The hardware with its power on.
#[derive(Debug)]
pub struct Powered<I>(I);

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
        Ok(Powered(self.0))
    }
}

impl<I: Io> Powered<I> {
    /// A register, if the hardware still has its power.
    pub(crate) fn read(&self, block: Block, at: usize) -> Result<u32, Trouble> {
        self.0
            .alive()
            .then(|| self.0.read(block, at))
            .ok_or(Trouble::Gone)
    }

    pub(crate) fn write(&self, block: Block, at: usize, v: u32) -> Result<(), Trouble> {
        self.0
            .alive()
            .then(|| self.0.write(block, at, v))
            .ok_or(Trouble::Gone)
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
        self.0.wait_us(us);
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

    /// Starts the clocks of the blocks, and those of the links, for the first time.
    pub fn start_clocks(&self) -> Result<(), Trouble> {
        for (block, at, clear, set) in CLOCKS {
            self.update(block, at, clear, set)?;
        }
        Ok(())
    }
}
