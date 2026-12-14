// SPDX-License-Identifier: BSD-2-Clause
//! The setters FreeBSD writes by hand (`param_set_*`), and `sysctl_handle_string`, which the
//! portable handlers call.
//!
//! Behavior reference: OpenZFS's module/os/freebsd/zfs/sysctl_os.c.

#![allow(
    clippy::cast_possible_truncation,
    reason = "a setter of four bytes was given its value from four bytes"
)]

use alloc::boxed::Box;
use alloc::sync::Arc;
use core::ffi::{CStr, c_char, c_int, c_void};
use core::sync::atomic::{AtomicI32, AtomicPtr, AtomicU32, AtomicU64, Ordering};

use abi::errno::Errno;
use sysctl::{NodeId, Number, Tree, Value};

use super::{Request, guarded};

const ASHIFT_MIN: u32 = 9;
const ASHIFT_MAX: u32 = 16;
/// `2 << SPA_MAXBLOCKSHIFT`, the least `arc_min` may be set to.
const LEAST_ARC_MIN: u64 = 2 << 24;

// SAFETY: modules/zfs/c/os_layer.c and OpenZFS's C define these with these signatures; the
// words are its tunables, read and written without a lock.
unsafe extern "C" {
    safe static zfs_abyss_min_arc_max: u64;
    safe static zfs_arc_max: AtomicU64;
    safe static zfs_arc_min: AtomicU64;
    safe static zfs_multihost_interval: AtomicU64;
    safe static zfs_deadman_synctime_ms: AtomicU64;
    safe static zfs_deadman_ziotime_ms: AtomicU64;
    safe static zfs_deadman_failmode: AtomicPtr<c_char>;
    safe static zfs_active_allocator: AtomicPtr<c_char>;
    safe static spa_slop_shift: AtomicI32;
    safe static zfs_vdev_min_auto_ashift: AtomicU32;
    safe static zfs_vdev_max_auto_ashift: AtomicU32;
    fn zfs_abyss_arc_c_min() -> u64;
    fn zfs_abyss_arc_c_max() -> u64;
    fn zfs_abyss_spa_up() -> c_int;
    fn arc_all_memory() -> u64;
    fn arc_tuning_update(verbose: c_int);
    fn mmp_signal_all_threads();
    fn spa_set_deadman_synctime(ns: u64);
    fn spa_set_deadman_ziotime(ns: u64);
    fn param_set_deadman_failmode_common(value: *const c_char) -> c_int;
    fn param_set_active_allocator_common(value: *const c_char) -> c_int;
    fn vdev_raidz_impl_get(buffer: *mut c_char, size: usize) -> c_int;
    fn vdev_raidz_impl_set(value: *const c_char) -> c_int;
}

/// `SYSCTL_OUT`: gives the reader more bytes.
///
/// # Safety
/// `request` is one of this module's making, and `data` readable for `len` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn spl_sysctl_out(request: *mut Request, data: *const u8, len: usize) -> c_int {
    // SAFETY: the caller's contract.
    unsafe {
        if let Some(old) = (*request).old.as_mut() {
            old.extend_from_slice(core::slice::from_raw_parts(data, len));
        }
    }
    0
}

/// `sysctl_handle_string`: gives the reader `buffer`'s string, then puts a written one there.
///
/// # Safety
/// `buffer` is `size` bytes holding a string, and `request` of this module's making.
#[unsafe(no_mangle)]
unsafe extern "C" fn sysctl_handle_string(
    _oid: *mut c_void,
    buffer: *mut u8,
    size: isize,
    request: *mut Request,
) -> c_int {
    let Ok(size) = usize::try_from(size) else {
        return Errno::EINVAL.get();
    };
    // SAFETY: the caller's contract.
    unsafe {
        let r = &mut *request;
        if let Some(old) = r.old.as_mut() {
            let held = core::slice::from_raw_parts(buffer, size);
            let end = held.iter().position(|&c| c == 0).unwrap_or(size);
            old.extend_from_slice(&held[..end]);
            old.push(0);
        }
        if !r.new.is_null() {
            let new = core::slice::from_raw_parts(r.new, r.new_len);
            let end = new.iter().position(|&c| c == 0).unwrap_or(new.len());
            if end >= size {
                return Errno::EINVAL.get();
            }
            core::ptr::copy_nonoverlapping(new.as_ptr(), buffer, end);
            buffer.add(end).write(0);
        }
    }
    0
}

