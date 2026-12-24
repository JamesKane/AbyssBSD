// SPDX-License-Identifier: BSD-2-Clause
//! A context: a ring of jobs, done one after the other, and what an engine
//! keeps of it while others run.

use alloc::collections::VecDeque;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::ops::Range;
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use abi::errno::Errno;
use drm::Fence;
use i915::commands::{Job, Work};
use i915::context::{self, STATE, Start, Words};
use i915::engine::Engine;
use i915::queue::{Progress, done};
use sched::Sleepable;
use sched::lock::{LockClass, Mutex};
use vfs::event::Wake;

use super::Gt;
use super::memory::{AddressSpace, Shared};

const RING_PAGES: usize = 4;
pub(super) const RING_BYTES: u32 = 4 * 4096;
/// An engine must not see a full ring as an empty one, nor the end in the
/// cache line it reads from.
const GAP: u32 = 64;
/// A context that hangs an engine so often in so short a time gets no more of
/// it.
const HANGS: usize = 3;
const HANGS_NS: u64 = 120_000_000_000;

/// What a context's jobs keep of it.
#[derive(Debug)]
pub(super) struct Seat {
    /// The page with the number of its last job done, in word 0.
    page: Shared,
    pub(super) engine: Engine,
    /// Its place in the engine's queue, changed under the lock of the engine's state.
    pub(super) slot: AtomicUsize,
}

impl Seat {
    fn stored(&self) -> u32 {
        self.page.get(0)
    }

    /// The number of the ring for [`Fence::is_ordered_in`]: where this is, for its fences keep it.
    fn ring(self: &Arc<Self>) -> usize {
        Arc::as_ptr(self).addr()
    }
}

/// A job's end.
#[derive(Debug)]
pub(crate) struct JobFence {
    seat: Arc<Seat>,
    number: u32,
    /// 0, or why it was not done.
    error: AtomicI32,
    gt: Weak<Gt>,
}

impl JobFence {
    fn fail(&self, why: Errno) {
        // Release: whoever sees the job's end sees why.
        self.error.store(why.get(), Ordering::Release);
    }

    pub(super) fn has_begun(&self) -> bool {
        self.seat.stored() == self.number.wrapping_sub(1)
    }
}

impl Fence for JobFence {
    fn is_ordered_in(&self, ring: usize) -> bool {
        self.seat.ring() == ring
    }

    fn raise(&self, priority: i32) {
        if let Some(gt) = self.gt.upgrade() {
            gt.raise(&self.seat, self.number, priority);
        }
    }

    fn signaled(&self) -> bool {
        let done = done(self.seat.stored(), self.number);
        // What the job wrote is read after this.
        hal::dma::read_barrier();
        done
    }

    fn outcome(&self) -> Option<Result<(), Errno>> {
        self.signaled()
            .then(|| match self.error.load(Ordering::Acquire) {
                0 => Ok(()),
                e => Err(Errno::from_raw(e).unwrap_or(Errno::EIO)),
            })
    }

    fn wait(&self, s: &Sleepable, ns: u64) -> bool {
        match self.gt.upgrade() {
            Some(gt) => {
                gt.hurry(self);
                bus::manager().wait_timeout(s, &gt.done, &mut || self.signaled(), ns)
            }
            None => self.signaled(),
        }
    }

    fn wait_interruptible(&self, s: &Sleepable, ns: u64) -> Result<bool, sched::Interrupted> {
        match self.gt.upgrade() {
            Some(gt) => {
                gt.hurry(self);
                drm::wait_interruptible(s, &gt.done, &mut || self.signaled(), ns)
            }
            None => Ok(self.signaled()),
        }
    }

    fn register(&self, w: &Arc<dyn Wake>) {
        if let Some(gt) = self.gt.upgrade() {
            gt.wakers.lock().push(Arc::clone(w));
            // It may have ended before this one was among them.
            if self.signaled() {
                gt.wake();
            }
        }
    }
}

