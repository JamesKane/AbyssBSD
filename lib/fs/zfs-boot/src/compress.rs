// SPDX-License-Identifier: BSD-2-Clause
//! The block decompressors: LZ4 (with ZFS's length header), LZJB and ZLE.

use crate::Error;
use alloc::vec;
use alloc::vec::Vec;

/// `zio_compress` numbers.
pub(crate) const CP_ON: u8 = 1;
pub(crate) const CP_OFF: u8 = 2;
pub(crate) const CP_LZJB: u8 = 3;
pub(crate) const CP_EMPTY: u8 = 4;
pub(crate) const CP_ZLE: u8 = 14;
pub(crate) const CP_LZ4: u8 = 15;

/// `src` (a physical block) decompressed by `kind` to `lsize` bytes.
pub(crate) fn decompress(kind: u8, src: &[u8], lsize: usize) -> Result<Vec<u8>, Error> {
    match kind {
        CP_OFF => {
            let mut v = src.to_vec();
            v.resize(lsize, 0);
            Ok(v)
        }
        CP_EMPTY => Ok(vec![0; lsize]),
        CP_ON | CP_LZ4 => lz4(src, lsize),
        CP_LZJB => lzjb(src, lsize),
        CP_ZLE => zle(src, lsize),
        5..=13 => Err(Error::Unsupported("gzip blocks")),
        16 => Err(Error::Unsupported("zstd blocks")),
        _ => Err(Error::Unsupported("compression")),
    }
}

/// ZFS's LZ4: a big-endian 32-bit length of the compressed data, then an LZ4 block.
fn lz4(src: &[u8], lsize: usize) -> Result<Vec<u8>, Error> {
    let hdr = src.get(..4).ok_or(Error::Corrupt("lz4 header"))?;
    let clen = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
    let body = src.get(4..).ok_or(Error::Corrupt("lz4 header"))?;
    if clen > body.len() {
        return Err(Error::Corrupt("lz4 length"));
    }
    let body = &body[..clen];
    let mut out: Vec<u8> = Vec::new();
    out.try_reserve_exact(lsize).map_err(|_| Error::TooBig)?;
    let mut i = 0;
    while i < body.len() {
        let token = body[i];
        i += 1;
        let mut lit = (token >> 4) as usize;
        if lit == 15 {
            loop {
                let b = *body.get(i).ok_or(Error::Corrupt("lz4 literal length"))?;
                i += 1;
                lit = lit
                    .checked_add(b as usize)
                    .ok_or(Error::Corrupt("lz4 length"))?;
                if b != 255 {
                    break;
                }
            }
        }
        let end = i.checked_add(lit).ok_or(Error::Corrupt("lz4 literal"))?;
        let chunk = body.get(i..end).ok_or(Error::Corrupt("lz4 literal"))?;
        if out.len() + lit > lsize {
            return Err(Error::Corrupt("lz4 output"));
        }
        out.extend_from_slice(chunk);
        i = end;
        if i >= body.len() {
            break;
        }
        let off = body
            .get(i..i + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]) as usize)
            .ok_or(Error::Corrupt("lz4 offset"))?;
        i += 2;
        let mut mlen = (token & 15) as usize;
        if mlen == 15 {
            loop {
                let b = *body.get(i).ok_or(Error::Corrupt("lz4 match length"))?;
                i += 1;
                mlen = mlen
                    .checked_add(b as usize)
                    .ok_or(Error::Corrupt("lz4 length"))?;
                if b != 255 {
                    break;
                }
            }
        }
        mlen += 4;
        if off == 0 || off > out.len() || out.len() + mlen > lsize {
            return Err(Error::Corrupt("lz4 match"));
        }
        let start = out.len() - off;
        for k in 0..mlen {
            let b = out[start + k];
            out.push(b);
        }
    }
    out.resize(lsize, 0);
    Ok(out)
}

/// LZJB (lzjb.c's format: eight items to a copy-map byte, a match is six bits of length and ten of
/// offset).
fn lzjb(src: &[u8], lsize: usize) -> Result<Vec<u8>, Error> {
    let mut out: Vec<u8> = Vec::new();
    out.try_reserve_exact(lsize).map_err(|_| Error::TooBig)?;
    let (mut i, mut mask, mut map) = (0usize, 1u32 << 7, 0u8);
    while out.len() < lsize {
        mask <<= 1;
        if mask == 1 << 8 {
            mask = 1;
            map = *src.get(i).ok_or(Error::Corrupt("lzjb"))?;
            i += 1;
        }
        if map as u32 & mask != 0 {
            let b = src.get(i..i + 2).ok_or(Error::Corrupt("lzjb"))?;
            let mlen = (b[0] >> 2) as usize + 3;
            let off = (((b[0] as usize) << 8) | b[1] as usize) & 0x3ff;
            i += 2;
            if off == 0 || off > out.len() {
                return Err(Error::Corrupt("lzjb offset"));
            }
            for _ in 0..mlen {
                if out.len() >= lsize {
                    break;
                }
                let v = out[out.len() - off];
                out.push(v);
            }
        } else {
            out.push(*src.get(i).ok_or(Error::Corrupt("lzjb"))?);
            i += 1;
        }
    }
    Ok(out)
}

/// ZLE: a byte below 64 is a literal run of that length plus one, a larger one a zero run.
fn zle(src: &[u8], lsize: usize) -> Result<Vec<u8>, Error> {
    let mut out: Vec<u8> = Vec::new();
    out.try_reserve_exact(lsize).map_err(|_| Error::TooBig)?;
    let mut i = 0;
    while i < src.len() && out.len() < lsize {
        let n = src[i] as usize;
        i += 1;
        if n < 64 {
            let run = n + 1;
            let chunk = src.get(i..i + run).ok_or(Error::Corrupt("zle"))?;
            out.extend_from_slice(chunk);
            i += run;
        } else {
            out.resize(out.len() + (n - 64 + 1), 0);
        }
    }
    out.resize(lsize, 0);
    Ok(out)
}
