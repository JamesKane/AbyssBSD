// SPDX-License-Identifier: BSD-2-Clause
//! A D700's half of the render interface ([`crate::amd::render`]; docs/graphics/southern-islands.md
//! §11), over engines that a trigger of [`super::engines`] brought
//! up: page tables and buffers in video memory, and jobs on its five rings.
//! The packets and the checks are `amdgpu::si::frame`'s.
//!
//! A ring that hangs is not reset by itself: the reference has no such thing
//! for these GPUs. The GPU is taken off the bus, so that it writes to nothing
//! that is given to others, and every job counts as done. The whole of it is
//! then reset and started again while clients wait
//! ([`super::engines::SiEngines::recover`]). What cannot be brought back is
//! refused until a power off.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;

use core::ops::Range as Bytes;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

use abi::errno::Errno;
use amd_kms::Render as _;
use amdgpu::info::Device;
use amdgpu::regs::Window;
use amdgpu::si::command_ring::Ring;
use amdgpu::si::device::{self, Found};
use amdgpu::si::dma_engine;
use amdgpu::si::engines::{QUEUES, Queue, SLOTS, StepError, Up};
use amdgpu::si::frame::{self, Commands};
use amdgpu::si::memory_hub::{self, Map};
use amdgpu::si::page_table::{Access, Error, Memory, PAGE, Space, Tables};
use drm::gem::{CacheMode, Gem};
use drm::{DriverInfo, DrmDriver, IoctlCx};
use sched::Sleepable;
use sync::SpinLock;
use vgapci::Aperture;

use super::Writing;
use super::engines::{Shared, SiEngines};
use crate::amd::gate::Gate;
use crate::amd::render::{
    Chip, ENGINES, Engine, Held, Job, Range, Render, Submitted, Switches, VideoWork, handle,
};
use crate::amd::vram::{VideoMemory, VramBlock, VramPool};

/// Video memory for clients' buffers, and for their page tables; the
/// driver's own part follows. All of it is in the processor's window, and
/// buffers have what is past the window too.
const BUFFERS: Bytes<u64> = 16 << 20..200 << 20;
const TABLES: Bytes<u64> = 200 << 20..super::engines::VIDEO_AT;

/// Who has which part of them. There is one for the driver's life: a program
/// may still have a buffer of a render node that is gone, and a later node
/// must not give its memory to another.
pub(crate) struct Pools {
    pub(crate) buffers: VideoMemory,
    pub(crate) tables: Arc<VramPool>,
}

impl Pools {
    /// `picture`: the GPU shows the firmware's, which is before the buffers,
    /// with the surfaces the card copies to. `past`: the video memory past the
    /// processor's window. Neither of the D700s' video BIOSes keeps any of it
    /// (their `VRAM_UsageByFirmware`), nor does the reference.
    pub(crate) fn new(picture: bool, past: Bytes<u64>) -> Self {
        let start = if picture {
            super::display::SURFACES_END
        } else {
            BUFFERS.start
        };
        Self {
            buffers: VideoMemory {
                near: VramPool::new(start, BUFFERS.end),
                far: VramPool::new(past.start, past.end),
            },
            tables: VramPool::new(TABLES.start, TABLES.end),
        }
    }
}

/// The last of the driver's own [`SLOTS`] are where a DMA engine finds the
/// system memory it copies to (2 MiB); programs' words have the others.
const COPY_SLOTS: u32 = 512;
const WORD_SLOTS: u32 = SLOTS - COPY_SLOTS;

/// `AMDGPU_VM_PAGE_*` of a mapping. The hardware has no bit for running
/// shaders from a page.
const READABLE: u32 = 1 << 1;
const WRITEABLE: u32 = 1 << 2;
/// `AMDGPU_IB_FLAG_CE` and `AMDGPU_IB_FLAG_EMIT_MEM_SYNC`.
const CONSTANT: u32 = 1 << 0;
const READ_AGAIN: u32 = 1 << 6;