/// What a program is told of its context's hangs, and what it chose.
#[derive(Debug)]
pub(crate) struct Record {
    /// Jobs of it that hung, and jobs that others' hangs took.
    pub(crate) hung: AtomicU32,
    pub(crate) harmed: AtomicU32,
    /// It goes on after a hang; else the first one is its last.
    pub(crate) recovers: AtomicBool,
    /// Too many hangs are its end.
    pub(crate) bannable: AtomicBool,
    /// Its jobs are to be done though their program is gone.
    pub(crate) persists: AtomicBool,
}

impl Default for Record {
    fn default() -> Self {
        Self {
            hung: AtomicU32::new(0),
            harmed: AtomicU32::new(0),
            recovers: AtomicBool::new(true),
            bannable: AtomicBool::new(true),
            persists: AtomicBool::new(true),
        }
    }
}

/// A job in the ring; the numbers are bytes there.
#[derive(Debug)]
struct Entry {
    fence: Arc<JobFence>,
    start: u32,
    work: Range<u32>,
    end: u32,
}

struct Held {
    waits_for: Vec<Arc<dyn Fence>>,
    end: End,
}

impl core::fmt::Debug for Held {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Held({:?} for {})", self.end, self.waits_for.len())
    }
}

/// Where a job ends in the ring, for the engine's queue.
#[derive(Clone, Copy, Debug)]
pub(super) struct End {
    pub(super) number: u32,
    pub(super) end: u32,
    pub(super) spare: u32,
}

#[derive(Debug)]
struct Ring {
    /// Where the next job goes.
    tail: u32,
    /// Up to here the engine is through.
    through: u32,
    /// The last job's number. They go by twos, for a job stores the one
    /// before its own when it begins.
    last: u32,
    jobs: VecDeque<Entry>,
    /// Of those, the ones the engine does not know of, for each waits for
    /// others' work or comes after one that does.
    held: VecDeque<Held>,
    /// When it hung.
    hangs: Vec<u64>,
}

impl Ring {
    fn forget_done(&mut self, stored: u32) {
        while let Some(r) = self.jobs.front()
            && done(stored, r.fence.number)
        {
            self.through = r.end;
            self.jobs.pop_front();
        }
    }

    /// Where `bytes` fit in one piece.
    fn room(&self, bytes: u32) -> Option<u32> {
        let used = self.tail.wrapping_sub(self.through) % RING_BYTES;
        let free = RING_BYTES.saturating_sub(used + GAP);
        if self.tail + bytes <= RING_BYTES {
            (bytes <= free).then_some(self.tail)
        } else {
            (RING_BYTES - self.tail + bytes <= free).then_some(0)
        }
    }
}

/// Before the engine's state, which is a spin lock.
static RING_LOCK: LockClass = LockClass::new("i915 ring", 412);

#[derive(Debug)]
pub(crate) struct Context {
    pub(super) engine: Engine,
    /// For the engine, to tell contexts apart.
    number: u32,
    image: Shared,
    ring: Shared,
    pub(super) seat: Arc<Seat>,
    space: Arc<AddressSpace>,
    state: Mutex<Ring>,
    pub(super) banned: AtomicBool,
    pub(crate) record: Arc<Record>,
    /// A job is held back.
    pub(super) holds: AtomicBool,
    /// Nobody will add to it.
    pub(super) closed: AtomicBool,
    /// The number stored when the worker last looked, and for how long the
    /// engine has been at the job after it.
    seen: AtomicU32,
    pub(super) ran_ns: AtomicU64,
}

impl Progress for Context {
    fn stored(&self) -> u32 {
        self.seat.stored()
    }
}

