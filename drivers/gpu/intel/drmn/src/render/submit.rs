// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! Jobs from programs (`i915_gem_execbuffer.c`): the buffers they use are put
//! where the program has them, what they are to wait for is gathered, and the
//! engine gets the batch.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::sync::Arc;
use alloc::vec::Vec;

use abi::errno::Errno;
use drm::gem::Gem;
use drm::syncobj::SyncObj;
use drm::{Fence, IoctlCx};
use i915::checker::{self, Checked, Refusal};
use i915::commands::Work;
use i915::engine::Engine;
use i915::space::END;
use sched::Sleepable;

use super::bound::{LOW_END, Thing, Wish, canonical, plain};
use super::buffers::{Buffer, users, wait};
use super::uapi::{
    FENCE_SIGNAL, FENCE_WAIT, array, exec, extensions, object, put_u64, u32_at, u64_at,
};
use super::{File, Render};

/// A buffer the job uses (`drm_i915_gem_exec_object2`).
struct Object {
    handle: u32,
    gem: Arc<Gem>,
    /// Addresses the kernel is to write into it.
    relocations: Vec<Relocation>,
    alignment: u64,
    /// Where the program has it, or thinks it is.
    offset: u64,
    flags: u64,
    pad: u64,
    /// Where it is.
    at: u64,
}

/// `drm_i915_gem_relocation_entry`, and where the program has it.
struct Relocation {
    target: u32,
    delta: u32,
    offset: u64,
    presumed: u64,
    read: u32,
    write: u32,
    user: u64,
}

/// A synchronisation object that is to have the job's fence, at a point of a
/// timeline if not 0.
struct Signal(Arc<SyncObj>, u64);

#[derive(Default)]
struct Fences {
    waits: Vec<Arc<dyn Fence>>,
    signals: Vec<Signal>,
}

fn relocations(cx: &IoctlCx<'_>, count: u32, at: u64) -> Result<Vec<Relocation>, Errno> {
    const BYTES: usize = 32;
    let all = array(cx, at, u64::from(count), BYTES)?;
    let all = (0u64..).zip(all.as_chunks::<BYTES>().0);
    Ok(all
        .map(|(n, r)| Relocation {
            target: u32_at(r, 0),
            delta: u32_at(r, 4),
            offset: u64_at(r, 8),
            presumed: u64_at(r, 16),
            read: u32_at(r, 24),
            write: u32_at(r, 28),
            user: at + n * BYTES as u64 + 16,
        })
        .collect())
}

fn objects(cx: &IoctlCx<'_>, count: u32, at: u64) -> Result<Vec<Object>, Errno> {
    if count == 0 {
        return Err(Errno::EINVAL);
    }
    let all = array(cx, at, u64::from(count), object::BYTES)?;
    let one = |o: &[u8]| {
        let (handle, flags, offset) = (u32_at(o, 0), u64_at(o, 32), u64_at(o, 24));
        let gem = cx.gem(handle).ok_or(Errno::ENOENT)?;
        let alignment = u64_at(o, 16);
        let pad = if flags & object::PAD != 0 {
            u64_at(o, 40)
        } else {
            0
        };
        if flags & object::REFUSED != 0
            || (alignment != 0 && !alignment.is_power_of_two())
            || (flags & object::PINNED != 0 && plain(offset).is_none())
            || pad % 4096 != 0
            || pad >= END
        {
            return Err(Errno::EINVAL);
        }
        Ok(Object {
            handle,
            gem,
            relocations: relocations(cx, u32_at(o, 4), u64_at(o, 8))?,
            alignment,
            offset,
            flags,
            pad,
            at: 0,
        })
    };
    all.as_chunks::<{ object::BYTES }>()
        .0
        .iter()
        .map(|o| one(o))
        .collect()
}

