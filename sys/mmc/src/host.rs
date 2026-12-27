// SPDX-License-Identifier: BSD-2-Clause
//! What a card controller does for the card layer (FreeBSD's `mmcbr`
//! interface, with a request that returns when it is done).

use sched::Sleepable;
use vm::object::IoBuf;

/// How a request failed (`MMC_ERR_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MmcError {
    /// The card did not answer, or did not finish.
    Timeout,
    /// The command or data was damaged on the way.
    BadCrc,
    /// The answer was not to the command sent, or was cut short.
    Fifo,
    /// The card or controller refused.
    Failed,
    /// The request makes no sense for the card or controller.
    Invalid,
    /// The card is no longer in its slot.
    Gone,
}

impl MmcError {
    /// FreeBSD's number for it (a card that is gone: that of a failure).
    #[must_use]
    pub fn code(self) -> u32 {
        match self {
            Self::Timeout => 1,
            Self::BadCrc => 2,
            Self::Fifo => 3,
            Self::Failed | Self::Gone => 4,
            Self::Invalid => 5,
        }
    }

    /// Its name in `mmcsd`'s messages.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Timeout => "Timeout",
            Self::BadCrc => "Bad CRC",
            Self::Fifo => "Fifo",
            Self::Failed | Self::Gone => "Failed",
            Self::Invalid => "Invalid",
        }
    }
}

/// The form of a command's answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Response {
    None,
    /// R1, R6, R7: checked, and naming its command.
    Short,
    /// R1b: as [`Response::Short`], and the card may be busy after it.
    Busy,
    /// R2: 136 bits, checked.
    Long,
    /// R3: neither checked nor naming its command.
    Unchecked,
}

/// Which way a request's data goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Read,
    Write,
}

/// A command, and the data that goes with it.
#[derive(Debug)]
pub struct Request {
    pub opcode: u8,
    pub arg: u32,
    pub response: Response,
    /// Its data's direction, if it moves any.
    pub direction: Option<Direction>,
    /// The data. Back when the request returns, unless the controller
    /// would not let go of it: then it is empty.
    pub buf: IoBuf,
    /// More than one block: the controller stops the transfer at its end.
    pub stop: bool,
    /// The answer: the first word, or for [`Response::Long`] all four,
    /// the most significant first.
    pub answer: [u32; 4],
    /// The answer to the command that stopped the transfer.
    pub stopped: u32,
}

impl Request {
    /// A command without data.
    #[must_use]
    pub fn new(opcode: u8, arg: u32, response: Response) -> Self {
        Self {
            opcode,
            arg,
            response,
            direction: None,
            buf: IoBuf::default(),
            stop: false,
            answer: [0; 4],
            stopped: 0,
        }
    }

    /// The command with data.
    #[must_use]
    pub fn data(mut self, direction: Direction, buf: IoBuf) -> Self {
        self.direction = Some(direction);
        self.stop = buf.len() > crate::proto::SECTOR;
        self.buf = buf;
        self
    }
}

/// How the bus is driven (`struct mmc_ios`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ios {
    /// The supply, as a bit number of the operating conditions; `None` is
    /// off.
    pub vdd: Option<u32>,
    /// Hz; 0 stops the clock.
    pub clock: u32,
    /// Four data lines rather than one.
    pub four_bit: bool,
}

impl Ios {
    /// No power, no clock.
    pub const OFF: Self = Self {
        vdd: None,
        clock: 0,
        four_bit: false,
    };
}

/// What a controller can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostCaps {
    /// The supplies it has, as bits of the operating conditions.
    pub voltages: u32,
    /// Its fastest clock, in Hz.
    pub max_clock: u32,
    /// It has the high-speed timing (up to 50 MHz).
    pub high_speed: bool,
    pub four_bit: bool,
    /// The most blocks one request may move.
    pub max_blocks: u32,
}

/// A controller with one slot. Requests are made one at a time.
pub trait Host: Send + Sync {
    /// What it can do.
    fn caps(&self) -> HostCaps;
    /// Drives the bus as `ios` says.
    fn set_ios(&self, s: &Sleepable, ios: &Ios);
    /// Runs `req`, asleep until it is done.
    fn request(&self, s: &Sleepable, req: &mut Request) -> Result<(), MmcError>;
    /// Whether the card's write-protect switch is set.
    fn read_only(&self) -> bool;
    /// Sleeps `ms` milliseconds.
    fn sleep_ms(&self, s: &Sleepable, ms: u64);
}
