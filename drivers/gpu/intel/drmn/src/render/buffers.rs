// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! Programs' buffers: memory of the system, in the processor's cache, which
//! the engines look into. The display does not, so once it has a buffer the
//! engines write that one past the cache, and what the processor wrote is
//! written back before it is shown (`i915_gem_create.c`, `i915_gem_domain.c`,
//! `i915_gem_mman.c`, `i915_gem_tiling.c`).

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use abi::errno::Errno;
use drm::gem::{Gem, Placement};
use drm::{Fence, IoctlCx};
use sched::Sleepable;

use super::uapi::{extensions, no_extensions, put_u32, put_u64, u16_at, u32_at, u64_at};
use super::{Render, class_of_owner};

/// What the driver knows of a buffer.
#[derive(Debug, Default)]
pub(crate) struct Buffer {
    /// The display has it, or had: the engines are to write it to memory.
    shown: AtomicBool,
    /// The cache may hold what the engines wrote.
    dirty: AtomicBool,
    /// A program may write it at any time.
    mapped: AtomicBool,
    /// The program said that it does not need what is in it.
    unwanted: AtomicBool,
    /// How it is tiled, and above 32 bits its stride. For programs, which
    /// ask each other this way.
    tiling: AtomicU64,
}

impl Buffer {
    /// `gem`'s; `None` for one that no program of this interface made.
    fn of(gem: &Gem) -> Option<&Self> {
        gem.tag()?.downcast_ref()
    }

    /// Whether a job that uses `gem` now does so through the cache.
    pub(super) fn cached(gem: &Gem) -> bool {
        let Some(b) = Self::of(gem) else {
            // The display always writes one back.
            return true;
        };
        let cached = !b.shown.load(Ordering::Acquire);
        if cached {
            b.dirty.store(true, Ordering::Release);
        }
        cached
    }

    /// Whether `gem` may be used: not while its program says that it does not need it.
    pub(super) fn usable(gem: &Gem) -> bool {
        Self::of(gem).is_none_or(|b| !b.unwanted.load(Ordering::Acquire))
    }

    /// The processor writes it.
    pub(super) fn written(gem: &Gem) {
        if let Some(b) = Self::of(gem) {
            b.dirty.store(true, Ordering::Release);
        }
    }

    /// How `gem` was last said to be tiled, 0 for not at all, and its stride.
    pub(crate) fn tiling(gem: &Gem) -> (u32, u32) {
        let both = Self::of(gem).map_or(0, |b| b.tiling.load(Ordering::Relaxed));
        let [a, b, c, d, stride @ ..] = both.to_le_bytes();
        (u32::from_le_bytes([a, b, c, d]), u32::from_le_bytes(stride))
    }

    /// The display is about to have `gem`. Whether it is to be written back.
    pub(crate) fn show(gem: &Gem) -> bool {
        let Some(b) = Self::of(gem) else {
            return true;
        };
        b.shown.store(true, Ordering::Release);
        b.dirty.swap(false, Ordering::AcqRel) || b.mapped.load(Ordering::Acquire)
    }
}

/// Waits for `fences`, for `ns` in all if that is not without end. Whether all
/// are done.
///
/// # Errors
///
/// `EINTR` when the program gets a signal: it may wait for what only it can end.
pub(super) fn wait(
    s: &Sleepable,
    fences: &[Arc<dyn Fence>],
    ns: Option<u64>,
) -> Result<bool, Errno> {
    const SECOND: u64 = 1_000_000_000;
    let until = ns.map(|ns| sched::now_ns().saturating_add(ns));
    for f in fences {
        while !f.signaled() {
            let left = until.map_or(SECOND, |u| u.saturating_sub(sched::now_ns()).min(SECOND));
            if left == 0 {
                return Ok(false);
            }
            f.wait_interruptible(s, left).map_err(|_| Errno::EINTR)?;
        }
    }
    Ok(true)
}

/// What one who will read or write `gem` waits for.
pub(super) fn users(gem: &Gem, write: bool) -> Vec<Arc<dyn Fence>> {
    gem.reservation().lock().blocking(write, None)
}

fn find(cx: &IoctlCx<'_>, handle: u32) -> Result<Arc<Gem>, Errno> {
    cx.gem(handle).ok_or(Errno::ENOENT)
}

/// `size` bytes: the handle and the size it has.
fn new(cx: &IoctlCx<'_>, size: u64) -> Result<(u32, u64), Errno> {
    if size.checked_next_multiple_of(4096).is_none() {
        return Err(Errno::EINVAL);
    }
    if size > cx.system_memory() {
        return Err(Errno::E2BIG);
    }
    let tag = Arc::new(Buffer::default());
    let (handle, gem) = cx.new_tagged_gem(size, Placement::SYSTEM_NONCOHERENT, tag)?;
    Ok((handle, gem.size()))
}

pub(super) fn create(cx: &IoctlCx<'_>, arg: &mut [u8]) -> Result<usize, Errno> {
    let (handle, size) = new(cx, u64_at(arg, 0))?;
    put_u64(arg, 0, size);
    put_u32(arg, 8, handle);
    Ok(0)
}

