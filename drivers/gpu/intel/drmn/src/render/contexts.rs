// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! Contexts as programs have them: an address space, and one of the engines'
//! contexts for each engine it uses (`i915_gem_context.c`). Until its first
//! use a context's address space and engines can still be chosen.

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicI32, Ordering};

use abi::errno::Errno;
use drm::{Fence, IoctlCx};
use i915::engine::Engine;
use sync::SpinLock;

use super::uapi::{
    array, context as param, exec, extensions, no_extensions, put_u32, put_u64, u16_at, u32_at,
    u64_at,
};
use super::{File, Render, engine_of, free};
use crate::engines::{AddressSpace, Gt, Handle, Record};

/// What can be chosen at any time.
#[derive(Debug, Default)]
struct Choices {
    record: Arc<Record>,
    priority: AtomicI32,
    no_capture: AtomicBool,
}

/// What a context will be.
#[derive(Clone, Debug, Default)]
pub(super) struct Plan {
    choices: Arc<Choices>,
    space: Option<Arc<AddressSpace>>,
    engines: Option<Vec<Option<Engine>>>,
    one_after_another: bool,
}

pub(super) struct Context {
    choices: Arc<Choices>,
    pub(super) space: Arc<AddressSpace>,
    /// By number, if the program made a list.
    engines: Option<Vec<Option<Engine>>>,
    /// Made when first used; by the list's order or the engines'.
    handles: SpinLock<Vec<Option<Arc<Handle>>>>,
    /// Its last job, if its engines wait for each other.
    pub(super) last: Option<SpinLock<Option<Arc<dyn Fence>>>>,
}

#[derive(Clone)]
pub(super) enum Entry {
    Planned(Plan),
    Made(Arc<Context>),
}

impl Default for Entry {
    fn default() -> Self {
        Self::Planned(Plan::default())
    }
}

impl Context {
    fn new(gt: &Gt, file: &File, p: Plan) -> Result<Self, Errno> {
        let space = match p.space {
            Some(s) => s,
            None => file.new_space(gt)?,
        };
        let count = p.engines.as_ref().map_or(Engine::ALL.len(), Vec::len);
        Ok(Self {
            choices: p.choices,
            space,
            engines: p.engines,
            handles: SpinLock::new(alloc::vec![None; count]),
            last: p.one_after_another.then(|| SpinLock::new(None)),
        })
    }

    /// The engine an execution's flags name, and its place among the handles.
    fn select(&self, flags: u64) -> Option<(usize, Engine)> {
        let n = usize::try_from(flags & exec::ENGINE).ok()?;
        if let Some(list) = &self.engines {
            return Some((n, (*list.get(n)?)?));
        }
        // There is one video engine, whichever is asked for.
        if flags & exec::VIDEO_ENGINE != 0 && n != 2 {
            return None;
        }
        let e = match n {
            0 | 1 => Engine::Render,
            2 => Engine::Video,
            3 => Engine::Copy,
            4 => Engine::Enhance,
            _ => return None,
        };
        super::offered(e).then_some((e as usize, e))
    }

    /// The right to give the engine that `flags` name jobs.
    pub(super) fn handle(&self, gt: &Arc<Gt>, flags: u64) -> Result<Arc<Handle>, Errno> {
        let (n, e) = self.select(flags).ok_or(Errno::EINVAL)?;
        if let Some(h) = &self.handles.lock()[n] {
            return Ok(Arc::clone(h));
        }
        let new = Arc::new(gt.recorded_context(
            e,
            Arc::clone(&self.space),
            self.choices.priority.load(Ordering::Relaxed),
            Arc::clone(&self.choices.record),
        )?);
        // Another thread may have been faster; the one not kept is dropped
        // after the lock.
        let mut all = self.handles.lock();
        let kept = Arc::clone(all[n].get_or_insert_with(|| Arc::clone(&new)));
        drop(all);
        Ok(kept)
    }

    fn set_priority(&self, priority: i32) {
        let all = self.handles.lock().clone();
        all.iter().flatten().for_each(|h| h.set_priority(priority));
    }
}

/// A parameter's argument: `ctx_id, size, param, value`.
struct Param {
    size: u32,
    param: u64,
    value: u64,
}

impl Param {
    fn at(b: &[u8]) -> Self {
        Self {
            size: u32_at(b, 4),
            param: u64_at(b, 8),
            value: u64_at(b, 16),
        }
    }
}

