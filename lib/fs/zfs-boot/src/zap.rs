// SPDX-License-Identifier: BSD-2-Clause
//! ZAP objects: micro (one block of fixed entries) and fat (a pointer table of hashed leaves).

use crate::dmu::Dnode;
use crate::pool::Pool;
use crate::{Error, le16, le32, le64};
use alloc::string::String;
use alloc::vec::Vec;

const ZBT_MICRO: u64 = (1 << 63) + 3;
const ZBT_HEADER: u64 = (1 << 63) + 1;
const ZAP_MAGIC: u64 = 0x2F52_AB2AB;
const LEAF_MAGIC: u32 = 0x02AB_1EAF;
const CHUNK_SIZE: usize = 24;
const CHUNK_ENTRY: u8 = 252;
const CHUNK_ARRAY: u8 = 251;
const CHUNK_NONE: u16 = 0xffff;
const FLAG_HASH64: u64 = 1;
const POLY: u64 = 0xC96C_5795_D787_0F42;

/// A ZAP value: `ints` integers of `intlen` bytes each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Value {
    pub intlen: u8,
    pub ints: Vec<u64>,
}

fn crc_table() -> [u64; 256] {
    let mut t = [0u64; 256];
    for (i, e) in t.iter_mut().enumerate() {
        let mut c = i as u64;
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ POLY } else { c >> 1 };
        }
        *e = c;
    }
    t
}

fn hash(salt: u64, name: &[u8], flags: u64) -> u64 {
    let t = crc_table();
    let mut h = salt;
    for &c in name {
        h = (h >> 8) ^ t[((h ^ c as u64) & 0xff) as usize];
    }
    let bits = if flags & FLAG_HASH64 != 0 { 48 } else { 28 };
    h & !((1u64 << (64 - bits)) - 1)
}

fn trim_nul(b: &[u8]) -> &[u8] {
    match b.iter().position(|&c| c == 0) {
        Some(n) => &b[..n],
        None => b,
    }
}

/// The value of `name` in the ZAP object `dn`.
pub(crate) fn lookup(pool: &Pool<'_>, dn: &Dnode, name: &str) -> Result<Option<Value>, Error> {
    let b0 = dn.read_block(pool, 0)?;
    match le64(&b0, 0) {
        ZBT_MICRO => {
            for e in b0.get(64..).unwrap_or(&[]).as_chunks::<64>().0.iter() {
                if trim_nul(&e[14..64]) == name.as_bytes() && !name.is_empty() {
                    return Ok(Some(Value {
                        intlen: 8,
                        ints: alloc::vec![le64(e, 0)],
                    }));
                }
            }
            Ok(None)
        }
        ZBT_HEADER => fat_lookup(pool, dn, &b0, name),
        _ => Err(Error::Corrupt("zap block type")),
    }
}

/// Every entry of the ZAP object `dn`.
pub(crate) fn list(pool: &Pool<'_>, dn: &Dnode) -> Result<Vec<(String, Value)>, Error> {
    let b0 = dn.read_block(pool, 0)?;
    let mut out = Vec::new();
    match le64(&b0, 0) {
        ZBT_MICRO => {
            for e in b0.get(64..).unwrap_or(&[]).as_chunks::<64>().0.iter() {
                let n = trim_nul(&e[14..64]);
                if n.is_empty() {
                    continue;
                }
                let name = core::str::from_utf8(n).map_err(|_| Error::Corrupt("zap name"))?;
                out.push((
                    String::from(name),
                    Value {
                        intlen: 8,
                        ints: alloc::vec![le64(e, 0)],
                    },
                ));
            }
        }
        ZBT_HEADER => {
            let table = pointer_table(pool, dn, &b0)?;
            let mut seen: Vec<u64> = Vec::new();
            for blk in table {
                if seen.contains(&blk) {
                    continue;
                }
                seen.push(blk);
                let leaf = dn.read_block(pool, blk)?;
                leaf_entries(&leaf, |name, v| {
                    if let Ok(s) = core::str::from_utf8(name) {
                        out.push((String::from(s), v));
                    }
                })?;
            }
        }
        _ => return Err(Error::Corrupt("zap block type")),
    }
    Ok(out)
}

