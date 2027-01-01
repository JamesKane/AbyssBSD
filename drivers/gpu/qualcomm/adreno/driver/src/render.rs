// SPDX-License-Identifier: BSD-2-Clause
//! The render node (`dri/renderD<N>`), named `msm` as Mesa's loader looks for it, with the
//! requests of chapter 04: buffers and their addresses in the process's own table of the core's
//! bank, submissions to the one ring, and their fences.
//!
//! The graphics processor starts with the first request, on the requester's thread, and then
//! runs until the driver stops or is told to stop it.

use alloc::collections::BTreeMap;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

use abi::errno::Errno;
use adreno::ring::{self, Buffer, Table};
use adreno::space::Space;
use adreno::uapi::{self as u, Cmd, SyncObj};
use adreno::{core3d, gmu, smmu};
use drm::gem::{Backing, CacheMode, Gem, Placement};
use drm::{DriverInfo, DrmDriver, IoctlCx};
use sched::Sleepable;

use crate::{Device, PageTables, TableMem, engine};

/// A buffer's pages for the CPU: write-combined, whatever was asked, as the graphics processor
/// looks in no cache.
const WC: Placement = Placement {
    backing: Backing::System,
    cache: CacheMode::WriteCombine,
    coherent: true,
};

/// The one ring's number for the buffers' reservations.
const RING: u32 = 0;
/// How long a request waits for fences it depends on, in seconds, and for room in the ring,
/// in milliseconds.
const FENCE_WAIT_S: u32 = 30;
const RING_WAIT_MS: u32 = 2000;

/// What a buffer was made with, kept with the buffer.
struct Made(u32);

/// A buffer in a process's table.
struct Mapped {
    at: u64,
    len: u64,
    /// Kept while the table leads to its pages.
    _gem: Arc<Gem>,
    /// Its pages, if another driver made it with pages the processor caches (a display
    /// driver's buffer that the compositor draws into): the graphics processor sees memory
    /// and not the caches, so the driver keeps the two the same.
    cached: Option<Arc<[u64]>>,
}

/// What a file has.
pub(crate) struct File {
    /// The host's number for it, which the command processor notes with its table.
    context: u32,
    table: PageTables,
    space: Space,
    /// Its buffers that have an address, by the buffer.
    mapped: BTreeMap<usize, Mapped>,
    /// Those whose handle went while a submission might still use them.
    leaving: Vec<Mapped>,
    /// Its submission queues, with the priority of each.
    queues: BTreeMap<u32, u32>,
    next_queue: u32,
}

/// The render side's state, under the device's lock for it.
#[derive(Default)]
pub(crate) struct Gpu {
    files: BTreeMap<u64, File>,
    next_context: u32,
    /// Tables of files that closed while the command processor might still have had one
    /// loaded: freed once another is.
    retired: Vec<PageTables>,
}

/// A submission's command buffers, and of each whether it only restores the context's state.
type Commands = Vec<(Buffer, bool)>;

/// A submission in the ring.
pub(crate) struct Pending {
    seq: u32,
    file: u64,
    fence: Arc<SubmitFence>,
    /// To write it again after a restart of the core: its command buffers, and of each
    /// whether it only restores the context's state, which is run when the command processor
    /// comes from another context or from a restart.
    table: Table,
    buffers: Commands,
    /// The buffers it names, kept until it is done.
    _keep: Vec<Arc<Gem>>,
    /// The pages of those the processor caches, which it must read anew afterwards.
    cached: Vec<Arc<[u64]>>,
}

/// A submission's completion: the ring's fence reaching its number, or the driver giving it
/// up.
pub(crate) struct SubmitFence {
    dev: Weak<Device>,
    seq: u32,
    failed: AtomicBool,
}

impl SubmitFence {
    fn fail(&self) {
        self.failed.store(true, Ordering::Release);
    }
}

impl drm::Fence for SubmitFence {
    fn signaled(&self) -> bool {
        // A device that is gone runs nothing more.
        self.failed.load(Ordering::Acquire)
            || self.dev.upgrade().is_none_or(|d| d.finished(self.seq))
    }

    fn outcome(&self) -> Option<Result<(), Errno>> {
        if self.failed.load(Ordering::Acquire) {
            return Some(Err(Errno::EIO));
        }
        self.signaled().then_some(Ok(()))
    }

    fn wait(&self, s: &Sleepable, ns: u64) -> bool {
        match self.dev.upgrade() {
            Some(d) => bus::manager().wait_timeout(s, &d.done, &mut || self.signaled(), ns),
            None => true,
        }
    }

    fn register(&self, w: &Arc<dyn vfs::event::Wake>) {
        if let Some(d) = self.dev.upgrade() {
            d.wakers.lock().push(Arc::clone(w));
        }
    }
}

/// What a file let go of, for a thread that may sleep to take out of its table.
pub(crate) enum Closed {
    File(u64),
    Handle(u64, Arc<Gem>),
}

fn key(gem: &Arc<Gem>) -> usize {
    Arc::as_ptr(gem).cast::<()>() as usize
}

