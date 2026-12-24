// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! Register offsets in BAR 0, with the reference's names.

/// PCI configuration: the command register, and its bus master bit.
pub const COMMAND: u16 = 0x04;
pub const COMMAND_MASTER: u16 = 1 << 2;
/// PCI configuration: the sizes of stolen memory and of the global table.
pub const GMCH_CTRL: u16 = 0x50;
/// PCI configuration: the base of stolen memory.
pub const BSM: u16 = 0x5c;
/// PCI configuration: the OpRegion's physical address.
pub const ASLS: u16 = 0xfc;

pub const SKL_FUSE_STATUS: u32 = 0x4_2000;
pub const FUSE_STRAP: u32 = 0x4_2014;
pub const FPGA_DBG: u32 = 0x4_2300;
/// Written after the global page table changed.
pub const GFX_FLSH_CNTL: u32 = 0x10_1008;
/// The memory controller's description of the modules on its channels.
pub const MAD_DIMM_CH0: u32 = 0x14_500c;
pub const MAD_DIMM_CH1: u32 = 0x14_5010;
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

/// The current boost of the ports' transmitters.
/// The first port's DisplayPort side channel; its data follow.
pub const AUX_CTL_A: u32 = 0x6_4010;
/// What the first port sends over DisplayPort.
pub const DP_TP_CTL_A: u32 = 0x6_4040;
pub const TX_BOOST: u32 = 0x6_c00c;
/// The first signal level of port A; [`LEVELS_STRIDE`] on for each of the
/// others. Two registers to a level.
pub const SIGNAL_LEVELS_A: u32 = 0x6_4e00;
pub const LEVELS_STRIDE: u32 = 0x60;
/// The level HDMI uses, of ten.
pub const HDMI_LEVEL: u32 = 9;
/// Workaround bits of transcoder A; four bytes on for B, C and the panel's.
pub const CHICKEN_TRANS_A: u32 = 0x4_20c0;
/// How long a line takes on pipe A; four bytes on for each of the others.
pub const LINE_TIME_A: u32 = 0x4_5270;
/// Pipe A's colour matrix, 0x100 on for each of the others: nine
/// coefficients in six registers, the mode, and the offsets before and after.
pub const MATRIX_A: u32 = 0x4_9010;
pub const MATRIX_MODE_A: u32 = 0x4_9028;
/// Pipe A's colour table's kind; 0x800 on for each of the others.
pub const GAMMA_MODE_A: u32 = 0x4_a480;

/// Which transcoders have a monitor for the codec, and data of it that hold.
pub const SOUND_MONITORS: u32 = 0x6_50c0;
/// The clock of the link between the codec and its controller.
pub const SOUND_LINK_CLOCK: u32 = 0x6_5900;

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
    pub const VSYNC_SHIFT: u32 = 0x6_0028;
    pub const MULTIPLIER: u32 = 0x6_002c;
    /// How the picture's clock and a DisplayPort link's relate.
    pub const DATA_M: u32 = 0x6_0030;
    pub const DATA_N: u32 = 0x6_0034;
    pub const LINK_M: u32 = 0x6_0040;
    pub const LINK_N: u32 = 0x6_0044;
    /// What a DisplayPort sink is told of the colours.
    pub const DP_COLOURS: u32 = 0x6_0410;
    /// Which of the packets below are sent.
    pub const PACKETS: u32 = 0x6_0200;
    /// What the picture is (the AVI info frame).
    pub const PICTURE_PACKET: u32 = 0x6_0220;
    /// A vendor's own, HDMI's here.
    pub const VENDOR_PACKET: u32 = 0x6_0260;
    pub const DDI_FUNC_CTL: u32 = 0x6_0400;
    /// Sound: the clock it comes with, what the hardware makes of it, and the
    /// data the codec shows of the monitor, a word at a time.
    pub const SOUND_CLOCK: u32 = 0x6_5000;
    pub const SOUND_M: u32 = 0x6_5028;
    pub const SOUND_DATA: u32 = 0x6_5050;
    pub const SOUND_DATA_CTL: u32 = 0x6_50b4;
    /// From transcoder A's to B's, of these.
    pub const SOUND_STRIDE: u32 = 0x100;
    pub const CONF: u32 = 0x7_0008;
}

/// Registers of pipe A.
pub mod pipe {
    pub const SRC: u32 = 0x6_001c;
    /// The checksum of each frame's picture: its control, and the first of
    /// its five results.
    pub const CHECKSUM_CTL: u32 = 0x6_0050;
    pub const CHECKSUM: u32 = 0x6_0060;
    /// The line being scanned out.
    pub const DSL: u32 = 0x7_0000;
    pub const MISC: u32 = 0x7_0030;
    pub const BOTTOM_COLOUR: u32 = 0x7_0034;
    pub const FRAME_COUNT: u32 = 0x7_0040;
    pub const CURSOR_CTL: u32 = 0x7_0080;
    pub const CURSOR_BASE: u32 = 0x7_0084;
    pub const CURSOR_POS: u32 = 0x7_0088;
    /// How many lines of the cursor are shown, if not all.
    pub const CURSOR_PART: u32 = 0x7_00a0;
    /// Watermark level 0; four bytes on for each of the eight levels.
    pub const CURSOR_WM: u32 = 0x7_0140;
    pub const CURSOR_WM_TRANS: u32 = 0x7_0168;
    pub const CURSOR_BUF_CFG: u32 = 0x7_017c;
}

/// Registers of pipe A's first plane; [`plane::STRIDE_PLANE`] on for the next.
pub mod plane {
    pub const STRIDE_PLANE: u32 = 0x100;
    pub const CTL: u32 = 0x7_0180;
    pub const STRIDE: u32 = 0x7_0188;
    pub const POS: u32 = 0x7_018c;
    pub const SIZE: u32 = 0x7_0190;
    pub const KEY_VALUE: u32 = 0x7_0194;
    pub const KEY_MASK: u32 = 0x7_0198;
    pub const SURF: u32 = 0x7_019c;
    pub const KEY_MAX: u32 = 0x7_01a0;
    pub const OFFSET: u32 = 0x7_01a4;
    pub const SURF_LIVE: u32 = 0x7_01ac;
    /// The second surface of a compressed or two-plane picture.
    pub const AUX_DISTANCE: u32 = 0x7_01c0;
    pub const AUX_OFFSET: u32 = 0x7_01c4;
    /// Watermark level 0; four bytes on for each of the eight levels.
    pub const WM: u32 = 0x7_0240;
    pub const WM_TRANS: u32 = 0x7_0268;
    pub const BUF_CFG: u32 = 0x7_027c;
}
