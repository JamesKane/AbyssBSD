// SPDX-License-Identifier: BSD-2-Clause
//! The message queues between the host and the codec's firmware (02 §1, §2): a table and three
//! rings of a megabyte each in memory both sides reach, and the messages the host sends first.
//!
//! The firmware writes that memory too, so every index and length read from it is checked: a
//! ring whose indexes cannot be right is an error, and nothing is read or written outside
//! the buffer.

/// The shared buffer, as 32-bit words.
pub trait Shared {
    fn read(&self, word: usize) -> u32;
    fn write(&self, word: usize, value: u32);
    /// Orders what was written before what follows, as the other side sees it.
    fn barrier(&self);
}

/// The buffer's length in bytes, and that of the buffer the firmware says in why it failed.
pub const BYTES: usize = 0x30_1000;
pub const BYTES_32: u32 = 0x30_1000;
pub const FAILURE_BYTES: usize = 0x1000;

const RING_WORDS: u32 = 0x4_0000;
const TABLE_WORDS: u32 = 72;
const HEADER_WORDS: u32 = 14;
const QUEUES: u32 = 3;
const FIRST_RING: u32 = TABLE_WORDS + QUEUES * HEADER_WORDS;
/// The longest message, in words: 4 KiB.
pub const LONGEST: usize = 1024;

/// The queues.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Queue {
    /// Host to firmware.
    Command = 0,
    /// Firmware to host: answers and events.
    Message = 1,
    /// Firmware to host: its log.
    Debug = 2,
}

impl Queue {
    const ALL: [Self; 3] = [Self::Command, Self::Message, Self::Debug];
}

// A queue header's words.
const Q_STATUS: usize = 0;
const Q_ADDR: usize = 1;
const Q_TYPE: usize = 2;
const HEADER_KIND: u32 = 0x0101;
const Q_SIZE: usize = 3;
const Q_RX_WATERMARK: usize = 6;
const Q_TX_WATERMARK: usize = 7;
const Q_RX_REQUEST: usize = 8;
const Q_TX_REQUEST: usize = 9;
const Q_READ: usize = 12;
const Q_WRITE: usize = 13;

fn header(q: Queue) -> usize {
    (TABLE_WORDS + HEADER_WORDS * q as u32) as usize
}

fn ring(q: Queue) -> usize {
    (FIRST_RING + RING_WORDS * q as u32) as usize
}

/// Writes the table and the three queues' headers, empty, for a buffer the firmware reaches
/// at `addr` (02 §1.2, §1.3). The buffer must be zero before.
pub fn init(m: &dyn Shared, addr: u32) {
    let headers = 4 * FIRST_RING;
    let table = [
        0,
        headers,
        4 * TABLE_WORDS,
        4 * HEADER_WORDS,
        QUEUES,
        QUEUES,
    ];
    for (i, v) in table.into_iter().enumerate() {
        m.write(i, v);
    }
    for q in Queue::ALL {
        let (h, n) = (header(q), q as u32);
        m.write(h + Q_STATUS, 1);
        m.write(h + Q_ADDR, addr.wrapping_add(headers + n * 4 * RING_WORDS));
        // Two halves: the queue's number, and the kind of header, the same for all.
        m.write(h + Q_TYPE, HEADER_KIND << 16 | n);
        m.write(h + Q_SIZE, RING_WORDS);
        m.write(h + Q_RX_WATERMARK, 1);
        m.write(h + Q_TX_WATERMARK, 1);
        m.write(h + Q_RX_REQUEST, u32::from(q != Queue::Debug));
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
    /// An index in the shared memory is outside its ring, or a message there has a length
    /// it cannot have.
    Corrupt,
    /// A message of no words or too many, or whose first word is not its length in bytes.
    Length,
}

fn indexes(m: &dyn Shared, q: Queue) -> Result<(u32, u32), Error> {
    let h = header(q);
    let (r, w) = (m.read(h + Q_READ), m.read(h + Q_WRITE));
    if r >= RING_WORDS || w >= RING_WORDS {
        return Err(Error::Corrupt);
    }
    Ok((r, w))
}

/// Where a queue's reader and writer are, as the shared memory has them: for a report.
#[must_use]
pub fn positions(m: &dyn Shared, q: Queue) -> (u32, u32) {
    let h = header(q);
    (m.read(h + Q_READ), m.read(h + Q_WRITE))
}

/// Puts `message` in the command ring. Returns whether the firmware asked for the doorbell,
/// which the caller then rings.
pub fn send(m: &dyn Shared, message: &[u32]) -> Result<bool, Error> {
    let words = u32::try_from(message.len()).map_err(|_| Error::Length)?;
    if words == 0 || message.len() > LONGEST || message[0] != 4 * words {
        return Err(Error::Length);
    }
    let h = header(Queue::Command);
    let (read, mut write) = indexes(m, Queue::Command)?;
    // One word stays free, so that a full ring does not look empty.
    let free = (RING_WORDS + read - write - 1) % RING_WORDS;
    if words > free {
        m.write(h + Q_TX_REQUEST, 1);
        return Err(Error::Full);
    }
    let base = ring(Queue::Command);
    for &v in message {
        m.write(base + write as usize, v);
        write = (write + 1) % RING_WORDS;
    }
    m.barrier();
    m.write(h + Q_WRITE, write);
    m.barrier();
    Ok(m.read(h + Q_RX_REQUEST) != 0)
}

/// A message taken from a ring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Received {
    /// Its length in words.
    pub words: usize,
    /// Whether the firmware waits for room and is to be told by the doorbell.
    pub doorbell: bool,
}

