// SPDX-License-Identifier: BSD-2-Clause
//! Where the display subsystem's registers are, from its base (README §4, §5; chapter 01 §1,
//! §3 to §6, §8, §10, §11; chapter 02 §2).
//!
//! Where the Radxa Dragon Q8B's firmware shows the specification wrong, the board is followed,
//! and the place says so.

/// The subsystem's version, its major number in the top four bits: 8 on the SC8280XP (the
/// Radxa Dragon Q8B reads `0x8000_0000`).
pub const MDSS_HW_VERSION: u32 = 0x0;
/// Which of its blocks raise its one interrupt; it clears when they do.
pub const MDSS_INTR_STATUS: u32 = 0x10;
pub const MDSS_INTR_DPU: u32 = 1 << 0;
/// The two serial display interfaces and the four DisplayPort controllers.
pub const MDSS_INTR_OTHERS: u32 = 0xF030;
/// DisplayPort controller 0's bit; the others follow it.
pub const MDSS_INTR_DISPLAYPORT_SHIFT: u32 = 12;

/// The display processor.
pub const DPU: u32 = 0x1000;
/// Its interrupts: which are let through, which were raised, and the register that forgets
/// those written to it. The specification has the first two the other way round; firmware,
/// which takes no interrupts, leaves 0 in the first and the running interface's frame bit in
/// the second, with the subsystem's interrupt not raised.
pub const INTR_EN: u32 = DPU + 0x10;
pub const INTR_STATUS: u32 = DPU + 0x14;
pub const INTR_CLEAR: u32 = DPU + 0x18;

/// The control paths.
pub const CTLS: usize = 6;
#[must_use]
pub const fn ctl(n: usize) -> u32 {
    const AT: [u32; CTLS] = [0x1_5000, 0x1_6000, 0x1_7000, 0x1_8000, 0x1_9000, 0x1_A000];
    DPU + AT[n % CTLS]
}
/// Which stage of mixer `lm` each source pipe is on.
#[must_use]
pub const fn ctl_layer(lm: usize) -> u32 {
    const AT: [u32; MIXERS] = [0x00, 0x04, 0x08, 0x0C, 0x10, 0x24];
    AT[lm % MIXERS]
}
/// The register with the upper bit of each stage, and the second rectangles' stages.
#[must_use]
pub const fn ctl_layer_ext(lm: usize) -> u32 {
    0x40 + ctl_layer_ext2(lm) - 0x70
}
/// As [`ctl_layer`], for the pipes that have no room there.
#[must_use]
pub const fn ctl_layer_ext2(lm: usize) -> u32 {
    const AT: [u32; MIXERS] = [0x70, 0x74, 0x78, 0x7C, 0x80, 0x84];
    AT[lm % MIXERS]
}
pub const CTL_FLUSH: u32 = 0x18;
pub const CTL_MERGE_3D_ACTIVE: u32 = 0xE4;
pub const CTL_DSC_ACTIVE: u32 = 0xE8;
pub const CTL_INTF_ACTIVE: u32 = 0xF4;
pub const CTL_FETCH_PIPE_ACTIVE: u32 = 0xFC;
pub const CTL_LAYER_ACTIVE: u32 = 0x130;

/// A source pipe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pipe {
    pub name: &'static str,
    pub base: u32,
    /// Its bit in a control path's flush register.
    pub flush: u32,
    /// Its bit among a control path's fetching pipes.
    pub fetch: u32,
    /// Where its stage on a mixer is: in the second register, and the shift.
    pub stage: (bool, u32),
}

const fn pipe(name: &'static str, at: u32, flush: u32, fetch: u32, stage: (bool, u32)) -> Pipe {
    Pipe {
        name,
        base: DPU + at,
        flush: 1 << flush,
        fetch: 1 << fetch,
        stage,
    }
}

/// The four pipes with a scaler and the four without.
pub const PIPES: [Pipe; 8] = [
    pipe("VIG0", 0x4000, 0, 16, (false, 0)),
    pipe("VIG1", 0x6000, 1, 17, (false, 3)),
    pipe("VIG2", 0x8000, 2, 18, (false, 6)),
    pipe("VIG3", 0xA000, 18, 19, (false, 26)),
    pipe("DMA0", 0x2_4000, 11, 0, (false, 18)),
    pipe("DMA1", 0x2_6000, 12, 1, (false, 21)),
    pipe("DMA2", 0x2_8000, 24, 2, (true, 0)),
    pipe("DMA3", 0x2_A000, 25, 3, (true, 3)),
];

pub const SSPP_SRC_SIZE: u32 = 0x00;
pub const SSPP_SRC_IMG_SIZE: u32 = 0x04;
pub const SSPP_SRC_XY: u32 = 0x08;
pub const SSPP_OUT_SIZE: u32 = 0x0C;
pub const SSPP_OUT_XY: u32 = 0x10;
pub const SSPP_SRC0_ADDR: u32 = 0x14;
pub const SSPP_SRC_YSTRIDE0: u32 = 0x24;
pub const SSPP_SRC_FORMAT: u32 = 0x30;
pub const SSPP_SRC_UNPACK_PATTERN: u32 = 0x34;
pub const SSPP_SRC_OP_MODE: u32 = 0x38;

