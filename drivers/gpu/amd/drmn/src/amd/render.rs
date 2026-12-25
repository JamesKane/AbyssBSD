// SPDX-License-Identifier: BSD-2-Clause
//! The `amdgpu` render interface (stages R4.5 to R4.7 of docs/graphics/radeon.md
//! , specification 09): what `libdrm_amdgpu` and Mesa's `radeonsi` ask of
//! the kernel. Each open file has its own GPU address space; command
//! submission puts a job on one of the engines' rings, and a fence word says
//! how far the ring got.
//!
//! This is what does not depend on the chip: files, contexts, buffers,
//! mappings, waits and fences. What does is behind [`Chip`]: RDNA2's is
//! [`super::rdna2::jobs`], Southern Islands' [`super::si::render`].

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;

use abi::errno::Errno;
use amd_kms::Render as RenderApi;
use amdgpu::info::{self, Device, Live};
use amdgpu::uapi::{self, InfoRequest, cmd};
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use drm::IoctlCx;
use sync::{PreemptLock, SpinLock};
use vgapci::Aperture;

use super::vram::{Reach, VideoMemory, VramBlock};

/// The largest buffer: 1 GiB.
const MAX_BO: u64 = 1 << 30;
/// The system memory the GPU may map, as the device reports it (the
/// reference's figure for this machine is about 47 GiB; this is a floor).
const GTT_BYTES: u64 = 16 << 30;
/// The kernel's own VA reservation at the bottom of every space.
const VA_MIN: u64 = 0x10000;
pub(crate) const VA_MAX: u64 = 1 << 48;
/// The engines a job runs on, each with its own ring and sequence numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Engine {
    Gfx,
    /// DMA engine `n`.
    Dma(u8),
    /// Kernel compute queue `n` (0 to 7: the hardware queues). A submission
    /// names one of four slots; each context's slot is bound to one of the
    /// two queues behind it (slot `s`: queue `s` or `s + 4`).
    Compute(u8),
}

/// How many DMA engines a chip may have.
const DMA_ENGINES: u8 = 2;
/// How many engines have state of their own (graphics, DMA, the compute
/// queues).
pub(crate) const ENGINES: usize = 1 + DMA_ENGINES as usize + COMPUTE_QUEUES;

/// How many compute slots are offered (09 section 3.2: the limit is four).
const COMPUTE_RINGS: u32 = 4;
/// The hardware queues behind them.
pub(crate) const COMPUTE_QUEUES: usize = 8;

/// The queues clients are given: the first on each pipe (queue `n` is on pipe
/// `n mod 4`). Queues 4 to 7 are each the second on a pipe, and a job there
/// does not finish when the pipe's first queue is busy too: on the X870E two
/// clients, on queues 0 and 4, had a job on queue 4 miss the two-second limit
/// within seconds, its ring read to the end and its fence never written.
/// Under a compositor the resets went on until every submission was refused.
/// The cause is not known: giving the queues their time slice and giving
/// queue 0 no priority each left it as it was. Until it is, clients share the
/// first queues.
const CLIENT_QUEUES: usize = 4;

/// The queue a context's slot is bound to when it first submits: of the two
/// behind the slot (`slot` and `slot + 4`, when clients are given both) the
/// one with fewer contexts bound, the first on a tie. A context keeps its
/// queue, so its fences stay in the order of one ring. `queues` is how many
/// answered their start-up test.
fn choose_queue(slot: u8, bound: &[u32; COMPUTE_QUEUES], queues: usize) -> u8 {
    let queues = queues.min(CLIENT_QUEUES);
    let (a, b) = (slot, slot + 4);
    if usize::from(b) < queues && bound[usize::from(b)] < bound[usize::from(a)] {
        b
    } else {
        a
    }
}

/// The job a client names by the engine it submitted it to and the handle it
/// got: `None` for handle 0, which is no job. A compute handle says its queue
/// itself.
fn job_of(ip: u32, ring: u32, handle: u64) -> Result<Option<(Engine, u32)>, Errno> {
    let mut engine = Engine::new(ip, ring).ok_or(Errno::EINVAL)?;
    let seq = u32::try_from(handle & 0xffff_ffff).map_err(|_| Errno::EINVAL)?;
    if let Engine::Compute(_) = engine {
        let q = u8::try_from(handle >> 32).map_err(|_| Errno::EINVAL)?;
        if usize::from(q) >= COMPUTE_QUEUES {
            return Err(Errno::EINVAL);
        }
        engine = Engine::Compute(q);
    }
    Ok((handle != 0).then_some((engine, seq)))
}

/// A compute job's handle: the queue in the high half, the job's number on
/// that queue in the low half. A context's jobs are all on one queue, so
/// the handles a client compares (its fence word) only grow.
pub(crate) fn compute_handle(queue: u8, seq: u32) -> u64 {
    (u64::from(queue) << 32) | u64::from(seq)
}

/// The handle a client gets for job `seq` of `engine`.
pub(crate) fn handle(engine: Engine, seq: u32) -> u64 {
    match engine {
        Engine::Compute(queue) => compute_handle(queue, seq),
        Engine::Gfx | Engine::Dma(_) => u64::from(seq),
    }
}

impl Engine {
    /// The engine an indirect buffer or a wait names: the hardware IP type
    /// and ring. The chip may not have it.
    fn new(ip: u32, ring: u32) -> Option<Self> {
        let ring = u8::try_from(ring).ok()?;
        match ip {
            uapi::ip::GFX if ring == 0 => Some(Self::Gfx),
            uapi::ip::DMA if ring < DMA_ENGINES => Some(Self::Dma(ring)),
            uapi::ip::COMPUTE if u32::from(ring) < COMPUTE_RINGS => Some(Self::Compute(ring)),
            _ => None,
        }
    }

    /// Every engine a chip may have.
    pub(crate) fn all() -> impl Iterator<Item = Self> {
        core::iter::once(Self::Gfx)
            .chain((0..DMA_ENGINES).map(Self::Dma))
            .chain((0..=u8::MAX).take(COMPUTE_QUEUES).map(Self::Compute))
    }

    /// The engine's place in the tables of per-engine state: graphics, the
    /// first DMA engine, the compute queues, the other DMA engine.
    pub(crate) fn index(self) -> usize {
        match self {
            Self::Gfx => 0,
            Self::Dma(0) => 1,
            Self::Compute(q) => 2 + usize::from(q),
            Self::Dma(n) => 1 + COMPUTE_QUEUES + usize::from(n),
        }
    }
}

/// A job as [`Chip::submit`] is given it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Job<'a, P> {
    pub(crate) engine: Engine,
    /// The client's context that made it.
    pub(crate) context: u32,
    pub(crate) place: P,
    /// How often translations had changed (in any address space) when it was
    /// made: what an engine did for an earlier count, it does again.
    pub(crate) epoch: u64,
    /// The client's commands; their addresses are [`canonical`].
    pub(crate) commands: &'a [uapi::IbChunk],
    /// Where the client wants its handle when it is done: what
    /// [`Chip::tell`] answered.
    pub(crate) tell: Option<u64>,
}

/// A job put on its ring.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Submitted {
    pub(crate) seq: u32,
    /// Whether it had to switch address space.
    pub(crate) switched: bool,
}

/// Why a job was not put on its ring.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Held {
    /// What it needs is in use by jobs that are about to finish.
    Later,
    /// The ring stayed full: it may have hung.
    Full,
    Failed(Errno),
}

/// Which address space each engine had last, and when: a job whose address
/// space is the one the engine already has, with no translation changed
/// since, needs no switch and no flush of the translation caches (which cost
/// every job its translations, and the next its walks).
#[derive(Debug)]
pub(crate) struct Switches(SpinLock<[Option<(u32, u64)>; ENGINES]>);

impl Default for Switches {
    fn default() -> Self {
        Self(SpinLock::new([None; ENGINES]))
    }
}

impl Switches {
    /// Whether a job in address space `vmid` on `engine` must switch to it
    /// and flush the translation caches first.
    pub(crate) fn needed(&self, engine: Engine, vmid: u32, epoch: u64) -> bool {
        self.0.lock()[engine.index()] != Some((vmid, epoch))
    }

    /// The job that switches was put on the ring.
    pub(crate) fn made(&self, engine: Engine, vmid: u32, epoch: u64) {
        self.0.lock()[engine.index()] = Some((vmid, epoch));
    }

    /// The engines were reset, and are in no address space.
    pub(crate) fn clear(&self) {
        *self.0.lock() = [None; ENGINES];
    }
}

/// Work of the driver's own on video memory, by offsets in it: whole pages.
#[derive(Clone, Copy, Debug)]
pub(crate) enum VideoWork {
    Clear { to: u64, bytes: u64 },
    Copy { from: u64, to: u64, bytes: u64 },
}

/// What a client asks to have mapped.
pub(crate) struct Range<'a> {
    pub(crate) va: u64,
    pub(crate) gem: &'a Arc<drm::gem::Gem>,
    /// The buffer's pages that go there.
    pub(crate) frames: &'a [vm::Pfn],
    /// `AMDGPU_VM_PAGE_*`.
    pub(crate) flags: u32,
}

