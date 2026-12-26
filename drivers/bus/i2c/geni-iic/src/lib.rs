// SPDX-License-Identifier: BSD-2-Clause
//! `geniiic`: the I2C controller of Qualcomm's GENI serial engines
//! (`QCOM0610` on the SC8280XP, and FreeBSD's `QCOM0C10`).
//!
//! An engine runs the protocol its firmware was loaded with. Firmware leaves
//! that, the clocks and the bus clock set up, and all of it stays.
//!
//! - A transfer is FreeBSD's `iic_msg` array: one command for each message,
//!   and every message but the last holds the bus, so the next begins with a
//!   repeated START.
//! - Data goes through the FIFOs, four bytes to a word, the first lowest.
//! - A transfer sleeps on the engine's interrupt, for a limited time. The
//!   filter turns off what it reports, and the transfer turns on what it
//!   waits for next. Only a write longer than the FIFO is fed by the clock.
//! - A message of no bytes and a 10-bit address are refused.
//! - A command that fails is canceled, or else aborted. Bytes left in the
//!   FIFO after that would go to the next target, so nothing more is sent
//!   while there are any.
//!
//! Differences from FreeBSD's driver, all in docs/overview/deviations.md: a
//! write that nothing acknowledges fails (FreeBSD's returns success), as does
//! the rest of a transfer after a message that failed.
//!
//! - [`engine`]: an engine over its registers.
//!
//! Behavior reference: FreeBSD's sys/dev/iicbus/controller/qcom/geni_iic.c
//! and geni_iic_acpi.c, and OpenBSD's sys/dev/acpi/qciic.c.

#![no_std]
// The tests make a `Sleepable` for the host; the driver has no unsafe code.
#![cfg_attr(not(test), forbid(unsafe_code))]
#![cfg_attr(test, deny(unsafe_code))]

extern crate alloc;

use alloc::string::String;
use alloc::sync::Arc;

use bus::i2c::{I2c, Kernel, Msg, Wait};
use bus::provider::ProviderError;
use bus::{
    AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, IrqLine, MmioGrant, StartCx, StopCx,
    StopReason,
};
use devtree::ids::AcpiId;
use irq::Filter;
use regs::{Bytes, Mmio32};
use sched::{IrqCx, Sleepable};
use sync::SpinLock;

use engine::Engine;

pub mod engine;

/// An engine as an I2C provider.
pub struct Bus<W> {
    engine: Arc<Engine<W>>,
    wait: Arc<dyn Wait>,
}

impl<W> core::fmt::Debug for Bus<W> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.engine.fmt(f)
    }
}

impl<W: Mmio32> Bus<W> {
    /// `engine`, its transfers sleeping on `wait`.
    pub fn new(engine: Arc<Engine<W>>, wait: Arc<dyn Wait>) -> Self {
        Self { engine, wait }
    }
}

impl<W: Mmio32> I2c for Bus<W> {
    fn transfer(&self, s: &Sleepable, msgs: &mut [Msg<'_>]) -> Result<(), ProviderError> {
        self.engine.transfer(&*self.wait, s, msgs)
    }

    fn speed(&self) -> u32 {
        self.engine.speed()
    }
}

/// `geniiicN`.
#[derive(Debug)]
pub struct Geniiic {
    bus: Arc<Bus<MmioGrant<Bytes>>>,
    irq: SpinLock<Option<IrqLine>>,
}

fn intr(d: &Geniiic, _: usize, _: &IrqCx) -> Filter {
    if d.bus.engine.intr() {
        d.bus.wait.wake();
        Filter::Handled
    } else {
        Filter::Stray
    }
}

impl Driver for Geniiic {
    const NAME: &'static str = "geniiic";
    const IDS: Ids = Ids::Acpi(&[AcpiId::new("QCOM0C10"), AcpiId::new("QCOM0610")]);

    fn describe(_: &Ident) -> String {
        "Qualcomm GENI I2C Controller".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let regs = cx.mmio_bytes(0)?;
        if regs.len() < engine::WINDOW {
            return Err(AttachError::Device("register window too small"));
        }
        let irq = cx.irq(0)?;
        let engine = Engine::new(regs).map_err(AttachError::Device)?;
        Ok(Self {
            bus: Arc::new(Bus::new(Arc::new(engine), Arc::new(Kernel::new()))),
            irq: SpinLock::new(Some(irq)),
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        // Taken in its own statement: installing may sleep. Every interrupt
        // is off until a transfer waits for one.
        let line = self.irq.lock().take();
        if let Some(line) = line {
            cx.interrupt(line, Some(intr), None, 0)?;
        }
        cx.provide_i2c(Arc::clone(&self.bus) as Arc<dyn I2c>);
        cx.add_iicbus();
        Ok(())
    }

    fn stop(&self, _: &mut StopCx<'_>, _: StopReason) {
        self.bus.engine.quiet();
    }
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<Geniiic>();

#[cfg(test)]
#[allow(unsafe_code)]
mod tests;
