// SPDX-License-Identifier: BSD-2-Clause
//! `qcom_ipcc`: what the processors of Qualcomm's SoCs reach each other by (ACPI `QCOM06C2`):
//! doorbells, and the shared memory whose items they hand each other.
//!
//! - [`doorbell`]: the inter-processor communication controller, which rings the other
//!   processors and says which of them rang.
//! - [`smem`]: the shared memory ("SMEM"), where the message queues live.
//!
//! Firmware lists the controller's interrupts only. The platform description adds the registers,
//! the shared memory and the one hardware lock that guards it, in that order, and makes the
//! devices that use them depend on this one, so none outlives it.
//!
//! FreeBSD has no driver for it. Behavior reference: OpenBSD's `sys/dev/fdt/{qcipcc,qcsmem,
//! qcmtx}.c` (Patrick Wildt, ISC licence); the clean-room `qcom-sc8280xp` specification (04).

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod doorbell;
pub mod smem;
#[cfg(test)]
mod tests;

use alloc::string::String;
use alloc::sync::Arc;

use bus::{
    AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, IrqLine, MmioGrant, StartCx, StopCx,
    StopReason,
};
use devtree::ids::AcpiId;
use regs::Bytes;
use sched::Sleepable;
use sync::SpinLock;

use doorbell::Doorbells;
use smem::Smem;

/// A mapped window.
pub type Window = MmioGrant<Bytes>;

/// What `qcom_ipcc0` offers the drivers that talk to another processor.
#[derive(Debug)]
pub struct Ipcc {
    /// The doorbells.
    pub doorbells: Doorbells<Window>,
    /// The shared memory.
    pub smem: Smem<Window, Window>,
}

static SERVICE: SpinLock<Option<Arc<Ipcc>>> = SpinLock::new(None);

/// The doorbells and shared memory, while `qcom_ipcc0` is attached. A driver that keeps them
/// must depend on that device.
#[must_use]
pub fn service() -> Option<Arc<Ipcc>> {
    SERVICE.lock().clone()
}

/// `qcom_ipcc0`.
#[derive(Debug)]
pub struct QcomIpcc {
    ipcc: Arc<Ipcc>,
    /// Until `start` installs it.
    line: SpinLock<Option<IrqLine>>,
}

impl QcomIpcc {
    fn interrupt(&self, _: usize, _: &Sleepable) {
        self.ipcc.doorbells.interrupt();
    }
}

impl Driver for QcomIpcc {
    const NAME: &'static str = "qcom_ipcc";
    const IDS: Ids = Ids::Acpi(&[AcpiId::new("QCOM06C2")]);

    fn describe(_: &Ident) -> String {
        "Qualcomm inter-processor communication controller".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let (bells, memory, lock) = (cx.mmio_bytes(0)?, cx.mmio_bytes(1)?, cx.mmio_bytes(2)?);
        if bells.len() < doorbell::SPAN || lock.len() < 4 {
            return Err(AttachError::Device("register window too small"));
        }
        // The first of the four is this system's own; the others are for guests and the like.
        let line = cx.irq(0)?;
        let size = memory.len();
        Ok(Self {
            ipcc: Arc::new(Ipcc {
                doorbells: Doorbells::new(bells),
                smem: Smem::new(memory, size, lock),
            }),
            line: SpinLock::new(Some(line)),
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        let line = self.line.lock().take();
        if let Some(line) = line {
            cx.interrupt(line, None, Some(Self::interrupt), 0)?;
        }
        *SERVICE.lock() = Some(Arc::clone(&self.ipcc));
        Ok(())
    }

    fn stop(&self, _: &mut StopCx<'_>, _: StopReason) {
        let held = SERVICE.lock().take();
        drop(held);
        self.ipcc.doorbells.silence();
    }
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<QcomIpcc>();
