// SPDX-License-Identifier: BSD-2-Clause
//! The global address space: the table taken over from firmware, and the
//! buffers mapped in it for the display.

use alloc::sync::Arc;
use core::ops::Range;

use abi::errno::Errno;
use drm::gem::Gem;
use i915::gtt::{self, Handover};
use i915::{Write, plane, regs};
use range_alloc::RangeAlloc;
use sync::SpinLock;

use crate::machine::Io;

pub(crate) struct Global {
    io: Io,
    /// In pages.
    free: SpinLock<RangeAlloc>,
    /// The entry of an address nobody has.
    scratch: u64,
}

impl core::fmt::Debug for Global {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Global")
            .field("free", &self.free.lock().free())
            .finish_non_exhaustive()
    }
}

impl Global {
    /// Takes the table of `entries` entries over: all but the live surfaces'
    /// point at the scratch page from here on, and stay so when the driver
    /// goes, for that page is firmware's.
    pub(crate) fn take_over(io: Io, entries: u32, plan: &Handover) -> Option<Self> {
        let scratch = gtt::entry(plan.scratch)?;
        for n in (0..entries).filter(|n| !plan.keep.contains(n)) {
            io.0.set_entry(n, scratch);
        }
        flush(&io);
        // The last page stays unused: a read ahead of the end has to have
        // somewhere to go. So does address 0, which means "none".
        let mut free = RangeAlloc::new(1..u64::from(entries.saturating_sub(1)));
        for n in plan.keep.clone() {
            let _ = free.take_at(&(u64::from(n)..u64::from(n) + 1));
        }
        Some(Self {
            io,
            free: SpinLock::new(free),
            scratch,
        })
    }

    /// Maps `gem` for the display to read.
    ///
    /// # Errors
    ///
    /// `ENOMEM` when its pages or addresses for them cannot be had, `EINVAL`
    /// for a buffer that is not in memory the GPU reaches.
    pub(crate) fn map(self: &Arc<Self>, gem: &Arc<Gem>) -> Result<Mapping, Errno> {
        let align = u64::from(plane::SURFACE_ALIGN) / gtt::PAGE;
        let frames = gem.phys_pages()?;
        if frames.iter().any(|pa| gtt::entry(*pa).is_none()) {
            return Err(Errno::EINVAL);
        }
        let taken = self.free.lock().take(gem.pages(), align);
        let pages = taken.ok_or(Errno::ENOMEM)?;
        let mapping = Mapping {
            address: u32::try_from(pages.start * gtt::PAGE).map_err(|_| Errno::ENOMEM)?,
            global: Arc::clone(self),
            pages: pages.clone(),
            gem: Arc::clone(gem),
        };
        for (n, pa) in pages.zip(frames) {
            if let (Ok(n), Some(entry)) = (u32::try_from(n), gtt::entry(pa)) {
                self.io.0.set_entry(n, entry);
            }
        }
        flush(&self.io);
        Ok(mapping)
    }
}

/// Makes the GPU see what changed in the table.
fn flush(io: &Io) {
    io.write(regs::GFX_FLSH_CNTL, 1);
}

/// A buffer in the global address space. The display must be done with it
/// before it is dropped; the buffer's pages stay until the entries are gone.
#[derive(Debug)]
pub(crate) struct Mapping {
    pub(crate) address: u32,
    global: Arc<Global>,
    pages: Range<u64>,
    #[allow(dead_code, reason = "held so that its pages stay")]
    gem: Arc<Gem>,
}

impl Drop for Mapping {
    fn drop(&mut self) {
        let g = &self.global;
        for n in self.pages.clone().filter_map(|n| u32::try_from(n).ok()) {
            g.io.0.set_entry(n, g.scratch);
        }
        flush(&g.io);
        g.free.lock().release(self.pages.clone());
    }
}
