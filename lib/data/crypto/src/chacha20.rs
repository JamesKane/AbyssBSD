// SPDX-License-Identifier: BSD-2-Clause
//! ChaCha20 (RFC 8439 §2.3), with the original layout's 128-bit block
//! counter in the last four state words (FreeBSD's fxrng treats the
//! counter and nonce as one 128-bit counter, which never wraps in
//! practice).

/// "expand 32-byte k".
const SIGMA: [u32; 4] = [0x6170_7865, 0x3320_646e, 0x7962_2d32, 0x6b20_6574];

/// Bytes per block.
pub const BLOCK: usize = 64;

#[inline]
fn quarter(s: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
    s[a] = s[a].wrapping_add(s[b]);
    s[d] = (s[d] ^ s[a]).rotate_left(16);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_left(12);
    s[a] = s[a].wrapping_add(s[b]);
    s[d] = (s[d] ^ s[a]).rotate_left(8);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_left(7);
}

/// The state for `key` at `counter`.
fn state(key: &[u8; 32], counter: u128) -> [u32; 16] {
    let mut init = [0u32; 16];
    init[..4].copy_from_slice(&SIGMA);
    for (w, b) in init[4..12].iter_mut().zip(key.as_chunks::<4>().0) {
        *w = u32::from_le_bytes(*b);
    }
    for (i, w) in init[12..].iter_mut().enumerate() {
        *w = (counter >> (32 * i)) as u32;
    }
    init
}

/// State `s` after the rounds.
#[inline]
fn rounds(mut s: [u32; 16]) -> [u32; 16] {
    for _ in 0..10 {
        quarter(&mut s, 0, 4, 8, 12);
        quarter(&mut s, 1, 5, 9, 13);
        quarter(&mut s, 2, 6, 10, 14);
        quarter(&mut s, 3, 7, 11, 15);
        quarter(&mut s, 0, 5, 10, 15);
        quarter(&mut s, 1, 6, 11, 12);
        quarter(&mut s, 2, 7, 8, 13);
        quarter(&mut s, 3, 4, 9, 14);
    }
    s
}

/// The block function: 64 bytes of keystream for `key` at `counter`.
#[must_use]
pub fn block(key: &[u8; 32], counter: u128) -> [u8; BLOCK] {
    let mut out = [0; BLOCK];
    Blocks::new(key, counter).xor(core::slice::from_mut(&mut out));
    out
}

/// A keystream with RFC 8439's 32-bit block counter, which wraps alone, by
/// whole blocks.
pub(crate) struct Blocks([u32; 16]);

impl Blocks {
    pub(crate) fn new(key: &[u8; 32], counter: u128) -> Self {
        Self(state(key, counter))
    }

    /// Combines `data` with what comes next.
    pub(crate) fn xor(&mut self, data: &mut [[u8; BLOCK]]) {
        for block in data {
            let s = rounds(self.0);
            let words = block.as_chunks_mut::<4>().0.iter_mut();
            for ((b, s), init) in words.zip(s).zip(self.0) {
                *b = (u32::from_le_bytes(*b) ^ s.wrapping_add(init)).to_le_bytes();
            }
            self.0[12] = self.0[12].wrapping_add(1);
        }
    }
}

impl Drop for Blocks {
    fn drop(&mut self) {
        self.0.fill(0);
    }
}

/// `HChaCha20`: the key that `key` and the first 16 bytes of a long nonce
/// make, for XChaCha20 (draft-irtf-cfrg-xchacha §2.2).
#[must_use]
pub fn subkey(key: &[u8; 32], nonce: &[u8; 16]) -> [u8; 32] {
    let s = rounds(state(key, u128::from_le_bytes(*nonce)));
    let mut out = [0u8; 32];
    let words = s[..4].iter().chain(&s[12..]);
    for (b, w) in out.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        *b = w.to_le_bytes();
    }
    out
}

/// A keystream: `key` from block `counter` on.
#[derive(Clone)]
pub struct Stream {
    key: [u8; 32],
    counter: u128,
}

impl core::fmt::Debug for Stream {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        // Never the key.
        f.debug_struct("Stream").finish_non_exhaustive()
    }
}

impl Stream {
    /// The keystream of `key` from block `counter`.
    #[must_use]
    pub const fn new(key: [u8; 32], counter: u128) -> Self {
        Self { key, counter }
    }

    /// Fills `out` with the next keystream bytes, whole blocks at a time
    /// (a partial last block's rest is discarded).
    pub fn fill(&mut self, out: &mut [u8]) {
        for chunk in out.chunks_mut(BLOCK) {
            let b = block(&self.key, self.counter);
            chunk.copy_from_slice(&b[..chunk.len()]);
            self.counter = self.counter.wrapping_add(1);
        }
    }

    /// Replaces the key, keeping the counter (as fxrng's rekeying does).
    pub fn rekey(&mut self, key: [u8; 32]) {
        self.key = key;
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.key = [0; 32];
    }
}
