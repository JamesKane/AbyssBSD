// SPDX-License-Identifier: BSD-2-Clause
//! What the cache asks of the system about memory, and what it does when memory is short.
//!
//! Its default ceiling is half of memory, not FreeBSD's memory less 1 GiB, until it is shown
//! to give memory back under pressure (docs/storage/zfs.md §4.3).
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
    fn zfs_abyss_arc_over(size: *mut u64) -> c_int;
}

/// The hook's slot, plus one.
static HOOK: AtomicUsize = AtomicUsize::new(0);

/// Whether the cache is up. Its hook is registered in the middle of its start (`arc_init`),
/// before what the hook reads is made, and the daemon may run it at any time.
static READY: AtomicBool = AtomicBool::new(false);

pub(crate) fn set_ready(ready: bool) {
    READY.store(ready, Ordering::Release);
}

/// How often the hook looks at what has been evicted.
const LOOK_NS: u64 = 2_000_000;
/// How long it waits for an eviction that gets nowhere, and for any.
const STALLED_NS: u64 = 100_000_000;
const LONGEST_NS: u64 = 1_000_000_000;

/// Runs on the page daemon when memory is short: has the cache give some up, and waits there
/// for it, as `arc_lowmem` does on FreeBSD's page daemon (`arc_wait_for_eviction`).
///
/// FreeBSD's waits without end for the eviction thread, which in places allocates and may then
/// wait for the daemon. Here the wait ends when nothing more goes, so the daemon comes to free
/// pages by its other means and neither waits for the other for good (docs/storage/zfs.md §8.5). The
/// daemon itself must not wait for memory here either (docs/storage/zfs.md §14).
fn low_memory(s: &Sleepable, _: usize) {
    // The buffers kept for reuse go first (`uma_reclaim`).
    zfs_spl::release_retained();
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
        // It wakes the eviction thread if the cache is over its new target.
        let to_free = arc_reduce_target_size(to_free.unsigned_abs());
        let (mut before, mut waited, mut stalled) = (0, 0, 0);
        if zfs_abyss_arc_over(&raw mut before) == 0 {
            return;
        }
        let mut least = before;
        while waited < LONGEST_NS && stalled < STALLED_NS && before - least < to_free {
            pause(s, LOOK_NS);
            waited += LOOK_NS;
            stalled += LOOK_NS;
            let mut size = 0;
            if zfs_abyss_arc_over(&raw mut size) == 0 {
                return;
            }
            if size < least {
                (least, stalled) = (size, 0);
            }
        }
    }
}

/// Sleeps at least `ns` nanoseconds.
fn pause(s: &Sleepable, ns: u64) {
    let queue = sched::WaitQueue::new();
    sched::wait_for(s, &queue, &mut || false, Some(ns), false);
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
    // FreeBSD's `arc_default_max`: all but 1 GiB of memory (the least when there is less than
    // that), and at least five eighths of it.
    let size = if all >= 1 << 30 {
        all - (1 << 30)
    } else {
        least
    };
    (all / 8 * 5).max(size)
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
