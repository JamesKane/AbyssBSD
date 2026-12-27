// SPDX-License-Identifier: BSD-2-Clause
//! `sdhci_pci`: controllers on PCI, with up to six slots, each behind a
//! base address of its own.
//!
//! Behavior reference: sys/dev/sdhci/sdhci_pci.c.

use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::AtomicI32;

use bus::{
    AttachCx, AttachError, Concurrency, Driver, DriverDecl, Ident, Ids, IrqLine, MmioGrant,
    StartCx, StopCx, StopReason,
};
use devtree::ids::PciId;
use irq::Filter;
use pci::BarKind;
use pci::bus::PciChild;
use regs::Bytes;
use sched::IrqCx;
use sync::SpinLock;

use crate::reg;
use crate::slot::{self, Config, Detect, Kernel, Slot, quirk};
use crate::watch::{self, Watched};

/// Where the slots are said to be (`PCI_SLOT_INFO`).
const SLOT_INFO: u16 = 0x40;
const MAX_SLOTS: usize = 6;

/// A controller FreeBSD's driver names: vendor, device, description, and
/// what of its quirks an SD memory card meets.
const KNOWN: &[(u16, u16, &str, u32)] = &[
    (0x1180, 0x0822, "RICOH R5C822 SD", 0),
    (0x1180, 0xe822, "RICOH R5CE822 SD", quirk::LOWER_FREQUENCY),
    (0x1180, 0xe823, "RICOH R5CE823 SD", quirk::LOWER_FREQUENCY),
    (0x104c, 0x8034, "TI XX21/XX11 SD", 0),
    (0x104c, 0x803c, "TI XX12 SD", quirk::WAIT_FOR_RESET),
    (0x1524, 0x0550, "ENE CB712 SD", quirk::BROKEN_TIMINGS),
    (0x1524, 0x0551, "ENE CB712 SD 2", quirk::BROKEN_TIMINGS),
    (
        0x1524,
        0x0750,
        "ENE CB714 SD",
        quirk::RESET_ON_IOS | quirk::BROKEN_TIMINGS,
    ),
    (
        0x1524,
        0x0751,
        "ENE CB714 SD 2",
        quirk::RESET_ON_IOS | quirk::BROKEN_TIMINGS,
    ),
    (0x11ab, 0x4101, "Marvell CaFe SD", quirk::INCR_TIMEOUT),
    (
        0x197b,
        0x2381,
        "JMicron JMB38X SD",
        quirk::DMA_32BIT_SIZE | quirk::RESET_AFTER_REQUEST,
    ),
    (
        0x14e4,
        0x16bc,
        "Broadcom BCM577xx SDXC/MMC Card Reader",
        quirk::BCM577XX_CLOCK,
    ),
    (
        0x8086,
        0x0f14,
        "Intel Bay Trail eMMC 4.5 Controller",
        quirk::INTEL_POWER_UP,
    ),
    (0x8086, 0x0f15, "Intel Bay Trail SDXC Controller", 0),
    (
        0x8086,
        0x0f50,
        "Intel Bay Trail eMMC 4.5 Controller",
        quirk::INTEL_POWER_UP,
    ),
    (
        0x8086,
        0x19db,
        "Intel Denverton eMMC 5.0 Controller",
        quirk::INTEL_POWER_UP,
    ),
    (
        0x8086,
        0x2294,
        "Intel Braswell eMMC 4.5.1 Controller",
        quirk::TIMEOUT_1MHZ | quirk::INTEL_POWER_UP,
    ),
    (0x8086, 0x2296, "Intel Braswell SDXC Controller", 0),
    (
        0x8086,
        0x5aca,
        "Intel Apollo Lake SDXC Controller",
        quirk::BROKEN_DMA | quirk::SLOT_TYPE,
    ),
    (
        0x8086,
        0x5acc,
        "Intel Apollo Lake eMMC 5.0 Controller",
        quirk::BROKEN_DMA | quirk::INTEL_POWER_UP,
    ),
    (
        0x8086,
        0x9d2d,
        "Intel Sunrise Point-LP SDXC Controller",
        quirk::BROKEN_TIMEOUT,
    ),
];

/// The match table: those, and whatever says it is a controller.
const IDS: [PciId; KNOWN.len() + 1] = {
    let mut t = [PciId::subclass(0x08, 0x05); KNOWN.len() + 1];
    let mut i = 0;
    while i < KNOWN.len() {
        t[i] = PciId::device(KNOWN[i].0, KNOWN[i].1);
        i += 1;
    }
    t
};

fn known(vendor: u16, device: u16) -> Option<(&'static str, u32)> {
    KNOWN
        .iter()
        .find(|k| (k.0, k.1) == (vendor, device))
        .map(|k| (k.2, k.3))
}

/// The slots `info` tells of: the first one's base address register, and
/// how many there are.
fn slots(info: u8) -> Option<(usize, usize)> {
    let (first, count) = (usize::from(info & 7), usize::from(info >> 4 & 7) + 1);
    (first + count <= MAX_SLOTS).then_some((first, count))
}

/// Ricoh's: the version 2 mode, and a base clock of 50 MHz for 200
/// (`sdhci_lower_frequency`). The two registers' values before, or after
/// `restore` those it is given.
fn frequency(child: &PciChild, restore: Option<(u8, u8)>) -> (u8, u8) {
    const MODE_KEY: u16 = 0xf9;
    const MODE: u16 = 0x150;
    const BASE_KEY: u16 = 0xfc;
    const BASE: u16 = 0xe1;
    let (mode, base) = restore.unwrap_or((0x10, 50));
    let _ = child.write8(MODE_KEY, 0xfc);
    let old_mode = child.read8(MODE);
    let _ = child.write8(MODE, mode);
    let _ = child.write8(MODE_KEY, 0);
    let _ = child.write8(BASE_KEY, 1);
    let old_base = child.read8(BASE);
    let _ = child.write8(BASE, base);
    let _ = child.write8(BASE_KEY, 0);
    (old_mode, old_base)
}

