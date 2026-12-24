// SPDX-License-Identifier: BSD-2-Clause
//! BLAKE2s (RFC 7693), with or without a key, with any digest length up to
//! 32 bytes.

use crate::blake2b::SIGMA;

const IV: [u32; 8] = [
    0x6a09_e667,
    0xbb67_ae85,
    0x3c6e_f372,
    0xa54f_f53a,
    0x510e_527f,
    0x9b05_688c,
    0x1f83_d9ab,
    0x5be0_cd19,
];

/// Bytes per input block.
pub const BLOCK: usize = 64;
/// The longest digest, and the longest key.
pub const MAX_OUT: usize = 32;

/// An incremental BLAKE2s hash with a digest of `N` bytes.
#[derive(Clone)]
pub struct Blake2s<const N: usize> {
    h: [u32; 8],
    t: u64,
    buf: [u8; BLOCK],
    len: usize,
}

impl<const N: usize> core::fmt::Debug for Blake2s<N> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        // Never the state: it may be of a key.
        f.debug_struct("Blake2s").finish_non_exhaustive()
    }
}

fn g(v: &mut [u32; 16], at: [usize; 4], x: u32, y: u32) {
    let [a, b, c, d] = at;
    v[a] = v[a].wrapping_add(v[b]).wrapping_add(x);
    v[d] = (v[d] ^ v[a]).rotate_right(16);
    v[c] = v[c].wrapping_add(v[d]);
    v[b] = (v[b] ^ v[c]).rotate_right(12);
    v[a] = v[a].wrapping_add(v[b]).wrapping_add(y);
    v[d] = (v[d] ^ v[a]).rotate_right(8);
    v[c] = v[c].wrapping_add(v[d]);
    v[b] = (v[b] ^ v[c]).rotate_right(7);
}

impl<const N: usize> Default for Blake2s<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> Blake2s<N> {
    const LENGTH: () = assert!(N >= 1 && N <= MAX_OUT, "BLAKE2s digest length");

    fn start(key: usize) -> Self {
        const { Self::LENGTH };
        let mut h = IV;
        // Parameter block: digest length, key length, fanout 1, depth 1.
        h[0] ^= 0x0101_0000 ^ (key as u32) << 8 ^ N as u32;
        Self {
            h,
            t: 0,
            buf: [0; BLOCK],
            len: 0,
        }
    }

    /// A hash without a key.
    #[must_use]
    pub fn new() -> Self {
        Self::start(0)
    }

    /// A hash under `key`, which makes it a message authentication code.
    #[must_use]
    pub fn keyed<const K: usize>(key: &[u8; K]) -> Self {
        const { assert!(K >= 1 && K <= MAX_OUT, "BLAKE2s key length") };
        let mut s = Self::start(K);
        s.buf[..K].copy_from_slice(key);
        s.len = BLOCK;
        s
    }

    fn compress(&mut self, last: bool) {
        let mut m = [0u32; 16];
        for (w, b) in m.iter_mut().zip(self.buf.as_chunks::<4>().0) {
            *w = u32::from_le_bytes(*b);
        }
        let mut v = [0u32; 16];
        v[..8].copy_from_slice(&self.h);
        v[8..].copy_from_slice(&IV);
        v[12] ^= self.t as u32;
        v[13] ^= (self.t >> 32) as u32;
        if last {
            v[14] = !v[14];
        }
        for s in &SIGMA[..10] {
            g(&mut v, [0, 4, 8, 12], m[s[0]], m[s[1]]);
            g(&mut v, [1, 5, 9, 13], m[s[2]], m[s[3]]);
            g(&mut v, [2, 6, 10, 14], m[s[4]], m[s[5]]);
            g(&mut v, [3, 7, 11, 15], m[s[6]], m[s[7]]);
            g(&mut v, [0, 5, 10, 15], m[s[8]], m[s[9]]);
            g(&mut v, [1, 6, 11, 12], m[s[10]], m[s[11]]);
            g(&mut v, [2, 7, 8, 13], m[s[12]], m[s[13]]);
            g(&mut v, [3, 4, 9, 14], m[s[14]], m[s[15]]);
        }
        for i in 0..8 {
            self.h[i] ^= v[i] ^ v[i + 8];
        }
    }

    /// Absorbs `data`.
    pub fn update(&mut self, mut data: &[u8]) {
        while !data.is_empty() {
            // The last block is compressed in `finish`, so a full buffer is
            // compressed only when more input follows.
            if self.len == BLOCK {
                self.t += BLOCK as u64;
                self.compress(false);
                self.len = 0;
            }
            let n = (BLOCK - self.len).min(data.len());
            self.buf[self.len..self.len + n].copy_from_slice(&data[..n]);
            self.len += n;
            data = &data[n..];
        }
    }

    /// The digest.
    #[must_use]
    pub fn finish(mut self) -> [u8; N] {
        self.t += self.len as u64;
        self.buf[self.len..].fill(0);
        self.compress(true);
        let mut full = [0u8; MAX_OUT];
        for (b, w) in full.as_chunks_mut::<4>().0.iter_mut().zip(self.h) {
            *b = w.to_le_bytes();
        }
        let mut out = [0; N];
        out.copy_from_slice(&full[..N]);
        crate::wipe(&mut full);
        out
    }
}

impl<const N: usize> Drop for Blake2s<N> {
    fn drop(&mut self) {
        self.h = [0; 8];
        core::hint::black_box(&self.h);
        crate::wipe(&mut self.buf);
    }
}

impl crate::Hash for Blake2s<32> {
    const BLOCK: usize = BLOCK;
    type Digest = [u8; 32];
    fn new() -> Self {
        Self::new()
    }
    fn update(&mut self, data: &[u8]) {
        self.update(data);
    }
    fn finish(self) -> [u8; 32] {
        self.finish()
    }
}
