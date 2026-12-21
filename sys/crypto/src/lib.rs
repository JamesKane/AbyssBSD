// SPDX-License-Identifier: BSD-2-Clause
//! The kernel's ciphers for TLS and GELI: AES-GCM, AES-CBC and AES-XTS on the CPU's
//! instructions where it has them (AES-NI and PCLMULQDQ; the ARMv8 AES and
//! PMULL instructions), as FreeBSD's `aesni` and `armv8crypto` drivers
//! provide, and `lib/data/crypto`'s constant-time software otherwise.
//! ChaCha20-Poly1305 and the hashes are software on every CPU, as in
//! FreeBSD's `cryptosoft`.
//!
//! The instructions run in a kernel FP/SIMD section ([`sched::simd`]),
//! opened once per call: [`Gcm::with`] and [`Cbc::with`] hand the engine to
//! a closure, which may encrypt a whole record, spread over buffers.
//!
//! XTS is built from the ECB and CBC routines: ECB for encryption, and for decryption CBC from
//! a zero IV, whose chaining is undone with the masks (`aesni_encrypt_xts`, in C over the same
//! instructions, does each block with its tweak).
//!
//! Behavior reference: sys/crypto/aesni/aesni.c, sys/crypto/aesni/aesni_wrap.c,
//! sys/crypto/armv8/armv8_crypto.c, sys/opencrypto/cryptosoft.c.

#![no_std]

pub use crypto::{cbc, chacha20poly1305, gcm, hmac, sha1, sha256, sha512, xts};

use crypto::aes::Aes;

/// Whether this CPU runs AES and GHASH in instructions.
#[must_use]
pub fn accelerated() -> bool {
    hal::crypto::available()
}

/// AES-GCM through the CPU's instructions. Its methods run only inside a
/// kernel FP/SIMD section.
struct HwGcm {
    aes: Aes,
    h: [u8; 16],
}

impl gcm::Engine for HwGcm {
    fn encrypt_block(&self, ctr: &mut [u8; 16]) {
        let k = self.aes.round_keys();
        // SAFETY: `Gcm::with` holds a SIMD section and built this engine
        // only where the instructions exist; one block of 16 bytes.
        unsafe { hal::crypto::aes_ecb_encrypt(k.as_ptr(), self.aes.rounds(), ctr.as_mut_ptr(), 1) };
    }

    fn ctr32(&self, ctr: &mut [u8; 16], data: &mut [u8]) {
        let k = self.aes.round_keys();
        // SAFETY: as above; `data.len() / 16` whole blocks.
        unsafe {
            hal::crypto::aes_ctr32(
                k.as_ptr(),
                self.aes.rounds(),
                ctr.as_mut_ptr(),
                data.as_mut_ptr(),
                data.len() / 16,
            );
        }
    }

    fn ghash(&self, y: &mut [u8; 16], data: &[u8]) {
        // SAFETY: as above.
        unsafe {
            hal::crypto::ghash(
                self.h.as_ptr(),
                y.as_mut_ptr(),
                data.as_ptr(),
                data.len() / 16,
            )
        };
    }
}

impl Drop for HwGcm {
    fn drop(&mut self) {
        self.h.fill(0);
        core::hint::black_box(&mut self.h);
    }
}

enum GcmImpl {
    Soft(gcm::Soft),
    Hw(HwGcm),
}

/// An AES-GCM key.
pub struct Gcm(GcmImpl);

impl core::fmt::Debug for Gcm {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        // Never the key.
        f.debug_struct("Gcm")
            .field("hw", &matches!(self.0, GcmImpl::Hw(_)))
            .finish_non_exhaustive()
    }
}

impl Gcm {
    /// A 16-, 24-, or 32-byte key; `None` for another length.
    #[must_use]
    pub fn new(key: &[u8]) -> Option<Self> {
        Self::with_engine(key, accelerated())
    }

    /// As [`Gcm::new`], in software even where the CPU has instructions.
    #[must_use]
    pub fn new_soft(key: &[u8]) -> Option<Self> {
        Self::with_engine(key, false)
    }

    fn with_engine(key: &[u8], hw: bool) -> Option<Self> {
        if !hw {
            return gcm::Soft::new(key).map(|e| Self(GcmImpl::Soft(e)));
        }
        let mut e = HwGcm {
            aes: Aes::new(key)?,
            h: [0; 16],
        };
        let mut h = [0u8; 16];
        {
            let _simd = sched::simd();
            gcm::Engine::encrypt_block(&e, &mut h);
        }
        e.h = h;
        h.fill(0);
        core::hint::black_box(&mut h);
        Some(Self(GcmImpl::Hw(e)))
    }

    /// Runs `f` with the engine, in a SIMD section when it is the CPU's.
    pub fn with<R>(&self, f: impl FnOnce(&dyn gcm::Engine) -> R) -> R {
        match &self.0 {
            GcmImpl::Soft(e) => f(e),
            GcmImpl::Hw(e) => {
                let _simd = sched::simd();
                f(e)
            }
        }
    }