impl Device {
    /// Whether submission `seq` of the ring is done, by the fence.
    fn finished(&self, seq: u32) -> bool {
        let engine = self.engine.lock().clone();
        engine.is_none_or(|m| ring::Ring::finished(&*m, seq))
    }

    /// Finishes the fences of the submissions the command processor is done with. From the
    /// core's interrupt, and from the worker in case one was lost.
    pub(crate) fn complete(&self) {
        let Some(engine) = self.engine.lock().clone() else {
            return;
        };
        let done: Vec<Pending> = {
            let mut pending = self.pending.lock();
            let n = pending
                .iter()
                .take_while(|p| ring::Ring::finished(&*engine, p.seq))
                .count();
            pending.drain(..n).collect()
        };
        if !done.is_empty() {
            // Before anyone hears of it: what the graphics processor wrote is not in the
            // processor's caches.
            for pages in done.iter().flat_map(|p| p.cached.iter()) {
                self.drop_cached(pages);
            }
            // The buffers they kept go with no lock held.
            drop(done);
            self.wake_waiters();
        }
    }

    /// Wakes those who wait for a submission, in a request or on a descriptor.
    pub(crate) fn wake_waiters(&self) {
        self.done.wake_all();
        let wakers = core::mem::take(&mut *self.wakers.lock());
        for w in wakers {
            w.wake();
        }
    }

    /// Gives up everything in the ring: the device stops.
    pub(crate) fn abandon(&self) {
        let left: Vec<Pending> = self.pending.lock().drain(..).collect();
        for p in left {
            p.fence.fail();
        }
        self.wake_waiters();
    }

    /// Writes back and drops the processor's cache lines over `pages`.
    fn drop_cached(&self, pages: &[u64]) {
        let mem = self.tag.memory();
        for &pa in pages {
            mem.invalidate(mem.virt(pa).as_ptr(), 0x1000);
        }
    }

    fn file_pending(&self, file: u64) -> bool {
        self.pending.lock().iter().any(|p| p.file == file)
    }

    /// Has the SMMU forget what it cached of the core's bank, if it translates.
    fn forget_translations(&self) {
        let unit = self.translating.lock().as_ref().map(|t| t.unit);
        if let Some(unit) = unit
            && smmu::invalidate(&self.smmu, &unit, smmu::CORE_BANK).is_err()
        {
            self.log(format_args!("the SMMU did not forget its translations"));
        }
    }

    fn unmap(&self, file: &mut File, m: &Mapped) {
        let mut mem = TableMem {
            tag: &self.tag,
            pages: &mut file.table.pages,
        };
        let _ = pt::indirect::unmap(&mut mem, file.table.root, smmu::VA_BITS, m.at, m.len);
        file.space.release(m.at);
    }

    /// Takes out of `file`'s table the buffers whose handles went, once nothing in the ring
    /// can use them.
    fn reap(&self, id: u64, file: &mut File) {
        if file.leaving.is_empty() || self.file_pending(id) {
            return;
        }
        for m in core::mem::take(&mut file.leaving) {
            self.unmap(file, &m);
        }
        self.forget_translations();
    }

    /// Does what closed files and handles left to do. Every request begins with it, so that a
    /// program sees its own closes in order; the worker does it for a file that asks no more.
    pub(crate) fn settle(&self, s: &Sleepable) {
        let all: Vec<Closed> = self.closed.lock().drain(..).collect();
        for next in all {
            match next {
                Closed::Handle(id, gem) => {
                    let mut gpu = self.gpu.lock(s);
                    if let Some(file) = gpu.files.get_mut(&id) {
                        if let Some(m) = file.mapped.remove(&key(&gem)) {
                            file.leaving.push(m);
                        }
                        self.reap(id, file);
                    }
                }
                // What it submitted runs to its end first, or is given up by the watch: a
                // table must not go from under the command processor.
                Closed::File(id) if self.file_pending(id) => {
                    self.closed.lock().push_back(Closed::File(id));
                }
                Closed::File(id) => self.close_file(s, id),
            }
        }
    }

    fn close_file(&self, s: &Sleepable, id: u64) {
        let mut gpu = self.gpu.lock(s);
        let Some(file) = gpu.files.remove(&id) else {
            return;
        };
        self.open_files.fetch_sub(1, Ordering::AcqRel);
        let loaded = self.ring.lock().loaded == Some(file.context);
        if gpu.files.is_empty() {
            // The last table: the lower half is closed again, whatever it held.
            self.ring.lock().loaded = None;
            let unit = self.translating.lock().as_mut().map(|t| {
                t.lower = false;
                t.unit
            });
            if let Some(unit) = unit {
                let r = smmu::set_process_table(&self.smmu, &unit, smmu::CORE_BANK, None);
                if r.is_err() || self.file_pending(id) {
                    // It may still be walked: never freed.
                    self.log(format_args!("a process's table is kept: {r:?}"));
                    core::mem::forget(file);
                    return;
                }
                self.forget_translations();
            }
            gpu.retired.clear();
        } else if loaded || self.file_pending(id) {
            // The command processor has it loaded until another process submits.
            gpu.retired.push(file.table);
        }
    }

