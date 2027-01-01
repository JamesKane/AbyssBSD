// SPDX-License-Identifier: BSD-2-Clause
//! The message queues between the host and the management unit (02 §6): a table and two rings
//! in 16 KiB of memory both sides reach, and the messages the host sends. (Newer descriptions
//! add a third ring for the unit's log; the firmware of the Radxa Dragon Q8B ran with two.)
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
const QUEUES: u32 = 2;
/// The most words of an answer (02 §6.2).
const ANSWER_WORDS: u32 = 19;

/// The queues.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Queue {
    /// Host to unit.
    Command = 0,
    /// Unit to host: answers and reports.
    Response = 1,
}

// A queue header's words.
const Q_STATUS: usize = 0;
const Q_ADDR: usize = 1;
const Q_TYPE: usize = 2;
const Q_SIZE: usize = 3;
const Q_DROPPED: usize = 5;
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

/// Writes the table and the two queues' headers, empty, for a buffer the unit reaches at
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
    for q in [Queue::Command, Queue::Response] {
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

/// Empties both rings, as a stop of the unit leaves them (02 §4.3 step 7).
pub fn rewind(m: &impl Shared) {
    for q in [Queue::Command, Queue::Response] {
        m.write(header(q) + Q_READ, 0);
        m.write(header(q) + Q_WRITE, 0);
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
    // The padding must fit too: a ring written up to its reader would look empty.
    if padded > free {
        let dropped = header(Queue::Command) + Q_DROPPED;
        m.write(dropped, m.read(dropped).wrapping_add(1));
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

/// Takes the next message from the response ring into `out`, which is cleared first:
/// `Ok(false)` if the ring is empty, and the unit is then asked to say when it is not.
pub fn receive(m: &impl Shared, out: &mut Vec<u32>) -> Result<bool, Error> {
    let q = Queue::Response;
    out.clear();
    let (mut read, write) = indexes(m, q)?;
    if read == write {
        m.write(header(q) + Q_RX_REQUEST, 1);
        return Ok(false);
    }
    let base = ring(q);
    let words = Header(m.read(base + read as usize)).words();
    let h = header(q);
    if words == 0 || words > ANSWER_WORDS {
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

/// What the unit said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    /// Its answer to the command of this sequence number, and the command's error (0: none).
    Ack { seq: u32, error: u32 },
    /// An error it reports by itself: its code and two words about it.
    Fault { code: u32, payload: [u32; 2] },
}

/// Reads a message from the response ring.
#[must_use]
pub fn reply(message: &[u32]) -> Option<Reply> {
    let h = Header(*message.first()?);
    let at = |i: usize| message.get(i).copied().unwrap_or(0);
    // Whatever is not an error report answers the command whose first word it repeats: the
    // firmware's answers are not told by their number.
    Some(match h.id() {
        MSG_ERROR => Reply::Fault {
            code: at(1),
            payload: [at(2), at(3)],
        },
        _ => Reply::Ack {
            seq: Header(*message.get(1)?).seq(),
            error: *message.get(2)?,
        },
    })
}

/// The sequence numbers of the host's messages: twelve bits, never `0xfff`, the first 1.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sequence(u32);

impl Sequence {
    /// The next number.
    pub fn take(&mut self) -> u32 {
        self.0 = self.0.wrapping_add(1);
        self.0 % 0xFFF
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
        // The middle word is all ones for a level there is; the rest of the table is zero.
        match gx.get(i) {
            Some(l) => body.extend([l.vote, 0xFFFF_FFFF, l.khz]),
            None => body.extend([0; 3]),
        }
    }
    for i in 0..CX_LEVELS {
        let l = cx.get(i).copied().unwrap_or_default();
        body.extend([l.vote, l.khz]);
    }
    message(MSG_PERF_TABLE, seq, &body)
}

/// The addresses, at the power manager, of the memory and bus resources the unit votes for,
/// as the Command DB gives them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BusResources {
    /// `SH0`, `MC0` and `ACV`.
    pub memory: [u32; 3],
    /// `CN0`.
    pub config: u32,
}

/// The table of bus votes: one level, the same for every frequency (02 §6.4).
#[must_use]
pub fn bw_table(seq: u32, r: &BusResources) -> Vec<u32> {
    const ON: u32 = 0x4000_0000;
    let mut body = alloc::vec![0u32; 159];
    // Levels, bus commands, memory commands, and which of each to wait for.
    body[..5].copy_from_slice(&[1, 1, 3, 1, 1]);
    body[5] = r.config;
    // The bus commands' data, two rows of six.
    body[11] = ON;
    body[17] = 0x6000_0001;
    body[23..26].copy_from_slice(&r.memory);
    // The memory commands' data, sixteen rows of eight.
    body[31..34].copy_from_slice(&[ON; 3]);
    message(MSG_BW_TABLE, seq, &body)
}

/// Turns a feature on, with its datum. Not sent to the Dragon's firmware.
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
