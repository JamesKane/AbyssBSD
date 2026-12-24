// SPDX-License-Identifier: BSD-2-Clause
//! A context: a ring of jobs, done one after the other, and what an engine
//! keeps of it while others run.

use alloc::collections::VecDeque;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::ops::Range;
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use abi::errno::Errno;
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

/// The page with the number of the context's last job done, in word 0.
#[derive(Debug)]
pub(super) struct Seat(pub(super) Shared);

impl Seat {
    fn stored(&self) -> u32 {
        self.0.get(0)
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

    fn has_begun(&self) -> bool {
        self.seat.stored() == self.number.wrapping_sub(1)
    }
}

impl drm::Fence for JobFence {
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
            Some(gt) => bus::manager().wait_timeout(s, &gt.done, &mut || self.signaled(), ns),
            None => self.signaled(),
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

/// A job in the ring; the numbers are bytes there.
#[derive(Debug)]
struct Record {
    fence: Arc<JobFence>,
    start: u32,
    work: Range<u32>,
    end: u32,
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
    jobs: VecDeque<Record>,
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
    pub(super) slot: AtomicUsize,
    image: Shared,
    ring: Shared,
    seat: Arc<Seat>,
    space: Arc<AddressSpace>,
    state: Mutex<Ring>,
    pub(super) banned: AtomicBool,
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

/// A job's place in the ring, for the engine's queue.
pub(super) struct Added {
    pub(super) fence: Arc<JobFence>,
    pub(super) number: u32,
    pub(super) end: u32,
    pub(super) spare: u32,
}

impl Context {
    pub(super) fn new(
        gt: &Gt,
        engine: Engine,
        number: u32,
        space: Arc<AddressSpace>,
    ) -> Result<Arc<Self>, Errno> {
        let shared = |pages| Shared::new(&gt.tag, &gt.global, pages);
        let c = Self {
            engine,
            number,
            slot: AtomicUsize::new(usize::MAX),
            image: shared(engine.image_pages())?,
            ring: shared(RING_PAGES)?,
            seat: Arc::new(Seat(shared(1)?)),
            space,
            state: Mutex::new(
                &RING_LOCK,
                Ring {
                    tail: 0,
                    through: 0,
                    last: 0,
                    jobs: VecDeque::new(),
                    hangs: Vec::new(),
                },
            ),
            banned: AtomicBool::new(false),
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

    pub(super) fn set_tail(&self, tail: u32) {
        context::set_tail(&self.image, tail);
    }

    pub(super) fn descriptor(&self, reload: bool) -> u64 {
        context::descriptor(self.image.address(), self.number, reload)
    }

    /// Puts a job into the ring, when there is room.
    pub(super) fn add(&self, s: &Sleepable, gt: &Arc<Gt>, work: &Work) -> Result<Added, Errno> {
        loop {
            let mut ring = self.state.lock(s);
            if self.banned.load(Ordering::Acquire) {
                return Err(Errno::EIO);
            }
            ring.forget_done(self.stored());
            let number = ring.last.wrapping_add(2);
            let job = i915::commands::job(self.engine, work, self.seat.0.address(), number);
            let bytes = u32::try_from(job.words.len() * 4).map_err(|_| Errno::EINVAL)?;
            if bytes > RING_BYTES / 2 {
                return Err(Errno::EINVAL);
            }
            if let Some(start) = ring.room(bytes) {
                return Ok(self.write(&mut ring, gt, &job, start, number));
            }
            let first = ring.jobs.front().map(|r| Arc::clone(&r.fence));
            drop(ring);
            if let Some(f) = first {
                drm::Fence::wait(&*f, s, 1_000_000_000);
            }
        }
    }

    fn write(&self, r: &mut Ring, gt: &Arc<Gt>, job: &Job, start: u32, number: u32) -> Added {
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
        r.jobs.push_back(Record {
            fence: Arc::clone(&fence),
            start,
            work: start + job.work.start..start + job.work.end,
            end,
        });
        r.last = number;
        r.tail = (end + i915::commands::SPARE) % RING_BYTES;
        Added {
            fence,
            number,
            end,
            spare: r.tail,
        }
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
            let ban = ring.hangs.len() >= HANGS;
            if ban {
                self.banned.store(true, Ordering::Release);
            }
            let all = if ban { ring.jobs.len() } else { 1 };
            for r in ring.jobs.iter().take(all) {
                self.blank(r.work.clone());
                r.fence.fail(Errno::EIO);
            }
        }
        // What it had set up went with the job.
        self.renew(gt, hung);
        let head = ring.jobs.front().map_or(ring.tail, |r| r.start);
        context::rewind(&self.image, head);
        hung
    }

    /// The engine does not come back: every job ends, undone.
    pub(super) fn give_up(&self, s: &Sleepable) {
        let mut ring = self.state.lock(s);
        self.banned.store(true, Ordering::Release);
        ring.forget_done(self.stored());
        for r in &ring.jobs {
            r.fence.fail(Errno::EIO);
        }
        self.seat.0.put(0, ring.last);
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
        self.gt.submit(s, &self.context, work)
    }

    pub(crate) fn is_banned(&self) -> bool {
        self.context.banned.load(Ordering::Acquire)
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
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
