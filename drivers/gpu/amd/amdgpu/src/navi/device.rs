// SPDX-License-Identifier: MIT
// Copyright 2015 Advanced Micro Devices, Inc.
// Copyright 2019 Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! What a program that draws is told of a Navi 22 (`amdgpu_kms.c`'s answers
//! with `gfx_v10_0.c`'s and `nv.c`'s values): Mesa lays its pictures out and
//! builds its commands by it.

use alloc::vec::Vec;

use crate::info::{Device, Kept, Registers, ip_entry};
use crate::navi::power::Clocks;
use crate::rdna2::gc::{GFX_INDEX_BROADCAST, GRBM_GFX_INDEX};
use crate::regs::Window;
use crate::uapi::{DeviceInfo, ip};

/// Shader engines, arrays in each, workgroup processors (two compute units
/// each) and render backends in an array.
const ENGINES: usize = 2;
const ARRAYS: usize = 2;
const PROCESSORS: u32 = 5;
const BACKENDS: u32 = 2;

const CC_GC_SHADER_ARRAY_CONFIG: usize = 0x89bc;
const GC_USER_SHADER_ARRAY_CONFIG: usize = 0x89c0;
const CC_RB_BACKEND_DISABLE: usize = 0x98f4;
const GC_USER_RB_BACKEND_DISABLE: usize = 0x9b7c;
const GB_ADDR_CONFIG: usize = 0x98f8;
const CGTS_TCC_DISABLE: usize = 0x3_c018;
const CGTS_USER_TCC_DISABLE: usize = 0x3_c01c;
/// `RCC_DEV0_EPF0_STRAP0`: the chip's revision in its bits 27:24.
const STRAP0: usize = 0x34c4;

/// The status registers a program may read (`nv_allowed_read_registers`), by
/// dword index.
const LIVE: [u32; 18] = [
    0x2004, 0x2002, 0x2005, 0x2006, 0x200e, 0x200f, 0x1285, 0x1885, 0x21a0, 0x219d, 0x219e, 0x219c,
    0x2087, 0x2088, 0x2089, 0x2084, 0x2085, 0x2086,
];

/// What is there of the parts a chip may be sold without.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shape {
    /// The compute units of each engine's arrays.
    pub units: [[u32; ARRAYS]; ENGINES],
    /// The render backends, an array's after another's.
    pub backends: u32,
    /// The parts of the second-level cache that are off.
    pub cache_off: u32,
    pub address_config: u32,
    pub revision: u32,
}

/// Reads it. The caller has the engines to itself: the register that selects
/// an array is everyone's.
pub fn shape<W: Window + ?Sized>(w: &W) -> Shape {
    let either = |a: usize, b: usize| w.read32(a) | w.read32(b);
    let mut s = Shape::default();
    for (e, engine) in (0u32..).zip(s.units.iter_mut()) {
        for (a, units) in (0u32..).zip(engine.iter_mut()) {
            // All instances (bit 30) of one array of one engine.
            w.write32(GRBM_GFX_INDEX, 1 << 30 | e << 16 | a << 8);
            let off = either(CC_GC_SHADER_ARRAY_CONFIG, GC_USER_SHADER_ARRAY_CONFIG) >> 16;
            *units = (0..PROCESSORS)
                .filter(|p| off >> p & 1 == 0)
                .fold(0, |u, p| u | 3 << (2 * p));
            let off = either(CC_RB_BACKEND_DISABLE, GC_USER_RB_BACKEND_DISABLE) >> 16 & 0xff;
            let on = !off & ((1 << BACKENDS) - 1);
            s.backends |= on << ((e * 2 + a) * BACKENDS);
        }
    }
    w.write32(GRBM_GFX_INDEX, GFX_INDEX_BROADCAST);
    let off = either(CGTS_TCC_DISABLE, CGTS_USER_TCC_DISABLE);
    s.cache_off = off >> 16 | (off >> 8 & 0xff) << 16;
    s.address_config = w.read32(GB_ADDR_CONFIG);
    s.revision = w.read32(STRAP0) >> 24 & 0xf;
    s
}

/// What is found out while the card is started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub device: u16,
    pub pci_revision: u8,
    pub shape: Shape,
    pub clocks: Clocks,
    /// The link's generation and its lanes.
    pub link: (u32, u32),
    /// The firmware, as [`Device::firmware`].
    pub firmware: Vec<(u32, u32, u32, u32)>,
}

