// SPDX-License-Identifier: BSD-2-Clause
//! The platform against the Radxa Dragon Q8B's own tables.

extern crate std;

use std::format;
use std::vec::Vec;

use acpi_platform::{FirmwareIdentity, PlatformSource};
use acpi_tables::Sdt;

use crate::{KEPT_SMMUS, PLATFORM};

const XSDT: &[u8] = include_bytes!("../../../../../tests/corpus/acpi/radxa-q8b/xsdt.dat");
const IORT: &[u8] = include_bytes!("../../../../../tests/corpus/acpi/radxa-q8b/iort.dat");

fn identity() -> FirmwareIdentity {
    let t = Sdt {
        phys: 0,
        bytes: XSDT,
    };
    let mut id = FirmwareIdentity::default();
    id.oem_id.copy_from_slice(t.oem_id());
    id.oem_table_id.copy_from_slice(t.oem_table_id());
    id.oem_revision = t.oem_revision();
    id
}

/// The board's firmware is matched, and the one `SMMUv3` it lists is kept.
#[test]
fn the_board_keeps_its_smmu() {
    let iort = acpi_tables::iort::parse(&Sdt {
        phys: 0,
        bytes: IORT,
    })
    .unwrap();
    let mut bases = iort.smmu_v3s().map(|(_, s)| s.base);
    assert_eq!(bases.next(), Some(KEPT_SMMUS[0]));
    assert_eq!(bases.next(), None);
    assert_eq!(PLATFORM.kept_smmus(&identity()), KEPT_SMMUS);
}

#[test]
fn other_firmware_keeps_nothing() {
    let mut id = identity();
    id.oem_revision = 0x7280;
    assert!(PLATFORM.kept_smmus(&id).is_empty());
    assert!(PLATFORM.kept_smmus(&FirmwareIdentity::default()).is_empty());
}

/// The board's walk gives the four sensor controllers, the two frequency
/// controls and the power manager's coordinator, at the devicetree's addresses,
/// and nothing else that no device stands for.
#[test]
fn the_agents_are_the_devicetrees() {
    let (mut i, mut h) = acpi_corpus::load("radxa-q8b");
    let agents = PLATFORM.extract(&mut i, &mut h, &[]).description.agents;
    let (sensors, rest) = agents.split_at(4);
    let (clocks, votes) = rest.split_at(2);
    assert_eq!(sensors, crate::TSENS);
    assert_eq!(clocks, crate::EPSS);
    assert_eq!(votes, [crate::RPMH]);
    let dts = include_str!("../../../../../docs/hardware/radxa-dragon-q8b/dumps/dt/live.dts");
    for a in sensors {
        let [(tm, _), (config, 8)] = *a.windows else {
            panic!("two windows: {a:?}");
        };
        let reg = format!("reg = <0x00 {tm:#x} 0x00 0x1ff 0x00 {config:#x} 0x00 0x08>;");
        assert!(dts.contains(&reg), "{reg}");
    }
    let [(small, len), (big, _)] = [clocks[0].windows[0], clocks[1].windows[0]];
    let reg = format!("reg = <0x00 {small:#x} 0x00 {len:#x} 0x00 {big:#x} 0x00 {len:#x}>;");
    assert!(dts.contains(&reg), "{reg}");
    let [(voter, len)] = *crate::RPMH.windows else {
        panic!("one window");
    };
    let reg = format!("0x00 0x18210000 0x00 {len:#x} 0x00 {voter:#x} 0x00 {len:#x}>;");
    assert!(dts.contains(&reg), "{reg}");
}

