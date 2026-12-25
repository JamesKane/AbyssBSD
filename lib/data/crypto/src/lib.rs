// SPDX-License-Identifier: BSD-2-Clause
//! Cryptographic primitives: the ChaCha20 stream cipher (RFC 8439) and
//! the BLAKE2b hash (RFC 7693), as FreeBSD's fxrng uses them; SHA-1, for
//! identifiers FreeBSD derives with it; and what kernel TLS needs: AES
//! (FIPS 197) in CBC, CCM and GCM modes, ChaCha20-Poly1305, SHA-256, SHA-384,
//! and HMAC; for GELI's disk encryption, AES-XTS, PBKDF2 and MD5; and for
//! `wg`, BLAKE2s, XChaCha20-Poly1305 and X25519 (RFC 7748).
//!
//! Pure, constant-time where it matters (no data-dependent branches or
//! table lookups), and checked against the published test vectors. The
//! CPU's AES and carry-less multiply instructions are `sys/crypto`'s,
//! through the [`gcm::Engine`] and [`cbc::Engine`] traits.

#![no_std]
#![forbid(unsafe_code)]
#![allow(
    clippy::cast_possible_truncation,
    reason = "counters and lengths are split into machine words by design"
)]

pub mod aes;
pub mod blake2b;
pub mod blake2s;
pub mod cbc;
pub mod ccm;
pub mod chacha20;
pub mod chacha20poly1305;
pub mod gcm;
pub mod ghash;
pub mod hmac;
pub mod md5;
pub mod pbkdf2;
pub mod poly1305;
pub mod sha1;
pub mod sha256;
pub mod sha512;
pub mod siphash;
pub mod x25519;
pub mod xts;

/// A hash function, for [`hmac`].
pub trait Hash: Clone {
    /// Bytes per input block.
    const BLOCK: usize;
    /// The digest.
    type Digest: AsRef<[u8]>;
    fn new() -> Self;
    fn update(&mut self, data: &[u8]);
    fn finish(self) -> Self::Digest;
    /// Overwrites the state (which, under a key, is secret) with a fresh one, in a way the
    /// compiler keeps even when the value is about to be dropped.
    fn wipe(&mut self) {
        *self = Self::new();
        core::hint::black_box(&*self);
    }
}

/// Zeroes `bytes` in a way the compiler keeps even when the memory is about to be freed.
pub fn wipe(bytes: &mut [u8]) {
    bytes.fill(0);
    core::hint::black_box(&*bytes);
}

impl Hash for sha1::Sha1 {
    const BLOCK: usize = 64;
    type Digest = [u8; 20];
    fn new() -> Self {
        Self::new()
    }
    fn update(&mut self, data: &[u8]) {
        self.update(data);
    }
    fn finish(self) -> [u8; 20] {
        self.finish()
    }
}

/// Whether `a` and `b` are equal, in time that depends only on their
/// lengths.
#[must_use]
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let d = a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y));
    core::hint::black_box(d) == 0
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod wg_tests;
