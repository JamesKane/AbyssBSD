// SPDX-License-Identifier: MIT
// Copyright 2019 Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! What Navi 22's graphics block (GC 10.3.2) is given at its start that
//! Raphael's is not, or otherwise (the reference's `gfx_v10_0.c`): its
//! golden settings, the register bus's remapping, and the pattern by which it
//! slows down when the board signals too much power.

use crate::rdna2::gc::{GFX_INDEX_BROADCAST, GRBM_GFX_INDEX};
use crate::regs::Window;

/// The golden settings: (byte offset, mask, value).
pub const GOLDEN: [(usize, u32, u32); 42] = [
    (0x3c1f0, 0xff7f0fff, 0x78000100), // CGTT_SPI_CS_CLK_CTRL
    (0x3c1f4, 0xff7f0fff, 0x78000100), // CGTT_SPI_PS_CLK_CTRL
    (0x3c1e8, 0xff7f0fff, 0x30000100), // CGTT_SPI_RA0_CLK_CTRL
    (0x3c1ec, 0xff7f0fff, 0x7e000100), // CGTT_SPI_RA1_CLK_CTRL
    (0x0c6cc, 0x0007ffff, 0x0000c000), // CPF_GCR_CNTL
    (0x09838, 0xffffffff, 0x00000280), // DB_DEBUG3
    (0x0983c, 0xffffffff, 0x00800000), // DB_DEBUG4
    (0x0987c, 0x7fff0f1f, 0x00b80000), // DB_EXCEPTION_CONTROL
    (0x09f80, 0x1ff1ffff, 0x00000500), // GCR_GENERAL_CNTL
    (0x0a54c, 0xffffffff, 0xff008080), // GCUTCL2_CGTT_CLK_CTRL
    (0x0a0ec, 0xffff8fff, 0xff008080), // GCVM_L2_CGTT_CLK_CTRL
    (0x08914, 0x003fffff, 0x00280400), // GE_PC_CNTL
    (0x33884, 0xffffffff, 0xffffffcf), // GL2A_ADDR_MATCH_MASK
    (0x3380c, 0xffffffff, 0xffffffcf), // GL2C_ADDR_MATCH_MASK
    (0x33820, 0xff8fff0f, 0x580f1008), // GL2C_CM_CTRL1
    (0x33830, 0xf7ffffff, 0x00f80988), // GL2C_CTRL3
    (0x08a14, 0xf17fffff, 0x01200007), // PA_CL_ENHANCE
    (0x08b40, 0xffffffff, 0x00000800), // PA_SC_BINNER_TIMEOUT_COUNTER
    (0x08b70, 0xffffffbf, 0x00000820), // PA_SC_ENHANCE_2
    (0x0913c, 0xffffffff, 0x00070104), // SPI_CONFIG_CNTL_1
    (0x090ec, 0x000000ff, 0x00000004), // SPI_START_PHASE
    (0x08c00, 0xe07df47f, 0x00180070), // SQ_CONFIG
    (0x36700, 0xf0f001ff, 0x00000000), // SQ_PERFCOUNTER0_SELECT
    (0x36704, 0xf0f001ff, 0x00000000), // SQ_PERFCOUNTER1_SELECT
    (0x36728, 0xf0f001ff, 0x00000000), // SQ_PERFCOUNTER10_SELECT
    (0x3672c, 0xf0f001ff, 0x00000000), // SQ_PERFCOUNTER11_SELECT
    (0x36730, 0xf0f001ff, 0x00000000), // SQ_PERFCOUNTER12_SELECT
    (0x36734, 0xf0f001ff, 0x00000000), // SQ_PERFCOUNTER13_SELECT
    (0x36738, 0xf0f001ff, 0x00000000), // SQ_PERFCOUNTER14_SELECT
    (0x3673c, 0xf0f001ff, 0x00000000), // SQ_PERFCOUNTER15_SELECT
    (0x36708, 0xf0f001ff, 0x00000000), // SQ_PERFCOUNTER2_SELECT
    (0x3670c, 0xf0f001ff, 0x00000000), // SQ_PERFCOUNTER3_SELECT
    (0x36710, 0xf0f001ff, 0x00000000), // SQ_PERFCOUNTER4_SELECT
    (0x36714, 0xf0f001ff, 0x00000000), // SQ_PERFCOUNTER5_SELECT
    (0x36718, 0xf0f001ff, 0x00000000), // SQ_PERFCOUNTER6_SELECT
    (0x3671c, 0xf0f001ff, 0x00000000), // SQ_PERFCOUNTER7_SELECT
    (0x36720, 0xf0f001ff, 0x00000000), // SQ_PERFCOUNTER8_SELECT
    (0x36724, 0xf0f001ff, 0x00000000), // SQ_PERFCOUNTER9_SELECT
    (0x09508, 0xfff7ffff, 0x01030000), // TA_CNTL_AUX
    (0x09fa0, 0xffbfffff, 0x00a00000), // UTCL1_CTRL
    (0x089a4, 0x00000fff, 0x000003ff), // VGT_GS_MAX_WAVE_ID
    (0x08c08, 0x00000020, 0x00000020), // LDS_CONFIG
];

