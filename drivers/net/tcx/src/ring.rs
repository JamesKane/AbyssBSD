// SPDX-License-Identifier: BSD-2-Clause
//! The descriptor rings, one queue each way: pure code over [`Words`], so the
//! tests run it against a model of the controller.
//!
//! A descriptor is four little-endian words, given to the controller by the
//! ownership bit of the last one. The controller runs from where it is up to,
//! not including, the descriptor its tail register names, so a ring of
//! [`DESCS`] holds at most `DESCS - 1`. A frame is always one descriptor: a
//! buffer holds the longest one.
//!
//! The controller overwrites a receive descriptor whole, its buffer's address
//! included, so posting one writes it all again.
//!
//! Behavior reference: the `tc956x` specification, 02 §6.

use crate::regs as r;

/// Descriptors in each ring.
pub const DESCS: usize = 1024;
/// The last one, as the controller is told a ring's length.
pub const LAST_DESC: u32 = 1023;
const _: () = assert!(LAST_DESC as usize + 1 == DESCS && r::CH_RX_BUF_2K as usize == SLOT << 1);
/// Words in a descriptor.
pub const WORDS: usize = 4;
/// Bytes of a descriptor.
pub const DESC_BYTES: usize = WORDS * 4;
/// A buffer: what the controller is told of a receive buffer's size.
pub const SLOT: usize = 2048;
/// The longest frame sent, without its CRC (1500, the Ethernet and VLAN
/// headers).
pub const MAX_FRAME: usize = 1518;
/// The shortest, without its CRC.
pub const MIN_FRAME: usize = 60;
/// One transmit descriptor in so many interrupts. Senders reap when the ring is
/// full, and the tick does.
const TX_INTR_EVERY: usize = 32;

/// A ring's descriptors, a word at a time.
pub trait Words {
    fn get(&self, desc: usize, word: usize) -> u32;
    fn set(&self, desc: usize, word: usize, v: u32);
}

/// A bus address's low and high words as the MAC sees them ([`r::AXI_HOST`]).
#[must_use]
pub fn axi(bus: u64) -> (u32, u32) {
    let a = bus | r::AXI_HOST;
    ((a & 0xffff_ffff) as u32, (a >> 32) as u32)
}

/// Writes a descriptor, the word that gives it to the controller last.
fn hand_over(descs: &impl Words, i: usize, bus: u64, w2: u32, w3: u32) {
    let (lo, hi) = axi(bus);
    descs.set(i, 0, lo);
    descs.set(i, 1, hi);
    descs.set(i, 2, w2);
    hal::dma::write_barrier();
    descs.set(i, 3, w3);
}

/// What the controller says of a received frame's checksums.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RxCsum {
    /// The IPv4 header's was checked and is right.
    pub ip: bool,
    /// The TCP or UDP one was, pseudo-header included.
    pub l4: bool,
}

/// What a returned receive descriptor holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frame {
    /// A frame of `len` bytes.
    Good { len: usize, csum: RxCsum },
    /// A frame with an error, or one longer than a buffer.
    Bad,
    /// No frame, nor the end of one.
    Nothing,
}

impl Frame {
    /// From a returned descriptor's last word.
    #[must_use]
    pub fn of(w3: u32) -> Self {
        if w3 & r::DES_CTXT != 0 || w3 & r::DES_LAST == 0 {
            return Self::Nothing;
        }
        let len = (w3 & r::RDES_LEN) as usize;
        if w3 & r::DES_FIRST == 0 || !(14..=SLOT).contains(&len) {
            return Self::Bad;
        }
        let kind = w3 >> r::RDES_TYPE_SHIFT & 0xf;
        // Types 5 and 6 are about a checksum: wrong if this is an error, else
        // not looked at. The stack looks itself.
        if matches!(kind, 5 | 6) {
            let csum = RxCsum::default();
            return Self::Good { len, csum };
        }
        if w3 & r::RDES_ERROR != 0 {
            return Self::Bad;
        }
        let l34 = w3 >> r::RDES_L34_SHIFT & 7;
        let csum = RxCsum {
            ip: matches!(l34, 1..=3),
            l4: matches!(l34, 1 | 2 | 6),
        };
        Self::Good { len, csum }
    }
}

