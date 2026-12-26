// SPDX-License-Identifier: BSD-2-Clause
//! Qualcomm's SC8280XP (docs/drivers/modules.md §10): what its firmware says
//! wrongly, or not at all, in the standard ACPI objects.
//!
//! - The IORT lists the PCIe `SMMUv3` as any other, but Qualcomm's hypervisor
//!   below the OS owns it ([`KEPT_SMMUS`]).
//!
//! Matched by the root table's OEM fields, whose revision is the chip's
//! number: every board with Qualcomm's firmware for this chip.

#![no_std]
#![forbid(unsafe_code)]

use acpi_platform::{FirmwareIdentity, PlatformSource};
use aml::{Host, Interpreter, NodeId};

/// The platform's name in diagnostics.
pub const NAME: &str = "qcom-sc8280xp";

/// The `SMMUv3` the hypervisor owns: the PCIe root complexes'. The
/// devicetree of the same firmware marks it `reserved`, and the hypervisor
/// resets the machine for IOMMU accesses it does not allow
/// (docs/hardware/radxa-dragon-q8b/lessons.md §1).
pub const KEPT_SMMUS: &[u64] = &[0x14f8_0000];

/// The platform, for `kernel/table`.
pub static PLATFORM: Sc8280xp = Sc8280xp;

/// Qualcomm's SC8280XP.
#[derive(Debug)]
pub struct Sc8280xp;

impl Sc8280xp {
    /// Whether `id` is this chip's firmware.
    #[must_use]
    pub fn matches(id: &FirmwareIdentity) -> bool {
        id.oem_id == *b"QCOM  " && id.oem_table_id == *b"QCOMEDK2" && id.oem_revision == 0x8280
    }
}

impl PlatformSource for Sc8280xp {
    fn name(&self) -> &'static str {
        NAME
    }

    fn applies(
        &self,
        id: &FirmwareIdentity,
        _: &mut Interpreter,
        _: &mut dyn Host,
        _: &[NodeId],
    ) -> bool {
        Self::matches(id)
    }

    fn kept_smmus(&self, id: &FirmwareIdentity) -> &'static [u64] {
        if Self::matches(id) { KEPT_SMMUS } else { &[] }
    }
}

#[cfg(test)]
mod tests;
