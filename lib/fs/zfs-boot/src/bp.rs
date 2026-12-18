// SPDX-License-Identifier: BSD-2-Clause
//! Block pointers (`blkptr_t`, 128 bytes).

use crate::{Error, le64};

/// A data virtual address: where one copy of a block is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dva {
    /// The top-level vdev.
    pub vdev: u32,
    /// Allocated size in bytes.
    pub asize: u64,
    /// Offset in bytes from the end of the front labels.
    pub offset: u64,
    /// A gang block (a block built of pieces).
    pub gang: bool,
}

impl Dva {
    fn parse(w0: u64, w1: u64) -> Self {
        Dva {
            vdev: (w0 >> 32) as u32,
            asize: (w0 & 0xff_ffff) << 9,
            offset: (w1 & 0x7fff_ffff_ffff_ffff) << 9,
            gang: w1 >> 63 != 0,
        }
    }

    /// An unused slot.
    pub fn is_empty(&self) -> bool {
        self.asize == 0 && self.offset == 0
    }
}

/// A block pointer.
#[derive(Clone)]
pub struct Blkptr {
    /// The three copies.
    pub dva: [Dva; 3],
    prop: u64,
    /// The transaction group that wrote it.
    pub birth: u64,
    /// The checksum.
    pub cksum: [u64; 4],
    raw: [u8; 128],
}

impl core::fmt::Debug for Blkptr {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Blkptr")
            .field("dva0", &self.dva[0])
            .field("birth", &self.birth)
            .field("lsize", &self.lsize())
            .field("psize", &self.psize())
            .field("comp", &self.compress())
            .field("cksum", &self.checksum_kind())
            .finish()
    }
}

impl Blkptr {
    /// The pointer at the start of `b` (128 bytes).
    pub fn parse(b: &[u8]) -> Result<Self, Error> {
        let raw: [u8; 128] = b
            .get(..128)
            .and_then(|s| s.try_into().ok())
            .ok_or(Error::Corrupt("block pointer"))?;
        let w = |i: usize| le64(&raw, 8 * i);
        Ok(Blkptr {
            dva: [
                Dva::parse(w(0), w(1)),
                Dva::parse(w(2), w(3)),
                Dva::parse(w(4), w(5)),
            ],
            prop: w(6),
            birth: w(10),
            cksum: [w(12), w(13), w(14), w(15)],
            raw,
        })
    }

    /// Stored in the pointer itself (`embedded_data`).
    pub fn embedded(&self) -> bool {
        self.prop >> 39 & 1 != 0
    }

    /// Nothing there: reads as zeros.
    pub fn is_hole(&self) -> bool {
        !self.embedded() && self.birth == 0
    }

    /// The logical size, bytes.
    pub fn lsize(&self) -> usize {
        if self.embedded() {
            ((self.prop & 0x1ff_ffff) + 1) as usize
        } else {
            (((self.prop & 0xffff) + 1) << 9) as usize
        }
    }

    /// The physical size, bytes.
    pub fn psize(&self) -> usize {
        if self.embedded() {
            ((self.prop >> 25 & 0x7f) + 1) as usize
        } else {
            (((self.prop >> 16 & 0xffff) + 1) << 9) as usize
        }
    }

    /// The compression function's number.
    pub fn compress(&self) -> u8 {
        (self.prop >> 32 & 0x7f) as u8
    }

    /// The checksum function's number.
    pub fn checksum_kind(&self) -> u8 {
        (self.prop >> 40 & 0xff) as u8
    }

    /// The object type.
    pub fn dmu_type(&self) -> u8 {
        (self.prop >> 48 & 0xff) as u8
    }

    /// The level in its object's tree.
    pub fn level(&self) -> u8 {
        (self.prop >> 56 & 0x1f) as u8
    }

    /// Encrypted.
    pub fn encrypted(&self) -> bool {
        self.prop >> 61 & 1 != 0
    }

    /// Little-endian data.
    pub fn little_endian(&self) -> bool {
        self.prop >> 63 != 0
    }

    /// The data of an embedded pointer: its payload bytes, in order, for `psize()` bytes.
    pub fn embedded_payload(&self) -> Result<alloc::vec::Vec<u8>, Error> {
        if (self.prop >> 40 & 0xff) != 0 {
            return Err(Error::Unsupported("embedded block type"));
        }
        let mut v = alloc::vec::Vec::with_capacity(112);
        v.extend_from_slice(&self.raw[0..48]);
        v.extend_from_slice(&self.raw[56..80]);
        v.extend_from_slice(&self.raw[88..128]);
        let n = self.psize();
        if n > v.len() {
            return Err(Error::Corrupt("embedded size"));
        }
        v.truncate(n);
        Ok(v)
    }
}