const CAM_INDEX: usize = 0x3e810;
const CAM_DATA: usize = 0x3e814;
const CAM_DATA_UPPER: usize = 0x3e818;

/// The registers user programs write by an address of their own, and where
/// the register bus takes each: byte offsets.
const REMAPPED: [(usize, usize); 7] = [
    (0x30938, 0x0888c), // VGT_TF_RING_SIZE
    (0x30940, 0x08894), // VGT_TF_MEMORY_BASE
    (0x30984, 0x08898), // VGT_TF_MEMORY_BASE_HI
    (0x3093c, 0x08890), // VGT_HS_OFFCHIP_PARAM
    (0x30900, 0x08884), // VGT_ESGS_RING_SIZE
    (0x30904, 0x08888), // VGT_GSVS_RING_SIZE
    (0x31100, 0x09130), // SPI_CONFIG_CNTL
];

/// Where the remapping of `VGT_ESGS_RING_SIZE` shows whether it is set up.
const PROBE: (usize, usize) = (0x30900, 0x8884);

const CAC_INDEX: usize = 0xca70;
const CAC_DATA: usize = 0xca74;
const THROTTLE: usize = 0xca40;
const DIDT_INDEX: usize = 0xca00;
const DIDT_DATA: usize = 0xca04;

/// Whether the register bus takes the user programs' addresses already.
fn remapped<W: Window + ?Sized>(w: &W) -> bool {
    const PATTERN: u32 = 0xdead_beef;
    let (user, real) = PROBE;
    let old = w.read32(real);
    w.write32(real, 0);
    w.write32(user, PATTERN);
    let set = w.read32(real) == PATTERN;
    w.write32(if set { user } else { real }, old);
    set
}

/// Has the register bus take the user programs' addresses, unless it does.
/// Returns whether it had to.
pub fn remap<W: Window + ?Sized>(w: &W) -> bool {
    if remapped(w) {
        return false;
    }
    let dword = |at: usize| u32::try_from(at / 4).unwrap_or(0);
    // The index goes on by itself with each entry.
    w.write32(CAM_INDEX, 0);
    for (user, real) in REMAPPED {
        w.write32(CAM_DATA_UPPER, 0);
        w.write32(CAM_DATA, dword(real) << 16 | dword(user));
    }
    true
}

/// Sets the pattern the shaders are stalled in while the board signals that
/// it draws too much.
pub fn power_brake<W: Window + ?Sized>(w: &W) {
    w.write32(GRBM_GFX_INDEX, GFX_INDEX_BROADCAST);
    // PWRBRK_STALL_PATTERN_CTRL: steps of 1, from 0x12 to 0x13, 15 bits.
    w.write32(CAC_INDEX, 1);
    w.write32(CAC_DATA, 1 | 0x12 << 10 | 0x13 << 15 | 0xf << 20);
    // The stall on, by pattern, released in steps of 5.
    w.write32(THROTTLE, 1 << 2 | 1 << 5 | 5 << 13);
    // DIDT_SQ_THROTTLE_CTRL: the stall on.
    w.write32(DIDT_INDEX, 0x1a);
    w.write32(DIDT_DATA, 1 << 2);
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::collections::BTreeMap;
    use alloc::vec::Vec;
    use core::cell::RefCell;

    /// A register bus whose remapping works once its seven entries are in.
    #[derive(Default)]
    struct Bus {
        regs: RefCell<BTreeMap<usize, u32>>,
        map: RefCell<Vec<u32>>,
    }

    impl Bus {
        fn at(&self, o: usize) -> usize {
            let dword = u32::try_from(o / 4).unwrap();
            self.map
                .borrow()
                .iter()
                .find(|e| **e & 0xffff == dword)
                .map_or(o, |e| (*e >> 16) as usize * 4)
        }
    }

    impl Window for Bus {
        fn read32(&self, o: usize) -> u32 {
            self.regs.borrow().get(&self.at(o)).copied().unwrap_or(0)
        }
        fn write32(&self, o: usize, v: u32) {
            if o == CAM_DATA {
                self.map.borrow_mut().push(v);
            } else {
                self.regs.borrow_mut().insert(self.at(o), v);
            }
        }
    }

    #[test]
    fn the_register_bus_is_remapped_once_and_the_probe_leaves_no_trace() {
        let w = Bus::default();
        w.write32(PROBE.1, 0x1234);
        assert!(remap(&w));
        assert_eq!(w.map.borrow().len(), 7);
        assert_eq!(w.map.borrow()[0], 0x2223_c24e);
        assert_eq!(w.read32(PROBE.1), 0x1234);
        assert!(!remap(&w));
        assert_eq!(w.map.borrow().len(), 7);
        assert_eq!(w.read32(PROBE.1), 0x1234);
    }

    #[test]
    fn the_golden_settings_change_only_what_their_masks_cover() {
        for (at, mask, value) in GOLDEN {
            assert!(at.is_multiple_of(4) && at < crate::navi::WINDOW_BYTES);
            assert_eq!(value & !mask, 0, "{at:#x}");
        }
        // The one that keeps this chip from hanging (`LDS_CONFIG`).
        assert!(GOLDEN.contains(&(0x8c08, 0x20, 0x20)));
    }
}