/// A GPU, as the render interface uses it.
pub(crate) trait Chip: Send + Sync + Sized + 'static {
    /// A client's address space.
    type Space: Send;
    /// What a job needs of it.
    type Place: Copy;
    /// How many there can be at a time.
    const SPACES: usize;
    /// Past the last address of one.
    const VA_END: u64;
    /// How long a job may go without the engine finishing anything before
    /// the ring is reset.
    const HANG_NS: u64;
    /// Whether its video memory is a card's own: it is given to every buffer
    /// it is asked for, one that is shared leaves it, and the processor is
    /// who reads that one. If not, the engines and the display read system
    /// memory as well, and a buffer that may be shared starts there.
    fn is_discrete(&self) -> bool;
    /// Whether this one also has the display, which shows buffers where they
    /// are: a shared one then stays in video memory, for this card alone.
    fn shows(&self) -> bool {
        false
    }

    fn log(&self, args: core::fmt::Arguments<'_>);
    /// Work on the hardware, which the driver's stop waits for; `None` once
    /// it has stopped.
    fn enter(&self) -> Option<impl Sized + '_>;
    /// Starts the engines if they are not.
    ///
    /// # Errors
    ///
    /// `ENXIO` if they cannot be.
    fn ready(&self, s: &sched::Sleepable) -> Result<(), Errno>;
    /// Whether it has `engine`, started.
    fn offers(&self, engine: Engine) -> bool;
    /// How many compute queues it has.
    fn compute_queues(&self) -> usize;
    /// The last job's number on `engine`.
    fn last(&self, engine: Engine) -> u32;
    /// The last job `engine` has finished; `None` if it is not there, and so
    /// runs nothing.
    fn finished(&self, engine: Engine) -> Option<u32>;
    /// Resets `engine`'s ring, which hangs, and completes its jobs. Whether
    /// it came back, and the last job that it completed.
    fn reset(&self, engine: Engine) -> (bool, u32);
    /// Starts the reset of the whole chip, after a ring did not come back.
    ///
    /// # Errors
    ///
    /// If it cannot be started.
    fn reset_chip(&self) -> Result<(), Errno>;

    /// Goes in to write to video memory with the processor; `None` while the
    /// GPU is being reset, which waits for whoever is inside.
    fn window(&self) -> Option<impl Sized + '_> {
        Some(())
    }

    /// The aperture, for its window on video memory.
    ///
    /// # Errors
    ///
    /// `ENXIO` once the function is gone.
    fn aperture(&self) -> Result<Arc<Aperture>, Errno>;

    /// A client's empty address space, the `slot`th.
    ///
    /// # Errors
    ///
    /// `ENOMEM`.
    fn space(&self, slot: usize) -> Result<Self::Space, Errno>;
    fn place(&self, space: &Self::Space) -> Self::Place;
    /// Maps a range; the answer is how many pages were mapped as parts of
    /// larger runs.
    ///
    /// # Errors
    ///
    /// `EBUSY` if something is mapped there, `ENOMEM`, `EINVAL`.
    fn map(&self, space: &mut Self::Space, range: &Range<'_>) -> Result<u64, Errno>;
    fn unmap(&self, space: &mut Self::Space, va: u64, pages: u64);
    /// Where a job writes the client's fence word: the start of the page
    /// `gem`, which the client may have mapped itself, at `known`. The second
    /// is the address in the client's space it was mapped at, if it was now.
    ///
    /// # Errors
    ///
    /// `ENOMEM`.
    fn tell(
        &self,
        space: &mut Self::Space,
        gem: &Arc<drm::gem::Gem>,
        frame: vm::Pfn,
        known: Option<u64>,
    ) -> Result<(u64, Option<u64>), Errno>;

    /// Puts a job on its ring.
    ///
    /// # Errors
    ///
    /// [`Held`]: nothing was put there.
    fn submit(&self, job: &Job<'_, Self::Place>) -> Result<Submitted, Held>;

    /// Puts `work` on a DMA engine: which, and the job's number. Only a chip
    /// with memory past the processor's window is asked to.
    ///
    /// # Errors
    ///
    /// [`Held`]: nothing was put there.
    fn video_work(&self, _: VideoWork) -> Result<(Engine, u32), Held> {
        Err(Held::Failed(Errno::EOPNOTSUPP))
    }

    /// How many pages [`Chip::copy_out`] takes at a time; none, and the
    /// processor copies.
    fn copy_pages(&self) -> usize {
        0
    }

    /// Has a DMA engine copy video memory from offset `from` on to pages of
    /// system memory, which are the driver's to reach until
    /// [`Chip::end_copy`]: which engine, and the job's number. One caller at
    /// a time, who has waited for the last.
    ///
    /// # Errors
    ///
    /// [`Held`]: nothing was put there.
    fn copy_out(&self, _from: u64, _to: &[vm::Pfn]) -> Result<(Engine, u32), Held> {
        Err(Held::Failed(Errno::EOPNOTSUPP))
    }

    fn end_copy(&self) {}

    /// What clients are told of the GPU, with `vram` bytes for them of its
    /// own memory, `visible` of those in the processor's window, and `gtt` of
    /// the system's.
    fn device(&self, vram: u64, visible: u64, gtt: u64) -> Device;
    /// The GPU's counter.
    fn timestamp(&self) -> u64;
    /// A register clients may read ([`info::Registers::live`]).
    fn read_register(&self, index: u32) -> Option<u32>;
}

/// Whether a driver request number is one of the user-mode queue requests.
fn is_user_queue(nr: u8) -> bool {
    matches!(nr, cmd::USERQ | cmd::USERQ_SIGNAL | cmd::USERQ_WAIT)
}

/// The 48-bit address a client's address means: the translation uses the
/// low 48 bits, and the top 16 must repeat bit 47 (the high half of the space
/// is written with them set).
pub(crate) fn canonical(va: u64) -> Option<u64> {
    match va >> 47 {
        0 | 0x1_ffff => Some(va & (VA_MAX - 1)),
        _ => None,
    }
}

/// The contexts of the jobs on one engine that had not finished when it was
/// last given one: which is to blame when it hangs. The jobs behind the one
/// that hangs are not.
#[derive(Debug, Default)]
struct Ledger {
    jobs: Vec<(u32, u32)>,
    /// The jobs that the last reset cut short: those after the first number,
    /// up to the second.
    cut: Option<(u32, u32)>,
}

impl Ledger {
    /// Job `seq` is `context`'s (0: the driver's own); `finished` is the last
    /// that has, if that is known. Whether a reset cut the job short before it
    /// was noted here.
    fn add(&mut self, seq: u32, context: u32, finished: Option<u32>) -> bool {
        if let Some(finished) = finished {
            self.jobs
                .retain(|(n, _)| finished.wrapping_sub(*n) >= 1 << 31);
        }
        self.jobs.push((seq, context));
        self.is_cut(seq)
    }

    fn is_cut(&self, seq: u32) -> bool {
        self.cut.is_some_and(|(finished, last)| {
            let after = seq.wrapping_sub(finished);
            after != 0 && after <= last.wrapping_sub(finished)
        })
    }

    /// A reset ended the jobs after `finished`, up to `last`: the clients'
    /// contexts they were of.
    fn cut(&mut self, finished: u32, last: u32) -> Vec<u32> {
        self.cut = Some((finished, last));
        self.jobs
            .iter()
            .filter(|(n, context)| *context != 0 && self.is_cut(*n))
            .map(|(_, context)| *context)
            .collect()
    }

    /// Whose the first job after `finished` is, if a client's.
    fn running(&self, finished: u32) -> Option<u32> {
        self.jobs
            .iter()
            .filter(|(n, _)| finished.wrapping_sub(*n) >= 1 << 31)
            .min_by_key(|(n, _)| n.wrapping_sub(finished))
            .map(|(_, context)| *context)
            .filter(|context| *context != 0)
    }
}

/// How many resets, and how many losses of video memory with one, there had
/// been when a context was made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Past {
    resets: u32,
    losses: u32,
}

impl Past {
    /// Whether a context of then may submit now: not once a reset ended a job
    /// of its (`ended`), whether or not that was what hung, nor once what it
    /// had in video memory is lost (`amdgpu_cs_parser_init`,
    /// `amdgpu_ctx_get_entity` and `amdgpu_job_run`). Its client makes a new
    /// one.
    fn may_submit(self, now: Self, ended: bool) -> Result<(), Errno> {
        if ended || self.losses != now.losses {
            return Err(Errno::ECANCELED);
        }
        Ok(())
    }

    /// What the context is told, in `STATE_*`.
    fn told(self, now: Self, guilty: bool) -> u64 {
        let flag = |on: bool, flag: u64| if on { flag } else { 0 };
        flag(self.resets != now.resets, uapi::ctx_op::STATE_RESET)
            | flag(self.losses != now.losses, uapi::ctx_op::STATE_VRAM_LOST)
            | flag(guilty, uapi::ctx_op::STATE_GUILTY)
    }
}

/// A buffer mapped into a file's address space.
struct Mapping {
    va: u64,
    pages: u64,
    gem: Arc<drm::gem::Gem>,
    /// The first page of the buffer that it maps, and `AMDGPU_VM_PAGE_*`.
    first: usize,
    flags: u32,
}

/// A mapping its client removed while jobs of its address space could still
/// be using it. The buffer and its translations stay until they are done:
/// clients free what the engines are still reading, and count on the driver
/// to wait.
struct Retired {
    mapping: Mapping,
    /// The last job of the address space on each engine when it was removed.
    after: [u32; ENGINES],
}

/// The video memory a buffer is in, if it is in the pool.
pub(crate) fn block_of(gem: &drm::gem::Gem) -> Option<&VramBlock> {
    gem.tag().and_then(|t| (**t).downcast_ref())
}

/// Copies video memory from `at` on to a buffer of system memory, by the
/// processor: slowly, for each word is read across the bus.
fn copy_out_of_video(gpu: &Aperture, at: u64, to: &drm::gem::Gem) -> Result<(), Errno> {
    let mut page = [0u8; 4096];
    for (n, at) in (0..to.pages()).zip((at..).step_by(4096)) {
        let first = usize::try_from(at).map_err(|_| Errno::EINVAL)?;
        for (at, word) in (first..).step_by(4).zip(page.as_chunks_mut::<4>().0) {
            *word = gpu.vram_read32(at).ok_or(Errno::EIO)?.to_le_bytes();
        }
        to.with_page(n, &mut |p| p.write(&page))?;
    }
    Ok(())
}

/// Whether every engine that ran a job of `after` (0: none) has finished it,
/// `finished` being the last job each has finished.
fn all_passed(after: &[u32; ENGINES], finished: &[u32; ENGINES]) -> bool {
    after
        .iter()
        .zip(finished)
        .all(|(a, f)| *a == 0 || f.wrapping_sub(*a) < 0x8000_0000)
}

/// What one open file has.
struct FileState<C: Chip> {
    /// The thread that used it first, for the log.
    client: (sched::Tid, String),
    /// The last job on each engine (0: none).
    last: [u32; ENGINES],
    /// Mappings removed but perhaps still in use.
    retired: Vec<Retired>,
    /// Which pool (and VMID `slot + 1`).
    slot: usize,
    space: C::Space,
    maps: Vec<Mapping>,
    /// The contexts, with what had happened when each was made.
    contexts: BTreeMap<u32, Past>,
    /// The compute queue each (context, slot) is bound to.
    queues: BTreeMap<(u32, u8), u8>,
    /// The buffer lists: an id and the buffer handles in it.
    lists: BTreeMap<u32, Vec<u32>>,
    /// Jobs on their way to a ring, not in `last` yet.
    submitting: u32,
    /// A buffer is being moved: new jobs wait.
    moving: bool,
}

/// Holds a file's new jobs back while it lives.
struct Still<'a, C: Chip> {
    render: &'a Render<C>,
    file: u64,
}

impl<C: Chip> Drop for Still<'_, C> {
    fn drop(&mut self) {
        if let Some(fs) = self.render.state.lock().files.get_mut(&self.file) {
            fs.moving = false;
        }
    }
}

/// A job of a file's is on its way to a ring.
struct Submitting<'a, C: Chip> {
    render: &'a Render<C>,
    file: u64,
}

impl<C: Chip> Drop for Submitting<'_, C> {
    fn drop(&mut self) {
        if let Some(fs) = self.render.state.lock().files.get_mut(&self.file) {
            fs.submitting -= 1;
        }
    }
}

/// Numbers the interface hands out and counts.
struct Counters {
    /// The next context or list id.
    next_id: u32,
    /// Bytes of buffers made and not freed.
    bytes: u64,
    /// How many contexts are bound to each compute queue.
    bound: [u32; COMPUTE_QUEUES],
}

struct State<C: Chip> {
    files: BTreeMap<u64, FileState<C>>,
    /// The address spaces of closed files whose jobs may still run.
    closing: Vec<FileState<C>>,
    slots: Vec<bool>,
    count: Counters,
}

/// The render interface of one card.
pub(crate) struct Render<C: Chip> {
    chip: Weak<C>,
    state: PreemptLock<State<C>>,
    /// Where waiters for a job sleep; the fence interrupt wakes it.
    queue: Arc<sched::WaitQueue>,
    /// Counts the fence interrupts' wakes (the notifier thread sleeps until
    /// it moves).
    kick: Arc<AtomicU32>,
    /// Sync files waiting for a job to finish, and whether the thread that
    /// wakes them is running.
    fence_wakers: SpinLock<Vec<Arc<dyn vfs::event::Wake>>>,
    notifier_running: core::sync::atomic::AtomicBool,
    /// Submissions, how many named a buffer list, and how many carried the
    /// handles inline (`BO_HANDLES`).
    cs_count: AtomicU32,
    cs_with_list: AtomicU32,
    cs_with_handles: AtomicU32,
    /// Deadline hints from waiters, and the last one's time.
    deadline_hints: AtomicU32,
    latest_deadline: core::sync::atomic::AtomicU64,
    /// How many mappings and closed files wait for jobs to finish.
    retiring: AtomicU32,
    /// The engines (bit per [`Engine::index`]) that a waiting fence is on:
    /// the only ones the notifier looks for a hung ring on.
    waited_engines: AtomicU32,
    /// Itself, for the fences it hands out.
    me: Weak<Self>,
    /// For each engine, the number of the last job seen finished and when it
    /// was first seen so (the time a job has gone without progress).
    watch: SpinLock<[Option<(u32, u64)>; ENGINES]>,
    /// Whose the jobs on each engine are.
    ledgers: SpinLock<[Ledger; ENGINES]>,
    /// How many times a ring or the chip was reset, how many times video
    /// memory was lost with it, the contexts whose jobs hung, and those that
    /// had others which a reset of the chip cut short.
    resets: AtomicU32,
    losses: AtomicU32,
    guilty: SpinLock<Vec<u32>>,
    cut_short: SpinLock<Vec<u32>>,
    /// When an address space's translations last changed (a mapping made or
    /// removed, a file opened or closed), as a count (see [`Switches`]).
    vm_epoch: AtomicU64,
    /// Jobs named as dependencies on another engine, and those of them that
    /// had not finished yet.
    deps_seen: AtomicU32,
    deps_late: AtomicU32,
    /// Jobs that skipped the switch, and jobs that made it.
    vm_skipped: AtomicU64,
    vm_flushed: AtomicU64,
    /// Pages mapped for clients, and how many of them in fragments.
    pages_mapped: AtomicU64,
    pages_fragmented: AtomicU64,
    /// The pool of video memory for buffers, and how many were made there,
    /// how many asked for it, and how many of those could be shared.
    vram: VideoMemory,
    /// Someone copies by [`Chip::copy_out`].
    copying: AtomicBool,
    /// Buffers made past the window, and those that left it because the
    /// processor was to use them.
    far_made: AtomicU64,
    brought: AtomicU64,
    vram_made: AtomicU64,
    /// Buffers that left it to be shared.
    moved: AtomicU64,
    vram_asked: AtomicU64,
    vram_asked_shared: AtomicU64,
    /// What buffer requests asked: all, with the write-combined flag, local
    /// ones (the always-valid flag), and bytes of those.
    asks: AtomicU64,
    asks_wc: AtomicU64,
    asks_local: AtomicU64,
    asks_wc_bytes: AtomicU64,
}

impl<C: Chip> core::fmt::Debug for Render<C> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Render")
    }
}

