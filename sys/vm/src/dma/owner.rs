// SPDX-License-Identifier: BSD-2-Clause
//! When memory a device was given may be used again (docs/drivers/model.md
//! §8.4).
//!
//! A binding's tags share a [`DmaOwner`], and memory allocated through them
//! goes back through it. While the driver runs, that is at once: the driver
//! says the device is done with it. While the driver attaches or stops, the
//! memory is held, because an attach that fails drops what the device was
//! told of before anyone has stopped the device. The framework then settles
//! it: the memory goes back once the device is known to have stopped
//! ([`DmaOwner::stopped`]), and otherwise never does
//! ([`DmaOwner::not_stopped`]): what a device may still write is lost until
//! the next boot rather than given to someone else.

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::{DmaConstraints, DmaError, DmaMemory, IoDomain, IoMapping, Reach};

/// Bytes kept from use since the machine started, because a device may
/// still reach them.
static QUARANTINED: AtomicU64 = AtomicU64::new(0);

/// Bytes of memory that will not be used again until the next boot: a device
/// they were given to did not confirm that it stopped, or an IOMMU that it
/// no longer translates to them. What the kept instance of a driver still
/// holds itself is not in it: only what was given back is.
#[must_use]
pub fn quarantined_bytes() -> u64 {
    // Relaxed: a statistic.
    QUARANTINED.load(Ordering::Relaxed)
}

/// Counts a buffer of `bytes` that its device may still use.
#[inline(never)]
pub(super) fn kept(bytes: usize) {
    // Relaxed: a statistic.
    QUARANTINED.fetch_add(u64::try_from(bytes).unwrap_or(0), Ordering::Relaxed);
}

/// Memory from [`DmaMemory::alloc`], given back.
pub(super) struct Block {
    pub(super) mem: &'static dyn DmaMemory,
    pub(super) pa: u64,
    pub(super) bytes: u64,
}

impl Block {
    /// # Safety
    ///
    /// No device reaches the memory any more, and nothing else uses it.
    pub(super) unsafe fn free(self) {
        // SAFETY: from a matching allocation (the type), and unused (the
        // caller).
        unsafe { self.mem.free(self.pa, self.bytes) };
    }

    /// Never frees it.
    pub(super) fn quarantine(self) -> u64 {
        // Relaxed: a statistic.
        QUARANTINED.fetch_add(self.bytes, Ordering::Relaxed);
        self.bytes
    }
}

/// Pages that belong to someone else (a graphics buffer's), readable by a
/// device through its translation until this is dropped. An IOMMU that does
/// not confirm then that the device lost them has them kept until the next
/// boot, whatever becomes of the buffer.
pub struct Lent {
    domain: Arc<dyn IoDomain>,
    mapping: IoMapping,
    /// What keeps the pages from use by anyone else.
    pages: Option<Arc<dyn Any + Send + Sync>>,
}

impl core::fmt::Debug for Lent {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "Lent({:#x}, {} bytes)",
            self.mapping.addr, self.mapping.len
        )
    }
}

impl Lent {
    /// Maps the physical `ranges` through `domain`. They stay their owner's
    /// for as long as `pages` is held.
    ///
    /// # Errors
    ///
    /// The domain's.
    pub fn new(
        domain: &Arc<dyn IoDomain>,
        ranges: &[(u64, u64)],
        write: bool,
        c: &DmaConstraints,
        pages: Arc<dyn Any + Send + Sync>,
    ) -> Result<Self, DmaError> {
        let mapping = domain.map(ranges, write, c)?;
        Ok(Self {
            domain: Arc::clone(domain),
            mapping,
            pages: Some(pages),
        })
    }

    /// The device's address of the first byte.
    #[must_use]
    #[inline]
    pub fn addr(&self) -> u64 {
        self.mapping.addr
    }

    /// What dropping it does, out of line for modules (docs/drivers/modules.md §5.3).
    #[inline(never)]
    pub(super) fn take_back(&mut self) {
        if self.domain.unmap(&self.mapping) == Reach::Unconfirmed {
            // Relaxed: a statistic.
            QUARANTINED.fetch_add(self.mapping.len, Ordering::Relaxed);
            core::mem::forget(self.pages.take());
        }
    }
}

