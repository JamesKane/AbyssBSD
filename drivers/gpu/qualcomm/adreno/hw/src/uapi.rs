// SPDX-License-Identifier: MIT
// Copyright (C) 2013 Red Hat
// Author: Rob Clark <robdclark@gmail.com>
// Copyright (c) 2026 The AbyssBSD Project
//! The `msm` driver's interface for user space: request numbers, structure layouts (as byte
//! offsets) and constants, from the MIT-licensed `msm_drm.h`, with the values an Adreno 690
//! answers with from the clean-room specification's chapter 04. Arguments are read and written
//! little-endian, field by field.

/// What `DRM_IOCTL_VERSION` says. The minor is the last before the requests that bind
/// addresses explicitly, which the driver does not have.
pub const NAME: &str = "msm";
pub const DESC: &str = "MSM Snapdragon";
pub const DATE: &str = "20130625";
pub const MAJOR: i32 = 1;
pub const MINOR: i32 = 12;

/// The requests, from `DRM_COMMAND_BASE`.
pub const GET_PARAM: u8 = 0x40;
pub const SET_PARAM: u8 = 0x41;
pub const GEM_NEW: u8 = 0x42;
pub const GEM_INFO: u8 = 0x43;
pub const GEM_CPU_PREP: u8 = 0x44;
pub const GEM_CPU_FINI: u8 = 0x45;
pub const GEM_SUBMIT: u8 = 0x46;
pub const WAIT_FENCE: u8 = 0x47;
pub const GEM_MADVISE: u8 = 0x48;
pub const SUBMITQUEUE_NEW: u8 = 0x4A;
pub const SUBMITQUEUE_CLOSE: u8 = 0x4B;
pub const SUBMITQUEUE_QUERY: u8 = 0x4C;

/// The sizes of their arguments.
pub const PARAM_SIZE: usize = 24;
pub const GEM_NEW_SIZE: usize = 16;
pub const GEM_INFO_SIZE: usize = 24;
pub const CPU_PREP_SIZE: usize = 24;
pub const SUBMIT_SIZE: usize = 72;
pub const WAIT_FENCE_SIZE: usize = 32;
pub const MADVISE_SIZE: usize = 12;
pub const QUEUE_SIZE: usize = 12;
pub const QUEUE_QUERY_SIZE: usize = 24;
/// The elements of a submission's arrays.
pub const SUBMIT_BO_SIZE: usize = 16;
pub const SUBMIT_CMD_SIZE: usize = 32;
pub const SYNCOBJ_SIZE: usize = 16;

pub const PIPE_3D0: u32 = 0x10;
pub const PIPE_MASK: u32 = 0xFFFF;

pub const PARAM_GPU_ID: u32 = 0x01;
pub const PARAM_GMEM_SIZE: u32 = 0x02;
pub const PARAM_CHIP_ID: u32 = 0x03;
pub const PARAM_MAX_FREQ: u32 = 0x04;
pub const PARAM_TIMESTAMP: u32 = 0x05;
pub const PARAM_GMEM_BASE: u32 = 0x06;
pub const PARAM_PRIORITIES: u32 = 0x07;
pub const PARAM_PP_PGTABLE: u32 = 0x08;
pub const PARAM_FAULTS: u32 = 0x09;
pub const PARAM_SUSPENDS: u32 = 0x0A;
pub const PARAM_SYSPROF: u32 = 0x0B;
pub const PARAM_COMM: u32 = 0x0C;
pub const PARAM_CMDLINE: u32 = 0x0D;
pub const PARAM_VA_START: u32 = 0x0E;
pub const PARAM_VA_SIZE: u32 = 0x0F;
pub const PARAM_HIGHEST_BANK_BIT: u32 = 0x10;
pub const PARAM_RAYTRACING: u32 = 0x11;
pub const PARAM_UBWC_SWIZZLE: u32 = 0x12;
pub const PARAM_MACROTILE_MODE: u32 = 0x13;
pub const PARAM_UCHE_TRAP_BASE: u32 = 0x14;
pub const PARAM_HAS_PRR: u32 = 0x15;
pub const PARAM_EN_VM_BIND: u32 = 0x16;
pub const PARAM_AQE: u32 = 0x17;

