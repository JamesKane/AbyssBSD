// SPDX-License-Identifier: BSD-2-Clause
//! The block checksums.

use crate::{Error, le32, le64};

/// `zio_checksum` numbers (spa.h).
pub(crate) const CK_ON: u8 = 1;
pub(crate) const CK_OFF: u8 = 2;
pub(crate) const CK_FLETCHER2: u8 = 6;
pub(crate) const CK_FLETCHER4: u8 = 7;
pub(crate) const CK_SHA256: u8 = 8;
pub(crate) const CK_NOPWRITE: u8 = 10;

/// Fletcher-4 over little-endian 32-bit words.
pub(crate) fn fletcher4(data: &[u8]) -> [u64; 4] {
    let (mut a, mut b, mut c, mut d) = (0u64, 0u64, 0u64, 0u64);
    for w in data.as_chunks::<4>().0.iter() {
        a = a.wrapping_add(le32(w, 0) as u64);
        b = b.wrapping_add(a);
        c = c.wrapping_add(b);
        d = d.wrapping_add(c);
    }
    [a, b, c, d]
}

/// Fletcher-2 over little-endian 64-bit words, two interleaved sums.
fn fletcher2(data: &[u8]) -> [u64; 4] {
    let (mut a0, mut a1, mut b0, mut b1) = (0u64, 0u64, 0u64, 0u64);
    for w in data.as_chunks::<16>().0.iter() {
        a0 = a0.wrapping_add(le64(w, 0));
        a1 = a1.wrapping_add(le64(w, 8));
        b0 = b0.wrapping_add(a0);
        b1 = b1.wrapping_add(a1);
    }
    [a0, a1, b0, b1]
}

/// SHA-256 as ZFS stores it: four words, each the big-endian reading of eight digest bytes.
pub(crate) fn sha256(data: &[u8]) -> [u64; 4] {
    let d = crypto::sha256::digest(data);
    let mut w = [0u64; 4];
    for (i, x) in w.iter_mut().enumerate() {
        *x = u64::from_be_bytes([
            d[8 * i],
            d[8 * i + 1],
            d[8 * i + 2],
            d[8 * i + 3],
            d[8 * i + 4],
            d[8 * i + 5],
            d[8 * i + 6],
            d[8 * i + 7],
        ]);
    }
    w
}

/// Whether `data` has checksum `want` under checksum function `kind`.
pub(crate) fn verify(kind: u8, data: &[u8], want: &[u64; 4]) -> Result<(), Error> {
    let got = match kind {
        CK_OFF => return Ok(()),
        CK_ON | CK_FLETCHER4 => fletcher4(data),
        CK_FLETCHER2 => fletcher2(data),
        CK_SHA256 | CK_NOPWRITE => sha256(data),
        11 => return Err(Error::Unsupported("sha512 checksum")),
        12 => return Err(Error::Unsupported("skein checksum")),
        13 => return Err(Error::Unsupported("edonr checksum")),
        14 => return Err(Error::Unsupported("blake3 checksum")),
        _ => return Err(Error::Unsupported("checksum function")),
    };
    if got == *want {
        Ok(())
    } else {
        Err(Error::Checksum)
    }
}
