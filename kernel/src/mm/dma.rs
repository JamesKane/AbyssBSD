// SPDX-License-Identifier: BSD-2-Clause
//! The kernel's memory for `vm::dma`: buddy pages (below a device's limit
//! when it cannot reach all RAM), the direct map for access, and the
//! architecture's cache maintenance for non-coherent devices.

use core::ptr::NonNull;
use core::sync::atomic::{AtomicUsize, Ordering, fence};

use addr::{PhysAddr, VirtAddr};
use bootproto::layout::{dmap, dmap_to_phys};
use hal::mmu::Paging as _;
use pt::Cache;
use sync::SpinLock;
use vm::dma::DmaMemory;
use vm::{Order, Pfn};

use super::PHYS;
use super::blocks::{self, Asker};
use super::combining::may_retype;
use crate::arch::mmu::Mmu;

/// A block the caches leave alone.
#[derive(Clone, Copy)]
struct Uncached {
    pa: PhysAddr,
    order: Order,
    /// Freed where its type could not be changed back.
    idle: bool,
}

/// More than a machine's sound controllers use, the only devices whose
/// drivers ask for it; past it, memory is cached and its accesses maintain
/// the caches.
const UNCACHED_MAX: usize = 64;

/// The blocks [`DmaMemory::uncache`] made so.
static UNCACHED: SpinLock<[Option<Uncached>; UNCACHED_MAX]> = SpinLock::new([None; UNCACHED_MAX]);
/// How many there are, read without the lock.
static UNCACHED_IN_USE: AtomicUsize = AtomicUsize::new(0);

/// Marks the block at `pa` freed, if it is one.
fn set_idle(pa: u64) -> bool {
    let mut blocks = UNCACHED.lock();
    let block = blocks.iter_mut().flatten().find(|b| b.pa.get() == pa);
    block.is_some_and(|b| {
        b.idle = true;
        true
    })
}

