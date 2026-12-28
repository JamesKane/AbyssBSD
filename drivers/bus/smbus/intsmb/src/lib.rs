// SPDX-License-Identifier: BSD-2-Clause
//! `intsmb`: the SMBus controller of AMD's chipsets, from the SB800 to
//! today's processors, which have it on the die. The memory modules'
//! identification EEPROMs and temperature sensors are on it.
//!
//! - It is a PCI function without a BAR. The chipset's power management
//!   registers say whether it is on and where its own registers are
//!   ([`Generation`]).
//! - The controller has no interrupt here, as under FreeBSD: a transfer
//!   sleeps and looks again ([`engine`]).
//! - The driver only does what a caller asks for: attaching sends nothing
//!   on the bus.
//! - Firmware may use the same controller, from ACPI methods or system
//!   management mode. The registers are granted even when ACPI names them,
//!   as FreeBSD takes them.
//!
//! FreeBSD's driver also has the controllers of the Intel PIIX4, the ATI
//! IXP400 and the AMD SB600 and SB700, older than any machine this system
//! runs on.
//!
//! Behavior reference: sys/dev/intpm/intpm.c, sys/dev/amdsbwd/amd_chipset.h.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod engine;

use alloc::string::String;
use alloc::sync::Arc;

use bus::{
    AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, IoGrant, MmioGrant, ResourceError,
    RmanKind, StartCx, StopCx, StopReason,
};
use devtree::ids::PciId;
use regs::Bytes;
use sched::Sleepable;
use smbus::{Address, Host, Reply, Request, SmbError};

use crate::engine::{Registers, reg};

const PCI_IDS: [PciId; 4] = [
    PciId::device(0x1002, 0x4385),
    PciId::device(0x1022, 0x780b),
    PciId::device(0x1022, 0x790b),
    PciId::device(0x1d94, 0x790b),
];

/// The ports of the power management registers: an index and its data
/// (`AMDSB_PMIO_INDEX`).
const PM_PORTS: u16 = 0xcd6;
/// The same registers in memory, and the controller's there
/// (`AMDFCH41_MMIO_ADDR`).
const PM_MEMORY: u64 = 0xfed8_0300;
const SMBUS_MEMORY: u64 = 0xfed8_0a00;

/// SB800: the controller's enable bit and port, 16 bits
/// (`AMDSB8_PM_SMBUS_EN`).
const SB8_SMBUS: u8 = 0x2c;
const SB8_ENABLE: u16 = 0x0001;
const SB8_PORT: u16 = 0xffe0;
/// Later: what is decoded, with the controller's enable bit, and the high
/// byte of its port (`AMDFCH41_PM_DECODE_EN0`).
const DECODE0: u8 = 0x00;
const DECODE0_SMBUS: u8 = 0x10;
const DECODE1: u8 = 0x01;

/// How long the watchdog's driver may have the power management ports, in
/// milliseconds: it holds them while it attaches.
const PORTS_WAIT: u32 = 100;

/// How a chipset says where the controller is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Generation {
    /// SB800, SB900 and the first controller hubs.
    Sb8,
    /// Controller hubs since "Mullins" and "Carrizo".
    Fch41,
    /// Since revision 51h, where the ports may be off: in memory.
    Fch51,
}

/// The generation of the function `device` of `vendor`; none for a chipset
/// this driver does not have.
#[must_use]
pub fn generation(vendor: u16, device: u16, revision: u8) -> Option<Generation> {
    match (vendor, device) {
        (0x1002, 0x4385) => (revision >= 0x40).then_some(Generation::Sb8),
        (0x1022, 0x780b) if revision < 0x41 => Some(Generation::Sb8),
        (0x1022, 0x790b) if revision < 0x49 => Some(Generation::Sb8),
        (0x1022, 0x790b) if revision >= 0x51 => Some(Generation::Fch51),
        (0x1022, 0x780b | 0x790b) | (0x1d94, 0x790b) => Some(Generation::Fch41),
        _ => None,
    }
}

/// Where the controller's registers are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// At this physical address.
    Memory(u64),
    /// At this I/O port.
    Port(u16),
}

/// Where a chipset's controller is, by its power management registers
/// (`pm`, by index); none if it is off.
pub fn locate(g: Generation, pm: impl Fn(u8) -> u8) -> Option<Place> {
    match g {
        Generation::Sb8 => {
            let v = u16::from_le_bytes([pm(SB8_SMBUS), pm(SB8_SMBUS + 1)]);
            (v & SB8_ENABLE != 0).then_some(Place::Port(v & SB8_PORT))
        }
        Generation::Fch41 => (pm(DECODE0) & DECODE0_SMBUS != 0)
            .then(|| Place::Port(u16::from_be_bytes([pm(DECODE1), 0]))),
        Generation::Fch51 => {
            (pm(DECODE0) & DECODE0_SMBUS != 0).then_some(Place::Memory(SMBUS_MEMORY))
        }
    }
}

