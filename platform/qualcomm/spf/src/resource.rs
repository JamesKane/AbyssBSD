// SPDX-License-Identifier: BSD-2-Clause
//! Requests for the sound hardware's power and clocks, which belong to the DSP. A register of a
//! block without its clocks must not be touched: the bus hangs.
//!
//! The DSP counts the requests for each: every one must be released.

use alloc::vec::Vec;

use crate::gpr::Error;
use crate::{bytes, word};

/// The module that keeps them, and its commands and answers.
pub const KEEPER: u32 = 2;
pub const REQUEST: u32 = 0x0100_100f;
pub const REQUESTED: u32 = 0x0200_1002;
pub const RELEASE: u32 = 0x0100_1010;
pub const RELEASED: u32 = 0x0200_1003;

const CLOCK: u32 = 0x0800_102c;
const BLOCK: u32 = 0x0800_1032;

/// A part of the sound hardware that is powered as a whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
    /// The digital blocks beside the DSP.
    Core = 1,
    /// Their link to the codec.
    Codec = 2,
}

/// A clock of those blocks. Each block has one, and one at twice its rate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clock {
    Voice = 0x307,
    VoiceDouble = 0x308,
    Record = 0x30c,
    RecordDouble = 0x30d,
    Playback = 0x30e,
    PlaybackDouble = 0x30f,
    /// The playback block's own, made from the recording block's.
    PlaybackRecord = 0x312,
    PlaybackRecordDouble = 0x313,
}

/// What can be asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resource {
    Block(Block),
    /// A clock, and its rate.
    Clock(Clock, u32),
}

impl Resource {
    fn parameter(self) -> u32 {
        match self {
            Self::Block(_) => BLOCK,
            Self::Clock(..) => CLOCK,
        }
    }

    /// The payload of [`REQUEST`].
    #[must_use]
    pub fn request(self) -> Vec<u8> {
        match self {
            Self::Block(b) => self.payload(&[b as u32]),
            // One clock, with no divider tied to it, from the usual source.
            Self::Clock(c, hz) => self.payload(&[1, c as u32, hz, 1, 0]),
        }
    }

    /// The payload of [`RELEASE`].
    #[must_use]
    pub fn release(self) -> Vec<u8> {
        match self {
            Self::Block(b) => self.payload(&[b as u32]),
            Self::Clock(c, _) => self.payload(&[1, c as u32]),
        }
    }

    fn payload(self, body: &[u32]) -> Vec<u8> {
        let size = u32::try_from(body.len() * 4).unwrap_or(0);
        // In the message itself, not in shared memory; then one parameter of the keeper.
        let mut p = bytes(&[0, 0, 0, 16 + size, KEEPER, self.parameter(), size, 0]);
        p.extend(bytes(body));
        p
    }

    /// Reads the payload of [`REQUESTED`] or [`RELEASED`].
    pub fn answer(self, payload: &[u8]) -> Result<(), Error> {
        match (word(payload, 0), word(payload, 4)) {
            (Some(p), Some(0)) if p == self.parameter() => Ok(()),
            (Some(p), Some(e)) if p == self.parameter() => Err(Error::Refused(e)),
            _ => Err(Error::Malformed),
        }
    }
}