/// The new value of a `width`-byte number, if one is written.
///
/// # Safety
/// `request` is a handler's.
unsafe fn written(request: *mut Request, width: usize) -> Result<Option<u64>, c_int> {
    // SAFETY: the caller's contract.
    let r = unsafe { &*request };
    if r.new.is_null() {
        return Ok(None);
    }
    if r.new_len < width {
        return Err(Errno::EINVAL.get());
    }
    let mut bytes = [0; 8];
    // SAFETY: at least `width` bytes are there, as above.
    unsafe { core::ptr::copy_nonoverlapping(r.new, bytes.as_mut_ptr(), width) };
    Ok(Some(u64::from_le_bytes(bytes)))
}

/// A handler named `$name` for a number of `$width` bytes: `$set` is given the written value
/// and the variable the record names.
macro_rules! setter {
    ($name:ident, $width:literal, |$value:ident, $variable:ident| $set:expr) => {
        /// # Safety
        /// A handler's contract.
        #[unsafe(no_mangle)]
        unsafe extern "C" fn $name(
            _oid: *mut c_void,
            $variable: *mut c_void,
            _arg2: isize,
            request: *mut Request,
        ) -> c_int {
            // SAFETY: the caller's contract.
            match unsafe { written(request, $width) } {
                // SAFETY: the C's functions, on a thread that may sleep.
                #[allow(unused_unsafe, reason = "not every setter calls into C")]
                Ok(Some($value)) => unsafe { $set },
                Ok(None) => 0,
                Err(e) => e,
            }
        }
    };
}

setter!(param_set_arc_u64, 8, |value, variable| {
    (*variable.cast::<AtomicU64>()).store(value, Ordering::Relaxed);
    arc_tuning_update(1);
    0
});

setter!(param_set_arc_int, 4, |value, variable| {
    (*variable.cast::<AtomicU32>()).store(value as u32, Ordering::Relaxed);
    arc_tuning_update(1);
    0
});

setter!(param_set_arc_max, 8, |value, _variable| {
    if value != 0
        && (value < zfs_abyss_min_arc_max
            || value <= zfs_abyss_arc_c_min()
            || value >= arc_all_memory())
    {
        Errno::EINVAL.get()
    } else {
        zfs_arc_max.store(value, Ordering::Relaxed);
        arc_tuning_update(1);
        // Shows what it was tuned to.
        let tuned = zfs_abyss_arc_c_max();
        if value != 0 && tuned != 0 {
            zfs_arc_max.store(tuned, Ordering::Relaxed);
        }
        0
    }
});

setter!(param_set_arc_min, 8, |value, _variable| {
    let most = zfs_abyss_arc_c_max();
    // Nothing is made yet for a value from the environment to be above.
    if value != 0 && (value < LEAST_ARC_MIN || (most != 0 && value > most)) {
        Errno::EINVAL.get()
    } else {
        zfs_arc_min.store(value, Ordering::Relaxed);
        arc_tuning_update(1);
        // Before the cache is made there is no tuned value: what was set stays, for
        // `arc_init` to apply (FreeBSD's writes back zero, and so loses it).
        let tuned = zfs_abyss_arc_c_min();
        if value != 0 && tuned != 0 {
            zfs_arc_min.store(tuned, Ordering::Relaxed);
        }
        0
    }
});

setter!(param_set_multihost_interval, 8, |value, _variable| {
    zfs_multihost_interval.store(value, Ordering::Relaxed);
    if zfs_abyss_spa_up() != 0 {
        mmp_signal_all_threads();
    }
    0
});

setter!(param_set_deadman_synctime, 8, |value, _variable| {
    zfs_deadman_synctime_ms.store(value, Ordering::Relaxed);
    spa_set_deadman_synctime(value.saturating_mul(1_000_000));
    0
});

setter!(param_set_deadman_ziotime, 8, |value, _variable| {
    zfs_deadman_ziotime_ms.store(value, Ordering::Relaxed);
    spa_set_deadman_ziotime(
        zfs_deadman_synctime_ms
            .load(Ordering::Relaxed)
            .saturating_mul(1_000_000),
    );
    0
});

setter!(param_set_slop_shift, 4, |value, _variable| {
    if (1..=31).contains(&value) {
        spa_slop_shift.store(value as i32, Ordering::Relaxed);
        0
    } else {
        Errno::EINVAL.get()
    }
});

setter!(param_set_min_auto_ashift, 4, |value, _variable| {
    let value = value as u32;
    if value < ASHIFT_MIN || value > zfs_vdev_max_auto_ashift.load(Ordering::Relaxed) {
        Errno::EINVAL.get()
    } else {
        zfs_vdev_min_auto_ashift.store(value, Ordering::Relaxed);
        0
    }
});

