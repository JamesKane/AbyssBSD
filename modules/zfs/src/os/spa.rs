// SPDX-License-Identifier: BSD-2-Clause
//! What the system adds to a pool's life, which is the name its history is recorded under, and
//! what the pool's code asks about the threads it runs on.
//!
//! Behavior reference: sys/contrib/openzfs/module/os/freebsd/zfs/spa_os.c.

use core::ffi::{c_char, c_int, c_void};

/// The zone `zpool history -l` shows each command to have been run in.
#[unsafe(no_mangle)]
extern "C" fn spa_history_zone() -> *const c_char {
    c"freebsd".as_ptr()
}

#[unsafe(no_mangle)]
extern "C" fn spa_import_os(_spa: *mut c_void) {}

#[unsafe(no_mangle)]
extern "C" fn spa_export_os(_spa: *mut c_void) {}

#[unsafe(no_mangle)]
extern "C" fn spa_activate_os(_spa: *mut c_void) {}

#[unsafe(no_mangle)]
extern "C" fn spa_deactivate_os(_spa: *mut c_void) {}

/// Whether a disk's reserved boot area holds FreeBSD's boot code, which a new raidz member
/// would overwrite. Disks come with the disk vdev (ZFS.md §8 step 7), and a file has no boot
/// area, so none does.
#[unsafe(no_mangle)]
extern "C" fn vdev_check_boot_reserve(_spa: *mut c_void, _vdev: *mut c_void) -> c_int {
    0
}

// The kernel defines these with these signatures (kernel/src/exports.rs).
unsafe extern "Rust" {
    safe fn abyss_is_page_daemon() -> bool;
    safe fn abyss_getpid() -> i32;
}

// SAFETY: the porting layer's own, with this signature.
unsafe extern "C" {
    safe fn spl_curproc() -> *const c_void;
}

/// Whether the calling thread is the one that frees memory when it runs short, which must not
/// wait for memory the cache would free.
#[unsafe(no_mangle)]
extern "C" fn current_is_reclaim_thread() -> c_int {
    c_int::from(abyss_is_page_daemon())
}

/// Whether `proc` is the caller's process, for the progress of its own send. The porting layer
/// has one `proc_t` for every process (`curproc` is `p0`), so every caller naming the same
/// descriptor number is taken for the sender.
#[unsafe(no_mangle)]
extern "C" fn zfs_proc_is_caller(proc: *const c_void) -> c_int {
    c_int::from(proc == spl_curproc())
}

#[unsafe(no_mangle)]
extern "C" fn spl_getpid() -> i32 {
    abyss_getpid()
}
