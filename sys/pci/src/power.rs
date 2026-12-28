// SPDX-License-Identifier: BSD-2-Clause
//! Resets of a function and of what is behind a port, and a function's
//! registers kept over a reset or a power state that loses them
//! (docs/drivers/model.md §13.3).
//!
//! A function is reset by its function level reset, or by a trip through
//! power state D3 if that resets it; what is behind a PCI Express port by
//! taking the port's link down. Until a link is up again nothing below it
//! is touched: there are machines that do not survive the failed access.
//!
//! Only the registers PCI defines are kept, as FreeBSD keeps them: writing
//! back a device's own could start something. The messages of a function's
//! interrupts are written again from [`crate::msi`]'s copy, not from the
//! function's registers: an interrupt may have moved meanwhile.
//! ([`PciChild::save_state`] keeps everything, for a driver that knows its
//! chip takes it.)
//!
//! Behavior reference: sys/dev/pci/pci.c (`pci_cfg_save`, `pci_cfg_restore`,
//! `pci_cfg_save_pcie`, `pci_cfg_restore_pcie`, `pci_resume_msi`,
//! `pci_resume_msix`, `pci_reset_child`, `pcie_flr`, `pci_power_reset`,
//! `pci_set_powerstate_method`, `pcie_link_reset`), sys/dev/pci/pci_pci.c
//! (`pcib_reset_child`, `pcib_wait_for_devices`).

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::Ordering;

use abi::errno::Errno;
use sched::Sleepable;

use crate::bus::{PciBusData, PciChild};
use crate::caps::{find, id};
use crate::config::Width;
use crate::header::{BUSES, COMMAND, HeaderType, INTERRUPT, VENDOR};

/// PCI Express capability registers, from its start.
mod express {
    pub(super) const FLAGS: u16 = 0x02;
    pub(super) const DEVICE_CAP: u16 = 0x04;
    pub(super) const DEVICE_CTL: u16 = 0x08;
    pub(super) const DEVICE_STATUS: u16 = 0x0a;
    pub(super) const LINK_CTL: u16 = 0x10;
    pub(super) const SLOT_CTL: u16 = 0x18;
    pub(super) const ROOT_CTL: u16 = 0x1c;
    pub(super) const DEVICE_CTL2: u16 = 0x28;
    pub(super) const LINK_CTL2: u16 = 0x30;
    pub(super) const SLOT_CTL2: u16 = 0x38;
}

/// Device capabilities: it has a function level reset (`PCIEM_CAP_FLR`).
const CAP_FLR: u32 = 1 << 28;
/// Device control: begin one (`PCIEM_CTL_INITIATE_FLR`).
const CTL_INITIATE_FLR: u16 = 1 << 15;
/// Device status: requests are still unanswered
/// (`PCIEM_STA_TRANSACTION_PND`).
const STATUS_PENDING: u16 = 1 << 5;

/// The power management control and status register, from the capability.
const POWER_STATUS: u16 = 0x04;
/// Its power state, D0 to D3 (`PCIM_PSTAT_DMASK`).
const POWER_STATE: u16 = 0x3;
/// Its registers survive the way from D3 to D0 (`PCIM_PSTAT_NOSOFTRESET`).
const NO_SOFT_RESET: u16 = 1 << 3;

/// Functions whose function level reset works without being advertised, and
/// those where it does not work (`PCI_QUIRK_ENABLE_FLR`,
/// `PCI_QUIRK_DISABLE_FLR`): vendor and device.
const FLR_UNADVERTISED: &[(u16, u16)] = &[(0x8086, 0x10ed)];
const FLR_BROKEN: &[(u16, u16)] = &[(0x14c3, 0x0616)];

/// How long a function may take to answer after a reset, in milliseconds,
/// and how often it is asked.
const READY_MS: u64 = 1000;
const POLL_MS: u64 = 10;

/// Sleeps for some milliseconds.
pub(crate) type Pause<'a> = &'a dyn Fn(u64);

/// Waits, [`READY_MS`] at most, until `done`.
pub(crate) fn wait_until(pause: Pause<'_>, mut done: impl FnMut() -> bool) -> bool {
    let mut waited = 0;
    while !done() {
        if waited >= READY_MS {
            return false;
        }
        pause(POLL_MS);
        waited += POLL_MS;
    }
    true
}

/// A function's registers as they were.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Saved {
    /// The sizes of its resizable base address registers.
    sizes: Vec<(u16, u32)>,
    /// The rest, in the order they go back.
    registers: Vec<(u16, Width, u32)>,
    command: u16,
    /// The message controls of its MSI and MSI-X capabilities.
    msi: Option<u16>,
    msix: Option<u16>,
}

