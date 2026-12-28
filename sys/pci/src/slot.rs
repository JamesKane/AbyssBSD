// SPDX-License-Identifier: BSD-2-Clause
//! Whether a function that does not answer is gone: what the PCI Express
//! port above it says of its slot and its link.
//!
//! A configuration read of all ones may mean a function that was pulled
//! out, or one that is there, still masters the bus, and only hides (it
//! hangs, or the way to it is broken). The port's own registers tell them
//! apart. FreeBSD's `pcib_hotplug_present` reads the same two: the slot's
//! presence detect state, and the data link's.
//!
//! Behavior reference: sys/dev/pci/pci_pci.c (`pcib_hotplug_present`),
//! sys/dev/pci/pci.c (`pcie_link_reset`).

use alloc::sync::Arc;

use abi::errno::Errno;
use devtree::strings::PciAddress;

use crate::bus::PciBusData;
use crate::caps::{Capability, find, id};
use crate::config::ConfigSpace;
use crate::header::{COMMAND, VENDOR};

/// The device number, beside the vendor's.
const DEVICE: u16 = VENDOR + 2;

/// PCI Express capability registers, from its start.
mod reg {
    pub(super) const FLAGS: u16 = 0x02;
    pub(super) const LINK_CAP: u16 = 0x0c;
    pub(super) const LINK_CTL: u16 = 0x10;
    pub(super) const LINK_STATUS: u16 = 0x12;
    pub(super) const SLOT_CAP: u16 = 0x14;
    pub(super) const SLOT_STATUS: u16 = 0x1a;
}

/// `PCIEM_FLAGS_SLOT`: the port has a slot.
const FLAGS_SLOT: u16 = 0x0100;
/// `PCIEM_LINK_CAP_DL_ACTIVE`: the port reports whether its link is up.
const LINK_CAP_DL_ACTIVE: u32 = 0x0010_0000;
/// `PCIEM_LINK_STA_DL_ACTIVE`: it is.
const LINK_STATUS_DL_ACTIVE: u16 = 0x2000;
/// `PCIEM_LINK_STA_TRAINING`: it is being set up.
const LINK_STATUS_TRAINING: u16 = 0x0800;
/// `PCIEM_LINK_CTL_LINK_DIS` and `PCIEM_LINK_CTL_RETRAIN_LINK`: take the link
/// down; set it up again.
const LINK_CTL_DISABLE: u16 = 0x0010;
const LINK_CTL_RETRAIN: u16 = 0x0020;
/// `PCIEM_SLOT_CAP_HPC`: the slot is hot-pluggable.
const SLOT_CAP_HOT_PLUG: u32 = 0x40;
/// `PCIEM_SLOT_STA_PDS`: there is a card in it.
const SLOT_STATUS_PRESENT: u16 = 0x0040;
/// `PCIEM_TYPE_ROOT_PORT` and `PCIEM_TYPE_DOWNSTREAM_PORT`: the ports whose
/// link and slot are on their secondary side.
const TYPE_ROOT_PORT: u16 = 0x4;
const TYPE_DOWNSTREAM_PORT: u16 = 0x6;

/// Ports that stop answering when their link goes down, by Link Disable or by
/// a secondary bus reset, so that nothing can bring it up again before the
/// next boot: vendor and device.
///
/// The CIX Sky1's root port (Cadence's), seen on the Orange Pi 6 Plus.
const GONE_WITH_LINK: &[(u16, u16)] = &[(0x17cd, 0x0100)];

/// Whether the port with these numbers survives its link going down.
pub(crate) fn survives_link_down(vendor: u16, device: u16) -> bool {
    !GONE_WITH_LINK.contains(&(vendor, device))
}

/// The bridge a bus is behind.
#[derive(Debug)]
pub struct Port {
    addr: PciAddress,
    /// Its PCI Express capability, if it has one.
    express: Option<u16>,
    /// The highest slot on the bus behind it.
    last_slot: u8,
    /// The bus it is on.
    on: Arc<PciBusData>,
}

impl Port {
    pub(crate) fn new(addr: PciAddress, caps: &[Capability], on: &Arc<PciBusData>) -> Self {
        Self {
            addr,
            express: find(caps, id::PCIE).map(|c| u16::from(c.offset)),
            last_slot: crate::enumerate::last_slot(
                crate::requester::express_type(on.cfg, addr, caps),
                cfg!(target_arch = "x86_64"),
            ),
            on: Arc::clone(on),
        }
    }

