// SPDX-License-Identifier: MIT
// Copyright 2003 Tungsten Graphics, Inc., Cedar Park, Texas.
// Copyright (c) 2003-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! What programs ask of the engines (`i915_drm.h`): the requests' numbers, and
//! where the parts of their arguments are. A short argument, of an older
//! program, reads as zeroes past its end.

use abi::errno::Errno;
use drm::IoctlCx;

pub(super) const GETPARAM: u8 = 0x46;
pub(super) const EXECBUFFER2: u8 = 0x69;
pub(super) const BUSY: u8 = 0x57;
pub(super) const THROTTLE: u8 = 0x58;
pub(super) const CREATE: u8 = 0x5b;
pub(super) const PREAD: u8 = 0x5c;
pub(super) const PWRITE: u8 = 0x5d;
pub(super) const MMAP: u8 = 0x5e;
pub(super) const SET_DOMAIN: u8 = 0x5f;
pub(super) const SW_FINISH: u8 = 0x60;
pub(super) const SET_TILING: u8 = 0x61;
pub(super) const GET_TILING: u8 = 0x62;
pub(super) const GET_APERTURE: u8 = 0x63;
pub(super) const MMAP_OFFSET: u8 = 0x64;
pub(super) const PIPE_OF_CRTC: u8 = 0x65;
pub(super) const MADVISE: u8 = 0x66;
pub(super) const WAIT: u8 = 0x6c;
pub(super) const CONTEXT_CREATE: u8 = 0x6d;
pub(super) const CONTEXT_DESTROY: u8 = 0x6e;
pub(super) const SET_CACHING: u8 = 0x6f;
pub(super) const GET_CACHING: u8 = 0x70;
pub(super) const REG_READ: u8 = 0x71;
pub(super) const GET_RESET_STATS: u8 = 0x72;
pub(super) const USERPTR: u8 = 0x73;
pub(super) const CONTEXT_GETPARAM: u8 = 0x74;
pub(super) const CONTEXT_SETPARAM: u8 = 0x75;
pub(super) const PERF_OPEN: u8 = 0x76;
pub(super) const QUERY: u8 = 0x79;
pub(super) const VM_CREATE: u8 = 0x7a;
pub(super) const VM_DESTROY: u8 = 0x7b;
pub(super) const CREATE_EXT: u8 = 0x7c;

/// Of an execution (`I915_EXEC_*`).
pub(super) mod exec {
    /// Which engine, by the context's own list or by the old names.
    pub(in super::super) const ENGINE: u64 = 0x3f;
    pub(in super::super) const SOL_RESET: u64 = 1 << 8;
    pub(in super::super) const SECURE: u64 = 1 << 9;
    pub(in super::super) const NO_RELOC: u64 = 1 << 11;
    pub(in super::super) const HANDLE_LUT: u64 = 1 << 12;
    pub(in super::super) const VIDEO_ENGINE: u64 = 3 << 13;
    pub(in super::super) const FENCE_IN: u64 = 1 << 16;
    pub(in super::super) const FENCE_OUT: u64 = 1 << 17;
    pub(in super::super) const BATCH_FIRST: u64 = 1 << 18;
    pub(in super::super) const FENCE_ARRAY: u64 = 1 << 19;
    pub(in super::super) const EXTENSIONS: u64 = 1 << 21;
    /// Constants' addressing, the resource streamer, fences on another job's
    /// start, and what nobody has a meaning for.
    pub(in super::super) const REFUSED: u64 = 3 << 6 | 1 << 15 | 1 << 20 | !0 << 22;
}

/// Of a buffer in an execution (`EXEC_OBJECT_*`).
pub(super) mod object {
    pub(in super::super) const BYTES: usize = 56;
    pub(in super::super) const NEEDS_GLOBAL: u64 = 1 << 1;
    pub(in super::super) const WRITE: u64 = 1 << 2;
    pub(in super::super) const HIGH: u64 = 1 << 3;
    pub(in super::super) const PINNED: u64 = 1 << 4;
    pub(in super::super) const PAD: u64 = 1 << 5;
    pub(in super::super) const ASYNC: u64 = 1 << 6;
    pub(in super::super) const REFUSED: u64 = NEEDS_GLOBAL | !0 << 8;
}