/// The registers of `child` that are kept, but for those with a field of
/// their own in [`Saved`].
fn registers(child: &PciChild) -> Vec<(u16, Width)> {
    use Width::{Byte, Dword, Word};
    let f = &child.function;
    // The interrupt line, the cache line size, the latency timer.
    let mut out = alloc::vec![(INTERRUPT, Byte), (0x0c, Byte), (0x0d, Byte)];
    let dwords = |out: &mut Vec<_>, r: &[u16]| out.extend(r.iter().map(|&r| (r, Dword)));
    match f.header.kind {
        // The base address registers and the expansion ROM's.
        HeaderType::Device => dwords(&mut out, &[0x10, 0x14, 0x18, 0x1c, 0x20, 0x24, 0x30]),
        HeaderType::Bridge => {
            dwords(&mut out, &[0x10, 0x14, 0x38, BUSES]);
            // The windows: I/O (its status register is beside it), memory,
            // prefetchable, and the upper halves.
            out.push((0x1c, Word));
            dwords(&mut out, &[0x20, 0x24, 0x28, 0x2c, 0x30]);
            // Bridge control.
            out.push((0x3e, Word));
        }
        HeaderType::CardBus | HeaderType::Unknown(_) => {}
    }
    if let Some(c) = find(&f.caps, id::PCIE) {
        const ENDPOINT: u16 = 0x0;
        const LEGACY_ENDPOINT: u16 = 0x1;
        const ROOT_PORT: u16 = 0x4;
        const DOWNSTREAM_PORT: u16 = 0x6;
        const ROOT_EVENT_COLLECTOR: u16 = 0xa;
        let at = u16::from(c.offset);
        let flags = child.read16(at + express::FLAGS);
        let (v2, kind, slot) = (flags & 0xf > 1, (flags >> 4) & 0xf, flags & 0x100 != 0);
        let has = [
            (express::DEVICE_CTL, true),
            (
                express::LINK_CTL,
                v2 || matches!(kind, ROOT_PORT | ENDPOINT | LEGACY_ENDPOINT),
            ),
            (
                express::SLOT_CTL,
                v2 || kind == ROOT_PORT || (kind == DOWNSTREAM_PORT && slot),
            ),
            (
                express::ROOT_CTL,
                v2 || matches!(kind, ROOT_PORT | ROOT_EVENT_COLLECTOR),
            ),
            (express::DEVICE_CTL2, v2),
            (express::LINK_CTL2, v2),
            (express::SLOT_CTL2, v2),
        ];
        out.extend(has.iter().filter(|r| r.1).map(|r| (at + r.0, Word)));
    }
    out
}

impl PciChild {
    /// Whether the function answers.
    pub(crate) fn answers(&self) -> bool {
        self.read16(VENDOR) != u16::MAX
    }

    /// Keeps the function's registers, and changes of its messages, until
    /// [`Self::restore`]. Of one that does not answer, the registers kept
    /// while it did stay; as they do of one put away before.
    fn put_away(&self) {
        if !self.away.swap(true, Ordering::Relaxed) {
            crate::msi::sleep(self.function.addr);
            self.save();
        }
    }

    fn is_bridge(&self) -> bool {
        self.function.header.kind == HeaderType::Bridge
    }

    /// Keeps the function's registers. Of one that does not answer, those
    /// kept while it did stay.
    pub(crate) fn save(&self) {
        if !self.answers() {
            return;
        }
        let a = self.function.addr;
        let control =
            |cap| find(&self.function.caps, cap).map(|c| self.read16(u16::from(c.offset) + 2));
        let saved = Saved {
            sizes: (self.bar_size_registers().into_iter())
                .map(|r| (r, self.read32(r)))
                .collect(),
            registers: (registers(self).into_iter())
                .map(|(r, w)| (r, w, self.cfg.read_width(a, r, w)))
                .collect(),
            command: self.read16(COMMAND),
            msi: control(id::MSI),
            msix: control(id::MSIX),
        };
        *self.saved.lock() = Some(saved);
    }

    /// Writes the registers kept last back, the command register
    /// after the addresses, then the interrupts' messages.
    pub(crate) fn restore(&self) {
        let Some(saved) = self.saved.lock().clone() else {
            return;
        };
        let a = self.function.addr;
        let size = |r| saved.sizes.iter().find(|s| s.0 == r).map(|s| s.1);
        self.restore_bar_sizes(&size);
        for &(r, w, v) in &saved.registers {
            self.cfg.write_width(a, r, w, v);
        }
        crate::config::write_command(self.cfg, a, saved.command);
        crate::msi::restore(self, saved.msi, saved.msix);
        self.away.store(false, Ordering::Relaxed);
    }