    /// The caller's state, made with its table at its first request.
    fn file<'a>(&self, gpu: &'a mut Gpu, id: u64) -> Result<&'a mut File, Errno> {
        if !gpu.files.contains_key(&id) {
            let table = PageTables::new(&self.tag).ok_or(Errno::ENOMEM)?;
            gpu.next_context = gpu.next_context.wrapping_add(1).max(1);
            let file = File {
                context: gpu.next_context,
                table,
                space: Space::new(u::VA_START, u::VA_SIZE),
                mapped: BTreeMap::new(),
                leaving: Vec::new(),
                queues: BTreeMap::new(),
                next_queue: 0,
            };
            gpu.files.insert(id, file);
            self.open_files.fetch_add(1, Ordering::AcqRel);
        }
        gpu.files.get_mut(&id).ok_or(Errno::ENOMEM)
    }

    /// Puts `gem` at `at` in `file`'s table.
    fn map(&self, file: &mut File, gem: &Arc<Gem>, at: u64) -> Result<Vec<u64>, Errno> {
        let scanout = gem
            .tag()
            .and_then(|t| t.downcast_ref::<crate::display::Scanout>());
        let made = gem
            .tag()
            .and_then(|t| t.downcast_ref::<Made>())
            .map(|m| m.0)
            .or(scanout.map(|sc| sc.flags));
        let read_only = made.is_some_and(|f| f & u::BO_GPU_READONLY != 0);
        let page = smmu::page(smmu::Map {
            privileged: false,
            read_only,
            cached: false,
        });
        // A scan-out buffer's frames are the driver's to know: they follow one another.
        let pages = match scanout {
            Some(sc) => (0..gem.pages()).map(|i| sc.base() + i * 0x1000).collect(),
            None => gem.phys_pages()?,
        };
        let mut mem = TableMem {
            tag: &self.tag,
            pages: &mut file.table.pages,
        };
        let root = file.table.root;
        let mut done = 0u64;
        let mut r = Ok(());
        for &pa in &pages {
            let va = at + done;
            if pa >= smmu::REACH
                || pt::indirect::map(&mut mem, root, smmu::VA_BITS, va, pa, 0x1000, page).is_err()
            {
                r = Err(Errno::ENOMEM);
                break;
            }
            done += 0x1000;
        }
        if r.is_err() && done != 0 {
            let _ = pt::indirect::unmap(&mut mem, root, smmu::VA_BITS, at, done);
        }
        r.map(|()| pages)
    }

    /// The address of `gem` in the caller's table: the one it has, or else `want`, or else the
    /// first gap.
    fn place(&self, file: &mut File, gem: &Arc<Gem>, want: Option<u64>) -> Result<u64, Errno> {
        if let Some(m) = file.mapped.get(&key(gem)) {
            return match want {
                Some(at) if at != m.at => Err(Errno::EBUSY),
                _ => Ok(m.at),
            };
        }
        let len = gem.size().next_multiple_of(0x1000);
        let at = match want {
            Some(at) => file
                .space
                .reserve(at, len)
                .map(|()| at)
                .map_err(|_| Errno::EBUSY)?,
            None => file.space.allocate(len).ok_or(Errno::ENOSPC)?,
        };
        let pages = match self.map(file, gem, at) {
            Ok(pages) => pages,
            Err(e) => {
                file.space.release(at);
                return Err(e);
            }
        };
        // Its own buffers are never in a cache; another driver's may be, with lines the
        // processor has yet to write: they go to memory now, not over a later drawing.
        let cached = (gem.placement().cache == CacheMode::WriteBack).then(|| {
            self.drop_cached(&pages);
            Arc::<[u64]>::from(pages)
        });
        file.mapped.insert(
            key(gem),
            Mapped {
                at,
                len,
                _gem: Arc::clone(gem),
                cached,
            },
        );
        Ok(at)
    }

    /// Starts the graphics processor if it does not run.
    fn ensure_running(&self, s: &Sleepable) -> Result<(), Errno> {
        if *self.core_state.lock() == gmu::Core::Started {
            return Ok(());
        }
        let mut waited = 0;
        while self.changing.swap(true, Ordering::Acquire) {
            if waited >= 10_000 {
                return Err(Errno::EBUSY);
            }
            bus::manager().sleep_ms(s, 1);
            waited += 1;
        }
        let r = self.start_unit(s).and_then(|_| self.start_core(s));
        self.changing.store(false, Ordering::Release);
        match r {
            Ok(text) => {
                self.log(format_args!("core: {text}"));
                *self.core_status.lock() = text;
                Ok(())
            }
            Err(text) => {
                self.log(format_args!("graphics processor not started: {text}"));
                *self.core_status.lock() = text;
                Err(Errno::EIO)
            }
        }
    }

    /// Opens the lower half of the core's bank with `root`, if it is closed: from then on the
    /// command processor changes the table itself.
    fn open_lower(&self, root: u64) -> Result<(), Errno> {
        let unit = {
            let mut t = self.translating.lock();
            let t = t.as_mut().ok_or(Errno::EIO)?;
            if t.lower {
                return Ok(());
            }
            t.lower = true;
            t.unit
        };
        smmu::set_process_table(&self.smmu, &unit, smmu::CORE_BANK, Some(root))
            .and_then(|()| smmu::invalidate(&self.smmu, &unit, smmu::CORE_BANK))
            .map_err(|e| {
                self.log(format_args!("the process table was not taken: {e:?}"));
                Errno::EIO
            })
    }

    /// Writes one submission into the ring and has the command processor take it. Called with
    /// the render lock held.
    fn queue(&self, s: &Sleepable, table: Table, buffers: &[(Buffer, bool)]) -> Result<u32, Errno> {
        let engine = self.engine.lock().clone().ok_or(Errno::EIO)?;
        let mut ring = *self.ring.lock();
        let seq = ring.next_sequence();
        let packets = packets(&ring, seq, table, buffers);
        let mut waited = 0;
        while ring.put(&*engine, &packets).is_err() {
            if waited >= RING_WAIT_MS {
                return Err(Errno::EBUSY);
            }
            bus::manager().sleep_ms(s, 1);
            waited += 1;
        }
        ring.loaded = Some(table.context);
        *self.ring.lock() = ring;
        core3d::kick(&self.unit_regs(), &ring, &*engine);
        Ok(seq)
    }

    /// Restarts the graphics processor after a submission hung it (03 §8.2): that one is given
    /// up, and those after it are written into the ring again. From the worker, with `changing`
    /// held.
    pub(crate) fn recover(&self, s: &Sleepable) {
        let Some(engine) = self.engine.lock().clone() else {
            return;
        };
        let gpu = self.gpu.lock(s);
        let fence = ring::Memory::fence(&*engine);
        let hung = {
            let mut pending = self.pending.lock();
            match pending.front() {
                Some(p) if p.seq == fence.wrapping_add(1) => pending.pop_front(),
                _ => None,
            }
        };
        if let Some(p) = hung {
            self.log(format_args!(
                "submission {} hung the graphics processor; it is given up",
                p.seq
            ));
            ring::Memory::set_fence(&*engine, p.seq);
            p.fence.fail();
        }
        self.complete();
        core3d::halt(&self.unit_regs());
        *self.core_state.lock() = gmu::Core::Hung;
        self.stop_unit();
        // The bank is as after a first start, with no process's table: the next submission
        // opens its lower half again, and nothing the unit cached of the old tables is left.
        let unit = self.translating.lock().as_mut().and_then(|t| {
            let was = t.lower;
            t.lower = false;
            was.then_some(t.unit)
        });
        if let Some(unit) = unit
            && let Err(e) = smmu::set_process_table(&self.smmu, &unit, smmu::CORE_BANK, None)
        {
            self.log(format_args!("the process table was not taken away: {e:?}"));
        }
        // The ring starts again behind what is left: a start moves the fence up to the last
        // number given out, which would finish submissions that have not run.
        let last = self.ring.lock().sequence;
        self.ring.lock().sequence = ring::Memory::fence(&*engine);
        let again = self.start_unit(s).and_then(|_| self.start_core(s));
        match again {
            Ok(text) => {
                self.log(format_args!("restarted: {text}"));
                *self.core_status.lock() = text;
            }
            Err(text) => {
                self.log(format_args!("not restarted: {text}"));
                *self.core_status.lock() = text;
                self.ring.lock().sequence = last;
                // Nothing will run what is left.
                let left: Vec<Pending> = self.pending.lock().drain(..).collect();
                for p in left {
                    p.fence.fail();
                }
                self.wake_waiters();
                drop(gpu);
                return;
            }
        }
        // The lower half is as it was; what was pending goes in again, with its numbers.
        let left: Vec<(Table, Commands, u32)> = self
            .pending
            .lock()
            .iter()
            .map(|p| (p.table, p.buffers.clone(), p.seq))
            .collect();
        let mut ring = *self.ring.lock();
        for (table, buffers, seq) in left {
            let packets = packets(&ring, seq, table, &buffers);
            if ring.put(&*engine, &packets).is_err() {
                // No room, which an empty ring has for all it held before: given up from here.
                let mut rest = Vec::new();
                self.pending.lock().retain(|p| {
                    let keep =
                        seq.wrapping_sub(p.seq) > 0 && seq.wrapping_sub(p.seq) <= u32::MAX / 2;
                    if !keep {
                        rest.push(Arc::clone(&p.fence));
                    }
                    keep
                });
                for f in rest {
                    f.fail();
                }
                break;
            }
            ring.loaded = Some(table.context);
        }
        // The numbers given out go on from the last one, or from the one the start's own
        // submission took if nothing was left to run again: never one a fence has already.
        if last.wrapping_sub(ring.sequence) <= u32::MAX / 2 {
            ring.sequence = last;
        }
        *self.ring.lock() = ring;
        core3d::kick(&self.unit_regs(), &ring, &*engine);
        self.wake_waiters();
        drop(gpu);
    }
}

