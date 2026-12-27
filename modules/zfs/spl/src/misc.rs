// SPDX-License-Identifier: BSD-2-Clause
//! Random numbers and the system's name.

use core::ffi::{c_char, c_int};

// SAFETY: the kernel defines it with this signature (kernel/src/exports.rs), and both are of
// one build.
unsafe extern "Rust" {
    safe fn abyss_random_fill(out: &mut [u8]) -> bool;
}

/// # Safety
/// `to` is good for `n` bytes.
unsafe fn fill(to: *mut u8, n: usize) -> c_int {
    if n == 0 {
        return 0;
    }
    // SAFETY: the caller's contract.
    let out = unsafe {
        to.write_bytes(0, n);
        core::slice::from_raw_parts_mut(to, n)
    };
    if abyss_random_fill(out) {
        0
    } else {
        abi::errno::Errno::EAGAIN as c_int
    }
}

/// # Safety
/// As `random_get_bytes(9F)`.
#[unsafe(no_mangle)]
unsafe extern "C" fn random_get_bytes(to: *mut u8, n: usize) -> c_int {
    // SAFETY: the caller's contract.
    unsafe { fill(to, n) }
}

/// # Safety
/// As `random_get_bytes(9F)`.
#[unsafe(no_mangle)]
unsafe extern "C" fn random_get_pseudo_bytes(to: *mut u8, n: usize) -> c_int {
    // SAFETY: the caller's contract.
    unsafe { fill(to, n) }
}

/// A number below `range`, or 0 for a range of 0 or 1.
#[unsafe(no_mangle)]
extern "C" fn random_in_range(range: u32) -> u32 {
    if range <= 1 {
        return 0;
    }
    let mut bytes = [0u8; 8];
    abyss_random_fill(&mut bytes);
    u32::try_from(u64::from_le_bytes(bytes) % u64::from(range)).unwrap_or(0)
}

/// `utsname_t`.
#[repr(C)]
struct Utsname {
    system: *const c_char,
    node: *const c_char,
    release: *const c_char,
    version: [u8; 32],
    machine: *const c_char,
}

// SAFETY: the pointers are to constants.
unsafe impl Sync for Utsname {}

#[cfg(target_arch = "x86_64")]
const MACHINE: &core::ffi::CStr = c"amd64";
#[cfg(target_arch = "aarch64")]
const MACHINE: &core::ffi::CStr = c"arm64";
#[cfg(target_arch = "riscv64")]
const MACHINE: &core::ffi::CStr = c"riscv";

/// The system a pool's history and labels name: FreeBSD, as `uname -s` says.
static UTSNAME: Utsname = Utsname {
    system: c"FreeBSD".as_ptr(),
    node: c"".as_ptr(),
    release: concat!(abi::freebsd_release!(), "-RELEASE\0")
        .as_ptr()
        .cast(),
    version: [0; 32],
    machine: MACHINE.as_ptr(),
};

#[unsafe(no_mangle)]
extern "C" fn utsname() -> *const Utsname {
    &raw const UTSNAME
}

/// What the C library's files built here set when they fail (`sbuf`'s), and nothing reads:
/// their callers in the kernel look at what is returned.
#[unsafe(no_mangle)]
static errno: core::sync::atomic::AtomicI32 = core::sync::atomic::AtomicI32::new(0);
