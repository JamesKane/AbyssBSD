// SPDX-License-Identifier: BSD-2-Clause
//! Write-combined frames for graphics buffers.
//!
//! A frame's cache type is one, in the direct map as in every other mapping
//! (`vm::typed`; FreeBSD's `pmap_page_set_memattr`). Taking a block out of
//! write-back rewrites its direct map entries, flushes every CPU's
//! translations of them, and then writes its lines back out of the caches;
//! from then on no line of it can come into one. It goes back the same way
//! before the buddy allocator has it again.

use core::sync::atomic::{AtomicU64, Ordering, fence};

use pt::Cache;
use sync::SpinLock;
use vm::typed::{MAX_ORDER, Pool, Room};
use vm::{Order, Pfn};

use super::space::RESERVED_FRAMES;

static POOL: SpinLock<Pool> = SpinLock::new(Pool::new());

/// Blocks in [`POOL`], read without its lock.
static BLOCKS: AtomicU64 = AtomicU64::new(0);

/// Whether this context may change a block's type: the shootdown interrupts
/// the other CPUs and waits for them.
pub(super) fn may_retype() -> bool {
    !hal::interrupt::active()
        && !sched::preemption_disabled()
        && crate::arch::cpu::interrupts_enabled()
}

fn order_of(order: u32) -> Option<Order> {
    u8::try_from(order).ok().and_then(Order::new)
}

fn frames(order: u32) -> i64 {
    1 << order
}

/// `2^order` consecutive write-combined frames, their contents unspecified.
/// They come out of the free count as they are handed out, not before.
pub(super) fn take(order: u32) -> Option<Pfn> {
    // A block another thread took the frames of first: again, but not for
    // ever.
    for _ in 0..8 {
        if let Some(pfn) = POOL.lock().take(order) {
            RESERVED_FRAMES.add(-frames(order), Ordering::Relaxed);
            return Some(pfn);
        }
        if !may_retype() || !grow(order) {
            return None;
        }
    }
    None
}

/// Takes back one frame of [`take`]'s.
pub(super) fn give(pfn: Pfn) {
    let known = POOL.lock().give(pfn);
    assert!(
        known,
        "{pfn:?} freed as write-combined, and is not in use so"
    );
    RESERVED_FRAMES.add(1, Ordering::Relaxed);
}

/// Whether `pfn` is write-combined now.
pub(super) fn holds(pfn: Pfn) -> bool {
    BLOCKS.load(Ordering::Acquire) != 0 && POOL.lock().holds(pfn)
}

/// Adds a block with room for `2^order` frames to the pool: the largest,
/// a whole leaf of the direct map, unless that would bring the page daemon
/// out; a smaller one splits the leaf it is in.
fn grow(order: u32) -> bool {
    // The list grows on the heap, which must not be under the pool's lock.
    let blocks = {
        let pool = POOL.lock();
        (!pool.has_room()).then(|| pool.len())
    };
    if let Some(n) = blocks {
        let Some(room) = Room::new(2 * n + 16) else {
            return false;
        };
        let old = POOL.lock().move_into(room);
        drop(old);
    }
    let block = (order..=MAX_ORDER).rev().find_map(|o| {
        let size = order_of(o)?;
        if o > order && super::pageout::needed_after(size.pages()) {
            return None;
        }
        super::alloc_user_block(size).map(|pa| (pa, o))
    });
    // The last page there is comes the way every object's does.
    let block = block.or_else(|| {
        (order == 0)
            .then(super::space::user_page)
            .flatten()
            .map(|pa| (pa, 0))
    });
    let Some((pa, o)) = block else {
        return false;
    };
    let Some(size) = order_of(o) else {
        return false;
    };
    if super::set_direct_map_cache(pa, size.bytes(), Cache::WriteCombining).is_err() {
        // No memory for a table: the block is as it was.
        super::free_pages(pa, size);
        return false;
    }
    if !POOL.lock().add(Pfn::containing(pa), o) {
        // The room went to another thread's block.
        give_back(pa, size);
        return true;
    }
    BLOCKS.fetch_add(1, Ordering::AcqRel);
    RESERVED_FRAMES.add(frames(o), Ordering::Relaxed);
    true
}

/// Makes a block write-back again and frees it.
pub(super) fn give_back(pa: addr::PhysAddr, size: Order) {
    // Whole leaves map it since its type was first set: no table is needed.
    // What was written through the combining buffers is in memory first.
    fence(Ordering::SeqCst);
    super::set_direct_map_cache(pa, size.bytes(), Cache::WriteBack)
        .unwrap_or_else(|e| panic!("{pa:?} back to write-back: {e:?}"));
    super::free_pages(pa, size);
}

/// Gives blocks with no frame in use back to the buddy allocator until
/// `want` frames are, or there are no more; how many went. Nothing where the
/// caller may not wait for the other CPUs.
pub(super) fn trim(want: u64) -> u64 {
    let mut done = 0;
    while done < want && BLOCKS.load(Ordering::Acquire) != 0 && may_retype() {
        let Some((first, o)) = POOL.lock().remove_idle() else {
            break;
        };
        BLOCKS.fetch_sub(1, Ordering::AcqRel);
        RESERVED_FRAMES.add(-frames(o), Ordering::Relaxed);
        let Some(size) = order_of(o) else { break };
        give_back(first.addr(), size);
        done += size.pages();
    }
    done
}