/// The ring's words for one submission: with the change of table and the buffers that restore
/// state when the command processor does not have this context loaded.
fn packets(ring: &ring::Ring, seq: u32, table: Table, buffers: &[(Buffer, bool)]) -> Vec<u32> {
    let switch = ring.loaded != Some(table.context);
    let run: Vec<Buffer> = buffers
        .iter()
        .filter(|(_, restore)| switch || !restore)
        .map(|(b, _)| *b)
        .collect();
    ring::submission(seq, engine::BOOKKEEPING_AT, switch.then_some(table), &run)
}

/// The card's driver side.
pub(crate) struct Render(
    pub(crate) Arc<Device>,
    /// The display firmware left running, if the card shows on it.
    pub(crate) Option<crate::display::Display>,
);

/// The time left until the absolute time of the monotonic clock at `at` in `arg`, in
/// nanoseconds.
fn time_left(arg: &[u8], at: usize) -> u64 {
    let (sec, nsec) = (u::u64_at(arg, at), u::u64_at(arg, at + 8));
    if sec > i64::MAX as u64 / 1_000_000_000 || nsec >= 1_000_000_000 {
        return if sec > i64::MAX as u64 {
            0
        } else {
            u64::MAX / 2
        };
    }
    (sec * 1_000_000_000 + nsec).saturating_sub(drm::uptime_ns())
}

