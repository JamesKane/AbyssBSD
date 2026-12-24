// SPDX-License-Identifier: MIT
// Copyright 2008 Advanced Micro Devices, Inc.
// Copyright 2015 Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! What a program that draws is told of a D700 (`amdgpu_kms.c`'s answers with
//! `gfx_v6_0.c`'s and `si.c`'s values): Mesa lays its pictures out and
//! builds its commands by it.

use alloc::vec::Vec;

use super::graphics::Config;
use super::page_table::{FRAGMENT, PAGE, SPACE_PAGES};
use crate::info::{Device, Kept, Registers, ip_entry};
use crate::uapi::{DeviceInfo, ip};

/// The first address a program may use, and how much at the end of its
/// address space it may not (`AMDGPU_VA_RESERVED_BOTTOM` and `_TOP`).
pub const FIRST: u64 = 1 << 16;
pub const RESERVED_TOP: u64 = (4 << 20) + (8 << 10);
/// Past the last address a program may use.
pub const END: u64 = SPACE_PAGES as u64 * PAGE - RESERVED_TOP;

/// `si_allowed_read_registers`: those read when asked for. All are status
/// registers, which reading does not disturb.
const LIVE: [u32; 12] = [
    0x2004, 0x2002, 0x2005, 0x2006, 0x394, 0x393, 0x340d, 0x360d, 0x21a0, 0x219d, 0x219e, 0x219c,
];
/// And those answered from what the driver keeps.
const ADDRESS_CONFIG: u32 = 0x263e;
const MEMORY_SHAPE: u32 = 0x9d8;
const TILE_MODE0: u32 = 0x2644;
const BACKENDS_OFF: [u32; 2] = [0x263d, 0x26df];
const RASTER_CONFIG: u32 = 0xa0d4;

/// Microcode, by the interface's numbers.
const MICRO: u32 = 4;
const PREFETCH: u32 = 5;
const CONSTANT: u32 = 6;
const RUN_LIST: u32 = 7;

/// A file's version and feature version.
pub type Version = (u32, u32);

/// What is found out about the GPU while it is brought up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub device: u16,
    /// The PCI function's revision, and the chip's.
    pub pci_revision: u8,
    pub revision: u32,
    /// In kHz: the counter's clock, then the highest clocks the engines and
    /// the memory run at, and the lowest: the same without power management.
    pub counter: u32,
    pub engine: u32,
    pub memory: u32,
    pub lowest_engine: u32,
    pub lowest_memory: u32,
    /// The link's generation.
    pub link: u32,
    pub prefetch: Version,
    pub micro: Version,
    pub constant: Version,
    pub run_list: Version,
}

/// The chip's revision as the interface numbers them.
fn external(revision: u32) -> u32 {
    match revision {
        0 => 1,
        1 => 5,
        _ => 6,
    }
}

/// The D700, with `vram` bytes of video memory for programs, `visible` of
/// them through the processor's window, and `gtt` bytes of system memory.
#[must_use]
pub fn tahiti(config: &Config, found: &Found, vram: u64, visible: u64, gtt: u64) -> Device {
    let mut units = [[0; 4]; 4];
    let mut kept: Vec<Kept> = Vec::new();
    let mut keep = |index, place, value| {
        kept.push(Kept {
            index,
            place,
            value,
        });
    };
    keep(ADDRESS_CONFIG, None, config.address_config);
    keep(MEMORY_SHAPE, None, config.memory_shape);
    for (index, mode) in (TILE_MODE0..).zip(config.tile_modes()) {
        keep(index, None, *mode);
    }
    for (e, engine) in (0..).zip(0..config.compute_units.len()) {
        for (a, array) in (0..).zip(0..config.compute_units[engine].len()) {
            units[engine][array] = config.compute_units[engine][array];
            let place = Some((e, a));
            for (index, value) in BACKENDS_OFF
                .into_iter()
                .zip(config.backends_off[engine][array])
            {
                keep(index, place, value);
            }
            keep(RASTER_CONFIG, place, config.raster_config[engine][array]);
        }
    }
    let info = DeviceInfo {
        device_id: found.device.into(),
        chip_rev: found.revision,
        external_rev: external(found.revision),
        pci_rev: found.pci_revision.into(),
        family: 110,
        num_shader_engines: 2,
        num_shader_arrays_per_engine: 2,
        gpu_counter_freq: found.counter,
        max_engine_clock: found.engine.into(),
        max_memory_clock: found.memory.into(),
        min_engine_clock: found.lowest_engine.into(),
        min_memory_clock: found.lowest_memory.into(),
        cu_active_number: config.compute_unit_count(),
        cu_bitmap: units,
        enabled_rb_pipes_mask: config.backends,
        num_rb_pipes: 8,
        num_hw_gfx_contexts: 8,
        pcie_gen: found.link,
        pcie_num_lanes: 16,
        virtual_address_offset: FIRST,
        virtual_address_max: END,
        virtual_address_alignment: 4096,
        pte_fragment_size: 4096 << FRAGMENT,
        gart_page_size: 4096,
        ce_ram_size: 0x8000,
        // GDDR5.
        vram_type: 5,
        vram_bit_width: 384,
        num_shader_visible_vgprs: 256,
        num_cu_per_sh: 8,
        num_tcc_blocks: 12,
        max_gs_waves_per_vgt: 32,
        // The rest this chip has nothing to say of, as the reference.
        ..DeviceInfo::default()
    };
    let microcode = [
        (MICRO, found.micro),
        (PREFETCH, found.prefetch),
        (CONSTANT, found.constant),
        (RUN_LIST, found.run_list),
    ];
    Device {
        info,
        vram,
        vram_visible: visible,
        gtt,
        firmware: microcode.map(|(kind, (v, f))| (kind, 0, v, f)).into(),
        ips: alloc::vec![
            ip_entry(ip::GFX, 6, 0, 0, 0x1, 32, 32),
            ip_entry(ip::COMPUTE, 6, 0, 0, 0x3, 32, 32),
            ip_entry(ip::DMA, 1, 0, 0, 0x3, 256, 4),
        ],
        registers: Registers { live: &LIVE, kept },
    }
}