/// Whether a node's GPU can be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum Condition {
    Works,
    /// A ring hung, and it is being reset: nothing is to touch it. Clients
    /// wait.
    Resetting,
    /// It was reset, and clients' page tables are being written again. They
    /// still wait.
    Rebuilding,
    /// It hangs for good, and is off the bus.
    Lost,
}

/// That, for all who ask. It is changed with [`SiRender::up`] locked.
#[derive(Debug, Default)]
struct Health(AtomicU8);

impl Health {
    fn get(&self) -> Condition {
        const ALL: [Condition; 3] = [
            Condition::Works,
            Condition::Resetting,
            Condition::Rebuilding,
        ];
        let now = self.0.load(Ordering::Acquire);
        let known = ALL.into_iter().find(|c| *c as u8 == now);
        known.unwrap_or(Condition::Lost)
    }

    fn set(&self, to: Condition) {
        self.0.store(to as u8, Ordering::Release);
    }

    /// Whether the processor may write page tables. While it may not, their
    /// copies are changed alone: all are written again before it may.
    fn takes_tables(&self) -> bool {
        matches!(self.get(), Condition::Works | Condition::Rebuilding)
    }
}

/// Clients' page tables, in video memory.
pub(crate) struct PoolTables {
    gpu: Arc<Aperture>,
    health: Arc<Health>,
    /// Where video memory starts, to the memory controller.
    vram: u64,
    pool: Arc<VramPool>,
    /// By the memory controller's address.
    blocks: BTreeMap<u64, Arc<VramBlock>>,
}

impl Tables for PoolTables {
    fn allocate(&mut self, bytes: u64) -> Option<u64> {
        let block = self.pool.alloc(bytes)?;
        let first = usize::try_from(block.offset()).ok()?;
        if self.health.takes_tables() {
            for at in (first..first + usize::try_from(bytes).ok()?).step_by(8) {
                self.gpu.vram_write64(at, 0);
            }
        }
        let address = self.vram + block.offset();
        self.blocks.insert(address, block);
        Some(address)
    }

    fn write(&mut self, table: u64, index: u32, entry: u64) {
        // One store: the engines walk the tables while they are written.
        if self.health.takes_tables()
            && let Ok(at) = usize::try_from(table - self.vram + u64::from(index) * 8)
        {
            self.gpu.vram_write64(at, entry);
        }
    }

    fn free(&mut self, table: u64, _: u64) {
        self.blocks.remove(&table);
    }
}

pub(crate) struct ClientSpace {
    context: u32,
    space: Space<PoolTables>,
}

/// What a job needs of a client's address space.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Place {
    context: u32,
    directory: u64,
}

/// A page that clients are told in when their jobs are done.
struct Word {
    gem: Arc<Gem>,
    /// Its bus address, and its address in the driver's address space.
    bus: u64,
    address: u64,
    /// The last jobs there were when its client had let go of it: past them,
    /// nothing writes to it.
    after: Option<[u32; QUEUES]>,
}

/// One D700 with a render node.
pub(crate) struct SiRender {
    name: String,
    shared: Arc<Shared>,
    /// Who resets the GPU.
    engines: Weak<SiEngines>,
    gate: Gate,
    /// Open but for a reset: whoever is inside writes to video memory.
    window: Gate,
    /// Until the engines are taken back. While the GPU is being reset they are
    /// as they were.
    up: SpinLock<Option<Up>>,
    found: Found,
    /// The card has the GPU's display too.
    shows: bool,
    tables: Arc<VramPool>,
    words: SpinLock<Vec<Option<Word>>>,
    /// Those let go of, to be dropped where no lock is held: that may free
    /// their pages.
    gone: SpinLock<Vec<Word>>,
    switches: Switches,
    /// The client's context that each ring last ran a job of.
    contexts: [AtomicU32; QUEUES],
    /// The engines are being taken back: no more jobs.
    ending: AtomicBool,
    health: Arc<Health>,
}