/// The audio DSP gets the devicetree's memory, and only the board whose maker signed the
/// firmware gets its name.
#[test]
fn the_audio_dsp() {
    let (mut i, mut h) = acpi_corpus::load("radxa-q8b");
    let adsp = i
        .lookup(&aml::AmlPath::parse("\\_SB.ADSP").unwrap())
        .unwrap();
    let extra = PLATFORM
        .extract(&mut i, &mut h, &[adsp])
        .description
        .extra_memory;
    // Its own memory first: the rest goes on to the driver of the sound hardware.
    let [memory, sound @ ..] = extra.as_slice() else {
        panic!("no range");
    };
    let sound = sound.iter().map(|m| (m.base, m.len));
    assert!(sound.eq(crate::SOUND_MEMORY.iter().map(|m| (m.0, m.1))));
    assert_eq!(
        (memory.device, memory.base, memory.len),
        (adsp, 0x86c0_0000, 0x200_0000)
    );
    let dts = include_str!("../../../../../docs/hardware/radxa-dragon-q8b/dumps/dt/live.dts");
    let node = dts.split("\tadsp-region@86c00000 {").nth(1).unwrap();
    let node = node.split('}').next().unwrap();
    assert!(
        node.contains("reg = <0x00 0x86c00000 0x00 0x2000000>;"),
        "{node}"
    );

    let mut id = identity();
    assert!(PLATFORM.properties(&id).is_empty());
    id.system.maker = "Radxa Computer Co., Ltd.".into();
    id.system.product = "Radxa Dragon Q8B".into();
    let [name, zap] = PLATFORM.properties(&id) else {
        panic!("two properties");
    };
    // The zap shader's, which that devicetree does not have.
    assert_eq!((zap.hid, zap.name), (crate::GPU_HID, "firmware-name"));
    let acpi_platform::PropertyValue::String(path) = name.value else {
        panic!("a string");
    };
    assert!(dts.contains(path));
}

/// The sound hardware's registers and the sound chip's reset are the devicetree's.
#[test]
fn the_sound_hardware() {
    let dts = include_str!("../../../../../docs/hardware/radxa-dragon-q8b/dumps/dt/live.dts");
    let whole = |base: u64, len: u64| format!("reg = <0x00 {base:#x} 0x00 {len:#x}>;");
    for i in [0, 1, 2, 4, 5] {
        let (base, len, what) = crate::SOUND_MEMORY[i];
        assert!(dts.contains(&whole(base, len)), "{what}");
    }
    // The others are parts of a clock controller's or the pin controller's.
    assert!(dts.contains(&whole(0x32a_9000, 0x1000)));
    assert!(dts.contains(&whole(0x33e_0000, 0x1_2000)));
    assert!(dts.contains("reg = <0x00 0x33c0000 0x00 0x20000 0x00 0x3550000 0x00 0x10000>;"));
    let inside = [
        (3, 0x32a_9000, 0x1000),
        (7, 0x33e_0000, 0x1_2000),
        (8, 0x355_0000, 0x1_0000),
    ];
    for (i, base, len) in inside {
        let (at, n, what) = crate::SOUND_MEMORY[i];
        assert!(at >= base && at + n <= base + len, "{what}");
    }

    let (mut i, mut h) = acpi_corpus::load("radxa-q8b");
    let at = |p: &str| i.lookup(&aml::AmlPath::parse(p).unwrap()).unwrap();
    let (adsp, tlmm, gpu) = (at("\\_SB.ADSP"), at("\\_SB.GIO0"), at("\\_SB.GPU0"));
    let d = PLATFORM.extract(&mut i, &mut h, &[adsp, tlmm]).description;
    let [wake] = d.extra_interrupts.as_slice() else {
        panic!("one interrupt: {:?}", d.extra_interrupts);
    };
    assert_eq!(wake.device, adsp);
    let link = dts.split("soundwire@3330000 {").nth(1).unwrap();
    let line = format!(
        "interrupts = <0x00 0x3bf 0x04 0x00 {:#x} 0x04>;",
        wake.gsi - 32
    );
    assert!(link.split("};").next().unwrap().contains(&line));
    let [reset] = d.gpio_lines.as_slice() else {
        panic!("one pin: {:?}", d.gpio_lines);
    };
    assert_eq!(
        (reset.consumer, reset.controller, reset.pin),
        (adsp, tlmm, 106)
    );
    assert!(dts.contains(&format!("reset-gpios = <0x57 {:#x} 0x01>;", reset.pin)));

    // The graphics processor gets the fault interrupts of its SMMU's first two banks, after its own.
    let d = PLATFORM.extract(&mut i, &mut h, &[gpu]).description;
    let got: Vec<_> = d
        .extra_interrupts
        .iter()
        .map(|x| (x.device, x.gsi))
        .collect();
    assert_eq!(got, [(gpu, 712), (gpu, 713)]);
    // And the memory of its zap shader, then that of the video codec's firmware.
    let got: Vec<_> = d
        .extra_memory
        .iter()
        .map(|x| (x.device, x.base, x.len))
        .collect();
    assert_eq!(
        got,
        [(gpu, 0x8bf0_0000, 0x2000), (gpu, 0x8c60_0000, 0x70_0000)]
    );
    // The video codec's two streams are the devicetree's pairs of stream and mask, and its
    // memory is mapped only where it can reach and the secure world lets it.
    let [s] = d.dma_streams.as_slice() else {
        panic!("one device: {:?}", d.dma_streams);
    };
    assert_eq!(
        (s.device, s.unit, s.streams, s.coherent),
        (gpu, 0x1500_0000, &[0x0400_2a00, 0x0400_2a07][..], true)
    );
    assert_eq!(s.reserved[0], (0, 0x2580_0000));
    assert_eq!(s.reserved[1].0, 0xe000_0000);
    assert!(s.reserved[1].0 + s.reserved[1].1 >= 1 << 36);
    let dts = include_str!("../../../../../docs/hardware/radxa-dragon-q8b/dumps/dt/live.dts");
    assert!(dts.contains("iommus = <0x2d 0x2a00 0x400 0x2d 0x2a07 0x400>;"));
}

