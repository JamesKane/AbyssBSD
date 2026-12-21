// SPDX-License-Identifier: BSD-2-Clause
//! PBKDF2 (PKCS #5 v2.0, RFC 8018 §5.2) over HMAC with any [`Hash`]: GELI
//! derives the key from a passphrase with it (HMAC-SHA-512, the salt and
//! iteration count in its metadata).

use crate::{Hash, hmac};

/// Fills `out` with the key derived from `password` and `salt` in `iterations` rounds (at least one).
pub fn derive<H: Hash>(password: &[u8], salt: &[u8], iterations: u32, out: &mut [u8]) {
    let key = hmac::Key::<H>::new(password);
    for (i, chunk) in out.chunks_mut(digest_len::<H>()).enumerate() {
        // Block indices count from one, big-endian.
        let index = u32::try_from(i + 1).unwrap_or(u32::MAX).to_be_bytes();
        let mut m = key.start();
        m.update(salt);
        m.update(&index);
        let mut u = m.finish();
        let mut t = [0u8; 64];
        let n = u.as_ref().len();
        t[..n].copy_from_slice(u.as_ref());
        for _ in 1..iterations.max(1) {
            u = key.mac(u.as_ref());
            for (t, u) in t.iter_mut().zip(u.as_ref()) {
                *t ^= u;
            }
        }
        chunk.copy_from_slice(&t[..chunk.len()]);
        crate::wipe(&mut t);
    }
}

/// The hash's digest length, without a value of it.
fn digest_len<H: Hash>() -> usize {
    H::new().finish().as_ref().len()
}
