// SPDX-License-Identifier: BSD-2-Clause
//! AES-CCM (NIST SP 800-38C, RFC 3610) with a 12-byte nonce and a 16-byte tag: the other
//! authenticated mode OpenZFS encrypts with. A 12-byte nonce leaves three bytes for the message
//! length, so a message is shorter than 2^24 bytes.
//!
//! Behavior reference: SP 800-38C §6 and Appendix A; FreeBSD's cryptosoft (CCM through
//! `sys/opencrypto/cbc_ccm.c`) for the parameters.

use crate::aes::Aes;
use crate::ct_eq;

/// Bytes in the tag.
pub const TAG: usize = 16;
/// Bytes in a nonce.
pub const NONCE: usize = 12;
/// The longest message: its length is three bytes.
pub const MAX: usize = (1 << 24) - 1;

/// The CBC-MAC of the formatted input: bytes go in as they come and the last block is padded.
struct Mac<'a> {
    aes: &'a Aes,
    x: [u8; 16],
    used: usize,
}

impl Mac<'_> {
    fn feed(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.x[self.used] ^= b;
            self.used += 1;
            if self.used == 16 {
                self.aes.encrypt_block(&mut self.x);
                self.used = 0;
            }
        }
    }

    /// Pads with zeros to a whole block.
    fn pad(&mut self) {
        if self.used != 0 {
            self.aes.encrypt_block(&mut self.x);
            self.used = 0;
        }
    }
}

/// The authentication value `T` for `aad` and the plaintext `data`.
fn cbc_mac(aes: &Aes, nonce: &[u8; NONCE], aad: &[u8], data: &[u8]) -> [u8; 16] {
    let mut b0 = [0u8; 16];
    // Flags: the associated data present, the tag length ((16 - 2) / 2) and the length of the
    // length field minus one (3 - 1).
    b0[0] = (u8::from(!aad.is_empty()) << 6) | (7 << 3) | 2;
    b0[1..13].copy_from_slice(nonce);
    b0[13..].copy_from_slice(&(data.len() as u32).to_be_bytes()[1..]);
    let mut aes_b0 = b0;
    aes.encrypt_block(&mut aes_b0);
    let mut m = Mac {
        aes,
        x: aes_b0,
        used: 0,
    };
    if !aad.is_empty() {
        let n = aad.len();
        if n < 0xFF00 {
            m.feed(&(n as u16).to_be_bytes());
        } else {
            m.feed(&[0xFF, 0xFE]);
            m.feed(&(n as u32).to_be_bytes());
        }
        m.feed(aad);
        m.pad();
    }
    m.feed(data);
    m.pad();
    m.x
}

/// The counter block `A_i`.
fn counter(nonce: &[u8; NONCE], i: u32) -> [u8; 16] {
    let mut a = [0u8; 16];
    a[0] = 2;
    a[1..13].copy_from_slice(nonce);
    a[13..].copy_from_slice(&i.to_be_bytes()[1..]);
    a
}

/// XORs the keystream from counter 1 into `data`; returns the keystream block of counter 0,
/// which masks the tag.
fn crypt(aes: &Aes, nonce: &[u8; NONCE], data: &mut [u8]) -> [u8; 16] {
    for (i, chunk) in data.chunks_mut(16).enumerate() {
        let mut k = counter(nonce, i as u32 + 1);
        aes.encrypt_block(&mut k);
        for (b, k) in chunk.iter_mut().zip(k) {
            *b ^= k;
        }
    }
    let mut s0 = counter(nonce, 0);
    aes.encrypt_block(&mut s0);
    s0
}

/// Encrypts `data` in place; returns the tag, or `None` if `data` is too long.
#[must_use]
pub fn seal(aes: &Aes, nonce: &[u8; NONCE], aad: &[u8], data: &mut [u8]) -> Option<[u8; TAG]> {
    if data.len() > MAX {
        return None;
    }
    let mut t = cbc_mac(aes, nonce, aad, data);
    let s0 = crypt(aes, nonce, data);
    for (t, s) in t.iter_mut().zip(s0) {
        *t ^= s;
    }
    Some(t)
}

/// Decrypts `data` in place and checks `tag`; if it is wrong, `data` is zeroed and the answer
/// is `false`.
#[must_use]
pub fn open(
    aes: &Aes,
    nonce: &[u8; NONCE],
    aad: &[u8],
    data: &mut [u8],
    tag: &[u8; TAG],
) -> bool {
    if data.len() > MAX {
        return false;
    }
    let s0 = crypt(aes, nonce, data);
    let mut t = cbc_mac(aes, nonce, aad, data);
    for (t, s) in t.iter_mut().zip(s0) {
        *t ^= s;
    }
    if ct_eq(&t, tag) {
        true
    } else {
        data.fill(0);
        false
    }
}
