// SPDX-License-Identifier: BSD-2-Clause
//! The message queues between the host and the management unit (02 §6): a table and three rings
//! in 16 KiB of memory both sides reach, and the messages the host sends.
//!
//! The unit writes that memory too, so every index read from it is checked: a ring whose
//! indexes cannot be right is an error, and nothing is read or written outside the buffer.

use alloc::vec::Vec;

/// The shared buffer, as 32-bit words.
pub trait Shared {
    fn read(&self, word: usize) -> u32;
    fn write(&self, word: usize, value: u32);
    /// Orders what was written before what follows, as the other side sees it.
    fn barrier(&self);
}

/// The buffer's length in bytes and in words.
pub const BYTES: usize = 0x4000;
const WORDS_PER_RING: u32 = 1024;
const TABLE_WORDS: u32 = 6;
const HEADER_WORDS: u32 = 12;
const QUEUES: u32 = 3;

/// The queues.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Queue {
    /// Host to unit.
    Command = 0,
    /// Unit to host: answers and reports.
    Response = 1,
    /// Unit to host: its log.
    Debug = 2,
}

// A queue header's words.
const Q_STATUS: usize = 0;
const Q_ADDR: usize = 1;
const Q_TYPE: usize = 2;
const Q_SIZE: usize = 3;
const Q_RX_WATERMARK: usize = 6;
const Q_TX_WATERMARK: usize = 7;
const Q_RX_REQUEST: usize = 8;
const Q_READ: usize = 10;
const Q_WRITE: usize = 11;

/// What pads the command ring to four words.
const PAD: u32 = 0xFAFA_FAFA;

fn header(q: Queue) -> usize {
    (TABLE_WORDS + HEADER_WORDS * q as u32) as usize
}

fn ring(q: Queue) -> usize {
    (WORDS_PER_RING * (q as u32 + 1)) as usize
}

/// Writes the table and the three queues' headers, empty, for a buffer the unit reaches at
/// `addr` (02 §6.1). The buffer must be zero before.
pub fn init(m: &impl Shared, addr: u32) {
    let table = [
        0,
        4 * (TABLE_WORDS + QUEUES * HEADER_WORDS),
        TABLE_WORDS,
        HEADER_WORDS,
        QUEUES,
        QUEUES,
    ];
    for (i, v) in table.into_iter().enumerate() {
        m.write(i, v);
    }
    for q in [Queue::Command, Queue::Response, Queue::Debug] {
        let h = header(q);
        m.write(h + Q_STATUS, 1);
        m.write(
            h + Q_ADDR,
            addr.wrapping_add(4 * WORDS_PER_RING * (q as u32 + 1)),
        );
        m.write(h + Q_TYPE, 10 << 8 | q as u32);
        m.write(h + Q_SIZE, WORDS_PER_RING);
        m.write(h + Q_RX_WATERMARK, 1);
        m.write(h + Q_TX_WATERMARK, 1);
        m.write(h + Q_RX_REQUEST, 1);
        m.write(h + Q_READ, 0);
        m.write(h + Q_WRITE, 0);
    }
    m.barrier();
}

/// What a queue operation fails with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The command ring has no room for the message.
    Full,
    /// An index in the shared memory is outside its ring, or a message there has no length.
    Corrupt,
    /// A message of no words, or of more than its header can say.
    Length,
}

fn indexes(m: &impl Shared, q: Queue) -> Result<(u32, u32), Error> {
    let h = header(q);
    let (r, w) = (m.read(h + Q_READ), m.read(h + Q_WRITE));
    if r >= WORDS_PER_RING || w >= WORDS_PER_RING {
        return Err(Error::Corrupt);
    }
    Ok((r, w))
}

/// Puts `message` in the command ring, padded to four words. The caller then rings the unit's
/// doorbell.
pub fn send(m: &impl Shared, message: &[u32]) -> Result<(), Error> {
    let Some(words) = u8::try_from(message.len()).ok().filter(|&n| n != 0) else {
        return Err(Error::Length);
    };
    let (read, mut write) = indexes(m, Queue::Command)?;
    let padded = u32::from(words).next_multiple_of(4);
    // One word stays free, so that a full ring does not look empty.
    let free = (WORDS_PER_RING + read - write - 1) % WORDS_PER_RING;
    if padded > free {
        return Err(Error::Full);
    }
    let base = ring(Queue::Command);
    let words = message.iter().copied().chain(core::iter::repeat(PAD));
    for v in words.take(padded as usize) {
        m.write(base + write as usize, v);
        write = (write + 1) % WORDS_PER_RING;
    }
    m.barrier();
    m.write(header(Queue::Command) + Q_WRITE, write);
    m.barrier();
    Ok(())
}

/// Takes the next message from `q` (the response or the debug ring) into `out`, which is
/// cleared first: `Ok(false)` if the ring is empty.
pub fn receive(m: &impl Shared, q: Queue, out: &mut Vec<u32>) -> Result<bool, Error> {
    out.clear();
    let (mut read, write) = indexes(m, q)?;
    if read == write {
        return Ok(false);
    }
    let base = ring(q);
    let words = Header(m.read(base + read as usize)).words();
    let h = header(q);
    if words == 0 {
        // Nothing says where the next message begins: drop what is there.
        m.write(h + Q_READ, write);
        m.barrier();
        return Err(Error::Corrupt);
    }
    for _ in 0..words {
        out.push(m.read(base + read as usize));
        read = (read + 1) % WORDS_PER_RING;
    }
    read = read.next_multiple_of(4) % WORDS_PER_RING;
    m.barrier();
    m.write(h + Q_READ, read);
    m.barrier();
    Ok(true)
}

