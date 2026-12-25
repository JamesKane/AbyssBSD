// SPDX-License-Identifier: BSD-2-Clause
//! The C's printing and panicking (docs/storage/zfs.md §4.1).
//!
//! Behavior reference: OpenZFS's module/os/freebsd/spl/spl_cmn_err.c, for what each severity
//! prints; `printf(9)`.

use alloc::vec::Vec;
use core::ffi::{CStr, VaList, c_char, c_int};

use crate::fmt;

// SAFETY: the kernel defines it with this signature (kernel/src/exports.rs), and both are of
// one build.
unsafe extern "Rust" {
    safe fn abyss_console_write(text: &[u8]);
}

/// Writes a line of the layer's own to the console.
pub(crate) fn warn(text: &[u8]) {
    abyss_console_write(text);
}

/// # Safety
/// `s` is null or a NUL-terminated string that lives as long as the result is used.
unsafe fn bytes<'a>(s: *const c_char) -> &'a [u8] {
    if s.is_null() {
        return b"";
    }
    // SAFETY: the caller's contract.
    unsafe { CStr::from_ptr(s) }.to_bytes()
}

/// The text `format` makes of `ap`.
///
/// # Safety
/// As `printf`'s: `format` is a string, and `ap` holds what it says.
pub(crate) unsafe fn text(format: *const c_char, ap: &mut VaList<'_>) -> Vec<u8> {
    let mut out = Vec::new();
    // SAFETY: the caller's contract, for both.
    unsafe { fmt::format(&mut out, bytes(format), ap) };
    out
}

/// Copies as much of `from` as `size` bytes hold with a NUL after it, and returns the whole
/// length.
///
/// # Safety
/// `to` is good for `size` bytes, or `size` is 0.
unsafe fn copy_out(to: *mut u8, size: usize, from: &[u8]) -> c_int {
    if size != 0 {
        let n = from.len().min(size - 1);
        // SAFETY: `n` and the NUL after it fit, by the caller's contract.
        unsafe {
            core::ptr::copy_nonoverlapping(from.as_ptr(), to, n);
            to.add(n).write(0);
        }
    }
    c_int::try_from(from.len()).unwrap_or(c_int::MAX)
}

/// # Safety
/// As C's `vsnprintf`.
#[unsafe(no_mangle)]
unsafe extern "C" fn vsnprintf(
    to: *mut u8,
    size: usize,
    format: *const c_char,
    mut ap: VaList<'_>,
) -> c_int {
    // SAFETY: C's contract for `vsnprintf`.
    unsafe {
        let made = text(format, &mut ap);
        copy_out(to, size, &made)
    }
}

/// # Safety
/// As C's `snprintf`.
#[unsafe(no_mangle)]
unsafe extern "C" fn snprintf(
    to: *mut u8,
    size: usize,
    format: *const c_char,
    mut ap: ...
) -> c_int {
    // SAFETY: C's contract for `snprintf`.
    unsafe {
        let made = text(format, &mut ap);
        copy_out(to, size, &made)
    }
}

/// # Safety
/// As C's `sprintf`: `to` holds what is made.
#[unsafe(no_mangle)]
unsafe extern "C" fn sprintf(to: *mut u8, format: *const c_char, mut ap: ...) -> c_int {
    // SAFETY: C's contract for `sprintf`.
    unsafe {
        let made = text(format, &mut ap);
        copy_out(to, made.len() + 1, &made)
    }
}

/// # Safety
/// As the kernel's `printf`.
#[unsafe(no_mangle)]
unsafe extern "C" fn printf(format: *const c_char, mut ap: ...) -> c_int {
    // SAFETY: C's contract for `printf`.
    let made = unsafe { text(format, &mut ap) };
    abyss_console_write(&made);
    c_int::try_from(made.len()).unwrap_or(c_int::MAX)
}

// `cmn_err`'s severities (sys/cmn_err.h).
const CE_CONT: c_int = 0;
const CE_NOTE: c_int = 1;
const CE_WARN: c_int = 2;
const CE_PANIC: c_int = 3;
const CE_IGNORE: c_int = 4;