impl<C: Chip> Render<C> {
    pub(crate) fn new(chip: Weak<C>, vram: VideoMemory) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            me: me.clone(),
            watch: SpinLock::new([None; ENGINES]),
            ledgers: SpinLock::new(core::array::from_fn(|_| Ledger::default())),
            resets: AtomicU32::new(0),
            losses: AtomicU32::new(0),
            guilty: SpinLock::new(Vec::new()),
            cut_short: SpinLock::new(Vec::new()),
            chip,
            queue: Arc::new(sched::WaitQueue::new()),
            kick: Arc::new(AtomicU32::new(0)),
            fence_wakers: SpinLock::new(Vec::new()),
            notifier_running: core::sync::atomic::AtomicBool::new(false),
            waited_engines: AtomicU32::new(0),
            retiring: AtomicU32::new(0),
            cs_count: AtomicU32::new(0),
            cs_with_list: AtomicU32::new(0),
            cs_with_handles: AtomicU32::new(0),
            deadline_hints: AtomicU32::new(0),
            latest_deadline: core::sync::atomic::AtomicU64::new(0),
            state: PreemptLock::new(State {
                files: BTreeMap::new(),
                closing: Vec::new(),
                slots: alloc::vec![false; C::SPACES],
                count: Counters {
                    next_id: 1,
                    bytes: 0,
                    bound: [0; COMPUTE_QUEUES],
                },
            }),
            vram,
            copying: AtomicBool::new(false),
            far_made: AtomicU64::new(0),
            brought: AtomicU64::new(0),
            vm_epoch: AtomicU64::new(1),
            deps_seen: AtomicU32::new(0),
            deps_late: AtomicU32::new(0),
            vm_skipped: AtomicU64::new(0),
            vm_flushed: AtomicU64::new(0),
            pages_mapped: AtomicU64::new(0),
            pages_fragmented: AtomicU64::new(0),
            vram_made: AtomicU64::new(0),
            moved: AtomicU64::new(0),
            vram_asked: AtomicU64::new(0),
            vram_asked_shared: AtomicU64::new(0),
            asks: AtomicU64::new(0),
            asks_wc: AtomicU64::new(0),
            asks_local: AtomicU64::new(0),
            asks_wc_bytes: AtomicU64::new(0),
        })
    }

    /// What the submissions looked like, for the `render` sysctl.
    pub(crate) fn summary(&self) -> alloc::string::String {
        alloc::format!(
            "{} submissions ({} switched address space, {} did not), {} with a buffer list, {} with inline buffer handles, {} ring resets, {} deadline hints; \
             {} dependencies on other engines ({} not yet finished); \
             {} pages mapped, {} in fragments; buffer requests: {} ({} write-combined, {} MiB of them; {} local); {} asked for video memory ({} that could be shared), {} made there, {} moved to be shared, {} KiB of {} KiB in use; \
             past the processor's window: {} made, {} left it for the processor, {} KiB of {} KiB in use",
            self.cs_count.load(Ordering::Relaxed),
            self.vm_flushed.load(Ordering::Relaxed),
            self.vm_skipped.load(Ordering::Relaxed),
            self.cs_with_list.load(Ordering::Relaxed),
            self.cs_with_handles.load(Ordering::Relaxed),
            self.resets.load(Ordering::Relaxed),
            self.deadline_hints.load(Ordering::Relaxed),
            self.deps_seen.load(Ordering::Relaxed),
            self.deps_late.load(Ordering::Relaxed),
            self.pages_mapped.load(Ordering::Relaxed),
            self.pages_fragmented.load(Ordering::Relaxed),
            self.asks.load(Ordering::Relaxed),
            self.asks_wc.load(Ordering::Relaxed),
            self.asks_wc_bytes.load(Ordering::Relaxed) >> 20,
            self.asks_local.load(Ordering::Relaxed),
            self.vram_asked.load(Ordering::Relaxed),
            self.vram_asked_shared.load(Ordering::Relaxed),
            self.vram_made.load(Ordering::Relaxed),
            self.moved.load(Ordering::Relaxed),
            self.vram.near.used() >> 10,
            self.vram.near.total() >> 10,
            self.far_made.load(Ordering::Relaxed),
            self.brought.load(Ordering::Relaxed),
            self.vram.far.used() >> 10,
            self.vram.far.total() >> 10,
        )
    }

    /// The counter the fence interrupt bumps.
    pub(crate) fn kick(&self) -> Arc<AtomicU32> {
        Arc::clone(&self.kick)
    }

    /// Takes `w` to be woken when a job may have finished (a sync file
    /// waits this way), and starts the thread that does it if it is not
    /// running. A job's fence interrupt wakes the thread at once; every 50
    /// ms it also wakes them anyway and looks for a hung ring, so a lost
    /// interrupt costs latency, not a wait for ever.
    fn add_waker(&self, w: &Arc<dyn vfs::event::Wake>, engine: Engine) {
        self.waited_engines
            .fetch_or(1 << engine.index(), Ordering::AcqRel);
        self.fence_wakers.lock().push(Arc::clone(w));
        self.start_notifier();
    }

    /// Starts the thread that acts when jobs finish, if it is not running.
    fn start_notifier(&self) {
        use core::sync::atomic::Ordering::{AcqRel, Acquire, Release};
        if self.notifier_running.swap(true, AcqRel) {
            return;
        }
        let me = self.me.clone();
        let queue = Arc::clone(&self.queue);
        let kick = Arc::clone(&self.kick);
        let spawned = sched::spawn("amd-fence", sched::Priority::KERNEL, move |s| {
            let mut seen = kick.load(Acquire);
            let mut idle = 0u32;
            loop {
                let _ = bus::manager().wait_timeout(
                    s,
                    &queue,
                    &mut || kick.load(Acquire) != seen,
                    50_000_000,
                );
                seen = kick.load(Acquire);
                let Some(r) = me.upgrade() else {
                    return;
                };
                let woken: Vec<_> = core::mem::take(&mut *r.fence_wakers.lock());
                if woken.is_empty() && r.retiring.load(Acquire) == 0 {
                    idle += 1;
                    if idle >= 20 {
                        // Idle for a second: stop, unless one came in as we
                        // decided to.
                        r.notifier_running.store(false, Release);
                        if (r.fence_wakers.lock().is_empty() && r.retiring.load(Acquire) == 0)
                            || r.notifier_running.swap(true, AcqRel)
                        {
                            return;
                        }
                        idle = 0;
                    }
                    continue;
                }
                idle = 0;
                if let Some(chip) = r.chip.upgrade()
                    && let Some(_pass) = chip.enter()
                {
                    // A job that never finishes is found here too, on the
                    // engines something waits for (an idle engine's last job
                    // is not a hang).
                    let mask = r.waited_engines.swap(0, AcqRel);
                    for e in Engine::all().filter(|e| mask & (1 << e.index()) != 0) {
                        r.hang_check(&chip, e);
                    }
                    r.reap(&chip);
                }
                for w in woken {
                    w.wake();
                }
            }
        });
        if spawned.is_err() {
            self.notifier_running.store(false, Release);
        }
    }

    /// The last job each engine has finished.
    fn finished(chip: &C) -> [u32; ENGINES] {
        let mut out = [0; ENGINES];
        for e in Engine::all() {
            // An engine that is not there runs nothing any more.
            out[e.index()] = chip.finished(e).unwrap_or_else(|| chip.last(e));
        }
        out
    }

    /// Has the notifier look after what was just put aside: it frees it when
    /// the jobs in `after` finish, and finds a ring that hangs.
    fn retire(&self, after: &[u32; ENGINES]) {
        let mask = after
            .iter()
            .enumerate()
            .filter(|(_, a)| **a != 0)
            .fold(0, |m, (i, _)| m | 1 << i);
        self.waited_engines.fetch_or(mask, Ordering::AcqRel);
        self.retiring.fetch_add(1, Ordering::AcqRel);
        self.start_notifier();
    }

    /// Removes the mappings and address spaces that were put aside and whose
    /// jobs have finished since.
    fn reap(&self, chip: &C) {
        if self.retiring.load(Ordering::Acquire) == 0 {
            return;
        }
        let finished = Self::finished(chip);
        // Dropped after the lock: the last reference frees a buffer's pages.
        let mut gone = Vec::new();
        let mut closed = Vec::new();
        {
            let mut st = self.state.lock();
            let State {
                files,
                closing,
                slots,
                ..
            } = &mut *st;
            for fs in files.values_mut() {
                let mut i = 0;
                while i < fs.retired.len() {
                    if all_passed(&fs.retired[i].after, &finished) {
                        let r = fs.retired.swap_remove(i);
                        if r.mapping.pages != 0 {
                            chip.unmap(&mut fs.space, r.mapping.va, r.mapping.pages);
                        }
                        self.vm_changed();
                        gone.push(r);
                    } else {
                        i += 1;
                    }
                }
            }
            let mut i = 0;
            while i < closing.len() {
                if all_passed(&closing[i].last, &finished) {
                    let fs = closing.swap_remove(i);
                    self.vm_changed();
                    slots[fs.slot] = false;
                    closed.push(fs);
                } else {
                    i += 1;
                }
            }
        }
        let n: usize = gone.len() + closed.iter().map(|fs| 1 + fs.retired.len()).sum::<usize>();
        // The engines' translations of what was removed go with the next
        // job's flush; a job of a freed address space can only come after
        // its number was given out again, which flushes too.
        self.retiring
            .fetch_sub(u32::try_from(n).unwrap_or(0), Ordering::AcqRel);
    }

    /// Waits until nothing put aside keeps `busy` true.
    fn wait_retired(
        &self,
        cx: &IoctlCx<'_>,
        chip: &C,
        busy: impl Fn(&State<C>) -> bool,
    ) -> Result<(), Errno> {
        loop {
            self.reap(chip);
            if !busy(&self.state.lock()) {
                return Ok(());
            }
            if sched::current().is_interrupted() {
                return Err(Errno::EINTR);
            }
            for e in Engine::all() {
                self.hang_check(chip, e);
            }
            bus::manager().sleep_ms(cx.sleepable(), 1);
        }
    }

    /// The queue the fence interrupt wakes.
    pub(crate) fn queue(&self) -> Arc<sched::WaitQueue> {
        Arc::clone(&self.queue)
    }

    /// The chip is being reset, and takes no jobs: `finished` has the last
    /// that each engine finished. The contexts end that had one after it, and
    /// every context reads that a reset happened. How many end.
    pub(crate) fn stopped(&self, chip: &C, finished: [u32; ENGINES]) -> usize {
        let mut cut = BTreeSet::new();
        for engine in Engine::all() {
            let (finished, last) = (finished[engine.index()], chip.last(engine));
            cut.extend(self.cut(engine, finished, last));
        }
        self.resets.fetch_add(1, Ordering::AcqRel);
        self.queue.wake_all();
        cut.len()
    }

    /// The jobs of `engine` after `finished`, up to `last`, never finish: the
    /// contexts they were of, which end.
    fn cut(&self, engine: Engine, finished: u32, last: u32) -> Vec<u32> {
        let mut ledgers = self.ledgers.lock();
        let cut = ledgers[engine.index()].cut(finished, last);
        self.cut_short.lock().extend(&cut);
        cut
    }

    /// The chip was built again after [`Render::stopped`]. With `lost`, what
    /// was in video memory is gone, and with it every context there is.
    pub(crate) fn rebuilt(&self, lost: bool) {
        self.losses.fetch_add(u32::from(lost), Ordering::AcqRel);
        self.vm_changed();
        *self.watch.lock() = [None; ENGINES];
        self.queue.wake_all();
    }

    /// Tells the log whose address space `slot` is, and what is mapped around
    /// `va`, where an engine found nothing.
    pub(crate) fn tell_of_fault(&self, chip: &C, slot: usize, va: u64) {
        let finished = Self::finished(chip);
        let st = self.state.lock();
        let open = st.files.values().map(|fs| (fs, ""));
        let closing = st.closing.iter().map(|fs| (fs, ", closed"));
        let Some((fs, closed)) = open.chain(closing).find(|(fs, _)| fs.slot == slot) else {
            chip.log(format_args!("render: fault at {va:#x}: of no client"));
            return;
        };
        let end = |m: &Mapping| m.va + m.pages * 4096;
        let holds = |m: &&Mapping| m.va <= va && va < end(m);
        let there = |m: &Mapping| (m.va, end(m), m.flags);
        let mapped = fs.maps.iter().find(holds).map(there);
        let leaving = fs.retired.iter().map(|r| &r.mapping).find(holds).map(there);
        let below = fs.maps.iter().map(end).filter(|e| *e <= va).max();
        let above = fs.maps.iter().map(|m| m.va).filter(|a| *a > va).min();
        let (tid, name) = &fs.client;
        chip.log(format_args!(
            "render: fault at {va:#x}: of {name} (thread {tid:?}{closed}), contexts {:?}; mapped \
             there {mapped:x?}, being removed {leaving:x?}, below to {below:x?}, above from \
             {above:x?}; its last jobs {:?}, finished {finished:?}",
            fs.contexts.keys(),
            fs.last,
        ));
    }

    /// Calls `f` with every client's address space. No one else is at one
    /// meanwhile, nor half way through a change when this returns.
    pub(crate) fn each_space(&self, mut f: impl FnMut(&mut C::Space)) {
        let mut st = self.state.lock();
        let State { files, closing, .. } = &mut *st;
        for fs in files.values_mut().chain(closing) {
            f(&mut fs.space);
        }
    }

    /// What has happened so far.
    fn past(&self) -> Past {
        Past {
            resets: self.resets.load(Ordering::Acquire),
            losses: self.losses.load(Ordering::Acquire),
        }
    }

    /// Whether `file`'s context `id` may submit: `EINVAL` if there is none,
    /// `ECANCELED` if a reset ended it.
    fn may_submit(&self, chip: &C, file: u64, id: u32) -> Result<(), Errno> {
        let made = self.with_file(chip, file, |fs, _| Ok(fs.contexts.get(&id).copied()))?;
        let ended = self.guilty.lock().contains(&id) || self.cut_short.lock().contains(&id);
        made.ok_or(Errno::EINVAL)?.may_submit(self.past(), ended)
    }

    /// Those contexts are gone.
    fn forget(&self, gone: impl Fn(&u32) -> bool) {
        for ended in [&self.guilty, &self.cut_short] {
            ended.lock().retain(|id| !gone(id));
        }
    }

    /// Whether `engine` has a job that has made no progress for two seconds;
    /// if so the ring is reset (10 section 4: the queue's own reset) and the
    /// jobs it held are completed. Returns whether it reset one. Called by
    /// whoever waits for a job, and by a submission that finds its ring full.
    fn hang_check(&self, chip: &C, engine: Engine) -> bool {
        let last = chip.last(engine);
        let now = sched::now_ns();
        let Some(finished) = chip.finished(engine) else {
            return false;
        };
        let i = engine.index();
        {
            let mut w = self.watch.lock();
            // Idle: no clock. One left running would count the idle time
            // against the next job, whose first waiter would then reset a
            // ring that had just started on it.
            if finished == last {
                w[i] = None;
                return false;
            }
            // Progressing, or the first look at this job: the clock starts
            // from now.
            if w[i].is_none_or(|(f, _)| f != finished) {
                w[i] = Some((finished, now));
                return false;
            }
            if w[i].is_some_and(|(_, since)| now.saturating_sub(since) < C::HANG_NS) {
                return false;
            }
            w[i] = None;
        }
        self.recover(chip, engine, last, finished)
    }

    /// Resets `engine`'s ring, which hangs after job `finished`, and completes
    /// its jobs up to `last`.
    fn recover(&self, chip: &C, engine: Engine, last: u32, finished: u32) -> bool {
        let log = |args: core::fmt::Arguments<'_>| chip.log(args);
        log(format_args!(
            "render: {engine:?}: job {last} did not finish in {} s; resetting the ring",
            C::HANG_NS / 1_000_000_000
        ));
        // The context whose job hangs is the guilty one; every context sees
        // that a reset happened.
        let context = self.ledgers.lock()[engine.index()].running(finished);
        self.guilty.lock().extend(context);
        let (done, last) = chip.reset(engine);
        // Those behind it went with it: their contexts end too
        // (`amdgpu_fence_driver_force_completion`).
        let mut cut = BTreeSet::new();
        cut.extend(self.cut(engine, finished, last));
        self.resets.fetch_add(1, Ordering::AcqRel);
        self.vm_changed();
        self.queue.wake_all();
        log(format_args!(
            "render: {engine:?}: ring {}; jobs up to {last} completed; {} contexts had \
             unfinished work",
            if done { "reset" } else { "NOT reset" },
            cut.len()
        ));
        // A ring that does not come back is a chip that hangs (a shader
        // core that no longer answers, on the X870E): only the reset of the
        // whole graphics block clears it, as in the reference driver. It
        // runs on a thread of its own; one at a time.
        if !done {
            match chip.reset_chip() {
                Ok(()) => log(format_args!("render: resetting the chip")),
                Err(e) => log(format_args!("render: the chip reset did not start: {e:?}")),
            }
        }
        done
    }

    /// Sleeps until job `seq` has finished or `ns` nanoseconds have passed
    /// (the fence interrupt ends it early; without interrupts it is a poll
    /// at this period).
    fn sleep_for(&self, s: &sched::Sleepable, chip: &C, engine: Engine, seq: u32, ns: u64) {
        let _ =
            bus::manager().wait_timeout(s, &self.queue, &mut || finished_at(chip, engine, seq), ns);
    }

    /// Every engine's next job switches address space: after a mapping
    /// changed, or a ring or the chip was reset.
    fn vm_changed(&self) {
        self.vm_epoch.fetch_add(1, Ordering::AcqRel);
    }

    fn chip(&self) -> Result<Arc<C>, Errno> {
        self.chip.upgrade().ok_or(Errno::ENODEV)
    }

    /// The file's state, made on first use: a free VMID and an address space
    /// in its pool.
    fn with_file<R>(
        &self,
        chip: &C,
        file: u64,
        f: impl FnOnce(&mut FileState<C>, &mut Counters) -> Result<R, Errno>,
    ) -> Result<R, Errno> {
        let mut st = self.state.lock();
        if !st.files.contains_key(&file) {
            let slot = st.slots.iter().position(|u| !*u).ok_or(Errno::EMFILE)?;
            let space = chip.space(slot)?;
            st.slots[slot] = true;
            st.files.insert(
                file,
                FileState {
                    client: {
                        let thread = sched::current();
                        (thread.tid(), thread.name().into())
                    },
                    last: [0; ENGINES],
                    retired: Vec::new(),
                    slot,
                    space,
                    maps: Vec::new(),
                    contexts: BTreeMap::new(),
                    queues: BTreeMap::new(),
                    lists: BTreeMap::new(),
                    submitting: 0,
                    moving: false,
                },
            );
            self.vm_changed();
        }
        let State { files, count, .. } = &mut *st;
        let fs = files.get_mut(&file).ok_or(Errno::ENODEV)?;
        f(fs, count)
    }

    fn info(&self, chip: &C, cx: &IoctlCx<'_>, arg: &[u8]) -> Result<usize, Errno> {
        let req = InfoRequest::decode(arg).map_err(|_| Errno::EINVAL)?;
        let bytes = self.state.lock().count.bytes;
        let vram_used = self.vram.used();
        let live = LiveState {
            chip,
            vram_used,
            visible_used: self.vram.near.used(),
            gtt_used: bytes.saturating_sub(vram_used),
        };
        let device = chip.device(self.vram.total(), self.vram.near.total(), GTT_BYTES);
        let answer = info::answer(&device, &live, &req).map_err(|_| {
            chip.log(format_args!("render: not answered: {req:x?}"));
            Errno::EINVAL
        })?;
        let out = uapi::truncated(&answer, req.return_size);
        cx.copy_out(req.return_pointer, out)?;
        Ok(0)
    }

    fn gem_create(&self, cx: &IoctlCx<'_>, arg: &mut [u8]) -> Result<usize, Errno> {
        let r = uapi::GemCreate::decode(arg).map_err(|_| Errno::EINVAL)?;
        if r.size == 0 || r.size > MAX_BO {
            return Err(Errno::EINVAL);
        }
        let size = r.size.checked_next_multiple_of(4096).ok_or(Errno::EINVAL)?;
        let chip = self.chip()?;
        // A buffer that is not shared may live in the device's own memory,
        // which the engines read faster than system memory behind the GART:
        // when the client asks for it and the pool has a run that long;
        // otherwise (and for every shareable buffer) it is system memory.
        self.asks.fetch_add(1, Ordering::Relaxed);
        if r.flags & 4 != 0 {
            self.asks_wc.fetch_add(1, Ordering::Relaxed);
            self.asks_wc_bytes.fetch_add(size, Ordering::Relaxed);
        }
        if r.flags & uapi::gem_flag::VM_ALWAYS_VALID != 0 {
            self.asks_local.fetch_add(1, Ordering::Relaxed);
        }
        let asked = r.domains & uapi::domain::VRAM != 0;
        let local = r.flags & uapi::gem_flag::VM_ALWAYS_VALID != 0;
        if asked {
            self.vram_asked.fetch_add(1, Ordering::Relaxed);
            if !local {
                self.vram_asked_shared.fetch_add(1, Ordering::Relaxed);
            }
        }
        let reach = if r.flags & uapi::gem_flag::NO_CPU_ACCESS != 0 {
            Reach::Never
        } else if r.flags & uapi::gem_flag::CPU_ACCESS_REQUIRED != 0 {
            Reach::Needed
        } else {
            Reach::Unsaid { movable: local }
        };
        let window = chip.aperture()?.vram_len().unwrap_or(0) as u64;
        let block = if asked && (local || chip.is_discrete()) {
            self.vram
                .take(size, r.alignment, reach)
                .filter(|b| self.vram.is_far(b) || b.offset() + size <= window)
        } else {
            None
        };
        if let Some(block) = &block {
            if local {
                // No job names it in its list.
                block.mark_used();
            }
            if chip.is_discrete() && reach == Reach::Never {
                block.close();
            }
        }
        let (handle, gem) = match block {
            Some(block) => {
                let gpu = chip.aperture()?;
                let bar = gpu.vram_phys().ok_or(Errno::ENXIO)?;
                let frame = vm::Pfn((bar + block.offset()) >> 12);
                // What an earlier buffer left there must not be read.
                if self.vram.is_far(&block) {
                    let work = VideoWork::Clear {
                        to: block.offset(),
                        bytes: size,
                    };
                    self.on_video(cx.sleepable(), &chip, work)?;
                    self.far_made.fetch_add(1, Ordering::Relaxed);
                    self.vram_made.fetch_add(1, Ordering::Relaxed);
                    cx.new_hidden_gem(size, frame, block)?
                } else {
                    let _inside = loop {
                        if let Some(inside) = chip.window() {
                            break inside;
                        }
                        chip.ready(cx.sleepable())?;
                    };
                    for at in (block.offset()..block.offset() + size).step_by(8) {
                        gpu.vram_write64(usize::try_from(at).unwrap_or(0), 0);
                    }
                    self.vram_made.fetch_add(1, Ordering::Relaxed);
                    cx.new_device_gem(size, frame, block)?
                }
            }
            // Write-combined when the client says it only writes the buffer
            // from the processor (what Mesa does for most): the engines read
            // such memory without snooping the processor's caches.
            // On a card, one that was to be in video memory may be shared, for
            // the processor to read.
            None if r.flags & uapi::gem_flag::CPU_GTT_USWC != 0
                && !(chip.is_discrete() && asked) =>
            {
                cx.new_gem(
                    size,
                    drm::gem::Placement {
                        cache: drm::gem::CacheMode::WriteCombine,
                        ..drm::gem::Placement::SYSTEM_COHERENT
                    },
                )?
            }
            None => cx.new_gem(size, drm::gem::Placement::SYSTEM_COHERENT)?,
        };
        self.with_file(&chip, cx.file_id(), |_, c| {
            c.bytes += gem.size();
            Ok(())
        })?;
        uapi::GemCreate::answer(arg, handle);
        Ok(0)
    }

    fn gem_va(&self, cx: &IoctlCx<'_>, arg: &[u8]) -> Result<usize, Errno> {
        let r = uapi::GemVa::decode(arg).map_err(|_| Errno::EINVAL)?;
        let chip = self.chip()?;
        let page = 4096u64;
        if r.va_address % page != 0 || r.map_size % page != 0 || r.map_size == 0 {
            return Err(Errno::EINVAL);
        }
        let mut r = r;
        r.va_address = canonical(r.va_address).ok_or(Errno::EINVAL)?;
        let end = r.va_address.checked_add(r.map_size).ok_or(Errno::EINVAL)?;
        if r.va_address < VA_MIN || end > C::VA_END {
            return Err(Errno::EINVAL);
        }
        let pages = r.map_size / page;
        match r.operation {
            uapi::va_op::MAP => {
                if r.offset_in_bo % page != 0 {
                    return Err(Errno::EINVAL);
                }
                let gem = cx.gem(r.handle).ok_or(Errno::ENOENT)?;
                let off_end = r
                    .offset_in_bo
                    .checked_add(r.map_size)
                    .ok_or(Errno::EINVAL)?;
                if off_end > gem.size() {
                    return Err(Errno::EINVAL);
                }
                // The pages, populated now (before any lock is held): as
                // runs of consecutive aligned frames where there are any,
                // which the page tables then map as fragments.
                gem.populate_runs(r.offset_in_bo / page, pages);
                let frames = gem.frames()?;
                let first = usize::try_from(r.offset_in_bo / page).map_err(|_| Errno::EINVAL)?;
                let frames = frames
                    .get(first..)
                    .and_then(|f| f.get(..usize::try_from(pages).ok()?))
                    .ok_or(Errno::EINVAL)?;
                // An address given out again while the last mapping there may
                // still be in use: that one goes first.
                let file = cx.file_id();
                self.wait_retired(cx, &chip, |st| {
                    st.files.get(&file).is_some_and(|fs| {
                        fs.retired.iter().any(|m| {
                            m.mapping.va < end
                                && r.va_address < m.mapping.va + m.mapping.pages * page
                        })
                    })
                })?;
                self.with_file(&chip, cx.file_id(), |fs, _| {
                    let range = Range {
                        va: r.va_address,
                        gem: &gem,
                        frames,
                        flags: r.flags,
                    };
                    let fragmented = chip.map(&mut fs.space, &range)?;
                    self.pages_mapped.fetch_add(pages, Ordering::Relaxed);
                    self.pages_fragmented
                        .fetch_add(fragmented, Ordering::Relaxed);
                    fs.maps.push(Mapping {
                        va: r.va_address,
                        pages,
                        gem,
                        first,
                        flags: r.flags,
                    });
                    self.vm_changed();
                    Ok(())
                })?;
                Ok(0)
            }
            uapi::va_op::UNMAP => {
                let done = self.with_file(&chip, cx.file_id(), |fs, _| {
                    let at = fs
                        .maps
                        .iter()
                        .position(|m| m.va == r.va_address && m.pages == pages)
                        .ok_or(Errno::EINVAL)?;
                    let mapping = fs.maps.remove(at);
                    let after = fs.last;
                    fs.retired.push(Retired { mapping, after });
                    self.retire(&after);
                    Ok(0)
                });
                self.reap(&chip);
                done
            }
            _ => Err(Errno::EINVAL),
        }
    }

    /// A buffer of system memory in place of `gem`, which is in video memory
    /// and is to be shared: with the same contents, and at the same addresses
    /// for the engines. Programs share a buffer before they use it, so there
    /// is mostly nothing to copy.
    pub(crate) fn move_to_share(
        &self,
        cx: &IoctlCx<'_>,
        gem: &Arc<drm::gem::Gem>,
    ) -> Result<Arc<drm::gem::Gem>, Errno> {
        let chip = self.chip()?;
        let _inside = chip.enter().ok_or(Errno::ENODEV)?;
        chip.ready(cx.sleepable())?;
        // What the processor has mapped would go on being the old one.
        if gem.is_mapped() || gem.is_known_elsewhere() {
            chip.log(format_args!("render: a buffer to be shared is in use"));
            return Err(Errno::EBUSY);
        }
        let new = cx.unnamed_gem(gem.size(), drm::gem::Placement::SYSTEM_COHERENT)?;
        new.set_metadata(gem.metadata());
        new.populate_runs(0, new.pages());
        if block_of(gem).is_some_and(VramBlock::is_used) {
            chip.log(format_args!(
                "render: {} KiB in use are copied to be shared",
                gem.size() >> 10
            ));
        }
        self.relocate(cx, &chip, gem, &new)?;
        self.moved.fetch_add(1, Ordering::Relaxed);
        Ok(new)
    }

    /// Gives the processor a buffer that is past its window, which `handle`
    /// names: it moves into the window if there is room, else to system
    /// memory, as at the reference's page fault
    /// (`amdgpu_bo_fault_reserve_notify`). The buffer the handle names now.
    fn bring(
        &self,
        cx: &IoctlCx<'_>,
        chip: &C,
        handle: u32,
        gem: &Arc<drm::gem::Gem>,
    ) -> Result<Arc<drm::gem::Gem>, Errno> {
        // Its other users' translations would be left as they are.
        if gem.is_known_elsewhere() {
            return Err(Errno::EBUSY);
        }
        let size = gem.size();
        let near = &self.vram.near;
        let block = (size <= near.total() / 4)
            .then(|| near.alloc_at(size, 64 << 10))
            .flatten();
        let new = match block {
            Some(block) => {
                // It is written whole: what was there needs no clearing.
                block.mark_used();
                let bar = chip.aperture()?.vram_phys().ok_or(Errno::ENXIO)?;
                cx.unnamed_device_gem(size, vm::Pfn((bar + block.offset()) >> 12), block)?
            }
            None => {
                let new = cx.unnamed_gem(size, drm::gem::Placement::SYSTEM_COHERENT)?;
                new.populate_runs(0, new.pages());
                new
            }
        };
        new.set_metadata(gem.metadata());
        self.relocate(cx, chip, gem, &new)?;
        self.brought.fetch_add(1, Ordering::Relaxed);
        cx.replace_gem(handle, gem, new)
    }

    /// Runs `work` on a DMA engine, to its end.
    fn on_video(&self, s: &sched::Sleepable, chip: &C, work: VideoWork) -> Result<(), Errno> {
        // A ring holds many of these.
        const PIECE: usize = 64 << 20;
        let (VideoWork::Clear { bytes, .. } | VideoWork::Copy { bytes, .. }) = work;
        (0..bytes).step_by(PIECE).try_for_each(|done| {
            let part = (PIECE as u64).min(bytes - done);
            let piece = match work {
                VideoWork::Clear { to, .. } => VideoWork::Clear {
                    to: to + done,
                    bytes: part,
                },
                VideoWork::Copy { from, to, .. } => VideoWork::Copy {
                    from: from + done,
                    to: to + done,
                    bytes: part,
                },
            };
            self.to_its_end(s, chip, || chip.video_work(piece))
        })
    }

    /// Gives an engine the driver's own work, and waits for it: not even a
    /// signal ends the wait, for the memory would be given to others with
    /// work still on it. Work that a reset cut short is given again.
    fn to_its_end(
        &self,
        s: &sched::Sleepable,
        chip: &C,
        submit: impl Fn() -> Result<(Engine, u32), Held>,
    ) -> Result<(), Errno> {
        /// It may be what hangs.
        const TRIES: u32 = 3;
        for _ in 0..TRIES {
            let before = self.resets.load(Ordering::Acquire);
            self.to_an_end(s, chip, &submit)?;
            if self.resets.load(Ordering::Acquire) == before {
                return Ok(());
            }
        }
        Err(Errno::EIO)
    }

    /// The same, but a reset is an end too.
    fn to_an_end(
        &self,
        s: &sched::Sleepable,
        chip: &C,
        submit: &impl Fn() -> Result<(Engine, u32), Held>,
    ) -> Result<(), Errno> {
        let (engine, seq) = loop {
            match submit() {
                Ok(job) => break job,
                Err(Held::Later | Held::Full) => {
                    for e in Engine::all() {
                        self.hang_check(chip, e);
                    }
                    bus::manager().sleep_ms(s, 1);
                }
                Err(Held::Failed(e)) => return Err(e),
            }
        };
        // No context's.
        self.note(chip, engine, seq, 0);
        while !finished_at(chip, engine, seq) {
            self.hang_check(chip, engine);
            self.sleep_for(s, chip, engine, seq, 50_000_000);
        }
        // Jobs of a GPU that hangs count as finished.
        chip.ready(s)
    }

    /// Job `seq` of `engine` is `context`'s.
    fn note(&self, chip: &C, engine: Engine, seq: u32, context: u32) {
        let finished = chip.finished(engine);
        let mut ledgers = self.ledgers.lock();
        if ledgers[engine.index()].add(seq, context, finished) && context != 0 {
            self.cut_short.lock().push(context);
        }
    }

    /// Copies what `from` holds to `to`, which has its size.
    fn copy(
        &self,
        cx: &IoctlCx<'_>,
        chip: &C,
        from: &VramBlock,
        to: &drm::gem::Gem,
    ) -> Result<(), Errno> {
        let s = cx.sleepable();
        if let Some(to_block) = block_of(to) {
            let work = VideoWork::Copy {
                from: from.offset(),
                to: to_block.offset(),
                bytes: to.size(),
            };
            return self.on_video(s, chip, work);
        }
        let at_a_time = chip.copy_pages();
        if at_a_time == 0 {
            return copy_out_of_video(&*chip.aperture()?, from.offset(), to);
        }
        let frames = to.frames()?;
        while self.copying.swap(true, Ordering::Acquire) {
            bus::manager().sleep_ms(s, 1);
        }
        let result = frames
            .chunks(at_a_time)
            .zip((from.offset()..).step_by(at_a_time * 4096))
            .try_for_each(|(pages, at)| self.to_its_end(s, chip, || chip.copy_out(at, pages)));
        chip.end_copy();
        self.copying.store(false, Ordering::Release);
        result
    }

    /// Holds `file`'s new jobs back, and waits for those half way to a ring.
    fn hold(&self, cx: &IoctlCx<'_>, chip: &C, file: u64) -> Result<Still<'_, C>, Errno> {
        let wait = || {
            if sched::current().is_interrupted() {
                return Err(Errno::EINTR);
            }
            bus::manager().sleep_ms(cx.sleepable(), 1);
            Ok(())
        };
        // One buffer at a time.
        while self.with_file(chip, file, |fs, _| {
            Ok(core::mem::replace(&mut fs.moving, true))
        })? {
            wait()?;
        }
        let still = Still { render: self, file };
        while self.with_file(chip, file, |fs, _| Ok(fs.submitting != 0))? {
            wait()?;
        }
        Ok(still)
    }

    /// Lets a job of `file`'s on its way to a ring, once no buffer is moved.
    fn submitting(
        &self,
        cx: &IoctlCx<'_>,
        chip: &C,
        file: u64,
    ) -> Result<Submitting<'_, C>, Errno> {
        while !self.with_file(chip, file, |fs, _| {
            fs.submitting += u32::from(!fs.moving);
            Ok(!fs.moving)
        })? {
            if sched::current().is_interrupted() {
                return Err(Errno::EINTR);
            }
            bus::manager().sleep_ms(cx.sleepable(), 1);
        }
        Ok(Submitting { render: self, file })
    }

    /// Puts `new` where `gem`, which is in video memory, is mapped for the
    /// engines, with the same contents. `gem` is only this file's.
    fn relocate(
        &self,
        cx: &IoctlCx<'_>,
        chip: &C,
        gem: &Arc<drm::gem::Gem>,
        new: &Arc<drm::gem::Gem>,
    ) -> Result<(), Errno> {
        let block = block_of(gem).ok_or(Errno::EOPNOTSUPP)?;
        let frames = new.frames()?;
        let file = cx.file_id();
        let _still = self.hold(cx, chip, file)?;
        loop {
            // Until no job of the program's runs: one could be writing to it.
            self.wait_idle(cx, chip, file)?;
            // Memory of the window's is not cleared for what comes to it.
            let used = block.is_used() || new.is_device();
            if used {
                self.copy(cx, chip, block, new)?;
            }
            let moved = self.with_file(chip, file, |fs, _| {
                if block.is_used() && !used {
                    return Ok(false);
                }
                let after = fs.last;
                let FileState {
                    space,
                    maps,
                    retired,
                    ..
                } = fs;
                for m in maps.iter_mut().filter(|m| Arc::ptr_eq(&m.gem, gem)) {
                    let pages = usize::try_from(m.pages).unwrap_or(0);
                    let frames = frames.get(m.first..m.first + pages).ok_or(Errno::EINVAL)?;
                    chip.unmap(space, m.va, m.pages);
                    let range = Range {
                        va: m.va,
                        gem: new,
                        frames,
                        flags: m.flags,
                    };
                    // Its tables are there: this takes no memory.
                    chip.map(space, &range)?;
                    let old = core::mem::replace(&mut m.gem, Arc::clone(new));
                    // The old memory is kept as an unmapped buffer's is, for a
                    // job that another thread has on its way.
                    retired.push(Retired {
                        mapping: Mapping {
                            va: m.va,
                            pages: 0,
                            gem: old,
                            first: 0,
                            flags: 0,
                        },
                        after,
                    });
                    self.retire(&after);
                }
                self.vm_changed();
                Ok(true)
            })?;
            if moved {
                self.reap(chip);
                return Ok(());
            }
        }
    }

    /// Waits until every job of `file`'s is done.
    fn wait_idle(&self, cx: &IoctlCx<'_>, chip: &C, file: u64) -> Result<(), Errno> {
        loop {
            let last = self.with_file(chip, file, |fs, _| Ok(fs.last))?;
            if all_passed(&last, &Self::finished(chip)) {
                return Ok(());
            }
            if sched::current().is_interrupted() {
                return Err(Errno::EINTR);
            }
            for e in Engine::all() {
                self.hang_check(chip, e);
            }
            bus::manager().sleep_ms(cx.sleepable(), 1);
        }
    }

    /// A submission; a refusal is logged with what was asked.
    fn cs(&self, cx: &IoctlCx<'_>, arg: &mut [u8]) -> Result<usize, Errno> {
        let asked = uapi::CsRequest::decode(arg).ok();
        let r = self.cs_run(cx, arg);
        // A context that a reset ended is refused as long as its client tries.
        if let (Err(e), Some(q), Ok(chip)) = (&r, asked, self.chip())
            && *e != Errno::ECANCELED
        {
            chip.log(format_args!(
                "render: submission refused ({e:?}): context {}, {} chunks, flags {:#x}",
                q.ctx_id, q.num_chunks, q.flags
            ));
            for i in 0..u64::from(q.num_chunks.min(8)) {
                let mut p = [0u8; 8];
                let mut h = [0u8; 16];
                if cx.copy_in(&mut p, q.chunks + 8 * i).is_ok()
                    && cx.copy_in(&mut h, u64::from_le_bytes(p)).is_ok()
                {
                    let mut body = [0u8; 40];
                    let n = (u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as usize * 4).min(40);
                    let _ = cx.copy_in(
                        &mut body[..n],
                        u64::from_le_bytes(h[8..16].try_into().unwrap_or([0; 8])),
                    );
                    chip.log(format_args!(
                        "render:   chunk {i}: id {:#x} length {} dwords, data {:02x?}",
                        u32::from_le_bytes([h[0], h[1], h[2], h[3]]),
                        n / 4,
                        &body[..n]
                    ));
                }
            }
        }
        r
    }

    fn cs_run(&self, cx: &IoctlCx<'_>, arg: &mut [u8]) -> Result<usize, Errno> {
        let r = uapi::CsRequest::decode(arg).map_err(|_| Errno::EINVAL)?;
        if r.num_chunks == 0 || r.num_chunks > 64 {
            return Err(Errno::EINVAL);
        }
        // The chunks, read from the caller's memory before any lock.
        let ctx_id = r.ctx_id;
        self.cs_count.fetch_add(1, Ordering::Relaxed);
        if r.bo_list != 0 {
            self.cs_with_list.fetch_add(1, Ordering::Relaxed);
        }
        let mut ibs = Vec::new();
        let mut engine: Option<Engine> = None;
        let mut fence: Option<(u32, u32)> = None;
        let mut inline_bos: Option<Vec<u32>> = None;
        let mut out_syncobjs: Vec<(u32, u64)> = Vec::new();
        // What the job waits for before it runs: objects (at points).
        let mut in_syncobjs: Vec<(u32, u64)> = Vec::new();
        // And jobs of the client's own, by the number each was given.
        let mut in_jobs: Vec<(Engine, u32)> = Vec::new();
        for i in 0..u64::from(r.num_chunks) {
            let mut p = [0u8; 8];
            cx.copy_in(&mut p, r.chunks + 8 * i)?;
            let mut h = [0u8; 16];
            cx.copy_in(&mut h, u64::from_le_bytes(p))?;
            let c = uapi::Chunk::decode(&h).map_err(|_| Errno::EINVAL)?;
            // The lists of buffers and the like are not needed: only the
            // chunks read below are fetched.
            if c.id == uapi::chunk::BO_HANDLES {
                self.cs_with_handles.fetch_add(1, Ordering::Relaxed);
            }
            if !matches!(
                c.id,
                uapi::chunk::IB
                    | uapi::chunk::DEPENDENCIES
                    | uapi::chunk::BO_HANDLES
                    | uapi::chunk::FENCE
                    | uapi::chunk::SYNCOBJ_OUT
                    | uapi::chunk::SYNCOBJ_IN
                    | uapi::chunk::SYNCOBJ_TIMELINE_WAIT
                    | uapi::chunk::SYNCOBJ_TIMELINE_SIGNAL
            ) {
                continue;
            }
            let len = usize::try_from(c.length_dw).map_err(|_| Errno::EINVAL)? * 4;
            if len > 4096 {
                return Err(Errno::EINVAL);
            }
            let mut data = alloc::vec![0u8; len];
            cx.copy_in(&mut data, c.data)?;
            match c.id {
                uapi::chunk::IB => {
                    let mut ib = uapi::IbChunk::decode(&data).map_err(|_| Errno::EINVAL)?;
                    ib.va_start = canonical(ib.va_start).ok_or(Errno::EINVAL)?;
                    // One engine a submission.
                    let this = Engine::new(ib.ip_type, ib.ring).ok_or(Errno::EINVAL)?;
                    if ib.ip_instance != 0 || engine.is_some_and(|e| e != this) {
                        return Err(Errno::EINVAL);
                    }
                    engine = Some(this);
                    ibs.push(ib);
                }
                uapi::chunk::FENCE if len >= 8 => {
                    let handle = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
                    let offset = u32::from_le_bytes([data[4], data[5], data[6], data[7]]);
                    fence = Some((handle, offset));
                }
                // The synchronisation objects to give this job's fence to.
                uapi::chunk::SYNCOBJ_OUT => {
                    out_syncobjs.extend(
                        data.as_chunks::<4>()
                            .0
                            .iter()
                            .map(|c| (u32::from_le_bytes(*c), 0)),
                    );
                }
                // The buffers inline (the same request as a list's creation):
                // used for this job instead of a list's.
                uapi::chunk::BO_HANDLES => {
                    let req = uapi::BoListRequest::decode(&data).map_err(|_| Errno::EINVAL)?;
                    inline_bos = Some(bo_list_handles(cx, &req)?);
                }
                // Objects waited on, and objects (with points) to signal.
                uapi::chunk::SYNCOBJ_IN => {
                    in_syncobjs.extend(
                        data.as_chunks::<4>()
                            .0
                            .iter()
                            .map(|c| (u32::from_le_bytes(*c), 0)),
                    );
                }
                uapi::chunk::SYNCOBJ_TIMELINE_WAIT => in_syncobjs.extend(timeline_entries(&data)),
                uapi::chunk::SYNCOBJ_TIMELINE_SIGNAL => {
                    out_syncobjs.extend(timeline_entries(&data))
                }
                // Jobs that must finish first. Each engine keeps its own
                // jobs in order, but not after another engine's: a client
                // fills buffers and shaders on a compute queue and names
                // that job here for the drawing that uses them.
                uapi::chunk::DEPENDENCIES => {
                    for d in data.as_chunks::<24>().0 {
                        let d = uapi::Dependency::decode(d).map_err(|_| Errno::EINVAL)?;
                        if d.ip_instance != 0 {
                            return Err(Errno::EINVAL);
                        }
                        in_jobs.extend(job_of(d.ip_type, d.ring, d.handle)?);
                    }
                }
                // (Dependencies on a job having been scheduled need nothing:
                // a job is on its ring when its submission returns.)
                _ => {}
            }
        }
        let mut engine = engine.ok_or(Errno::EINVAL)?;
        if ibs.is_empty() {
            return Err(Errno::EINVAL);
        }
        // A page of its own, written as a pair of words.
        let user_fence_gem = match fence {
            Some((h, offset)) => {
                let gem = cx.gem(h).ok_or(Errno::EINVAL)?;
                if gem.is_device() || gem.size() != 4096 || offset > 4096 - 8 {
                    return Err(Errno::EINVAL);
                }
                Some((gem, u64::from(offset)))
            }
            None => None,
        };
        // The buffers of the job's list: what it waits for from outside,
        // and what its fence goes on.
        let chip = self.chip()?;
        self.may_submit(&chip, cx.file_id(), ctx_id)?;
        let bos: Vec<Arc<drm::gem::Gem>> = match inline_bos {
            Some(handles) => handles,
            None => self.with_file(&chip, cx.file_id(), |fs, _| {
                Ok(fs.lists.get(&r.bo_list).cloned().unwrap_or_default())
            })?,
        }
        .into_iter()
        .filter_map(|h| cx.gem(h))
        .collect();
        bos.iter()
            .filter_map(|b| block_of(b))
            .for_each(VramBlock::mark_used);
        // A point that does not follow the last is refused before the job
        // runs, not after.
        for (h, point) in &out_syncobjs {
            let slot = cx.syncobj(*h).ok_or(Errno::ENOENT)?;
            if *point != 0 && slot.query(true) >= *point {
                return Err(Errno::EINVAL);
            }
        }
        if !chip.offers(engine) {
            return Err(Errno::ENODEV);
        }
        // A compute slot: the queue this context uses for it.
        if let Engine::Compute(slot) = engine {
            let queues = chip.compute_queues();
            let hw = self.with_file(&chip, cx.file_id(), |fs, c| {
                if let Some(q) = fs.queues.get(&(ctx_id, slot)) {
                    return Ok(*q);
                }
                let q = choose_queue(slot, &c.bound, queues);
                c.bound[usize::from(q)] += 1;
                fs.queues.insert((ctx_id, slot), q);
                Ok(q)
            })?;
            engine = Engine::Compute(hw);
        }
        // What the job waits for before it runs: its objects, and the fences
        // on its buffers from other rings and from outside (its own ring
        // orders its own jobs).
        for (on, seq) in in_jobs {
            if on != engine {
                let late = !finished_at(&*chip, on, seq);
                self.deps_seen.fetch_add(1, Ordering::Relaxed);
                if late {
                    self.deps_late.fetch_add(1, Ordering::Relaxed);
                }
                self.wait_job(cx, &chip, on, seq)?;
            }
        }
        wait_dependencies(cx, &in_syncobjs, &bos, engine)?;
        let on_its_way = self.submitting(cx, &chip, cx.file_id())?;
        // The address space and where the client's fence word is, under the
        // state lock; the job itself under the ring's.
        let fence_frame = match &user_fence_gem {
            Some((gem, _)) => Some(*gem.frames()?.first().ok_or(Errno::EINVAL)?),
            None => None,
        };
        let places = |fs: &mut FileState<C>, _: &mut Counters| {
            // A fence word's buffer is named by handle, not by address.
            let tell = match (&user_fence_gem, fence_frame) {
                (Some((gem, offset)), Some(frame)) => {
                    let known = fs.maps.iter().find(|m| Arc::ptr_eq(&m.gem, gem));
                    let known = known.map(|m| m.va);
                    let (at, mapped) = chip.tell(&mut fs.space, gem, frame, known)?;
                    if let Some(va) = mapped {
                        self.vm_changed();
                        fs.maps.push(Mapping {
                            va,
                            pages: 1,
                            gem: Arc::clone(gem),
                            first: 0,
                            flags: 0,
                        });
                    }
                    Some(at + offset)
                }
                _ => None,
            };
            Ok((chip.place(&fs.space), tell))
        };
        let (place, tell) = loop {
            match self.with_file(&chip, cx.file_id(), places) {
                // Not while the GPU is being reset.
                Err(Errno::EAGAIN) => chip.ready(cx.sleepable())?,
                there => break there?,
            }
        };
        let seq = loop {
            // A reset while it waited for room ended its context.
            self.may_submit(&chip, cx.file_id(), ctx_id)?;
            let job = Job {
                engine,
                context: ctx_id,
                place,
                epoch: self.vm_epoch.load(Ordering::Acquire),
                commands: &ibs,
                tell,
            };
            match chip.submit(&job) {
                Ok(done) => {
                    let count = if done.switched {
                        &self.vm_flushed
                    } else {
                        &self.vm_skipped
                    };
                    count.fetch_add(1, Ordering::Relaxed);
                    break done.seq;
                }
                Err(Held::Later) => {
                    if sched::current().is_interrupted() {
                        return Err(Errno::EINTR);
                    }
                    self.hang_check(&chip, engine);
                    bus::manager().sleep_ms(cx.sleepable(), 1);
                }
                Err(Held::Full) if self.hang_check(&chip, engine) => {}
                Err(Held::Full) => return Err(Errno::EAGAIN),
                Err(Held::Failed(e)) => return Err(e),
            }
        };
        self.note(&chip, engine, seq, ctx_id);
        let job: Arc<dyn drm::Fence> = Arc::new(JobFence {
            chip: self.chip.clone(),
            render: self.me.clone(),
            queue: Arc::clone(&self.queue),
            engine,
            seq,
        });
        // Before the client can free anything the job uses.
        self.with_file(&chip, cx.file_id(), |fs, _| {
            fs.last[engine.index()] = seq;
            Ok(())
        })?;
        drop(on_its_way);
        for (h, point) in out_syncobjs {
            let slot = cx.syncobj(h).ok_or(Errno::ENOENT)?;
            // The point was checked; the handle may have been destroyed or
            // another job taken the point since, which is the caller's race.
            let _ = slot.add_point(point, Arc::clone(&job));
        }
        // Whoever uses these buffers next waits for this job (implicit
        // synchronisation, which sync files export and import).
        for g in &bos {
            g.reservation().lock().add(
                Arc::clone(&job),
                true,
                u32::try_from(engine.index()).unwrap_or(0),
            );
        }
        uapi::CsRequest::answer(arg, handle(engine, seq));
        Ok(0)
    }

    /// Waits for job `seq` of `engine`, resetting a ring that hangs.
    fn wait_job(&self, cx: &IoctlCx<'_>, chip: &C, engine: Engine, seq: u32) -> Result<(), Errno> {
        while !finished_at(chip, engine, seq) {
            if sched::current().is_interrupted() {
                return Err(Errno::EINTR);
            }
            self.hang_check(chip, engine);
            self.sleep_for(cx.sleepable(), chip, engine, seq, 50_000_000);
        }
        Ok(())
    }

    fn wait_cs(&self, cx: &IoctlCx<'_>, arg: &mut [u8]) -> Result<usize, Errno> {
        let r = uapi::WaitCs::decode(arg).map_err(|_| Errno::EINVAL)?;
        let chip = self.chip()?;
        // Handle 0 is no job, and so is finished.
        let (engine, seq) = match job_of(r.ip_type, r.ring, r.handle)? {
            Some(job) => job,
            None => (Engine::Gfx, 0),
        };
        let start = sched::now_ns();
        let mut timed_out = false;
        loop {
            if finished_at(&*chip, engine, seq) {
                break;
            }
            if sched::now_ns().saturating_sub(start) >= r.timeout_ns {
                timed_out = true;
                break;
            }
            // A signal ends the wait (a client may wait without limit).
            if sched::current().is_interrupted() {
                return Err(Errno::EINTR);
            }
            self.hang_check(&chip, engine);
            let left = r
                .timeout_ns
                .saturating_sub(sched::now_ns().saturating_sub(start));
            self.sleep_for(cx.sleepable(), &chip, engine, seq, left.min(50_000_000));
        }
        uapi::WaitCs::answer(arg, timed_out);
        Ok(0)
    }

    fn gem_metadata(&self, cx: &IoctlCx<'_>, arg: &mut [u8]) -> Result<usize, Errno> {
        if arg.len() < 288 {
            return Err(Errno::EINVAL);
        }
        let handle = u32::from_le_bytes([arg[0], arg[1], arg[2], arg[3]]);
        let op = u32::from_le_bytes([arg[4], arg[5], arg[6], arg[7]]);
        let gem = cx.gem(handle).ok_or(Errno::ENOENT)?;
        match op {
            // SET_METADATA
            1 => gem.set_metadata(arg[8..288].to_vec()),
            // GET_METADATA
            2 => {
                let m = gem.metadata();
                if m.len() == 280 {
                    arg[8..288].copy_from_slice(&m);
                } else {
                    arg[8..288].fill(0);
                }
            }
            _ => return Err(Errno::EINVAL),
        }
        Ok(0)
    }
}