impl Context {
    pub(super) fn new(
        gt: &Gt,
        engine: Engine,
        number: u32,
        space: Arc<AddressSpace>,
        record: Arc<Record>,
    ) -> Result<Arc<Self>, Errno> {
        let shared = |pages| Shared::new(&gt.tag, &gt.global, pages);
        let c = Self {
            engine,
            number,
            image: shared(engine.image_pages())?,
            ring: shared(RING_PAGES)?,
            seat: Arc::new(Seat {
                page: shared(1)?,
                engine,
                slot: AtomicUsize::new(usize::MAX),
            }),
            space,
            state: Mutex::new(
                &RING_LOCK,
                Ring {
                    tail: 0,
                    through: 0,
                    last: 0,
                    jobs: VecDeque::new(),
                    held: VecDeque::new(),
                    hangs: Vec::new(),
                },
            ),
            banned: AtomicBool::new(false),
            record,
            holds: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            seen: AtomicU32::new(0),
            ran_ns: AtomicU64::new(0),
        };
        c.renew(gt, true);
        Ok(Arc::new(c))
    }

    /// Writes the registers into the image, and all the rest from the engine's
    /// default one if `whole`.
    fn renew(&self, gt: &Gt, whole: bool) {
        let default = gt.unit(self.engine).default.get();
        if let Some(d) = default.filter(|_| whole) {
            self.image.put_all(STATE, d);
        }
        let start = Start {
            ring: self.ring.address(),
            ring_bytes: RING_BYTES,
            root: self.space.root(),
            indirect: (self.engine == Engine::Render).then(|| gt.at_each_switch()),
            power: gt.shape.power(),
        };
        context::prepare(&self.image, self.engine, &start, default.is_none());
    }

    /// The image without the hardware's page, once the engine has saved it.
    pub(super) fn saved(&self) -> Option<Vec<u32>> {
        const HEAD: usize = STATE + 5;
        const TAIL: usize = STATE + 7;
        let through = self.image.get(HEAD) == self.image.get(TAIL) && self.image.get(TAIL) != 0;
        through.then(|| {
            (STATE..self.image.words())
                .map(|n| self.image.get(n))
                .collect()
        })
    }

    /// The fences of its jobs are ordered in this.
    pub(super) fn ring_number(&self) -> usize {
        self.seat.ring()
    }

    pub(super) fn set_tail(&self, tail: u32) {
        context::set_tail(&self.image, tail);
    }

    pub(super) fn descriptor(&self, reload: bool) -> u64 {
        context::descriptor(self.image.address(), self.number, reload)
    }

    /// Puts a job into the ring, when there is room, and gives it to `publish`,
    /// or holds it until all it `waits_for` is done.
    pub(super) fn add(
        &self,
        s: &Sleepable,
        gt: &Arc<Gt>,
        work: &Work,
        waits_for: Vec<Arc<dyn Fence>>,
        patient: bool,
        publish: impl FnOnce(End),
    ) -> Result<Arc<JobFence>, Errno> {
        /// Seconds; a hang is over by then.
        const PATIENCE: u32 = 30;
        for _ in 0..PATIENCE {
            let mut ring = self.state.lock(s);
            if self.banned.load(Ordering::Acquire) {
                return Err(Errno::EIO);
            }
            ring.forget_done(self.stored());
            let number = ring.last.wrapping_add(2);
            let job = i915::commands::job(self.engine, work, self.seat.page.address(), number);
            let bytes = u32::try_from(job.words.len() * 4).map_err(|_| Errno::EINVAL)?;
            if bytes > RING_BYTES / 2 {
                return Err(Errno::EINVAL);
            }
            if let Some(start) = ring.room(bytes) {
                let (fence, end) = self.write(&mut ring, gt, &job, start, number);
                // In the ring's order, so under its lock.
                if waits_for.is_empty() && ring.held.is_empty() {
                    publish(end);
                } else {
                    ring.held.push_back(Held { waits_for, end });
                    self.holds.store(true, Ordering::Release);
                }
                return Ok(fence);
            }
            if !patient {
                return Err(Errno::EAGAIN);
            }
            let first = ring.jobs.front().map(|r| Arc::clone(&r.fence));
            drop(ring);
            if let Some(f) = first {
                f.wait_interruptible(s, 1_000_000_000)
                    .map_err(|_| Errno::EINTR)?;
            }
        }
        Err(Errno::EBUSY)
    }

