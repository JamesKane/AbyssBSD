// SPDX-License-Identifier: BSD-2-Clause
//! Qualcomm's SC8280XP (docs/drivers/modules.md §10): what its firmware says
//! wrongly, or not at all, in the standard ACPI objects.
//!
//! - The IORT lists the PCIe `SMMUv3` as any other, but Qualcomm's hypervisor
//!   below the OS owns it. The graphics processor's `SMMUv2` has no power ([`KEPT_SMMUS`]).
//! - No device stands for the temperature sensors: they are the business of
//!   Windows' power engine, `PEP0` ([`TSENS`]). So are the CPUs' clock
//!   ([`EPSS`]) and the votes for the power rails ([`RPMH`]).
//! - The audio DSP's device has an interrupt and no memory ([`ADSP_MEMORY`]), and nothing names
//!   the firmware a board's maker signed for it ([`DRAGON_Q8B`]).
//! - The sound hardware beside the audio DSP has no registers either, nor has the sound chip its
//!   reset ([`SOUND_MEMORY`], [`SOUND_CHIP_RESET`]).
//! - The IORT gives the audio DSP's child two streams on the main `SMMUv2`; the DSP uses one
//!   ([`ADSP_STREAMS`]).
//! - The inter-processor communication controller has interrupts and no registers, and nothing
//!   names the memory the processors share ([`IPCC_MEMORY`]).
//!
//! Matched by the root table's OEM fields, whose revision is the chip's
//! number: every board with Qualcomm's firmware for this chip.

#![no_std]
#![forbid(unsafe_code)]

use acpi_platform::{DeviceProperty, Extracted, FirmwareIdentity, PlatformSource, PropertyValue};
use aml::{Host, Interpreter, NodeId};
use devtree::platform::{
    DeviceLink, DmaStreams, ExtraInterrupt, ExtraMemory, FirmwareAgent, GpioLine,
};

/// The platform's name in diagnostics.
pub const NAME: &str = "qcom-sc8280xp";

/// The `SMMUv3` the hypervisor owns: the PCIe root complexes'. The
/// devicetree of the same firmware marks it `reserved`, and the hypervisor
/// resets the machine for IOMMU accesses it does not allow
/// (docs/hardware/radxa-dragon-q8b/lessons.md §1). And the graphics
/// processor's `SMMUv2`, which is in a power domain that firmware leaves off:
/// an access would reset the machine (docs/hardware/radxa-dragon-q8b/gpu-display.md §3.1).
pub const KEPT_SMMUS: &[u64] = &[0x14f8_0000, 0x3da_0000];

/// A temperature sensor controller: its sensors' registers, then its
/// configuration's.
const fn tsens(windows: &'static [(u64, u64)]) -> FirmwareAgent {
    FirmwareAgent {
        class: "tsens",
        desc: "Qualcomm TSENS temperature sensors",
        windows,
    }
}

/// The four temperature sensor controllers, by the numbers the sensors' names
/// follow (docs/hardware/radxa-dragon-q8b/power-thermal-idle.md §2). Their
/// addresses are the devicetree's of the same firmware.
pub const TSENS: [FirmwareAgent; 4] = [
    tsens(&[(0x0c26_3000, 0x200), (0x0c22_2000, 8)]),
    tsens(&[(0x0c26_5000, 0x200), (0x0c22_3000, 8)]),
    tsens(&[(0x0c25_1000, 0x200), (0x0c22_4000, 8)]),
    tsens(&[(0x0c25_2000, 0x200), (0x0c22_5000, 8)]),
];

/// The CPU frequency control of a group of cores.
const fn epss(windows: &'static [(u64, u64)]) -> FirmwareAgent {
    FirmwareAgent {
        class: "epss",
        desc: "Qualcomm EPSS CPU frequency control",
        windows,
    }
}

/// The two groups' frequency controls: CPUs 0 to 3, then 4 to 7
/// (docs/hardware/radxa-dragon-q8b/power-thermal-idle.md §1).
pub const EPSS: [FirmwareAgent; 2] = [
    epss(&[(0x1859_1000, 0x1000)]),
    epss(&[(0x1859_2000, 0x1000)]),
];

/// The power manager's coordinator: the registers of the voter the operating system is, the
/// third of the devicetree's `rsc@18200000`.
pub const RPMH: FirmwareAgent = FirmwareAgent {
    class: "rpmh",
    desc: "Qualcomm RPMh power manager votes",
    windows: &[(0x1822_0000, 0x1_0000)],
};

/// The audio DSP's `_HID`.
pub const ADSP_HID: &str = "QCOM061B";