/// The fences `fences`, `(handle, flags)` each, wait for and signal; `points`
/// if they are timelines.
fn fence_list(
    cx: &IoctlCx<'_>,
    fences: &[u8],
    points: Option<&[u8]>,
    out: &mut Fences,
) -> Result<(), Errno> {
    for (n, f) in fences.as_chunks::<8>().0.iter().enumerate() {
        let (handle, flags) = (u32_at(f, 0), u32_at(f, 4));
        let point = points.map_or(0, |p| u64_at(p, 8 * n));
        if flags & !(FENCE_WAIT | FENCE_SIGNAL) != 0 {
            return Err(Errno::EINVAL);
        }
        let slot = cx.syncobj(handle).ok_or(Errno::ENOENT)?;
        if point != 0 && flags == FENCE_WAIT | FENCE_SIGNAL {
            return Err(Errno::EINVAL);
        }
        if flags & FENCE_WAIT != 0 {
            let fence = slot.find(point)?;
            out.waits.push(fence.ok_or(Errno::EINVAL)?);
        }
        if flags & FENCE_SIGNAL != 0 {
            out.signals.push(Signal(slot, point));
        }
    }
    Ok(())
}

/// All an execution is told to wait for and to signal.
fn fences(cx: &IoctlCx<'_>, flags: u64, arg: &[u8]) -> Result<Fences, Errno> {
    const TIMELINE: u32 = 0;
    let mut out = Fences::default();
    let (count, at) = (u32_at(arg, 28), u64_at(arg, 32));
    if flags & exec::EXTENSIONS != 0 {
        if flags & exec::FENCE_ARRAY != 0 || count != 0 {
            return Err(Errno::EINVAL);
        }
        extensions(cx, at, &mut |name, at| {
            if name != TIMELINE {
                return Err(Errno::EINVAL);
            }
            let mut e = [0; 56];
            cx.copy_in(&mut e, at)?;
            let count = u64_at(&e, 32);
            let fences = array(cx, u64_at(&e, 40), count, 8)?;
            let points = array(cx, u64_at(&e, 48), count, 8)?;
            fence_list(cx, &fences, Some(&points), &mut out)
        })?;
    } else if flags & exec::FENCE_ARRAY != 0 {
        let fences = array(cx, at, u64::from(count), 8)?;
        fence_list(cx, &fences, None, &mut out)?;
    } else if count != 0 || at != 0 {
        return Err(Errno::EINVAL);
    }
    if flags & exec::FENCE_IN != 0 {
        let fence = cx.import_sync_file(u32_at(arg, 56).cast_signed());
        out.waits.push(fence.map_err(|_| Errno::EINVAL)?);
    }
    Ok(out)
}

/// The buffer a relocation names, by its place in the list (`by_place`) or its
/// handle.
fn target(all: &[Object], r: &Relocation, by_place: bool) -> Result<usize, Errno> {
    let n = if by_place {
        usize::try_from(r.target).ok().filter(|n| *n < all.len())
    } else {
        all.iter().position(|o| o.handle == r.target)
    };
    n.ok_or(Errno::ENOENT)
}

/// Writes the addresses the buffers have into those that name them. What the
/// program is to be told: an address, and what goes there.
fn relocate(
    cx: &IoctlCx<'_>,
    all: &mut [Object],
    by_place: bool,
) -> Result<Vec<(u64, u64)>, Errno> {
    const ENGINES: u32 = 0x3e;
    let mut told = Vec::new();
    for n in 0..all.len() {
        let mut waited = false;
        for r in core::mem::take(&mut all[n].relocations) {
            let t = target(all, &r, by_place)?;
            let one = r.write == 0 || r.write.is_power_of_two();
            if !one || (r.read | r.write) & !ENGINES != 0 {
                return Err(Errno::EINVAL);
            }
            if r.write != 0 {
                all[t].flags |= object::WRITE;
            }
            let at = canonical(all[t].at);
            if at == r.presumed {
                continue;
            }
            let o = &mut all[n];
            if r.offset % 4 != 0 || r.offset > o.gem.size() - 8 {
                return Err(Errno::EINVAL);
            }
            if !waited {
                wait(cx.sleepable(), &users(&o.gem, true), None)?;
                o.flags &= !object::ASYNC;
                Buffer::written(&o.gem);
                waited = true;
            }
            let delta = i64::from(r.delta.cast_signed()).cast_unsigned();
            let value = canonical(all[t].at.wrapping_add(delta) & (END - 1)).to_le_bytes();
            // By halves, for it may be on two pages.
            for (at, half) in [(r.offset, &value[..4]), (r.offset + 4, &value[4..])] {
                let first = (at % 4096) as usize;
                let put = &mut |p: vm::object::PageBytes<'_>| p.sub(first, 4).write(half);
                all[n].gem.with_page(at / 4096, put)?;
            }
            told.push((r.user, at));
        }
    }
    Ok(told)
}