#[cfg(feature = "ktest")]
mod ktests {
    use alloc::sync::Arc;
    use alloc::vec::Vec;
    use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    use bootproto::layout::dmap;
    use ktest::ktest;
    use pt::Cache;
    use vm::object::{MemAttr, Object};
    use vm::{Order, Pfn};

    use super::super::{alloc_pages, free_pages, set_direct_map_cache, translate};
    use super::{holds, trim};

    /// The direct map's cache type for a frame.
    fn cache_of(pfn: Pfn) -> Cache {
        let va = dmap(pfn.addr()).expect("RAM");
        let t = translate(va).expect("in the direct map");
        assert_eq!(t.pa, pfn.addr());
        assert!(t.attrs.write && !t.attrs.exec && !t.attrs.user);
        t.attrs.cache
    }

    fn sleepable() -> sched::Sleepable {
        // SAFETY: kernel tests run in a thread, and hold no spin lock here.
        unsafe { sched::Sleepable::assume() }
    }

    ktest! {
    fn a_write_combined_buffers_frames_are_so_in_the_direct_map_until_freed() {
        let ops = super::super::space::page_ops();
        while trim(u64::MAX) > 0 {}
        let free = || super::super::phys_stats().free + super::super::reserved_frames();
        for round in 0..2 {
            let buffer = Object::anonymous(ops);
            buffer.set_write_combining();
            // Large runs, then single pages.
            buffer.populate_runs(0, 256 + 3, 9, 0);
            let pfns: Vec<Pfn> = (0..260).map(|i| buffer.page_for_write(i).unwrap()).collect();
            for (i, &pfn) in pfns.iter().enumerate() {
                assert_eq!(cache_of(pfn), Cache::WriteCombining, "page {i}");
                assert_eq!(ops.frame_attr(pfn), Some(MemAttr::WriteCombining));
                buffer.access(pfn, &mut |p| {
                    let mut b = [1; 4096];
                    p.read(&mut b);
                    assert!(b.iter().all(|&x| x == 0), "round {round} page {i} not zeroed");
                    p.write(&[0xa5; 4096]);
                    p.read(&mut b);
                    assert!(b.iter().all(|&x| x == 0xa5));
                });
            }
            assert_eq!(pfns[0].0 % 256, 0, "one run of a megabyte");
            assert_eq!(pfns[255].0, pfns[0].0 + 255);
            let before = free();
            drop(buffer);
            assert_eq!(free(), before + 260);
            // Kept for the next buffer.
            assert!(holds(pfns[0]) && cache_of(pfns[0]) == Cache::WriteCombining);
            if round == 1 {
                while trim(u64::MAX) > 0 {}
                for &pfn in &pfns {
                    assert!(!holds(pfn));
                    assert_eq!(cache_of(pfn), Cache::WriteBack);
                }
            }
        }
    }

    }

    ktest! {
    fn the_direct_map_is_split_while_other_cpus_use_it() {
        const BLOCKS: usize = 24;
        let s = sleepable();
        let whole = Order::new(9).unwrap();
        let blocks: Arc<Vec<_>> = Arc::new((0..BLOCKS).map_while(|_| alloc_pages(whole)).collect());
        assert!(blocks.len() > 4, "no memory for the test");
        let word = |pa: addr::PhysAddr, page: u64, at: u64| {
            let va = dmap(pa + page * 4096 + at * 8).unwrap();
            // SAFETY: a word of a block the test allocated, in the direct
            // map, only used as an atomic until the blocks are freed.
            unsafe { &*(va.get() as *const AtomicU64) }
        };
        let stop = Arc::new(AtomicBool::new(false));
        let rounds = Arc::new(AtomicU64::new(0));
        for &b in blocks.iter() {
            for page in 0..512 {
                for cpu in 0..64 {
                    word(b, page, cpu).store(0, Ordering::Relaxed);
                }
            }
        }
        let cpus = u32::try_from(sched::online_cpus()).unwrap();
        let workers: Vec<_> = (0..cpus)
            .map(|cpu| {
                let (blocks, stop, rounds) = (blocks.clone(), stop.clone(), rounds.clone());
                sched::Builder::new("dmap")
                    .bind(hal::CpuId(cpu))
                    .spawn(move |_| {
                        let mut n = 0;
                        while !stop.load(Ordering::Relaxed) {
                            // Every page but the first of each block.
                            for page in (1..512).step_by(37) {
                                for &b in blocks.iter() {
                                    let old = word(b, page, u64::from(cpu)).fetch_add(1, Ordering::Relaxed);
                                    assert_eq!(old, n, "a write was lost");
                                }
                            }
                            n += 1;
                            rounds.fetch_add(1, Ordering::Relaxed);
                            sched::yield_now();
                        }
                    })
                    .unwrap()
            })
            .collect();
        crate::time::sleep_ns(&s, 20_000_000);
        for &b in blocks.iter() {
            set_direct_map_cache(b, 4096, Cache::WriteCombining).unwrap();
            assert_eq!(cache_of(Pfn::containing(b)), Cache::WriteCombining);
            assert_eq!(cache_of(Pfn::containing(b + 4096)), Cache::WriteBack);
        }
        let seen = rounds.load(Ordering::Relaxed);
        crate::time::sleep_ns(&s, 20_000_000);
        stop.store(true, Ordering::Relaxed);
        for w in workers {
            w.join(&s);
        }
        assert!(rounds.load(Ordering::Relaxed) > seen, "nobody ran");
        for &b in blocks.iter() {
            set_direct_map_cache(b, 4096, Cache::WriteBack).unwrap();
            free_pages(b, whole);
        }
    }
    }
}