setter!(param_set_max_auto_ashift, 4, |value, _variable| {
    let value = value as u32;
    if value > ASHIFT_MAX || value < zfs_vdev_min_auto_ashift.load(Ordering::Relaxed) {
        Errno::EINVAL.get()
    } else {
        zfs_vdev_max_auto_ashift.store(value, Ordering::Relaxed);
        0
    }
});

/// Reads the string `held` (or what a buffer holds), and gives a written one to `set`.
///
/// # Safety
/// A handler's contract; `held` is null or a string.
unsafe fn string(
    held: *const c_char,
    request: *mut Request,
    set: impl FnOnce(*const c_char) -> c_int,
) -> c_int {
    let mut buffer = [0_u8; 128];
    // SAFETY: the caller's contract.
    unsafe {
        if !held.is_null() {
            let held = CStr::from_ptr(held).to_bytes();
            let n = held.len().min(buffer.len() - 1);
            buffer[..n].copy_from_slice(&held[..n]);
        }
        let size = isize::try_from(buffer.len()).unwrap_or(0);
        let error = sysctl_handle_string(core::ptr::null_mut(), buffer.as_mut_ptr(), size, request);
        if error != 0 || (*request).new.is_null() {
            return error;
        }
    }
    // The C's cuts a newline off in place.
    set(buffer.as_mut_ptr().cast_const().cast())
}

/// # Safety
/// A handler's contract.
#[unsafe(no_mangle)]
unsafe extern "C" fn param_set_deadman_failmode(
    _oid: *mut c_void,
    _variable: *mut c_void,
    _arg2: isize,
    request: *mut Request,
) -> c_int {
    let held = zfs_deadman_failmode.load(Ordering::Acquire);
    // SAFETY: the caller's contract, and `held` one of the C's literals.
    unsafe {
        string(held, request, |new| {
            let name = CStr::from_ptr(new);
            for known in [c"wait", c"continue", c"panic"] {
                if name == known {
                    zfs_deadman_failmode.store(known.as_ptr().cast_mut(), Ordering::Release);
                }
            }
            // It answers a negative number.
            -param_set_deadman_failmode_common(new)
        })
    }
}

/// # Safety
/// A handler's contract.
#[unsafe(no_mangle)]
unsafe extern "C" fn param_set_active_allocator(
    _oid: *mut c_void,
    _variable: *mut c_void,
    _arg2: isize,
    request: *mut Request,
) -> c_int {
    let held = zfs_active_allocator.load(Ordering::Acquire);
    // SAFETY: as above.
    unsafe { string(held, request, |new| param_set_active_allocator_common(new)) }
}

/// # Safety
/// A handler's contract.
#[unsafe(no_mangle)]
unsafe extern "C" fn param_set_raidz_impl(
    _oid: *mut c_void,
    _variable: *mut c_void,
    _arg2: isize,
    request: *mut Request,
) -> c_int {
    let mut held = [0 as c_char; 128];
    // SAFETY: the caller's contract; the C writes a string into `held`.
    unsafe {
        vdev_raidz_impl_get(held.as_mut_ptr(), held.len());
        string(held.as_ptr(), request, |new| vdev_raidz_impl_set(new))
    }
}

/// `ZFS_DEBUG_MODIFY`: checksums of buffers not being changed, which every buffer must have
/// had from the start.
const DEBUG_MODIFY: u32 = 1 << 4;

// `sysctl_vfs_zfs_debug_flags`: the check may be turned off while running, not on.
setter!(param_set_debugflags, 4, |value, _variable| {
    let mut flags = value as u32;
    if zfs_flags.load(Ordering::Relaxed) & DEBUG_MODIFY == 0 {
        flags &= !DEBUG_MODIFY;
    }
    zfs_flags.store(flags, Ordering::Relaxed);
    0
});