/// Waits for `fence`, as long as a job may take.
fn wait_fence(s: &Sleepable, fence: &Arc<dyn drm::Fence>) -> Result<(), Errno> {
    let mut waited = 0;
    while !fence.signaled() {
        if !fence.wait(s, 1_000_000_000) {
            waited += 1;
            if waited >= FENCE_WAIT_S {
                return Err(Errno::ETIMEDOUT);
            }
        }
    }
    Ok(())
}

impl DrmDriver for Render {
    fn info(&self) -> DriverInfo {
        DriverInfo {
            name: u::NAME,
            desc: u::DESC,
            date: u::DATE,
            major: u::MAJOR,
            minor: u::MINOR,
            patch: 0,
        }
    }

    fn render(&self) -> bool {
        true
    }

    fn kms(&self) -> Option<&drm::kms::Kms> {
        self.1.as_ref().map(|d| &d.kms)
    }

    fn dumb(&self) -> Option<drm::DumbLimits> {
        self.1.as_ref().map(|_| drm::DumbLimits::default())
    }

    fn dumb_gem(&self, cx: &IoctlCx<'_>, size: u64) -> Option<Result<Arc<Gem>, Errno>> {
        self.1
            .as_ref()
            .map(|_| crate::display::scanout_gem(cx, size, 0))
    }

    // A scan-out buffer is drawn into and shown by this card alone.
    fn shares_in_place(&self) -> bool {
        self.1.is_some()
    }

    fn last_close(&self) {
        // Nobody drives the display: the console's picture, not the last of the program
        // that quit. Its buffers stay held until the display has left them.
        if let Some(d) = &self.1 {
            d.show_firmware();
        }
    }

    fn release_display(&self, _: &Sleepable) -> bool {
        self.1.as_ref().is_none_or(crate::display::Display::release)
    }

    fn panic_restore(&self) {
        if let Some(d) = &self.1 {
            d.show_firmware();
        }
    }

