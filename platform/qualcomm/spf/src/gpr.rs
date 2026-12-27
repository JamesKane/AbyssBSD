// SPDX-License-Identifier: BSD-2-Clause
//! The packets between the modules of the sound service and its users, and which answer belongs
//! to which command.

use alloc::vec::Vec;

use crate::{bytes, word};

/// The processors.
const DSP: u32 = 2;
const HERE: u32 = 3;

/// A header is six words.
const HEADER: usize = 24;

/// The service's manager, and what it is asked first.
pub const MANAGER: u32 = 1;
pub const GET_STATE: u32 = 0x0100_1021;
pub const STATE: u32 = 0x0200_1007;
pub const READY: u32 = 1;

/// What the answer to [`GET_STATE`] says: whether the service is ready. One that is still starting
/// may refuse the question instead of answering it, so a refusal is not final.
pub(crate) fn is_ready(answer: &Result<Vec<u8>, Error>) -> Result<bool, Error> {
    match answer {
        Ok(a) => word(a, 0).map(|v| v == READY).ok_or(Error::Malformed),
        Err(Error::Refused(_)) => Ok(false),
        Err(e) => Err(*e),
    }
}

/// The answer to a command that has none of its own, and to one that failed.
pub const RESULT: u32 = 0x0200_1005;
/// Says only that the command arrived.
const ACCEPTED: u32 = 0x0200_1006;

/// The commands that wait for an answer at once.
const MAX_CALLS: usize = 32;

/// Why a command brought nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The service is not up, or went down.
    Down,
    /// Too much waits for it.
    Busy,
    /// It did not answer in time.
    Timeout,
    /// It answered with this error.
    Refused(u32),
    /// Its answer made no sense.
    Malformed,
    /// No memory the DSP can reach.
    NoMemory,
}

/// A packet that was received.
#[derive(Debug, PartialEq, Eq)]
pub struct Packet<'a> {
    /// The module it is from, and whom of this side it is for.
    pub from: u32,
    pub to: u32,
    pub token: u32,
    pub opcode: u32,
    pub payload: &'a [u8],
}

/// A command for module `to`. The answer comes back to `from`, with the same token.
#[must_use]
pub fn packet(from: u32, to: u32, token: u32, opcode: u32, payload: &[u8]) -> Vec<u8> {
    let size = u32::try_from(HEADER + payload.len()).unwrap_or(0);
    // The version is zero, the header's own size in words.
    let first = size << 8 | 6 << 4;
    let mut p = bytes(&[first, HERE << 8 | DSP, from, to, token, opcode]);
    p.extend_from_slice(payload);
    p
}

/// Reads a packet from the DSP.
#[must_use]
pub fn parse(p: &[u8]) -> Option<Packet<'_>> {
    let first = word(p, 0)?;
    let header = (first >> 4 & 0xf) as usize * 4;
    let size = (first >> 8) as usize;
    if first & 0xf != 0 || header < HEADER || word(p, 4)? & 0xffff != DSP << 8 | HERE {
        return None;
    }
    Some(Packet {
        from: word(p, 8)?,
        to: word(p, 12)?,
        token: word(p, 16)?,
        opcode: word(p, 20)?,
        payload: p.get(header..size)?,
    })
}

#[derive(Debug)]
struct Call {
    token: u32,
    to: u32,
    opcode: u32,
    /// The answer's own opcode.
    wanted: u32,
    answer: Option<Result<Vec<u8>, Error>>,
}

/// The commands that wait for their answers.
#[derive(Debug, Default)]
pub struct Calls {
    list: Vec<Call>,
    last: u32,
}

impl Calls {
    /// Notes a command to be sent to `to`, which answers with `wanted` ([`RESULT`] if it has no
    /// answer of its own): its token.
    pub fn begin(&mut self, to: u32, opcode: u32, wanted: u32) -> Result<u32, Error> {
        if self.list.len() >= MAX_CALLS {
            return Err(Error::Busy);
        }
        // Never zero, which packets that answer nothing have.
        self.last = self.last.checked_add(1).unwrap_or(1);
        self.list.push(Call {
            token: self.last,
            to,
            opcode,
            wanted,
            answer: None,
        });
        Ok(self.last)
    }

    /// Whether the command `token` was answered.
    #[must_use]
    pub fn answered(&self, token: u32) -> bool {
        let call = self.list.iter().find(|c| c.token == token);
        call.is_none_or(|c| c.answer.is_some())
    }

    /// Ends the wait for `token`, with its answer if there is one.
    pub fn end(&mut self, token: u32) -> Result<Vec<u8>, Error> {
        let at = self.list.iter().position(|c| c.token == token);
        let call = self.list.swap_remove(at.ok_or(Error::Down)?);
        call.answer.unwrap_or(Err(Error::Timeout))
    }

    /// The service went down: nothing will be answered.
    pub fn fail(&mut self) {
        for c in &mut self.list {
            c.answer.get_or_insert(Err(Error::Down));
        }
    }

    /// Takes a packet. Whether it belongs to a command.
    pub fn packet(&mut self, p: &Packet<'_>) -> bool {
        let mine = |c: &&mut Call| c.token == p.token && c.to == p.from && c.answer.is_none();
        let Some(call) = self.list.iter_mut().find(mine) else {
            return false;
        };
        if p.opcode == call.wanted && call.wanted != RESULT {
            call.answer = Some(Ok(p.payload.to_vec()));
            return true;
        }
        match (p.opcode, word(p.payload, 0), word(p.payload, 4)) {
            (ACCEPTED, ..) => true,
            (RESULT, Some(o), Some(status)) if o == call.opcode => {
                call.answer = Some(match status {
                    0 if call.wanted == RESULT => Ok(Vec::new()),
                    // It went well, but this command has an answer of its own.
                    0 => Err(Error::Malformed),
                    e => Err(Error::Refused(e)),
                });
                true
            }
            _ => false,
        }
    }
}
