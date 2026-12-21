// SPDX-License-Identifier: BSD-2-Clause
//! XTS-AES (IEEE 1619-2007), as GELI encrypts each sector: two AES keys of
//! the same size, a 128-bit tweak from the data unit's number
//! (little-endian), and whole 16-byte blocks (a sector never needs
//! ciphertext stealing).

use crate::aes::Aes;

/// An XTS-AES implementation: [`Xts`] in software, or one on the CPU's instructions
/// (the kernel's `kcrypto::Xts`), for code that serves both (GELI, in the loader and the kernel).
pub trait Engine: Sized {
    /// From `key`: the data key, then the tweak key, each 16 or 32 bytes; None for another length.
    fn new(key: &[u8]) -> Option<Self>;
    /// Encrypts `data` (whole blocks) as the data unit whose tweak is `iv`.
    fn encrypt(&self, iv: &[u8; 16], data: &mut [u8]);
    /// Decrypts `data` (whole blocks) as the data unit whose tweak is `iv`.
    fn decrypt(&self, iv: &[u8; 16], data: &mut [u8]);
}

/// The next block's tweak: `t` times x in GF(2^128), reduced by x^128 + x^7 + x^2 + x + 1.
#[must_use]
pub const fn next_tweak(t: u128) -> u128 {
    let carry = (t >> 127) as u8;
    (t << 1) ^ (0x87 * carry) as u128
}

impl Engine for Xts {
    fn new(key: &[u8]) -> Option<Self> {
        Self::new(key)
    }
    fn encrypt(&self, iv: &[u8; 16], data: &mut [u8]) {
        self.encrypt(iv, data);
    }
    fn decrypt(&self, iv: &[u8; 16], data: &mut [u8]) {
        self.decrypt(iv, data);
    }
}

/// A data key and a tweak key.
pub struct Xts {
    data: Aes,
    tweak: Aes,
}

impl core::fmt::Debug for Xts {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Xts").finish_non_exhaustive()
    }
}

impl Xts {
    /// From `key`: the data key, then the tweak key, each 16 or 32 bytes; None for another length.
    #[must_use]
    pub fn new(key: &[u8]) -> Option<Self> {
        let (data, tweak) = Self::keys(key)?;
        Some(Self { data, tweak })
    }

    /// `key`'s data key and tweak key, expanded; None for a length XTS does not take.
    #[must_use]
    pub fn keys(key: &[u8]) -> Option<(Aes, Aes)> {
        if key.len() != 32 && key.len() != 64 {
            return None;
        }
        let (d, t) = key.split_at(key.len() / 2);
        Some((Aes::new(d)?, Aes::new(t)?))
    }

    /// Encrypts `data` (whole blocks) as the data unit whose tweak is `iv`.
    pub fn encrypt(&self, iv: &[u8; 16], data: &mut [u8]) {
        self.run(iv, data, Aes::encrypt_block);
    }

    /// Decrypts `data` (whole blocks) as the data unit whose tweak is `iv`.
    pub fn decrypt(&self, iv: &[u8; 16], data: &mut [u8]) {
        self.run(iv, data, Aes::decrypt_block);
    }

    fn run(&self, iv: &[u8; 16], data: &mut [u8], block: fn(&Aes, &mut [u8; 16])) {
        let mut t = *iv;
        self.tweak.encrypt_block(&mut t);
        let mut tw = u128::from_le_bytes(t);
        for b in data.as_chunks_mut::<16>().0 {
            let mask = tw.to_le_bytes();
            for (b, m) in b.iter_mut().zip(mask) {
                *b ^= m;
            }
            block(&self.data, b);
            for (b, m) in b.iter_mut().zip(mask) {
                *b ^= m;
            }
            tw = next_tweak(tw);
        }
    }
}