    fn ioctl_cx(&self, cx: &IoctlCx<'_>, nr: u8, arg: &mut [u8]) -> Result<usize, Errno> {
        let d = &self.0;
        if d.exit.load(Ordering::Acquire) {
            return Err(Errno::ENODEV);
        }
        let s = cx.sleepable();
        d.settle(s);
        match nr {
            u::GET_PARAM => self.get_param(cx, arg),
            u::SET_PARAM => self.set_param(arg),
            u::GEM_NEW => {
                let (size, flags) = (u::u64_at(arg, 0), u::u32_at(arg, 8));
                if size == 0 || flags & !u::BO_FLAGS != 0 {
                    return Err(Errno::EINVAL);
                }
                // One way of caching, and not the one this graphics processor lacks.
                let cache = flags & u::BO_CACHE_MASK;
                if !matches!(cache, u::BO_CACHED | u::BO_WC | u::BO_UNCACHED) {
                    return Err(Errno::EINVAL);
                }
                // What is to be shown is made as the display reads it: in one run of memory.
                let handle = if flags & u::BO_SCANOUT != 0 && self.1.is_some() {
                    let gem = crate::display::scanout_gem(cx, size, flags)?;
                    cx.name_gem(&gem)?
                } else {
                    cx.new_tagged_gem(size, WC, Arc::new(Made(flags)))?.0
                };
                u::put_u32(arg, 12, handle);
                Ok(0)
            }
            u::GEM_INFO => self.gem_info(cx, arg),
            u::GEM_CPU_PREP => {
                let (handle, op) = (u::u32_at(arg, 0), u::u32_at(arg, 4));
                if op & !u::PREP_FLAGS != 0 {
                    return Err(Errno::EINVAL);
                }
                let gem = cx.gem(handle).ok_or(Errno::ENOENT)?;
                let fences = gem
                    .reservation()
                    .lock()
                    .blocking(op & u::PREP_WRITE != 0, None);
                for f in fences {
                    if f.signaled() {
                        continue;
                    }
                    if op & u::PREP_NOSYNC != 0 {
                        return Err(Errno::EBUSY);
                    }
                    if !f.wait(s, time_left(arg, 8)) && !f.signaled() {
                        return Err(Errno::ETIMEDOUT);
                    }
                }
                Ok(0)
            }
            u::GEM_CPU_FINI => cx.gem(u::u32_at(arg, 0)).map(|_| 0).ok_or(Errno::ENOENT),
            u::GEM_SUBMIT => self.submit(cx, arg),
            u::WAIT_FENCE => {
                let (seq, flags, pad) = (u::u32_at(arg, 0), u::u32_at(arg, 4), u::u32_at(arg, 28));
                if flags & !1 != 0 || pad != 0 {
                    return Err(Errno::EINVAL);
                }
                let issued = d.ring.lock().sequence;
                if issued.wrapping_sub(seq) > u32::MAX / 2 {
                    return Err(Errno::EINVAL);
                }
                let left = time_left(arg, 8);
                let mut done = || d.finished(seq);
                if bus::manager().wait_timeout(s, &d.done, &mut done, left) {
                    Ok(0)
                } else {
                    Err(Errno::ETIMEDOUT)
                }
            }
            u::GEM_MADVISE => {
                let (handle, advice) = (u::u32_at(arg, 0), u::u32_at(arg, 4));
                if advice != u::MADV_WILLNEED && advice != u::MADV_DONTNEED {
                    return Err(Errno::EINVAL);
                }
                cx.gem(handle).ok_or(Errno::ENOENT)?;
                // Nothing is taken from a buffer a program says it can spare.
                u::put_u32(arg, 8, 1);
                Ok(0)
            }
            u::SUBMITQUEUE_NEW => {
                let (flags, priority) = (u::u32_at(arg, 0), u::u32_at(arg, 4));
                if flags & !1 != 0 || priority >= u::PRIORITIES {
                    return Err(Errno::EINVAL);
                }
                let mut gpu = d.gpu.lock(s);
                let file = d.file(&mut gpu, cx.file_id())?;
                file.next_queue = file.next_queue.wrapping_add(1).max(1);
                let id = file.next_queue;
                file.queues.insert(id, priority);
                u::put_u32(arg, 8, id);
                Ok(0)
            }
            u::SUBMITQUEUE_CLOSE => {
                let id = u::u32_at(arg, 0);
                let mut gpu = d.gpu.lock(s);
                let file = d.file(&mut gpu, cx.file_id())?;
                // Queue 0 is every file's own, and stays.
                if id == 0 {
                    return Err(Errno::ENOENT);
                }
                file.queues.remove(&id).map(|_| 0).ok_or(Errno::ENOENT)
            }
            u::SUBMITQUEUE_QUERY => {
                let (data, id, param, len) = (
                    u::u64_at(arg, 0),
                    u::u32_at(arg, 8),
                    u::u32_at(arg, 12),
                    u::u32_at(arg, 16),
                );
                if param != u::QUEUE_PARAM_FAULTS || u::u32_at(arg, 20) != 0 {
                    return Err(Errno::EINVAL);
                }
                {
                    let mut gpu = d.gpu.lock(s);
                    let file = d.file(&mut gpu, cx.file_id())?;
                    if id != 0 && !file.queues.contains_key(&id) {
                        return Err(Errno::ENOENT);
                    }
                }
                // No fault is laid to a queue yet.
                let count = 0u32.to_le_bytes();
                let n = (len as usize).min(count.len());
                cx.copy_out(data, &count[..n])?;
                u::put_u32(arg, 16, 4);
                Ok(0)
            }
            _ => Err(Errno::ENOTTY),
        }
    }

    fn handle_closed(&self, file: u64, gem: &Arc<Gem>) {
        let d = &self.0;
        d.closed
            .lock()
            .push_back(Closed::Handle(file, Arc::clone(gem)));
        d.queue.wake_all();
    }

    fn file_closed(&self, file: u64) {
        let d = &self.0;
        d.closed.lock().push_back(Closed::File(file));
        d.queue.wake_all();
    }
}

impl Render {
    fn get_param(&self, cx: &IoctlCx<'_>, arg: &mut [u8]) -> Result<usize, Errno> {
        let d = &self.0;
        let (pipe, param) = (u::u32_at(arg, 0), u::u32_at(arg, 4));
        if pipe != u::PIPE_3D0 || u::u32_at(arg, 16) != 0 || u::u32_at(arg, 20) != 0 {
            return Err(Errno::EINVAL);
        }
        let value = match param {
            u::PARAM_TIMESTAMP => {
                d.ensure_running(cx.sleepable())?;
                gmu::always_on_counter(&d.unit_regs())
            }
            u::PARAM_FAULTS => d.faults.load(Ordering::Relaxed),
            other => u::constant(other).ok_or(Errno::EINVAL)?,
        };
        u::put_u64(arg, 8, value);
        Ok(0)
    }

    fn set_param(&self, arg: &[u8]) -> Result<usize, Errno> {
        if u::u32_at(arg, 0) != u::PIPE_3D0 {
            return Err(Errno::EINVAL);
        }
        match u::u32_at(arg, 4) {
            // A name for reports of a fault: taken, and not kept.
            u::PARAM_COMM | u::PARAM_CMDLINE => Ok(0),
            // The counters are never taken from a program as it is.
            u::PARAM_SYSPROF if u::u64_at(arg, 8) == 0 => Ok(0),
            _ => Err(Errno::EINVAL),
        }
    }