/// The memory the UEFI map reserves for the audio DSP, base and length: the devicetree's
/// `adsp-region` of the same firmware.
pub const ADSP_MEMORY: (u64, u64) = (0x86c0_0000, 0x200_0000);

/// The sound hardware beside the audio DSP that playback through the sound chip needs, base,
/// length and what it is, in the order `qcom_lpass` takes them: the devicetree's `rxmacro`, `swr1`,
/// `txmacro`, `swr2`, `vamacro`, and of `lpass_audiocc`, `lpasscc` and `lpass_tlmm` what those need.
/// An access hangs the machine unless the DSP was asked for its power.
pub const SOUND_MEMORY: [(u64, u64, &str); 9] = [
    (0x0320_0000, 0x1000, "the playback block"),
    (0x0321_0000, 0x2000, "the playback block's SoundWire link"),
    (0x0322_0000, 0x1000, "the recording block"),
    (0x032a_90a0, 4, "the reset of the playback block's link"),
    (0x0333_0000, 0x2000, "the recording block's SoundWire link"),
    (0x0337_0000, 0x1000, "the voice block"),
    (0x033c_0000, 0x2_0000, "the sound hardware's pins"),
    (0x033e_c010, 4, "the reset of the recording block's link"),
    (
        0x0355_a000,
        4,
        "the slew rates of the sound hardware's pins",
    ),
];

/// The graphics processor, with the display and the video codec in the same device.
pub const GPU_HID: &str = "QCOM0636";

/// The fault interrupts of the graphics SMMU's first two context banks, the graphics core's and
/// its management unit's, which the IORT gives the SMMU and not the device that programs it.
/// Edges.
pub const GPU_SMMU_FAULTS: [u32; 2] = [712, 713];

/// The memory set aside for the graphics processor's zap shader, the signed image it runs to
/// leave its secure mode (`gpu-mem` of the SoC's reserved memory; Adreno 690 specification 03
/// §7). The driver finds it after the ten resources firmware gives the device.
pub const GPU_ZAP_MEMORY: (u64, u64) = (0x8bf0_0000, 0x2000);

/// The interrupt by which the sound chip asks for the clock of the recording block's link while
/// that is stopped: the second one of the devicetree's `swr2`, SPI 520.
pub const SOUND_WAKE: u32 = 32 + 520;

/// The pin controller's `_HID`, and its pin that holds the sound chip in reset while low: the
/// devicetree's `reset-gpios`.
pub const TLMM_HID: &str = "QCOM060C";
pub const SOUND_CHIP_RESET: u32 = 106;

/// The main `SMMUv2`.
pub const MAIN_SMMU: u64 = 0x1500_0000;

/// The stream of the audio DSP's accesses to sound buffers, matched whole: the devicetree's
/// `iommus` of the same firmware. The hypervisor resets the machine for other pairs of stream
/// and mask than those (docs/hardware/radxa-dragon-q8b/lessons.md §1).
pub const ADSP_STREAMS: &[u32] = &[0xc01];

/// The streams of the video codec, each with the mask of the bits not compared in its high half:
/// the devicetree's `iommus` of the same firmware, `0x2a00` and `0x2a07`, both under the mask
/// `0x400`. The codec's own processor and its engines use the first, its firmware the second,
/// and both see one address space.
pub const VIDEO_STREAMS: &[u32] = &[0x0400_2a00, 0x0400_2a07];

/// Bus addresses the video codec cannot use: the secure world keeps those below `0x2580_0000`
/// for protected content, and the codec reaches none from `0xe000_0000` on (Iris specification
/// 01 §4.2).
pub const VIDEO_UNUSABLE: &[(u64, u64)] = &[(0, 0x2580_0000), (0xe000_0000, 0xf_2000_0000)];

/// The memory set aside for the video codec's firmware (`pil_video_mem` of the SoC's reserved
/// memory). The driver finds it after the zap shader's.
pub const VIDEO_MEMORY: (u64, u64) = (0x8c60_0000, 0x70_0000);

/// The inter-processor communication controller's `_HID`.
pub const IPCC_HID: &str = "QCOM06C2";

/// What its driver needs, base, length and why: its own registers, the memory the processors
/// share, which the UEFI map reserves, and the one of the hardware's locks that guards it (the
/// devicetree's `ipcc`, `smem-region` and `hwlock` 3).
pub const IPCC_MEMORY: [(u64, u64, &str); 3] = [
    (
        0x0040_8000,
        0x1000,
        "its registers, which its _CRS leaves out",
    ),
    (0x8090_0000, 0x20_0000, "the memory the processors share"),
    (
        0x01f4_3000,
        4,
        "the lock of the memory the processors share",
    ),
];