    /// Its power management status register, if it has one.
    fn power_register(&self) -> Option<u16> {
        find(&self.function.caps, id::PM).map(|c| u16::from(c.offset) + POWER_STATUS)
    }

    /// Puts the function in power state D3, or back in D0. Nothing for one
    /// without power management, which is always on.
    pub(crate) fn set_power(&self, on: bool, pause: Pause<'_>) {
        let Some(at) = self.power_register() else {
            return;
        };
        let a = self.function.addr;
        let (now, want) = (self.cfg.read16(a, at), if on { 0 } else { POWER_STATE });
        if now == u16::MAX || now & POWER_STATE == want {
            return;
        }
        // The wake-up status, cleared by writing it back, stays. Between
        // states the function needs 10 ms (PCI power management §5.4).
        self.cfg
            .write16(a, at, now & !(POWER_STATE | 1 << 15) | want);
        pause(POLL_MS);
    }

    /// Whether a reset under way, or one that failed, keeps it from answering.
    pub(crate) fn is_cut_off(&self) -> bool {
        self.unlinked.load(Ordering::Relaxed)
    }

    /// [`bus::ChildOps::power_off`], its registers kept.
    pub(crate) fn put_to_sleep(&self, pause: Pause<'_>) {
        crate::msi::sleep(self.function.addr);
        self.away.store(true, Ordering::Relaxed);
        if !self.is_bridge() {
            self.set_power(false, pause);
        }
    }

    /// [`bus::ChildOps::power_on`].
    pub(crate) fn wake_up(&self, pause: Pause<'_>) -> Result<(), Errno> {
        if self.away.load(Ordering::Relaxed) {
            if self.is_cut_off() || crate::fault::take_lost() {
                return Err(Errno::ENXIO);
            }
            self.set_power(true, pause);
            self.wait_ready(pause)?;
            self.restore();
        }
        Ok(())
    }

    fn has_flr(&self) -> bool {
        let i = &self.function.header.ident;
        let listed = |l: &[(u16, u16)]| l.contains(&(i.vendor, i.device));
        find(&self.function.caps, id::PCIE).is_some_and(|c| {
            let caps = self.read32(u16::from(c.offset) + express::DEVICE_CAP);
            (caps & CAP_FLR != 0 || listed(FLR_UNADVERTISED)) && !listed(FLR_BROKEN)
        })
    }

    /// Whether the way from D3 to D0 resets the function.
    fn has_power_reset(&self) -> bool {
        (self.power_register()).is_some_and(|at| self.read16(at) & NO_SOFT_RESET == 0)
    }

    /// Whether [`Self::reset_alone`] can work.
    pub(crate) fn can_reset(&self) -> bool {
        let i = &self.function.header.ident;
        // A port's own reset may take its link down.
        crate::slot::survives_link_down(i.vendor, i.device)
            && (self.has_flr() || self.has_power_reset())
    }

    /// Resets the function, whose driver has stopped, and waits until it
    /// answers again. Its registers are then as after power on.
    ///
    /// # Errors
    ///
    /// `EOPNOTSUPP` if it has no reset, `ETIMEDOUT` if it does not come back.
    pub(crate) fn reset_alone(&self, pause: Pause<'_>) -> Result<(), Errno> {
        self.set_power(true, pause);
        if !self.function_level_reset(pause) {
            if !self.has_power_reset() {
                return Err(Errno::EOPNOTSUPP);
            }
            self.set_power(false, pause);
            self.set_power(true, pause);
        }
        self.wait_ready(pause)
    }

    fn wait_ready(&self, pause: Pause<'_>) -> Result<(), Errno> {
        // 0x0001 is the answer "not yet" of a port that passes it on.
        let ready = || !matches!(self.read16(VENDOR), u16::MAX | 0x0001);
        if wait_until(pause, ready) {
            Ok(())
        } else {
            Err(Errno::ETIMEDOUT)
        }
    }

    /// `pcie_flr(dev, 1000, false)`: false if it has none, or still waits
    /// for answers after a second.
    fn function_level_reset(&self, pause: Pause<'_>) -> bool {
        let Some(c) = find(&self.function.caps, id::PCIE).filter(|_| self.has_flr()) else {
            return false;
        };
        let (a, at) = (self.function.addr, u16::from(c.offset));
        let command = self.read16(COMMAND);
        crate::config::write_command(self.cfg, a, command & !crate::header::CMD_BUS_MASTER);
        let idle = || self.read16(at + express::DEVICE_STATUS) & STATUS_PENDING == 0;
        if !wait_until(pause, idle) {
            crate::config::write_command(self.cfg, a, command);
            return false;
        }
        let ctl = self.read16(at + express::DEVICE_CTL);
        self.cfg
            .write16(a, at + express::DEVICE_CTL, ctl | CTL_INITIATE_FLR);
        // It may not be touched for this long (PCIe base specification §6.6.2).
        pause(100);
        true
    }
}