/// Of a fence in an execution (`I915_EXEC_FENCE_*`).
pub(super) const FENCE_WAIT: u32 = 1;
pub(super) const FENCE_SIGNAL: u32 = 2;

/// Of a context (`I915_CONTEXT_PARAM_*`).
pub(super) mod context {
    pub(in super::super) const GTT_SIZE: u64 = 3;
    pub(in super::super) const NO_ERROR_CAPTURE: u64 = 4;
    pub(in super::super) const BANNABLE: u64 = 5;
    pub(in super::super) const PRIORITY: u64 = 6;
    pub(in super::super) const SSEU: u64 = 7;
    pub(in super::super) const RECOVERABLE: u64 = 8;
    pub(in super::super) const VM: u64 = 9;
    pub(in super::super) const ENGINES: u64 = 0xa;
    pub(in super::super) const PERSISTENCE: u64 = 0xb;
    pub(in super::super) const PROTECTED: u64 = 0xd;

    pub(in super::super) const USE_EXTENSIONS: u32 = 1;
    pub(in super::super) const SINGLE_TIMELINE: u32 = 2;
}

pub(super) fn u16_at(b: &[u8], at: usize) -> u16 {
    b.get(at..at + 2)
        .map_or(0, |s| u16::from_le_bytes([s[0], s[1]]))
}

pub(super) fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from(u16_at(b, at)) | u32::from(u16_at(b, at + 2)) << 16
}

pub(super) fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from(u32_at(b, at)) | u64::from(u32_at(b, at + 4)) << 32
}

pub(super) fn put_u16(b: &mut [u8], at: usize, v: u16) {
    if let Some(s) = b.get_mut(at..at + 2) {
        s.copy_from_slice(&v.to_le_bytes());
    }
}

pub(super) fn put_u32(b: &mut [u8], at: usize, v: u32) {
    if let Some(s) = b.get_mut(at..at + 4) {
        s.copy_from_slice(&v.to_le_bytes());
    }
}

pub(super) fn put_u64(b: &mut [u8], at: usize, v: u64) {
    if let Some(s) = b.get_mut(at..at + 8) {
        s.copy_from_slice(&v.to_le_bytes());
    }
}

/// Goes through a chain of extensions, `f` getting each one's name and
/// address (`i915_user_extensions`).
pub(super) fn extensions(
    cx: &IoctlCx<'_>,
    first: u64,
    f: &mut dyn FnMut(u32, u64) -> Result<(), Errno>,
) -> Result<(), Errno> {
    const MOST: u32 = 512;
    let mut at = first;
    for _ in 0..MOST {
        if at == 0 {
            return Ok(());
        }
        let mut head = [0; 32];
        cx.copy_in(&mut head, at)?;
        if head[12..].iter().any(|b| *b != 0) {
            return Err(Errno::EINVAL);
        }
        f(u32_at(&head, 8), at)?;
        at = u64_at(&head, 0);
    }
    if at == 0 { Ok(()) } else { Err(Errno::E2BIG) }
}

/// For requests that have no extensions yet.
pub(super) fn no_extensions(cx: &IoctlCx<'_>, first: u64) -> Result<(), Errno> {
    extensions(cx, first, &mut |_, _| Err(Errno::EINVAL))
}

/// `count` elements of `each` bytes from the program's memory.
pub(super) fn array(
    cx: &IoctlCx<'_>,
    at: u64,
    count: u64,
    each: usize,
) -> Result<alloc::vec::Vec<u8>, Errno> {
    /// More than any program has use for.
    const MOST: usize = 64 << 20;
    let bytes = usize::try_from(count)
        .ok()
        .and_then(|n| n.checked_mul(each))
        .filter(|n| *n <= MOST)
        .ok_or(Errno::EINVAL)?;
    let mut out = alloc::vec::Vec::new();
    out.try_reserve_exact(bytes).map_err(|_| Errno::ENOMEM)?;
    out.resize(bytes, 0);
    if bytes != 0 {
        cx.copy_in(&mut out, at)?;
    }
    Ok(out)
}
