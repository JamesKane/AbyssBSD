// SPDX-License-Identifier: BSD-2-Clause
//! What the cache asks of the system about memory, and what it does when memory is short.
//!
//! Its default ceiling is half of memory, not FreeBSD's memory less 1 GiB, until it is shown
//! to give memory back under pressure (ADR-0038 decision 6).
//!
//! Behavior reference: OpenZFS's module/os/freebsd/zfs/arc_os.c.

use core::ffi::{c_int, c_void};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use sched::Sleepable;

const PAGE: u64 = 4096;

// SAFETY: the kernel defines these with these signatures (kernel/src/exports.rs), and both
// are of one build. They read counters or keep a table of its own, sound at any time, so are
// declared safe. A hook registered is code of this module, which deregisters it before the
// module can go.
unsafe extern "Rust" {
    safe fn abyss_page_counts() -> (u64, u64);
    safe fn abyss_free_target() -> u64;
    safe fn abyss_lowmem_register(hook: fn(&Sleepable, usize), arg: usize) -> Option<usize>;
    safe fn abyss_lowmem_deregister(slot: usize);
}

// SAFETY: modules/zfs/c/os_layer.c and arc.c define these with these signatures.
unsafe extern "C" {
    fn zfs_abyss_arc_short() -> i64;
    fn arc_reduce_target_size(to_free: u64) -> u64;
    fn arc_wait_for_eviction(amount: u64, lax: c_int, use_reserve: c_int);
}

/// The hook's slot, plus one.
static HOOK: AtomicUsize = AtomicUsize::new(0);

/// Whether the cache is up. Its hook is registered in the middle of its start (`arc_init`),
/// before what the hook reads is made, and the daemon may run it at any time.
static READY: AtomicBool = AtomicBool::new(false);

pub(crate) fn set_ready(ready: bool) {
    READY.store(ready, Ordering::Release);
}

/// Runs on the page daemon when memory is short: has the cache give some up, and waits there
/// for it, as `arc_lowmem` does on FreeBSD's page daemon.
///
/// It must not wait for memory: the daemon cannot wait for itself (ZFS.md §8).
fn low_memory(_: &Sleepable, _: usize) {
    if !READY.load(Ordering::Acquire) {
        return;
    }
    // SAFETY: the cache is up, and stays up while the hook runs: `arc_fini` first
    // deregisters it, which waits for the daemon to leave. These may be called from a thread
    // that may sleep.
    unsafe {
        let shrinkable = zfs_abyss_arc_short();
        let free = arc_available_memory();
        let to_free = shrinkable.saturating_sub(free.min(0)).max(0);
        let to_free = arc_reduce_target_size(to_free.unsigned_abs());
        arc_wait_for_eviction(to_free, 0, 0);
    }
}

#[unsafe(no_mangle)]
extern "C" fn arc_lowmem_init() {
    if let Some(slot) = abyss_lowmem_register(low_memory, 0) {
        HOOK.store(slot + 1, Ordering::Release);
    } else {
        sched::lock::report(format_args!("zfs: no room for the low-memory hook"));
    }
}

#[unsafe(no_mangle)]
extern "C" fn arc_lowmem_fini() {
    if let Some(slot) = HOOK.swap(0, Ordering::AcqRel).checked_sub(1) {
        abyss_lowmem_deregister(slot);
    }
}

/// The bytes above the page daemon's target, negative when it wants pages.
#[unsafe(no_mangle)]
extern "C" fn arc_available_memory() -> i64 {
    let free = abyss_page_counts().0;
    let spare = i128::from(free) - i128::from(abyss_free_target());
    i64::try_from(spare * i128::from(PAGE)).unwrap_or(i64::MAX)
}

#[unsafe(no_mangle)]
extern "C" fn arc_default_max(least: u64, all: u64) -> u64 {
    (all / 2).max(least)
}

#[unsafe(no_mangle)]
extern "C" fn arc_all_memory() -> u64 {
    abyss_page_counts().1 * PAGE
}

#[unsafe(no_mangle)]
extern "C" fn arc_free_memory() -> u64 {
    abyss_page_counts().0 * PAGE
}

/// FreeBSD throttles no write here.
#[unsafe(no_mangle)]
extern "C" fn arc_memory_throttle(_pool: *const c_void, _reserve: u64, _txg: u64) -> c_int {
    0
}

/// No memory is added or taken from a running machine.
#[unsafe(no_mangle)]
extern "C" fn arc_register_hotplug() {}

#[unsafe(no_mangle)]
extern "C" fn arc_unregister_hotplug() {}