/// The card, with `vram` bytes of video memory for programs, `visible` of
/// them through the processor's window, and `gtt` bytes of system memory.
#[must_use]
pub fn navi22(found: &Found, vram: u64, visible: u64, gtt: u64) -> Device {
    let Found { shape, clocks, .. } = found;
    let mut units = [[0; 4]; 4];
    for (to, from) in units.iter_mut().zip(&shape.units) {
        to[..ARRAYS].copy_from_slice(from);
    }
    let raphael = Device::raphael(vram, gtt);
    let khz = |mhz: u16| u64::from(mhz) * 1000;
    let info = DeviceInfo {
        device_id: found.device.into(),
        chip_rev: shape.revision,
        external_rev: shape.revision + 0x32,
        pci_rev: found.pci_revision.into(),
        family: 143,
        num_shader_engines: 2,
        num_shader_arrays_per_engine: 2,
        max_engine_clock: khz(clocks.graphics.1),
        min_engine_clock: khz(clocks.graphics.0),
        max_memory_clock: khz(clocks.memory.1),
        min_memory_clock: khz(clocks.memory.0),
        cu_active_number: shape.units.iter().flatten().map(|u| u.count_ones()).sum(),
        cu_bitmap: units,
        enabled_rb_pipes_mask: shape.backends,
        num_rb_pipes: 8,
        tcc_disabled_mask: shape.cache_off,
        pcie_gen: found.link.0,
        pcie_num_lanes: found.link.1,
        ids_flags: 0,
        // GDDR6.
        vram_type: 9,
        vram_bit_width: 192,
        num_cu_per_sh: 2 * PROCESSORS,
        num_tcc_blocks: 12,
        // Programs place their buffers by it.
        pte_fragment_size: 4096 << crate::rdna2::vm::LARGEST_RUN,
        // The generation's: the address space, the vertex tables, the counter.
        ..raphael.info
    };
    let kept = Kept {
        index: crate::info::GB_ADDR_CONFIG_INDEX,
        place: None,
        value: shape.address_config,
    };
    Device {
        info,
        vram,
        vram_visible: visible,
        gtt,
        firmware: found.firmware.clone(),
        ips: alloc::vec![
            ip_entry(ip::GFX, 10, 0, 0x000a_0302, 0x1, 32, 32),
            ip_entry(ip::COMPUTE, 10, 0, 0x000a_0302, 0xf, 32, 32),
            ip_entry(ip::DMA, 5, 2, 0x0005_0202, 0x1, 256, 4),
        ],
        registers: Registers {
            live: &LIVE,
            kept: alloc::vec![kept],
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::Cell;

    /// A chip with a workgroup processor and a backend off in one array.
    #[derive(Default)]
    struct Chip(Cell<u32>);

    impl Window for Chip {
        fn read32(&self, o: usize) -> u32 {
            let here = self.0.get() == 1 << 30 | 1 << 16 | 1 << 8;
            match o {
                // The bits above the five there are read as off.
                CC_GC_SHADER_ARRAY_CONFIG => 0xffe0_0001,
                GC_USER_SHADER_ARRAY_CONFIG if here => 1 << 18,
                CC_RB_BACKEND_DISABLE => 1,
                GC_USER_RB_BACKEND_DISABLE if here => 2 << 16,
                CGTS_TCC_DISABLE => 0x0003_0100,
                GB_ADDR_CONFIG => 0x344,
                STRAP0 => 0x1000_73df,
                _ => 0,
            }
        }
        fn write32(&self, o: usize, v: u32) {
            assert_eq!(o, GRBM_GFX_INDEX);
            self.0.set(v);
        }
    }

    #[test]
    fn the_shape_is_what_neither_fuse_nor_driver_turned_off() {
        let c = Chip::default();
        let s = shape(&c);
        assert_eq!(s.units, [[0x3ff, 0x3ff], [0x3ff, 0x3cf]]);
        assert_eq!(s.backends, 0b01_11_11_11);
        assert_eq!(s.cache_off, 0x1_0003);
        assert_eq!((s.address_config, s.revision), (0x344, 0));
        assert_eq!(c.0.get(), GFX_INDEX_BROADCAST);
    }

    #[test]
    fn a_program_is_told_of_the_card() {
        let found = Found {
            device: 0x73df,
            pci_revision: 0xc0,
            shape: shape(&Chip::default()),
            clocks: Clocks {
                graphics: (500, 2881),
                memory: (97, 1125),
            },
            link: (4, 16),
            firmware: alloc::vec![(4, 0, 0x40, 0x26)],
        };
        let d = navi22(&found, 12 << 30, 200 << 20, 1 << 30);
        assert_eq!((d.info.family, d.info.external_rev), (143, 0x32));
        assert_eq!(d.info.cu_active_number, 38);
        assert_eq!(d.info.cu_bitmap[1], [0x3ff, 0x3cf, 0, 0]);
        assert_eq!(d.info.max_engine_clock, 2_881_000);
        assert_eq!(d.info.ids_flags, 0);
        assert_eq!((d.vram, d.vram_visible), (12 << 30, 200 << 20));
        // The generation's address space.
        assert_eq!(d.info.virtual_address_max, 0x8000_0000_0000);
        assert_eq!(d.registers.kept[0].value, 0x344);
    }
}