    /// Gives `publish` the held jobs that need not wait any more. What they
    /// wait for ends by itself, if by a time limit, so a closed context's jobs
    /// are done too.
    pub(super) fn release(&self, s: &Sleepable, mut publish: impl FnMut(End)) {
        let mut ring = self.state.lock(s);
        let ring = &mut *ring;
        while let Some(h) = ring.held.front_mut() {
            h.waits_for.retain(|f| !f.signaled());
            if !h.waits_for.is_empty() {
                return;
            }
            publish(h.end);
            ring.held.pop_front();
        }
        self.holds.store(false, Ordering::Release);
    }

    /// What its held jobs wait for is as important as they are.
    pub(super) fn pass_on(&self, s: &Sleepable, priority: i32) {
        let ring = self.state.lock(s);
        let all = ring.held.iter().flat_map(|h| &h.waits_for);
        all.filter(|f| !f.signaled())
            .for_each(|f| f.raise(priority));
    }

    fn write(
        &self,
        r: &mut Ring,
        gt: &Arc<Gt>,
        job: &Job,
        start: u32,
        number: u32,
    ) -> (Arc<JobFence>, End) {
        if start != r.tail {
            self.blank(r.tail..RING_BYTES);
        }
        self.ring.put_all(start as usize / 4, &job.words);
        let fence = Arc::new(JobFence {
            seat: Arc::clone(&self.seat),
            number,
            error: AtomicI32::new(0),
            gt: Arc::downgrade(gt),
        });
        let end = start + job.end;
        r.jobs.push_back(Entry {
            fence: Arc::clone(&fence),
            start,
            work: start + job.work.start..start + job.work.end,
            end,
        });
        r.last = number;
        r.tail = (end + i915::commands::SPARE) % RING_BYTES;
        let spare = r.tail;
        (fence, End { number, end, spare })
    }

    /// Nobody waits for its jobs, and they are not to be done for nobody.
    pub(super) fn is_unwanted(&self) -> bool {
        self.closed.load(Ordering::Acquire) && !self.record.persists.load(Ordering::Relaxed)
    }

    /// Has the engine do nothing there.
    fn blank(&self, bytes: Range<u32>) {
        for n in bytes.start / 4..bytes.end / 4 {
            self.ring.put(n as usize, i915::commands::NOTHING);
        }
    }

    /// The engine was reset while it ran this context. The job it was at is
    /// done over, or left out when it is the one at fault: whoever waits for
    /// it learns that. Whether it was.
    pub(super) fn reset(&self, s: &Sleepable, gt: &Gt, at_fault: bool) -> bool {
        let mut ring = self.state.lock(s);
        ring.forget_done(self.stored());
        let hung = at_fault && ring.jobs.front().is_some_and(|r| r.fence.has_begun());
        if hung {
            let now = gt.io.0.now_ns();
            ring.hangs.retain(|t| now.saturating_sub(*t) < HANGS_NS);
            ring.hangs.push(now);
            self.record.hung.fetch_add(1, Ordering::Relaxed);
            let often = ring.hangs.len() >= HANGS;
            let ban = (often && self.record.bannable.load(Ordering::Relaxed))
                || !self.record.recovers.load(Ordering::Relaxed)
                || self.is_unwanted();
            if ban {
                self.banned.store(true, Ordering::Release);
            }
            let all = if ban { ring.jobs.len() } else { 1 };
            for r in ring.jobs.iter().take(all) {
                self.blank(r.work.clone());
                r.fence.fail(Errno::EIO);
            }
        }
        if !at_fault && !ring.jobs.is_empty() {
            self.record.harmed.fetch_add(1, Ordering::Relaxed);
        }
        // What it had set up went with the job.
        self.renew(gt, hung);
        let head = ring.jobs.front().map_or(ring.tail, |r| r.start);
        context::rewind(&self.image, head);
        hung
    }