fn queue(engine: Engine) -> Option<Queue> {
    Some(match engine {
        Engine::Gfx => Queue::Command(Ring::Graphics),
        Engine::Compute(0) => Queue::Command(Ring::Compute0),
        Engine::Compute(1) => Queue::Command(Ring::Compute1),
        Engine::Dma(0) => Queue::Dma(dma_engine::Engine::First),
        Engine::Dma(1) => Queue::Dma(dma_engine::Engine::Second),
        Engine::Compute(_) | Engine::Dma(_) => return None,
    })
}

/// Whether job `number` is done when `finished` is the last that was.
fn passed(number: u32, finished: u32) -> bool {
    finished.wrapping_sub(number) < 1 << 31
}

fn mapping_error(e: Error) -> Errno {
    match e {
        Error::Range => Errno::EINVAL,
        Error::Busy => Errno::EBUSY,
        Error::NoMemory => Errno::ENOMEM,
    }
}

impl SiRender {
    pub(crate) fn new(
        name: String,
        shared: Arc<Shared>,
        engines: Weak<SiEngines>,
        tables: Arc<VramPool>,
        up: Up,
        found: Found,
        shows: bool,
    ) -> Arc<Self> {
        Arc::new(Self {
            name,
            shared,
            engines,
            gate: Gate::default(),
            window: Gate::default(),
            up: SpinLock::new(Some(up)),
            found,
            shows,
            tables,
            words: SpinLock::new(Vec::new()),
            gone: SpinLock::new(Vec::new()),
            switches: Switches::default(),
            contexts: [const { AtomicU32::new(0) }; QUEUES],
            ending: AtomicBool::new(false),
            health: Arc::new(Health::default()),
        })
    }

    /// How long [`SiRender::end`] waits for the jobs there are, in
    /// milliseconds.
    const END_MS: u32 = 10_000;

    /// Ends all work: takes no more, waits for what there is, and gives the
    /// engines back. `None` if they hang; the GPU is then off the bus. Only
    /// after this may the memory jobs use be freed.
    pub(crate) fn end(&self, s: &Sleepable) -> Option<Up> {
        self.gate.close(s);
        // With the lock: no submission is half way.
        let up = {
            let up = self.up.lock();
            self.ending.store(true, Ordering::Release);
            up.clone()?
        };
        let idle = || {
            Queue::ALL
                .into_iter()
                .all(|q| passed(up.last(q), Up::finished(&*self.shared, q)))
        };
        for _ in 0..Self::END_MS {
            if !self.alive() {
                return None;
            }
            if idle() {
                return self.up.lock().take();
            }
            bus::manager().sleep_ms(s, 1);
        }
        self.off_the_bus(Condition::Lost);
        self.log(format_args!(
            "render: the jobs there are do not end; the GPU is off the bus"
        ));
        None
    }

    /// How long [`SiRender::settle`] waits, in milliseconds: past it, a ring
    /// hangs, and is found out elsewhere.
    const SETTLE_MS: u32 = 10_000;

    /// Waits for the jobs given so far, not for later ones.
    pub(crate) fn settle(&self, s: &Sleepable) {
        let last = {
            let up = self.up.lock();
            let Some(up) = &*up else {
                return;
            };
            Queue::ALL.map(|q| (q, up.last(q)))
        };
        let done = || {
            !self.alive()
                || last
                    .iter()
                    .all(|(q, n)| passed(*n, Up::finished(&*self.shared, *q)))
        };
        for _ in 0..Self::SETTLE_MS {
            if done() {
                return;
            }
            bus::manager().sleep_ms(s, 1);
        }
        self.log(format_args!(
            "render: jobs did not end before a switch of the clocks"
        ));
    }