/// A context's list of engines (`i915_context_param_engines`).
fn list(cx: &IoctlCx<'_>, p: &Param) -> Result<Vec<Option<Engine>>, Errno> {
    const MOST: u32 = 64;
    const NONE: u16 = u16::MAX;
    let bytes = p.size.checked_sub(8).filter(|n| n % 4 == 0);
    let count = bytes.map(|n| n / 4).filter(|n| *n <= MOST);
    let count = count.ok_or(Errno::EINVAL)?;
    let mut first = [0; 8];
    cx.copy_in(&mut first, p.value)?;
    let all = array(cx, p.value + 8, u64::from(count), 4)?;
    let engines = all.as_chunks::<4>().0.iter().map(|e| {
        let (class, instance) = (u16_at(e, 0), u16_at(e, 2));
        if (class, instance) == (NONE, NONE) {
            return Ok(None);
        }
        engine_of(class, instance).map(Some).ok_or(Errno::ENOENT)
    });
    let engines = engines.collect::<Result<_, _>>()?;
    // Balancing and running side by side want more than one engine of a kind.
    extensions(cx, u64::from_le_bytes(first), &mut |name, _| {
        Err(if name <= 2 {
            Errno::ENODEV
        } else {
            Errno::EINVAL
        })
    })?;
    Ok(engines)
}

impl File {
    /// The context `id`, made if this is its first use. 0 is every file's.
    pub(super) fn context(&self, gt: &Gt, id: u32) -> Result<Arc<Context>, Errno> {
        let entry = self.contexts.lock().get(&id).cloned();
        let plan = match entry.ok_or(Errno::ENOENT)? {
            Entry::Made(c) => return Ok(c),
            Entry::Planned(p) => p,
        };
        let new = Arc::new(Context::new(gt, self, plan)?);
        let mut all = self.contexts.lock();
        let entry = all.get_mut(&id).ok_or(Errno::ENOENT)?;
        if let Entry::Made(c) = entry {
            return Ok(Arc::clone(c));
        }
        let plan = core::mem::replace(entry, Entry::Made(Arc::clone(&new)));
        drop(all);
        drop(plan);
        Ok(new)
    }

    fn space(&self, id: u64) -> Result<Arc<AddressSpace>, Errno> {
        let id = u32::try_from(id).map_err(|_| Errno::ENOENT)?;
        self.spaces.lock().get(&id).cloned().ok_or(Errno::ENOENT)
    }

    fn name_space(&self, space: Arc<AddressSpace>) -> Result<u32, Errno> {
        let mut all = self.spaces.lock();
        let id = free(&all).ok_or(Errno::ENOSPC)?;
        all.insert(id, space);
        Ok(id)
    }
}

/// Sets what can be set at any time. Whether `p` is of that kind.
fn choose(cx: &IoctlCx<'_>, c: &Choices, p: &Param) -> Result<bool, Errno> {
    let on = p.value != 0;
    let record = &c.record;
    let flag = match p.param {
        param::NO_ERROR_CAPTURE => &c.no_capture,
        param::BANNABLE => {
            if p.size == 0 && !on && !cx.is_superuser() {
                return Err(Errno::EPERM);
            }
            &record.bannable
        }
        param::RECOVERABLE => &record.recovers,
        param::PERSISTENCE => &record.persists,
        param::PRIORITY => {
            const MOST: i64 = 1023;
            let n = p.value.cast_signed();
            if p.size != 0 || !(-MOST..=MOST).contains(&n) {
                return Err(Errno::EINVAL);
            }
            if n > 0 && !cx.is_superuser() {
                return Err(Errno::EPERM);
            }
            let n = i32::try_from(n).map_err(|_| Errno::EINVAL)?;
            c.priority.store(n, Ordering::Relaxed);
            return Ok(true);
        }
        _ => return Ok(false),
    };
    if p.size != 0 {
        return Err(Errno::EINVAL);
    }
    flag.store(on, Ordering::Relaxed);
    Ok(true)
}

/// Sets something of a context that is not made yet.
fn plan(cx: &IoctlCx<'_>, file: &File, plan: &mut Plan, p: &Param) -> Result<(), Errno> {
    if choose(cx, &plan.choices, p)? {
        return Ok(());
    }
    match p.param {
        param::VM if p.size == 0 => plan.space = Some(file.space(p.value)?),
        param::ENGINES if plan.engines.is_none() => plan.engines = Some(list(cx, p)?),
        // Without protected content it can only be left as it is.
        param::PROTECTED if p.value == 0 => {}
        // A share of the units is for a later generation.
        param::PROTECTED | param::SSEU => return Err(Errno::ENODEV),
        _ => return Err(Errno::EINVAL),
    }
    Ok(())
}

impl Render {
    pub(super) fn context_create(
        &self,
        cx: &IoctlCx<'_>,
        file: &File,
        arg: &mut [u8],
    ) -> Result<usize, Errno> {
        const SETPARAM: u32 = 0;
        const KNOWN: u32 = param::USE_EXTENSIONS | param::SINGLE_TIMELINE;
        let flags = u32_at(arg, 4);
        if flags & !KNOWN != 0 {
            return Err(Errno::EINVAL);
        }
        if self.gt.is_lost() {
            return Err(Errno::EIO);
        }
        let mut new = Plan {
            one_after_another: flags & param::SINGLE_TIMELINE != 0,
            ..Plan::default()
        };
        if flags & param::USE_EXTENSIONS != 0 {
            extensions(cx, u64_at(arg, 8), &mut |name, at| {
                let mut e = [0; 32 + 24];
                if name != SETPARAM {
                    return Err(Errno::EINVAL);
                }
                cx.copy_in(&mut e, at)?;
                let p = &e[32..];
                if u32_at(p, 0) != 0 {
                    return Err(Errno::EINVAL);
                }
                plan(cx, file, &mut new, &Param::at(p))
            })?;
        }
        let mut all = file.contexts.lock();
        let id = free(&all).ok_or(Errno::ENOSPC)?;
        all.insert(id, Entry::Planned(new));
        put_u32(arg, 0, id);
        Ok(0)
    }

