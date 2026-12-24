// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! What a program is told of the GPU (`i915_getparam.c`, `i915_query.c`).

use alloc::vec::Vec;

use abi::errno::Errno;
use drm::IoctlCx;
use i915::engine::Engine;
use i915::workarounds::Shape;

use super::uapi::{array, put_u16, put_u32, put_u64, u32_at, u64_at};
use super::{Render, class};

impl Render {
    /// Parameter `n` (`I915_PARAM_*`).
    fn parameter(&self, n: u32) -> Result<u32, Errno> {
        let shape = self.gt.shape();
        match n {
            4 => Ok(u32::from(self.device)),
            32 => Ok(u32::from(self.revision)),
            // Fences of the global address space, which no program uses here.
            6 => Ok(32),
            // The video, copy and enhancement engines.
            10 | 11 | 22 => Ok(1),
            // How the copy engine's batches are checked.
            28 => Ok(10),
            // Shares the processor's last cache.
            17 => Ok(1),
            // An address space for each context, of 48 bits.
            18 => Ok(3),
            // Buffers, flips, executions, and what every GPU of the reference
            // can do by now.
            5
            | 8
            | 9
            | 12
            | 13
            | 15
            | 16
            | 19
            | 21
            | 24..=26
            | 29
            | 30
            | 37
            | 43..=45
            | 48
            | 49
            | 55 => Ok(1),
            // No overlay, semaphores, privileged batches, write-through
            // memory, second video engine, resource streamer,
            // pooled units, fences on a job's start, or probes of a program's
            // own memory.
            7 | 20 | 23 | 27 | 31 | 36 | 38 | 39 | 53 | 56 => Ok(0),
            33 => Ok(shape.slices.count_ones() * shape.subslices.count_ones()),
            34 => Ok(shape.count()),
            // Each engine by itself.
            35 => Ok(2),
            40 => Ok(4),
            // It is there, with priorities, and takes engines away.
            41 => Ok(7),
            // No firmware for the video engine.
            42 => Err(Errno::EOPNOTSUPP),
            46 => Ok(shape.slices),
            47 => Ok(shape.subslices),
            50 => Ok(Engine::ALL.into_iter().map(|e| 1 << class(e)).sum()),
            51 => self.gt.clock_hz().ok_or(Errno::EIO),
            // The aperture sees what the engines wrote.
            52 => Ok(1),
            // What the first interface had, and protected content.
            1..=3 | 14 | 58 => Err(Errno::ENODEV),
            _ => Err(Errno::EINVAL),
        }
    }

    pub(super) fn getparam(&self, cx: &IoctlCx<'_>, arg: &[u8]) -> Result<usize, Errno> {
        let value = self.parameter(u32_at(arg, 0))?;
        cx.copy_out(u64_at(arg, 8), &value.to_le_bytes())?;
        Ok(0)
    }

    /// What query item `id` says, but for the flags of one.
    fn answer(&self, cx: &IoctlCx<'_>, id: u64) -> Result<Vec<u8>, Errno> {
        match id {
            1 => Ok(topology(self.gt.shape())),
            2 => Ok(engines()),
            4 => Ok(regions(cx.system_memory())),
            // Counters, the firmware's table, geometry, the firmware's
            // version: of GPUs that have them.
            3 | 5..=7 => Err(Errno::ENODEV),
            _ => Err(Errno::EINVAL),
        }
    }

    pub(super) fn query(&self, cx: &IoctlCx<'_>, arg: &[u8]) -> Result<usize, Errno> {
        const ITEM: usize = 24;
        if u32_at(arg, 4) != 0 {
            return Err(Errno::EINVAL);
        }
        let at = u64_at(arg, 8);
        let items = array(cx, at, u64::from(u32_at(arg, 0)), ITEM)?;
        for (n, item) in (0u64..).zip(items.as_chunks::<ITEM>().0) {
            let (id, length, flags) = (u64_at(item, 0), u32_at(item, 8), u32_at(item, 12));
            if id == 0 {
                return Err(Errno::EINVAL);
            }
            let put = |answer: Vec<u8>| {
                let bytes = u32::try_from(answer.len()).map_err(|_| Errno::EINVAL)?;
                if flags != 0 || (length != 0 && length < bytes) {
                    return Err(Errno::EINVAL);
                }
                if length != 0 {
                    // The answer's head says what the program wants more, which is nothing yet.
                    let mut head = [0; 16];
                    let head = &mut head[..answer.len().min(16)];
                    cx.copy_in(head, u64_at(item, 16))?;
                    // The topology's is not looked at.
                    if id != 1 && head.iter().any(|b| *b != 0) {
                        return Err(Errno::EINVAL);
                    }
                    cx.copy_out(u64_at(item, 16), &answer)?;
                }
                Ok(bytes)
            };
            // A failure is the item's, not the request's.
            let said = match self.answer(cx, id).and_then(put) {
                Ok(bytes) => bytes,
                Err(e) => (-e.get()).cast_unsigned(),
            };
            if said != length {
                cx.copy_out(at + n * ITEM as u64 + 8, &said.to_le_bytes())?;
            }
        }
        Ok(0)
    }
}