impl<C: Chip> Render<C> {
    fn ioctl_inner(&self, cx: &IoctlCx<'_>, nr: u8, arg: &mut [u8]) -> Result<usize, Errno> {
        let chip = self.chip()?;
        // The graphics block starts with the first request.
        chip.ready(cx.sleepable())?;
        // A new client may need the address space of one whose last jobs are
        // still running.
        let file = cx.file_id();
        self.wait_retired(cx, &chip, |st| {
            !st.closing.is_empty()
                && !st.files.contains_key(&file)
                && st.slots.iter().all(|used| *used)
        })?;
        match nr - abi::drm::DRM_COMMAND_BASE {
            cmd::INFO => self.info(&chip, cx, arg),
            cmd::GEM_CREATE => self.gem_create(cx, arg),
            cmd::GEM_MMAP => {
                let h = uapi::gem_mmap_handle(arg).map_err(|_| Errno::EINVAL)?;
                let mut gem = cx.gem(h).ok_or(Errno::ENOENT)?;
                while let Some(block) = block_of(&gem) {
                    if block.is_closed() {
                        return Err(Errno::EPERM);
                    }
                    if !self.vram.is_far(block) {
                        block.mark_used();
                        break;
                    }
                    gem = self.bring(cx, &chip, h, &gem)?;
                }
                uapi::gem_mmap_answer(arg, gem.mmap_offset());
                Ok(0)
            }
            cmd::CTX => {
                let r = uapi::Ctx::decode(arg).map_err(|_| Errno::EINVAL)?;
                match r.op {
                    uapi::ctx_op::ALLOC => {
                        let made_at = self.past();
                        let id = self.with_file(&chip, cx.file_id(), |fs, c| {
                            let id = c.next_id;
                            c.next_id += 1;
                            fs.contexts.insert(id, made_at);
                            Ok(id)
                        })?;
                        uapi::Ctx::answer(arg, id, 0);
                    }
                    uapi::ctx_op::FREE => {
                        self.with_file(&chip, cx.file_id(), |fs, c| {
                            fs.contexts.remove(&r.id);
                            unbind(fs, c, Some(r.id));
                            Ok(())
                        })?;
                        self.forget(|id| *id == r.id);
                        uapi::Ctx::answer(arg, 0, 0);
                    }
                    // The state: whether there was a reset since the context
                    // was made, whether video memory was lost with it, and
                    // whether a job of the context's was the cause (10
                    // section 9). The older query reports 3 ("unknown") for a
                    // reset.
                    uapi::ctx_op::QUERY | uapi::ctx_op::QUERY2 => {
                        let made_at = self.with_file(&chip, cx.file_id(), |fs, _| {
                            Ok(fs.contexts.get(&r.id).copied())
                        })?;
                        let guilty = self.guilty.lock().contains(&r.id);
                        let flags = made_at.ok_or(Errno::EINVAL)?.told(self.past(), guilty);
                        let reset = flags & uapi::ctx_op::STATE_RESET != 0;
                        let (flags, status) = match r.op {
                            uapi::ctx_op::QUERY2 => (flags, 0),
                            _ => (0, if reset { 3 } else { 0 }),
                        };
                        uapi::Ctx::answer_state(arg, flags, u32::from(reset), status);
                    }
                    uapi::ctx_op::GET_STABLE_PSTATE | uapi::ctx_op::SET_STABLE_PSTATE => {
                        uapi::Ctx::answer(arg, 0, 0);
                    }
                    _ => return Err(Errno::EINVAL),
                }
                Ok(0)
            }
            cmd::BO_LIST => {
                let r = uapi::BoListRequest::decode(arg).map_err(|_| Errno::EINVAL)?;
                match r.operation {
                    uapi::bo_list_op::CREATE => {
                        let bos = bo_list_handles(cx, &r)?;
                        let id = self.with_file(&chip, cx.file_id(), |fs, c| {
                            let id = c.next_id;
                            c.next_id += 1;
                            fs.lists.insert(id, bos);
                            Ok(id)
                        })?;
                        uapi::BoListRequest::answer(arg, id);
                    }
                    uapi::bo_list_op::DESTROY => {
                        self.with_file(&chip, cx.file_id(), |fs, _| {
                            fs.lists.remove(&r.list_handle);
                            Ok(())
                        })?;
                        uapi::BoListRequest::answer(arg, 0);
                    }
                    uapi::bo_list_op::UPDATE => {
                        let bos = bo_list_handles(cx, &r)?;
                        self.with_file(&chip, cx.file_id(), |fs, _| {
                            fs.lists.insert(r.list_handle, bos);
                            Ok(())
                        })?;
                        uapi::BoListRequest::answer(arg, r.list_handle);
                    }
                    _ => return Err(Errno::EINVAL),
                }
                Ok(0)
            }
            cmd::GEM_VA => self.gem_va(cx, arg),
            cmd::CS => self.cs(cx, arg),
            cmd::WAIT_CS => self.wait_cs(cx, arg),
            cmd::GEM_WAIT_IDLE => {
                let (_, timeout) = uapi::gem_wait_idle(arg).map_err(|_| Errno::EINVAL)?;
                let start = sched::now_ns();
                let mut busy = false;
                // Every job on every engine.
                for engine in Engine::all() {
                    let seq = chip.last(engine);
                    while seq != 0 && !finished_at(&*chip, engine, seq) {
                        if sched::now_ns().saturating_sub(start) >= timeout {
                            busy = true;
                            break;
                        }
                        if sched::current().is_interrupted() {
                            return Err(Errno::EINTR);
                        }
                        self.hang_check(&chip, engine);
                        let left = timeout.saturating_sub(sched::now_ns().saturating_sub(start));
                        self.sleep_for(cx.sleepable(), &chip, engine, seq, left.min(50_000_000));
                    }
                }
                uapi::gem_wait_idle_answer(arg, busy);
                Ok(0)
            }
            cmd::GEM_METADATA => self.gem_metadata(cx, arg),
            // GEM_OP: the creation parameters (0), the preferred domains
            // (1: every buffer is system memory, so nothing changes), and
            // the list of mappings (2, not built).
            cmd::GEM_OP => {
                if arg.len() < 16 {
                    return Err(Errno::EINVAL);
                }
                let handle = u32::from_le_bytes([arg[0], arg[1], arg[2], arg[3]]);
                let op = u32::from_le_bytes([arg[4], arg[5], arg[6], arg[7]]);
                let user = u64::from_le_bytes([
                    arg[8], arg[9], arg[10], arg[11], arg[12], arg[13], arg[14], arg[15],
                ]);
                let gem = cx.gem(handle).ok_or(Errno::ENOENT)?;
                match op {
                    0 => {
                        let mut info = [0u8; 32];
                        info[0..8].copy_from_slice(&gem.size().to_le_bytes());
                        info[8..16].copy_from_slice(&4096u64.to_le_bytes());
                        // On a card, as it was asked for.
                        let block = block_of(&gem).filter(|_| chip.is_discrete());
                        let domain = block.map_or(uapi::domain::GTT, |_| uapi::domain::VRAM);
                        info[16..24].copy_from_slice(&domain.to_le_bytes());
                        if block.is_some_and(VramBlock::is_closed) {
                            info[24..32]
                                .copy_from_slice(&uapi::gem_flag::NO_CPU_ACCESS.to_le_bytes());
                        }
                        cx.copy_out(user, &info)?;
                        Ok(0)
                    }
                    1 => Ok(0),
                    _ => Err(Errno::EOPNOTSUPP),
                }
            }
            // Reserving a VMID for the compute runtime: nothing to do.
            cmd::VM => {
                arg.iter_mut().for_each(|b| *b = 0);
                Ok(0)
            }
            // User-mode queues need a firmware scheduler this hardware does not
            // have; the device information says so (a user-queue mask of 0), and
            // the requests are refused as not supported.
            n if is_user_queue(n) => Err(Errno::EOPNOTSUPP),
            _ => Err(Errno::ENOTTY),
        }
    }
}