/// Whether `frame` is a fragment of an IPv4 packet, whose transport checksum
/// covers more than it holds: nothing is claimed for one.
#[must_use]
pub fn is_fragment(frame: &[u8]) -> bool {
    let at = |i: usize| {
        frame
            .get(i..i + 2)
            .map_or(0, |b| u16::from_be_bytes([b[0], b[1]]))
    };
    let ip = match at(12) {
        0x8100 | 0x88a8 => 18,
        _ => 14,
    };
    at(ip - 2) == 0x0800 && at(ip + 6) & 0x3fff != 0
}

/// The receive ring's cursors.
#[derive(Clone, Copy, Debug, Default)]
pub struct RxRing {
    /// The next descriptor the controller returns.
    next: usize,
    /// The one descriptor it does not have.
    tail: usize,
}

impl RxRing {
    fn post(descs: &impl Words, i: usize, bus: u64) {
        hand_over(descs, i, bus, 0, r::DES_OWN | r::RDES_IOC);
    }

    /// Posts all buffers but one (`slot_bus` gives a descriptor's buffer's bus
    /// address); the tail to write.
    pub fn fill(&mut self, descs: &impl Words, slot_bus: impl Fn(usize) -> u64) -> usize {
        for i in 0..DESCS - 1 {
            Self::post(descs, i, slot_bus(i));
        }
        for w in 0..WORDS {
            descs.set(DESCS - 1, w, 0);
        }
        self.next = 0;
        self.tail = DESCS - 1;
        self.tail
    }

    /// The descriptor at the head, if the controller has returned it.
    #[must_use]
    pub fn ready(&self, descs: &impl Words) -> Option<usize> {
        (self.next != self.tail && descs.get(self.next, 3) & r::DES_OWN == 0).then_some(self.next)
    }

    /// Takes the next returned descriptor: its buffer, and what is in it.
    /// [`Self::refill`] follows once the buffer has been read.
    pub fn take(&mut self, descs: &impl Words) -> Option<(usize, Frame)> {
        let i = self.ready(descs)?;
        // The buffer, and the rest of the word, only after the ownership.
        hal::dma::read_barrier();
        let frame = Frame::of(descs.get(i, 3));
        self.next = (i + 1) % DESCS;
        Some((i, frame))
    }

    /// Posts the descriptor at the tail, whose buffer is free, and moves the
    /// tail on: the tail to write.
    pub fn refill(&mut self, descs: &impl Words, slot_bus: impl Fn(usize) -> u64) -> usize {
        Self::post(descs, self.tail, slot_bus(self.tail));
        self.tail = (self.tail + 1) % DESCS;
        self.tail
    }
}

/// The transmit ring's cursors.
#[derive(Clone, Copy, Debug, Default)]
pub struct TxRing {
    /// The next descriptor to fill.
    tail: usize,
    /// Descriptors the controller holds, up to the tail.
    used: usize,
}

impl TxRing {
    /// Empties the ring.
    pub fn init(&mut self, descs: &impl Words) {
        for d in 0..DESCS {
            for w in 0..WORDS {
                descs.set(d, w, 0);
            }
        }
        *self = Self::default();
    }

    /// Frames the controller holds.
    #[must_use]
    pub fn in_flight(&self) -> usize {
        self.used
    }

    /// The descriptor the next frame takes, which is its buffer's; `None` if
    /// the ring is full.
    #[must_use]
    pub fn next(&self) -> Option<usize> {
        (self.used < DESCS - 1).then_some(self.tail)
    }

    /// Queues the frame of `len` bytes at `bus`, in the buffer
    /// [`Self::next`] named; the tail to write.
    pub fn push(&mut self, descs: &impl Words, bus: u64, len: u32) -> usize {
        let ioc = if self.tail.is_multiple_of(TX_INTR_EVERY) {
            r::TDES2_IOC
        } else {
            0
        };
        let own = r::DES_OWN | r::DES_FIRST | r::DES_LAST;
        hand_over(descs, self.tail, bus, len | ioc, own | len);
        self.tail = (self.tail + 1) % DESCS;
        self.used += 1;
        self.tail
    }

    /// Takes back the descriptors the controller is done with; how many.
    pub fn reap(&mut self, descs: &impl Words) -> usize {
        let was = self.used;
        while self.used > 0 {
            let first = (self.tail + DESCS - self.used) % DESCS;
            if descs.get(first, 3) & r::DES_OWN != 0 {
                break;
            }
            self.used -= 1;
        }
        was - self.used
    }
}
