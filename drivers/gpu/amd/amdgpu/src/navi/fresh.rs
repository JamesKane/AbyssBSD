// SPDX-License-Identifier: MIT
// Copyright 2012-15 Advanced Micro Devices, Inc.
// Copyright 2016-2020 Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! The first pipe where the firmware set none up, for want of a monitor: the
//! values that no mode changes, for one plane of rows, 32 bits a pixel, neither
//! scaled nor converted, 8 bits a colour.
//!
//! Most are what the firmware of a Radeon RX 6750 XT sets with a monitor
//! (tests/corpus/z690a/abyssbsd/navi22-as-found.txt). Those that were not
//! captured are the reference's (`dcn30_hubbub.c`, `dcn30_hubp.c`,
//! `dcn30_dpp.c`, `dcn10_dpp_dscl.c`, `dcn20_hwseq.c`, `dcn10_mpc.c`,
//! `dcn10_opp.c`, `dcn30_optc.c`). A register that neither tells of keeps what
//! it has: the chip's own value, for nobody used it.

/// 1, as the pixel pipe and the blender write it.
const ONE: u32 = 0x1_f000;
/// `MPC_OUT0_DENORM_*`: a colour from 0 to all ones.
const WHOLE: u32 = 0x00ff_f000;

/// `DCN_VM_FB_LOCATION_BASE` and the five after it say where memory is, as
/// these of the memory hub do (`hubbub3_init_dchub_sys_ctx`).
pub(super) const MEMORY: [(usize, usize); 6] = [
    (0xe54c, 0x6_a1b0),
    (0xe550, 0x6_a1b4),
    (0xe554, 0x6_a15c),
    (0xe558, 0x6_a1bc),
    (0xe55c, 0x6_a1b8),
    (0xe560, 0x6_a1c0),
];

/// Registers in a row, by the first one's byte address, and their values.
pub(super) const VALUES: &[(usize, &[u32])] = &[
    (0x5d8, &[0]),
    (0x564, &[0]),
    // The hub's limits, then four sets of watermarks: one set, four times
    // (`hubbub3_init_watermarks`).
    (0xe714, &[0x0010_0100, 0xffff_ffff]),
    (0xe720, &[2]),
    (0xe724, &[0x1fe, 0, 0xeef, 0xeef, 0x4ee8]),
    (0xe738, &[0x1fe, 0, 0xeef, 0xeef, 0x4ee8]),
    (0xe74c, &[0x1fe, 0, 0xeef, 0xeef, 0x4ee8]),
    (0xe760, &[0x1fe, 0, 0xeef, 0xeef, 0x4ee8]),
    (0xe7fc, &[0; 8]),
    // The plane: 32 bits, rows, from the corner; its requests' sizes.
    (0xea94, &[8, 0, 0x80]),
    (0xeaa4, &[0, 0x05a0_0a00]),
    (0xeac4, &[0x055d_0300, 0]),
    // `HUBP0_HUBPREQ_DEBUG_DB`, `HUBP0_HUBPREQ_DEBUG` (`hubp3_init`).
    (0xead8, &[1 << 8, 1 << 26]),
    // The pitch, less one.
    (0xeb1c, &[super::pipe::FRESH_PITCH]),
    (0xeb24, &[0]),
    (0xeb68, &[0]),
    // Deadlines.
    (
        0xeba4,
        &[
            0x55,
            0x0692_0000,
            0xe000_50aa,
            0x0800_0000,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    ),
    (0xebd4, &[0, 0]),
    // Fetch times, from `HUBPREQ0_BLANK_OFFSET_0` on.
    (
        0xec10,
        &[
            0x0026_0017,
            0x1136,
            0x0001_e641,
            0,
            0x2808_0000,
            0x0008_0000,
            0x301,
            0x1a4,
            0,
            0x1a4,
            0,
            0,
            0,
            0,
            0x200,
            0xd249,
            0,
            0,
            0x20,
            0xd24,
            0,
            0,
            0,
            0,
        ],
    ),
    (0xec74, &[0x0001_4e5e, 0x3fff]),
    (0xec8c, &[0; 6]),
    (0xecb0, &[0x00e4_0000]),
    // The pixel pipe: 32 bits, the colours in their order, no colour made
    // transparent (`dpp3_cnv_setup`).
    (0x1_063c, &[8, 0x2400_0000]),
    (0x1_065c, &[0]),
    // No conversion before the scaler, none of the alpha.
    (0x1_0678, &[0, 0]),
    (0x1_06b4, &[0, 0]),
    // The scaler lets through (`dpp1_dscl_set_scaler_manual_scale`).
    (0x1_06ec, &[0]),
    (0x1_06f4, &[0]),
    (
        0x1_0730,
        &[
            0,
            0,
            0,
            0x0070_0a70,
            0x0026_05c6,
            0,
            0x05a0_0a00,
            0x05a0_0a00,
            0,
            63 << 8,
        ],
    ),
    // `CM0_CM_CONTROL`, `CM0_CM_POST_CSC_CONTROL`, `CM0_CM_GAMUT_REMAP_CONTROL`,
    // the biases: no conversion after it either.
    (0x1_0780, &[0, 0]),
    (0x1_07b8, &[0]),
    (0x1_07ec, &[0, 0]),
    (0x1_0a44, &[ONE]),
    (0x1_0a54, &[0]),
    // The blender: this plane alone, on black (`dcn20_update_mpcc`).
    (0x2_4000, &[0, 0, 0, 0xffff_0461, 0, 0]),
    (0x2_4018, &[ONE, ONE, ONE, 0, 0, 0]),
    // `MPCC_OGAM0_MPCC_GAMUT_REMAP_MODE`: none.
    (0x2_452c, &[0]),
    // Its output, for 8 bits a colour (`mpc1_set_denorm`).
    (0x2_5600, &[0x4100, 2 << 24 | WHOLE, WHOLE, WHOLE]),
    (0x2_5660, &[0, 0]),
    // The output's format: 8 bits spread over 12 (`opp1_set_dyn_expansion`),
    // no clamp, no test pattern.
    (0x1_33fc, &[1 << 4 | 1, 0, 0]),
    (0x1_3414, &[0]),
    (0x1_3450, &[0, 0, 0x0a00_05a0]),
    // One pipe for the picture (`optc3_set_odm_bypass`).
    (0x1_3e30, &[0]),
    (0x1_3e40, &[0]),
    // The timing generator: every frame as long as the others.
    (
        0x1_3fa8,
        &[0xa9f, 0x0070_0a70, 0x0020_0000, 0, 0, 0x5c8, 0, 0],
    ),
    (0x1_3fc8, &[0, 0]),
    (0x1_3fd8, &[0x0026_05c6, 0x0005_0000, 0]),
    (0x1_4078, &[0, 0]),
    (0x1_411c, &[0xd, 0x0140_02a8, 0x12c]),
    (0x1_413c, &[0, 0]),
    // `OTG0_PIXEL_RATE_CNTL`, `DCHUBBUB_GLOBAL_TIMER_CNTL`, `HUBP0_DCHUBP_CNTL`.
    (0x500, &[0x10]),
    (0xe77c, &[0x1002]),
    (0xeacc, &[1]),
    // `HUBPREQ0_DCSURF_FLIP_CONTROL`.
    (0xeb6c, &[0x0410_0000]),
    // `OTG0_OTG_CONTROL`, off.
    (0x1_4004, &[0x1300]),
    (0x1_406c, &[0]),
];
