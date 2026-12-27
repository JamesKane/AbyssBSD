// SPDX-License-Identifier: BSD-2-Clause
//! A signed image: a 32-bit ELF file whose program headers carry Qualcomm's flags. The first
//! header stands for the ELF and program headers themselves, one for the table of hashes, and
//! the loadable ones for what goes to the processor's memory.
//!
//! The file is checked against its own length and the memory's before anything of it is used.
//! That it is Qualcomm's is for the secure world to say.

use alloc::vec::Vec;

/// What a segment is, in its flags; and that the image may be loaded elsewhere.
const KIND: u32 = 7 << 24;
const HASHES: u32 = 2 << 24;
const RELOCATABLE: u32 = 1 << 27;

const LOAD: u32 = 1;
/// The sizes of the ELF header and of a program header.
const HEADER: usize = 52;
const PROGRAM_HEADER: usize = 32;

/// The memory's page, which the image's length is rounded to.
const PAGE: u64 = 4096;

/// What is wrong with a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bad(pub &'static str);

/// A part of the image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment<'a> {
    /// Where it goes, from the start of the memory.
    pub at: usize,
    /// Its bytes in the file.
    pub data: &'a [u8],
    /// How many zero bytes follow them.
    pub zeros: usize,
}

/// An image that fits its memory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image<'a> {
    /// What the secure world checks the image by: the headers, then the hashes.
    pub metadata: [&'a [u8]; 2],
    /// What goes to memory.
    pub segments: Vec<Segment<'a>>,
    /// The memory it takes, from the start, in bytes.
    pub len: u64,
}

/// One program header.
struct Header {
    kind: u32,
    offset: u32,
    address: u32,
    file: u32,
    memory: u32,
    flags: u32,
}

impl Header {
    fn loadable(&self) -> bool {
        self.kind == LOAD && self.memory != 0 && self.flags & KIND != HASHES
    }

    fn bytes<'a>(&self, file: &'a [u8]) -> Option<&'a [u8]> {
        let start = usize::try_from(self.offset).ok()?;
        file.get(start..start.checked_add(usize::try_from(self.file).ok()?)?)
    }
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(*b.get(at..)?.first_chunk()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*b.get(at..)?.first_chunk()?))
}

fn headers(file: &[u8]) -> Option<Vec<Header>> {
    let table = usize::try_from(u32_at(file, 28)?).ok()?;
    if usize::from(u16_at(file, 42)?) != PROGRAM_HEADER {
        return None;
    }
    (0..usize::from(u16_at(file, 44)?))
        .map(|n| {
            let h = file.get(table.checked_add(n * PROGRAM_HEADER)?..)?;
            Some(Header {
                kind: u32_at(h, 0)?,
                offset: u32_at(h, 4)?,
                address: u32_at(h, 12)?,
                file: u32_at(h, 16)?,
                memory: u32_at(h, 20)?,
                flags: u32_at(h, 24)?,
            })
        })
        .collect()
}

/// Reads `file`, an image for `room` bytes of memory.
///
/// # Errors
/// What is wrong with it.
pub fn parse(file: &[u8], room: u64) -> Result<Image<'_>, Bad> {
    if file.len() < HEADER || !file.starts_with(b"\x7fELF\x01\x01") {
        return Err(Bad("not a 32-bit ELF file"));
    }
    let headers = headers(file).ok_or(Bad("program headers beyond the file"))?;
    let [first, rest @ ..] = headers.as_slice() else {
        return Err(Bad("no program headers"));
    };
    if first.kind == LOAD || first.offset != 0 {
        return Err(Bad("no segment for the headers"));
    }
    let hashes = rest
        .iter()
        .find(|h| h.flags & KIND == HASHES)
        .ok_or(Bad("no hashes"))?;
    let metadata = [first, hashes].map(|h| h.bytes(file));
    let [Some(front), Some(hashes)] = metadata else {
        return Err(Bad("metadata beyond the file"));
    };

    let loadable = || rest.iter().filter(|h| h.loadable());
    let base = loadable()
        .map(|h| h.address)
        .min()
        .ok_or(Bad("nothing to load"))?;
    // It is loaded to the start of the memory, wherever it was linked.
    if loadable().any(|h| h.flags & RELOCATABLE == 0) {
        return Err(Bad("not relocatable"));
    }
    let mut segments = Vec::new();
    let mut len = 0;
    for h in loadable() {
        let at = u64::from(h.address - base);
        let end = at + u64::from(h.memory);
        if end > room {
            return Err(Bad("larger than its memory"));
        }
        let data = if h.file == 0 {
            Some(&[][..])
        } else {
            h.bytes(file)
        };
        let data = data.ok_or(Bad("segment beyond the file"))?;
        let zeros = h
            .memory
            .checked_sub(h.file)
            .ok_or(Bad("segment smaller than its bytes"))?;
        let narrow = |n: u64| usize::try_from(n).map_err(|_| Bad("larger than its memory"));
        segments.push(Segment {
            at: narrow(at)?,
            data,
            zeros: narrow(u64::from(zeros))?,
        });
        len = len.max(end);
    }
    let len = len.next_multiple_of(PAGE);
    if len > room {
        return Err(Bad("larger than its memory"));
    }
    Ok(Image {
        metadata: [front, hashes],
        segments,
        len,
    })
}

/// The processor's memory, mapped as a device's: every access is as wide as its address is
/// aligned.
pub trait Memory {
    /// Writes a byte.
    fn write8(&self, at: usize, v: u8);
    /// Writes eight bytes, at a multiple of eight.
    fn write64(&self, at: usize, v: u64);
}

/// Copies the image's segments to `m`, and clears what follows each one's bytes.
pub fn load(image: &Image<'_>, m: &dyn Memory) {
    for s in &image.segments {
        write(m, s.at, s.data.len(), |i| s.data[i]);
        write(m, s.at + s.data.len(), s.zeros, |_| 0);
    }
}

/// Writes `len` bytes at `at`, byte `i` of them `byte(i)`.
fn write(m: &dyn Memory, at: usize, len: usize, byte: impl Fn(usize) -> u8) {
    let mut i = 0;
    while i < len {
        if (at + i).is_multiple_of(8) && len - i >= 8 {
            let word = core::array::from_fn(|k| byte(i + k));
            m.write64(at + i, u64::from_le_bytes(word));
            i += 8;
        } else {
            m.write8(at + i, byte(i));
            i += 1;
        }
    }
}