pub(super) fn create_ext(cx: &IoctlCx<'_>, arg: &mut [u8]) -> Result<usize, Errno> {
    const REGIONS: u32 = 0;
    const PROTECTED: u32 = 1;
    // Its one flag is for memory of the GPU's own.
    if u32_at(arg, 12) != 0 {
        return Err(Errno::EINVAL);
    }
    let mut placed = false;
    extensions(cx, u64_at(arg, 16), &mut |name, at| match name {
        REGIONS => {
            let mut e = [0; 48];
            cx.copy_in(&mut e, at)?;
            // There is one region, so nothing else can be asked for.
            if u32_at(&e, 32) != 0 || u32_at(&e, 36) != 1 || placed {
                return Err(Errno::EINVAL);
            }
            let mut region = [0; 4];
            cx.copy_in(&mut region, u64_at(&e, 40))?;
            placed = true;
            if region == [0; 4] {
                Ok(())
            } else {
                Err(Errno::EINVAL)
            }
        }
        PROTECTED => Err(Errno::ENODEV),
        _ => Err(Errno::EINVAL),
    })?;
    create(cx, arg)
}

pub(super) fn mmap_offset(cx: &IoctlCx<'_>, arg: &mut [u8]) -> Result<usize, Errno> {
    /// Write-combined, cached, uncached: all are cached here, which the
    /// engines see, and the display is seen to.
    const KINDS: core::ops::RangeInclusive<u64> = 1..=3;
    no_extensions(cx, u64_at(arg, 24))?;
    let kind = u64_at(arg, 16);
    // Through the aperture (0) there is none, nor any fixed kind (4).
    if !KINDS.contains(&kind) {
        let known = kind == 0 || kind == 4;
        return Err(if known { Errno::ENODEV } else { Errno::EINVAL });
    }
    let gem = find(cx, u32_at(arg, 0))?;
    if let Some(b) = Buffer::of(&gem) {
        b.mapped.store(true, Ordering::Release);
    }
    put_u64(arg, 8, gem.mmap_offset());
    Ok(0)
}

/// The older request, which maps by itself (`i915_gem_mmap_ioctl`).
pub(super) fn mmap(cx: &IoctlCx<'_>, arg: &mut [u8]) -> Result<usize, Errno> {
    const WRITE_COMBINED: u64 = 1;
    if u64_at(arg, 32) & !WRITE_COMBINED != 0 {
        return Err(Errno::EINVAL);
    }
    let gem = find(cx, u32_at(arg, 0))?;
    if let Some(b) = Buffer::of(&gem) {
        b.mapped.store(true, Ordering::Release);
    }
    let at = cx.map_gem(&gem, u64_at(arg, 8), u64_at(arg, 16))?;
    put_u64(arg, 24, at);
    Ok(0)
}

pub(super) fn set_domain(cx: &IoctlCx<'_>, arg: &[u8]) -> Result<usize, Errno> {
    const ENGINES: u32 = 0x3e;
    let (read, write) = (u32_at(arg, 4), u32_at(arg, 8));
    if (read | write) & ENGINES != 0 || (write != 0 && read != write) {
        return Err(Errno::EINVAL);
    }
    if read != 0 {
        let gem = find(cx, u32_at(arg, 0))?;
        wait(cx.sleepable(), &users(&gem, write != 0), None)?;
    }
    Ok(0)
}

pub(super) fn exists(cx: &IoctlCx<'_>, arg: &[u8]) -> Result<usize, Errno> {
    find(cx, u32_at(arg, 0)).map(|_| 0)
}

/// Memory is never taken from a buffer, so what it held is always there.
pub(super) fn madvise(cx: &IoctlCx<'_>, arg: &mut [u8]) -> Result<usize, Errno> {
    if u32_at(arg, 4) > 1 {
        return Err(Errno::EINVAL);
    }
    let gem = find(cx, u32_at(arg, 0))?;
    if let Some(b) = Buffer::of(&gem) {
        b.unwanted.store(u32_at(arg, 4) == 1, Ordering::Release);
    }
    put_u32(arg, 8, 1);
    Ok(0)
}

pub(super) fn busy(cx: &IoctlCx<'_>, arg: &mut [u8]) -> Result<usize, Errno> {
    let gem = find(cx, u32_at(arg, 0))?;
    let all = gem.reservation().lock().users();
    let busy = all.into_iter().filter_map(|(owner, write)| {
        let class = class_of_owner(owner)?;
        let writes = if write { u32::from(class) + 1 } else { 0 };
        Some(0x1_0000 << class | writes)
    });
    // Two writers would make a third of it; the later one is it.
    let busy = busy.fold(0, |had, b| {
        let writer = if b & 0xffff == 0 { had } else { b } & 0xffff;
        (had | b) & !0xffff | writer
    });
    put_u32(arg, 4, busy);
    Ok(0)
}

