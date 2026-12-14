// SPDX-License-Identifier: BSD-2-Clause
//! Copies to and from the calling process (`copyin(9)`, `ddi_copyin`).
//!
//! An address is a number here: the kernel checks that it lies in the calling process's half
//! and takes the fault of one that is not mapped.

use core::ffi::{c_int, c_void};

use abi::errno::Errno;

/// The bit of `ddi_copyin`'s flags that says the "user" address is the kernel's own.
const FKIOCTL: c_int = 0x8000_0000_u32.cast_signed();

// SAFETY: the kernel defines these with these signatures (kernel/src/exports.rs), and both
// are of one build. The one that writes only a slice it is lent is declared safe.
unsafe extern "Rust" {
    fn abyss_copyin(from: u64, to: *mut u8, len: usize) -> bool;
    fn abyss_copyout(from: *const u8, to: u64, len: usize) -> bool;
    safe fn abyss_copyinstr(from: u64, to: &mut [u8]) -> Result<usize, bool>;
}

fn fault_if(done: bool) -> c_int {
    if done { 0 } else { Errno::EFAULT.get() }
}

/// # Safety
/// `to` is writable for `len` bytes.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn copyin(from: *const c_void, to: *mut c_void, len: usize) -> c_int {
    // SAFETY: the caller's contract.
    fault_if(unsafe { abyss_copyin(from.addr() as u64, to.cast(), len) })
}

/// # Safety
/// `from` is readable for `len` bytes.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn copyout(from: *const c_void, to: *mut c_void, len: usize) -> c_int {
    // SAFETY: the caller's contract.
    fault_if(unsafe { abyss_copyout(from.cast(), to.addr() as u64, len) })
}

/// # Safety
/// As [`copyout`].
#[unsafe(no_mangle)]
unsafe extern "C" fn spl_xcopyout(from: *const c_void, to: *mut c_void, len: usize) -> c_int {
    // SAFETY: the caller's contract.
    unsafe { copyout(from, to, len) }
}

/// # Safety
/// `to` is writable for `len` bytes, and `done` null or writable.
#[unsafe(no_mangle)]
unsafe extern "C" fn copyinstr(
    from: *const c_void,
    to: *mut c_void,
    len: usize,
    done: *mut usize,
) -> c_int {
    // SAFETY: the caller's contract; the bytes are written before they are read.
    let to = unsafe {
        core::ptr::write_bytes(to.cast::<u8>(), 0, len);
        core::slice::from_raw_parts_mut(to.cast::<u8>(), len)
    };
    match abyss_copyinstr(from.addr() as u64, to) {
        Ok(n) => {
            if !done.is_null() {
                // SAFETY: the caller's contract.
                unsafe { done.write(n + 1) };
            }
            0
        }
        Err(true) => Errno::ENAMETOOLONG.get(),
        Err(false) => Errno::EFAULT.get(),
    }
}

/// # Safety
/// `to` is writable for `len` bytes, and with `FKIOCTL` set `from` readable for as many.
#[unsafe(no_mangle)]
unsafe extern "C" fn ddi_copyin(
    from: *const c_void,
    to: *mut c_void,
    len: usize,
    flags: c_int,
) -> c_int {
    if flags & FKIOCTL != 0 {
        // SAFETY: the caller's contract.
        unsafe { core::ptr::copy(from.cast::<u8>(), to.cast::<u8>(), len) };
        return 0;
    }
    // SAFETY: the caller's contract.
    if unsafe { copyin(from, to, len) } == 0 {
        0
    } else {
        -1
    }
}

/// # Safety
/// `from` is readable for `len` bytes, and with `FKIOCTL` set `to` writable for as many.
#[unsafe(no_mangle)]
unsafe extern "C" fn ddi_copyout(
    from: *const c_void,
    to: *mut c_void,
    len: usize,
    flags: c_int,
) -> c_int {
    if flags & FKIOCTL != 0 {
        // SAFETY: the caller's contract.
        unsafe { core::ptr::copy(from.cast::<u8>(), to.cast::<u8>(), len) };
        return 0;
    }
    // SAFETY: the caller's contract.
    if unsafe { copyout(from, to, len) } == 0 {
        0
    } else {
        -1
    }
}
