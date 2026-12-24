// SPDX-License-Identifier: BSD-2-Clause
//! What the driver needs of the machine, so that all above it runs in host
//! tests: the GPU's register window and page table, memory, and time.

use alloc::sync::{Arc, Weak};

use i915::{Registers, Write, gtt};
use sched::Sleepable;
use vgapci::Aperture;

/// A page, in bytes.
const PAGE: usize = 4096;

pub(crate) trait Machine: Send + Sync {
    /// A register; `None` when the GPU is gone or it has none there.
    fn read(&self, offset: u32) -> Option<u32>;
    fn write(&self, offset: u32, value: u32);
    /// Entry `n` of the global page table.
    fn entry(&self, n: u32) -> Option<u64>;
    fn set_entry(&self, n: u32, entry: u64);
    /// Writes the page at `address` back from the processor's caches.
    fn clean_page(&self, address: u64);
    fn delay_us(&self, us: u32);
    fn sleep_ms(&self, s: &Sleepable, ms: u32);
    fn now_ns(&self) -> u64;
    fn log(&self, args: core::fmt::Arguments<'_>);
    /// Tells user space that a monitor came or went.
    fn notify_hotplug(&self, data: &str);
}

/// A machine as a register window.
#[derive(Clone)]
pub(crate) struct Io(pub(crate) Arc<dyn Machine>);

impl core::fmt::Debug for Io {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Io")
    }
}

impl Registers for Io {
    fn read(&self, offset: u32) -> Option<u32> {
        self.0.read(offset)
    }
}

impl Write for Io {
    fn write(&self, offset: u32, value: u32) {
        self.0.write(offset, value);
    }
}

/// The GPU itself. The aperture is `vgapci`'s, which may go.
#[derive(Debug)]
pub(crate) struct Gpu(pub(crate) Weak<Aperture>);

/// Where entry `n` is in BAR 0.
fn entry_at(n: u32) -> Option<usize> {
    usize::try_from(n.checked_mul(8)?.checked_add(gtt::TABLE)?).ok()
}

impl Machine for Gpu {
    fn read(&self, offset: u32) -> Option<u32> {
        let at = usize::try_from(offset)
            .ok()
            .filter(|_| offset < gtt::TABLE)?;
        self.0.upgrade()?.read32(at)
    }

    fn write(&self, offset: u32, value: u32) {
        if let (Some(a), true) = (self.0.upgrade(), offset < gtt::TABLE)
            && let Ok(at) = usize::try_from(offset)
        {
            a.write32(at, value);
        }
    }

    fn entry(&self, n: u32) -> Option<u64> {
        let (a, at) = (self.0.upgrade()?, entry_at(n)?);
        Some(u64::from(a.read32(at)?) | u64::from(a.read32(at + 4)?) << 32)
    }

    fn set_entry(&self, n: u32, entry: u64) {
        if let (Some(a), Some(at)) = (self.0.upgrade(), entry_at(n)) {
            a.write64(at, entry);
        }
    }

    fn clean_page(&self, address: u64) {
        if let Some(a) = self.0.upgrade()
            && let Some(tag) = a.dma_tag()
        {
            let mem = tag.memory();
            mem.clean(mem.virt(address).as_ptr(), PAGE);
        }
    }

    fn delay_us(&self, us: u32) {
        bus::manager().delay_us(u64::from(us));
    }

    fn sleep_ms(&self, s: &Sleepable, ms: u32) {
        bus::manager().sleep_ms(s, u64::from(ms));
    }

    fn now_ns(&self) -> u64 {
        sched::now_ns()
    }

    fn log(&self, args: core::fmt::Arguments<'_>) {
        bus::manager().log(format_args!("i915: {args}"));
    }

    fn notify_hotplug(&self, data: &str) {
        // As drm-kmod says it (`drm_sysfs_connector_hotplug_event`):
        // libudev-devd makes the "change" event of it that compositors wait
        // for.
        bus::manager().notify("DRM", "CONNECTOR", "HOTPLUG", Some(data));
    }
}
