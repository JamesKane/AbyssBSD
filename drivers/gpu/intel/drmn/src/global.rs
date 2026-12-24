// SPDX-License-Identifier: BSD-2-Clause
//! The global address space: the table taken over from firmware, and the
//! buffers mapped in it for the display, and what the engines and the driver
//! share.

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
        // Any tiling's, for a buffer may be shown as more than one.
        let align = u64::from(plane::Y_ALIGN) / gtt::PAGE;
        let place = self.place(&gem.phys_pages()?, align)?;
        Ok(Mapping {
            address: place.address,
            place,
            gem: Arc::clone(gem),
        })
    }

    /// Maps the pages at `frames`, `align` pages aligned.
    ///
    /// # Errors
    ///
    /// As [`Global::map`].
    pub(crate) fn place(self: &Arc<Self>, frames: &[u64], align: u64) -> Result<Place, Errno> {
        if frames.iter().any(|pa| gtt::entry(*pa).is_none()) {
            return Err(Errno::EINVAL);
        }
        let taken = self.free.lock().take(frames.len() as u64, align);
        let pages = taken.ok_or(Errno::ENOMEM)?;
        let place = Place {
            address: u32::try_from(pages.start * gtt::PAGE).map_err(|_| Errno::ENOMEM)?,
            global: Arc::clone(self),
            pages: pages.clone(),
        };
        for (n, pa) in pages.zip(frames) {
            if let (Ok(n), Some(entry)) = (u32::try_from(n), gtt::entry(*pa)) {
                self.io.0.set_entry(n, entry);
            }
        }
        flush(&self.io);
        Ok(place)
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
    // Before the buffer, for fields are dropped in order.
    #[allow(dead_code, reason = "held so that it stays mapped")]
    place: Place,
    #[allow(dead_code, reason = "held so that its pages stay")]
    gem: Arc<Gem>,
}

/// Pages mapped in the global address space. Whoever has it keeps the pages.
#[derive(Debug)]
pub(crate) struct Place {
    pub(crate) address: u32,
    global: Arc<Global>,
    pages: Range<u64>,
}

impl Drop for Place {
    fn drop(&mut self) {
        let g = &self.global;
        for n in self.pages.clone().filter_map(|n| u32::try_from(n).ok()) {
            g.io.0.set_entry(n, g.scratch);
        }
        flush(&g.io);
        g.free.lock().release(self.pages.clone());
    }
}