    fn gem_info(&self, cx: &IoctlCx<'_>, arg: &mut [u8]) -> Result<usize, Errno> {
        let d = &self.0;
        let (handle, info, value, len) = (
            u::u32_at(arg, 0),
            u::u32_at(arg, 4),
            u::u64_at(arg, 8),
            u::u32_at(arg, 16),
        );
        if u::u32_at(arg, 20) != 0 {
            return Err(Errno::EINVAL);
        }
        let gem = cx.gem(handle).ok_or(Errno::ENOENT)?;
        let names = matches!(
            info,
            u::INFO_SET_NAME | u::INFO_GET_NAME | u::INFO_SET_METADATA | u::INFO_GET_METADATA
        );
        if !names && len != 0 {
            return Err(Errno::EINVAL);
        }
        let out = match info {
            u::INFO_GET_OFFSET => gem.mmap_offset(),
            u::INFO_GET_IOVA | u::INFO_SET_IOVA => {
                let s = cx.sleepable();
                let mut gpu = d.gpu.lock(s);
                let file = d.file(&mut gpu, cx.file_id())?;
                d.reap(cx.file_id(), file);
                match (info, value) {
                    (u::INFO_GET_IOVA, _) => d.place(file, &gem, None)?,
                    // No address: the one it had is given up, if nothing in the ring uses it.
                    (_, 0) => {
                        if let Some(m) = file.mapped.remove(&key(&gem)) {
                            file.leaving.push(m);
                            d.reap(cx.file_id(), file);
                        }
                        0
                    }
                    (_, at) => d.place(file, &gem, Some(at))?,
                }
            }
            u::INFO_GET_FLAGS => {
                let made = gem.tag().and_then(|t| t.downcast_ref::<Made>());
                u64::from(made.map_or(u::BO_WC, |m| m.0))
            }
            // A name is for reports the driver does not make.
            u::INFO_SET_NAME => value,
            u::INFO_GET_NAME => {
                u::put_u32(arg, 16, 0);
                value
            }
            _ => return Err(Errno::EINVAL),
        };
        u::put_u64(arg, 8, out);
        Ok(0)
    }

    /// An array of a submission, copied in: `count` elements `stride` bytes apart, of which
    /// the first `size` bytes are read.
    fn array(
        cx: &IoctlCx<'_>,
        at: u64,
        count: u32,
        stride: usize,
        size: usize,
        most: u32,
    ) -> Result<Vec<Vec<u8>>, Errno> {
        if count > most || (count != 0 && stride < size) {
            return Err(Errno::EINVAL);
        }
        let mut all = Vec::new();
        all.try_reserve(count as usize).map_err(|_| Errno::ENOMEM)?;
        for i in 0..u64::from(count) {
            let mut one = alloc::vec![0u8; size];
            let from = at.checked_add(i * stride as u64).ok_or(Errno::EFAULT)?;
            cx.copy_in(&mut one, from)?;
            all.push(one);
        }
        Ok(all)
    }

