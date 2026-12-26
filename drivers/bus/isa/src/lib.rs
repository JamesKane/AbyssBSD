// SPDX-License-Identifier: BSD-2-Clause
//! The PCI-ISA (LPC) bridge (`isab`) and the ISA bus behind it (`isa`).
//!
//! ISA devices themselves come from ACPI here; what the bus adds is what
//! FreeBSD's identify routines add on chipsets that have them:
//!
//! - the Intel TCO watchdog (`ichwd`), at the TCO registers in the ACPI
//!   PM I/O block, with the chipset's GCS register for its NO_REBOOT bit, or
//!   from the 100 series on where the chipset's SMBus function says;
//! - the AMD FCH watchdog (`amdsbwd`, FCH 41h and later: every Zen
//!   platform), with the PM index/data ports and the two places its
//!   registers can be.
//!
//! Behavior reference: sys/dev/pci/isa_pci.c, sys/isa/isa_common.c,
//! sys/dev/ichwd/ichwd.c and sys/dev/amdsbwd/amdsbwd.c (identify).

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use bus::{
    AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, Resource, StartCx, StopCx, StopReason,
};
use devtree::ids::PciId;
use devtree::matching::Rank;
use ichwd::{Version, v4};
use pci::bus::{Neighbor, PciChild};
use sched::Sleepable;

/// The LPC bridge's configuration: ACPI PM base (bits 15:7), and the root
/// complex base (bits 31:14, bit 0 enable).
const PMBASE: u16 = 0x40;
const RCBA: u16 = 0xf0;
/// The TCO registers in the PM block, and GCS in the root complex block.
const TCO_OFFSET: u16 = 0x60;
const GCS_OFFSET: u64 = 0x3410;

/// `isabN`.
#[derive(Debug)]
pub struct Isab {
    bridge: Arc<PciChild>,
}

impl Driver for Isab {
    const NAME: &'static str = "isab";
    // FreeBSD probes any PCI-ISA bridge at -10000.
    const IDS: Ids = Ids::Pci(&[PciId::subclass(0x06, 0x01).rank(Rank(-10_000))]);

    fn describe(_: &Ident) -> String {
        "PCI-ISA bridge".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let bridge = cx.bus_data_arc::<PciChild>().ok_or(AttachError::Decline)?;
        Ok(Self { bridge })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        cx.add_child(
            Ident::Nexus("isa"),
            Some(Arc::clone(&self.bridge) as _),
            Vec::new(),
        );
        Ok(())
    }

    fn stop(&self, _: &mut StopCx<'_>, _: StopReason) {}
}

/// `isaN`.
#[derive(Debug)]
pub struct Isa {
    bridge: Arc<PciChild>,
}

/// Another function of the chipset, as the watchdog's search reads it.
struct Function(Neighbor);

impl v4::Config for Function {
    fn read32(&self, offset: u16) -> u32 {
        self.0.read32(offset)
    }
    fn write8(&self, offset: u16, v: u8) {
        // Refused only in the header, where the search writes nothing.
        let _ = self.0.write8(offset, v);
    }
}

/// What a chipset's watchdog is added with.
struct Tco {
    desc: &'static str,
    version: Version,
    res: Vec<Resource>,
}

impl Isa {
    /// The TCO watchdog's resources, on Intel chipsets that have one: the
    /// timer's ports, the SMI ports, and the register with NO_REBOOT.
    fn ichwd(&self, s: &Sleepable) -> Option<Tco> {
        let id = self.bridge.function.header.ident;
        if id.vendor != 0x8086 {
            return None;
        }
        let Some((_, desc)) = ichwd::CHIPSETS.iter().find(|(d, _)| *d == id.device) else {
            return self.ichwd_v4(s);
        };
        let pm = self.bridge.read16(PMBASE) & 0xff80;
        if pm == 0 {
            return None;
        }
        let mut res = ports(pm.checked_add(TCO_OFFSET)?, pm + ichwd::SMI_OFFSET);
        let rcba = self.bridge.read32(RCBA);
        if rcba & 1 != 0 {
            res.push(register(u64::from(rcba & !0x3fff) + GCS_OFFSET));
        }
        Some(Tco {
            desc,
            version: Version::V2,
            res,
        })
    }