    pub(super) fn context_destroy(file: &File, arg: &[u8]) -> Result<usize, Errno> {
        let id = u32_at(arg, 0);
        if u32_at(arg, 4) != 0 {
            return Err(Errno::EINVAL);
        }
        if id == 0 {
            return Err(Errno::ENOENT);
        }
        let gone = file.contexts.lock().remove(&id);
        gone.map(|_| 0).ok_or(Errno::ENOENT)
    }

    pub(super) fn context_setparam(
        cx: &IoctlCx<'_>,
        file: &File,
        arg: &[u8],
    ) -> Result<usize, Errno> {
        let (id, p) = (u32_at(arg, 0), Param::at(arg));
        let entry = file.contexts.lock().get(&id).cloned();
        let entry = entry.ok_or(Errno::ENOENT)?;
        match entry {
            Entry::Made(c) => {
                if !choose(cx, &c.choices, &p)? {
                    let known = p.param == param::SSEU;
                    return Err(if known { Errno::ENODEV } else { Errno::EINVAL });
                }
                if p.param == param::PRIORITY {
                    c.set_priority(c.choices.priority.load(Ordering::Relaxed));
                }
            }
            Entry::Planned(mut new) => {
                plan(cx, file, &mut new, &p)?;
                let mut all = file.contexts.lock();
                // It may have been used, or have gone, meanwhile.
                match all.get_mut(&id) {
                    Some(Entry::Planned(old)) => {
                        let old = core::mem::replace(old, new);
                        drop(all);
                        drop(old);
                    }
                    Some(Entry::Made(_)) => return Err(Errno::EINVAL),
                    None => return Err(Errno::ENOENT),
                }
            }
        }
        Ok(0)
    }

    pub(super) fn context_getparam(&self, file: &File, arg: &mut [u8]) -> Result<usize, Errno> {
        let c = file.context(&self.gt, u32_at(arg, 0))?;
        let on = |b: &AtomicBool| u64::from(b.load(Ordering::Relaxed));
        let record = &c.choices.record;
        let value = match u64_at(arg, 8) {
            param::GTT_SIZE => i915::space::END,
            param::NO_ERROR_CAPTURE => on(&c.choices.no_capture),
            param::BANNABLE => on(&record.bannable),
            param::RECOVERABLE => on(&record.recovers),
            param::PERSISTENCE => on(&record.persists),
            param::PRIORITY => {
                let n = c.choices.priority.load(Ordering::Relaxed);
                i64::from(n).cast_unsigned()
            }
            param::VM => u64::from(file.name_space(Arc::clone(&c.space))?),
            param::PROTECTED => 0,
            _ => return Err(Errno::EINVAL),
        };
        put_u32(arg, 4, 0);
        put_u64(arg, 16, value);
        Ok(0)
    }

    pub(super) fn reset_stats(
        &self,
        cx: &IoctlCx<'_>,
        file: &File,
        arg: &mut [u8],
    ) -> Result<usize, Errno> {
        if u32_at(arg, 4) != 0 || u32_at(arg, 20) != 0 {
            return Err(Errno::EINVAL);
        }
        let c = file.context(&self.gt, u32_at(arg, 0))?;
        let all = if cx.is_superuser() {
            self.gt.resets()
        } else {
            0
        };
        let record = &c.choices.record;
        put_u32(arg, 8, all);
        put_u32(arg, 12, record.hung.load(Ordering::Relaxed));
        put_u32(arg, 16, record.harmed.load(Ordering::Relaxed));
        Ok(0)
    }

    pub(super) fn vm_create(
        &self,
        cx: &IoctlCx<'_>,
        file: &File,
        arg: &mut [u8],
    ) -> Result<usize, Errno> {
        if u32_at(arg, 8) != 0 {
            return Err(Errno::EINVAL);
        }
        no_extensions(cx, u64_at(arg, 0))?;
        let id = file.name_space(file.new_space(&self.gt)?)?;
        put_u32(arg, 12, id);
        Ok(0)
    }

    pub(super) fn vm_destroy(file: &File, arg: &[u8]) -> Result<usize, Errno> {
        if u32_at(arg, 8) != 0 || u64_at(arg, 0) != 0 {
            return Err(Errno::EINVAL);
        }
        let gone = file.spaces.lock().remove(&u32_at(arg, 12));
        gone.map(|_| 0).ok_or(Errno::ENOENT)
    }
}
