// SPDX-License-Identifier: BSD-2-Clause
//! The kernel heap: `sys/vm`'s slab allocator over buddy pages reached
//! through the DMAP, installed as the global allocator.

use core::ptr::NonNull;

use bootproto::layout::{dmap, dmap_to_phys};
use vm::Order;
use vm::slab::{Heap, HeapStats, PageSource};

/// Heap pages: buddy blocks, addressed through the DMAP.
#[derive(Debug)]
pub(crate) struct KernelPages;

// SAFETY: buddy blocks are exclusively the caller's until freed, are RAM
// mapped read/write in the DMAP, and are aligned to their size physically;
// the DMAP base is 1 GiB aligned, so they are virtually too. Mapped blocks
// (`kmem`) are fresh frames at fresh addresses, read/write, at a page or, for
// an aligned one, at a multiple of its size, no one else's until freed there;
// they lie in the arena, which the DMAP does not overlap (`is_mapped`). Their
// free links the block through its own first bytes and wakes a thread; it takes
// no lock under which anything allocates.
unsafe impl PageSource for KernelPages {
    fn alloc_pages(&self, order: Order) -> Option<NonNull<u8>> {
        #[cfg(feature = "ktest")]
        if NO_BLOCKS.load(core::sync::atomic::Ordering::Relaxed)
            && (2..=3).contains(&order.get())
            && !hal::interrupt::active()
        {
            return None;
        }
        #[cfg(feature = "ktest")]
        if starved() {
            return None;
        }
        let pa = super::alloc_pages_for(order, super::pageout::heap_class())?;
        let va = dmap(pa)?;
        NonNull::new(va.get() as *mut u8)
    }

    unsafe fn free_pages(&self, p: NonNull<u8>, order: Order) {
        let pa = dmap_to_phys(addr::VirtAddr::new(p.as_ptr() as u64))
            .expect("heap page outside the DMAP");
        super::free_pages(pa, order);
    }

    fn wait_more(&self, bytes: usize, since: &mut u64) -> bool {
        bytes <= WAITED_FOR && super::pageout::wait_longer(bytes, since)
    }

    fn may_wait(&self) -> bool {
        super::pageout::may_wait()
    }

    fn in_time(&self, since: &mut u64) -> bool {
        super::pageout::may_wait_since(since)
    }

    fn at_last<R>(&self, f: impl FnOnce() -> R) -> R {
        // A CPU being started has no thread, and does not wait anyway.
        if hal::current_thread().is_null() {
            return f();
        }
        sched::no_wait(f)
    }

    fn alloc_mapped(&self, bytes: usize) -> Option<NonNull<u8>> {
        #[cfg(feature = "ktest")]
        if starved() {
            return None;
        }
        super::kmem::alloc(bytes)
    }

    fn alloc_mapped_aligned(&self, bytes: usize) -> Option<NonNull<u8>> {
        #[cfg(feature = "ktest")]
        if starved() {
            return None;
        }
        super::kmem::alloc_aligned(bytes)
    }

    fn is_mapped(&self, p: NonNull<u8>) -> bool {
        super::kmem::contains(p.as_ptr())
    }

    unsafe fn free_mapped(&self, p: NonNull<u8>, bytes: usize) {
        // SAFETY: per the caller's contract.
        unsafe { super::kmem::free(p, bytes) };
    }

    /// Frees clean file pages nothing maps, without waiting for any lock
    /// (`vm::object::reclaim_clean`), and returns the pages freed to the
    /// buddy allocator so they can merge: a block of `order` needs its
    /// `2^order` pages free together, so the batch grows with the order.
    /// FreeBSD's `malloc` needs no physically contiguous pages (`kmem`
    /// maps single pages into kernel virtual memory) and waits for the
    /// page daemon instead (docs/overview/deviations.md).
    fn reclaim(&self, order: Order) -> bool {
        let want = usize::try_from(order.pages() * 4)
            .unwrap_or(usize::MAX)
            .max(RECLAIM_BATCH);
        super::kmem::trim();
        let freed = vm::object::reclaim_clean(want);
        super::drain_page_cache();
        // Nothing the allocating thread could free itself: the daemon
        // takes mapped pages and writes dirty ones, which needs a wait.
        freed > 0 || super::pageout::wait_for_heap()
    }
}

/// While set, the heap finds no block of a slab's size, so that every slab of
/// several pages is mapped: memory at its most scattered
/// (`abyss.test.mapped_slabs`).
#[cfg(feature = "ktest")]
pub(crate) static NO_BLOCKS: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(false);

/// The thread the heap finds no memory for, and until when (monotonic nanoseconds): a machine
/// out of memory, as one thread sees it.
#[cfg(feature = "ktest")]
pub(crate) static STARVED: (
    core::sync::atomic::AtomicUsize,
    core::sync::atomic::AtomicU64,
) = (
    core::sync::atomic::AtomicUsize::new(0),
    core::sync::atomic::AtomicU64::new(0),
);

