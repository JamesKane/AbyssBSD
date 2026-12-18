// SPDX-License-Identifier: BSD-2-Clause
//! The files ZFS reads and writes itself: a pool's on a file, and the configuration cache. A
//! `zfs_file_t` is the kernel's handle on an open file (`kernel/src/fs/kfile.rs`), so none of
//! these but `zfs_file_get` depends on the calling thread.
//!
//! Behavior reference: sys/contrib/openzfs/module/os/freebsd/zfs/zfs_file_os.c.

use core::ffi::{CStr, c_char, c_int, c_void};

use abi::errno::Errno;
use sched::Sleepable;

/// The kernel's open file, of which C holds only the address.
#[repr(C)]
pub(super) struct File {
    _opaque: [u8; 0],
}

// The kernel defines these with these signatures (`kernel/src/fs/kfile.rs`), and module and
// kernel are of one build.
unsafe extern "Rust" {
    safe fn abyss_file_open(
        s: &Sleepable,
        path: &[u8],
        flags: u32,
        mode: u16,
    ) -> Result<*const File, Errno>;
    safe fn abyss_file_get(s: &Sleepable, fd: i32) -> Option<*const File>;
    fn abyss_file_close(f: *const File);
    fn abyss_file_read(
        s: &Sleepable,
        f: *const File,
        buf: *mut u8,
        len: usize,
        offset: Option<i64>,
    ) -> Result<usize, Errno>;
    fn abyss_file_write(
        s: &Sleepable,
        f: *const File,
        buf: *const u8,
        len: usize,
        offset: Option<i64>,
    ) -> Result<usize, Errno>;
    fn abyss_file_offset(s: &Sleepable, f: *const File) -> i64;
    fn abyss_file_stat(s: &Sleepable, f: *const File) -> Result<(i64, u16), Errno>;
    fn abyss_file_device(f: *const File) -> usize;
    fn abyss_file_sync(s: &Sleepable, f: *const File) -> Result<(), Errno>;
    fn abyss_file_deallocate(
        s: &Sleepable,
        f: *const File,
        offset: u64,
        len: u64,
    ) -> Result<(), Errno>;
    safe fn abyss_file_unlink(s: &Sleepable, path: &[u8]) -> Result<(), Errno>;
}

/// `zfs_file_attr_t`.
#[repr(C)]
pub(super) struct Attr {
    size: u64,
    mode: u16,
}

/// The token a call that may sleep wants.
fn sleepable() -> Sleepable {
    // SAFETY: the C calls these from threads of the module's own or in a system call, holding
    // no spin lock: its callers are those of FreeBSD's, which sleeps in the same places (but
    // for the file's offset, asked for in an ioctl's handler).
    unsafe { Sleepable::assume() }
}

fn answer<T>(r: Result<T, Errno>, ok: impl FnOnce(T)) -> c_int {
    match r {
        Ok(v) => {
            ok(v);
            0
        }
        Err(e) => e.get(),
    }
}

/// # Safety
/// `path` is a string, and `fp` is writable.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_file_open(
    path: *const c_char,
    flags: c_int,
    mode: c_int,
    _cr: *mut c_void,
    fp: *mut *const File,
) -> c_int {
    // SAFETY: the caller's contract.
    let path = unsafe { CStr::from_ptr(path) };
    let mode = u16::try_from(mode & 0o7777).unwrap_or(0);
    let r = abyss_file_open(&sleepable(), path.to_bytes(), flags.cast_unsigned(), mode);
    // SAFETY: the caller's contract.
    answer(r, |f| unsafe { fp.write(f) })
}

/// # Safety
/// `fp` is an open `zfs_file_t`, not used again.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_file_close(fp: *const File) {
    // SAFETY: the caller's contract.
    unsafe { abyss_file_close(fp) };
}

/// The end of a transfer of `len` bytes of which `done` moved: what is left goes to `resid`,
/// and without it a short write is an error.
///
/// # Safety
/// `resid` is null or writable.
unsafe fn finish(len: usize, done: usize, resid: *mut isize, whole: bool) -> c_int {
    let left = len - done;
    if !resid.is_null() {
        // SAFETY: the caller's contract.
        unsafe { resid.write(left.cast_signed()) };
    } else if left != 0 && whole {
        return Errno::EIO.get();
    }
    0
}

/// # Safety
/// `buf` is readable for `len` bytes (and may be null for none).
unsafe fn write(
    fp: *const File,
    buf: *const c_void,
    len: usize,
    offset: Option<i64>,
    resid: *mut isize,
) -> c_int {
    let buf = if len == 0 {
        core::ptr::NonNull::<u8>::dangling().as_ptr().cast_const()
    } else {
        buf.cast::<u8>()
    };
    // SAFETY: the file is open, and the buffer is the caller's contract.
    match unsafe { abyss_file_write(&sleepable(), fp, buf, len, offset) } {
        // SAFETY: the caller's contract of `resid`.
        Ok(n) => unsafe { finish(len, n, resid, true) },
        Err(e) => e.get(),
    }
}

