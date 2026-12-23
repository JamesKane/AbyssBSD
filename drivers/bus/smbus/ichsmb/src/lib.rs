// SPDX-License-Identifier: BSD-2-Clause
//! `ichsmb`: the SMBus controller in Intel's chipsets, from the first ICH
//! to today's. On a PC the memory modules' identification EEPROMs are on
//! it, and often a clock generator and sensors.
//!
//! - The registers are byte-wide I/O ports; [`engine`] has the transfers.
//!   Each sleeps on the controller's interrupt, an ordinary PCI line that
//!   may be shared, for at most a quarter of a second, as FreeBSD's does.
//! - The driver only does what a caller asks for: attaching sends nothing
//!   on the bus.
//! - Firmware may use the same controller, from ACPI methods or system
//!   management mode. The ports are granted even when ACPI names them, as
//!   FreeBSD takes them.
//! - The host configuration register keeps the bits this driver does not
//!   own, where FreeBSD writes them zero: one of them is the lock against
//!   writing the memory modules' EEPROMs.
//!
//! Behavior reference: sys/dev/ichsmb/ichsmb_pci.c, ichsmb.c.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod engine;

use alloc::string::String;
use alloc::sync::Arc;

use bus::{
    AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, IoGrant, IrqLine, StartCx, StopCx,
    StopReason,
};
use devtree::ids::PciId;
use irq::Filter;
use pci::bus::PciChild;
use sched::{IrqCx, Sleepable, WaitQueue};
use smbus::{Address, Host, Reply, Request, SmbError};
use sync::SpinLock;

use crate::engine::{Engine, Event, Ports, reg};

/// The host configuration register, in configuration space.
const HOSTC: u16 = 0x40;
/// `HOSTC`: the controller is on.
const HOSTC_ENABLE: u8 = 0x01;
/// `HOSTC`: interrupt through system management mode.
const HOSTC_SMI: u8 = 0x02;
/// `HOSTC`: speak I2C where the two differ.
const HOSTC_I2C: u8 = 0x04;

/// How long a transfer may take (`hz / 4`).
const TIMEOUT_NS: u64 = 250_000_000;
/// How long a killed one gets to stop.
const KILL_MS: u64 = 1;

/// A controller FreeBSD knows: its device ID, its name, and whether it has
/// the 32-byte block buffer.
type Known = (u16, &'static str, bool);

const KNOWN: [Known; 54] = [
    (0x2413, "82801AA (ICH)", false),
    (0x2423, "82801AB (ICH0)", false),
    (0x2443, "82801BA (ICH2)", false),
    (0x2483, "82801CA (ICH3)", false),
    (0x24c3, "82801DC (ICH4)", true),
    (0x24d3, "82801EB (ICH5)", true),
    (0x266a, "82801FB (ICH6)", true),
    (0x27da, "82801GB (ICH7)", true),
    (0x283e, "82801H (ICH8)", true),
    (0x2930, "82801I (ICH9)", true),
    (0x5032, "EP80579", true),
    (0x3a30, "82801JI (ICH10)", true),
    (0x3a60, "82801JD (ICH10)", true),
    (0x3b30, "PCH", true),
    (0x25a4, "6300ESB (ICH)", true),
    (0x269b, "631xESB/6321ESB (ESB2)", true),
    (0x2330, "DH89xxCC", true),
    (0x1d22, "Patsburg", true),
    (0x1c22, "Cougar Point", true),
    (0x1e22, "Panther Point", true),
    (0x1f3c, "Avoton", true),
    (0x8c22, "Lynx Point", true),
    (0x9c22, "Lynx Point-LP", true),
    (0x8ca2, "Wildcat Point", true),
    (0x9ca2, "Wildcat Point-LP", true),
    (0x0f12, "Baytrail", true),
    (0x2292, "Braswell", true),
    (0x23b0, "Coleto Creek", true),
    (0x8d22, "Wellsburg", true),
    (0xa123, "Sunrise Point-H", true),
    (0x9d23, "Sunrise Point-LP", true),
    (0x19df, "Denverton", true),
    (0x5ad4, "Broxton", true),
    (0xa1a3, "Lewisburg", true),
    (0xa223, "Lewisburg", true),
    (0xa2a3, "Kaby Lake", true),
    (0xa323, "Cannon Lake", true),
    (0x02a3, "Comet Lake", true),
    (0x06a3, "Comet Lake", true),
    (0xa0a3, "Tiger Lake", true),
    (0x43a3, "Tiger Lake", true),
    (0x4b23, "Elkhart Lake", true),
    (0x31d4, "Gemini Lake", true),
    (0x18df, "Cedar Fork", false),
    (0x34a3, "Ice Lake-LP", false),
    (0x38a3, "Ice Lake-N", false),
    (0x7aa3, "Alder Lake", true),
    (0x51a3, "Alder Lake", true),
    (0x54a3, "Alder Lake", true),
    (0x7a23, "Raptor Lake", false),
    (0x7e22, "Meteor Lake", true),
    (0x7f23, "Meteor Lake", true),
    (0xae22, "Meteor Lake", true),
    (0xe422, "Panther Lake", true),
];

const PCI_IDS: [PciId; KNOWN.len()] = {
    let mut ids = [PciId::device(0x8086, 0); KNOWN.len()];
    let mut i = 0;
    while i < KNOWN.len() {
        ids[i] = PciId::device(0x8086, KNOWN[i].0);
        i += 1;
    }
    ids
};

fn known(ident: &Ident) -> Option<&'static Known> {
    let Ident::Pci(id, ..) = ident else {
        return None;
    };
    KNOWN.iter().find(|k| k.0 == id.device)
}