/// # Safety
/// As `vcmn_err(9F)`.
unsafe fn message(severity: c_int, format: *const c_char, ap: &mut VaList<'_>) {
    let prefix: &[u8] = match severity {
        CE_CONT => b"zfs(cont): ",
        CE_NOTE => b"zfs: NOTICE: ",
        CE_WARN => b"zfs: WARNING: ",
        CE_PANIC => b"zfs(panic): ",
        CE_IGNORE => return,
        _ => panic!("zfs: unknown severity level"),
    };
    let mut line = Vec::from(prefix);
    // SAFETY: the caller's contract.
    unsafe { fmt::format(&mut line, bytes(format), ap) };
    if severity == CE_PANIC {
        panic!("{}", alloc::string::String::from_utf8_lossy(&line));
    }
    line.push(b'\n');
    abyss_console_write(&line);
}

/// # Safety
/// As `vcmn_err(9F)`.
#[unsafe(no_mangle)]
unsafe extern "C" fn vcmn_err(severity: c_int, format: *const c_char, mut ap: VaList<'_>) {
    // SAFETY: C's contract for `vcmn_err`.
    unsafe { message(severity, format, &mut ap) };
}

/// # Safety
/// As `cmn_err(9F)`.
#[unsafe(no_mangle)]
unsafe extern "C" fn cmn_err(severity: c_int, format: *const c_char, mut ap: ...) {
    // SAFETY: C's contract for `cmn_err`.
    unsafe { message(severity, format, &mut ap) };
}

/// # Safety
/// As the kernel's `panic`.
#[unsafe(no_mangle)]
unsafe extern "C" fn panic(format: *const c_char, mut ap: ...) -> ! {
    // SAFETY: C's contract for `panic`.
    let made = unsafe { text(format, &mut ap) };
    core::panic!("{}", alloc::string::String::from_utf8_lossy(&made));
}

/// `PANIC` and `VERIFYF`.
///
/// # Safety
/// `file` and `function` are strings, and `format` with what follows as `printf`'s.
#[unsafe(no_mangle)]
unsafe extern "C" fn spl_panic(
    file: *const c_char,
    function: *const c_char,
    line: c_int,
    format: *const c_char,
    mut ap: ...
) -> ! {
    // SAFETY: the caller's contract.
    let (file, function, made) = unsafe { (bytes(file), bytes(function), text(format, &mut ap)) };
    core::panic!(
        "{}:{line}: {}(): {}",
        alloc::string::String::from_utf8_lossy(file),
        alloc::string::String::from_utf8_lossy(function),
        alloc::string::String::from_utf8_lossy(&made)
    );
}

/// A failed `VERIFY` or `ASSERT`.
///
/// # Safety
/// All three are strings.
#[unsafe(no_mangle)]
unsafe extern "C" fn spl_assert(
    what: *const c_char,
    file: *const c_char,
    function: *const c_char,
    line: c_int,
) -> ! {
    // SAFETY: the caller's contract.
    let (what, file, function) = unsafe { (bytes(what), bytes(file), bytes(function)) };
    core::panic!(
        "{}:{line}: {}(): VERIFY({}) failed",
        alloc::string::String::from_utf8_lossy(file),
        alloc::string::String::from_utf8_lossy(function),
        alloc::string::String::from_utf8_lossy(what)
    );
}

/// The debug messages' sink: printed when the caller asks (`dprintf`), and otherwise kept
/// nowhere until the message ring is written (step 5, with its sysctl).
///
/// # Safety
/// `file` and `function` are strings, and `format` with what follows as `printf`'s.
#[unsafe(no_mangle)]
unsafe extern "C" fn __dprintf(
    print: c_int,
    file: *const c_char,
    function: *const c_char,
    line: c_int,
    format: *const c_char,
    mut ap: ...
) {
    if print == 0 {
        return;
    }
    // SAFETY: the caller's contract.
    let (file, function, made) = unsafe { (bytes(file), bytes(function), text(format, &mut ap)) };
    let file = file.rsplit(|&c| c == b'/').next().unwrap_or(file);
    let mut out = alloc::format!(
        "{}:{line}:{}(): ",
        alloc::string::String::from_utf8_lossy(file),
        alloc::string::String::from_utf8_lossy(function)
    )
    .into_bytes();
    out.extend_from_slice(&made);
    if out.last() != Some(&b'\n') {
        out.push(b'\n');
    }
    abyss_console_write(&out);
}
