// SPDX-License-Identifier: BSD-2-Clause
//! Transfers through a `zfs_uio_t` (FreeBSD's spl_uio.c over `uiomove(9)`): `zfs_uiomove`,
//! `zfs_uiocopy` and `zfs_uioskip`, over the porting layer's `struct uio`
//! (contrib/openzfs-abyss/include/os/abyss/sys/uio.h).
//!
//! A kernel-space transfer copies; one that skips (`UIO_NOCOPY`) only advances. A user-space
//! transfer is the file system layer's reads and writes (docs/ZFS-Z2.md step 6.4).

use core::ffi::{c_int, c_void};
use core::mem::offset_of;

use abi::errno::Errno;

/// `iovec_t`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Iovec {
    base: *mut u8,
    len: usize,
}

/// `struct uio`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Uio {
    iov: *mut Iovec,
    iovcnt: c_int,
    offset: i64,
    resid: isize,
    segflg: c_int,
    rw: c_int,
    td: *mut c_void,
}

/// `zfs_uio_t`, as far as these read it.
#[repr(C)]
struct ZfsUio {
    uio: *mut Uio,
}

const _: () = {
    assert!(size_of::<Iovec>() == 16 && size_of::<Uio>() == 48);
    assert!(offset_of!(Uio, offset) == 16 && offset_of!(Uio, resid) == 24);
    assert!(offset_of!(Uio, segflg) == 32 && offset_of!(Uio, rw) == 36);
};

/// `enum uio_seg`.
const UIO_SYSSPACE: c_int = 1;
const UIO_NOCOPY: c_int = 2;
/// `enum uio_rw`.
const UIO_READ: c_int = 0;

/// `uiomove`: up to `n` bytes between `cp` and `uio`'s buffers, in `uio`'s direction (a
/// read fills them from `cp`), its vectors, residual and offset advanced past them.
///
/// # Safety
/// `uio`'s vectors describe buffers good for their lengths, and `cp` is good for `n` bytes
/// (unless the transfer only skips).
unsafe fn uiomove(mut cp: *mut u8, mut n: usize, uio: &mut Uio) -> Result<(), Errno> {
    while n > 0 && uio.resid > 0 {
        if uio.iovcnt <= 0 {
            break;
        }
        // SAFETY: the caller's contract: `iovcnt` vectors from `iov`.
        let iov = unsafe { &mut *uio.iov };
        let cnt = iov.len.min(n);
        if cnt == 0 {
            // SAFETY: the next vector, as `uiomove(9)` steps.
            uio.iov = unsafe { uio.iov.add(1) };
            uio.iovcnt -= 1;
            continue;
        }
        match uio.segflg {
            // SAFETY: the caller's contract, for both buffers.
            UIO_SYSSPACE => unsafe {
                if uio.rw == UIO_READ {
                    core::ptr::copy(cp, iov.base, cnt);
                } else {
                    core::ptr::copy(iov.base, cp, cnt);
                }
            },
            UIO_NOCOPY => {}
            // A user-space transfer comes with the file system's reads (step 6.4).
            _ => return Err(Errno::EFAULT),
        }
        // SAFETY: within the vector and within `cp`'s `n` bytes.
        unsafe {
            iov.base = iov.base.add(cnt);
            cp = cp.wrapping_add(cnt);
        }
        iov.len -= cnt;
        uio.resid -= cnt.cast_signed();
        uio.offset += i64::try_from(cnt).unwrap_or(i64::MAX);
        n -= cnt;
    }
    Ok(())
}

fn result(r: Result<(), Errno>) -> c_int {
    match r {
        Ok(()) => 0,
        Err(e) => e as c_int,
    }
}

/// # Safety
/// As `uiomove`, for `uio`'s `struct uio`.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_uiomove(cp: *mut u8, n: usize, _rw: c_int, uio: *mut ZfsUio) -> c_int {
    // SAFETY: the caller's contract.
    result(unsafe { uiomove(cp, n, &mut *(*uio).uio) })
}

/// A copy that leaves `uio` as it was, the bytes moved in `*cbytes`.
///
/// # Safety
/// As `zfs_uiomove`, and `cbytes` is writable.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_uiocopy(
    cp: *mut u8,
    n: usize,
    _rw: c_int,
    uio: *mut ZfsUio,
    cbytes: *mut usize,
) -> c_int {
    // SAFETY: the caller's contract.
    let orig = unsafe { &*(*uio).uio };
    let count = usize::try_from(orig.iovcnt).unwrap_or(0);
    let mut iovs = alloc::vec::Vec::with_capacity(count);
    // SAFETY: `iovcnt` vectors from `iov`.
    iovs.extend_from_slice(unsafe { core::slice::from_raw_parts(orig.iov, count) });
    let mut clone = *orig;
    clone.iov = iovs.as_mut_ptr();
    // SAFETY: the clone's vectors describe the original's buffers.
    let r = unsafe { uiomove(cp, n, &mut clone) };
    // SAFETY: the caller's contract.
    unsafe { cbytes.write((orig.resid - clone.resid).cast_unsigned()) };
    result(r)
}

/// `uio` advanced past `n` bytes, unless it has fewer.
///
/// # Safety
/// As `zfs_uiomove`.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_uioskip(uio: *mut ZfsUio, n: usize) {
    // SAFETY: the caller's contract.
    let u = unsafe { &mut *(*uio).uio };
    if n > u.resid.cast_unsigned() {
        return;
    }
    let seg = u.segflg;
    u.segflg = UIO_NOCOPY;
    // SAFETY: a skip copies nothing.
    let _ = unsafe { uiomove(core::ptr::null_mut(), n, u) };
    u.segflg = seg;
}