impl<C: Chip> RenderApi for Render<C> {
    fn ioctl(&self, cx: &IoctlCx<'_>, nr: u8, arg: &mut [u8]) -> Result<usize, Errno> {
        let r = self.ioctl_inner(cx, nr, arg);
        if let (Err(e), Ok(chip)) = (&r, self.chip()) {
            // A refusal of a request that is not a submission or a wait
            // (those say their own).
            let n = nr - abi::drm::DRM_COMMAND_BASE;
            if n != cmd::CS && n != cmd::WAIT_CS {
                chip.log(format_args!("render: request {n:#x} refused: {e:?}"));
            }
        }
        r
    }

    fn shares_in_place(&self) -> bool {
        self.chip().is_ok_and(|c| c.shows())
    }

    fn file_closed(&self, file: u64) {
        let mut st = self.state.lock();
        if let Some(mut fs) = st.files.remove(&file) {
            unbind(&mut fs, &mut st.count, None);
            let last = fs.last;
            self.forget(|id| fs.contexts.contains_key(id));
            st.closing.push(fs);
            drop(st);
            self.retire(&last);
            if let Ok(chip) = self.chip() {
                self.reap(&chip);
            }
        }
    }
}

/// The completion of a job: the ring's fence word reaching its number.
struct JobFence<C: Chip> {
    chip: Weak<C>,
    render: Weak<Render<C>>,
    queue: Arc<sched::WaitQueue>,
    engine: Engine,
    seq: u32,
}