/// Takes the next message of `q`, one of the firmware's rings, into `into`. A ring whose
/// next message cannot be right is emptied, so that the next call finds what comes after.
pub fn receive(
    m: &dyn Shared,
    q: Queue,
    into: &mut [u32; LONGEST],
) -> Result<Option<Received>, Error> {
    let h = header(q);
    let (mut read, write) = indexes(m, q)?;
    if read == write {
        return Ok(None);
    }
    let base = ring(q);
    let used = (RING_WORDS + write - read) % RING_WORDS;
    let bytes = m.read(base + read as usize);
    let words = bytes / 4;
    if !bytes.is_multiple_of(4) || words == 0 || words as usize > LONGEST || words > used {
        m.write(h + Q_READ, write);
        m.barrier();
        return Err(Error::Corrupt);
    }
    for slot in &mut into[..words as usize] {
        *slot = m.read(base + read as usize);
        read = (read + 1) % RING_WORDS;
    }
    m.write(h + Q_READ, read);
    let mut doorbell = false;
    if q == Queue::Message {
        m.write(h + Q_RX_REQUEST, 1);
        if m.read(h + Q_TX_REQUEST) != 0 {
            m.write(h + Q_TX_REQUEST, 0);
            doorbell = true;
        }
    }
    m.barrier();
    Ok(Some(Received {
        words: words as usize,
        doorbell,
    }))
}

// Messages (02 §2): a header of eight words, then packets, each a header of eight words and
// its payload.

const MESSAGE_WORDS: usize = 8;
const PACKET_WORDS: usize = 8;
/// A packet with one word of payload, and the first message's length in bytes.
const ONE_WORD_PACKET: usize = PACKET_WORDS + 1;
const ONE_WORD_PACKET_BYTES: u32 = 36;
const SYSTEM_INIT_BYTES: u32 = 320;

/// The first command, and the property the firmware answers it with: its version, a string.
pub const SYSTEM_INIT: u32 = 0x0100_0001;
pub const IMAGE_VERSION: u32 = 0x0300_0001;
/// The packet by which the firmware says that it failed.
pub const SYSTEM_ERROR: u32 = 0x0800_0001;

/// A packet's flags from the host: an answer wanted, an interrupt with it, and not to be
/// dropped.
const ANSWER_INTERRUPT_KEEP: u32 = 0x7;
/// An answer wanted, an interrupt with it, and the property's value asked for.
const ANSWER_INTERRUPT_GET: u32 = 0xB;
/// The property that lets the core's power go between frames.
const COLLAPSE_BETWEEN_FRAMES: u32 = 0x0300_0002;
/// The kinds of packet that are commands: the answer to one has its kind.
pub const COMMANDS: core::ops::Range<u32> = 0x0100_0000..0x0200_0000;
/// A packet's flags from the firmware.
pub const SUCCESS: u32 = 1 << 0;
pub const SESSION_ERROR: u32 = 1 << 2;
pub const FATAL: u32 = 1 << 3;

/// What a payload is: one unsigned word, or a string.
const PAYLOAD_U32: u32 = 1;
pub const PAYLOAD_STRING: u32 = 7;

/// The words of the first message.
pub const SYSTEM_INIT_WORDS: usize = MESSAGE_WORDS + 8 * ONE_WORD_PACKET;

/// The processor architecture the host says it has: the only one there is.
const ARCHITECTURE: u32 = 1;

/// The SC8280XP's compressed-buffer layout, as the firmware is told it with the first
/// command: the property and its value (02 §3.2).
const SC8280XP_LAYOUT: [(u32, u32); 7] = [
    (0x0300_0003, 8),
    (0x0300_0004, 32),
    (0x0300_0005, 16),
    (0x0300_0006, 0),
    (0x0300_0007, 1),
    (0x0300_0008, 1),
    (0x0300_0009, 1),
];