pub(super) fn wait_for(cx: &IoctlCx<'_>, arg: &mut [u8]) -> Result<usize, Errno> {
    if u32_at(arg, 4) != 0 {
        return Err(Errno::EINVAL);
    }
    let gem = find(cx, u32_at(arg, 0))?;
    // Without end when negative.
    let ns = u64::try_from(u64_at(arg, 8).cast_signed()).ok();
    let began = sched::now_ns();
    let done = wait(cx.sleepable(), &users(&gem, true), ns)?;
    if let Some(ns) = ns {
        let past = sched::now_ns().saturating_sub(began);
        let left = if done { ns.saturating_sub(past) } else { 0 };
        put_u64(arg, 8, left);
    }
    // `ETIME`, as `drm-kmod` has it.
    if done { Ok(0) } else { Err(Errno::ETIMEDOUT) }
}

pub(super) fn set_tiling(cx: &IoctlCx<'_>, arg: &mut [u8]) -> Result<usize, Errno> {
    /// Of the fences of the global address space, in units of 128 bytes.
    const LONGEST: u32 = 0x800;
    let gem = find(cx, u32_at(arg, 0))?;
    let (mode, stride) = (u32_at(arg, 4), u32_at(arg, 8));
    let tile = match mode {
        0 => 0,
        1 => 512,
        2 => 128,
        _ => return Err(Errno::EINVAL),
    };
    let stride = if tile == 0 { 0 } else { stride };
    if tile != 0 && (stride == 0 || stride % tile != 0 || stride / 128 > LONGEST) {
        return Err(Errno::EINVAL);
    }
    let b = Buffer::of(&gem).ok_or(Errno::ENXIO)?;
    let both = u64::from(stride) << 32 | u64::from(mode);
    b.tiling.store(both, Ordering::Relaxed);
    put_u32(arg, 8, stride);
    // Memory is not swizzled.
    put_u32(arg, 12, 0);
    Ok(0)
}

pub(super) fn get_tiling(cx: &IoctlCx<'_>, arg: &mut [u8]) -> Result<usize, Errno> {
    let gem = find(cx, u32_at(arg, 0))?;
    let both = Buffer::of(&gem).map_or(0, |b| b.tiling.load(Ordering::Relaxed));
    put_u32(arg, 4, u32::from(u16_at(&both.to_le_bytes(), 0)));
    put_u32(arg, 8, 0);
    put_u32(arg, 12, 0);
    Ok(0)
}

pub(super) fn set_caching(cx: &IoctlCx<'_>, arg: &[u8]) -> Result<usize, Errno> {
    let shown = match u32_at(arg, 4) {
        // Not at all, or as the display needs it.
        0 | 2 => true,
        1 => false,
        _ => return Err(Errno::EINVAL),
    };
    let gem = find(cx, u32_at(arg, 0))?;
    let b = Buffer::of(&gem).ok_or(Errno::ENXIO)?;
    wait(cx.sleepable(), &users(&gem, true), None)?;
    b.shown.store(shown, Ordering::Release);
    Ok(0)
}

pub(super) fn get_caching(cx: &IoctlCx<'_>, arg: &mut [u8]) -> Result<usize, Errno> {
    let gem = find(cx, u32_at(arg, 0))?;
    let shown = Buffer::of(&gem).is_some_and(|b| b.shown.load(Ordering::Acquire));
    put_u32(arg, 4, u32::from(!shown));
    Ok(0)
}

/// `PREAD` and `PWRITE`.
pub(super) fn copy(cx: &IoctlCx<'_>, arg: &[u8], write: bool) -> Result<usize, Errno> {
    const PAGE: usize = 4096;
    let (at, size, mut user) = (u64_at(arg, 8), u64_at(arg, 16), u64_at(arg, 24));
    if size == 0 {
        return Ok(0);
    }
    let gem = find(cx, u32_at(arg, 0))?;
    let end = at.checked_add(size).filter(|e| *e <= gem.size());
    let place = |at: u64| usize::try_from(at).map_err(|_| Errno::EINVAL);
    let (mut at, end) = (place(at)?, place(end.ok_or(Errno::EINVAL)?)?);
    if !Buffer::usable(&gem) {
        return Err(Errno::EFAULT);
    }
    wait(cx.sleepable(), &users(&gem, write), None)?;
    let mut page = [0; PAGE];
    while at < end {
        let first = at % PAGE;
        let count = (end - at).min(PAGE - first);
        let number = (at / PAGE) as u64;
        let part = &mut page[..count];
        // A fault in between may need the buffer's own pages, so by way of
        // the kernel's.
        if write {
            cx.copy_in(part, user)?;
            gem.with_page(number, &mut |p| p.sub(first, count).write(part))?;
        } else {
            gem.with_page(number, &mut |p| p.sub(first, count).read(part))?;
            cx.copy_out(user, part)?;
        }
        at += count;
        user = user.wrapping_add(count as u64);
    }
    if write {
        Buffer::written(&gem);
    }
    Ok(0)
}

impl Render {
    /// The size of the global address space, which programs take for what a
    /// job may use.
    pub(super) fn aperture(&self, arg: &mut [u8]) -> Result<usize, Errno> {
        put_u64(arg, 0, self.global_bytes);
        put_u64(arg, 8, self.global_bytes);
        Ok(0)
    }
}
