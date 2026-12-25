// SPDX-License-Identifier: BSD-2-Clause
//! What loading and unloading `zfs.ko` does (docs/storage/zfs.md §5.4), in the order of FreeBSD's
//! `zfs_modevent`.
//!
//! Behavior reference: OpenZFS's module/os/freebsd/zfs/kmod_core.c.

use core::ffi::c_int;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use abi::errno::Errno;
use sched::Sleepable;

// SAFETY: modules/zfs/c/va_check.c defines it, with this signature, and it takes nothing and
// touches only its own locals. It is sound to call if a `VaList` of Rust's is C's `va_list`,
// which both targets' definitions say and the call confirms: were they to differ, it could
// fault rather than answer.
unsafe extern "C" {
    safe fn zfs_abyss_va_check() -> c_int;
}

// SAFETY: OpenZFS's C and modules/zfs/c/os_layer.c define these with these signatures. The
// `spl_module_` ones are what `module_init` and `module_exit` make (force.h). The check
// touches only its own locals, and the word C writes is read as an atomic of its size, so
// both are declared safe.
unsafe extern "C" {
    safe fn zfs_abyss_sha2_check() -> c_int;
    safe static zio_injection_enabled: AtomicU32;
    fn spl_module_init_zcommon_init();
    fn spl_module_init_zstd_init();
    fn spl_module_fini_zstd_fini();
    fn spl_module_fini_zcommon_fini();
    fn zfs_kmod_init() -> c_int;
    fn zfs_kmod_fini();
    fn zfs_abyss_vdev_expand_start();
    fn zfs_abyss_vdev_expand_stop();
    fn zfs_abyss_vdev_expand_fini();
}

// SAFETY: the kernel defines it with this signature (kernel/src/exports.rs), and both are of
// one build.
unsafe extern "Rust" {
    safe fn abyss_console_write(text: &[u8]);
}

/// Whether ZFS itself is up: an unload also follows a load that failed.
static RUNNING: AtomicBool = AtomicBool::new(false);

pub(crate) fn load(s: &Sleepable) -> Result<(), Errno> {
    // C hands `va_list`s to the porting layer, whose layout differs between the architectures
    // and which no host test crosses, and checksums with the block functions here: every load
    // checks both.
    if zfs_abyss_va_check() != 0 || zfs_abyss_sha2_check() != 0 {
        return Err(Errno::ENOEXEC);
    }
    zfs_spl::start(s)?;
    crate::os::tune();
    // SAFETY: the porting layer is up, and each runs once, in FreeBSD's order.
    let error = unsafe {
        zfs_abyss_vdev_expand_start();
        spl_module_init_zcommon_init();
        spl_module_init_zstd_init();
        zfs_kmod_init()
    };
    if error != 0 {
        // `zfs_kmod_init` took down what it had made; these remain.
        // SAFETY: as their starts.
        unsafe {
            zfs_abyss_vdev_expand_stop();
            zfs_abyss_vdev_expand_fini();
            spl_module_fini_zstd_fini();
            spl_module_fini_zcommon_fini();
        }
        sched::lock::report(format_args!("zfs: initialization failed, error {error}"));
        return Err(Errno::ENXIO);
    }
    crate::os::set_ready(true);
    crate::os::publish(s);
    if let Err(e) = crate::zpl::register() {
        sched::lock::report(format_args!(
            "zfs: the file system type was not registered: {e:?}"
        ));
    }
    RUNNING.store(true, Ordering::Release);
    abyss_console_write(b"ZFS storage pool version: features support (5000)\n");
    Ok(())
}

pub(crate) fn unload(s: &Sleepable) -> Result<(), Errno> {
    if RUNNING.load(Ordering::Acquire) {
        if crate::os::busy() || zio_injection_enabled.load(Ordering::Relaxed) != 0 {
            return Err(Errno::EBUSY);
        }
        // A mount made between the check and here would find no type: `nmount` holds the
        // type's table while it mounts, and `unregister` refuses a type with mounts.
        if crate::zpl::unregister() == Err(Errno::EBUSY) {
            return Err(Errno::EBUSY);
        }
        RUNNING.store(false, Ordering::Release);
        crate::os::set_ready(false);
        crate::os::retire(s);
        // SAFETY: up, with nothing using it, and taken down once. Growth is stopped first:
        // its task uses what `zfs_kmod_fini` takes down.
        unsafe {
            zfs_abyss_vdev_expand_stop();
            zfs_kmod_fini();
            zfs_abyss_vdev_expand_fini();
            spl_module_fini_zstd_fini();
            spl_module_fini_zcommon_fini();
        }
    }
    let left = zfs_spl::stop(s);
    if left == zfs_spl::Ledger::default() {
        return Ok(());
    }
    // Something of the C's is still out: the module stays mapped, and says what.
    zfs_spl::report(&left);
    Err(Errno::EBUSY)
}