/// `drm_i915_query_topology_info`: one byte each for the slices, for each
/// slice's subslices, and for each subslice's units.
fn topology(shape: &Shape) -> Vec<u8> {
    const HEAD: usize = 16;
    let slices = shape.units.len();
    let subslices = shape.units[0].len();
    let n = |v: usize| u16::try_from(v).unwrap_or(u16::MAX);
    let byte = |v: u32| v.to_le_bytes()[0];
    let mut out = alloc::vec![0; HEAD];
    let units = 1 + slices;
    for (at, v) in [
        (2, slices),
        (4, subslices),
        (6, 8),
        (8, 1),
        (10, 1),
        (12, units),
        (14, 1),
    ] {
        put_u16(&mut out, at, n(v));
    }
    out.push(byte(shape.slices));
    for s in 0..slices {
        let there = shape.slices & 1 << s != 0;
        out.push(if there { byte(shape.subslices) } else { 0 });
    }
    out.extend(shape.units.iter().flatten());
    out
}

/// `drm_i915_query_engine_info`.
fn engines() -> Vec<u8> {
    const HEAD: usize = 16;
    const EACH: usize = 56;
    const HEVC: u64 = 1;
    const SCALER: u64 = 2;
    let mut out = alloc::vec![0; HEAD];
    let mut count = 0;
    for e in Engine::ALL {
        let mut info = [0; EACH];
        put_u16(&mut info, 0, class(e));
        // It has a logical number, 0.
        put_u64(&mut info, 8, 1);
        let can = if e == Engine::Video { HEVC | SCALER } else { 0 };
        put_u64(&mut info, 16, can);
        out.extend(info);
        count += 1;
    }
    put_u32(&mut out, 0, count);
    out
}

/// `drm_i915_query_memory_regions`: the system's is all there is.
fn regions(bytes: u64) -> Vec<u8> {
    const HEAD: usize = 16;
    const EACH: usize = 88;
    let mut out = alloc::vec![0; HEAD + EACH];
    put_u32(&mut out, 0, 1);
    for at in [8, 16, 24, 32] {
        put_u64(&mut out, HEAD + at, bytes);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::uapi::u16_at;

    #[test]
    fn the_units_of_a_dell() {
        let mut units = [[0; 4]; 3];
        units[0] = [0xff, 0x7f, 0xff, 0];
        let shape = Shape {
            slices: 1,
            subslices: 7,
            units,
        };
        let t = topology(&shape);
        assert_eq!(t.len(), 16 + 1 + 3 + 12);
        let heads: Vec<u16> = (0..8).map(|n| u16_at(&t, 2 * n)).collect();
        assert_eq!(heads, [0, 3, 4, 8, 1, 1, 4, 1]);
        assert_eq!(t[16..20], [1, 7, 0, 0]);
        assert_eq!(t[20..24], [0xff, 0x7f, 0xff, 0]);
        assert!(t[24..].iter().all(|b| *b == 0));
    }

    #[test]
    fn engines_and_memory() {
        let e = engines();
        let count = u32_at(&e, 0) as usize;
        assert_eq!(e.len(), 16 + 56 * count);
        assert_eq!((u16_at(&e, 16), u64_at(&e, 24)), (0, 1));
        let r = regions(5 << 30);
        assert_eq!((r.len(), u32_at(&r, 0)), (104, 1));
        assert_eq!((u64_at(&r, 24), u64_at(&r, 32)), (5 << 30, 5 << 30));
    }
}