    /// The highest slot to look at on the bus behind the port.
    pub(crate) fn last_slot(&self) -> u8 {
        self.last_slot
    }

    /// The capability and its flags register, of a port whose secondary side is
    /// a link.
    fn link(&self, cfg: &dyn ConfigSpace) -> Option<(u16, u16)> {
        let at = self.express?;
        let flags = cfg.read16(self.addr, at + reg::FLAGS);
        let kind = (flags >> 4) & 0xf;
        matches!(kind, TYPE_ROOT_PORT | TYPE_DOWNSTREAM_PORT).then_some((at, flags))
    }

    /// Whether the bus behind the port is a link, which it can reset.
    pub(crate) fn has_link(&self) -> bool {
        self.link(self.on.cfg).is_some()
    }

    /// Whether [`Self::reset_link`] can bring the link back.
    pub(crate) fn can_reset_link(&self) -> bool {
        let id = |at| self.on.cfg.read16(self.addr, at);
        survives_link_down(id(VENDOR), id(DEVICE))
    }

    /// Takes the port's link down and up again, which resets what is at its
    /// other end, and waits until that may be asked for its registers
    /// (`pcie_link_reset`).
    ///
    /// # Errors
    ///
    /// `ENXIO` if it has no link, `ETIMEDOUT` if the link does not come back:
    /// nothing below may be touched then.
    pub(crate) fn reset_link(&self, pause: crate::power::Pause<'_>) -> Result<(), Errno> {
        let cfg = self.on.cfg;
        let (at, _) = self.link(cfg).ok_or(Errno::ENXIO)?;
        let status = || cfg.read16(self.addr, at + reg::LINK_STATUS);
        let up = || status() & LINK_STATUS_DL_ACTIVE != 0;
        // A port that reports its link, and reported it up, will again.
        let reports = cfg.read32(self.addr, at + reg::LINK_CAP) & LINK_CAP_DL_ACTIVE != 0 && up();
        let ctl = cfg.read16(self.addr, at + reg::LINK_CTL) & !LINK_CTL_DISABLE;
        let set = |v| cfg.write16(self.addr, at + reg::LINK_CTL, v);
        set(ctl | LINK_CTL_DISABLE);
        pause(20);
        set(ctl | LINK_CTL_RETRAIN);
        if reports && !crate::power::wait_until(pause, up) {
            return Err(Errno::ETIMEDOUT);
        }
        // What is there has this long before it must answer.
        pause(100);
        if status() & LINK_STATUS_TRAINING != 0 {
            return Err(Errno::ETIMEDOUT);
        }
        Ok(())
    }

    /// Whether nothing below the port, which answers, can reach memory: its
    /// link is down, which resets what is at the far end (PCIe base
    /// specification §2.9.1), or, of a port that does not report its link,
    /// the slot is empty. The link is believed first: whatever presence
    /// detection says, something is there if it is up. Memory writes that came
    /// through before are ahead of the answers these reads get.
    fn cut_off(&self, cfg: &dyn ConfigSpace) -> bool {
        let Some((at, flags)) = self.link(cfg) else {
            return false;
        };
        if cfg.read32(self.addr, at + reg::LINK_CAP) & LINK_CAP_DL_ACTIVE != 0 {
            return cfg.read16(self.addr, at + reg::LINK_STATUS) & LINK_STATUS_DL_ACTIVE == 0;
        }
        flags & FLAGS_SLOT != 0
            && cfg.read32(self.addr, at + reg::SLOT_CAP) & SLOT_CAP_HOT_PLUG != 0
            && cfg.read16(self.addr, at + reg::SLOT_STATUS) & SLOT_STATUS_PRESENT == 0
    }
}

/// Whether a function on `bus` that does not answer is known to be cut off
/// from memory: by the nearest bridge above it that still answers.
pub(crate) fn is_cut_off(bus: &PciBusData) -> bool {
    let mut bus = bus;
    while let Some(port) = &bus.port {
        if bus.cfg.read16(port.addr, COMMAND) != u16::MAX {
            return port.cut_off(bus.cfg);
        }
        // It went with the function.
        bus = &port.on;
    }
    false
}