impl<C: Chip> drm::Fence for JobFence<C> {
    fn signaled(&self) -> bool {
        self.chip
            .upgrade()
            .is_none_or(|chip| finished_at(&*chip, self.engine, self.seq))
    }

    fn wait(&self, s: &sched::Sleepable, ns: u64) -> bool {
        // A job that never finishes is found here too: the ring is reset.
        if let (Some(r), Some(chip)) = (self.render.upgrade(), self.chip.upgrade()) {
            r.hang_check(&chip, self.engine);
        }
        bus::manager().wait_timeout(s, &self.queue, &mut || self.signaled(), ns)
    }

    fn register(&self, w: &Arc<dyn vfs::event::Wake>) {
        if let Some(r) = self.render.upgrade() {
            r.add_waker(w, self.engine);
        }
    }

    /// A waiter needs this job by a time. The engine runs at the power
    /// firmware's automatic clock, which is its top clock under load, so
    /// there is no clock to raise; the hint is counted (`render` sysctl).
    fn set_deadline(&self, ns: u64) {
        if let Some(r) = self.render.upgrade() {
            r.deadline_hints.fetch_add(1, Ordering::Relaxed);
            r.latest_deadline
                .store(ns, core::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// Whether job `seq` of `engine` has finished: its fence word has reached it.
fn finished_at<C: Chip>(chip: &C, engine: Engine, seq: u32) -> bool {
    chip.finished(engine)
        .is_none_or(|f| f.wrapping_sub(seq) < 0x8000_0000)
}

/// Gives up the compute queues a file's contexts were bound to: those of
/// context `ctx`, or all of them.
fn unbind<C: Chip>(fs: &mut FileState<C>, c: &mut Counters, ctx: Option<u32>) {
    let gone: Vec<(u32, u8)> = fs
        .queues
        .keys()
        .filter(|(id, _)| ctx.is_none_or(|x| x == *id))
        .copied()
        .collect();
    for k in gone {
        if let Some(q) = fs.queues.remove(&k) {
            let n = &mut c.bound[usize::from(q)];
            *n = n.saturating_sub(1);
        }
    }
}

/// What the interface reads while it runs.
struct LiveState<'a, C: Chip> {
    chip: &'a C,
    vram_used: u64,
    visible_used: u64,
    gtt_used: u64,
}

impl<C: Chip> Live for LiveState<'_, C> {
    fn vram_usage(&self) -> u64 {
        self.vram_used
    }

    fn visible_usage(&self) -> u64 {
        self.visible_used
    }

    fn gtt_usage(&self) -> u64 {
        self.gtt_used
    }

    fn timestamp(&self) -> u64 {
        self.chip.timestamp()
    }

    fn read_register(&self, index: u32) -> Option<u32> {
        self.chip.read_register(index)
    }
}

/// The buffer handles a buffer list request names (entries of at least 8
/// bytes: the handle, then the priority).
fn bo_list_handles(cx: &IoctlCx<'_>, r: &uapi::BoListRequest) -> Result<Vec<u32>, Errno> {
    if r.count == 0 {
        return Ok(Vec::new());
    }
    if r.count > 4096 || r.entry_size < 8 || r.entry_size > 64 {
        return Err(Errno::EINVAL);
    }
    let size = r.entry_size as usize;
    let mut raw = alloc::vec![0u8; r.count as usize * size];
    cx.copy_in(&mut raw, r.entries)?;
    Ok(raw
        .chunks_exact(size)
        .filter_map(|e| uapi::bo_list_entry(e, 0).map(|(h, _)| h))
        .collect())
}

/// The (handle, point) pairs of a timeline chunk: 16 bytes each (the handle,
/// flags, the 64-bit point).
fn timeline_entries(data: &[u8]) -> impl Iterator<Item = (u32, u64)> + '_ {
    data.as_chunks::<16>().0.iter().map(|e| {
        (
            u32::from_le_bytes([e[0], e[1], e[2], e[3]]),
            u64::from_le_bytes([e[8], e[9], e[10], e[11], e[12], e[13], e[14], e[15]]),
        )
    })
}

/// How long a submission waits for the fences it depends on, in
/// nanoseconds.
const DEPENDENCY_WAIT_NS: u64 = 10_000_000_000;

/// Waits for the fences a job depends on that are not this driver's own
/// ordering: the objects it waits on, and the fences other programs put on
/// its buffers (imported sync files).
fn wait_dependencies(
    cx: &IoctlCx<'_>,
    objects: &[(u32, u64)],
    bos: &[Arc<drm::gem::Gem>],
    engine: Engine,
) -> Result<(), Errno> {
    let mut fences: Vec<Arc<dyn drm::Fence>> = Vec::new();
    for (h, point) in objects {
        let slot = cx.syncobj(*h).ok_or(Errno::ENOENT)?;
        // An object with nothing at the point is an error, as for the
        // reference: a dependency that was never submitted cannot be waited
        // for.
        fences.push(slot.find(*point)?.ok_or(Errno::EINVAL)?);
    }
    for g in bos {
        fences.extend(
            g.reservation()
                .lock()
                .blocking(true, Some(u32::try_from(engine.index()).unwrap_or(0))),
        );
    }
    let start = sched::now_ns();
    for f in fences {
        while !f.signaled() {
            if sched::now_ns().saturating_sub(start) > DEPENDENCY_WAIT_NS {
                return Err(Errno::ETIMEDOUT);
            }
            if sched::current().is_interrupted() {
                return Err(Errno::EINTR);
            }
            let _ = f.wait(cx.sleepable(), 20_000_000);
        }
    }
    Ok(())
}

/// The card: a render node and no display.
pub(crate) struct RenderCard<C: Chip>(pub(crate) Arc<Render<C>>);

impl<C: Chip> drm::DrmDriver for RenderCard<C> {
    fn info(&self) -> drm::DriverInfo {
        amd_kms::RENDER_DRIVER
    }