    /// Takes a GPU that worked off the bus. Whether it did.
    fn off_the_bus(&self, to: Condition) -> bool {
        // With the lock: no submission is half way.
        let _up = self.up.lock();
        if !self.alive() {
            return false;
        }
        // Before the jobs count as done, and their memory is given to others.
        self.shared.gpu().pci().set_bus_master(false);
        self.health.set(to);
        true
    }

    /// For the reset, once the GPU is off the bus: waits until no one is at
    /// its video memory. The engines as they were.
    pub(super) fn begin_reset(&self, s: &Sleepable) -> Option<Up> {
        self.window.close(s);
        self.up.lock().clone()
    }

    /// The last job that each engine has finished, by the words that they
    /// write: until they are started again, what they did before the reset.
    pub(super) fn stopped_at(&self) -> [u32; ENGINES] {
        let mut last = [0; ENGINES];
        for engine in Engine::all() {
            if let Some(queue) = queue(engine) {
                last[engine.index()] = Up::finished(&*self.shared, queue);
            }
        }
        last
    }

    /// What the engines and the driver share, which outlives a reset.
    pub(super) fn shared(&self) -> &Arc<Shared> {
        &self.shared
    }

    /// The engines are `up` again, `before` being what they were: the driver's
    /// own address space gets the pages back that jobs tell clients in, and
    /// their page tables may be written. Whether everything is where it was.
    pub(super) fn begin_rebuilding(&self, up: &mut Up, before: &Up) -> bool {
        // Clients' tables, and what they were told, are by these addresses.
        if up.map() != before.map() {
            return false;
        }
        let words = self.words.lock();
        let pages: Vec<_> = words.iter().map(|w| w.as_ref().map(|w| w.bus)).collect();
        let placed = self.shared.with(&|_| {}, |m| {
            up.follow(m, before);
            pages.is_empty() || up.place_run(m, 0, &pages).is_some()
        });
        drop(words);
        let _up = self.up.lock();
        self.health.set(Condition::Rebuilding);
        placed
    }

    /// Writes a client's page tables again. How many entries were compared
    /// with what the reset left of them, and how many differed.
    pub(super) fn rebuild(&self, client: &mut ClientSpace) -> (usize, usize) {
        /// Each is a read across the bus.
        const MOST: usize = 1024;
        let gpu = self.shared.gpu();
        let vram = client.space.tables().vram;
        let read = |table: u64, index: u32| {
            let at = usize::try_from(table - vram).unwrap_or(usize::MAX);
            let at = at.saturating_add(index as usize * 8);
            let half = |at| u64::from(gpu.vram_read32(at).unwrap_or(0));
            half(at) | half(at.saturating_add(4)) << 32
        };
        let compared = client.space.compare(MOST, read);
        client.space.rewrite();
        compared
    }

    /// The reset is over: clients go on, on `up`; or, with none, never.
    pub(super) fn end_reset(&self, up: Option<Up>) {
        let mut now = self.up.lock();
        if let Some(up) = up {
            *now = Some(up);
            // Relaxed: read with the lock held.
            for context in &self.contexts {
                context.store(0, Ordering::Relaxed);
            }
            self.switches.clear();
            self.window.open();
            self.health.set(Condition::Works);
        } else {
            self.shared.gpu().pci().set_bus_master(false);
            self.health.set(Condition::Lost);
        }
    }

    /// Puts work of the driver's own on the engine the reference has for it.
    fn own_work(
        &self,
        work: impl FnOnce(&Up, Map) -> Option<frame::Work>,
    ) -> Result<(Engine, u32), Held> {
        const ENGINE: Engine = Engine::Dma(0);
        let queue = queue(ENGINE).ok_or(Held::Failed(Errno::ENODEV))?;
        let mut up = self.up.lock();
        self.takes_jobs()?;
        let up = up.as_mut().ok_or(Held::Failed(Errno::ENODEV))?;
        let work = work(up, up.map()).ok_or(Held::Failed(Errno::EINVAL))?;
        let seq = self
            .shared
            .with(&|_| {}, |m| {
                up.submit(m, queue, |out| frame::write_work(out, work))
            })
            .map_err(|e| match e {
                StepError::Full(_) => Held::Later,
                _ => Held::Failed(Errno::EIO),
            })?;
        Ok((ENGINE, seq))
    }

