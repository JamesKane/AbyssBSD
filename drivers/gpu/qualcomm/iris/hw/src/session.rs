// SPDX-License-Identifier: BSD-2-Clause
//! The messages of a decoder session (02 §5): each is one packet in a message of its own.
//! What is here builds them and reads the buffer descriptor; the order they go in is the
//! caller's.

use crate::sizes::Codec;

/// A packet's port: none, the compressed stream's, the pictures'.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Port {
    None = 0,
    Stream = 1,
    Pictures = 2,
}

/// What a payload is (02 §2.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Payload {
    None = 0,
    Word = 1,
    Structure = 5,
    /// A number with sixteen bits of fraction.
    Fixed = 8,
    Choice = 9,
    Packed = 0xA,
    Words = 0xB,
    TwoPacked = 0xD,
}

// Commands (02 §3.1).
pub const OPEN: u32 = 0x0100_0003;
pub const CLOSE: u32 = 0x0100_0004;
pub const START: u32 = 0x0100_0005;
pub const STOP: u32 = 0x0100_0006;
pub const DRAIN: u32 = 0x0100_0007;
pub const RESUME: u32 = 0x0100_0008;
pub const BUFFER: u32 = 0x0100_0009;
pub const SUBSCRIBE: u32 = 0x0100_000B;
pub const SETTINGS_CHANGE: u32 = 0x0100_000C;
pub const PAUSE: u32 = 0x0100_0011;

// Properties (02 §3.3).
pub const CODEC: u32 = 0x0300_0100;
pub const COLOR_FORMAT: u32 = 0x0300_0101;
pub const RESOLUTION: u32 = 0x0300_0103;
pub const STRIDE_LINES: u32 = 0x0300_0104;
pub const CROP: u32 = 0x0300_0105;
pub const PROFILE: u32 = 0x0300_0107;
pub const LEVEL: u32 = 0x0300_0108;
pub const TIER: u32 = 0x0300_0109;
pub const STAGE: u32 = 0x0300_010A;
pub const PIPE: u32 = 0x0300_010B;
pub const BIT_DEPTH: u32 = 0x0300_010F;
pub const CODED_FRAMES: u32 = 0x0300_0120;
pub const CABAC: u32 = 0x0300_0121;
pub const HOST_MAX_COUNT: u32 = 0x0300_0123;
pub const MIN_OUTPUT_COUNT: u32 = 0x0300_0124;
pub const PICTURE_ORDER: u32 = 0x0300_0128;
pub const COLOR_INFO: u32 = 0x0300_0155;
pub const DECODE_ORDER: u32 = 0x0300_015B;
pub const PICTURE_TYPE: u32 = 0x0300_0162;
pub const DEFAULT_HEADER: u32 = 0x0300_0168;
pub const FROM_RANDOM_ACCESS: u32 = 0x0300_0169;
pub const NO_OUTPUT: u32 = 0x0300_016A;
pub const SEPARATE_OUTPUT: u32 = 0x0300_0184;
pub const COMV_COUNT: u32 = 0x0300_0193;

// Information that comes with a buffer (02 §3.5), and the range session errors are in.
pub const DATA_CORRUPT: u32 = 0x0600_0002;
pub const OVERFLOW: u32 = 0x0600_0004;
pub const SESSION_ERRORS: core::ops::Range<u32> = 0x0400_0000..0x0500_0000;

/// A packet's flags from the host: an interrupt and an answer, and those with "not to be
/// dropped".
pub const ANSWER: u32 = 0x3;
pub const ANSWER_KEEP: u32 = 0x7;
/// For a buffer that is given: an interrupt.
const GIVEN: u32 = 0x1;

/// What [`SUBSCRIBE`] asks for: word of settings changes, or properties with buffers.
pub const ON_CHANGE: u32 = 1;
pub const WITH_BUFFERS: u32 = 2;

