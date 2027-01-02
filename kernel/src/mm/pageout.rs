// SPDX-License-Identifier: BSD-2-Clause
//! The page daemon (`vm_pageout`): keeps enough pages free that
//! allocations rarely have to reclaim for themselves.
//!
//! It sleeps until an allocation of object pages finds fewer than
//! `vmd_pageout_wakeup_thresh` pages free and wakes it
//! ([`wakeup`], `pagedaemon_wakeup`), or for a tenth of a second
//! (`VM_INACT_SCAN_RATE`), then frees clean file pages nothing maps until
//! `v_free_target` pages are free. With no swap and no inactive queue,
//! what it frees is what FreeBSD's inactive scan frees first: clean pages
//! of files, oldest objects first. Dirty pages are written back by the
//! syncer and the writers' own dirty limit (`vfs::pagecache`), and, short
//! of memory, by the daemon, which starts their writes but waits for none.
//! Those whose writing waits are the laundry thread's ([`laundry`],
//! `vm_pageout_laundry_worker`).
//!
//! Short of its target, it trims the heap's caches every ten seconds
//! (`vm_pageout_lowmem`'s `lowmem_period`), and drains them past
//! `v_free_severe`.
//!
//! Behavior reference: sys/vm/vm_pageout.c (`vm_pageout_worker`,
//! `pagedaemon_wakeup`, `vm_pageout_lowmem`).

use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use sched::Sleepable;

use vm::pageout::AllocClass;

use super::{free_count, thresholds};

/// The daemon is running or has been woken (`vmd_pageout_wanted`): wakers
/// that find it set do not wake it again.
static WANTED: AtomicBool = AtomicBool::new(false);
/// Where the daemon sleeps.
static QUEUE: sched::WaitQueue = sched::WaitQueue::new();

/// `v_pdwakeups`: times the daemon was woken (not timed out).
pub(crate) static PDWAKEUPS: AtomicU64 = AtomicU64::new(0);
/// `v_pdpages`: pages the daemon looked at.
pub(crate) static PDPAGES: AtomicU64 = AtomicU64::new(0);
/// `v_dfree`: pages the daemon freed.
pub(crate) static DFREE: AtomicU64 = AtomicU64::new(0);
/// `v_pdshortfalls`: passes that ended short of the target.
pub(crate) static PDSHORTFALLS: AtomicU64 = AtomicU64::new(0);

/// How long the daemon sleeps between looks (`hz / VM_INACT_SCAN_RATE`).
const SCAN_PERIOD_NS: u64 = 100_000_000;
/// The pause after a pass that aged pages and did not free enough.
const AGE_PAUSE_NS: u64 = 2_000_000;
/// How often it trims the heap's caches while short
/// (`vm.lowmem_period`).
const LOWMEM_PERIOD_NS: u64 = 10_000_000_000;

/// Whether free pages are low enough to want the daemon
/// (`vm_paging_needed`).
pub(crate) fn needed() -> bool {
    thresholds().paging_needed(free_count())
}

/// Whether taking `pages` more would leave the daemon wanted.
pub(crate) fn needed_after(pages: u64) -> bool {
    thresholds().paging_needed(free_count().saturating_sub(pages))
}

/// Free memory is below `v_free_min` (`vm_paging_min`).
pub(crate) fn tight() -> bool {
    thresholds().below_min(free_count())
}

/// `v_free_target`, the pages the daemon frees up to.
pub(crate) fn free_target() -> u64 {
    thresholds().free_target
}

/// A module's cache, given back memory when it is short (FreeBSD's `vm_lowmem` event): the
/// function and its argument.
type LowMemory = (fn(&Sleepable, usize), usize);
/// The most caches that may be registered.
const LOWMEM_HOOKS: usize = 4;
static HOOKS: sync::SpinLock<[Option<LowMemory>; LOWMEM_HOOKS]> =
    sync::SpinLock::new([None; LOWMEM_HOOKS]);
/// Whether the daemon is inside the hooks.
static IN_HOOKS: AtomicBool = AtomicBool::new(false);
/// The hooks were asked for, short of memory or not ([`poke`]).
static POKED: AtomicBool = AtomicBool::new(false);

/// Has `hook(arg)` run on the page daemon when memory is short, at most every
/// `vm.lowmem_period`. It may block, and what it frees counts as the daemon's progress.
pub(crate) fn register(hook: fn(&Sleepable, usize), arg: usize) -> Option<usize> {
    let mut hooks = HOOKS.lock();
    let free = hooks.iter().position(Option::is_none)?;
    hooks[free] = Some((hook, arg));
    Some(free)
}