    /// All engines were reset, to have done with all jobs: each ends, undone.
    pub(super) fn drop_jobs(&self, s: &Sleepable, gt: &Gt) {
        let mut ring = self.state.lock(s);
        ring.forget_done(self.stored());
        for r in &ring.jobs {
            self.blank(r.work.clone());
            r.fence.fail(Errno::EIO);
        }
        for h in &mut ring.held {
            h.waits_for.clear();
        }
        self.renew(gt, true);
        let head = ring.jobs.front().map_or(ring.tail, |r| r.start);
        context::rewind(&self.image, head);
    }

    /// The engine does not come back, or not to this one: every job ends, undone.
    pub(super) fn give_up(&self, s: &Sleepable) {
        let mut ring = self.state.lock(s);
        self.banned.store(true, Ordering::Release);
        ring.forget_done(self.stored());
        for r in ring.jobs.drain(..) {
            r.fence.fail(Errno::EIO);
        }
        let held = core::mem::take(&mut ring.held);
        self.holds.store(false, Ordering::Release);
        self.seat.page.put(0, ring.last);
        drop(ring);
        drop(held);
    }

    /// The worker sees the engine at it, for `ns` more. How long it has been
    /// at the same job.
    pub(super) fn ran(&self, ns: u64) -> u64 {
        let now = self.stored();
        // Relaxed: only the worker uses them.
        if self.seen.swap(now, Ordering::Relaxed) != now {
            self.ran_ns.store(0, Ordering::Relaxed);
            return 0;
        }
        self.ran_ns.fetch_add(ns, Ordering::Relaxed) + ns
    }
}

/// The right to give a context jobs. It is freed after the last one is done.
#[derive(Debug)]
pub(crate) struct Handle {
    pub(super) context: Arc<Context>,
    pub(super) gt: Arc<Gt>,
}

impl Handle {
    /// Gives the engine another job for this context.
    ///
    /// # Errors
    ///
    /// `EIO` when it has hung the engine too often or the engine is lost,
    /// `EINVAL` for one that is too long.
    pub(crate) fn submit(&self, s: &Sleepable, work: &Work) -> Result<Arc<JobFence>, Errno> {
        self.gt.submit(s, &self.context, work, Vec::new(), true)
    }

    /// As [`Handle::submit`], after all it `waits_for`.
    ///
    /// # Errors
    ///
    /// As there; `EAGAIN` when there is no room for it now, if not `patient`.
    pub(crate) fn submit_after(
        &self,
        s: &Sleepable,
        work: &Work,
        waits_for: Vec<Arc<dyn Fence>>,
        patient: bool,
    ) -> Result<Arc<JobFence>, Errno> {
        self.gt.submit(s, &self.context, work, waits_for, patient)
    }

    pub(crate) fn engine(&self) -> Engine {
        self.context.engine
    }

    /// Tells its context from all others of the card.
    pub(crate) fn number(&self) -> u32 {
        self.context.number
    }

    pub(crate) fn set_priority(&self, priority: i32) {
        self.gt.set_priority(&self.context, priority);
    }

    pub(crate) fn is_banned(&self) -> bool {
        self.context.banned.load(Ordering::Acquire)
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // First, or the thread would not look for it.
        let u = self.gt.unit(self.context.engine);
        u.closing.fetch_add(1, Ordering::AcqRel);
        self.context.closed.store(true, Ordering::Release);
        self.gt.ring_bell();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_in_a_ring() {
        let mut r = Ring {
            tail: 0,
            through: 0,
            last: 0,
            jobs: VecDeque::new(),
            held: VecDeque::new(),
            hangs: Vec::new(),
        };
        assert_eq!(r.room(RING_BYTES - GAP), Some(0));
        assert_eq!(r.room(RING_BYTES - GAP + 8), None);
        r.tail = 12_000;
        assert_eq!(r.room(RING_BYTES - 12_000 - GAP), Some(12_000));
        // Past the end it goes to the start, if the engine is far enough.
        assert_eq!(r.room(8000), None);
        r.through = 8064;
        assert_eq!(r.room(8000), Some(0));
        assert_eq!(r.room(8008), None);
        (r.tail, r.through) = (100, 164);
        assert_eq!(r.room(8), None);
    }
}