fn pause(s: &Sleepable) -> impl Fn(u64) {
    move |ms| bus::manager().sleep_ms(s, ms)
}

/// The functions on buses `buses` of `domain`, bridges before what is behind
/// them.
fn behind(domain: u32, buses: (u8, u8)) -> Vec<Arc<PciChild>> {
    let mut out: Vec<_> = (crate::user::snapshot().1.into_iter())
        .map(|l| l.child)
        .filter(|c| {
            let a = c.function.addr;
            a.domain == domain && (buses.0..=buses.1).contains(&a.bus)
        })
        .collect();
    out.sort_by_key(|c| c.function.depth);
    out
}

/// Runs `reset` between keeping the registers of `functions` and putting
/// them back, each once it answers.
///
/// # Errors
///
/// `reset`'s, with nothing put back below what it failed to bring up; else
/// `ETIMEDOUT` if one did not answer again.
pub(crate) fn around(
    functions: &[Arc<PciChild>],
    pause: Pause<'_>,
    reset: impl FnOnce() -> Result<(), Errno>,
) -> Result<(), Errno> {
    for f in functions {
        f.put_away();
    }
    for f in functions {
        f.unlinked.store(true, Ordering::Relaxed);
    }
    let r = reset();
    for f in functions {
        f.unlinked.store(r.is_err(), Ordering::Relaxed);
    }
    r?;
    let mut result = Ok(());
    for f in functions {
        match f.wait_ready(pause) {
            Ok(()) => {
                // Only what was asleep and kept its state through the reset
                // is not on.
                f.set_power(true, pause);
                f.restore();
            }
            e => result = result.and(e),
        }
    }
    result
}

impl bus::ChildOps for PciChild {
    fn suspending(&self) {
        // Its driver works with it.
        self.unlinked.store(false, Ordering::Relaxed);
        self.save();
    }

    /// `pci_suspend_child`'s power state. A bridge stays on: functions
    /// without a driver behind it can still be asked for their registers,
    /// which not every machine survives if nothing answers.
    fn power_off(&self, s: &Sleepable) {
        self.put_to_sleep(&pause(s));
    }

    /// `pci_resume_child`. One that a reset of what is above it brought back
    /// already is as it should be.
    fn power_on(&self, s: &Sleepable) -> Result<(), Errno> {
        self.wake_up(&pause(s))
    }

    fn present(&self) -> bool {
        // One that answers is there, whatever the port says of its link.
        self.answers() || !crate::slot::is_cut_off(&self.bus)
    }

    fn deleted(&self) {
        crate::user::remove(self.function.addr);
    }

    /// `pci_reset_child`. A bridge's reset is one of all behind it too.
    fn reset(
        &self,
        s: &Sleepable,
        quiet: &mut dyn FnMut() -> Result<(), Errno>,
    ) -> Result<(), Errno> {
        if !self.can_reset() {
            return Err(Errno::EOPNOTSUPP);
        }
        let a = self.function.addr;
        let below = (self.function.bridge)
            .filter(|b| b.secondary > a.bus)
            .map(|b| behind(a.domain, (b.secondary, b.subordinate)))
            .unwrap_or_default();
        quiet()?;
        let pause = pause(s);
        self.put_away();
        around(&below, &pause, || {
            self.reset_alone(&pause)?;
            self.restore();
            Ok(())
        })
    }
}

/// What a bridge does for the bus behind it.
pub struct Link {
    data: Arc<PciBusData>,
    domain: u32,
    buses: (u8, u8),
}

impl core::fmt::Debug for Link {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Link").field("buses", &self.buses).finish()
    }
}

impl Link {
    /// For the bus `data` describes, behind a bridge with bus numbers
    /// `buses` (secondary and subordinate) in `domain`.
    #[must_use]
    pub fn new(data: &Arc<PciBusData>, domain: u32, buses: (u8, u8)) -> Self {
        Self {
            data: Arc::clone(data),
            domain,
            buses,
        }
    }
}

impl bus::ChildOps for Link {
    /// `pcib_reset_child`: a PCI Express port takes its link down.
    fn reset(
        &self,
        s: &Sleepable,
        quiet: &mut dyn FnMut() -> Result<(), Errno>,
    ) -> Result<(), Errno> {
        let port = self.data.port.as_ref().filter(|p| p.has_link());
        let port = port.ok_or(Errno::ENXIO)?;
        if !port.can_reset_link() {
            return Err(Errno::EOPNOTSUPP);
        }
        let below = behind(self.domain, self.buses);
        quiet()?;
        let pause = pause(s);
        around(&below, &pause, || port.reset_link(&pause))
    }
}
