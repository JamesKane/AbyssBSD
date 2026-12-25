// SPDX-License-Identifier: BSD-2-Clause
//! The CIX Sky1 platform (docs/drivers/modules.md §10): what its firmware says outside the
//! standard ACPI objects.
//!
//! - Its lookup tables (`CLKT`, `RSTL`, `RSNL`, `DLKL`, `RSVL`), present
//!   when a `CIXA1019` device is ([`tables`]).
//! - The `_DSD` reference properties its firmware uses that are not
//!   generic devicetree names: CIX's and Cadence's vendor bindings, and
//!   the unprefixed names its drivers' bindings use.
//!
//! - The ranges two devices' `_CRS` give on purpose: the SCMI shared
//!   memory inside its mailbox's window.
//!
//! No other corrections yet: they come with the drivers that need them.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use acpi_platform::{Extracted, FirmwareIdentity, PlatformSource};
use aml::{Host, Interpreter, NodeId};
use devtree::graph::EdgeKind;
use devtree::platform::{DomainSupplier, PowerStep};

pub mod tables;

/// The platform's name in diagnostics and edge origins.
pub const NAME: &str = "cix-sky1";

/// The Sky1's vendor `_DSD` reference properties, by the devicetree
/// meaning of the bindings firmware borrowed them from.
const REFERENCES: &[(&str, EdgeKind)] = &[
    // Register blocks leased from another device: CRUs, syscons, FCH
    // and audio subsystem control.
    ("uartclk", EdgeKind::Required),
    ("cru-ctrl", EdgeKind::Required),
    ("cdns,cru-ctrl", EdgeKind::Required),
    ("audss_cru", EdgeKind::Required),
    ("sky1,fch_cru", EdgeKind::Required),
    ("cix,hw", EdgeKind::Required),
    ("cix,usb_syscon", EdgeKind::Required),
    ("cix,usbphy_syscon", EdgeKind::Required),
    ("cix,gmac-ctrl", EdgeKind::Required),
    ("cix,dsp-ctrl", EdgeKind::Required),
    ("arm,remote-ctrl", EdgeKind::Required),
    // PHYs a controller drives.
    ("dp_phy", EdgeKind::Required),
    ("cdns,pcie-phy", EdgeKind::Required),
    ("cdnsp,usb3-phy", EdgeKind::Required),
    // Things a device works without, and is told of when they appear.
    // The GPU's memory managers and thermal zone (Arm's kbase driver's names): panthor uses
    // neither manager (protected mode is not used; panthor specification 11 §11.4), and no
    // driver serves them, so a required edge would keep the GPU waiting.
    ("physical-memory-group-manager", EdgeKind::Optional),
    ("protected-memory-allocator", EdgeKind::Optional),
    ("tzgt", EdgeKind::Optional),
    ("edp-panel", EdgeKind::Optional),
    ("isp-src", EdgeKind::Optional),
    ("actuator-src", EdgeKind::Optional),
];

/// Devices whose memory lies inside another device's window by design,
/// by `_HID` (docs/drivers/model.md §8.1).
pub(crate) const SHARED: &[(&str, &str)] = &[
    (
        "CIXHA004",
        "SCMI tx shared memory: the AP-to-PM mailbox's 32 message registers (MBX6)",
    ),
    (
        "CIXHA005",
        "SCMI rx shared memory: the PM-to-AP mailbox's 32 message registers (MBX7)",
    ),
];

/// Memory a device's driver needs that its `_CRS` leaves out, by `_HID`: base,
/// length, and why.
pub const EXTRA_MEMORY: &[(&str, u64, u64, &str)] = &[(
    "CIXH6061",
    0x0700_0000,
    0x2000,
    "audio RCSU: the clock controller sets its address remap (0x34) and bus timeout (0x1000) \
     at bring-up (sky1-audio 00 §0.5); no device's _CRS lists it",
)];

/// The SCMI power-domain agent in Trusted Firmware (Sky1 SoC specification 01 §1.3): reached by
/// SMC, with its shared memory in memory the UEFI map reserves. No ACPI device stands for it.
pub const PD_AGENT: devtree::platform::FirmwareAgent = devtree::platform::FirmwareAgent {
    class: "sky1_pd",
    desc: "CIX Sky1 SCMI power domains (Trusted Firmware)",
    base: 0x8438_0000,
    len: 128,
};

/// Devices that need an agent's power domain on before their registers may be touched, and
/// none of their own AML switches it (Sky1 SoC specification 01 §1.3.3; panthor 11 §11.5): by
/// `_HID`, the name the driver asks for, and the domain.
pub const POWER_DOMAINS: &[(&str, &str, u32)] = &[("CIXH5000", "gpu", 21)];

/// The device whose power resource is the GPU's second supply (`\\_SB.GPUP`): the RCSU's power
/// gates, and the repair of the memories behind them.
const GPU_SUPPLY: &str = "CIXH5001";

