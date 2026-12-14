// SPDX-License-Identifier: BSD-2-Clause
//! The starting and stopping of the parts that have little to do yet.
//!
//! Behavior reference: OpenZFS's module/os/freebsd/zfs/zfs_vfsops.c (`zfs_init`),
//! zvol_os.c (`zvol_init`), kmod_core.c (`zfsdev_attach`), zfs_ioctl_os.c and zfs_debug.c.

use core::ffi::c_int;

// SAFETY: modules/zfs/c/os_layer.c and zvol.c define these with these signatures.
unsafe extern "C" {
    fn zfs_abyss_register_zfs_type();
    fn zvol_init_impl() -> c_int;
    fn zvol_fini_impl();
}

// SAFETY: the kernel defines it with this signature (kernel/src/exports.rs), and both are of
// one build.
unsafe extern "Rust" {
    safe fn abyss_console_write(text: &[u8]);
}

/// Whether something of ZFS's is in use, which refuses an unload: a mounted file system
/// (`zfs_busy`) or a volume's device node (`zvol_busy`). There are neither until step 6.
pub(crate) fn busy() -> bool {
    false
}

/// The file system's own start: its znodes and mounts come with file system creation (ZFS.md
/// §8 step 6).
#[unsafe(no_mangle)]
extern "C" fn zfs_init() {
    abyss_console_write(b"ZFS filesystem version: 5\n");
    // SAFETY: called once, from `zfs_kmod_init`, with the object layer up.
    unsafe { zfs_abyss_register_zfs_type() };
}

#[unsafe(no_mangle)]
extern "C" fn zfs_fini() {}

#[unsafe(no_mangle)]
extern "C" fn zvol_init() -> c_int {
    // SAFETY: called once, from `zfs_kmod_init`.
    unsafe { zvol_init_impl() }
}

#[unsafe(no_mangle)]
extern "C" fn zvol_fini() {
    // SAFETY: called once, after `zvol_init`.
    unsafe { zvol_fini_impl() };
}

/// `/dev/zfs`, which step 5 makes.
#[unsafe(no_mangle)]
extern "C" fn zfsdev_attach() -> c_int {
    0
}

#[unsafe(no_mangle)]
extern "C" fn zfsdev_detach() {}

/// The control requests of the system's own (jails, `nextboot`): none is registered, so each
/// is refused as unknown.
#[unsafe(no_mangle)]
extern "C" fn zfs_ioctl_init_os() {}

/// The message ring, `kstat.zfs.misc.dbgmsg`, comes with the sysctls (step 5).
#[unsafe(no_mangle)]
extern "C" fn zfs_dbgmsg_init() {}

#[unsafe(no_mangle)]
extern "C" fn zfs_dbgmsg_fini() {}

/// The processor features statistic: nothing to tell while no vector code is used.
#[unsafe(no_mangle)]
extern "C" fn simd_stat_init() {}

#[unsafe(no_mangle)]
extern "C" fn simd_stat_fini() {}