/// The properties the firmware reports a stream's settings by, in the order the host sends
/// its guesses (02 §5.4 step 1). [`DECODE_ORDER`], which the host sends only when asked, is
/// subscribed to with them.
#[must_use]
pub const fn settings(codec: Codec) -> &'static [u32] {
    match codec {
        Codec::H264 => &[
            RESOLUTION,
            CROP,
            BIT_DEPTH,
            CODED_FRAMES,
            MIN_OUTPUT_COUNT,
            PICTURE_ORDER,
            PROFILE,
            LEVEL,
            COLOR_INFO,
        ],
        Codec::Hevc => &[
            RESOLUTION,
            CROP,
            BIT_DEPTH,
            MIN_OUTPUT_COUNT,
            PROFILE,
            LEVEL,
            TIER,
            COLOR_INFO,
        ],
        Codec::Vp9 => &[
            RESOLUTION,
            CROP,
            BIT_DEPTH,
            MIN_OUTPUT_COUNT,
            PROFILE,
            LEVEL,
        ],
    }
}

const HEADER: usize = 8;
/// The longest payload here: a buffer's descriptor.
const LONGEST_PAYLOAD: usize = 16;

/// A message of one packet, ready for the command queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct One {
    words: [u32; 2 * HEADER + LONGEST_PAYLOAD],
    len: usize,
}

impl One {
    /// The message's words.
    #[must_use]
    pub fn words(&self) -> &[u32] {
        &self.words[..self.len]
    }
}

/// Numbers messages and packets, each from zero and on from the system's first messages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Numbers {
    pub message: u32,
    pub packet: u32,
}

impl Numbers {
    /// A message of one packet. `payload` is at most sixteen words: more is cut off, and
    /// nothing here makes such a one.
    pub fn one(
        &mut self,
        session: u32,
        kind: u32,
        flags: u32,
        port: Port,
        payload_is: Payload,
        payload: &[u32],
    ) -> One {
        let n = payload.len().min(LONGEST_PAYLOAD);
        let mut words = [0u32; 2 * HEADER + LONGEST_PAYLOAD];
        let len = 2 * HEADER + n;
        // Lengths are in bytes and fit: at most 128.
        let bytes = |w: usize| u32::try_from(4 * w).unwrap_or(u32::MAX);
        words[0] = bytes(len);
        words[1] = session;
        words[2] = self.message;
        words[7] = 1;
        let p = &mut words[HEADER..];
        p[0] = bytes(HEADER + n);
        p[1] = kind;
        p[2] = flags;
        p[3] = payload_is as u32;
        p[4] = port as u32;
        p[5] = self.packet;
        p[HEADER..HEADER + n].copy_from_slice(&payload[..n]);
        self.message = self.message.wrapping_add(1);
        self.packet = self.packet.wrapping_add(1);
        One { words, len }
    }

    /// Opens the session the host calls `session`: the one message whose header names no
    /// session.
    pub fn open(&mut self, session: u32) -> One {
        self.one(0, OPEN, ANSWER, Port::None, Payload::Word, &[session])
    }

    /// Sets a property of one word.
    pub fn word(&mut self, session: u32, property: u32, port: Port, value: u32) -> One {
        self.one(session, property, 0, port, Payload::Word, &[value])
    }

    /// Sets a property that is one of a list.
    pub fn choice(&mut self, session: u32, property: u32, port: Port, value: u32) -> One {
        self.one(session, property, 0, port, Payload::Choice, &[value])
    }

    /// Sets a property of two packed words.
    pub fn pair(&mut self, session: u32, property: u32, port: Port, value: [u32; 2]) -> One {
        self.one(session, property, 0, port, Payload::TwoPacked, &value)
    }

    /// Sets a property of one packed word.
    pub fn packed(&mut self, session: u32, property: u32, port: Port, value: u32) -> One {
        self.one(session, property, 0, port, Payload::Packed, &[value])
    }

    /// Sets a property that is a number with sixteen bits of fraction.
    pub fn fixed(&mut self, session: u32, property: u32, port: Port, value: u32) -> One {
        self.one(session, property, 0, port, Payload::Fixed, &[value])
    }

    /// A command without a payload: [`START`], [`STOP`], [`DRAIN`], [`PAUSE`], [`CLOSE`].
    pub fn command(&mut self, session: u32, command: u32, flags: u32, port: Port) -> One {
        self.one(session, command, flags, port, Payload::None, &[])
    }

    /// Lets a paused port go on, after `what`: [`SETTINGS_CHANGE`] or [`DRAIN`].
    pub fn resume(&mut self, session: u32, port: Port, what: u32) -> One {
        self.one(session, RESUME, ANSWER, port, Payload::Word, &[what])
    }