/// The power management ports, once the watchdog's driver has let them go.
fn pm_ports(cx: &mut AttachCx<'_>) -> Result<IoGrant, ResourceError> {
    for _ in 0..PORTS_WAIT {
        match cx.io_ports_at(PM_PORTS, 2) {
            Err(ResourceError::Claimed) => bus::manager().sleep_ms(cx.sleepable(), 1),
            r => return r,
        }
    }
    cx.io_ports_at(PM_PORTS, 2)
}

/// Asks the chipset where the controller is.
fn find(cx: &mut AttachCx<'_>, g: Generation) -> Result<Option<Place>, ResourceError> {
    if g == Generation::Fch51 {
        let pm = cx.mmio_bytes_at(PM_MEMORY, 2)?;
        return Ok(locate(g, |i| pm.read8(i.into())));
    }
    let pm = pm_ports(cx)?;
    Ok(locate(g, |i| {
        pm.write8(0, i);
        pm.read8(1)
    }))
}

/// The granted registers.
enum Window {
    Memory(MmioGrant<Bytes>),
    Ports(IoGrant),
}

/// They, for a thread that may sleep.
struct Access<'a>(&'a Window, &'a Sleepable);

impl Registers for Access<'_> {
    fn read(&self, offset: u16) -> u8 {
        match self.0 {
            Window::Memory(m) => m.read8(offset.into()),
            Window::Ports(p) => p.read8(offset),
        }
    }
    fn write(&self, offset: u16, v: u8) {
        match self.0 {
            Window::Memory(m) => m.write8(offset.into(), v),
            Window::Ports(p) => p.write8(offset, v),
        }
    }
    fn spin(&self) {
        bus::manager().delay_us(5);
    }
    fn sleep(&self) {
        bus::manager().sleep_ms(self.1, 1);
    }
}

/// The controller. Its bus gives it one transfer at a time.
struct Controller(Window);

impl Host for Controller {
    fn transfer(&self, s: &Sleepable, a: Address, r: &Request) -> Result<Reply, SmbError> {
        engine::transfer(&Access(&self.0, s), a, r)
    }
}

/// `intsmbN`.
pub struct Intsmb {
    ctl: Arc<Controller>,
    place: Place,
}

impl core::fmt::Debug for Intsmb {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Intsmb")
            .field("place", &self.place)
            .finish_non_exhaustive()
    }
}

impl Driver for Intsmb {
    const NAME: &'static str = "intsmb";
    const IDS: Ids = Ids::Pci(&PCI_IDS);

    fn describe(ident: &Ident) -> String {
        match ident {
            Ident::Pci(id, ..) if id.vendor == 0x1002 => "AMD SB600/7xx/8xx/9xx SMBus Controller",
            Ident::Pci(id, ..) if id.vendor == 0x1d94 => "Hygon FCH SMBus Controller",
            _ => "AMD FCH SMBus Controller",
        }
        .into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let Ident::Pci(id, ..) = cx.ident() else {
            return Err(AttachError::Decline);
        };
        let g = generation(id.vendor, id.device, id.revision).ok_or(AttachError::Decline)?;
        let place = find(cx, g)?.ok_or(AttachError::Device("SB8xx/SB9xx/FCH SMBus not enabled"))?;
        let window = match place {
            Place::Memory(base) => Window::Memory(cx.mmio_bytes_at(base, reg::COUNT.into())?),
            Place::Port(0) => return Err(AttachError::Device("the SMBus controller has no port")),
            Place::Port(base) => Window::Ports(cx.io_ports_at(base, reg::COUNT)?),
        };
        Ok(Self {
            ctl: Arc::new(Controller(window)),
            place,
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        let (kind, base) = match self.place {
            Place::Memory(base) => (RmanKind::Memory, base),
            Place::Port(base) => (RmanKind::IoPort, base.into()),
        };
        cx.hold(kind, (base, base + u64::from(reg::COUNT) - 1), None);
        let host: Arc<dyn Host> = Arc::clone(&self.ctl) as Arc<dyn Host>;
        smbus::add_bus(cx, &host);
        Ok(())
    }

    /// Its bus is gone, so nothing is running, and it has no interrupt.
    fn stop(&self, _: &mut StopCx<'_>, _: StopReason) {}
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<Intsmb>();

#[cfg(test)]
mod tests;