/// The leaf block numbers of a fat ZAP's pointer table, in order.
fn pointer_table(pool: &Pool<'_>, dn: &Dnode, b0: &[u8]) -> Result<Vec<u64>, Error> {
    if le64(b0, 8) != ZAP_MAGIC {
        return Err(Error::Corrupt("zap magic"));
    }
    let (blk, numblks, shift) = (le64(b0, 16), le64(b0, 24), le64(b0, 32));
    if shift > 20 {
        return Err(Error::Corrupt("zap pointer table"));
    }
    let n = 1usize << shift;
    let mut t = Vec::with_capacity(n);
    if blk == 0 {
        // Embedded in the second half of the header block.
        let half = b0.len() / 2;
        for i in 0..n {
            t.push(le64(b0, half + 8 * i));
        }
    } else {
        let per = dn.blksz as usize / 8;
        if per == 0 || (numblks as usize).saturating_mul(per) < n {
            return Err(Error::Corrupt("zap pointer table size"));
        }
        for i in 0..n {
            let b = dn.read_block(pool, blk + (i / per) as u64)?;
            t.push(le64(&b, 8 * (i % per)));
        }
    }
    Ok(t)
}

fn fat_lookup(pool: &Pool<'_>, dn: &Dnode, b0: &[u8], name: &str) -> Result<Option<Value>, Error> {
    let table = pointer_table(pool, dn, b0)?;
    let shift = le64(b0, 32);
    let (salt, flags) = (le64(b0, 80), le64(b0, 96));
    let h = hash(salt, name.as_bytes(), flags);
    let idx = if shift == 0 {
        0
    } else {
        (h >> (64 - shift)) as usize
    };
    let blk = *table
        .get(idx)
        .ok_or(Error::Corrupt("zap pointer table index"))?;
    let leaf = dn.read_block(pool, blk)?;
    let mut found = None;
    leaf_entries(&leaf, |n, v| {
        if found.is_none() && n == name.as_bytes() {
            found = Some(v);
        }
    })?;
    Ok(found)
}

/// Calls `f` with the name and value of each entry of a fat ZAP leaf.
fn leaf_entries(leaf: &[u8], mut f: impl FnMut(&[u8], Value)) -> Result<(), Error> {
    if le32(leaf, 24) != LEAF_MAGIC {
        return Err(Error::Corrupt("zap leaf magic"));
    }
    let bs = leaf.len();
    let hash_entries = bs >> 5;
    let chunks_at = 48 + 2 * hash_entries;
    let nchunks = bs.saturating_sub(chunks_at) / CHUNK_SIZE;
    let chunk = |i: usize| leaf.get(chunks_at + i * CHUNK_SIZE..chunks_at + (i + 1) * CHUNK_SIZE);
    // The bytes of an array chain, `len` of them.
    let array = |mut c: usize, len: usize| -> Result<Vec<u8>, Error> {
        let mut out = Vec::with_capacity(len);
        let mut hops = 0;
        while out.len() < len {
            let ch = chunk(c).ok_or(Error::Corrupt("zap array chunk"))?;
            if ch[0] != CHUNK_ARRAY || hops > nchunks {
                return Err(Error::Corrupt("zap array"));
            }
            let take = (len - out.len()).min(21);
            out.extend_from_slice(&ch[1..1 + take]);
            c = le16(ch, 22) as usize;
            hops += 1;
            if c == CHUNK_NONE as usize && out.len() < len {
                return Err(Error::Corrupt("zap array end"));
            }
        }
        Ok(out)
    };
    for i in 0..nchunks {
        let Some(ch) = chunk(i) else { break };
        if ch[0] != CHUNK_ENTRY {
            continue;
        }
        let intlen = ch[1] as usize;
        let name_chunk = le16(ch, 4) as usize;
        let name_len = le16(ch, 6) as usize;
        let val_chunk = le16(ch, 8) as usize;
        let val_n = le16(ch, 10) as usize;
        if !matches!(intlen, 1 | 2 | 4 | 8) {
            return Err(Error::Corrupt("zap value size"));
        }
        let name = array(name_chunk, name_len)?;
        let raw = array(val_chunk, val_n * intlen)?;
        let mut ints = Vec::with_capacity(val_n);
        for w in raw.chunks_exact(intlen) {
            ints.push(w.iter().fold(0u64, |a, &b| (a << 8) | b as u64));
        }
        f(
            trim_nul(&name),
            Value {
                intlen: intlen as u8,
                ints,
            },
        );
    }
    Ok(())
}