    /// Encrypts `data` in place; returns the tag.
    pub fn seal(&self, nonce: &[u8; gcm::NONCE], aad: &[u8], data: &mut [u8]) -> [u8; gcm::TAG] {
        self.with(|e| gcm::seal(e, nonce, aad, data))
    }

    /// Checks `tag` and decrypts `data` in place; `false` (and `data`
    /// untouched) if the tag is wrong.
    #[must_use]
    pub fn open(
        &self,
        nonce: &[u8; gcm::NONCE],
        aad: &[u8],
        data: &mut [u8],
        tag: &[u8; gcm::TAG],
    ) -> bool {
        self.with(|e| gcm::open(e, nonce, aad, data, tag))
    }
}

/// AES-CBC through the CPU's instructions. Its methods run only inside a
/// kernel FP/SIMD section.
struct HwCbc<'a> {
    aes: &'a Aes,
    /// The equivalent inverse cipher's round keys.
    dk: &'a [u8; 240],
}

impl cbc::Engine for HwCbc<'_> {
    fn cbc_encrypt(&self, iv: &mut [u8; 16], data: &mut [u8]) {
        let k = self.aes.round_keys();
        // SAFETY: `Cbc::with` holds a SIMD section and has `dk` only where
        // the instructions exist; whole blocks.
        unsafe {
            hal::crypto::aes_cbc_encrypt(
                k.as_ptr(),
                self.aes.rounds(),
                iv.as_mut_ptr(),
                data.as_mut_ptr(),
                data.len() / 16,
            );
        }
    }

    fn cbc_decrypt(&self, iv: &mut [u8; 16], data: &mut [u8]) {
        // SAFETY: as above; `dk` holds `rounds + 1` keys.
        unsafe {
            hal::crypto::aes_cbc_decrypt(
                self.dk.as_ptr(),
                self.aes.rounds(),
                iv.as_mut_ptr(),
                data.as_mut_ptr(),
                data.len() / 16,
            );
        }
    }
}

/// An AES-CBC key.
pub struct Cbc {
    aes: Aes,
    /// The decryption round keys, for the CPU's instructions.
    dk: Option<[u8; 240]>,
}

impl core::fmt::Debug for Cbc {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        // Never the key.
        f.debug_struct("Cbc")
            .field("hw", &self.dk.is_some())
            .finish_non_exhaustive()
    }
}

impl Cbc {
    /// A 16-, 24-, or 32-byte key; `None` for another length.
    #[must_use]
    pub fn new(key: &[u8]) -> Option<Self> {
        Self::with_engine(key, accelerated())
    }

    /// As [`Cbc::new`], in software even where the CPU has instructions.
    #[must_use]
    pub fn new_soft(key: &[u8]) -> Option<Self> {
        Self::with_engine(key, false)
    }

    fn with_engine(key: &[u8], hw: bool) -> Option<Self> {
        let aes = Aes::new(key)?;
        let dk = hw.then(|| aes.dec_round_keys());
        Some(Self { aes, dk })
    }

    /// Runs `f` with the engine, in a SIMD section when it is the CPU's.
    pub fn with<R>(&self, f: impl FnOnce(&dyn cbc::Engine) -> R) -> R {
        match &self.dk {
            None => f(&self.aes),
            Some(dk) => {
                let e = HwCbc { aes: &self.aes, dk };
                let _simd = sched::simd();
                f(&e)
            }
        }
    }
}

impl Drop for Cbc {
    fn drop(&mut self) {
        if let Some(dk) = &mut self.dk {
            dk.fill(0);
            core::hint::black_box(&mut *dk);
        }
    }
}

/// Blocks an XTS pass masks at a time (its masks are on the stack).
const XTS_PASS: usize = 32;

/// XORs each block with its mask.
fn xor_masks(blocks: &mut [[u8; 16]], masks: &[[u8; 16]]) {
    for (b, m) in blocks.iter_mut().zip(masks) {
        for (b, m) in b.iter_mut().zip(m) {
            *b ^= m;
        }
    }
}

/// The CPU's instructions' XTS keys.
struct HwXts {
    data: Aes,
    tweak: Aes,
    /// The data key's equivalent inverse cipher round keys.
    dk: [u8; 240],
}

#[expect(
    clippy::large_enum_variant,
    reason = "made per run of sectors on the worker's stack; boxing would allocate per transfer"
)]
enum XtsImpl {
    Soft(crypto::xts::Xts),
    Hw(HwXts),
}

/// An AES-XTS key (GELI's sectors), on the CPU's instructions where it has them. Each call is
/// one kernel FP/SIMD section, which is one sector for GELI: short, as preemption waits on it.
pub struct Xts(XtsImpl);

impl core::fmt::Debug for Xts {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        // Never the key.
        f.debug_struct("Xts")
            .field("hw", &matches!(self.0, XtsImpl::Hw(_)))
            .finish_non_exhaustive()
    }
}