    fn takes_work(&self) -> bool {
        self.alive() && !self.ending.load(Ordering::Acquire)
    }

    /// Why not, for a job: it may be only for now.
    fn takes_jobs(&self) -> Result<(), Held> {
        if self.takes_work() {
            Ok(())
        } else if self.comes_back() {
            Err(Held::Later)
        } else {
            Err(Held::Failed(Errno::ENODEV))
        }
    }

    /// The GPU is on the bus, and its engines run.
    fn alive(&self) -> bool {
        self.health.get() == Condition::Works
    }

    /// It is being reset.
    fn comes_back(&self) -> bool {
        matches!(
            self.health.get(),
            Condition::Resetting | Condition::Rebuilding
        )
    }

    fn registers(&self) -> Writing<'_> {
        Writing(self.shared.gpu())
    }

    /// Lets go of the pages no client has any more and no job writes to.
    /// They are answered, to be dropped with no lock held.
    fn sweep(&self, words: &mut [Option<Word>], up: &Up) -> Vec<Word> {
        let mut gone = Vec::new();
        for (slot, word) in (0..).zip(words) {
            let Some(w) = word else {
                continue;
            };
            let done = w.after.is_some_and(|after| {
                Queue::ALL
                    .into_iter()
                    .zip(after)
                    .all(|(q, n)| passed(n, Up::finished(&*self.shared, q)))
            });
            if done {
                self.shared.with(&|_| {}, |m| up.place(m, slot, None));
                gone.extend(word.take());
            } else if w.after.is_none() && Arc::strong_count(&w.gem) == 1 {
                w.after = Some(Queue::ALL.map(|q| up.last(q)));
            }
        }
        gone
    }
}

impl Chip for SiRender {
    type Space = ClientSpace;
    type Place = Place;
    const SPACES: usize = 15;
    const VA_END: u64 = device::END;
    /// The reference's limit: a wrong guess costs every client its contexts.
    const HANG_NS: u64 = 10_000_000_000;
    const DISCRETE: bool = true;

    fn shows(&self) -> bool {
        self.shows
    }

    fn log(&self, args: core::fmt::Arguments<'_>) {
        bus::manager().log(format_args!("{}: {args}", self.name));
    }