/// Whether the calling thread is the one [`STARVED`] names, and its time is not over.
#[cfg(feature = "ktest")]
fn starved() -> bool {
    use core::sync::atomic::Ordering;
    let me = hal::current_thread() as usize;
    me != 0
        && !hal::interrupt::active()
        && me == STARVED.0.load(Ordering::Relaxed)
        && crate::time::now_ns() < STARVED.1.load(Ordering::Relaxed)
}

/// The largest request a thread waits on for: any larger one's caller must
/// cope without.
const WAITED_FOR: usize = 64 << 10;

/// Pages the heap reclaims at a time when the buddy allocator is out of
/// the block it needs.
const RECLAIM_BATCH: usize = 256;

/// The heap's zones (docs/kernel/memory.md §1.3), under FreeBSD's names: the objects a walk
/// over many descriptors touches, kept together whatever else of their
/// size comes and goes.
const ZONES: [vm::slab::ZoneSpec; 3] = [
    vm::slab::ZoneSpec::of_arc::<crate::fs::file::File>("Files"),
    vm::slab::ZoneSpec::of_arc::<crate::fs::pipe::Pipe>("pipe"),
    vm::slab::ZoneSpec::of_arc::<event::Knote>("KNOTE"),
];

#[cfg(not(feature = "ktest"))]
#[global_allocator]
static HEAP: Heap<KernelPages, { hal::MAX_CPUS }> = Heap::with_zones(KernelPages, &ZONES);

#[cfg(feature = "ktest")]
static HEAP: Heap<KernelPages, { hal::MAX_CPUS }> = Heap::with_zones(KernelPages, &ZONES);

/// While set, an allocation panics: a kernel dump may not allocate (docs/kernel/dumps.md §5), since a
/// stopped CPU may hold the heap's lock. Only the test kernel carries the check.
#[cfg(feature = "ktest")]
pub(crate) static NO_ALLOC: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(false);

#[cfg(feature = "ktest")]
struct Trapped;

#[cfg(feature = "ktest")]
// SAFETY: every call goes to `HEAP`, whose contract it is; the trap only panics first.
unsafe impl core::alloc::GlobalAlloc for Trapped {
    unsafe fn alloc(&self, layout: core::alloc::Layout) -> *mut u8 {
        if NO_ALLOC.load(core::sync::atomic::Ordering::Relaxed) {
            NO_ALLOC.store(false, core::sync::atomic::Ordering::Relaxed);
            panic!(
                "allocation of {} bytes while a dump is written",
                layout.size()
            );
        }
        // SAFETY: GlobalAlloc's contract is the caller's, passed on.
        unsafe { core::alloc::GlobalAlloc::alloc(&HEAP, layout) }
    }

    unsafe fn dealloc(&self, p: *mut u8, layout: core::alloc::Layout) {
        // SAFETY: GlobalAlloc's contract is the caller's, passed on.
        unsafe { core::alloc::GlobalAlloc::dealloc(&HEAP, p, layout) }
    }
}

#[cfg(feature = "ktest")]
#[global_allocator]
static GLOBAL: Trapped = Trapped;

/// Each zone's name, object size, and objects out of its slabs
/// (`vm.zone_stats`).
pub(crate) fn zone_stats() -> alloc::vec::Vec<vm::slab::ZoneStats> {
    HEAP.zone_stats().collect()
}

/// Contiguous pages of the direct map for a large `layout`, or null if there are none now
/// ([`Heap::allocate_contiguous`]).
pub(crate) fn alloc_contiguous(layout: core::alloc::Layout) -> *mut u8 {
    HEAP.allocate_contiguous(layout)
}

/// Gives back all the magazines the heap's depots hold: memory is short.
pub(crate) fn heap_reclaim() {
    super::kmem::trim();
    HEAP.reclaim();
}

/// Trims the heap's depots to their working sets (`uma_reclaim`'s
/// `UMA_RECLAIM_TRIM`).
pub(crate) fn heap_trim() {
    super::kmem::trim();
    HEAP.trim();
}

/// Trims the heap's depots to their working sets, as often as `UMA_TIMEOUT`
/// has `uma_timeout` run.
pub(crate) fn start_heap_trim() {
    let _ = sched::spawn("heaptrim", sched::Priority::KERNEL, |s| {
        loop {
            crate::time::sleep_ns(s, vm::slab::TRIM_SECONDS * 1_000_000_000);
            HEAP.trim();
        }
    });
}

/// Heap occupancy as it stands, for a report from a hung or dying kernel.
pub(crate) fn heap_stats_now() -> HeapStats {
    HEAP.stats()
}

/// Heap occupancy, after returning this CPU's cached objects.
pub(crate) fn heap_stats() -> HeapStats {
    HEAP.drain_this_cpu();
    HEAP.stats()
}

/// [`heap_stats`] with every freed block unmapped, for counting pages: what
/// the drain gives back may be mapped slabs, so that comes first.
#[cfg_attr(not(feature = "ktest"), allow(dead_code))]
pub(crate) fn heap_stats_settled() -> HeapStats {
    HEAP.drain_this_cpu();
    super::kmem::flush();
    HEAP.stats()
}