impl Xts {
    /// The data key, then the tweak key, each 16 or 32 bytes; `None` for another length.
    #[must_use]
    pub fn new(key: &[u8]) -> Option<Self> {
        Self::with_engine(key, accelerated())
    }

    /// As [`Xts::new`], in software even where the CPU has instructions.
    #[must_use]
    pub fn new_soft(key: &[u8]) -> Option<Self> {
        Self::with_engine(key, false)
    }

    fn with_engine(key: &[u8], hw: bool) -> Option<Self> {
        if !hw {
            return crypto::xts::Xts::new(key).map(|x| Self(XtsImpl::Soft(x)));
        }
        let (data, tweak) = crypto::xts::Xts::keys(key)?;
        let dk = data.dec_round_keys();
        Some(Self(XtsImpl::Hw(HwXts { data, tweak, dk })))
    }
}

impl HwXts {
    /// The first block's tweak: `iv` under the tweak key. In a SIMD section.
    fn first_tweak(&self, iv: &[u8; 16]) -> u128 {
        let mut t = *iv;
        let k = self.tweak.round_keys();
        // SAFETY: the caller holds a SIMD section, and this engine exists only where the
        // instructions do; one block of 16 bytes.
        unsafe { hal::crypto::aes_ecb_encrypt(k.as_ptr(), self.tweak.rounds(), t.as_mut_ptr(), 1) };
        u128::from_le_bytes(t)
    }

    fn encrypt(&self, iv: &[u8; 16], data: &mut [u8]) {
        let _simd = sched::simd();
        let mut tw = self.first_tweak(iv);
        let mut masks = [[0u8; 16]; XTS_PASS];
        let k = self.data.round_keys();
        for pass in data.as_chunks_mut::<16>().0.chunks_mut(XTS_PASS) {
            for m in masks.iter_mut().take(pass.len()) {
                *m = tw.to_le_bytes();
                tw = crypto::xts::next_tweak(tw);
            }
            xor_masks(pass, &masks);
            // SAFETY: in the SIMD section above, where the instructions exist; `pass` is
            // `pass.len()` whole blocks.
            unsafe {
                hal::crypto::aes_ecb_encrypt(
                    k.as_ptr(),
                    self.data.rounds(),
                    pass.as_mut_ptr().cast(),
                    pass.len(),
                );
            }
            xor_masks(pass, &masks);
        }
        crypto::wipe(masks.as_flattened_mut());
    }

    fn decrypt(&self, iv: &[u8; 16], data: &mut [u8]) {
        let _simd = sched::simd();
        let mut tw = self.first_tweak(iv);
        let mut masks = [[0u8; 16]; XTS_PASS];
        for pass in data.as_chunks_mut::<16>().0.chunks_mut(XTS_PASS) {
            // Block i becomes C'i = Ci ^ Ti. CBC from a zero IV gives D(C'i) ^ C'(i-1), and
            // the plaintext is D(C'i) ^ Ti: so the mask after is Ti ^ C'(i-1).
            let mut prev = [0u8; 16];
            for (b, m) in pass.iter_mut().zip(masks.iter_mut()) {
                let t = tw.to_le_bytes();
                tw = crypto::xts::next_tweak(tw);
                for ((b, m), (t, p)) in b.iter_mut().zip(m.iter_mut()).zip(t.iter().zip(&prev)) {
                    *b ^= t;
                    *m = t ^ p;
                }
                prev = *b;
            }
            let mut zero = [0u8; 16];
            // SAFETY: in the SIMD section above, where the instructions exist; `dk` holds
            // `rounds + 1` keys; `pass` is `pass.len()` whole blocks; `zero` is 16 bytes.
            unsafe {
                hal::crypto::aes_cbc_decrypt(
                    self.dk.as_ptr(),
                    self.data.rounds(),
                    zero.as_mut_ptr(),
                    pass.as_mut_ptr().cast(),
                    pass.len(),
                );
            }
            xor_masks(pass, &masks);
            crypto::wipe(&mut prev);
        }
        crypto::wipe(masks.as_flattened_mut());
    }
}

impl Drop for HwXts {
    fn drop(&mut self) {
        crypto::wipe(&mut self.dk);
    }
}

impl crypto::xts::Engine for Xts {
    fn new(key: &[u8]) -> Option<Self> {
        Self::new(key)
    }

    fn encrypt(&self, iv: &[u8; 16], data: &mut [u8]) {
        match &self.0 {
            XtsImpl::Soft(x) => x.encrypt(iv, data),
            XtsImpl::Hw(x) => x.encrypt(iv, data),
        }
    }

    fn decrypt(&self, iv: &[u8; 16], data: &mut [u8]) {
        match &self.0 {
            XtsImpl::Soft(x) => x.decrypt(iv, data),
            XtsImpl::Hw(x) => x.decrypt(iv, data),
        }
    }
}
