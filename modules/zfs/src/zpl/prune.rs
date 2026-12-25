// SPDX-License-Identifier: BSD-2-Clause
//! The cache's call for vnodes back (docs/storage/zfs.md §8.1): `zfs_prune_task`, registered with
//! `arc_add_prune_callback` at `zfs_init` as FreeBSD's is, recycles idle vnodes of ZFS's
//! mounts so their znodes let go of the metadata the cache holds for them.
//!
//! FreeBSD's `vnlru_free_vfsops` takes the longest unused of all ZFS's vnodes; here each mount
//! gives up its longest unused (`Mount::prune`) in proportion to how many it has, as the
//! kernel's own reclaimer shares its work out.
//!
//! Behavior reference: sys/contrib/openzfs/module/os/freebsd/zfs/zfs_vfsops.c
//! (`zfs_prune_task`, `zfs_init`, `zfs_fini`).

use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::ffi::c_void;
use core::sync::atomic::{AtomicPtr, Ordering};

use sched::Sleepable;
use sched::lock::{LockClass, Mutex};
use vfs::Mount;

/// ZFS's mounts, as weak references: one goes when it is unmounted.
static MOUNTS: sync::PreemptLock<Vec<Weak<Mount>>> = sync::PreemptLock::new(Vec::new());

/// FreeBSD's `zfs_vnlru_lock`: one prune at a time.
/// Below the vnodes' level (340), whose locks a reclaim takes under it.
static PRUNING_LOCK: LockClass = LockClass::new("zfs vnlru lock", 335);
static PRUNING: Mutex<()> = Mutex::new(&PRUNING_LOCK, ());

/// The registration (`zfs_prune`).
static HANDLE: AtomicPtr<c_void> = AtomicPtr::new(core::ptr::null_mut());

// SAFETY: arc.c defines these with these signatures.
unsafe extern "C" {
    fn arc_add_prune_callback(
        func: unsafe extern "C" fn(u64, *mut c_void),
        private: *mut c_void,
    ) -> *mut c_void;
    fn arc_remove_prune_callback(p: *mut c_void);
}

/// A mount of ZFS's, which pruning may now take vnodes from.
pub(crate) fn add(m: &Arc<Mount>) {
    let mut mounts = MOUNTS.lock();
    mounts.retain(|w| w.strong_count() != 0);
    mounts.push(Arc::downgrade(m));
}

/// `zfsvfs_update_fromname`: the mounts of the dataset `old` and of those below it (and its
/// snapshots) are now of `new`'s.
pub(crate) fn renamed(old: &[u8], new: &[u8]) {
    let mounts: Vec<Arc<Mount>> = MOUNTS.lock().iter().filter_map(Weak::upgrade).collect();
    for m in mounts {
        let from = m.from_name();
        let renamed = if from == old {
            Some(new.to_vec())
        } else if from.starts_with(old) && matches!(from.get(old.len()), Some(b'/' | b'@')) {
            let mut n = new.to_vec();
            n.extend_from_slice(&from[old.len()..]);
            Some(n)
        } else {
            None
        };
        if let Some(n) = renamed {
            // As `strlcpy` into `f_mntfromname`.
            m.set_from_name(n[..n.len().min(abi::mount::MNAMELEN - 1)].to_vec());
        }
    }
}

/// `zfs_prune_task`: up to `nr_to_scan` idle vnodes of ZFS's recycled.
unsafe extern "C" fn zfs_prune_task(nr_to_scan: u64, _private: *mut c_void) {
    let want = usize::try_from(nr_to_scan.min(i32::MAX as u64)).unwrap_or(usize::MAX);
    // SAFETY: the cache's prune task queue calls this, on a thread that may sleep.
    let s = unsafe { Sleepable::assume() };
    let _one = PRUNING.lock(&s);
    let mounts: Vec<Arc<Mount>> = MOUNTS.lock().iter().filter_map(Weak::upgrade).collect();
    let total: usize = mounts.iter().map(|m| m.vnodes()).sum();
    if total == 0 {
        return;
    }
    let want = want.min(total);
    for m in &mounts {
        m.prune(&s, (want * m.vnodes()).div_ceil(total));
    }
}

/// `zfs_init`'s registration.
pub(crate) fn start() {
    // SAFETY: called once, from `zfs_init`, with the cache up; the function lives as long as
    // the module, and `stop` takes it away before the module goes.
    let p = unsafe { arc_add_prune_callback(zfs_prune_task, core::ptr::null_mut()) };
    HANDLE.store(p, Ordering::Release);
}

/// `zfs_fini`'s: waits for a prune under way.
pub(crate) fn stop() {
    let p = HANDLE.swap(core::ptr::null_mut(), Ordering::AcqRel);
    if !p.is_null() {
        // SAFETY: `p` is `start`'s registration, taken away once.
        unsafe { arc_remove_prune_callback(p) };
    }
}
