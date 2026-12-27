// SPDX-License-Identifier: BSD-2-Clause
//! Arm's second System Memory Management Unit architecture, as its MMU-500 implements it. The
//! driver identifies the unit and shows how firmware left it (`dev.smmuv2.N.state`). It translates
//! nothing, and has no way to write a register: the one such unit in use, the Qualcomm SC8280XP's,
//! is policed by a hypervisor that resets the machine for a write it does not allow
//! (docs/hardware/radxa-dragon-q8b/lessons.md §1).
//!
//! Attaching reads the identification registers only; the rest is read when asked for.
//!
//! Behavior reference: Arm IHI 0062 (SMMUv2); OpenBSD's sys/arch/arm64/dev/smmu.c for what an
//! MMU-500 needs. FreeBSD has no driver for it.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod hw;

use alloc::string::String;
use alloc::sync::Arc;

use abi::errno::Errno;
use abi::sysctl::{ctlflag, ctltype};
use acpi_tables::iort::SmmuV2;
use bus::{
    AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, MmioGrant, StartCx, StopCx, StopReason,
};
use regs::Bytes;
use sysctl::Number;

use crate::hw::{Features, Registers};

struct Window(MmioGrant<Bytes>);

impl Registers for Window {
    fn read(&self, at: usize) -> u32 {
        self.0.read32(at)
    }
    fn span(&self) -> usize {
        self.0.len()
    }
}

/// `smmuv2N`.
pub struct Unit {
    regs: Arc<Window>,
    features: Features,
    unit: u32,
}

impl core::fmt::Debug for Unit {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Unit")
            .field("features", &self.features)
            .finish_non_exhaustive()
    }
}

impl Driver for Unit {
    const NAME: &'static str = "smmuv2";
    const IDS: Ids = Ids::Nexus(&["smmuv2"]);

    fn describe(_: &Ident) -> String {
        "ARM MMU-500 System Memory Management Unit".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let model = cx.bus_data::<SmmuV2>().ok_or(AttachError::Decline)?.model;
        if model != SmmuV2::MODEL_MMU500 {
            return Err(AttachError::Decline);
        }
        let regs = Window(cx.mmio_bytes(0)?);
        let features = Features::read(&regs).map_err(AttachError::Device)?;
        Ok(Self {
            regs: Arc::new(regs),
            features,
            unit: cx.unit(),
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        let (s, unit, f) = (cx.sleepable(), self.unit, self.features);
        let m = bus::manager();
        m.log(format_args!(
            "smmuv2{unit}: {} context banks, {} stream matches, {}-bit input, {}-bit output; \
             not translating",
            f.banks, f.matches, f.input_bits, f.output_bits
        ));
        m.sysctl(s, &mut |t| {
            let Some(node) = bus::device_node(t, Self::NAME, unit) else {
                return;
            };
            let regs = Arc::clone(&self.regs);
            let _ = t.add_query(
                node,
                Number::Auto,
                "state",
                "The unit's streams and the context banks they use",
                ctltype::STRING | ctlflag::RD | ctlflag::MPSAFE,
                "A",
                Arc::new(move |written, out| {
                    if written.is_some() {
                        return Err(Errno::EPERM);
                    }
                    out.extend_from_slice(hw::state(&*regs, &f).as_bytes());
                    out.push(0);
                    Ok(())
                }),
            );
        });
        Ok(())
    }

    fn stop(&self, _: &mut StopCx<'_>, _: StopReason) {}
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<Unit>();

#[cfg(test)]
mod tests;