#[cfg(test)]
mod tests {
    use super::super::graphics_tables::TILE_MODES;
    use super::*;
    use crate::info::{Error, Live, answer};
    use crate::uapi::{InfoRequest, query};

    struct Status;
    impl Live for Status {
        fn vram_usage(&self) -> u64 {
            0
        }
        fn gtt_usage(&self) -> u64 {
            0
        }
        fn timestamp(&self) -> u64 {
            0
        }
        fn read_register(&self, index: u32) -> Option<u32> {
            Some(!index)
        }
    }

    const CONFIG: Config = Config {
        memory_shape: 0x262,
        address_config: 0x1201_1003,
        backends: 0xff,
        backends_off: [[[1, 2], [3, 4]], [[5, 6], [7, 8]]],
        raster_config: [[0x10, 0x11], [0x12, 0x13]],
        compute_units: [[0xff, 0xfe], [0x7f, 0xff]],
    };

    fn device() -> Device {
        let found = Found {
            device: 0x6798,
            pci_revision: 0,
            revision: 1,
            counter: 27_000,
            engine: 850_000,
            memory: 1_370_000,
            lowest_engine: 300_000,
            lowest_memory: 150_000,
            link: 3,
            prefetch: (0x54, 1),
            micro: (0x91, 2),
            constant: (0x3b, 3),
            run_list: (0x1d, 4),
        };
        tahiti(&CONFIG, &found, 6 << 30, 192 << 20, 16 << 30)
    }

    fn ask(query: u32, args: [u32; 3]) -> Result<Vec<u32>, Error> {
        let request = InfoRequest {
            return_pointer: 0x1000,
            return_size: 1024,
            query,
            arg0: args[0],
            arg1: args[1],
            arg2: args[2],
            arg3: 0,
        };
        let bytes = answer(&device(), &Status, &request)?;
        Ok(bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect())
    }

    /// As `libdrm` names an engine's first array, and all of them.
    const fn array(engine: u32, array: u32) -> u32 {
        array << 8 | engine
    }
    const ALL: u32 = u32::MAX;

    #[test]
    fn the_layout_of_pictures_is_what_the_block_was_given() {
        assert_eq!(
            ask(query::READ_MMR_REG, [0x2644, 32, ALL]).unwrap(),
            TILE_MODES
        );
        assert_eq!(
            ask(query::READ_MMR_REG, [0x263e, 1, ALL]).unwrap(),
            [0x1201_1003]
        );
        assert_eq!(ask(query::READ_MMR_REG, [0x9d8, 1, ALL]).unwrap(), [0x262]);
    }

    #[test]
    fn each_array_answers_for_itself_and_the_first_for_all() {
        let read = |r, at| ask(query::READ_MMR_REG, [r, 1, at]).unwrap()[0];
        assert_eq!(read(0x263d, array(1, 0)), 5);
        assert_eq!(read(0x26df, array(0, 1)), 4);
        assert_eq!(read(0xa0d4, array(1, 1)), 0x13);
        assert_eq!(read(0xa0d4, array(1, 0xff)), 0x12);
        assert_eq!(read(0xa0d4, ALL), 0x10);
        for nowhere in [array(4, 0), array(0, 2)] {
            assert_eq!(
                ask(query::READ_MMR_REG, [0xa0d4, 1, nowhere]),
                Err(Error::Invalid)
            );
        }
        // There are only two engines.
        assert_eq!(
            ask(query::READ_MMR_REG, [0xa0d4, 1, array(2, 0)]),
            Err(Error::Invalid)
        );
    }

    #[test]
    fn only_status_registers_are_read_from_the_gpu() {
        assert_eq!(
            ask(query::READ_MMR_REG, [0x2004, 1, ALL]).unwrap(),
            [!0x2004]
        );
        // The run list controller's, after a fault, resets the machine.
        for r in [0x30d3, 0x2664, 0x2643] {
            assert_eq!(ask(query::READ_MMR_REG, [r, 1, ALL]), Err(Error::Invalid));
        }
    }

    #[test]
    fn the_shape_is_the_d700s() {
        let info = ask(query::DEV_INFO, [0; 3]).unwrap();
        assert_eq!(info[..8], [0x6798, 1, 5, 0, 110, 2, 2, 27_000]);
        assert_eq!(info[12], 30, "compute units there are");
        assert_eq!(info[14..20], [0xff, 0xfe, 0, 0, 0x7f, 0xff]);
        assert_eq!(info[30..33], [0xff, 8, 8]);
        // 256 GiB less the reserved end.
        assert_eq!((info[38], info[39]), (0xffbf_e000, 0x3f));
        assert_eq!((info[44], info[45]), (5, 384));
        assert_eq!((info[84], info[86]), (0, 0), "no upper half");
        for (kind, rings) in [(ip::GFX, 1), (ip::COMPUTE, 3), (ip::DMA, 3)] {
            assert_eq!(ask(query::HW_IP_INFO, [kind, 0, 0]).unwrap()[6], rings);
        }
        assert_eq!(ask(query::FW_VERSION, [PREFETCH, 0, 0]).unwrap(), [0x54, 1]);
    }
}