/// Removes a hook and waits until the daemon is not inside it.
pub(crate) fn deregister(slot: usize) {
    if let Some(hook) = HOOKS.lock().get_mut(slot) {
        *hook = None;
    }
    while IN_HOOKS.load(Ordering::Acquire) {
        sched::yield_now();
    }
}

/// Has the daemon run the hooks now (FreeBSD's `debug.vm_lowmem`).
pub(crate) fn poke() {
    POKED.store(true, Ordering::SeqCst);
    WANTED.store(true, Ordering::SeqCst);
    QUEUE.wake_one();
}

/// Runs the hooks and gives what they freed back to the page allocator. Returns the pages
/// that became free.
fn low_memory(s: &Sleepable) -> u64 {
    let hooks = {
        let hooks = HOOKS.lock();
        // Set before the lock goes, so a removal waits for what was copied.
        IN_HOOKS.store(true, Ordering::Release);
        *hooks
    };
    let before = free_count();
    let mut ran = false;
    for (hook, arg) in hooks.into_iter().flatten() {
        hook(s, arg);
        ran = true;
    }
    IN_HOOKS.store(false, Ordering::Release);
    if ran {
        super::heap_reclaim();
        super::drain_page_cache();
    }
    free_count().saturating_sub(before)
}

/// Wakes the daemon unless it is already running or woken
/// (`pagedaemon_wakeup`). From thread context, outside the scheduler.
pub(crate) fn wakeup() {
    if !WANTED.swap(true, Ordering::SeqCst) {
        QUEUE.wake_one();
    }
}

/// The daemon's thread, which never waits for itself.
static DAEMON: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// Whether the calling thread is the daemon (`curproc == pageproc`).
pub(crate) fn is_daemon() -> bool {
    // Not through `sched::current`: a CPU being started allocates before it has a thread.
    let me = hal::current_thread() as usize;
    me != 0 && me == DAEMON.load(Ordering::Relaxed)
}

/// How deep into the free pages the calling thread may go for want of others: the daemon
/// deepest, as what it needs a page for frees more. The laundry thread, though in FreeBSD's
/// `pageproc` too, goes no deeper than the rest of the kernel: writing a page through ZFS may
/// take any number, and would leave the daemon none.
pub(super) fn kernel_class() -> AllocClass {
    if hal::interrupt::active() {
        AllocClass::Interrupt
    } else if is_daemon() {
        AllocClass::Pageout
    } else {
        AllocClass::System
    }
}

/// Whether the calling thread is the laundry thread.
fn is_laundry() -> bool {
    let me = hal::current_thread() as usize;
    me != 0 && me == LAUNDRY_THREAD.load(Ordering::Relaxed)
}

/// Whether the calling thread is the daemon or the laundry thread, whose need of a page comes
/// before a program's.
pub(super) fn is_pageout() -> bool {
    is_daemon() || is_laundry()
}

/// The daemon exists, so waiting for it can end.
static STARTED: AtomicBool = AtomicBool::new(false);

/// Whether this context may wait for the page daemon: a thread, not a
/// pageout one, with interrupts and preemption enabled.
pub(super) fn may_wait() -> bool {
    if !STARTED.load(Ordering::Acquire)
        || hal::current_thread().is_null()
        || sched::preemption_disabled()
        || sched::current().no_wait()
        // The daemon cannot wait for itself.
        || is_daemon()
    {
        return false;
    }
    let saved = hal::irq::disable();
    let enabled = hal::irq::were_enabled(&saved);
    hal::irq::restore(saved);
    enabled
}

/// How deep into the free pages the heap may go here. At first only as deep as a thread that can
/// wait, though the heap asks with its locks held and cannot tell whether its caller could: a
/// request that finds nothing comes back with `no_wait` set (`PageSource::at_last`), and goes
/// deeper then, and what does not come back (a magazine, a block tried for speed) is not needed.
pub(super) fn heap_class() -> AllocClass {
    if hal::interrupt::active()
        || !STARTED.load(Ordering::Acquire)
        || hal::current_thread().is_null()
        || sched::current().no_wait()
        || is_pageout()
    {
        kernel_class()
    } else {
        AllocClass::Waiting
    }
}

/// Waits for the page daemon for a heap allocation that found no block
/// (FreeBSD's `M_WAITOK` in `vm_wait`), if this context may sleep: in a
/// thread, with interrupts and preemption enabled. A few passes, then it
/// gives up, since the caller may hold a lock the daemon needs (a map's).
/// Returns whether a pass freed anything.
pub(crate) fn wait_for_heap() -> bool {
    if !may_wait() {
        return false;
    }
    // SAFETY: a thread with interrupts and preemption enabled may sleep.
    let s = unsafe { Sleepable::assume() };
    // A block of pages in a row is what the heap wants, and pages free but
    // scattered do not make one: only a pass that frees pages is progress.
    for _ in 0..3 {
        if pass(&s) {
            return true;
        }
    }
    false
}

