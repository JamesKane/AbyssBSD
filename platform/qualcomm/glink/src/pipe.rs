// SPDX-License-Identifier: BSD-2-Clause
//! The two rings, one for each direction, and the four indexes that both sides see.
//!
//! Everything in them is a multiple of eight bytes, so they are read and written by words. This
//! side keeps its own two indexes and never reads them back; the other side's two are checked at
//! each use.

use regs::Mmio32;

/// The indexes' places: where the other side reads, where this side writes, and the reverse. Four
/// words in a row, as OpenBSD has them; the clean-room specification has a gap in the middle, and
/// the Q8B's audio DSP then seems to say nothing.
const TX_TAIL: usize = 0x00;
const TX_HEAD: usize = 0x04;
const RX_TAIL: usize = 0x08;
const RX_HEAD: usize = 0x0c;
/// The bytes of the indexes' item.
pub const INDEXES: u32 = 0x20;

/// All moves are by multiples of this, and one is left free so that full differs from empty.
const UNIT: u32 = 8;

/// The other side wrote something that makes no sense: nothing that follows can be trusted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Broken(pub &'static str);

/// The rings.
#[derive(Debug)]
pub struct Pipes<M> {
    indexes: M,
    tx: M,
    tx_len: u32,
    tx_head: u32,
    rx: M,
    rx_len: u32,
    rx_tail: u32,
}

fn length(bytes: usize) -> Result<u32, Broken> {
    u32::try_from(bytes)
        .ok()
        .filter(|n| n.is_multiple_of(UNIT) && (64..=1 << 20).contains(n))
        .ok_or(Broken("a ring of an impossible size"))
}

fn index(v: u32, len: u32) -> Result<u32, Broken> {
    if v < len && v.is_multiple_of(UNIT) {
        Ok(v)
    } else {
        Err(Broken("an index outside its ring"))
    }
}

impl<M: Mmio32> Pipes<M> {
    /// The rings `tx` and `rx`, of so many bytes each, taken up where `indexes` says.
    pub fn new(
        indexes: M,
        (tx, tx_bytes): (M, usize),
        (rx, rx_bytes): (M, usize),
    ) -> Result<Self, Broken> {
        let (tx_len, rx_len) = (length(tx_bytes)?, length(rx_bytes)?);
        Ok(Self {
            tx_head: index(indexes.read32(TX_HEAD), tx_len)?,
            rx_tail: index(indexes.read32(RX_TAIL), rx_len)?,
            indexes,
            tx,
            tx_len,
            rx,
            rx_len,
        })
    }

    /// The indexes' item as it is, to tell what a silent link is waiting for.
    pub(crate) fn raw(&self) -> [u32; 8] {
        core::array::from_fn(|n| self.indexes.read32(n * 4))
    }

    /// The most bytes that can wait to be read.
    pub(crate) fn most(&self) -> u32 {
        self.rx_len - UNIT
    }

    /// The bytes that wait to be read.
    pub(crate) fn waiting(&self) -> Result<u32, Broken> {
        let head = index(self.indexes.read32(RX_HEAD), self.rx_len)?;
        // What the index covers is read after it.
        hal::dma::read_barrier();
        Ok((head + self.rx_len - self.rx_tail) % self.rx_len)
    }

    /// The word `n` words into what waits.
    pub(crate) fn peek(&self, n: u32) -> u32 {
        // Neither sum overflows: a ring is at most a megabyte, and `n` within it.
        let at = (self.rx_tail + n * 4) % self.rx_len;
        self.rx.read32(at as usize)
    }

    /// Gives `bytes` that were read back to the other side.
    pub(crate) fn consume(&mut self, bytes: u32) {
        self.rx_tail = (self.rx_tail + bytes) % self.rx_len;
        // Read before they are given back.
        hal::dma::read_barrier();
        self.indexes.write32(RX_TAIL, self.rx_tail);
    }

    /// Writes a whole message, an even number of words: `false` if there is no room now.
    pub(crate) fn push(&mut self, words: &[u32]) -> Result<bool, Broken> {
        debug_assert!(words.len().is_multiple_of(2));
        let tail = index(self.indexes.read32(TX_TAIL), self.tx_len)?;
        let used = (self.tx_head + self.tx_len - tail) % self.tx_len;
        let free = (self.tx_len - UNIT - used) as usize;
        if words.len() * 4 > free {
            return Ok(false);
        }
        for w in words {
            self.tx.write32(self.tx_head as usize, *w);
            self.tx_head = (self.tx_head + 4) % self.tx_len;
        }
        hal::dma::write_barrier();
        self.indexes.write32(TX_HEAD, self.tx_head);
        Ok(true)
    }
}