/// The GPU's supplies in order (panthor specification 11 §11.5, with the power resource where
/// VectraOS has run it on this board: after the clocks and before the reset). `gpu_rcsu_reset` is
/// not among them: it clears what `_ON` sets, and the GPU's accesses then end in an SError.
const GPU_POWER: &[PowerStep] = &[
    PowerStep::Domain("gpu"),
    PowerStep::Clock {
        name: "gpu_clk_core",
        optional: false,
    },
    PowerStep::Clock {
        name: "gpu_clk_stacks",
        optional: true,
    },
    PowerStep::Clock {
        name: "gpu_clk_200M",
        optional: true,
    },
    PowerStep::Clock {
        name: "gpu_clk_400M",
        optional: true,
    },
    PowerStep::Domain("supply"),
    PowerStep::Pulse {
        name: "gpu_reset",
        hold_us: 20,
        optional: true,
    },
];

/// The platform.
#[derive(Debug)]
pub struct CixSky1;

impl PlatformSource for CixSky1 {
    fn name(&self) -> &'static str {
        NAME
    }

    /// A present `CIXA1019` says the lookup tables are there.
    fn applies(
        &self,
        _: &FirmwareIdentity,
        interp: &mut Interpreter,
        host: &mut dyn Host,
        devices: &[NodeId],
    ) -> bool {
        tables::find_hid(interp, host, devices, tables::TABLES_HID).is_some()
    }

    fn extract(
        &self,
        interp: &mut Interpreter,
        host: &mut dyn Host,
        devices: &[NodeId],
    ) -> Extracted {
        let mut x = tables::extract(interp, host, devices);
        for &(hid, why) in SHARED {
            if let Some(device) = tables::find_hid(interp, host, devices, hid) {
                x.description
                    .shared
                    .push(devtree::platform::SharedRange { device, why });
            }
        }
        // Two `CIXHA018` windows lie inside a reset controller's: the FCH
        // CRU (`CRU0`, unit 4) is the S5 reset controller's whole window,
        // and the USB-C PHY's (`UCRU`, unit 2) is `0x9C..0x11C` of the FCH
        // reset controller's. Their clients lease fields of them.
        for &d in devices {
            if interp.hid(d, host).ok().flatten().as_deref() != Some("CIXHA018") {
                continue;
            }
            let why = match interp.uid(d, host) {
                Ok(Some(aml::Uid::Integer(4))) => {
                    "FCH CRU: the same 4 KiB as the S5 reset controller (RST0); clients lease fields"
                }
                Ok(Some(aml::Uid::Integer(2))) => {
                    "USB-C PHY CRU: inside the FCH reset controller's window (RST1); clients lease fields"
                }
                Ok(Some(aml::Uid::Integer(0))) => {
                    "audio CRU: the 64 KiB window the audio devices also use; clients lease fields"
                }
                _ => continue,
            };
            x.description
                .shared
                .push(devtree::platform::SharedRange { device: d, why });
        }
        for &(hid, base, len, why) in EXTRA_MEMORY {
            if let Some(device) = tables::find_hid(interp, host, devices, hid) {
                x.description
                    .extra_memory
                    .push(devtree::platform::ExtraMemory {
                        device,
                        base,
                        len,
                        why,
                    });
            }
        }
        let mut agent_used = false;
        for &(hid, name, id) in POWER_DOMAINS {
            if let Some(consumer) = tables::find_hid(interp, host, devices, hid) {
                x.description
                    .power_domains
                    .push(devtree::platform::PowerDomainLine {
                        consumer,
                        name: Some(alloc::string::String::from(name)),
                        supplier: DomainSupplier::Agent(PD_AGENT.class),
                        id,
                    });
                agent_used = true;
            }
        }
        if agent_used {
            x.description.agents.push(PD_AGENT);
        }
        if let (Some(consumer), Some(supply)) = (
            tables::find_hid(interp, host, devices, "CIXH5000"),
            tables::find_hid(interp, host, devices, GPU_SUPPLY),
        ) {
            x.description
                .power_domains
                .push(devtree::platform::PowerDomainLine {
                    consumer,
                    name: Some(alloc::string::String::from("supply")),
                    supplier: DomainSupplier::Device(supply),
                    id: 0,
                });
            x.description
                .power_sequences
                .push(devtree::platform::PowerSequence {
                    consumer,
                    steps: GPU_POWER,
                    why: "panthor specification 11 §11.5; the Orange Pi 6 Plus",
                });
        }
        x
    }

    fn register_windows(&self) -> &'static [&'static str] {
        &[
            "cix,usbphy_syscon",
            "cix,usb_syscon",
            "cix,gmac-ctrl",
            "cix,dsp-ctrl",
            "sky1,fch_cru",
            "audss_cru",
            "cru-ctrl",
            "cdns,cru-ctrl",
        ]
    }

    fn reference_kinds(&self) -> &'static [(&'static str, EdgeKind)] {
        REFERENCES
    }
}

/// The platform, for `kernel/table`'s list.
pub static PLATFORM: CixSky1 = CixSky1;

#[cfg(test)]
mod tests;
