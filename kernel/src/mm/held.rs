// SPDX-License-Identifier: BSD-2-Clause
//! Holds on the frames of user memory (FreeBSD's wired pages,
//! `vm_page_wire_mapped`): whoever has one may read the frame until it lets
//! go, whatever becomes of the page meanwhile. The page may be unmapped,
//! copied, swapped out, or its process may end; its object frees it as
//! ever, and the frame itself goes back once the last hold ends.
//!
//! A hold begins with the page mapped and the lock of the page table that
//! maps it held ([`super::space::AddressSpace::hold`]). A frame is freed
//! only after its last mapping is gone, which takes that lock (or, where an
//! address space goes with its mappings, its last reference), so whoever
//! frees it sees every hold there is, and none begins afterwards.
//!
//! A byte for each frame of RAM: how many hold it, and whether it was freed
//! meanwhile.
//!
//! Behavior reference: sys/vm/vm_page.c, `vm_fault_quick_hold_pages` in
//! sys/vm/vm_fault.c.

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::ptr::NonNull;
use core::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

use vm::Pfn;
use vm::object::PageBytes;

const PAGE: usize = 4096;
/// The frame was freed while held: the last hold's end frees it.
const FREED: u8 = 0x80;
/// The most holds one frame can have.
const MOST: u8 = 0x7f;
/// Frames in a piece of the table: a GiB's.
const PIECE: usize = 1 << 18;

/// The table's pieces, by GiB of physical addresses; none where there is no
/// RAM.
static TABLE: sync::Once<Vec<Option<Box<[AtomicU8]>>>> = sync::Once::new();
/// Holds in all: freeing a frame looks no further while there are none.
static HOLDS: AtomicUsize = AtomicUsize::new(0);

/// Makes the table for the RAM in `ranges`. Without it (or a piece there was
/// no memory for) nothing can be held.
pub(super) fn start(ranges: &[core::ops::Range<Pfn>]) {
    let mut table: Vec<Option<Box<[AtomicU8]>>> = Vec::new();
    for r in ranges.iter().filter(|r| r.start < r.end) {
        for at in r.start.0 / PIECE as u64..=(r.end.0 - 1) / PIECE as u64 {
            let Ok(at) = usize::try_from(at) else {
                continue;
            };
            if table.len() <= at {
                table.resize_with(at + 1, || None);
            }
            if table[at].is_none() {
                let mut piece = Vec::new();
                if piece.try_reserve_exact(PIECE).is_ok() {
                    piece.resize_with(PIECE, || AtomicU8::new(0));
                    table[at] = Some(piece.into_boxed_slice());
                }
            }
        }
    }
    // Set once, at boot.
    let _ = TABLE.set(table);
}

fn count(pfn: Pfn) -> Option<&'static AtomicU8> {
    let piece = usize::try_from(pfn.0 / PIECE as u64).ok()?;
    let at = usize::try_from(pfn.0 % PIECE as u64).ok()?;
    TABLE.get()?.get(piece)?.as_ref()?.get(at)
}

/// Asked as frame `pfn` of an object is freed, with nothing mapping it:
/// whether someone holds it, in which case it is theirs to free.
#[inline]
pub(super) fn defer(pfn: Pfn) -> bool {
    // Acquire, here and below: pairs with the holds' ends. That a hold is
    // seen at all is the page table lock's doing (see the module).
    if HOLDS.load(Ordering::Acquire) == 0 {
        return false;
    }
    let Some(c) = count(pfn).filter(|c| c.load(Ordering::Acquire) != 0) else {
        return false;
    };
    let was = c.fetch_or(FREED, Ordering::AcqRel);
    assert!(was & FREED == 0, "frame {pfn:?} is freed twice");
    if was == 0 {
        // The last hold ended since the look above.
        c.store(0, Ordering::Release);
        return false;
    }
    true
}

/// Up to [`HeldPages::MOST`] pages of user memory held, and the bytes of a
/// buffer that lies in them.
pub(crate) struct HeldPages {
    frames: [Pfn; Self::MOST],
    n: usize,
    /// Where in the first page the buffer begins.
    offset: usize,
    len: usize,
}

impl HeldPages {
    /// `PIPENPAGES`: 64 KiB that need not begin at a page.
    pub(crate) const MOST: usize = 17;

    /// None yet, for a buffer of `len` bytes from `offset` in its first page.
    pub(super) fn new(offset: usize, len: usize) -> Self {
        assert!(offset < PAGE && offset + len <= Self::MOST * PAGE);
        Self {
            frames: [Pfn(0); Self::MOST],
            n: 0,
            offset,
            len,
        }
    }

    /// How many pages are held so far.
    pub(super) fn pages(&self) -> usize {
        self.n
    }

    /// Holds the buffer's next page too; false if it cannot be.
    ///
    /// # Safety
    ///
    /// `pfn` is a page of an ordinary object (`Object::is_ordinary`),
    /// mapped by a page table whose lock the caller holds.
    pub(super) unsafe fn push(&mut self, pfn: Pfn) -> bool {
        let Some(c) = count(pfn) else {
            return false;
        };
        // Counted before it is held, so that whoever sees the one sees the
        // other (`defer`). Relaxed: the page table's lock orders both.
        HOLDS.fetch_add(1, Ordering::Relaxed);
        let more = |n: u8| (n < MOST).then_some(n + 1);
        if c.try_update(Ordering::AcqRel, Ordering::Relaxed, more)
            .is_err()
        {
            HOLDS.fetch_sub(1, Ordering::Release);
            return false;
        }
        self.frames[self.n] = pfn;
        self.n += 1;
        true
    }

    /// The buffer's length.
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// The buffer's bytes from `from` on, as far as they lie in a row in
    /// physical memory; at least one unless `from` is its end.
    pub(crate) fn bytes(&self, from: usize) -> PageBytes<'_> {
        assert!(self.offset + self.len <= self.n * PAGE && from <= self.len);
        if from == self.len {
            return PageBytes::over(&mut []);
        }
        let at = self.offset + from;
        let (first, within) = (at / PAGE, at % PAGE);
        let mut run = 1;
        while first + run < self.n
            && self.frames[first + run].0 == self.frames[first].0 + run as u64
        {
            run += 1;
        }
        let n = (run * PAGE - within).min(self.len - from);
        let page = super::dmap(self.frames[first].addr()).expect("RAM outside the DMAP");
        let p = NonNull::new((page.get() as *mut u8).wrapping_add(within)).expect("never null");
        // SAFETY: `n` bytes of `run` consecutive frames of RAM in the direct
        // map, held, so allocated for as long as `self` is borrowed. They
        // were an object's pages, to whose bytes no reference is ever made
        // (`PageBytes`).
        unsafe { PageBytes::new(p, n) }
    }
}

impl core::fmt::Debug for HeldPages {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "HeldPages({} bytes in {} pages)", self.len, self.n)
    }
}

impl Drop for HeldPages {
    fn drop(&mut self) {
        for &pfn in &self.frames[..self.n] {
            let Some(c) = count(pfn) else {
                continue;
            };
            // Release: what was read of the frame comes before its next use.
            if c.fetch_sub(1, Ordering::AcqRel) == FREED | 1 {
                c.store(0, Ordering::Release);
                super::space::free_object_page(pfn);
            }
        }
        // Release: after the counts, so that `defer` finds none left behind.
        HOLDS.fetch_sub(self.n, Ordering::Release);
    }
}