fn forget(pa: PhysAddr) {
    let mut blocks = UNCACHED.lock();
    if let Some(slot) = blocks.iter_mut().find(|b| b.is_some_and(|b| b.pa == pa)) {
        *slot = None;
        UNCACHED_IN_USE.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Makes the freed blocks write-back again and gives them to the buddy
/// allocator. Where the caller may not wait for the other CPUs, a later
/// call does it.
fn restore_idle() {
    while UNCACHED_IN_USE.load(Ordering::Acquire) != 0 && may_retype() {
        let block = {
            let mut blocks = UNCACHED.lock();
            let slot = blocks.iter_mut().find(|b| b.is_some_and(|b| b.idle));
            slot.and_then(Option::take)
        };
        let Some(Uncached { pa, order, .. }) = block else {
            return;
        };
        UNCACHED_IN_USE.fetch_sub(1, Ordering::AcqRel);
        fence(Ordering::SeqCst);
        // Whole leaves map it since its type was first set: no table is
        // needed.
        super::set_direct_map_cache(pa, order.bytes(), Cache::WriteBack)
            .unwrap_or_else(|e| panic!("{pa:?} back to write-back: {e:?}"));
        super::free_pages(pa, order);
    }
}

/// The kernel's [`DmaMemory`].
#[cfg_attr(not(feature = "ktest"), allow(dead_code))]
#[derive(Debug)]
pub(crate) struct KernelDma;

/// The order covering `bytes` at `align` (buddy blocks are aligned to
/// their size).
#[cfg_attr(not(feature = "ktest"), allow(dead_code))]
fn order_for(bytes: u64, align: u64) -> Option<Order> {
    Order::for_bytes(bytes.max(align))
}

// SAFETY: blocks come from the buddy allocator (exclusively ours until
// freed, physically contiguous, size-aligned) and are reached through the
// direct map, which maps all RAM read-write.
unsafe impl DmaMemory for KernelDma {
    fn alloc(&self, bytes: u64, align: u64, below: u64) -> Option<u64> {
        let order = order_for(bytes, align)?;
        let mut phys = PHYS.lock();
        let phys = phys.as_mut()?;
        let pfn = if below >= top_of_ram_locked(phys) {
            phys.alloc(order, super::KERNEL_ZONE)
        } else {
            phys.alloc_below(order, Pfn::containing(PhysAddr::new(below)))
        };
        super::publish(phys);
        if pfn.is_none() {
            blocks::failed(Asker::Device, order);
        }
        Some(pfn?.addr().get())
    }

    fn alloc_within(&self, bytes: u64, align: u64, above: u64, below: u64) -> Option<u64> {
        if above == 0 {
            return self.alloc(bytes, align, below);
        }
        let order = order_for(bytes, align)?;
        let low = above.checked_next_multiple_of(vm::PAGE_SIZE)?;
        let mut phys = PHYS.lock();
        let phys = phys.as_mut()?;
        let pfn = phys.alloc_within(
            order,
            Pfn::containing(PhysAddr::new(low)),
            Pfn::containing(PhysAddr::new(below.min(top_of_ram_locked(phys)))),
        );
        super::publish(phys);
        if pfn.is_none() {
            blocks::failed(Asker::Device, order);
        }
        Some(pfn?.addr().get())
    }

    fn to_spare(&self, bytes: u64, align: u64) -> bool {
        let class = super::pageout::kernel_class();
        order_for(bytes, align).is_some_and(|order| {
            super::thresholds().allows(super::free_count(), class, order.pages())
        })
    }

    fn reclaim(&self, bytes: u64, align: u64, tries: u32) -> bool {
        order_for(bytes, align).is_some_and(|order| super::reclaim_for_block(order, tries))
    }

    unsafe fn free(&self, pa: u64, bytes: u64) {
        // The same order `alloc` chose (alignment only ever raised it to
        // at least the size, which `for_bytes` of the size reproduces when
        // the caller passes what `alloc` allocated).
        if UNCACHED_IN_USE.load(Ordering::Acquire) != 0 && set_idle(pa) {
            restore_idle();
        } else if let Some(order) = Order::for_bytes(bytes) {
            super::free_pages(PhysAddr::new(pa), order);
        }
    }

    /// On amd64 alone: arm64's drivers for devices that do not snoop have
    /// run on their boards with cached memory only.
    unsafe fn uncache(&self, pa: u64, bytes: u64) -> bool {
        if !cfg!(target_arch = "x86_64") || !may_retype() {
            return false;
        }
        restore_idle();
        let Some(order) = Order::for_bytes(bytes) else {
            return false;
        };
        let pa = PhysAddr::new(pa);
        {
            let mut blocks = UNCACHED.lock();
            debug_assert!(!blocks.iter().flatten().any(|b| b.pa == pa));
            let Some(slot) = blocks.iter_mut().find(|b| b.is_none()) else {
                return false;
            };
            *slot = Some(Uncached {
                pa,
                order,
                idle: false,
            });
            UNCACHED_IN_USE.fetch_add(1, Ordering::AcqRel);
        }
        let done = super::set_direct_map_cache(pa, order.bytes(), Cache::Device).is_ok();
        if !done {
            // No memory for a table: the block is as it was.
            forget(pa);
        }
        done
    }

    fn virt(&self, pa: u64) -> NonNull<u8> {
        let va = dmap(PhysAddr::new(pa)).expect("DMA memory in the direct map");
        NonNull::new(va.get() as *mut u8).expect("nonzero direct-map address")
    }

    fn phys(&self, va: *const u8) -> Option<u64> {
        let v = VirtAddr::new(va as u64);
        dmap_to_phys(v)
            .map(PhysAddr::get)
            .or_else(|| super::translate(v).map(|t| t.pa.get()))
    }

    fn linear(&self) -> Option<(usize, usize)> {
        let base = usize::try_from(bootproto::layout::DMAP_BASE).ok()?;
        let len = usize::try_from(bootproto::layout::DMAP_SIZE).ok()?;
        Some((base, len))
    }

    fn clean(&self, va: *const u8, len: usize) {
        // SAFETY: the caller passes a mapped range (a direct map address
        // of DMA memory).
        unsafe { Mmu::clean(va, len) };
    }

    fn invalidate(&self, va: *const u8, len: usize) {
        // SAFETY: as in `clean`. A dirty line is written back and dropped:
        // right for the memory a device that does not snoop (a HD Audio
        // controller with its no-snoop bit set) wrote, where the CPU's
        // cached copy is stale. The CPU cleans after each write it makes
        // to such memory, so nothing dirty is lost.
        unsafe { Mmu::clean_and_drop(va, len) };
    }

    fn cache_line(&self) -> usize {
        Mmu::cache_line()
    }
}

/// The kernel's DMA memory.
#[cfg_attr(not(feature = "ktest"), allow(dead_code))]
pub(crate) static KERNEL_DMA: KernelDma = KernelDma;

fn top_of_ram_locked(phys: &vm::phys::PhysAllocator<'_>) -> u64 {
    phys.segments()
        .map(|s| s.end.addr().get())
        .max()
        .unwrap_or(0)
}

/// One past the highest physical address of managed RAM.
#[cfg_attr(not(feature = "ktest"), allow(dead_code))]
pub(crate) fn top_of_ram() -> u64 {
    PHYS.lock().as_ref().map_or(0, top_of_ram_locked)
}

#[cfg(all(feature = "ktest", target_arch = "x86_64"))]
mod ktests {
    use alloc::vec::Vec;

    use ktest::ktest;
    use vm::dma::{Coherency, DmaConstraints, DmaTag};

    use super::*;

    fn cache_of(pa: u64) -> Cache {
        let t = super::super::translate(dmap(PhysAddr::new(pa)).expect("RAM")).expect("mapped");
        assert_eq!(t.pa.get(), pa);
        t.attrs.cache
    }

    ktest! {
        /// Memory shared with a device that does not snoop is uncacheable
        /// (`BUS_DMA_NOCACHE`) until it is freed; freed where the other CPUs cannot be waited for, it is kept from
        /// the allocator until it is write-back again.
        fn memory_for_a_device_that_does_not_snoop_is_uncacheable() {
            let tag = DmaTag::new(
                &KERNEL_DMA,
                DmaConstraints {
                    coherency: Coherency::NonCoherent,
                    ..DmaConstraints::UNLIMITED
                },
                top_of_ram(),
            )
            .nocache();
            let in_use = UNCACHED_IN_USE.load(Ordering::Relaxed);
            let pages = |pa: u64| [pa, pa + 0x1000, pa + 0x2000, pa + 0x3000];

            // Three pages come as a block of four.
            let ring = tag.coherent::<u32>(3 * 1024).unwrap();
            let pa = ring.phys_addr();
            assert_eq!(pages(pa).map(cache_of), [Cache::Device; 4]);
            assert!((0..ring.len()).all(|i| ring.read(i) == 0));
            for (i, v) in (0..ring.len()).zip(0x5a00_0000..) {
                ring.write(i, v);
            }
            assert!((0..ring.len()).zip(0x5a00_0000..).all(|(i, v)| ring.read(i) == v));
            drop(ring);
            assert_eq!(pages(pa).map(cache_of), [Cache::WriteBack; 4]);
            assert_eq!(UNCACHED_IN_USE.load(Ordering::Relaxed), in_use);

            let ring = tag.coherent::<u32>(1).unwrap();
            let pa = ring.phys_addr();
            {
                let _pin = sched::preempt_disable();
                drop(ring);
                assert_eq!(cache_of(pa), Cache::Device);
                assert_eq!(UNCACHED_IN_USE.load(Ordering::Relaxed), in_use + 1);
            }
            let next = tag.coherent::<u32>(1).unwrap();
            assert_eq!(cache_of(next.phys_addr()), Cache::Device);
            assert!(next.phys_addr() == pa || cache_of(pa) == Cache::WriteBack);
            assert_eq!(UNCACHED_IN_USE.load(Ordering::Relaxed), in_use + 1);
            drop(next);

            // Past the table's end memory is cached, and works.
            let many: Vec<_> = (0..UNCACHED_MAX + 2)
                .map(|_| tag.coherent::<u32>(1).unwrap())
                .collect();
            let last = many.last().unwrap();
            assert_eq!(cache_of(last.phys_addr()), Cache::WriteBack);
            last.write(0, 7);
            assert_eq!(last.read(0), 7);
            drop(many);
            assert_eq!(UNCACHED_IN_USE.load(Ordering::Relaxed), in_use);
        }
    }
}