    /// Asks for reports on `port`: `mode` ([`ON_CHANGE`] or [`WITH_BUFFERS`]) of the
    /// properties `ids`, of which there are at most fifteen.
    pub fn subscribe(&mut self, session: u32, port: Port, mode: u32, ids: &[u32]) -> One {
        let mut list = [0u32; LONGEST_PAYLOAD];
        list[0] = mode;
        let n = ids.len().min(LONGEST_PAYLOAD - 1);
        list[1..=n].copy_from_slice(&ids[..n]);
        self.one(
            session,
            SUBSCRIBE,
            ANSWER,
            port,
            Payload::Words,
            &list[..=n],
        )
    }

    /// Gives the firmware a buffer, or with `back` asks for one of its working buffers
    /// back.
    pub fn buffer(&mut self, session: u32, b: &Buffer, back: bool) -> One {
        self.buffer_on(session, b, back, b.kind.port())
    }

    /// The same on a port that is not the kind's own: an encoder keeps its reference
    /// frames on the stream's port (02 §6.1).
    pub fn buffer_on(&mut self, session: u32, b: &Buffer, back: bool, port: Port) -> One {
        let mut d = *b;
        d.flags = NOT_PROTECTED | u32::from(back);
        let flags = if back { ANSWER } else { GIVEN };
        self.one(session, BUFFER, flags, port, Payload::Structure, &d.words())
    }
}

/// What a buffer is for (02 §2.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Stream = 1,
    Picture = 2,
    Reference = 6,
    Bin = 7,
    Line = 8,
    /// An encoder's, for as long as the session.
    Arp = 9,
    Comv = 10,
    NonComv = 11,
    Persist = 12,
    /// An encoder's scaler.
    Scaler = 13,
}

impl Kind {
    /// The port a buffer of this kind is given on (02 §4.1).
    #[must_use]
    pub const fn port(self) -> Port {
        match self {
            Self::Persist | Self::Arp => Port::None,
            Self::Stream | Self::Bin | Self::Line | Self::Comv | Self::NonComv => Port::Stream,
            Self::Picture | Self::Reference | Self::Scaler => Port::Pictures,
        }
    }

    const fn of(n: u32) -> Option<Self> {
        Some(match n {
            1 => Self::Stream,
            2 => Self::Picture,
            6 => Self::Reference,
            7 => Self::Bin,
            8 => Self::Line,
            9 => Self::Arp,
            10 => Self::Comv,
            11 => Self::NonComv,
            12 => Self::Persist,
            13 => Self::Scaler,
            _ => return None,
        })
    }
}

/// In a descriptor's flags from the host: the buffer is of the stream that is not protected,
/// which every buffer here is; and it is asked back.
const NOT_PROTECTED: u32 = 0x200;
/// In a descriptor's flags from the firmware.
pub const RELEASED: u32 = 1 << 0;
pub const STILL_REFERENCE: u32 = 1 << 4;
pub const LAST_OF_DRAIN: u32 = 1 << 28;
pub const LAST_BEFORE_CHANGE: u32 = 1 << 29;

/// A buffer's descriptor: the payload of [`BUFFER`], both ways.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Buffer {
    pub kind: Kind,
    /// The host's number for it.
    pub index: u32,
    /// Where the codec reaches it.
    pub address: u64,
    pub bytes: u32,
    /// Where its data starts, and how much there is: the host's for stream, the firmware's
    /// for a picture.
    pub data_at: u32,
    pub data_bytes: u32,
    /// Passed from a stream buffer to the picture decoded from it.
    pub stamp: u64,
    /// The firmware's flags; what the host sends is set by [`Numbers::buffer`].
    pub flags: u32,
}

impl Buffer {
    /// A buffer with nothing in it.
    #[must_use]
    pub const fn empty(kind: Kind, index: u32, address: u64, bytes: u32) -> Self {
        Self {
            kind,
            index,
            address,
            bytes,
            data_at: 0,
            data_bytes: 0,
            stamp: 0,
            flags: 0,
        }
    }

    fn words(&self) -> [u32; 16] {
        let low = |v: u64| u32::try_from(v & 0xFFFF_FFFF).unwrap_or(0);
        let halves = |v: u64| [low(v), low(v >> 32)];
        let (address, stamp) = (halves(self.address), halves(self.stamp));
        [
            self.kind as u32,
            self.index,
            address[0],
            address[1],
            0,
            self.bytes,
            self.data_at,
            self.data_bytes,
            stamp[0],
            stamp[1],
            self.flags,
            0,
            0,
            0,
            0,
            0,
        ]
    }

