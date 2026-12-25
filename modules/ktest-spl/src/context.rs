// SPDX-License-Identifier: BSD-2-Clause
//! Running the C test.

use core::ffi::c_int;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use abi::errno::Errno;
use sched::Sleepable;

// SAFETY: modules/ktest-spl/c/spltest.c defines these with these signatures. Their contract is
// that the porting layer has started, the first once and then the second once.
unsafe extern "C" {
    fn spltest_run() -> c_int;
    fn spltest_unload() -> c_int;
}

/// Whether the test ran through: an unload also follows a load that failed.
static PASSED: AtomicBool = AtomicBool::new(false);

// SAFETY: the kernel defines these with these signatures (kernel/src/exports.rs), and both
// are of one build. A hook registered is code of this module, which deregisters it before the
// load returns.
unsafe extern "Rust" {
    safe fn abyss_lowmem_register(hook: fn(&Sleepable, usize), arg: usize) -> Option<usize>;
    safe fn abyss_lowmem_deregister(slot: usize);
    safe fn abyss_lowmem_poke();
}

/// What the low-memory hook was last given, once the page daemon has run it.
static HOOKED: AtomicUsize = AtomicUsize::new(0);

fn hook(_: &Sleepable, arg: usize) {
    HOOKED.store(arg, Ordering::Release);
}

/// The page daemon runs a cache's hook when asked (docs/storage/zfs.md §4.3).
fn low_memory(s: &Sleepable) -> Result<(), Errno> {
    let slot = abyss_lowmem_register(hook, 0x2f5).ok_or(Errno::EAGAIN)?;
    abyss_lowmem_poke();
    let queue = sched::WaitQueue::new();
    for _ in 0..1000 {
        if HOOKED.load(Ordering::Acquire) != 0 {
            break;
        }
        sched::wait_for(s, &queue, &mut || false, Some(1_000_000), false);
    }
    abyss_lowmem_deregister(slot);
    if HOOKED.load(Ordering::Acquire) == 0x2f5 {
        Ok(())
    } else {
        sched::lock::report(format_args!("ktest_spl: the low-memory hook did not run"));
        Err(Errno::EDOOFUS)
    }
}

fn outcome(line: c_int) -> Result<(), Errno> {
    if line == 0 {
        return Ok(());
    }
    sched::lock::report(format_args!("spltest.c:{line}: failed"));
    Err(Errno::EDOOFUS)
}

pub(crate) fn load(s: &Sleepable) -> Result<(), Errno> {
    zfs_spl::start(s)?;
    low_memory(s)?;
    // SAFETY: the layer has started, and the module loads once.
    outcome(unsafe { spltest_run() })?;
    PASSED.store(true, Ordering::Relaxed);
    Ok(())
}

pub(crate) fn unload(s: &Sleepable) -> Result<(), Errno> {
    // After a failed run the test's own things are in no known state: they are left, and
    // only the layer's hold on the kernel is taken back. A thread of the test's still
    // running keeps the module mapped.
    if PASSED.swap(false, Ordering::Relaxed) {
        // SAFETY: the run passed, and this is the one call after it: a second `kldunload`,
        // after a refused one, finds the flag down.
        outcome(unsafe { spltest_unload() })?;
    }
    let left = zfs_spl::stop(s);
    if left == zfs_spl::Ledger::default() {
        return Ok(());
    }
    zfs_spl::report(&left);
    Err(Errno::EBUSY)
}
