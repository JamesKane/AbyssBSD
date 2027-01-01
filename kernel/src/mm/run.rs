// SPDX-License-Identifier: BSD-2-Clause
//! Runs of consecutive write-combined frames below an address.
//!
//! A display that reads memory with no translation of its own, by an address register of 32
//! bits, and does not look in the processor's caches, scans out of one of these (the Radxa
//! Dragon Q8B's, docs/hardware/radxa-dragon-q8b/gpu-display.md §1). A run is a block of the
//! buddy allocator whose cache type is changed as the write-combining pool's is
//! ([`super::combining`]), for as long as it is out.

use core::sync::atomic::{Ordering, fence};

use addr::PhysAddr;
use bootproto::layout::dmap;
use pt::Cache;
use sync::SpinLock;
use vm::dma::DmaMemory;
use vm::{Order, Pfn};

/// How many runs there may be at once: a display's few framebuffers.
const MOST: usize = 32;

/// The runs that are out: the first frame and the block's order.
static RUNS: SpinLock<[Option<(Pfn, Order)>; MOST]> = SpinLock::new([None; MOST]);

/// How often memory is reclaimed for one run.
const TRIES: u32 = 3;

/// A run of at least `pages` frames, all below physical address `below`, zeroed, write-combined
/// in the direct map; its first frame. `None` without such memory, with [`MOST`] runs out, or
/// where the caller may not wait for the other CPUs.
pub(crate) fn take(pages: u64, below: u64) -> Option<Pfn> {
    if !super::combining::may_retype() {
        return None;
    }
    let order = Order::for_bytes(pages.checked_mul(vm::PAGE_SIZE)?)?;
    let dma = &super::dma::KERNEL_DMA;
    let mut tries = 0;
    let pa = loop {
        if let Some(pa) = dma.alloc(order.bytes(), order.bytes(), below) {
            break PhysAddr::new(pa);
        }
        if tries == TRIES || !dma.reclaim(order.bytes(), order.bytes(), tries) {
            return None;
        }
        tries += 1;
    };
    let first = Pfn::containing(pa);
    let kept = {
        let mut runs = RUNS.lock();
        runs.iter_mut()
            .find(|r| r.is_none())
            .map(|slot| *slot = Some((first, order)))
            .is_some()
    };
    if !kept
        || super::set_direct_map_cache(pa, order.bytes(), Cache::WriteCombining).is_err()
        || dmap(pa).is_none()
    {
        // No room in the list, or no memory for a table: the block is as it was.
        forget(first);
        super::free_pages(pa, order);
        return None;
    }
    if let (Some(va), Ok(len)) = (dmap(pa), usize::try_from(order.bytes())) {
        // SAFETY: the block is the buddy allocator's, handed to nobody yet, and the direct
        // map maps all of it writable.
        unsafe { core::ptr::write_bytes(va.get() as *mut u8, 0, len) };
        // What was written leaves the combining buffers before a device reads it.
        fence(Ordering::SeqCst);
    }
    Some(first)
}

fn forget(first: Pfn) -> Option<Order> {
    let mut runs = RUNS.lock();
    let slot = runs
        .iter_mut()
        .find(|r| r.is_some_and(|(f, _)| f == first))?;
    slot.take().map(|(_, order)| order)
}

/// Takes back the run whose first frame is `first`, which nothing maps any more. False, and
/// nothing done, if there is no such run, or where the caller may not wait for the other CPUs.
pub(crate) fn give(first: Pfn) -> bool {
    if !super::combining::may_retype() {
        return false;
    }
    let Some(order) = forget(first) else {
        return false;
    };
    super::combining::give_back(first.addr(), order);
    true
}
