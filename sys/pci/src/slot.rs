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
//! Behavior reference: sys/dev/pci/pci_pci.c (`pcib_hotplug_present`).

use alloc::sync::Arc;

use devtree::strings::PciAddress;

use crate::bus::PciBusData;
use crate::caps::{Capability, find, id};
use crate::config::ConfigSpace;
use crate::header::COMMAND;

/// PCI Express capability registers, from its start.
mod reg {
    pub(super) const FLAGS: u16 = 0x02;
    pub(super) const LINK_CAP: u16 = 0x0c;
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
/// `PCIEM_SLOT_CAP_HPC`: the slot is hot-pluggable.
const SLOT_CAP_HOT_PLUG: u32 = 0x40;
/// `PCIEM_SLOT_STA_PDS`: there is a card in it.
const SLOT_STATUS_PRESENT: u16 = 0x0040;
/// `PCIEM_TYPE_ROOT_PORT` and `PCIEM_TYPE_DOWNSTREAM_PORT`: the ports whose
/// link and slot are on their secondary side.
const TYPE_ROOT_PORT: u16 = 0x4;
const TYPE_DOWNSTREAM_PORT: u16 = 0x6;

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

    /// Whether nothing below the port, which answers, can reach memory: its
    /// link is down, which resets what is at the far end (PCIe base
    /// specification §2.9.1), or, of a port that does not report its link,
    /// the slot is empty. The link is believed first: whatever presence
    /// detection says, something is there if it is up. Memory writes that came
    /// through before are ahead of the answers these reads get.
    fn cut_off(&self, cfg: &dyn ConfigSpace) -> bool {
        let Some(at) = self.express else {
            return false;
        };
        let flags = cfg.read16(self.addr, at + reg::FLAGS);
        if !matches!((flags >> 4) & 0xf, TYPE_ROOT_PORT | TYPE_DOWNSTREAM_PORT) {
            return false;
        }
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