/// The Radxa Dragon Q8B's (SMBIOS maker and product) audio DSP firmware, by its name in
/// linux-firmware. Radxa's own image, which also runs the board's fan.
pub const DRAGON_Q8B: &[DeviceProperty] = &[
    DeviceProperty {
        hid: ADSP_HID,
        name: "firmware-name",
        value: PropertyValue::String("qcom/sc8280xp/radxa/dragon-q8b/qcadsp8280.mbn"),
        why: "no _DSD names the firmware signed for the board",
    },
    // The board's secure world takes the zap shader signed for the ThinkPad X13s.
    DeviceProperty {
        hid: GPU_HID,
        name: "firmware-name",
        value: PropertyValue::String("qcom/sc8280xp/LENOVO/21BX/qcdxkmsuc8280.mbn"),
        why: "no _DSD names the zap shader signed for the board",
    },
];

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

    fn extract(&self, i: &mut Interpreter, h: &mut dyn Host, devices: &[NodeId]) -> Extracted {
        let mut x = Extracted::default();
        x.description.agents.extend(TSENS);
        x.description.agents.extend(EPSS);
        x.description.agents.push(RPMH);
        let mut find = |hid| {
            let mut all = devices.iter().copied();
            all.find(|&d| i.hid(d, h).ok().flatten().as_deref() == Some(hid))
        };
        let (adsp, ipcc, tlmm) = (find(ADSP_HID), find(IPCC_HID), find(TLMM_HID));
        if let Some(device) = ipcc {
            for (base, len, why) in IPCC_MEMORY {
                x.description.extra_memory.push(ExtraMemory {
                    device,
                    base,
                    len,
                    why,
                });
            }
            // The DSP's message link is made of both.
            x.description.links.extend(adsp.map(|consumer| DeviceLink {
                supplier: device,
                consumer,
            }));
        }
        if let Some(device) = find(GPU_HID) {
            for gsi in GPU_SMMU_FAULTS {
                x.description.extra_interrupts.push(ExtraInterrupt {
                    device,
                    gsi,
                    why: "a fault interrupt of the graphics SMMU, which the graphics driver programs",
                });
            }
            x.description.extra_memory.push(ExtraMemory {
                device,
                base: GPU_ZAP_MEMORY.0,
                len: GPU_ZAP_MEMORY.1,
                why: "the memory of the graphics processor's zap shader, which its _CRS leaves out",
            });
            x.description.extra_memory.push(ExtraMemory {
                device,
                base: VIDEO_MEMORY.0,
                len: VIDEO_MEMORY.1,
                why: "the memory of the video codec's firmware, which its _CRS leaves out",
            });
            // The graphics processor's own memory goes through its own SMMU, and the display's
            // stream firmware lets pass: the device's driver asks for physical addresses for
            // those, and for translation for the codec alone.
            x.description.dma_streams.push(DmaStreams {
                device,
                unit: MAIN_SMMU,
                streams: VIDEO_STREAMS,
                reserved: VIDEO_UNUSABLE,
                coherent: true,
                why: "the video codec's streams, which the IORT does not give the device",
            });
        }
        if let Some(device) = adsp {
            x.description.extra_memory.push(ExtraMemory {
                device,
                base: ADSP_MEMORY.0,
                len: ADSP_MEMORY.1,
                why: "the audio DSP's memory, which its _CRS leaves out",
            });
            for (base, len, why) in SOUND_MEMORY {
                x.description.extra_memory.push(ExtraMemory {
                    device,
                    base,
                    len,
                    why,
                });
            }
            x.description.extra_interrupts.push(ExtraInterrupt {
                device,
                gsi: SOUND_WAKE,
                why: "the sound chip's wake-up line, which no object names",
            });
            x.description
                .gpio_lines
                .extend(tlmm.map(|controller| GpioLine {
                    consumer: device,
                    controller,
                    pin: SOUND_CHIP_RESET,
                    why: "the sound chip's reset, which no object names",
                }));
            x.description.dma_streams.push(DmaStreams {
                device,
                unit: MAIN_SMMU,
                streams: ADSP_STREAMS,
                reserved: &[],
                // As the IORT says of its child, ADCM.
                coherent: false,
                why: "the IORT also lists a stream the hypervisor may refuse",
            });
        }
        x
    }

    fn properties(&self, id: &FirmwareIdentity) -> &'static [DeviceProperty] {
        let radxa = id.system.maker == "Radxa Computer Co., Ltd.";
        if Self::matches(id) && radxa && id.system.product == "Radxa Dragon Q8B" {
            DRAGON_Q8B
        } else {
            &[]
        }
    }

    fn kept_smmus(&self, id: &FirmwareIdentity) -> &'static [u64] {
        if Self::matches(id) { KEPT_SMMUS } else { &[] }
    }
}

#[cfg(test)]
mod tests;
