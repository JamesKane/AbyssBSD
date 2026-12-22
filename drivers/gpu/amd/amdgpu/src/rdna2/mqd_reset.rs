// SPDX-License-Identifier: MIT
// Copyright (C) 2019  Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! What the queue registers hold after a reset, in the fields the driver does
//! not set. AMD's driver reads each register and changes only its own fields,
//! so its descriptors carry these; the processor loads the descriptor over
//! the registers, so a zero here takes the hardware's own setting away.
//! (The values: AMD's register headers for GC 10.3, and the graphics queue's
//! read back on the X870E under Linux.)

/// `CP_HQD_PERSISTENT_STATE`: PRELOAD_REQ, PRELOAD_SIZE 0x53, and the
/// quality-of-service switches (bits 21 to 25 and 27).
pub const PERSISTENT_STATE: u32 = 0x0be0_5301;
/// `CP_MQD_CONTROL`: PRIV_STATE.
pub const MQD_CONTROL: u32 = 1 << 8;
/// `CP_HQD_PQ_CONTROL`: MIN_AVAIL_SIZE 3, PQ_EMPTY.
pub const PQ_CONTROL_KEPT: u32 = 3 << 20 | 1 << 15;
/// `CP_GFX_HQD_CNTL`: MIN_AVAILSZ 2, MIN_IB_AVAILSZ 2.
pub const GFX_CNTL_KEPT: u32 = 2 << 20 | 2 << 22;
/// `CP_GFX_HQD_QUANTUM`: enabled, duration 10.
pub const GFX_QUANTUM: u32 = 0xa01;
