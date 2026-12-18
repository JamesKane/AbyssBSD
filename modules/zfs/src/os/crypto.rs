// SPDX-License-Identifier: BSD-2-Clause
//! The ciphers under OpenZFS's encryption: a keyed AES in GCM or CCM mode with a 12-byte nonce
//! and a 16-byte tag, and HMAC-SHA-512 (the key derivation and the checksums that bind a block
//! to its dataset). `c/crypto_os.c` reads the C's structures and calls these with plain
//! pointers; the portable code (`zio_crypt.c`, `hkdf.c`) is what FreeBSD runs, on these.
//!
//! The data of one call is scattered over vectors (the associated data, the blocks, the tag):
//! it is gathered into one buffer, worked on, and written back, so the ciphers see a message.
//!
//! Behavior reference: OpenZFS's module/os/freebsd/zfs/crypto_os.c (what a call hands over and
//! what it returns), NIST SP 800-38C and SP 800-38D (the modes), RFC 2104 (the MAC).

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::ffi::{c_int, c_void};

use abi::errno::Errno;
use crypto::aes::Aes;
use crypto::ccm;
use crypto::gcm;
use crypto::hmac::{Key, Mac};
use crypto::sha512::Sha512;

/// A keyed cipher, one mode of the two.
enum Cipher {
    Gcm(gcm::Soft),
    Ccm(Aes),
}

/// The `len` bytes at `ptr`, which C may give as null when there are none (a key derived with no
/// salt is such).
///
/// # Safety
/// `ptr` is readable for `len` bytes, if `len` is not zero.
unsafe fn bytes<'a>(ptr: *const u8, len: usize) -> &'a [u8] {
    if len == 0 {
        &[]
    } else {
        // SAFETY: the caller's contract.
        unsafe { core::slice::from_raw_parts(ptr, len) }
    }
}

/// A `struct iovec`.
#[repr(C)]
struct Iov {
    base: *mut u8,
    len: usize,
}

/// `abyss_aead_new`: the cipher for a 16-, 24- or 32-byte key, or null for another length.
///
/// # Safety
/// `key` is readable for `keylen` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn abyss_aead_new(ccm: c_int, key: *const u8, keylen: usize) -> *mut c_void {
    // SAFETY: the caller's contract.
    let key = unsafe { bytes(key, keylen) };
    let cipher = if ccm != 0 {
        Aes::new(key).map(Cipher::Ccm)
    } else {
        gcm::Soft::new(key).map(Cipher::Gcm)
    };
    cipher.map_or(core::ptr::null_mut(), |c| Box::into_raw(Box::new(c)).cast())
}

/// `abyss_aead_free`: drops a cipher, which wipes its key.
///
/// # Safety
/// `cipher` is from `abyss_aead_new` and not freed yet.
#[unsafe(no_mangle)]
unsafe extern "C" fn abyss_aead_free(cipher: *mut c_void) {
    // SAFETY: the caller's contract: it is the box `abyss_aead_new` leaked.
    drop(unsafe { Box::from_raw(cipher.cast::<Cipher>()) });
}

/// What a run of the cipher fails with.
fn run(
    cipher: &Cipher,
    encrypt: bool,
    nonce: &[u8; 12],
    buf: &mut [u8],
    aad_len: usize,
    data_len: usize,
) -> Result<(), Errno> {
    let (aad, rest) = buf.split_at_mut(aad_len);
    let (data, tag) = rest.split_at_mut(data_len);
    let tag: &mut [u8; 16] = tag.try_into().map_err(|_| Errno::EINVAL)?;
    match (cipher, encrypt) {
        (Cipher::Gcm(g), true) => *tag = gcm::seal(g, nonce, aad, data),
        (Cipher::Gcm(g), false) => {
            if !gcm::open(g, nonce, aad, data, tag) {
                return Err(Errno::EBADMSG);
            }
        }
        (Cipher::Ccm(a), true) => *tag = ccm::seal(a, nonce, aad, data).ok_or(Errno::EINVAL)?,
        (Cipher::Ccm(a), false) => {
            if !ccm::open(a, nonce, aad, data, tag) {
                return Err(Errno::EBADMSG);
            }
        }
    }
    Ok(())
}

