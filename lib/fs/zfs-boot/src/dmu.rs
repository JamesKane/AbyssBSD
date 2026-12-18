// SPDX-License-Identifier: BSD-2-Clause
//! Dnodes and their block trees.

use crate::bp::Blkptr;
use crate::pool::Pool;
use crate::{Error, le16, le64};
use alloc::vec;
use alloc::vec::Vec;

/// A dnode: one object's header.
#[derive(Debug, Clone)]
pub struct Dnode {
    /// The object type.
    pub dtype: u8,
    /// log2 of the indirect block size.
    pub indblkshift: u8,
    /// Levels of the block tree.
    pub nlevels: u8,
    /// The bonus buffer's type.
    pub bonustype: u8,
    /// Data block size in bytes.
    pub blksz: u32,
    /// The highest block number.
    pub maxblkid: u64,
    /// The tree's top pointers.
    pub bps: Vec<Blkptr>,
    /// The bonus buffer.
    pub bonus: Vec<u8>,
    /// The spill block pointer, if the dnode has one.
    pub spill: Option<Blkptr>,
}

impl Dnode {
    /// A dnode from its slots (512 bytes, or more for a large dnode).
    pub fn parse(b: &[u8]) -> Result<Self, Error> {
        if b.len() < 512 {
            return Err(Error::Corrupt("dnode size"));
        }
        let nblkptr = b[3] as usize;
        let flags = b[7];
        let bonuslen = le16(b, 10) as usize;
        let size = (1 + b[12] as usize) * 512;
        if b.len() < size || nblkptr > 3 || 64 + nblkptr * 128 > size {
            return Err(Error::Corrupt("dnode"));
        }
        let mut bps = Vec::with_capacity(nblkptr);
        for i in 0..nblkptr {
            bps.push(Blkptr::parse(&b[64 + i * 128..])?);
        }
        let bstart = 64 + nblkptr * 128;
        let spill = if flags & 4 != 0 {
            Some(Blkptr::parse(&b[size - 128..])?)
        } else {
            None
        };
        let bmax = if spill.is_some() { size - 128 } else { size };
        let bend = bstart.saturating_add(bonuslen).min(bmax);
        Ok(Dnode {
            dtype: b[0],
            indblkshift: b[1],
            nlevels: b[2],
            bonustype: b[4],
            blksz: (le16(b, 8) as u32) << 9,
            maxblkid: le64(b, 16),
            bps,
            bonus: b[bstart..bend].to_vec(),
            spill,
        })
    }

    /// Whether the dnode is in use.
    pub fn in_use(&self) -> bool {
        self.dtype != 0
    }

    /// The pointer of data block `blkid`, through the indirect blocks.
    pub(crate) fn block_pointer(
        &self,
        pool: &Pool<'_>,
        blkid: u64,
    ) -> Result<Option<Blkptr>, Error> {
        let levels = self.nlevels as u32;
        if levels == 0 || self.bps.is_empty() || self.indblkshift < 7 || self.indblkshift > 24 {
            return Err(Error::Corrupt("block tree shape"));
        }
        let per = self.indblkshift as u32 - 7;
        let span = per.checked_mul(levels - 1).filter(|s| *s < 64);
        let root = match span {
            Some(s) => (blkid >> s) as usize,
            None => 0,
        };
        let mut bp = match self.bps.get(root) {
            Some(b) => b.clone(),
            None => return Ok(None),
        };
        for lvl in (0..levels - 1).rev() {
            if bp.is_hole() {
                return Ok(None);
            }
            let ind = pool.read_bp(&bp)?;
            let idx = ((blkid >> (lvl * per)) & ((1u64 << per) - 1)) as usize;
            let at = idx * 128;
            if at + 128 > ind.len() {
                return Err(Error::Corrupt("indirect block"));
            }
            bp = Blkptr::parse(&ind[at..])?;
        }
        Ok(if bp.is_hole() { None } else { Some(bp) })
    }

    /// Data block `blkid`: `blksz` bytes (zeros for a hole).
    pub fn read_block(&self, pool: &Pool<'_>, blkid: u64) -> Result<Vec<u8>, Error> {
        match self.block_pointer(pool, blkid)? {
            Some(bp) => {
                let mut d = pool.read_bp(&bp)?;
                if d.len() < self.blksz as usize {
                    d.resize(self.blksz as usize, 0);
                }
                Ok(d)
            }
            None => Ok(vec![0; self.blksz as usize]),
        }
    }

    /// Reads up to `buf.len()` bytes of the object at `offset`; returns how many (the object's
    /// length is not known here: the caller limits `buf`).
    pub fn read(&self, pool: &Pool<'_>, offset: u64, buf: &mut [u8]) -> Result<(), Error> {
        let bs = self.blksz as u64;
        if bs == 0 {
            return Err(Error::Corrupt("block size"));
        }
        let mut done = 0usize;
        while done < buf.len() {
            let pos = offset + done as u64;
            let blk = pos / bs;
            let within = (pos % bs) as usize;
            let data = self.read_block(pool, blk)?;
            let n = (data.len().saturating_sub(within)).min(buf.len() - done);
            if n == 0 {
                return Err(Error::Corrupt("short block"));
            }
            buf[done..done + n].copy_from_slice(&data[within..within + n]);
            done += n;
        }
        Ok(())
    }
}