    fn enter(&self) -> Option<impl Sized + '_> {
        self.gate.enter()
    }

    /// A reset that is under way is waited for: it takes some two seconds.
    fn ready(&self, s: &Sleepable) -> Result<(), Errno> {
        while self.comes_back() {
            bus::manager().sleep_ms(s, 1);
        }
        if self.takes_work() {
            Ok(())
        } else {
            Err(Errno::ENODEV)
        }
    }

    fn offers(&self, engine: Engine) -> bool {
        queue(engine).is_some()
    }

    fn compute_queues(&self) -> usize {
        2
    }

    fn last(&self, engine: Engine) -> u32 {
        let up = self.up.lock();
        match (&*up, queue(engine)) {
            (Some(up), Some(queue)) => up.last(queue),
            _ => 0,
        }
    }

    fn finished(&self, engine: Engine) -> Option<u32> {
        let queue = queue(engine)?;
        self.alive().then(|| Up::finished(&*self.shared, queue))
    }

    /// The GPU is taken off the bus, and its reset begins. Jobs count as
    /// finished meanwhile, and the rings go on from their numbers.
    fn reset(&self, engine: Engine) -> (bool, u32) {
        let last = self.last(engine);
        if !self.off_the_bus(Condition::Resetting) {
            return (false, last);
        }
        let engines = self.engines.upgrade().ok_or(Errno::ENXIO);
        if let Err(e) = engines.and_then(|engines| engines.recover()) {
            self.end_reset(None);
            self.log(format_args!(
                "render: a ring hung; the GPU is off the bus, and is not reset: {e:?}"
            ));
        }
        (false, last)
    }

    /// Begun by [`SiRender::reset`], if it can be.
    fn reset_chip(&self) -> Result<(), Errno> {
        self.comes_back().then_some(()).ok_or(Errno::ENODEV)
    }

    fn window(&self) -> Option<impl Sized + '_> {
        self.window.enter()
    }

    fn aperture(&self) -> Result<Arc<Aperture>, Errno> {
        Ok(Arc::clone(self.shared.gpu()))
    }

    fn space(&self, slot: usize) -> Result<ClientSpace, Errno> {
        let vram = {
            let up = self.up.lock();
            up.as_ref().ok_or(Errno::ENODEV)?.map().vram
        };
        let tables = PoolTables {
            gpu: Arc::clone(self.shared.gpu()),
            health: Arc::clone(&self.health),
            vram,
            pool: Arc::clone(&self.tables),
            blocks: BTreeMap::new(),
        };
        Ok(ClientSpace {
            context: u32::try_from(slot).map_err(|_| Errno::EMFILE)? + 1,
            space: Space::new(tables).map_err(mapping_error)?,
        })
    }

    fn place(&self, client: &ClientSpace) -> Place {
        Place {
            context: client.context,
            directory: client.space.directory(),
        }
    }

    fn map(&self, client: &mut ClientSpace, range: &Range<'_>) -> Result<u64, Errno> {
        let window = if range.gem.is_device() {
            Some(self.shared.gpu().vram_phys().ok_or(Errno::ENXIO)?)
        } else {
            None
        };
        let uncached = range.gem.placement().cache == CacheMode::WriteCombine;
        let frame = |n: u32| {
            let at = range.frames.get(n as usize).map_or(0, |f| f.0 * PAGE);
            match window {
                Some(window) => Memory::Video(at - window),
                None if uncached => Memory::Uncached(at),
                None => Memory::System(at),
            }
        };
        let access = Access {
            read: range.flags & READABLE != 0,
            write: range.flags & WRITEABLE != 0,
        };
        let bytes = range.frames.len() as u64 * PAGE;
        client
            .space
            .map_pages(range.va, bytes, access, frame)
            .map_err(mapping_error)
    }

    fn unmap(&self, client: &mut ClientSpace, va: u64, pages: u64) {
        let _ = client.space.unmap(va, pages * PAGE);
    }

    /// The rings write the word outside the client's commands, and so by the
    /// driver's own addresses, as the reference does.
    fn tell(
        &self,
        _: &mut ClientSpace,
        gem: &Arc<Gem>,
        frame: vm::Pfn,
        _: Option<u64>,
    ) -> Result<(u64, Option<u64>), Errno> {
        let mut words = self.words.lock();
        if let Some(word) = words.iter().flatten().find(|w| Arc::ptr_eq(&w.gem, gem)) {
            return Ok((word.address, None));
        }
        let up = self.up.lock();
        self.takes_jobs().map_err(|held| match held {
            Held::Failed(e) => e,
            Held::Later | Held::Full => Errno::EAGAIN,
        })?;
        let up = up.as_ref().ok_or(Errno::ENODEV)?;
        let gone = self.sweep(&mut words, up);
        let free = words.iter().position(Option::is_none);
        let slot = free.unwrap_or_else(|| {
            words.push(None);
            words.len() - 1
        });
        let number = u32::try_from(slot).map_err(|_| Errno::ENOMEM)?;
        let address = (number < WORD_SLOTS)
            .then(|| {
                self.shared
                    .with(&|_| {}, |m| up.place(m, number, Some(frame.0 * PAGE)))
            })
            .flatten();
        let Some(address) = address else {
            // Past the last slot.
            words.truncate(slot);
            return Err(Errno::ENOMEM);
        };
        words[slot] = Some(Word {
            gem: Arc::clone(gem),
            bus: frame.0 * PAGE,
            address,
            after: None,
        });
        self.gone.lock().extend(gone);
        Ok((address, None))
    }

    fn submit(&self, job: &Job<'_, Place>) -> Result<Submitted, Held> {
        let queue = queue(job.engine).ok_or(Held::Failed(Errno::ENODEV))?;
        let mut commands = Vec::with_capacity(job.commands.len());
        for c in job.commands {
            let c = Commands {
                address: c.va_start,
                bytes: c.ib_bytes,
                constant: c.flags & CONSTANT != 0,
            };
            if c.check(queue).is_err() {
                return Err(Held::Failed(Errno::EINVAL));
            }
            commands.push(c);
        }
        let gone = core::mem::take(&mut *self.gone.lock());
        drop(gone);
        let Place { context, directory } = job.place;
        let last_context = &self.contexts[queue.index()];
        let mut up = self.up.lock();
        self.takes_jobs()?;
        let up = up.as_mut().ok_or(Held::Failed(Errno::ENODEV))?;
        let change = self.switches.needed(job.engine, context, job.epoch);
        let last = up.last(queue);
        let framed = frame::Job {
            context,
            directory: change.then_some(directory),
            // Relaxed: written with the lock held.
            switched: last_context.load(Ordering::Relaxed) != job.context,
            read_again: job
                .commands
                .first()
                .is_some_and(|c| c.flags & READ_AGAIN != 0),
            last: (up.fence_address(queue), last),
            tell: job
                .tell
                .map(|at| (at, handle(job.engine, last.wrapping_add(1)))),
        };
        if change {
            // The page tables, before the ring has them looked at again.
            memory_hub::flush_host_writes(&self.registers());
        }
        let seq = self
            .shared
            .with(&|_| {}, |m| {
                up.submit(m, queue, |out| {
                    frame::write(out, queue, &framed, &commands);
                })
            })
            .map_err(|e| match e {
                // There is room when the jobs before it have run.
                StepError::Full(_) => Held::Later,
                _ => Held::Failed(Errno::EIO),
            })?;
        if change {
            self.switches.made(job.engine, context, job.epoch);
        }
        // Relaxed: read with the lock held.
        last_context.store(job.context, Ordering::Relaxed);
        Ok(Submitted {
            seq,
            switched: change,
        })
    }

    fn video_work(&self, work: VideoWork) -> Result<(Engine, u32), Held> {
        self.own_work(|_, map| {
            // The whole range is there: [`Pools`].
            Some(match work {
                VideoWork::Clear { to, bytes } => frame::Work::Clear {
                    to: map.vram + to,
                    bytes,
                },
                VideoWork::Copy { from, to, bytes } => frame::Work::Copy {
                    from: map.vram + from,
                    to: map.vram + to,
                    bytes,
                },
            })
        })
    }

    const COPY_PAGES: usize = COPY_SLOTS as usize;

    fn copy_out(&self, from: u64, to: &[vm::Pfn]) -> Result<(Engine, u32), Held> {
        let pages: Vec<_> = to.iter().map(|f| Some(f.0 * PAGE)).collect();
        self.own_work(|up, map| {
            Some(frame::Work::Copy {
                from: map.vram + from,
                to: self
                    .shared
                    .with(&|_| {}, |m| up.place_run(m, WORD_SLOTS, &pages))?,
                bytes: pages.len() as u64 * PAGE,
            })
        })
    }

    fn end_copy(&self) {
        let up = self.up.lock();
        if let Some(up) = up.as_ref().filter(|_| self.alive()) {
            let none = [None; COPY_SLOTS as usize];
            self.shared
                .with(&|_| {}, |m| up.place_run(m, WORD_SLOTS, &none));
        }
    }

    fn device(&self, vram: u64, visible: u64, gtt: u64) -> Device {
        let up = self.up.lock();
        match &*up {
            Some(up) => device::tahiti(up.config(), &self.found, vram, visible, gtt),
            // The engines are being turned off.
            None => Device::raphael(0, 0).graphics_only(),
        }
    }

    fn timestamp(&self) -> u64 {
        // The counter itself is behind the run list controller.
        let khz = u128::from(self.found.counter);
        u64::try_from(u128::from(sched::now_ns()) * khz / 1_000_000).unwrap_or(0)
    }

    fn read_register(&self, index: u32) -> Option<u32> {
        let at = usize::try_from(index).ok()? * 4;
        self.alive().then(|| self.registers().read32(at))
    }
}

