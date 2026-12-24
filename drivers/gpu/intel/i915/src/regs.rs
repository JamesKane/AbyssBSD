// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! Register offsets in BAR 0, with the reference's names.

/// PCI configuration: the sizes of stolen memory and of the global table.
pub const GMCH_CTRL: u16 = 0x50;
/// PCI configuration: the base of stolen memory.
pub const BSM: u16 = 0x5c;
/// PCI configuration: the OpRegion's physical address.
pub const ASLS: u16 = 0xfc;

pub const SKL_FUSE_STATUS: u32 = 0x4_2000;
pub const FUSE_STRAP: u32 = 0x4_2014;
pub const FPGA_DBG: u32 = 0x4_2300;
pub const DISP_ARB_CTL: u32 = 0x4_5000;
pub const DBUF_CTL: u32 = 0x4_5008;
/// Power well requests and states: the firmware's register, then the driver's.
pub const HSW_PWR_WELL_CTL1: u32 = 0x4_5400;
pub const HSW_PWR_WELL_CTL2: u32 = 0x4_5404;
pub const DC_STATE_EN: u32 = 0x4_5504;
pub const CDCLK_CTL: u32 = 0x4_6000;
pub const LCPLL1_CTL: u32 = 0x4_6010;
pub const LCPLL2_CTL: u32 = 0x4_6014;
pub const WRPLL_CTL1: u32 = 0x4_6040;
pub const WRPLL_CTL2: u32 = 0x4_6060;
/// Transcoder A's clock source; four bytes on for each of the others.
pub const TRANS_CLK_SEL_A: u32 = 0x4_6140;
pub const SKL_DFSM: u32 = 0x5_1000;
/// PLL 1's dividers; eight bytes on for each of the others.
pub const DPLL1_CFGCR1: u32 = 0x6_c040;
pub const DPLL1_CFGCR2: u32 = 0x6_c044;
pub const DPLL_CTRL1: u32 = 0x6_c058;
pub const DPLL_CTRL2: u32 = 0x6_c05c;
pub const DPLL_STATUS: u32 = 0x6_c060;
/// Port A's buffer; 0x100 on for each of the others.
pub const DDI_BUF_CTL_A: u32 = 0x6_4000;
/// The south display's interrupt state: which ports have a monitor.
pub const SDEISR: u32 = 0xc_4000;
pub const PCH_PORT_HOTPLUG: u32 = 0xc_4030;
pub const SFUSE_STRAP: u32 = 0xc_2014;
pub const PCH_RAWCLK_FREQ: u32 = 0xc_6204;

/// The distance between a register of pipe or transcoder A and B's.
pub const PIPE_STRIDE: u32 = 0x1000;
/// The internal panel's transcoder, counted from transcoder A.
pub const TRANSCODER_EDP: u32 = 0xf000;

/// Registers of transcoder A.
pub mod transcoder {
    pub const HTOTAL: u32 = 0x6_0000;
    pub const HBLANK: u32 = 0x6_0004;
    pub const HSYNC: u32 = 0x6_0008;
    pub const VTOTAL: u32 = 0x6_000c;
    pub const VBLANK: u32 = 0x6_0010;
    pub const VSYNC: u32 = 0x6_0014;
    pub const DDI_FUNC_CTL: u32 = 0x6_0400;
    pub const CONF: u32 = 0x7_0008;
}

/// Registers of pipe A.
pub mod pipe {
    pub const SRC: u32 = 0x6_001c;
    /// The line being scanned out.
    pub const DSL: u32 = 0x7_0000;
    pub const MISC: u32 = 0x7_0030;
    pub const FRAME_COUNT: u32 = 0x7_0040;
    pub const CURSOR_CTL: u32 = 0x7_0080;
    pub const CURSOR_BUF_CFG: u32 = 0x7_017c;
}

/// Registers of pipe A's first plane; [`plane::STRIDE_PLANE`] on for the next.
pub mod plane {
    pub const STRIDE_PLANE: u32 = 0x100;
    pub const CTL: u32 = 0x7_0180;
    pub const STRIDE: u32 = 0x7_0188;
    pub const POS: u32 = 0x7_018c;
    pub const SIZE: u32 = 0x7_0190;
    pub const SURF: u32 = 0x7_019c;
    pub const OFFSET: u32 = 0x7_01a4;
    pub const SURF_LIVE: u32 = 0x7_01ac;
    /// Watermark level 0; four bytes on for each of the eight levels.
    pub const WM: u32 = 0x7_0240;
    pub const WM_TRANS: u32 = 0x7_0268;
    pub const BUF_CFG: u32 = 0x7_027c;
}