/// `sdhci_pciN`.
#[derive(Debug)]
pub struct SdhciPci {
    slots: Vec<Watched<MmioGrant<Bytes>>>,
    unit: u32,
    timeout: Arc<AtomicI32>,
    irq: SpinLock<Option<IrqLine>>,
    child: Arc<PciChild>,
    /// What Ricoh's registers were.
    lowered: Option<(u8, u8)>,
    _messages: Option<pci::bus::Messages>,
}

fn intr(d: &SdhciPci, _: usize, _: &IrqCx) -> Filter {
    let mut mine = false;
    for w in &d.slots {
        mine |= w.slot.intr();
    }
    if mine { Filter::Handled } else { Filter::Stray }
}

impl Driver for SdhciPci {
    const NAME: &'static str = "sdhci_pci";
    const IDS: Ids = Ids::Pci(&IDS);
    const CONCURRENCY: Concurrency = Concurrency::Concurrent;

    fn describe(ident: &Ident) -> String {
        match ident {
            Ident::Pci(i, ..) => known(i.vendor, i.device).map(|k| k.0),
            _ => None,
        }
        .unwrap_or("Generic SD HCI")
        .into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let child = cx.bus_data_arc::<PciChild>().ok_or(AttachError::Decline)?;
        let id = child.function.header.ident;
        let quirks = known(id.vendor, id.device).map_or(0, |k| k.1);
        let unit = cx.unit();
        let info = child.read8(SLOT_INFO);
        let (first, count) =
            slots(info).ok_or(AttachError::Device("incorrect slot information"))?;
        let memory: Vec<usize> = child
            .function
            .bars
            .iter()
            .filter(|b| b.kind != BarKind::Io)
            .map(|b| usize::from(b.index))
            .collect();
        let mut windows = Vec::new();
        for bar in first..first + count {
            let index = memory
                .iter()
                .position(|b| *b == bar)
                .ok_or(AttachError::Device("no registers for a slot"))?;
            let regs = cx.mmio_bytes(index)?;
            if regs.len() < reg::WINDOW {
                return Err(AttachError::Device("register window too small"));
            }
            windows.push(regs);
        }
        let lowered = (quirks & quirk::LOWER_FREQUENCY != 0).then(|| frequency(&child, None));
        child.enable_memory();
        let tag = cx.dma_tag(slot::constraints())?;
        let timeout = Arc::new(AtomicI32::new(10));
        let mut list = Vec::new();
        for (i, regs) in windows.into_iter().enumerate() {
            let slot = Slot::new(
                regs,
                Arc::new(Kernel::default()),
                Config {
                    name: format!("sdhci_pci{unit}-slot{i}"),
                    quirks,
                    caps: None,
                    detect: Detect::Controller,
                },
                Some(tag.clone()),
                Arc::clone(&timeout),
                cx.sleepable(),
            );
            match slot {
                Ok(slot) => list.push(Watched::new(slot)),
                // The others work without it.
                Err(e) => bus::manager().log(format_args!("sdhci_pci{unit}-slot{i}: {e}")),
            }
        }
        if list.is_empty() {
            if let Some(old) = lowered {
                frequency(&child, Some(old));
            }
            return Err(AttachError::Device("no usable slot"));
        }
        // Only now that each has been reset.
        child.set_bus_master(true);
        let (irq, messages) = match pci::bus::msi_line(cx) {
            Ok((l, m)) => (l, Some(m)),
            Err(_) => (cx.irq(0)?, None),
        };
        Ok(Self {
            slots: list,
            unit,
            timeout,
            irq: SpinLock::new(Some(irq)),
            child,
            lowered,
            _messages: messages,
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        // Taken in its own statement: installing may sleep.
        let line = self.irq.lock().take();
        if let Some(line) = line {
            cx.interrupt(line, Some(intr), None, 0)?;
        }
        let (s, node) = (cx.sleepable(), cx.node());
        watch::sysctls(s, Self::NAME, self.unit, &self.timeout, &self.slots);
        bus::manager().log(format_args!(
            "sdhci_pci{}: {} slot(s) allocated",
            self.unit,
            self.slots.len()
        ));
        for (i, w) in self.slots.iter().enumerate() {
            let name = format!("sdhci_pci{}: slot{i}", self.unit);
            w.start(s, node, &name, watch::IDLE_NS)?;
        }
        Ok(())
    }

    fn stop(&self, cx: &mut StopCx<'_>, _: StopReason) {
        let mut done = true;
        for w in &self.slots {
            done &= w.stop(cx.sleepable());
        }
        self.child.set_bus_master(false);
        if let Some(old) = self.lowered {
            frequency(&self.child, Some(old));
        }
        cx.has_stopped(done, "a slot's reset did not finish");
    }
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<SdhciPci>();

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_information_is_bounded() {
        assert_eq!(slots(0x00), Some((0, 1)));
        assert_eq!(slots(0x51), None);
        assert_eq!(slots(0x50), Some((0, 6)));
        assert_eq!(slots(0x07), None);
        assert_eq!(slots(0x15), None);
    }

    #[test]
    fn known_controllers_are_named() {
        assert_eq!(known(0x1524, 0x0750).unwrap().0, "ENE CB714 SD");
        assert_eq!(known(0x1b36, 0x0007), None);
        assert_eq!(IDS[0].ids(), (Some(0x1180), Some(0x0822)));
        assert_eq!(IDS[KNOWN.len()].ids(), (None, None));
    }
}