impl Drop for Lent {
    #[inline]
    fn drop(&mut self) {
        self.take_back();
    }
}

/// Where a binding is, as far as its DMA goes.
enum Phase {
    /// Attaching or stopping: what is given back waits here.
    Unsettled(Vec<Block>),
    /// The driver runs, or its device has stopped: memory goes back at once.
    Settled,
    /// The device did not stop: memory never goes back.
    NotStopped,
}

/// A binding's DMA memory (see the module).
pub struct DmaOwner {
    phase: sync::SpinLock<Phase>,
    used: AtomicBool,
}

impl core::fmt::Debug for DmaOwner {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let phase = match &*self.phase.lock() {
            Phase::Unsettled(held) => return write!(f, "DmaOwner(unsettled, {} held)", held.len()),
            Phase::Settled => "settled",
            Phase::NotStopped => "not stopped",
        };
        write!(f, "DmaOwner({phase})")
    }
}

impl Default for DmaOwner {
    fn default() -> Self {
        Self::new()
    }
}

impl DmaOwner {
    /// Of a binding that starts to attach.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            phase: sync::SpinLock::new(Phase::Unsettled(Vec::new())),
            used: AtomicBool::new(false),
        }
    }

    /// The binding has a tag, so its device may do DMA.
    pub fn set_used(&self) {
        // Relaxed: read by the thread that attaches or detaches the
        // binding, ordered with this by the manager's locks.
        self.used.store(true, Ordering::Relaxed);
    }

    /// Whether the binding ever had a tag.
    #[must_use]
    pub fn used(&self) -> bool {
        self.used.load(Ordering::Relaxed)
    }

    /// The driver begins to stop its device: from here memory waits.
    pub fn stopping(&self) {
        let mut phase = self.phase.lock();
        if matches!(*phase, Phase::Settled) {
            *phase = Phase::Unsettled(Vec::new());
        }
    }

    /// The driver has attached and vouches for what it gave back meanwhile,
    /// or its device has stopped: memory held goes back, and more does at
    /// once.
    ///
    /// # Safety
    ///
    /// The device no longer reaches what was given back since
    /// [`Self::new`] or [`Self::stopping`].
    pub unsafe fn stopped(&self) {
        let held = {
            let mut phase = self.phase.lock();
            match &mut *phase {
                Phase::Unsettled(held) => {
                    let held = core::mem::take(held);
                    *phase = Phase::Settled;
                    held
                }
                Phase::Settled | Phase::NotStopped => return,
            }
        };
        for block in held {
            // SAFETY: given back by its owner, and the device is done with
            // it (the caller).
            unsafe { block.free() };
        }
    }

    /// The device may still be running: what was given back, and what will
    /// be, is never used again. Returns the bytes held so far.
    pub fn not_stopped(&self) -> u64 {
        let before = core::mem::replace(&mut *self.phase.lock(), Phase::NotStopped);
        match before {
            Phase::Unsettled(held) => held.into_iter().map(Block::quarantine).sum(),
            Phase::Settled | Phase::NotStopped => 0,
        }
    }

    /// Takes back memory its user is done with; whether the device is, the
    /// phase says.
    pub(super) fn give_back(&self, block: Block) {
        let mut phase = self.phase.lock();
        match &mut *phase {
            // Without memory to note it in (an attach that failed for want
            // of it), the block is lost rather than the machine: this is a
            // spinlock's section, where the heap cannot wait.
            Phase::Unsettled(held) => match held.try_reserve(1) {
                Ok(()) => held.push(block),
                Err(_) => {
                    drop(phase);
                    block.quarantine();
                }
            },
            Phase::Settled => {
                drop(phase);
                // SAFETY: given back by its owner, whose driver runs and is
                // done with it, or whose device has stopped.
                unsafe { block.free() };
            }
            Phase::NotStopped => {
                drop(phase);
                block.quarantine();
            }
        }
    }
}