/// A buffer of four bytes a pixel, blue first, in lines. The bits of [`FORMAT_FOURTH`] say
/// what the fourth byte is for; firmware shows its framebuffer, whose fourth byte means
/// nothing, with bit 8 set (which the specification calls ten bits a colour).
pub const FORMAT_BGRX: u32 = 0x0002_36FF;
pub const FORMAT_FOURTH: u32 = 1 << 8 | 1 << 19;
pub const UNPACK_BGRX: u32 = 0x0302_0001;

/// The layer mixers.
pub const MIXERS: usize = 6;
#[must_use]
pub const fn mixer(n: usize) -> u32 {
    const AT: [u32; MIXERS] = [0x4_4000, 0x4_5000, 0x4_6000, 0x4_7000, 0x4_8000, 0x4_9000];
    DPU + AT[n % MIXERS]
}
pub const LM_OUT_SIZE: u32 = 0x04;

/// A timing interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Interface {
    pub base: u32,
    /// Its bits in the display processor's interrupt registers.
    pub frame: u32,
    pub underrun: u32,
}

const fn interface(n: u32, underrun: u32) -> Interface {
    Interface {
        base: DPU + 0x3_4000 + 0x1000 * n,
        frame: 1 << (underrun + 1),
        underrun: 1 << underrun,
    }
}

pub const INTERFACES: [Interface; 9] = [
    interface(0, 24),
    interface(1, 26),
    interface(2, 28),
    interface(3, 30),
    interface(4, 20),
    interface(5, 22),
    interface(6, 16),
    interface(7, 18),
    interface(8, 12),
];

pub const INTF_TIMING_ENGINE_EN: u32 = 0x00;
/// A line's length and its pulse's, in cycles of the pixel clock: with two pixels a cycle,
/// half the pixels.
pub const INTF_HSYNC_CTL: u32 = 0x08;
/// A frame's length in those cycles.
pub const INTF_VSYNC_PERIOD_F0: u32 = 0x0C;

/// The four DisplayPort controllers.
pub const DISPLAYPORT: [u32; 4] = [0x9_0000, 0x9_8000, 0x9_A000, 0xA_0000];
/// A controller's side channel. What the first interrupt register raises for it, each with
/// the bit above it to forget it and the one above that to let it through.
pub const DP_AUX_I2C_DONE: u32 = 1 << 0;
/// A message went well, to the sink itself or through it. (The specification has this bit as
/// a wrong address; the Radxa Dragon Q8B raises it for every good message. The bits after it
/// are taken to follow in the specification's order; the first of them is what that board
/// raises for the I2C message that ends a transfer.)
pub const DP_AUX_NATIVE_DONE: u32 = 1 << 3;
pub const DP_AUX_WRONG_ADDRESS: u32 = 1 << 6;
pub const DP_AUX_TIMEOUT: u32 = 1 << 9;
pub const DP_AUX_REFUSED: u32 = 1 << 12;
pub const DP_AUX_WRONG_COUNT: u32 = 1 << 15;
pub const DP_AUX_TRANSCEIVER: u32 = 1 << 18;
pub const DP_AUX_DONE: u32 = DP_AUX_I2C_DONE | DP_AUX_NATIVE_DONE;
pub const DP_AUX_CAUSES: u32 = 0x4_9249;
pub const DP_AUX_ENABLES: u32 = 0x12_4924;
/// Its control: enabled, and held in reset. The channel's registers are where the Radxa
/// Dragon Q8B's firmware has them, sixteen bytes above the specification's places.
pub const DP_AUX_CTRL: u32 = 0x230;
pub const DP_AUX_CTRL_ENABLE: u32 = 1 << 0;
/// A message's bytes, one a write or a read; the first with the bit that starts at byte 0.
pub const DP_AUX_DATA: u32 = 0x234;
pub const DP_AUX_DATA_READ: u32 = 1 << 0;
pub const DP_AUX_DATA_INDEX_WRITE: u32 = 1 << 31;
/// How many bytes go out, less one, and how.
pub const DP_AUX_TRANS_CTRL: u32 = 0x238;
/// How the last message went.
pub const DP_AUX_STATUS: u32 = 0x244;
pub const DP_AUX_TRANS_I2C: u32 = 1 << 8;
pub const DP_AUX_TRANS_GO: u32 = 1 << 9;
pub const DP_AUX_TRANS_NO_ADDRESS: u32 = 1 << 10;
pub const DP_AUX_TRANS_NO_STOP: u32 = 1 << 11;
/// What a controller tells the monitor of the mode, in pixels and lines: both totals; from the
/// start of each pulse to the picture; the pulses' lengths, each with a bit above it for a low
/// pulse; the picture's size. The lines are in the upper halves.
/// They are where the Radxa Dragon Q8B's firmware has them, four bytes above the
/// specification's places.
pub const DP_TOTAL_HOR_VER: u32 = 0x41C;
pub const DP_START_HOR_VER_FROM_SYNC: u32 = 0x420;
pub const DP_HSYNC_VSYNC_WIDTH_POLARITY: u32 = 0x424;
pub const DP_ACTIVE_HOR_VER: u32 = 0x428;
/// A controller's interrupt registers, status, acknowledgement and enable bits in each.
pub const DP_INTR_STATUS: [u32; 2] = [0x20, 0x24];
/// The status bits of those registers: every third.
pub const DP_INTR_CAUSES: u32 = 0x0924_9249;