/// # Safety
/// `buf` is writable for `len` bytes (and may be null for none), and nothing else uses them
/// meanwhile.
unsafe fn read(
    fp: *const File,
    buf: *mut c_void,
    len: usize,
    offset: Option<i64>,
    resid: *mut isize,
) -> c_int {
    let buf = if len == 0 {
        core::ptr::NonNull::<u8>::dangling().as_ptr()
    } else {
        buf.cast::<u8>()
    };
    // SAFETY: the file is open, and the buffer is the caller's contract.
    match unsafe { abyss_file_read(&sleepable(), fp, buf, len, offset) } {
        // A short read without `resid` is not an error, as FreeBSD's is not.
        // SAFETY: the caller's contract of `resid`.
        Ok(n) => unsafe { finish(len, n, resid, false) },
        Err(e) => e.get(),
    }
}

/// # Safety
/// An open file, `len` readable bytes at `buf`, and `resid` null or writable.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_file_write(
    fp: *const File,
    buf: *const c_void,
    len: usize,
    resid: *mut isize,
) -> c_int {
    // SAFETY: the caller's contract.
    unsafe { write(fp, buf, len, None, resid) }
}

/// # Safety
/// As [`zfs_file_write`].
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_file_pwrite(
    fp: *const File,
    buf: *const c_void,
    len: usize,
    off: i64,
    _ashift: u8,
    resid: *mut isize,
) -> c_int {
    // SAFETY: the caller's contract.
    unsafe { write(fp, buf, len, Some(off), resid) }
}

/// # Safety
/// An open file, `len` writable bytes at `buf`, and `resid` null or writable.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_file_read(
    fp: *const File,
    buf: *mut c_void,
    len: usize,
    resid: *mut isize,
) -> c_int {
    // SAFETY: the caller's contract.
    unsafe { read(fp, buf, len, None, resid) }
}

/// # Safety
/// As [`zfs_file_read`].
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_file_pread(
    fp: *const File,
    buf: *mut c_void,
    len: usize,
    off: i64,
    resid: *mut isize,
) -> c_int {
    // SAFETY: the caller's contract.
    unsafe { read(fp, buf, len, Some(off), resid) }
}

/// # Safety
/// An open file, and `attr` writable.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_file_getattr(fp: *const File, attr: *mut Attr) -> c_int {
    // SAFETY: the caller's contract.
    let r = unsafe { abyss_file_stat(&sleepable(), fp) };
    answer(r, |(size, mode)| {
        // SAFETY: the caller's contract.
        unsafe {
            attr.write(Attr {
                size: size.cast_unsigned(),
                mode,
            });
        }
    })
}

/// # Safety
/// An open file.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_file_fsync(fp: *const File, _flags: c_int) -> c_int {
    // SAFETY: the caller's contract.
    answer(unsafe { abyss_file_sync(&sleepable(), fp) }, |()| {})
}

/// A file vdev's trim: the range reads as zeros (`vn_deallocate`). A file system that can
/// gives the blocks back (tmpfs); the others have zeros written over the range's data, as
/// `vop_stddeallocate` does, so a trim there is real writes.
///
/// # Safety
/// An open file.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_file_deallocate(fp: *const File, off: i64, len: i64) -> c_int {
    let (Ok(off), Ok(len)) = (u64::try_from(off), u64::try_from(len)) else {
        return Errno::EINVAL.get();
    };
    // SAFETY: the caller's contract.
    answer(
        unsafe { abyss_file_deallocate(&sleepable(), fp, off, len) },
        |()| {},
    )
}

/// # Safety
/// An open file.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_file_off(fp: *const File) -> i64 {
    // SAFETY: the caller's contract.
    unsafe { abyss_file_offset(&sleepable(), fp) }
}

/// # Safety
/// `path` is a string.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_file_unlink(path: *const c_char) -> c_int {
    // SAFETY: the caller's contract.
    let path = unsafe { CStr::from_ptr(path) };
    answer(abyss_file_unlink(&sleepable(), path.to_bytes()), |()| {})
}

#[unsafe(no_mangle)]
extern "C" fn zfs_file_get(fd: c_int) -> *const File {
    abyss_file_get(&sleepable(), fd).unwrap_or(core::ptr::null())
}

/// # Safety
/// A file from [`zfs_file_get`], not used again.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_file_put(fp: *const File) {
    // SAFETY: the caller's contract.
    unsafe { abyss_file_close(fp) };
}

/// The state of another open of `/dev/zfs` (`zfs_file_private`, FreeBSD's `devfs_get_cdevpriv`),
/// which the commands with a cleanup descriptor name (`zfs send -R`'s holds, `zfs receive`'s
/// map of guids): the table of the control device's opens finds it by the address of the
/// driver object behind the file. Null for a file that is no open of that device.
///
/// # Safety
/// `fp` is a file from [`zfs_file_get`].
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_file_private(fp: *const File) -> *mut c_void {
    // SAFETY: the caller's contract.
    let at = unsafe { abyss_file_device(fp) };
    super::control::state_of(at)
}
