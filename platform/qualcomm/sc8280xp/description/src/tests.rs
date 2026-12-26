// SPDX-License-Identifier: BSD-2-Clause
//! The platform against the Radxa Dragon Q8B's own tables.

extern crate std;

use std::format;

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

/// The board's walk gives the four sensor controllers and the two frequency
/// controls, at the devicetree's addresses, and nothing else that no device
/// stands for.
#[test]
fn the_agents_are_the_devicetrees() {
    let (mut i, mut h) = acpi_corpus::load("radxa-q8b");
    let agents = PLATFORM.extract(&mut i, &mut h, &[]).description.agents;
    let (sensors, clocks) = agents.split_at(4);
    assert_eq!(sensors, crate::TSENS);
    assert_eq!(clocks, crate::EPSS);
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
}