    fn render(&self) -> bool {
        true
    }

    fn ioctl_cx(&self, cx: &IoctlCx<'_>, nr: u8, arg: &mut [u8]) -> Result<usize, Errno> {
        self.0.ioctl(cx, nr, arg)
    }

    fn move_to_share(
        &self,
        cx: &IoctlCx<'_>,
        gem: &Arc<drm::gem::Gem>,
    ) -> Result<Arc<drm::gem::Gem>, Errno> {
        self.0.move_to_share(cx, gem)
    }

    fn file_closed(&self, file: u64) {
        self.0.file_closed(file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_job_that_hangs_is_to_blame_and_not_those_behind_it() {
        let mut jobs = Ledger::default();
        assert_eq!(jobs.running(0), None);
        jobs.add(1, 10, Some(0));
        jobs.add(2, 11, Some(1));
        // Noted out of turn, by two submitters at once.
        jobs.add(4, 13, Some(1));
        jobs.add(3, 12, Some(1));
        assert_eq!(jobs.running(1), Some(11));
        assert_eq!(jobs.running(2), Some(12));
        assert_eq!(jobs.running(4), None, "all have finished");
        // The driver's own work is no client's, and hides who comes after.
        jobs.add(5, 0, Some(4));
        jobs.add(6, 14, Some(4));
        assert_eq!(jobs.jobs.len(), 2, "what has finished is not kept");
        assert_eq!(jobs.running(4), None);
        assert_eq!(jobs.running(5), Some(14));
        // The numbers wrap around.
        let mut jobs = Ledger::default();
        jobs.add(u32::MAX, 20, Some(u32::MAX - 1));
        jobs.add(0, 21, Some(u32::MAX - 1));
        assert_eq!(jobs.running(u32::MAX - 1), Some(20));
        assert_eq!(jobs.running(u32::MAX), Some(21));
    }

    #[test]
    fn a_reset_cuts_short_the_jobs_that_had_not_finished() {
        let mut jobs = Ledger::default();
        for (seq, context) in [(1, 10), (2, 11), (3, 0), (4, 12), (5, 11)] {
            assert!(!jobs.add(seq, context, Some(0)));
        }
        // Job 1 had finished. The driver's own is no context's.
        assert_eq!(jobs.cut(1, 6), [11, 12, 11]);
        // Given before the reset, noted during it or after.
        assert!(jobs.add(6, 13, None));
        assert!(!jobs.add(7, 14, Some(6)));
        // Nothing was unfinished.
        assert!(jobs.cut(7, 7).is_empty());
        assert!(!jobs.add(8, 15, Some(7)));
        // The numbers wrap around.
        let mut jobs = Ledger::default();
        jobs.add(u32::MAX, 20, None);
        jobs.add(0, 21, None);
        jobs.add(1, 22, None);
        assert_eq!(jobs.cut(u32::MAX, 0), [21]);
    }

    #[test]
    fn a_reset_ends_the_guilty_context_and_a_loss_every_one_before_it() {
        use uapi::ctx_op::{STATE_GUILTY, STATE_RESET, STATE_VRAM_LOST};
        let made = Past {
            resets: 3,
            losses: 1,
        };
        assert_eq!(
            (made.told(made, false), made.may_submit(made, false)),
            (0, Ok(()))
        );
        // A ring was reset: the others go on.
        let ring = Past { resets: 4, ..made };
        assert_eq!(made.told(ring, false), STATE_RESET);
        assert_eq!(made.may_submit(ring, false), Ok(()));
        assert_eq!(made.told(ring, true), STATE_RESET | STATE_GUILTY);
        assert_eq!(made.may_submit(ring, true), Err(Errno::ECANCELED));
        // Video memory was lost: all of them end, and one made since does not.
        let lost = Past {
            resets: 5,
            losses: 2,
        };
        assert_eq!(made.told(lost, false), STATE_RESET | STATE_VRAM_LOST);
        assert_eq!(made.may_submit(lost, false), Err(Errno::ECANCELED));
        assert_eq!(lost.may_submit(lost, false), Ok(()));
    }

    #[test]
    fn a_job_is_named_by_its_engine_and_handle() {
        let gfx = job_of(uapi::ip::GFX, 0, 7).unwrap();
        assert!(matches!(gfx, Some((Engine::Gfx, 7))));
        // A compute handle says which queue the job went to, whatever ring
        // the client named.
        let c = job_of(uapi::ip::COMPUTE, 0, compute_handle(3, 9)).unwrap();
        assert!(matches!(c, Some((Engine::Compute(3), 9))));
        // Handle 0 is no job.
        assert!(job_of(uapi::ip::GFX, 0, 0).unwrap().is_none());
        // No such engine, ring or queue.
        assert!(job_of(99, 0, 1).is_err());
        assert!(job_of(uapi::ip::GFX, 1, 1).is_err());
        assert!(job_of(uapi::ip::COMPUTE, 0, 200 << 32 | 1).is_err());
        assert!(job_of(uapi::ip::COMPUTE, 0, u64::MAX).is_err());
    }

    #[test]
    fn memory_put_aside_waits_for_every_engine_that_used_it() {
        let mut after = [0; ENGINES];
        let mut finished = [0; ENGINES];
        assert!(all_passed(&after, &finished), "used by no job");
        after[0] = 5;
        after[2] = 8;
        finished[0] = 5;
        finished[2] = 7;
        assert!(!all_passed(&after, &finished));
        finished[2] = 8;
        assert!(all_passed(&after, &finished));
        // The numbers wrap around.
        after[0] = u32::MAX;
        finished[0] = 2;
        assert!(all_passed(&after, &finished));
        after[0] = 2;
        finished[0] = u32::MAX;
        assert!(!all_passed(&after, &finished));
    }

    #[test]
    fn an_address_means_its_low_48_bits_when_the_top_16_repeat_bit_47() {
        // The low half is itself.
        assert_eq!(canonical(0x1000), Some(0x1000));
        assert_eq!(canonical(0x7fff_ffff_ffff), Some(0x7fff_ffff_ffff));
        // The high half, written with the top bits set, is the same address
        // without them.
        assert_eq!(canonical(0xffff_8001_0001_0000), Some(0x8001_0001_0000));
        // An address whose top bits do not repeat bit 47 means nothing.
        assert_eq!(canonical(0x0001_0000_0000_0000), None);
        assert_eq!(canonical(0x8000_0000_0000_0000), None);
        assert_eq!(canonical(0xffff_0000_0000_0000), None);
    }

    #[test]
    fn every_engine_has_a_place_of_its_own() {
        let mut places: Vec<_> = Engine::all().map(Engine::index).collect();
        assert_eq!(places[..2], [0, 1], "graphics, then DMA");
        places.sort_unstable();
        assert!(places.into_iter().eq(0..ENGINES));
    }

    #[test]
    fn a_submission_names_its_engine_by_ip_type_and_ring() {
        assert_eq!(Engine::new(uapi::ip::GFX, 0), Some(Engine::Gfx));
        assert_eq!(Engine::new(uapi::ip::DMA, 0), Some(Engine::Dma(0)));
        assert_eq!(Engine::new(uapi::ip::COMPUTE, 3), Some(Engine::Compute(3)));
        // Rings that are not offered, and engines that do not exist.
        assert_eq!(Engine::new(uapi::ip::GFX, 1), None);
        assert_eq!(Engine::new(uapi::ip::DMA, 1), Some(Engine::Dma(1)));
        assert_eq!(Engine::new(uapi::ip::DMA, 2), None);
        assert_eq!(Engine::new(uapi::ip::COMPUTE, 4), None);
        assert_eq!(Engine::new(7, 0), None);
    }

    #[test]
    fn no_client_is_given_a_pipes_second_queue() {
        let mut bound = [0u32; COMPUTE_QUEUES];
        // However loaded a slot's queue is, and with all eight answering.
        bound[1] = 5;
        for slot in 0..4 {
            assert_eq!(choose_queue(slot, &bound, 8), slot);
        }
    }

    #[test]
    fn a_compute_handle_keeps_its_queue_and_orders_by_number() {
        assert_eq!(compute_handle(0, 7), 7);
        assert_eq!(compute_handle(5, 7), (5 << 32) | 7);
        // One queue's handles only grow, which is what a client's fence word
        // needs.
        assert!(compute_handle(5, 8) > compute_handle(5, 7));
        assert_eq!(compute_handle(5, 7) >> 32, 5);
        assert_eq!(compute_handle(5, 7) & 0xffff_ffff, 7);
    }

    #[test]
    fn the_user_queue_requests_are_recognised_and_nothing_else_is() {
        assert!(is_user_queue(0x16) && is_user_queue(0x17) && is_user_queue(0x18));
        for nr in [0x00, 0x04, 0x13, 0x14, 0x15, 0x19, 0x40] {
            assert!(!is_user_queue(nr), "{nr:#x}");
        }
    }
}