/// What an Adreno 690 on the SC8280XP answers (04 §3.2).
pub const CHIP_ID: u64 = 0x0000_FFFF_0609_0000;
pub const GMEM_SIZE: u64 = 0x0040_0000;
pub const MAX_FREQ: u64 = 690_000_000;
/// One ring, three levels in it.
pub const PRIORITIES: u32 = 3;
/// A process's addresses: from 4 GiB to the end of what 48 bits name.
pub const VA_START: u64 = 0x1_0000_0000;
pub const VA_SIZE: u64 = (1 << 48) - VA_START;
pub const HIGHEST_BANK_BIT: u64 = 16;
pub const UBWC_SWIZZLE: u64 = 6;
pub const MACROTILE_MODE: u64 = 1;
pub const UCHE_TRAP_BASE: u64 = 0x0001_FFFF_FFFF_F000;

pub const BO_SCANOUT: u32 = 0x0000_0001;
pub const BO_GPU_READONLY: u32 = 0x0000_0002;
pub const BO_NO_SHARE: u32 = 0x0000_0004;
pub const BO_CACHE_MASK: u32 = 0x000F_0000;
pub const BO_CACHED: u32 = 0x0001_0000;
pub const BO_WC: u32 = 0x0002_0000;
pub const BO_UNCACHED: u32 = 0x0004_0000;
pub const BO_CACHED_COHERENT: u32 = 0x0008_0000;
pub const BO_FLAGS: u32 = BO_SCANOUT | BO_GPU_READONLY | BO_NO_SHARE | BO_CACHE_MASK;

pub const INFO_GET_OFFSET: u32 = 0x00;
pub const INFO_GET_IOVA: u32 = 0x01;
pub const INFO_SET_NAME: u32 = 0x02;
pub const INFO_GET_NAME: u32 = 0x03;
pub const INFO_SET_IOVA: u32 = 0x04;
pub const INFO_GET_FLAGS: u32 = 0x05;
pub const INFO_SET_METADATA: u32 = 0x06;
pub const INFO_GET_METADATA: u32 = 0x07;

pub const PREP_READ: u32 = 0x01;
pub const PREP_WRITE: u32 = 0x02;
pub const PREP_NOSYNC: u32 = 0x04;
pub const PREP_BOOST: u32 = 0x08;
pub const PREP_FLAGS: u32 = PREP_READ | PREP_WRITE | PREP_NOSYNC | PREP_BOOST;

pub const MADV_WILLNEED: u32 = 0;
pub const MADV_DONTNEED: u32 = 1;

pub const SUBMIT_CMD_BUF: u32 = 1;
pub const SUBMIT_CMD_IB_TARGET_BUF: u32 = 2;
pub const SUBMIT_CMD_CTX_RESTORE_BUF: u32 = 3;

pub const SUBMIT_BO_READ: u32 = 0x1;
pub const SUBMIT_BO_WRITE: u32 = 0x2;
pub const SUBMIT_BO_DUMP: u32 = 0x4;
pub const SUBMIT_BO_NO_IMPLICIT: u32 = 0x8;
pub const SUBMIT_BO_FLAGS: u32 =
    SUBMIT_BO_READ | SUBMIT_BO_WRITE | SUBMIT_BO_DUMP | SUBMIT_BO_NO_IMPLICIT;

pub const SUBMIT_NO_IMPLICIT: u32 = 0x8000_0000;
pub const SUBMIT_FENCE_FD_IN: u32 = 0x4000_0000;
pub const SUBMIT_FENCE_FD_OUT: u32 = 0x2000_0000;
pub const SUBMIT_SUDO: u32 = 0x1000_0000;
pub const SUBMIT_SYNCOBJ_IN: u32 = 0x0800_0000;
pub const SUBMIT_SYNCOBJ_OUT: u32 = 0x0400_0000;
pub const SUBMIT_FENCE_SN_IN: u32 = 0x0200_0000;
/// Those the driver takes: commands never run outside register protection, and no one names
/// a submission's number before it is given out.
pub const SUBMIT_FLAGS: u32 = SUBMIT_NO_IMPLICIT
    | SUBMIT_FENCE_FD_IN
    | SUBMIT_FENCE_FD_OUT
    | SUBMIT_SYNCOBJ_IN
    | SUBMIT_SYNCOBJ_OUT;

pub const SYNCOBJ_RESET: u32 = 0x1;

pub const QUEUE_PARAM_FAULTS: u32 = 0;