    /// The same for a chipset known by its SMBus function.
    fn ichwd_v4(&self, s: &Sleepable) -> Option<Tco> {
        let function = |f| Function(self.bridge.neighbor(v4::SLOT, f));
        let smbus = function(v4::SMBUS);
        let chipset = v4::find(&smbus)?;
        let gpio: Vec<(u64, u64)> = bus::manager()
            .acpi_resources(v4::GPIO, s)
            .iter()
            .filter_map(|r| match r {
                Resource::Memory { base, len, .. } => Some((*base, *len)),
                _ => None,
            })
            .collect();
        match v4::place(
            chipset,
            &gpio,
            &smbus,
            &function(v4::SIDEBAND),
            &function(v4::POWER),
        ) {
            Ok(place) => {
                let mut res = ports(place.tco, place.smi);
                res.push(register(place.control));
                Some(Tco {
                    desc: chipset.desc,
                    version: Version::V4,
                    res,
                })
            }
            Err(why) => {
                bus::manager().log(format_args!("isa: no {}: {why}", chipset.desc));
                None
            }
        }
    }
}

/// The watchdog's two port ranges.
fn ports(tco: u16, smi: u16) -> Vec<Resource> {
    alloc::vec![
        Resource::IoPort {
            base: tco,
            len: v4::TCO_LEN,
        },
        Resource::IoPort {
            base: smi,
            len: ichwd::SMI_LEN,
        },
    ]
}

/// One 32-bit register in memory.
fn register(base: u64) -> Resource {
    Resource::Memory {
        base,
        len: 4,
        prefetchable: false,
    }
}

impl Isa {
    /// The FCH watchdog's resources, on AMD (or Hygon) FCH LPC bridges.
    fn amdsbwd(&self) -> Option<(&'static str, Vec<Resource>)> {
        let id = self.bridge.function.header.ident;
        let desc = match (id.vendor, id.device) {
            (0x1022, 0x790e) => "AMD FCH Rev 41h+ Watchdog Timer",
            (0x1d94, 0x790e) => "Hygon FCH Rev 41h+ Watchdog Timer",
            _ => return None,
        };
        let regs = |base| Resource::Memory {
            base,
            len: 8,
            prefetchable: false,
        };
        Some((
            desc,
            alloc::vec![
                Resource::IoPort {
                    base: 0xcd6,
                    len: 2
                },
                regs(amdsbwd::MMIO_WDT),
                regs(amdsbwd::FIXED_WDT),
            ],
        ))
    }
}

impl Driver for Isa {
    const NAME: &'static str = "isa";
    const IDS: Ids = Ids::Nexus(&["isa"]);

    fn describe(_: &Ident) -> String {
        "ISA bus".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let bridge = cx.bus_data_arc::<PciChild>().ok_or(AttachError::Decline)?;
        Ok(Self { bridge })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        if cfg!(target_arch = "x86_64") {
            if let Some(tco) = self.ichwd(cx.sleepable()) {
                cx.add_child(
                    Ident::Child {
                        class: "ichwd",
                        desc: tco.desc,
                    },
                    Some(Arc::new(tco.version)),
                    tco.res,
                );
            }
            if let Some((desc, res)) = self.amdsbwd() {
                cx.add_child(
                    Ident::Child {
                        class: "amdsbwd",
                        desc,
                    },
                    None,
                    res,
                );
            }
        }
        Ok(())
    }

    fn stop(&self, _: &mut StopCx<'_>, _: StopReason) {}
}

/// The declarations for the build's driver table.
pub const ISAB: DriverDecl = DriverDecl::of::<Isab>();
/// See [`ISAB`].
pub const ISA: DriverDecl = DriverDecl::of::<Isa>();