/// The host configuration to run with, from what firmware left.
const fn host_configuration(v: u8) -> u8 {
    v & !(HOSTC_SMI | HOSTC_I2C) | HOSTC_ENABLE
}

/// The granted ports.
struct Registers(IoGrant);

impl Ports for Registers {
    fn read(&self, offset: u16) -> u8 {
        self.0.read8(offset)
    }
    fn write(&self, offset: u16, v: u8) {
        self.0.write8(offset, v);
    }
}

/// What transfers and the interrupt share.
struct Controller {
    unit: u32,
    ports: Registers,
    engine: SpinLock<Engine>,
    done: WaitQueue,
}

impl Host for Controller {
    fn transfer(&self, s: &Sleepable, a: Address, r: &Request) -> Result<Reply, SmbError> {
        self.engine.lock().start(&self.ports, a, r)?;
        let m = bus::manager();
        m.wait_timeout(
            s,
            &self.done,
            &mut || self.engine.lock().finished(),
            TIMEOUT_NS,
        );
        let mut e = self.engine.lock();
        if e.finished() {
            return e.take();
        }
        let status = self.ports.read(reg::STATUS);
        e.kill(&self.ports);
        drop(e);
        m.sleep_ms(s, KILL_MS);
        self.engine.lock().killed(&self.ports);
        m.log(format_args!(
            "ichsmb{}: device timeout, status=0x{status:02x}",
            self.unit
        ));
        Err(SmbError::Timeout)
    }
}

/// `ichsmbN`.
pub struct Ichsmb {
    ctl: Arc<Controller>,
    line: SpinLock<Option<IrqLine>>,
}

impl core::fmt::Debug for Ichsmb {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Ichsmb").finish_non_exhaustive()
    }
}

fn intr(d: &Ichsmb, _: usize, _: &IrqCx) -> Filter {
    let event = d.ctl.engine.lock().interrupt(&d.ctl.ports);
    match event {
        Event::Stray => Filter::Stray,
        Event::Progress => Filter::Handled,
        Event::Finished => {
            d.ctl.done.wake_all();
            Filter::Handled
        }
    }
}

impl Driver for Ichsmb {
    const NAME: &'static str = "ichsmb";
    const IDS: Ids = Ids::Pci(&PCI_IDS);

    fn describe(ident: &Ident) -> String {
        let name = known(ident).map_or("", |k| k.1);
        alloc::format!("Intel {name} SMBus controller")
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let buffer = known(cx.ident()).ok_or(AttachError::Decline)?.2;
        let child = cx.bus_data_arc::<PciChild>().ok_or(AttachError::Decline)?;
        let ports = cx.io_ports_shared(0)?;
        if ports.len() <= reg::AUX_CONTROL {
            return Err(AttachError::Device("register window too small"));
        }
        let line = cx.irq(0)?;
        child.enable_io();
        child
            .write8(HOSTC, host_configuration(child.read8(HOSTC)))
            .map_err(|_| AttachError::Device("can't enable the controller"))?;
        let ports = Registers(ports);
        let mut engine = Engine::new(buffer);
        engine.reset(&ports);
        Ok(Self {
            ctl: Arc::new(Controller {
                unit: cx.unit(),
                ports,
                engine: SpinLock::new(engine),
                done: WaitQueue::new(),
            }),
            line: SpinLock::new(Some(line)),
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        // Taken in its own statement: installing may sleep.
        let line = self.line.lock().take();
        if let Some(line) = line {
            cx.interrupt(line, Some(intr), None, 0)?;
        }
        let host: Arc<dyn Host> = Arc::clone(&self.ctl) as Arc<dyn Host>;
        smbus::add_bus(cx, &host);
        Ok(())
    }

    /// Its bus is gone, so nothing is running: no more interrupts.
    fn stop(&self, _: &mut StopCx<'_>, _: StopReason) {
        self.ctl.ports.write(reg::CONTROL, 0);
    }
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<Ichsmb>();

#[cfg(test)]
mod tests;