/// A message's first word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header(pub u32);

/// A message's kind, bits 19 to 16 of its first word.
pub const TYPE_COMMAND: u32 = 0;
pub const TYPE_ACK: u32 = 1;

impl Header {
    #[must_use]
    pub fn new(id: u32, words: u8, seq: u32) -> Self {
        Self((id & 0xFF) | (u32::from(words) << 8) | TYPE_COMMAND << 16 | (seq & 0xFFF) << 20)
    }
    #[must_use]
    pub fn id(self) -> u32 {
        self.0 & 0xFF
    }
    /// The message's length in words, this one included.
    #[must_use]
    pub fn words(self) -> u32 {
        (self.0 >> 8) & 0xFF
    }
    #[must_use]
    pub fn kind(self) -> u32 {
        (self.0 >> 16) & 0xF
    }
    #[must_use]
    pub fn seq(self) -> u32 {
        self.0 >> 20
    }
}

// Message numbers (02 §6.3).
pub const MSG_BW_TABLE: u32 = 3;
pub const MSG_PERF_TABLE: u32 = 4;
pub const MSG_START: u32 = 10;
pub const MSG_FEATURE_CTRL: u32 = 11;
pub const MSG_CORE_FW_START: u32 = 14;
pub const MSG_GX_BW_PERF_VOTE: u32 = 30;
pub const MSG_PREPARE_SLUMBER: u32 = 33;
pub const MSG_ERROR: u32 = 100;
pub const MSG_ACK: u32 = 126;

/// The feature that lets the unit switch the core off between frames.
pub const FEATURE_IFPC: u32 = 9;

/// What the unit said of a message from the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    /// Its answer to the command of this sequence number, and the command's error (0: none).
    Ack { seq: u32, error: u32 },
    /// An error it reports by itself: its code and two words about it.
    Fault { code: u32, payload: [u32; 2] },
    /// Something else, by number.
    Other(u32),
}

/// Reads a message from the response ring.
#[must_use]
pub fn reply(message: &[u32]) -> Option<Reply> {
    let h = Header(*message.first()?);
    let at = |i: usize| message.get(i).copied().unwrap_or(0);
    Some(match h.id() {
        MSG_ACK => Reply::Ack {
            seq: Header(*message.get(1)?).seq(),
            error: *message.get(2)?,
        },
        MSG_ERROR => Reply::Fault {
            code: at(1),
            payload: [at(2), at(3)],
        },
        id => Reply::Other(id),
    })
}

/// The sequence numbers of the host's messages: twelve bits, and never `0xfff`.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sequence(u32);

impl Sequence {
    /// The next number.
    pub fn take(&mut self) -> u32 {
        let n = self.0;
        self.0 = (self.0 + 1) % 0xFFF;
        n
    }
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn message(id: u32, seq: u32, body: &[u32]) -> Vec<u32> {
    let mut m = Vec::with_capacity(1 + body.len());
    // No message of the host's is longer than its header can say.
    let words = u8::try_from(1 + body.len()).unwrap_or(u8::MAX);
    m.push(Header::new(id, words, seq).0);
    m.extend_from_slice(body);
    m
}

/// A level of the graphics core: the vote for its rails, and its frequency in kHz.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Level {
    pub vote: u32,
    pub khz: u32,
}

/// The most levels the frequency table takes for the core, and for the unit itself.
pub const GX_LEVELS: usize = 16;
pub const CX_LEVELS: usize = 4;

/// The table of the core's and the unit's own levels, lowest (off) first.
#[must_use]
pub fn perf_table(seq: u32, gx: &[Level], cx: &[Level]) -> Vec<u32> {
    let (gx, cx) = (
        &gx[..gx.len().min(GX_LEVELS)],
        &cx[..cx.len().min(CX_LEVELS)],
    );
    let mut body = Vec::with_capacity(2 + 3 * GX_LEVELS + 2 * CX_LEVELS);
    body.extend([count(gx.len()), count(cx.len())]);
    for i in 0..GX_LEVELS {
        let l = gx.get(i).copied().unwrap_or_default();
        // The middle word turns adaptive clock distribution off for the level.
        body.extend([l.vote, 0xFFFF_FFFF, l.khz]);
    }
    for i in 0..CX_LEVELS {
        let l = cx.get(i).copied().unwrap_or_default();
        body.extend([l.vote, l.khz]);
    }
    message(MSG_PERF_TABLE, seq, &body)
}

/// Turns a feature on, with its datum.
#[must_use]
pub fn feature(seq: u32, feature: u32, data: u32) -> Vec<u32> {
    message(MSG_FEATURE_CTRL, seq, &[feature, 1, data])
}

/// Starts the unit's state machine.
#[must_use]
pub fn core_fw_start(seq: u32) -> Vec<u32> {
    message(MSG_CORE_FW_START, seq, &[0])
}

/// Says that the host has sent its tables.
#[must_use]
pub fn start(seq: u32) -> Vec<u32> {
    message(MSG_START, seq, &[])
}

/// Asks for the core's level `gx` of the frequency table, and waits for it.
#[must_use]
pub fn perf_vote(seq: u32, gx: u32) -> Vec<u32> {
    message(MSG_GX_BW_PERF_VOTE, seq, &[1, gx, 0])
}

/// Tells the unit that its power is about to go.
#[must_use]
pub fn prepare_slumber(seq: u32) -> Vec<u32> {
    message(MSG_PREPARE_SLUMBER, seq, &[0, 0])
}
