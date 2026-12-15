// SPDX-License-Identifier: BSD-2-Clause
//! Transfers through a `zfs_uio_t` (FreeBSD's spl_uio.c over `uiomove(9)`): `zfs_uiomove`,
//! `zfs_uiocopy` and `zfs_uioskip`, over the porting layer's `struct uio`
//! (contrib/openzfs-abyss/include/os/abyss/sys/uio.h).
//!
//! A kernel-space transfer copies; one that skips (`UIO_NOCOPY`) only advances. A user-space
//! one is the file system layer's `read` and `write`: `uio_abyss` is its transfer, which the
//! ZPL moves (`zfs_abyss_uio_move`, modules/zfs/src/zpl/znode.rs), with the copies that do not
//! fault of FreeBSD's `vn_io_fault_uiomove` when the VFS asks for them.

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
    abyss: *mut c_void,
}

/// `zfs_uio_t`, as far as these read it.
#[repr(C)]
struct ZfsUio {
    uio: *mut Uio,
}

const _: () = {
    assert!(size_of::<Iovec>() == 16 && size_of::<Uio>() == 56);
    assert!(offset_of!(Uio, offset) == 16 && offset_of!(Uio, resid) == 24);
    assert!(offset_of!(Uio, segflg) == 32 && offset_of!(Uio, rw) == 36);
    assert!(offset_of!(Uio, abyss) == 48);
};

unsafe extern "C" {
    /// Moves `n` bytes between `cp` and the file system layer's transfer `abyss` in `rw`'s
    /// direction, the count moved in `*moved`; `EFAULT` where a copy stopped short.
    fn zfs_abyss_uio_move(
        abyss: *mut c_void,
        cp: *mut u8,
        n: usize,
        rw: c_int,
        moved: *mut usize,
    ) -> c_int;
    /// Copies `n` bytes from the transfer `abyss` to `cp` leaving it where it was until
    /// `zfs_abyss_uio_skip` takes them, the count in `*copied`; `EFAULT` where it stopped
    /// short, with the transfer as it was.
    fn zfs_abyss_uio_copy(abyss: *mut c_void, cp: *mut u8, n: usize, copied: *mut usize) -> c_int;
    /// Moves the transfer `abyss` past `n` bytes, those `zfs_abyss_uio_copy` copied; `EFAULT`
    /// if it could not.
    fn zfs_abyss_uio_skip(abyss: *mut c_void, n: usize) -> c_int;
}

/// `enum uio_seg`.
const UIO_USERSPACE: c_int = 0;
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
    if uio.segflg == UIO_USERSPACE {
        let n = n.min(usize::try_from(uio.resid).unwrap_or(0));
        if n == 0 {
            return Ok(());
        }
        if uio.abyss.is_null() {
            return Err(Errno::EFAULT);
        }
        // What moved counts even with an error: a transfer that fails after part of a copy
        // has moved that part, but the callers stop at the first error, and the ZPL's reads
        // count from the transfer itself.
        let mut moved = 0;
        // SAFETY: the caller's contract; a user-space `struct uio` is the ZPL's, `abyss` its
        // transfer, alive for the call that made it.
        let error = unsafe { zfs_abyss_uio_move(uio.abyss, cp, n, uio.rw, &raw mut moved) };
        uio.resid -= moved.cast_signed();
        uio.offset += i64::try_from(moved).unwrap_or(i64::MAX);
        return match error {
            0 => Ok(()),
            e => Err(Errno::from_raw(e).unwrap_or(Errno::EFAULT)),
        };
    }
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
            _ => return Err(Errno::EFAULT),
        }
        // Past what moved: within the vector, and within `cp`'s `n` bytes (a skip's are null).
        iov.base = iov.base.wrapping_add(cnt);
        cp = cp.wrapping_add(cnt);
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

/// `vn_io_fault_uiomove`: the VFS has set the transfer's copies not to fault where it wants
/// them so (`Uio::set_no_fault`), so this is `zfs_uiomove`.
///
/// # Safety
/// As `zfs_uiomove`.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_uio_fault_move(
    cp: *mut u8,
    n: usize,
    rw: c_int,
    uio: *mut ZfsUio,
) -> c_int {
    // SAFETY: the caller's contract.
    unsafe { zfs_uiomove(cp, n, rw, uio) }
}

/// A copy that leaves `uio` as it was, the bytes moved in `*cbytes`. A user-space one is
/// `zfs_write`'s full-block copy, which the transfer leaves pending until `zfs_uioskip`.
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
    if orig.segflg == UIO_USERSPACE {
        let n = n.min(usize::try_from(orig.resid).unwrap_or(0));
        if orig.abyss.is_null() {
            return Errno::EFAULT as c_int;
        }
        let mut copied = 0;
        // SAFETY: the caller's contract; a user-space `struct uio` is the ZPL's, `abyss` its
        // transfer, alive for the call that made it.
        let error = unsafe { zfs_abyss_uio_copy(orig.abyss, cp, n, &raw mut copied) };
        // SAFETY: the caller's contract.
        unsafe { cbytes.write(copied) };
        return error;
    }
    let count = usize::try_from(orig.iovcnt).unwrap_or(0);
    let mut iovs = alloc::vec::Vec::with_capacity(count);
    if count > 0 {
        // SAFETY: `iovcnt` vectors from `iov`.
        iovs.extend_from_slice(unsafe { core::slice::from_raw_parts(orig.iov, count) });
    }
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
    if u.segflg == UIO_USERSPACE {
        // `zfs_write`'s, after its `zfs_uiocopy` of the same bytes: the transfer takes them.
        // SAFETY: as in `zfs_uiocopy`.
        if u.abyss.is_null() || unsafe { zfs_abyss_uio_skip(u.abyss, n) } != 0 {
            return;
        }
        u.resid -= n.cast_signed();
        u.offset += i64::try_from(n).unwrap_or(i64::MAX);
        return;
    }
    let seg = u.segflg;
    u.segflg = UIO_NOCOPY;
    // SAFETY: a skip copies nothing.
    let _ = unsafe { uiomove(core::ptr::null_mut(), n, u) };
    u.segflg = seg;
}