/// How deep a mapped block's pages may go. Asked with none of the heap's locks held, so a caller
/// that cannot wait goes deep at once: a part mapped and given up would not be free again in time
/// for its next attempt.
pub(super) fn mapping_class() -> AllocClass {
    if may_wait() {
        heap_class()
    } else {
        kernel_class()
    }
}

/// Whether an allocation that has waited since `since` may go on reclaiming for itself and keeping
/// a large block's pieces: for [`longest_wait`] in all, as the caller may hold what everyone waits
/// for. `since` is 0 at first, and set here.
pub(super) fn may_wait_since(since: &mut u64) -> bool {
    let now = crate::time::now_ns().max(1);
    if *since == 0 {
        *since = now;
    }
    now.saturating_sub(*since) < longest_wait()
}

/// A heap allocation of `bytes` found nothing even in the pages kept for want of others: pauses,
/// if this context may sleep, for pages on their way to the disk to arrive, or a process to be
/// killed, and says to ask again. For as long as it takes, as `malloc(M_WAITOK)` does
/// (`keg_fetch_slab` and `kmem_back_domain` go round `vm_wait_domain` until a page comes): the
/// daemon waits for no lock the caller could hold, and kills a process every
/// [`VICTIM_WAIT_NS`] while nothing else frees memory. A wait longer than [`longest_wait`] is
/// said on the console, since then something holds memory that no pass and no kill gives back.
pub(super) fn wait_longer(bytes: usize, since: &mut u64) -> bool {
    if !may_wait() {
        return false;
    }
    if !may_wait_since(since) {
        /// When a long wait was last reported, by anyone.
        static SAID: AtomicU64 = AtomicU64::new(0);
        let now = crate::time::now_ns();
        let last = SAID.load(Ordering::Relaxed);
        if (last == 0 || now.saturating_sub(last) >= longest_wait())
            && SAID
                .compare_exchange(last, now.max(1), Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
        {
            kprintln!(
                "vm: a kernel allocation of {} bytes has waited {} s for memory ({} pages free)",
                bytes,
                now.saturating_sub(*since) / 1_000_000_000,
                free_count()
            );
        }
    }
    // SAFETY: a thread with interrupts and preemption enabled may sleep.
    let s = unsafe { Sleepable::assume() };
    crate::time::sleep_ns(&s, WRITE_PAUSE_NS);
    true
}

/// The longest an allocation goes on reclaiming for itself, give or take a round of it (a large
/// block's pieces have as long again each time they are tried): twice what the daemon gives the
/// disk before it kills a process.
const LONGEST_WAIT_NS: u64 = 30_000_000_000;

/// [`LONGEST_WAIT_NS`], or what a test has put in its place.
fn longest_wait() -> u64 {
    #[cfg(feature = "ktest")]
    {
        let ns = TEST_LONGEST_WAIT_NS.load(Ordering::Relaxed);
        if ns != 0 {
            return ns;
        }
    }
    LONGEST_WAIT_NS
}

/// A shorter [`LONGEST_WAIT_NS`] for a test, while not 0.
#[cfg(feature = "ktest")]
pub(crate) static TEST_LONGEST_WAIT_NS: AtomicU64 = AtomicU64::new(0);

/// Starts the daemon.
pub(crate) fn start() {
    STARTED.store(true, Ordering::Release);
    if sched::Builder::new("pagedaemon")
        .priority(sched::Priority::KERNEL)
        .spawn(daemon)
        .is_err()
    {
        kprintln!("vm: no page daemon (out of memory)");
    }
    if sched::Builder::new("laundry")
        .priority(sched::Priority::KERNEL)
        .spawn(laundry)
        .is_err()
    {
        kprintln!("vm: no laundry thread (out of memory)");
    }
}

/// Dirty pages the daemon has asked the laundry thread to write back, and where that thread
/// waits to be asked.
static LAUNDRY_WANTED: AtomicU64 = AtomicU64::new(0);
static LAUNDRY: sched::WaitQueue = sched::WaitQueue::new();
/// Pages it has freed since the daemon's last pass: progress, as the daemon's own.
static LAUNDRY_FREED: AtomicU64 = AtomicU64::new(0);
/// The laundry thread ([`is_pageout`], and for a hang's NMI report).
static LAUNDRY_THREAD: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
/// The laundry could write nothing of what it last tried (a full quota, a failing disk).
static LAUNDRY_FAILED: AtomicBool = AtomicBool::new(false);
/// How long pages may be on their way out without enough of them going before the daemon calls
/// the machine out of memory: more than a transaction group takes to be synced
/// (`vfs.zfs.txg.timeout` is 5 s) on a slow disk.
const LAUNDRY_WAIT_NS: u64 = 15_000_000_000;
/// The same once the laundry has failed to write any.
const LAUNDRY_FAILED_NS: u64 = 2_000_000_000;

/// The laundry thread (`vm_pageout_laundry_worker`): writes back the dirty pages whose writing
/// waits, for a transaction group or the locks of the maps that may store to them, which the
/// daemon must not. It may itself wait for memory, since the daemon never waits for it.
fn laundry(s: &Sleepable) {
    LAUNDRY_THREAD.store(
        core::ptr::from_ref(&*sched::current()) as usize,
        Ordering::Relaxed,
    );
    loop {
        LAUNDRY.wait_until(s, || LAUNDRY_WANTED.load(Ordering::SeqCst) != 0);
        let want = LAUNDRY_WANTED.swap(0, Ordering::SeqCst);
        let mut wrote = false;
        let want = usize::try_from(want).unwrap_or(usize::MAX);
        let left = vm::object::launder_waiting(s, want, &mut |n, freed| {
            wrote = true;
            LAUNDRY_FAILED.store(false, Ordering::Relaxed);
            super::drain_page_cache();
            DFREE.fetch_add(freed as u64, Ordering::Relaxed);
            LAUNDRY_FREED.fetch_add(freed as u64, Ordering::Relaxed);
            LAUNDERED.fetch_add(n as u64, Ordering::Relaxed);
            WORKED.fetch_add(n as u64, Ordering::Relaxed);
        });
        if !wrote {
            // Nothing can be written now (over a quota, say), or another has the pages to write.
            LAUNDRY_FAILED.store(left != 0, Ordering::Relaxed);
            crate::time::sleep_ns(s, SCAN_PERIOD_NS);
        }
    }
}

fn daemon(s: &Sleepable) {
    DAEMON.store(
        core::ptr::from_ref(&*sched::current()) as usize,
        Ordering::Relaxed,
    );
    let mut target_met = true;
    let mut aged_last = false;
    // The write buffer for swapping, made now, while memory is to be had:
    // the daemon is what makes it when it is not.
    let mut swap_buf = alloc::vec![0u8; SWAP_RUN * 4096];
    let mut stuck = 0;
    // When enough was last freed, and how much has been since.
    let mut washed_at: Option<u64> = None;
    let mut washed = 0;
    let mut last_lowmem: Option<u64> = None;
    loop {
        // Cleared before the limits are looked at, so a waker that
        // crosses them meanwhile sees it clear and wakes us.
        WANTED.store(false, Ordering::SeqCst);
        STAGE.store(1, Ordering::Relaxed);
        if needed() {
            // Short: look again soon, after a pause if the last pass
            // could not free enough; a short one if it only aged pages,
            // so that what it ages has time to be used again, and the
            // threads it keeps from the maps' locks run.
            if !target_met {
                crate::time::sleep_ns(s, SCAN_PERIOD_NS);
            } else if aged_last {
                crate::time::sleep_ns(s, AGE_PAUSE_NS);
            }
        } else if crate::time::wait_timeout(
            s,
            &QUEUE,
            || WANTED.load(Ordering::SeqCst),
            SCAN_PERIOD_NS,
        ) {
            PDWAKEUPS.fetch_add(1, Ordering::Relaxed);
        }
        WANTED.store(true, Ordering::SeqCst);
        STAGE.store(3, Ordering::Relaxed);
        if POKED.swap(false, Ordering::SeqCst) {
            low_memory(s);
        }
        let t = thresholds();
        if t.paging_needed(free_count()) {
            // Reservations' unused frames go back before any page is
            // looked for (`vm_reserv_reclaim_inactive`).
            let broke =
                vm::object::reserv::reclaim(&super::space::KernelPages, t.shortage(free_count()));
            if broke > 0 {
                DFREE.fetch_add(broke, Ordering::Relaxed);
                WORKED.fetch_add(broke, Ordering::Relaxed);
            }
            let short = t.shortage(free_count());
            if short > 0 {
                let back = super::combining::trim(short);
                DFREE.fetch_add(back, Ordering::Relaxed);
                WORKED.fetch_add(back, Ordering::Relaxed);
            }
        }
        let free = free_count();
        if !t.paging_needed(free) {
            target_met = true;
            washed_at = None;
            finish_pass();
            continue;
        }
        let shortage = t.shortage(free);
        let now = crate::time::now_ns();
        if last_lowmem.is_none_or(|l| now.saturating_sub(l) >= LOWMEM_PERIOD_NS) {
            last_lowmem = Some(now);
            super::heap_trim();
            let gained = low_memory(s);
            DFREE.fetch_add(gained, Ordering::Relaxed);
            WORKED.fetch_add(gained, Ordering::Relaxed);
        }
        let want = usize::try_from(shortage).unwrap_or(usize::MAX);
        let r = vm::object::reclaim_clean_counted(want);
        PDPAGES.fetch_add(r.scanned as u64, Ordering::Relaxed);
        DFREE.fetch_add(r.freed as u64, Ordering::Relaxed);
        let mut freed = r.freed;
        let mut aged = 0;
        // Pages to be had soon: those whose file a transfer holds, and those on their way to
        // the disk.
        let mut waiting = r.busy;
        if freed < want {
            // Dirty pages of files that are short of memory go to the disk
            // first, to be freed on a later pass (the laundry).
            STAGE.store(4, Ordering::Relaxed);
            let washed = vm::object::launder(want - freed);
            LAUNDERED.fetch_add(washed.started as u64, Ordering::Relaxed);
            WORKED.fetch_add(washed.started as u64, Ordering::Relaxed);
            waiting = waiting.saturating_add(washed.waiting);
            if washed.waiting > 0 {
                let ask = (want - freed) as u64;
                if LAUNDRY_WANTED.swap(ask, Ordering::SeqCst) == 0 {
                    LAUNDRY.wake_one();
                }
            }
            STAGE.store(5, Ordering::Relaxed);
            let (mapped, looked) = reclaim_mapped(s, want - freed);
            PDPAGES.fetch_add(looked as u64, Ordering::Relaxed);
            DFREE.fetch_add(mapped as u64, Ordering::Relaxed);
            freed += mapped;
            aged = looked - mapped.min(looked);
        }
        if freed < want {
            // Anonymous memory goes to the swap devices, if there are any.
            STAGE.store(6, Ordering::Relaxed);
            let (out, looked) = reclaim_anon(s, want - freed, &mut swap_buf);
            PDPAGES.fetch_add(looked as u64, Ordering::Relaxed);
            DFREE.fetch_add(out as u64, Ordering::Relaxed);
            freed += out;
            aged += looked - out.min(looked);
        }
        // Aged pages are freed by a later pass: a pass that aged any is
        // work, to a thread that waits for memory.
        WORKED.fetch_add((freed + aged) as u64, Ordering::Relaxed);
        // Pages aged this pass are freed by the next: no pause between.
        target_met = freed as u64 >= shortage || aged > 0;
        aged_last = aged > 0 && (freed as u64) < shortage;
        // Nothing freed or aged, no swap left, and still short: the
        // machine is out of memory (`vm_pageout_oom`'s test), after a few
        // such passes in a row.
        // No swap left and short: aging memory that has nowhere to go is no work, and a pass that
        // frees little of what it needs is as stuck as one that frees none (`vm_pageout_oom`'s
        // caller counts passes that make no headway).
        // Nor is a pass stuck while as much as it lacks is being written back, or is clean in files
        // being read or written this moment (whose thread may be waiting for a slow disk), as long as that goes on: an eighth of the shortage freed (not written: a page may be dirtied again for ever) starts the time allowed again.
        let gained = freed as u64 + LAUNDRY_FREED.swap(0, Ordering::Relaxed);
        washed += gained;
        let now = crate::time::now_ns();
        if washed * 8 >= shortage || washed_at.is_none() {
            washed_at = Some(now);
            washed = 0;
        }
        let allowed = if LAUNDRY_FAILED.load(Ordering::Relaxed) {
            LAUNDRY_FAILED_NS
        } else {
            LAUNDRY_WAIT_NS
        };
        let washing = (waiting as u64) * 8 >= shortage
            && washed_at.is_some_and(|at| now.saturating_sub(at) < allowed);
        if gained * 8 < shortage && !washing && t.severe(free_count()) && !swap_has_room() {
            stuck += 1;
            if stuck >= OOM_PASSES {
                stuck = 0;
                oom_kill();
            }
        } else {
            stuck = 0;
        }
        if (freed as u64) < shortage {
            PDSHORTFALLS.fetch_add(1, Ordering::Relaxed);
            if t.severe(free_count()) {
                super::heap_reclaim();
            }
        }
        // What it freed went to this CPU's page cache first.
        STAGE.store(7, Ordering::Relaxed);
        super::drain_page_cache();
        finish_pass();
    }
}

/// Passes the daemon has finished (`vm_pageout_pages_needed`'s wakeups
/// to the threads waiting for it).
static PASSES: AtomicU64 = AtomicU64::new(0);
/// Where threads wait for the daemon to finish a pass.
static DONE: sched::WaitQueue = sched::WaitQueue::new();

/// Where the daemon is (for a hang's NMI report): 1 top of loop, 2 waiting,
/// 3 clean, 4 laundry, 5 mapped, 6 anonymous, 7 end of pass.
pub(crate) static STAGE: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// What the NMI report says of the daemon.
pub(crate) fn debug_state() {
    let d = DAEMON.load(Ordering::Relaxed);
    if d != 0 {
        // SAFETY: set from `sched::current()` of the daemon, which never exits.
        let t = unsafe { &*(d as *const sched::Thread) };
        let r = t.report();
        kprintln!(
            "  pagedaemon {:?} wmesg {:?} stage {} passes {} dfree {} wanted {} free {} needed {}\n",
            r.state,
            r.wmesg,
            STAGE.load(Ordering::Relaxed),
            PASSES.load(Ordering::Relaxed),
            DFREE.load(Ordering::Relaxed),
            WANTED.load(Ordering::Relaxed),
            free_count(),
            needed()
        );
    }
    let l = LAUNDRY_THREAD.load(Ordering::Relaxed);
    if l != 0 {
        // SAFETY: set from `sched::current()` of the laundry thread, which never exits.
        let t = unsafe { &*(l as *const sched::Thread) };
        let r = t.report();
        kprintln!(
            "  laundry {:?} wmesg {:?} wchan {:#x} asked {} laundered {} failed {}\n",
            r.state,
            r.wmesg,
            r.wchan,
            LAUNDRY_WANTED.load(Ordering::Relaxed),
            LAUNDERED.load(Ordering::Relaxed),
            LAUNDRY_FAILED.load(Ordering::Relaxed)
        );
    }
}

fn finish_pass() {
    PASSES.fetch_add(1, Ordering::SeqCst);
    DONE.wake_all();
}

/// Wakes the page daemon and waits for it to finish a pass (`vm_wait`):
/// for a thread that found no page and holds no lock a sleep may not
/// hold. Returns whether the pass freed any page; `false` after a few of
/// those means nothing more can be freed.
pub(crate) fn wait_for_memory(s: &Sleepable) -> bool {
    // Pages sent to the disk are on their way: the pass that started them
    // is progress, though they are freed on a later one.
    let worked = WORKED.load(Ordering::Relaxed);
    if pass(s) || WORKED.load(Ordering::Relaxed) != worked || !needed() {
        return true;
    }
    // Nothing freed, none newly sent: what is on its way to the disk takes
    // time to arrive, and the passes between are quick. A pause makes
    // twenty such waits as long as a transfer takes, not a few milliseconds.
    crate::time::sleep_ns(s, WRITE_PAUSE_NS);
    false
}

/// The pause after a wait that saw no progress.
const WRITE_PAUSE_NS: u64 = 50_000_000;

/// Pages the daemon has freed, aged, or started writing back.
static WORKED: AtomicU64 = AtomicU64::new(0);

/// Pages the daemon has started writing back (the laundry).
static LAUNDERED: AtomicU64 = AtomicU64::new(0);

/// Wakes the daemon and waits for one pass; whether it freed any page.
fn pass(s: &Sleepable) -> bool {
    let freed = DFREE.load(Ordering::Relaxed);
    let pass = PASSES.load(Ordering::SeqCst);
    wakeup();
    crate::time::wait_timeout(s, &DONE, || PASSES.load(Ordering::SeqCst) != pass, WAIT_NS);
    DFREE.load(Ordering::Relaxed) != freed
}

/// The longest a thread waits for one pass.
const WAIT_NS: u64 = 1_000_000_000;

/// Clean file pages a pass looks at in mapped objects at a time.
const MAPPED_BATCH: usize = 256;

/// Frees up to `want` clean pages of files that processes map, which
/// [`vm::object::reclaim_clean`] must leave, in two looks as FreeBSD's
/// active and inactive queues give: pages aged on an earlier pass (their
/// mappings' referenced bits cleared then) that no one has used since are
/// taken out of their objects, every mapping of them removed
/// (`pmap_remove_all`), and freed; a process that touches one again faults
/// it back in from the file. Pages used since stay (and are aged no more).
/// If that falls short, a budget of pages not yet aged have their bits
/// cleared now (`pmap_ts_referenced`), to be looked at again next pass.
/// Returns how many it freed and how many pages it looked at.
fn reclaim_mapped(s: &Sleepable, want: usize) -> (usize, usize) {
    use super::space::AddressSpace;
    use vm::object::Pick;
    AddressSpace::reap(s);
    let mut freed = 0;
    let mut looked = 0;
    for _ in 0..AGED_BATCHES {
        if freed >= want {
            break;
        }
        let mut batch = alloc::vec::Vec::with_capacity(MAPPED_BATCH);
        vm::object::pick_mapped_clean(MAPPED_BATCH.min(want - freed), &mut batch, Pick::Aged);
        if batch.is_empty() {
            break;
        }
        looked += batch.len();
        AddressSpace::order_victims(&mut batch);
        let hot = AddressSpace::age_all(s, &batch);
        let (mut used, mut cold) = (alloc::vec::Vec::new(), alloc::vec::Vec::new());
        for (e, hot) in batch.into_iter().zip(hot) {
            if hot { used.push(e) } else { cold.push(e) }
        }
        vm::object::refreshed(&used);
        let mut taken = vm::object::take_chosen(cold);
        if taken.is_empty() {
            continue;
        }
        AddressSpace::order_victims(&mut taken);
        AddressSpace::revoke_all(s, &taken);
        freed += taken.len();
        for page in taken {
            page.free();
        }
    }
    if freed < want {
        for _ in 0..FRESH_BATCHES {
            let mut batch = alloc::vec::Vec::with_capacity(MAPPED_BATCH);
            vm::object::pick_mapped_clean(MAPPED_BATCH, &mut batch, Pick::Fresh);
            if batch.is_empty() {
                break;
            }
            looked += batch.len();
            AddressSpace::order_victims(&mut batch);
            let _ = AddressSpace::age_all(s, &batch);
        }
    }
    (freed, looked)
}

/// Pages written to swap in one transfer.
const SWAP_RUN: usize = 16;

/// Batches of aged pages a pass looks at, and of fresh pages it ages.
const AGED_BATCHES: usize = 64;
const FRESH_BATCHES: usize = 128;

/// Swaps out up to `want` pages of anonymous memory, in the same two looks:
/// pages aged on an earlier pass and unused since have their mappings
/// removed (`pmap_remove_all`), are written to a swap slot, and are freed;
/// used ones stay; pages not yet aged have their referenced bits cleared
/// now. Returns how many it freed and how many it looked at. Nothing with
/// no swap device with a free slot.
fn reclaim_anon(s: &Sleepable, want: usize, bytes: &mut [u8]) -> (usize, usize) {
    use super::space::AddressSpace;
    use vm::object::Pick;
    if crate::swap::devices() == 0 {
        return (0, 0);
    }
    let mut freed = 0;
    let mut looked = 0;
    for _ in 0..AGED_BATCHES {
        if freed >= want {
            break;
        }
        let mut batch = alloc::vec::Vec::with_capacity(MAPPED_BATCH);
        vm::object::pick_anon(MAPPED_BATCH.min(want - freed), &mut batch, Pick::Aged);
        if batch.is_empty() {
            break;
        }
        looked += batch.len();
        AddressSpace::order_victims(&mut batch);
        let hot = AddressSpace::age_all(s, &batch);
        let (mut used, mut cold) = (alloc::vec::Vec::new(), alloc::vec::Vec::new());
        for (e, hot) in batch.into_iter().zip(hot) {
            if hot { used.push(e) } else { cold.push(e) }
        }
        vm::object::anon_used(&used);
        AddressSpace::revoke_all(s, &cold);
        // What swap still holds from before goes with no write.
        cold.retain(|page| {
            let clean = vm::object::swap_out_clean(page);
            freed += usize::from(clean);
            !clean
        });
        // Out of slots: those that pages in memory hold are given up.
        if !cold.is_empty() && !swap_has_room() {
            vm::object::swap_forget_copies();
        }
        // In runs, each written in one transfer to slots in a row
        // (`swp_pager_putpages` clusters the same way).
        // Short of memory, one page at a time: the disk layer copies a
        // transfer into a block of its own, which a heap with no memory to
        // spare cannot give in one piece.
        let run_len = if super::thresholds().below_min(super::free_count()) {
            1
        } else {
            SWAP_RUN
        };
        for run in cold.chunks(run_len) {
            // A thread waiting for memory sees each run's pages freed as progress, not only the
            // pass's end (a slow disk makes a pass last many seconds).
            WORKED.fetch_add(1, Ordering::Relaxed);
            let (slot, n) = match vm::object::swap_slot_run(run.len()) {
                Some(slot) => (slot, run.len()),
                None => match vm::object::swap_slot() {
                    Some(slot) => (slot, 1),
                    None => {
                        for page in run {
                            vm::object::swap_out_done(page, None);
                        }
                        continue;
                    }
                },
            };
            let (now, later) = run.split_at(n);
            for (k, page) in now.iter().enumerate() {
                vm::object::read_for_swap(page, &mut bytes[k * 4096..(k + 1) * 4096]);
            }
            let ok = vm::object::swap_write(slot, &bytes[..n * 4096]).is_ok();
            for (k, page) in now.iter().enumerate() {
                if ok {
                    freed += usize::from(vm::object::swap_out_done(page, Some(slot + k as u64)));
                } else {
                    vm::object::swap_free(slot + k as u64);
                    vm::object::swap_out_done(page, None);
                }
            }
            // What did not fit in a run of that size goes alone.
            for page in later {
                let Some(slot) = vm::object::swap_slot() else {
                    vm::object::swap_out_done(page, None);
                    continue;
                };
                vm::object::read_for_swap(page, &mut bytes[..4096]);
                if vm::object::swap_write(slot, &bytes[..4096]).is_ok() {
                    freed += usize::from(vm::object::swap_out_done(page, Some(slot)));
                } else {
                    vm::object::swap_free(slot);
                    vm::object::swap_out_done(page, None);
                }
            }
        }
    }
    if freed < want {
        for _ in 0..FRESH_BATCHES {
            let mut batch = alloc::vec::Vec::with_capacity(MAPPED_BATCH);
            vm::object::pick_anon(MAPPED_BATCH, &mut batch, Pick::Fresh);
            if batch.is_empty() {
                break;
            }
            looked += batch.len();
            AddressSpace::order_victims(&mut batch);
            let _ = AddressSpace::age_all(s, &batch);
        }
    }
    (freed, looked)
}

/// Passes in a row that find no memory and no swap before a process is
/// killed.
const OOM_PASSES: u32 = 2;
/// How long a killed process may take to exit before another is killed (`vm.oom_pf_secs`).
const VICTIM_WAIT_NS: u64 = 10_000_000_000;

/// Free pages, as `v_free_count` tells them, when a process was last killed for want of memory.
#[cfg(feature = "ktest")]
pub(crate) static FREE_AT_KILL: AtomicU64 = AtomicU64::new(u64::MAX);

/// Whether some swap device has a free slot.
fn swap_has_room() -> bool {
    crate::swap::has_room()
}

/// Kills the process using the most memory (`vm_pageout_oom`): the pages it has on swap and the
/// ones resident, and what devices hold for its open files, such as buffers for graphics, which it
/// need not have mapped (FreeBSD does not count those). Not init, not a zombie, not one that
/// `protect(1)` marked, not a process with nothing mapped. A process whose map is busy is counted
/// by its resident pages alone, as FreeBSD skips one it cannot lock.
fn oom_kill() {
    use abi::signal::{SIGKILL, Siginfo, code::SI_KERNEL};
    /// The last process killed, and when.
    static VICTIM: sync::SpinLock<Option<(alloc::sync::Weak<crate::proc::Process>, u64)>> =
        sync::SpinLock::new(None);
    let range = addr::VirtAddr::new(0)..addr::VirtAddr::new(super::space::user_end());
    let now = crate::time::now_ns();
    // One at a time: while the last one's memory is on its way back, the next largest is not
    // killed for it, nor just after, when a pass has yet to see what came (FreeBSD's passes without
    // progress, `vm.pageout_oom_seq`, are more than ours). One that does not die is passed over,
    // as `P_KILLED` is there.
    let last = VICTIM.lock().take();
    let mut dying = None;
    if let Some((victim, at)) = last {
        match victim.upgrade().filter(|p| !p.is_zombie()) {
            None => return,
            Some(p) if now.saturating_sub(at) < VICTIM_WAIT_NS => {
                *VICTIM.lock() = Some((alloc::sync::Arc::downgrade(&p), at));
                return;
            }
            Some(p) => dying = Some(p.pid()),
        }
    }
    let mut worst: Option<(u64, alloc::sync::Arc<crate::proc::Process>)> = None;
    for p in crate::proc::all() {
        let protected = p.flag2.load(Ordering::Relaxed) & crate::proc::p2::PROTECTED != 0;
        if p.pid() <= crate::proc::INIT || protected || p.is_zombie() || dying == Some(p.pid()) {
            continue;
        }
        let pages = p.space().resident(range.clone());
        let pages = pages + p.space().swapped().unwrap_or(0);
        // Not waited for: who has the table may wait for memory.
        let pages = pages + p.files.try_lock().map_or(0, |f| f.held_pages());
        if pages > 0 && worst.as_ref().is_none_or(|(w, _)| pages > *w) {
            worst = Some((pages, p));
        }
    }
    let Some((pages, p)) = worst else {
        return;
    };
    *VICTIM.lock() = Some((alloc::sync::Arc::downgrade(&p), now));
    #[cfg(feature = "ktest")]
    FREE_AT_KILL.store(super::free_frames(), Ordering::Relaxed);
    kprintln!(
        "pid {} ({}), jid 0, uid {}: out of swap space; killed ({} pages)",
        p.pid(),
        p.with_comm(|c| alloc::string::String::from_utf8_lossy(c).into_owned()),
        p.cred().ruid,
        pages
    );
    let info = Siginfo {
        si_signo: SIGKILL.cast_signed(),
        si_code: SI_KERNEL,
        ..Siginfo::default()
    };
    let _ = crate::signal::post(&p, info);
}