/// Reads the vectors' bytes into one buffer, which `f` works on; then writes back what follows
/// the first `keep` bytes (the associated data is only read, and may be shared). The buffer is
/// wiped, as it held plaintext.
fn scattered(
    iov: &[Iov],
    keep: usize,
    f: impl FnOnce(&mut [u8]) -> Result<(), Errno>,
) -> Result<(), Errno> {
    let total = iov
        .iter()
        .try_fold(0usize, |t, v| t.checked_add(v.len))
        .ok_or(Errno::EINVAL)?;
    let mut buf = Vec::new();
    buf.try_reserve_exact(total).map_err(|_| Errno::ENOMEM)?;
    for v in iov {
        // SAFETY: the caller of `abyss_aead_run` gives readable vectors; the buffer has room.
        buf.extend_from_slice(unsafe { bytes(v.base, v.len) });
    }
    let result = f(&mut buf);
    if result.is_ok() {
        let mut at = 0;
        for v in iov {
            // The part of this vector past the associated data.
            let skip = keep.saturating_sub(at).min(v.len);
            // A vector with nothing past the associated data (an empty one may have a null base)
            // is not touched.
            if v.len > skip {
                // SAFETY: the vectors are writable (the caller's contract) and `buf` holds as
                // many bytes as they do together.
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        buf[at + skip..].as_ptr(),
                        v.base.add(skip),
                        v.len - skip,
                    );
                }
            }
            at += v.len;
        }
    }
    buf.fill(0);
    core::hint::black_box(&mut buf);
    result
}

/// `abyss_aead_run`: encrypts or decrypts, in place, the vectors `iov`, which together hold
/// `aad_len` bytes of associated data, `data_len` of data, and the 16-byte tag; returns zero or
/// an error number (`EBADMSG` for a tag that does not match, with nothing written back).
///
/// # Safety
/// `cipher` is from `abyss_aead_new`; `iv` is 12 readable bytes; `iov` holds `iovcnt` vectors,
/// each readable and writable for its length.
#[unsafe(no_mangle)]
unsafe extern "C" fn abyss_aead_run(
    cipher: *const c_void,
    encrypt: c_int,
    iv: *const u8,
    iov: *const Iov,
    iovcnt: c_int,
    aad_len: usize,
    data_len: usize,
) -> c_int {
    if iovcnt <= 0 {
        return Errno::EINVAL.get();
    }
    // SAFETY: the caller's contract, and `iovcnt` is above zero so `iov` is not null.
    let (cipher, nonce, iov) = unsafe {
        (
            &*cipher.cast::<Cipher>(),
            &*iv.cast::<[u8; 12]>(),
            core::slice::from_raw_parts(iov, usize::try_from(iovcnt).unwrap_or(0)),
        )
    };
    let Some(need) = aad_len
        .checked_add(data_len)
        .and_then(|n| n.checked_add(16))
    else {
        return Errno::EINVAL.get();
    };
    let have = iov.iter().fold(0usize, |t, v| t.saturating_add(v.len));
    if have != need {
        return Errno::EINVAL.get();
    }
    match scattered(iov, aad_len, |buf| {
        run(cipher, encrypt != 0, nonce, buf, aad_len, data_len)
    }) {
        Ok(()) => 0,
        Err(e) => e.get(),
    }
}

/// The state of a MAC in progress, in the space C's `struct hmac_ctx` gives.
#[repr(transparent)]
struct HmacCtx(Mac<Sha512>);

const _: () = {
    assert!(size_of::<HmacCtx>() <= 64 * 8);
    assert!(align_of::<HmacCtx>() <= 16);
};

/// `abyss_hmac_init`: starts an HMAC-SHA-512 under `key`.
///
/// # Safety
/// `ctx` is writable `struct hmac_ctx` space, 16-aligned; `key` is readable for `keylen` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn abyss_hmac_init(ctx: *mut HmacCtx, key: *const u8, keylen: usize) {
    // SAFETY: the caller's contract.
    unsafe {
        let key = Key::<Sha512>::new(bytes(key, keylen));
        ctx.write(HmacCtx(key.start()));
    }
}

/// `abyss_hmac_update`: feeds `len` bytes.
///
/// # Safety
/// `ctx` was started by [`abyss_hmac_init`] and not finished; `data` is readable for `len`.
#[unsafe(no_mangle)]
unsafe extern "C" fn abyss_hmac_update(ctx: *mut HmacCtx, data: *const u8, len: usize) {
    // SAFETY: the caller's contract.
    unsafe { (*ctx).0.update(bytes(data, len)) };
}

/// `abyss_hmac_final`: writes the first `outlen` (at most 64) bytes of the MAC.
///
/// # Safety
/// `ctx` was started by [`abyss_hmac_init`] and is not used again; `out` is writable for
/// `outlen` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn abyss_hmac_final(ctx: *mut HmacCtx, out: *mut u8, outlen: usize) {
    // SAFETY: the caller's contract: the state is moved out, and what is left is plain bytes;
    // those are overwritten at once with a state that holds no key (the keyed one is secret, and
    // the space is C's, which may keep it).
    let mac = unsafe {
        let state = ctx.read();
        ctx.write(HmacCtx(Key::<Sha512>::new(&[]).start()));
        core::hint::black_box(ctx);
        state
    }
    .0
    .finish();
    let mac = mac.as_ref();
    let n = outlen.min(mac.len());
    // SAFETY: as above, `out` takes `outlen` bytes.
    unsafe { core::ptr::copy_nonoverlapping(mac.as_ptr(), out, n) };
}