    fn submit(&self, cx: &IoctlCx<'_>, arg: &mut [u8]) -> Result<usize, Errno> {
        let d = &self.0;
        let s = cx.sleepable();
        let flags = u::u32_at(arg, 0);
        if flags & u::PIPE_MASK != u::PIPE_3D0
            || flags & !u::PIPE_MASK & !u::SUBMIT_FLAGS != 0
            || u::u32_at(arg, 68) != 0
        {
            return Err(Errno::EINVAL);
        }
        // A submission may have no commands: Turnip sends such to have a fence that comes
        // after all it sent before. It takes its place in the ring like any other.
        let (bos, cmds) = (u::u32_at(arg, 8), u::u32_at(arg, 12));
        let queue = u::u32_at(arg, 36);
        let bo_list = Self::array(
            cx,
            u::u64_at(arg, 16),
            bos,
            u::SUBMIT_BO_SIZE,
            8,
            u::MAX_BOS,
        )?;
        let cmd_list = Self::array(
            cx,
            u::u64_at(arg, 24),
            cmds,
            u::SUBMIT_CMD_SIZE,
            u::SUBMIT_CMD_SIZE,
            u::MAX_CMDS,
        )?;
        let stride = u::u32_at(arg, 64) as usize;
        let syncs = |on: u32, at: usize, count: usize| -> Result<Vec<SyncObj>, Errno> {
            if flags & on == 0 {
                return Ok(Vec::new());
            }
            let n = u::u32_at(arg, count);
            Self::array(
                cx,
                u::u64_at(arg, at),
                n,
                stride,
                u::SYNCOBJ_SIZE,
                u::MAX_SYNCOBJS,
            )?
            .iter()
            .map(|b| SyncObj::parse(b).map_err(|_| Errno::EINVAL))
            .collect()
        };
        let (wait_for, signal) = (
            syncs(u::SUBMIT_SYNCOBJ_IN, 40, 56)?,
            syncs(u::SUBMIT_SYNCOBJ_OUT, 48, 60)?,
        );

        // The buffers, and how each is used.
        let mut gems = Vec::new();
        for b in &bo_list {
            let (how, handle) = (u::u32_at(b, 0), u::u32_at(b, 4));
            if how & !u::SUBMIT_BO_FLAGS != 0 {
                return Err(Errno::EINVAL);
            }
            gems.push((cx.gem(handle).ok_or(Errno::ENOENT)?, how));
        }
        let commands: Vec<Cmd> = cmd_list
            .iter()
            .map(|c| Cmd::parse(c, bos).map_err(|_| Errno::EINVAL))
            .collect::<Result<_, _>>()?;

        // Everything it depends on, on the requester's thread.
        if flags & u::SUBMIT_FENCE_FD_IN != 0 {
            #[expect(clippy::cast_possible_wrap, reason = "a descriptor, as given")]
            let fd = u::u32_at(arg, 32) as i32;
            wait_fence(s, &cx.import_sync_file(fd)?)?;
        }
        for w in &wait_for {
            let slot = cx.syncobj(w.handle).ok_or(Errno::ENOENT)?;
            let fence = if w.point != 0 {
                slot.find(w.point)?
            } else {
                slot.fence()
            };
            // One with nothing in it has nothing to wait for.
            if let Some(f) = fence {
                wait_fence(s, &f)?;
            }
        }
        if flags & u::SUBMIT_NO_IMPLICIT == 0 {
            for (gem, how) in &gems {
                if how & u::SUBMIT_BO_NO_IMPLICIT != 0 {
                    continue;
                }
                let write = how & u::SUBMIT_BO_WRITE != 0;
                let fences = gem.reservation().lock().blocking(write, Some(RING));
                for f in fences {
                    wait_fence(s, &f)?;
                }
            }
        }
        d.ensure_running(s)?;

        let (seq, fence) = {
            let mut gpu = d.gpu.lock(s);
            if *d.core_state.lock() != gmu::Core::Started {
                return Err(Errno::EAGAIN);
            }
            let id = cx.file_id();
            let file = d.file(&mut gpu, id)?;
            if queue != 0 && !file.queues.contains_key(&queue) {
                return Err(Errno::ENOENT);
            }
            let mut buffers = Vec::new();
            let restore = d.ring.lock().loaded != Some(file.context);
            for c in &commands {
                let (gem, _) = &gems[c.bo as usize];
                let m = file.mapped.get(&key(gem)).ok_or(Errno::EINVAL)?;
                let end = u64::from(c.offset) + 4 * u64::from(c.words);
                if end > m.len {
                    return Err(Errno::EINVAL);
                }
                buffers.push((
                    Buffer {
                        at: m.at + u64::from(c.offset),
                        words: c.words,
                    },
                    c.restore,
                ));
            }
            let table = Table {
                root: file.table.root,
                context: file.context,
            };
            d.open_lower(table.root)?;
            // In the list before the command processor can be done with it. Its number is the
            // next: the render lock keeps others from taking it.
            let seq = d.ring.lock().sequence.wrapping_add(1);
            let fence = Arc::new(SubmitFence {
                dev: Arc::downgrade(d),
                seq,
                failed: AtomicBool::new(false),
            });
            d.pending.lock().push_back(Pending {
                seq,
                file: id,
                fence: Arc::clone(&fence),
                table,
                buffers: buffers.clone(),
                _keep: gems.iter().map(|(g, _)| Arc::clone(g)).collect(),
                cached: gems
                    .iter()
                    .filter_map(|(g, _)| file.mapped.get(&key(g))?.cached.clone())
                    .collect(),
            });
            if let Err(e) = d.queue(s, table, &buffers) {
                // Not in the ring, and its number not given out.
                d.pending.lock().retain(|p| p.seq != seq);
                return Err(e);
            }
            // A table the command processor has left is no one's now.
            if restore {
                gpu.retired.clear();
            }
            let fence: Arc<dyn drm::Fence> = fence;
            (seq, fence)
        };
        d.queue.wake_all();

        for (gem, how) in &gems {
            let write = how & u::SUBMIT_BO_WRITE != 0;
            gem.reservation()
                .lock()
                .add(Arc::clone(&fence), write, RING);
        }
        for w in wait_for.iter().filter(|w| w.reset) {
            if let Some(slot) = cx.syncobj(w.handle) {
                slot.set(None);
            }
        }
        for o in &signal {
            let slot = cx.syncobj(o.handle).ok_or(Errno::ENOENT)?;
            if o.point != 0 {
                slot.add_point(o.point, Arc::clone(&fence))?;
            } else {
                slot.set(Some(Arc::clone(&fence)));
            }
        }
        if flags & u::SUBMIT_FENCE_FD_OUT != 0 {
            let fd = cx.export_sync_file(Arc::clone(&fence))?;
            #[expect(clippy::cast_sign_loss, reason = "a descriptor, as the field holds it")]
            u::put_u32(arg, 32, fd as u32);
        }
        u::put_u32(arg, 4, seq);
        Ok(0)
    }
}