/// A batch of `length` bytes from `start` on, or up to the buffer's end if 0, as
/// the copy engine may have it.
fn checked(s: &Sleepable, batch: &Object, start: u32, length: u32) -> Result<Checked, Errno> {
    const PAGE: usize = 4096;
    wait(s, &users(&batch.gem, false), None)?;
    let mut at = u64::from(start);
    let end = match length {
        0 => batch.gem.size(),
        n => at + u64::from(n),
    };
    let words = u32::try_from((end - at) / 4).map_err(|_| Errno::EINVAL)?;
    let from = canonical(batch.at + at);
    let more = |to: &mut Vec<u32>| {
        let first = (at % 4096) as usize;
        let left = usize::try_from(end - at).unwrap_or(PAGE);
        let count = left.min(PAGE - first);
        let mut bytes = [0; PAGE];
        let part = &mut bytes[..count];
        let read = &mut |p: vm::object::PageBytes<'_>| p.sub(first, count).read(part);
        if batch.gem.with_page(at / 4096, read).is_err() {
            return false;
        }
        let (each, _) = part.as_chunks();
        to.extend(each.iter().map(|w| u32::from_le_bytes(*w)));
        at += count as u64;
        true
    };
    checker::check(words as usize, from, more).map_err(|why| match why {
        Refusal::Broken => Errno::EINVAL,
        Refusal::Forbidden => Errno::EACCES,
        Refusal::Unreadable => Errno::EFAULT,
    })
}