/// The most a submission may name, and the most a command buffer may hold (the command
/// packet's size field).
pub const MAX_BOS: u32 = 8192;
pub const MAX_CMDS: u32 = 64;
pub const MAX_SYNCOBJS: u32 = 256;
pub const MAX_CMD_WORDS: u32 = 0xF_FFFF;

/// A 32-bit field. The argument is as long as the request says: a field beyond it reads 0.
#[must_use]
pub fn u32_at(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4)
        .and_then(|s| s.try_into().ok())
        .map_or(0, u32::from_le_bytes)
}

#[must_use]
pub fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from(u32_at(b, at)) | u64::from(u32_at(b, at + 4)) << 32
}

pub fn put_u32(b: &mut [u8], at: usize, v: u32) {
    if let Some(s) = b.get_mut(at..at + 4) {
        s.copy_from_slice(&v.to_le_bytes());
    }
}

pub fn put_u64(b: &mut [u8], at: usize, v: u64) {
    if let Some(s) = b.get_mut(at..at + 8) {
        s.copy_from_slice(&v.to_le_bytes());
    }
}

/// A command buffer of a submission, as given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cmd {
    /// Whether it runs only when the process's table was not the one loaded.
    pub restore: bool,
    /// Which of the submission's buffers it is in, and where.
    pub bo: u32,
    pub offset: u32,
    pub words: u32,
}

/// What is wrong with a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Invalid;

impl Cmd {
    /// Reads one element of the array of commands, for a submission with `bos` buffers.
    ///
    /// # Errors
    ///
    /// [`Invalid`]: a kind the driver does not run, relocations (which this generation
    /// forbids), a buffer that is not the submission's, or a span that is not whole words.
    pub fn parse(b: &[u8], bos: u32) -> Result<Self, Invalid> {
        let (kind, bo, offset, size) = (u32_at(b, 0), u32_at(b, 4), u32_at(b, 8), u32_at(b, 12));
        let (pad, relocs) = (u32_at(b, 16), u32_at(b, 20));
        let restore = match kind {
            SUBMIT_CMD_BUF => false,
            SUBMIT_CMD_CTX_RESTORE_BUF => true,
            _ => return Err(Invalid),
        };
        if pad != 0
            || relocs != 0
            || bo >= bos
            || !offset.is_multiple_of(4)
            || !size.is_multiple_of(4)
        {
            return Err(Invalid);
        }
        let words = size / 4;
        if words == 0 || words > MAX_CMD_WORDS {
            return Err(Invalid);
        }
        Ok(Self {
            restore,
            bo,
            offset,
            words,
        })
    }
}

/// A synchronisation object of a submission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyncObj {
    pub handle: u32,
    /// To be emptied once waited for.
    pub reset: bool,
    /// The point on its timeline, 0 for one without.
    pub point: u64,
}

impl SyncObj {
    /// Reads one element.
    ///
    /// # Errors
    ///
    /// [`Invalid`] for a flag that is not known.
    pub fn parse(b: &[u8]) -> Result<Self, Invalid> {
        let flags = u32_at(b, 4);
        if flags & !SYNCOBJ_RESET != 0 {
            return Err(Invalid);
        }
        Ok(Self {
            handle: u32_at(b, 0),
            reset: flags & SYNCOBJ_RESET != 0,
            point: u64_at(b, 8),
        })
    }
}

/// The answer to a query that is a plain number: `None` for one that is not, or not known.
#[must_use]
pub fn constant(param: u32) -> Option<u64> {
    Some(match param {
        PARAM_GPU_ID | PARAM_GMEM_BASE | PARAM_PP_PGTABLE | PARAM_SUSPENDS | PARAM_RAYTRACING
        | PARAM_HAS_PRR | PARAM_AQE => 0,
        PARAM_GMEM_SIZE => GMEM_SIZE,
        PARAM_CHIP_ID => CHIP_ID,
        PARAM_MAX_FREQ => MAX_FREQ,
        PARAM_PRIORITIES => u64::from(PRIORITIES),
        PARAM_VA_START => VA_START,
        PARAM_VA_SIZE => VA_SIZE,
        PARAM_HIGHEST_BANK_BIT => HIGHEST_BANK_BIT,
        PARAM_UBWC_SWIZZLE => UBWC_SWIZZLE,
        PARAM_MACROTILE_MODE => MACROTILE_MODE,
        PARAM_UCHE_TRAP_BASE => UCHE_TRAP_BASE,
        _ => return None,
    })
}