/// A legacy name's variable, and how it is written.
#[derive(Clone, Copy)]
enum Legacy {
    Int(&'static AtomicI32),
    Uint(&'static AtomicU32),
    Long(&'static AtomicU64),
    Quad(&'static AtomicU64),
}

impl Legacy {
    fn value(self) -> Value {
        match self {
            Self::Int(v) => Value::Int(Box::new(move || v.load(Ordering::Relaxed))),
            Self::Uint(v) => Value::Uint(Box::new(move || v.load(Ordering::Relaxed))),
            Self::Long(v) => Value::Ulong(Box::new(move || v.load(Ordering::Relaxed))),
            Self::Quad(v) => Value::U64(Box::new(move || v.load(Ordering::Relaxed))),
        }
    }

    /// Writes it, through `set` if it has a setter.
    fn write(self, bytes: &[u8], set: Option<super::Handler>) -> Result<(), Errno> {
        let Some(set) = set else {
            let word = || bytes.first_chunk::<4>().copied().ok_or(Errno::EINVAL);
            match self {
                Self::Int(v) => v.store(i32::from_ne_bytes(word()?), Ordering::Relaxed),
                Self::Uint(v) => v.store(u32::from_ne_bytes(word()?), Ordering::Relaxed),
                Self::Long(v) | Self::Quad(v) => v.store(
                    u64::from_ne_bytes(*bytes.first_chunk().ok_or(Errno::EINVAL)?),
                    Ordering::Relaxed,
                ),
            }
            return Ok(());
        };
        let mut request = Request {
            new: bytes.as_ptr(),
            new_len: bytes.len(),
            old: core::ptr::null_mut(),
            old_len: 0,
        };
        // SAFETY: the handler with a request of new bytes, on a thread that may sleep; these
        // take no variable.
        match unsafe {
            set(
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                0,
                &raw mut request,
            )
        } {
            0 => Ok(()),
            e => Err(Errno::from_raw(e).unwrap_or(Errno::EINVAL)),
        }
    }
}

// SAFETY: OpenZFS's C defines these; its tunables, read and written without a lock.
unsafe extern "C" {
    safe static l2arc_write_max: AtomicU64;
    safe static l2arc_write_boost: AtomicU64;
    safe static l2arc_headroom: AtomicU64;
    safe static l2arc_headroom_boost: AtomicU64;
    safe static l2arc_feed_secs: AtomicU64;
    safe static l2arc_feed_min_ms: AtomicU64;
    safe static l2arc_noprefetch: AtomicI32;
    safe static l2arc_feed_again: AtomicI32;
    safe static l2arc_norw: AtomicI32;
    safe static zfs_abd_scatter_enabled: AtomicI32;
    safe static zfs_flags: AtomicU32;
}

/// The names FreeBSD keeps at `vfs.zfs` itself.
fn names() -> [(&'static str, Legacy, Option<super::Handler>); 15] {
    [
        (
            "arc_max",
            Legacy::Long(&zfs_arc_max),
            Some(param_set_arc_max),
        ),
        (
            "arc_min",
            Legacy::Long(&zfs_arc_min),
            Some(param_set_arc_min),
        ),
        (
            "min_auto_ashift",
            Legacy::Uint(&zfs_vdev_min_auto_ashift),
            Some(param_set_min_auto_ashift),
        ),
        (
            "max_auto_ashift",
            Legacy::Uint(&zfs_vdev_max_auto_ashift),
            Some(param_set_max_auto_ashift),
        ),
        ("l2arc_write_max", Legacy::Quad(&l2arc_write_max), None),
        ("l2arc_write_boost", Legacy::Quad(&l2arc_write_boost), None),
        ("l2arc_headroom", Legacy::Quad(&l2arc_headroom), None),
        (
            "l2arc_headroom_boost",
            Legacy::Quad(&l2arc_headroom_boost),
            None,
        ),
        ("l2arc_feed_secs", Legacy::Quad(&l2arc_feed_secs), None),
        ("l2arc_feed_min_ms", Legacy::Quad(&l2arc_feed_min_ms), None),
        ("l2arc_noprefetch", Legacy::Int(&l2arc_noprefetch), None),
        ("l2arc_feed_again", Legacy::Int(&l2arc_feed_again), None),
        ("l2arc_norw", Legacy::Int(&l2arc_norw), None),
        (
            "abd_scatter_enabled",
            Legacy::Int(&zfs_abd_scatter_enabled),
            None,
        ),
        (
            "debugflags",
            Legacy::Uint(&zfs_flags),
            Some(param_set_debugflags),
        ),
    ]
}

/// Makes the legacy names.
pub(super) fn legacy(t: &mut Tree, zfs: NodeId) {
    for (name, variable, set) in names() {
        let _ = t.add_writable(
            zfs,
            Number::Auto,
            name,
            "Legacy or FreeBSD-only name",
            0,
            variable.value(),
            Arc::new(move |bytes: &[u8]| guarded(|| variable.write(bytes, set))),
        );
    }
}

/// Sets what the kernel environment sets by a legacy name (`CTLFLAG_RWTUN`).
pub(super) fn tune(get: impl Fn(&str) -> Option<u64>) {
    for (name, variable, set) in names() {
        let Some(value) = get(name) else { continue };
        let bytes = value.to_ne_bytes();
        // These targets are little-endian: a narrower variable takes the low bytes.
        if variable.write(&bytes, set).is_err() {
            super::refused(name);
        }
    }
}