    /// Reads a descriptor the firmware sent. `None` for a payload that is too short or a
    /// kind that is not known.
    #[must_use]
    pub fn parse(payload: &[u32]) -> Option<Self> {
        let w: &[u32; 11] = payload.get(..11)?.try_into().ok()?;
        let whole = |low: u32, high: u32| u64::from(high) << 32 | u64::from(low);
        Some(Self {
            kind: Kind::of(w[0])?,
            index: w[1],
            address: whole(w[2], w[3]),
            bytes: w[5],
            data_at: w[6],
            data_bytes: w[7],
            stamp: whole(w[8], w[9]),
            flags: w[10],
        })
    }
}

/// A stream's settings, as the host guesses them and as the firmware reports them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    /// The coded width and height.
    pub width: u32,
    pub height: u32,
    /// Columns and rows cut off: left, top, right, bottom.
    pub crop: [u32; 4],
    /// Bits of a sample: 8 or 10.
    pub depth: u32,
    pub progressive: bool,
    /// How many reference pictures the firmware needs.
    pub pictures: u32,
    pub picture_order: u32,
    pub profile: u32,
    pub level: u32,
    pub tier: u32,
    pub color: u32,
}

impl Settings {
    /// What the host says before the stream is known: a small picture, and the highest
    /// profile and level (02 §3.4, §5.4).
    #[must_use]
    pub const fn guess(codec: Codec) -> Self {
        let (profile, level, tier) = match codec {
            Codec::H264 => (4, 18, 0),
            Codec::Hevc => (0, 11, 1),
            Codec::Vp9 => (0, 11, 0),
        };
        Self {
            width: 320,
            height: 240,
            crop: [0; 4],
            depth: 8,
            progressive: true,
            pictures: codec.assumed_pictures(),
            picture_order: 0,
            profile,
            level,
            tier,
            color: 0x1400_0003,
        }
    }

    /// The payload of one of [`settings`]' properties: one word, or for [`CROP`] two.
    #[must_use]
    pub const fn value(&self, property: u32) -> Option<[u32; 2]> {
        let one = match property {
            RESOLUTION => self.width << 16 | self.height,
            CROP => {
                return Some([
                    self.crop[0] << 16 | self.crop[1],
                    self.crop[2] << 16 | self.crop[3],
                ]);
            }
            BIT_DEPTH => self.depth << 16 | self.depth,
            CODED_FRAMES => self.progressive as u32,
            MIN_OUTPUT_COUNT => self.pictures,
            PICTURE_ORDER => self.picture_order,
            PROFILE => self.profile,
            LEVEL => self.level,
            TIER => self.tier,
            COLOR_INFO => self.color,
            _ => return None,
        };
        Some([one, 0])
    }

    /// Takes what the firmware reports with one property packet. Returns whether the
    /// property is one of a stream's settings.
    pub fn take(&mut self, property: u32, payload: &[u32]) -> bool {
        let Some(&v) = payload.first() else {
            return false;
        };
        match property {
            RESOLUTION => (self.width, self.height) = (v >> 16, v & 0xFFFF),
            CROP => {
                let Some(&second) = payload.get(1) else {
                    return false;
                };
                self.crop = [v >> 16, v & 0xFFFF, second >> 16, second & 0xFFFF];
            }
            BIT_DEPTH => self.depth = v >> 16,
            CODED_FRAMES => self.progressive = v & 1 != 0,
            MIN_OUTPUT_COUNT => self.pictures = v,
            PICTURE_ORDER => self.picture_order = v,
            PROFILE => self.profile = v,
            LEVEL => self.level = v,
            TIER => self.tier = v,
            COLOR_INFO => self.color = v,
            _ => return false,
        }
        true
    }

    /// The message that sets one of [`settings`]' properties on `port`, as the host sends
    /// its guess or repeats the firmware's report.
    pub fn message(&self, n: &mut Numbers, session: u32, property: u32, port: Port) -> Option<One> {
        let [first, second] = self.value(property)?;
        Some(match property {
            CROP => n.pair(session, property, port, [first, second]),
            PROFILE | LEVEL | TIER => n.choice(session, property, port, first),
            COLOR_INFO => n.packed(session, property, port, first),
            _ => n.word(session, property, port, first),
        })
    }
}