/// The first message to a firmware that started: the system's initialization and the
/// layout of compressed buffers. `message` numbers it, and its packets are numbered from
/// `packet`.
#[must_use]
pub fn system_init(message: u32, packet: u32) -> [u32; SYSTEM_INIT_WORDS] {
    let mut out = [0u32; SYSTEM_INIT_WORDS];
    out[0] = SYSTEM_INIT_BYTES;
    out[2] = message;
    out[7] = 8;
    let first = (SYSTEM_INIT, ANSWER_INTERRUPT_KEEP, ARCHITECTURE);
    let rest = SC8280XP_LAYOUT.map(|(kind, value)| (kind, 0, value));
    let packets = core::iter::once(first).chain(rest);
    let slots = out[MESSAGE_WORDS..].as_chunks_mut::<ONE_WORD_PACKET>().0;
    for (id, ((kind, flags, value), p)) in (packet..).zip(packets.zip(slots)) {
        p[0] = ONE_WORD_PACKET_BYTES;
        p[1] = kind;
        p[2] = flags;
        p[3] = PAYLOAD_U32;
        p[5] = id;
        p[8] = value;
    }
    out
}

/// The second message: asks for the firmware's version, which comes as the property
/// [`IMAGE_VERSION`] (02 §3.2).
#[must_use]
pub fn version_request(message: u32, packet: u32) -> [u32; MESSAGE_WORDS + PACKET_WORDS] {
    let mut out = [0u32; MESSAGE_WORDS + PACKET_WORDS];
    out[0] = 64;
    out[2] = message;
    out[7] = 1;
    let p = &mut out[MESSAGE_WORDS..];
    p[0] = 32;
    p[1] = IMAGE_VERSION;
    p[2] = ANSWER_INTERRUPT_GET;
    p[5] = packet;
    out
}

/// The third message: the firmware may let the core's power go between frames.
#[must_use]
pub fn collapse_between_frames(
    message: u32,
    packet: u32,
) -> [u32; MESSAGE_WORDS + ONE_WORD_PACKET] {
    let mut out = [0u32; MESSAGE_WORDS + ONE_WORD_PACKET];
    out[0] = 68;
    out[2] = message;
    out[7] = 1;
    let p = &mut out[MESSAGE_WORDS..];
    p[0] = ONE_WORD_PACKET_BYTES;
    p[1] = COLLAPSE_BETWEEN_FRAMES;
    p[3] = PAYLOAD_U32;
    p[5] = packet;
    p[8] = 1;
    out
}

/// How many packets [`system_init`] numbers.
pub const SYSTEM_INIT_PACKETS: u32 = 8;

/// A packet of a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Packet<'a> {
    pub kind: u32,
    pub flags: u32,
    /// What the payload is.
    pub payload_is: u32,
    pub port: u32,
    pub id: u32,
    pub payload: &'a [u32],
}

impl Packet<'_> {
    /// The payload as text: its bytes up to the first zero, into `out`. Returns how many.
    pub fn text(&self, out: &mut [u8]) -> usize {
        let bytes = self.payload.iter().flat_map(|w| w.to_le_bytes());
        let mut n = 0;
        for (slot, b) in out.iter_mut().zip(bytes.take_while(|&b| b != 0)) {
            *slot = b;
            n += 1;
        }
        n
    }
}

/// A message, its lengths checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Message<'a> {
    /// The session it is for; 0 for the system.
    pub session: u32,
    pub id: u32,
    count: u32,
    packets: &'a [u32],
}

impl<'a> Message<'a> {
    /// The message in `words`, as [`receive`] gave it.
    pub fn parse(words: &'a [u32]) -> Result<Self, Error> {
        if words.len() < MESSAGE_WORDS || words[0] as usize != 4 * words.len() {
            return Err(Error::Corrupt);
        }
        Ok(Self {
            session: words[1],
            id: words[2],
            count: words[7],
            packets: &words[MESSAGE_WORDS..],
        })
    }

    /// Its packets, up to the first whose length cannot be right.
    pub fn packets(&self) -> impl Iterator<Item = Packet<'a>> + use<'a> {
        let mut rest = self.packets;
        (0..self.count).map_while(move |_| {
            let bytes = *rest.first()? as usize;
            let words = bytes / 4;
            if !bytes.is_multiple_of(4) || words < PACKET_WORDS || words > rest.len() {
                return None;
            }
            let (p, after) = rest.split_at(words);
            rest = after;
            Some(Packet {
                kind: p[1],
                flags: p[2],
                payload_is: p[3],
                port: p[4],
                id: p[5],
                payload: &p[PACKET_WORDS..],
            })
        })
    }
}