/// The audio DSP's one stream is the devicetree's, on the IORT's main unit, which also lists it for
/// the DSP's child.
#[test]
fn the_audio_dsps_stream() {
    let (mut i, mut h) = acpi_corpus::load("radxa-q8b");
    let adsp = i
        .lookup(&aml::AmlPath::parse("\\_SB.ADSP").unwrap())
        .unwrap();
    let d = PLATFORM.extract(&mut i, &mut h, &[adsp]).description;
    let [s] = d.dma_streams.as_slice() else {
        panic!("one device: {:?}", d.dma_streams);
    };
    assert_eq!(
        (s.device, s.streams, s.coherent),
        (adsp, &[0xc01][..], false)
    );
    let dts = include_str!("../../../../../docs/hardware/radxa-dragon-q8b/dumps/dt/live.dts");
    assert!(dts.contains("iommus = <0x2d 0xc01 0x00>;"));

    let iort = acpi_tables::iort::parse(&Sdt {
        phys: 0,
        bytes: IORT,
    })
    .unwrap();
    assert!(iort.smmu_v2s().any(|u| u.base == s.unit));
    let main = iort
        .nodes()
        .position(|n| n.smmu_v2().is_some_and(|u| u.base == s.unit));
    assert!(main.is_some());
}

/// The communication controller gets the devicetree's registers and shared memory, and the audio
/// DSP waits for it.
#[test]
fn the_shared_memory() {
    let (mut i, mut h) = acpi_corpus::load("radxa-q8b");
    let at = |p: &str| i.lookup(&aml::AmlPath::parse(p).unwrap()).unwrap();
    let (adsp, ipcc) = (at("\\_SB.ADSP"), at("\\_SB.IPCC"));
    let d = PLATFORM.extract(&mut i, &mut h, &[adsp, ipcc]).description;
    let mine = d.extra_memory.iter().filter(|m| m.device == ipcc);
    let mine: std::vec::Vec<_> = mine.map(|m| (m.base, m.len)).collect();
    assert_eq!(mine, crate::IPCC_MEMORY.map(|m| (m.0, m.1)));
    let [link] = d.links.as_slice() else {
        panic!("one link: {:?}", d.links);
    };
    assert_eq!((link.supplier, link.consumer), (ipcc, adsp));
    let dts = include_str!("../../../../../docs/hardware/radxa-dragon-q8b/dumps/dt/live.dts");
    for reg in [
        "reg = <0x00 0x408000 0x00 0x1000>;",
        "reg = <0x00 0x80900000 0x00 0x200000>;",
        "reg = <0x00 0x1f40000 0x00 0x20000>;",
    ] {
        assert!(dts.contains(reg), "{reg}");
    }
}