/// The card: a render node and no display.
pub(crate) struct RenderCard(pub(crate) Arc<Render<SiRender>>);

impl DrmDriver for RenderCard {
    fn info(&self) -> DriverInfo {
        amd_kms::RENDER_DRIVER
    }

    fn render(&self) -> bool {
        true
    }

    fn ioctl_cx(&self, cx: &IoctlCx<'_>, nr: u8, arg: &mut [u8]) -> Result<usize, Errno> {
        self.0.ioctl(cx, nr, arg)
    }

    fn move_to_share(&self, cx: &IoctlCx<'_>, gem: &Arc<Gem>) -> Result<Arc<Gem>, Errno> {
        self.0.move_to_share(cx, gem)
    }

    fn file_closed(&self, file: u64) {
        self.0.file_closed(file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::amd::vram::Reach;

    #[test]
    fn page_tables_are_left_alone_while_the_gpu_is_reset() {
        let health = Health::default();
        let all = [
            (Condition::Works, true),
            (Condition::Resetting, false),
            (Condition::Rebuilding, true),
            (Condition::Lost, false),
        ];
        assert_eq!(health.get(), all[0].0);
        for (condition, writes) in all {
            health.set(condition);
            assert_eq!((health.get(), health.takes_tables()), (condition, writes));
        }
    }

    #[test]
    fn every_ring_has_an_engine_of_its_own() {
        let mut queues: Vec<_> = Engine::all().filter_map(queue).map(Queue::index).collect();
        queues.sort_unstable();
        assert_eq!(queues, [0, 1, 2, 3, 4]);
    }

    #[test]
    fn a_job_is_done_when_its_number_is_reached_round_the_end_too() {
        assert!(passed(5, 5) && passed(5, 6) && passed(u32::MAX, 1));
        assert!(!passed(6, 5) && !passed(1, u32::MAX));
    }

    #[test]
    fn a_later_node_does_not_give_away_a_kept_buffer() {
        const PAST: Bytes<u64> = 256 << 20..6 << 30;
        let pools = Pools::new(false, PAST);
        for (reach, place) in [(Reach::Needed, BUFFERS), (Reach::Never, PAST)] {
            let kept = pools.buffers.take(PAGE, PAGE, reach).unwrap();
            // What a later start of the node is given: the same pools.
            let later = pools.buffers.clone().take(PAGE, PAGE, reach).unwrap();
            assert_ne!(kept.offset(), later.offset());
            assert!(place.contains(&kept.offset()) && place.contains(&later.offset()));
        }
    }

    #[test]
    fn the_parts_of_video_memory_are_apart() {
        assert_eq!(BUFFERS.end, TABLES.start);
        assert_eq!(TABLES.end, super::super::engines::VIDEO_AT);
        // Room for every client's directory, and 4 GiB of tables beside.
        let directories = SiRender::SPACES as u64 * amdgpu::si::page_table::DIRECTORY_BYTES;
        let tables = 1024 * amdgpu::si::page_table::TABLE_BYTES;
        assert!(directories + tables <= TABLES.end - TABLES.start);
    }
}
