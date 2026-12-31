// SPDX-License-Identifier: BSD-2-Clause
//! The management unit's firmware image (02 §3.2): blocks, each a header of four words and its
//! contents, one after the other, and where each goes.
//!
//! The image is untrusted input: every length is checked against the bytes there are.

/// The image's name in linux-firmware.
pub const NAME: &str = "qcom/a660_gmu.bin";

const HEADER: usize = 16;

/// The unit's instruction memory: its address there, and its length.
pub const ITCM: (u32, u32) = (0, 0x4000);
/// The unit's data memory.
pub const DTCM: (u32, u32) = (0x1000_4000, 0x4000);

/// The buffers of host memory the unit reaches at fixed addresses of its own (02 §3.1), each
/// mapped privileged: address and length. Blocks are loaded into the first two only; one for
/// the third, or for any other address, is left out and reported.
pub const ICACHE: (u32, u32) = (0x4000, 0x00FF_C000);
pub const DUMMY: (u32, u32) = (0x6000_0000, 0x2000);
pub const DEBUG: (u32, u32) = (0x6040_0000, 0x7000);
/// Where the buffers without a fixed address go: from here to the end of the unit's 2 GiB.
pub const FLOATING: (u32, u32) = (0x6000_1000, 0x8000_0000);
/// The length of the log buffer and of the message queues' buffer.
pub const LOG_LEN: u32 = 0x4000;

/// Where a block goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// The instruction memory, at this byte offset: written through the unit's registers.
    Itcm(u32),
    /// The data memory, at this byte offset.
    Dtcm(u32),
    /// Host memory the unit reaches at this address of its own.
    Memory(u32),
}

/// A block with contents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block<'a> {
    pub target: Target,
    pub data: &'a [u8],
}

/// Why an image is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// A header or its contents go past the end of the file (the header's file offset).
    Truncated(usize),
    /// A block for one of the unit's memories is not a whole number of words.
    Unaligned(usize),
    /// A block begins inside one of the unit's memories and ends outside it.
    Overrun(usize),
}

fn within(addr: u32, len: u32, region: (u32, u32)) -> Option<Result<u32, ()>> {
    let off = addr.checked_sub(region.0).filter(|&o| o < region.1)?;
    Some(if len <= region.1 - off {
        Ok(off)
    } else {
        Err(())
    })
}

/// The blocks of `image` that have contents, in file order.
pub fn blocks(image: &[u8]) -> impl Iterator<Item = Result<Block<'_>, Error>> {
    let mut at = 0usize;
    let mut failed = false;
    core::iter::from_fn(move || {
        loop {
            if failed || at >= image.len() {
                return None;
            }
            let here = at;
            let mut fail = |e| {
                failed = true;
                Some(Err(e))
            };
            let Some(h) = image.get(here..here + HEADER) else {
                return fail(Error::Truncated(here));
            };
            let addr = u32::from_le_bytes([h[0], h[1], h[2], h[3]]);
            let size = u32::from_le_bytes([h[4], h[5], h[6], h[7]]);
            if size == 0 {
                at = here + HEADER;
                continue;
            }
            let start = here + HEADER;
            let Some(data) = (size as usize)
                .checked_add(start)
                .and_then(|end| image.get(start..end))
            else {
                return fail(Error::Truncated(here));
            };
            at = start + data.len();
            let target = match (within(addr, size, ITCM), within(addr, size, DTCM)) {
                (Some(Ok(off)), _) => Target::Itcm(off),
                (_, Some(Ok(off))) => Target::Dtcm(off),
                (Some(Err(())), _) | (_, Some(Err(()))) => return fail(Error::Overrun(here)),
                (None, None) => Target::Memory(addr),
            };
            // Those two are written through registers, a word at a time.
            if size % 4 != 0 && !matches!(target, Target::Memory(_)) {
                return fail(Error::Unaligned(here));
            }
            return Some(Ok(Block { target, data }));
        }
    })
}

/// Which of the buffers that take blocks holds `len` bytes at the unit's address `addr`, and at
/// what offset in it: `None` if the bytes are not wholly inside one.
#[must_use]
pub fn fixed_buffer(addr: u32, len: u32) -> Option<(Buffer, u32)> {
    [(Buffer::Icache, ICACHE), (Buffer::Dummy, DUMMY)]
        .into_iter()
        .find_map(|(b, r)| match within(addr, len, r) {
            Some(Ok(off)) => Some((b, off)),
            _ => None,
        })
}

/// The buffers that take blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Buffer {
    Icache,
    Dummy,
}

/// A firmware version, as the unit's data memory holds it once loaded (02 §2.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Version(pub u32);

impl Version {
    #[must_use]
    pub fn major(self) -> u32 {
        self.0 >> 28
    }
    #[must_use]
    pub fn minor(self) -> u32 {
        (self.0 >> 16) & 0xFFF
    }
    #[must_use]
    pub fn step(self) -> u32 {
        self.0 & 0xFFFF
    }

    /// What the unit's start result reads once its firmware runs: the bits to look at, and
    /// their value (02 §4.1 step 14). Newer firmware reports less.
    #[must_use]
    pub fn started(self) -> (u32, u32) {
        if self.0 <= 0x2001_0004 {
            (0xFFFF_FFFF, 0xBABE_FACE)
        } else {
            (0x1FF, 0x100)
        }
    }
}