impl Render {
    pub(super) fn execute(
        &self,
        cx: &IoctlCx<'_>,
        file: &File,
        arg: &mut [u8],
    ) -> Result<usize, Errno> {
        let flags = u64_at(arg, 40);
        let (start, length) = (u32_at(arg, 12), u32_at(arg, 16));
        // A field from another age, which one program fills with ones.
        let old = u32_at(arg, 20) | u32_at(arg, 24).wrapping_add(1) >> 1;
        if flags & (exec::REFUSED | exec::SOL_RESET) != 0 || old != 0 || (start | length) % 8 != 0 {
            return Err(Errno::EINVAL);
        }
        if flags & exec::SECURE != 0 {
            return Err(Errno::EPERM);
        }
        let Fences { mut waits, signals } = fences(cx, flags, arg)?;
        let context = file.context(&self.gt, u32_at(arg, 48))?;
        let engine = context.handle(&self.gt, flags)?;
        if engine.is_banned() || self.gt.is_lost() {
            return Err(Errno::EIO);
        }
        let mut all = objects(cx, u32_at(arg, 8), u64_at(arg, 0))?;
        let batch = if flags & exec::BATCH_FIRST != 0 {
            0
        } else {
            all.len() - 1
        };
        let end = u64::from(start) + u64::from(length);
        let b = &all[batch];
        if b.flags & object::WRITE != 0 || end > b.gem.size() || u64::from(start) >= b.gem.size() {
            return Err(Errno::EINVAL);
        }

        let s = cx.sleepable();
        let space = &context.space;
        let mut bound = space.bound.lock(s);
        let mut taken = self.place(cx, &context.space, &mut bound, &mut all, batch)?;
        let moved = all.iter().any(|o| canonical(o.at) != o.offset);
        let told = if flags & exec::NO_RELOC == 0 || moved {
            relocate(cx, &mut all, flags & exec::HANDLE_LUT != 0)?
        } else {
            Vec::new()
        };

        let number = engine.owner();
        for o in all.iter().filter(|o| o.flags & object::ASYNC == 0) {
            let write = o.flags & object::WRITE != 0;
            let reservation = o.gem.reservation().lock();
            waits.extend(reservation.blocking(write, Some(number)));
        }
        if let Some(last) = &context.last {
            waits.extend(last.lock().clone());
        }
        let mut address = all[batch].at + u64::from(start);
        let mut places: Vec<u64> = all.iter().map(|o| o.at).collect();
        if engine.engine() == Engine::Copy {
            let copy = checked(s, &all[batch], start, length)?;
            address = space.place_copy(s, &self.gt, &mut bound, copy, &mut taken)?;
            places.push(address);
        }
        let job = engine.submit_after(s, &Work::Batch { address }, waits)?;
        bound.used(&places, number, &job);
        let fence: Arc<dyn Fence> = job;
        for o in &all {
            let write = o.flags & object::WRITE != 0;
            let mut reservation = o.gem.reservation().lock();
            reservation.add(Arc::clone(&fence), write, number);
        }
        if let Some(last) = &context.last {
            let old = last.lock().replace(Arc::clone(&fence));
            drop(old);
        }
        drop(bound);

        for Signal(slot, point) in signals {
            slot.add_point(point, Arc::clone(&fence))?;
        }
        if flags & exec::FENCE_OUT != 0 {
            let fd = cx.export_sync_file(fence)?;
            let both = u64::from(u32_at(arg, 56)) | u64::from(fd.cast_unsigned()) << 32;
            put_u64(arg, 56, both);
        }
        // The job runs, whatever becomes of this.
        for (at, value) in told {
            let _ = cx.copy_out(at, &value.to_le_bytes());
        }
        if flags & exec::NO_RELOC == 0 {
            let list = u64_at(arg, 0);
            for (n, o) in (0u64..).zip(&all) {
                let at = canonical(o.at);
                if at != o.offset {
                    let user = list + n * object::BYTES as u64 + 24;
                    let _ = cx.copy_out(user, &at.to_le_bytes());
                }
            }
        }
        Ok(0)
    }

    /// Puts all buffers into the space: first those that have to be somewhere.
    /// Where they are.
    fn place(
        &self,
        cx: &IoctlCx<'_>,
        space: &crate::engines::AddressSpace,
        bound: &mut super::bound::Bound,
        all: &mut [Object],
        batch: usize,
    ) -> Result<BTreeSet<u64>, Errno> {
        /// A batch with relocations may have ones that point before a buffer.
        const BIAS: u64 = 256 << 10;
        let mut taken = BTreeSet::new();
        // A program may name one twice.
        let mut seen = BTreeMap::new();
        for pinned in [true, false] {
            for (n, o) in all.iter_mut().enumerate() {
                if (o.flags & object::PINNED != 0) != pinned {
                    continue;
                }
                if let Some(at) = seen.get(&o.handle) {
                    o.at = *at;
                    continue;
                }
                let low = o.flags & object::HIGH == 0;
                let biased = !pinned && n == batch && !o.relocations.is_empty();
                let wish = Wish {
                    address: pinned.then(|| plain(o.offset)).flatten(),
                    bytes: o.gem.size().max(o.pad),
                    alignment: o.alignment,
                    first: match (pinned, biased) {
                        (true, _) => 0,
                        (false, true) => BIAS,
                        (false, false) => 4096,
                    },
                    end: if low { LOW_END } else { END },
                    cached: Buffer::cached(&o.gem),
                };
                let s = cx.sleepable();
                let thing = Thing::Buffer(Arc::clone(&o.gem));
                o.at = space.place(s, &self.gt, bound, &thing, &wish, &mut taken)?;
                seen.insert(o.handle, o.at);
            }
        }
        Ok(taken)
    }
}
