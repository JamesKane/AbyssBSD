// SPDX-License-Identifier: BSD-2-Clause
//! The engines at work (docs/graphics/intel-uhd630.md, U3): contexts get jobs, the engine
//! gets contexts, and one that hangs is reset. The interrupt handler hands
//! over the next contexts by itself; a thread ends turns, looks for hangs and
//! frees what is left behind.

mod awake;
mod check;
mod context;
mod memory;

use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::fmt::Write as _;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use abi::errno::Errno;
use drm::Fence;
use i915::commands::{Commands, Work};
use i915::context::Words;
use i915::engine::{self, Engine, status};
use i915::interrupt::{self, Word};
use i915::queue::Queue;
use i915::speed::{self, Governor};
use i915::wake::Parts;
use i915::workarounds::{self, Shape};
use i915::{commands, first_state, wake};
use sched::lock::{LockClass, Mutex};
use sched::{Sleepable, WaitQueue};
use sync::{Once, SpinLock};
use vfs::event::Wake;
use vm::dma::DmaTag;

use self::awake::{Awake, Up};
use self::context::{Context, End, Seat};
pub(crate) use self::context::{Handle, JobFence, Record};
pub(crate) use self::memory::{AddressSpace, PAGE_WORDS, Pages};
use self::memory::{Shared, Void};
use crate::global::Global;
use crate::machine::Io;

/// Where in the page of [`Gt::shared`] the render engine's workarounds keep
/// something, in bytes.
const SCRATCH: u32 = 0xf00;
/// Resets in a row that no job came after, before all engines are reset, and
/// before they are given up.
const TRIES: u32 = 4;
const NEVER: u64 = 10_000_000_000;
const MS: u64 = 1_000_000;

/// How long things may take, in milliseconds. The defaults are stock's
/// (`Kconfig.profile`).
#[derive(Debug)]
struct Limits {
    /// Until an engine has taken the contexts it was given: after that it is
    /// stuck in one it cannot leave.
    leave: AtomicU32,
    /// With one job until it is seen whether the engine can still leave it.
    pulse: AtomicU32,
    /// With one job at all.
    job: AtomicU32,
}

const LEAVE_MS: u32 = 640;
const PULSE_MS: u32 = 2500;
const JOB_MS: u32 = 20_000;
/// How long the engine has to leave a context whose program is gone.
const CUT_NS: u64 = 10 * MS;
/// How often to look for the end of others' work, at least.
const HELD_NS: u64 = 4 * MS;
/// How long after a try to unmap closed buffers to try again.
const REAP_NS: u64 = 100 * MS;
/// How many contexts to look at before others may have the engine's lock.
const STEP: usize = 256;
/// A context's turn while others wait.
const TURN_NS: u64 = MS;

fn limit_ns(limit: &AtomicU32) -> u64 {
    // Relaxed: a number.
    u64::from(limit.load(Ordering::Relaxed)) * MS
}

/// What is known of an engine, by the handler too.
#[derive(Debug, Default)]
struct State {
    queue: Queue<Arc<Context>>,
    /// The last of its events that was read.
    read: u8,
    /// When it was given contexts it has not taken yet.
    given_ns: u64,
    /// How long it has worked in all, and since when it does now.
    busy_ns: u64,
    since_ns: Option<u64>,
    /// When the last turn ended.
    turn_ns: u64,
    /// Its registers are kept awake for it, as long as it has work.
    up: bool,
    /// It is being reset: hands off.
    stopped: bool,
    /// It needs a reset: the error it told of, 0 for events that made no
    /// sense, or all ones for a job that took too long.
    broken: Option<u32>,
}

impl State {
    /// Notes that it has work now, or has none any more.
    fn tally(&mut self, now: impl Fn() -> u64) {
        match (self.since_ns, self.queue.is_idle()) {
            (None, false) => self.since_ns = Some(now()),
            (Some(since), true) => {
                self.busy_ns += now().saturating_sub(since);
                self.since_ns = None;
            }
            _ => {}
        }
    }

    /// How long it has worked by `now`, and whether it does.
    fn worked(&self, now: u64) -> (u64, bool) {
        let more = self.since_ns.map(|t| now.saturating_sub(t));
        (self.busy_ns + more.unwrap_or(0), more.is_some())
    }
}

#[derive(Debug)]
struct Unit {
    engine: Engine,
    /// The engine writes its events there.
    status: Shared,
    state: SpinLock<State>,
    /// The image every context starts from.
    default: Once<Vec<u32>>,
    /// The driver's own context, more important than any.
    pulse: Once<Arc<Context>>,
    /// How many of its contexts are closed and still in the queue.
    closing: AtomicUsize,
    jobs: AtomicU64,
    resets: AtomicU32,
    /// Resets since a job was last done.
    in_vain: AtomicU32,
}

/// Before the rings' locks and an engine's state.
static RESET_LOCK: LockClass = LockClass::new("i915 reset", 410);

pub(crate) struct Gt {
    io: Io,
    tag: DmaTag,
    global: Arc<Global>,
    shape: Shape,
    /// How fast their clock counts, in Hz.
    clock_hz: Option<u32>,
    awake: Awake,
    void: Arc<Void>,
    units: [Unit; 4],
    /// What the render engine runs at each switch, and its scratch.
    shared: Shared,
    switch_bytes: u32,
    numbers: AtomicU32,
    resetting: Mutex<()>,
    lost: AtomicBool,
    full_resets: AtomicU32,
    /// How often somebody had all jobs ended.
    drops: AtomicU32,
    limits: Limits,
    /// Chooses their clock, where there is a choice.
    governor: Option<SpinLock<Governor>>,
    /// A job became more important.
    raised: AtomicBool,
    /// Somebody waits for a job that has not begun.
    hurry: AtomicBool,
    /// A job ended.
    done: WaitQueue,
    wakers: SpinLock<Vec<Arc<dyn Wake>>>,
    /// Address spaces with buffers to unmap.
    littered: SpinLock<Vec<Weak<AddressSpace>>>,
    /// Contexts with a job that waits for others' work.
    held: SpinLock<Vec<Arc<Context>>>,
    bell: WaitQueue,
    /// How long the thread sleeps if nobody rings.
    sleeps_ns: AtomicU64,
    rung: AtomicBool,
    leave: AtomicBool,
    gone: AtomicBool,
}

impl core::fmt::Debug for Gt {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Gt")
            .field("units", &self.units)
            .finish_non_exhaustive()
    }
}

/// Rings when others' work is done.
struct Bell(Weak<Gt>);

impl Wake for Bell {
    fn wake(&self) {
        if let Some(gt) = self.0.upgrade() {
            gt.ring_bell();
        }
    }
}

impl Gt {
    /// Starts the engines. The device's interrupt must reach
    /// [`Gt::interrupt`] from then on, by way of `connect`.
    ///
    /// # Errors
    ///
    /// Why not; they are asleep then, and nothing is left of it.
    pub(crate) fn start(
        s: &Sleepable,
        io: &Io,
        tag: &DmaTag,
        global: &Arc<Global>,
        connect: impl FnOnce(&Arc<Self>),
    ) -> Result<Arc<Self>, String> {
        let pause = |us| io.0.delay_us(us);
        wake::hold(io, &pause).map_err(|_| "they do not wake up")?;
        let made = Self::make(io, tag, global).inspect_err(|_| wake::release(io, Parts::ALL))?;
        let gt = Arc::new(made);
        connect(&gt);
        if let Err(e) = gt.first_start(s) {
            let _ = gt.stop(s);
            return Err(e);
        }
        Ok(gt)
    }

    fn make(io: &Io, tag: &DmaTag, global: &Arc<Global>) -> Result<Self, String> {
        let no_memory = |_| "no memory";
        let shape = Shape::read(io).ok_or("no execution units")?;
        let page = || Shared::new(tag, global, 1).map_err(no_memory);
        let unit = |engine| {
            Ok::<_, String>(Unit {
                engine,
                status: page()?,
                state: SpinLock::new(State::default()),
                default: Once::new(),
                pulse: Once::new(),
                closing: AtomicUsize::new(0),
                jobs: AtomicU64::new(0),
                resets: AtomicU32::new(0),
                in_vain: AtomicU32::new(0),
            })
        };
        let shared = page()?;
        let pause = |us| io.0.delay_us(us);
        let limits = speed::Limits::read(io, &pause);
        let governor = limits.map(|l| SpinLock::new(Governor::new(l)));
        let at_switch = commands::at_each_switch(shared.address() + SCRATCH);
        shared.put_all(0, &at_switch.0);
        Ok(Self {
            io: io.clone(),
            tag: tag.clone(),
            global: Arc::clone(global),
            shape,
            clock_hz: engine::clock_hz(io),
            awake: Awake::new(io),
            void: Arc::new(Void::new(tag).ok_or("no memory")?),
            units: [
                unit(Engine::Render)?,
                unit(Engine::Copy)?,
                unit(Engine::Video)?,
                unit(Engine::Enhance)?,
            ],
            shared,
            switch_bytes: u32::try_from(at_switch.0.len() * 4).map_err(|_| "too long")?,
            numbers: AtomicU32::new(1),
            resetting: Mutex::new(&RESET_LOCK, ()),
            lost: AtomicBool::new(false),
            full_resets: AtomicU32::new(0),
            drops: AtomicU32::new(0),
            limits: Limits {
                leave: AtomicU32::new(LEAVE_MS),
                pulse: AtomicU32::new(PULSE_MS),
                job: AtomicU32::new(JOB_MS),
            },
            governor,
            raised: AtomicBool::new(false),
            hurry: AtomicBool::new(false),
            done: WaitQueue::new(),
            wakers: SpinLock::new(Vec::new()),
            held: SpinLock::new(Vec::new()),
            littered: SpinLock::new(Vec::new()),
            bell: WaitQueue::new(),
            sleeps_ns: AtomicU64::new(NEVER),
            rung: AtomicBool::new(false),
            leave: AtomicBool::new(false),
            gone: AtomicBool::new(true),
        })
    }

    fn log(&self, args: core::fmt::Arguments<'_>) {
        self.io.0.log(args);
    }

    fn unit(&self, e: Engine) -> &Unit {
        &self.units[e as usize]
    }

    fn at_each_switch(&self) -> (u32, u32) {
        (self.shared.address(), self.switch_bytes)
    }

    /// Resets whatever firmware left, and gives every engine its first job,
    /// whose context is the pattern for all others.
    fn first_start(self: &Arc<Self>, s: &Sleepable) -> Result<(), String> {
        let _up = self.awake.up(Parts::ALL);
        self.spawn().map_err(|()| "no thread")?;
        {
            let _one = self.resetting.lock(s);
            self.full_reset(&[]).map_err(|_| "they cannot be reset")?;
        }
        // Not before the reset, which it would not outlive.
        if let Some(g) = &self.governor {
            let limits = *g.lock().limits();
            if let Err(e) = speed::set_ring(&self.io, &limits, &|us| self.io.0.delay_us(us)) {
                self.log(format_args!("the ring to memory keeps its speed: {e:?}"));
            }
        }
        for u in &self.units {
            let name = u.engine.name();
            let fail = |e: Errno| alloc::format!("the {name} engine's first context: {e:?}");
            let own = AddressSpace::new(&self.tag, &self.void).map_err(fail)?;
            let first = self.context(u.engine, Arc::clone(&own), 0).map_err(fail)?;
            let mut jobs = Vec::new();
            let state = Shared::new(&self.tag, &self.global, 1).map_err(fail)?;
            if u.engine == Engine::Render {
                jobs.push(Work::Commands(workarounds::context()));
                let batch = first_state::batch(state.address());
                state.put_all(0, &batch);
                let address = state.address();
                jobs.push(Work::Trusted { address });
            } else {
                jobs.push(Work::Commands(Commands::default()));
            }
            let mut fences = Vec::new();
            for w in &jobs {
                fences.push(first.submit(s, w).map_err(fail)?);
            }
            for f in fences {
                let done = f.wait(s, 2_000 * MS);
                let well = f.outcome() == Some(Ok(()));
                if !done || !well {
                    // The batch must not go before the engine is stopped.
                    let _ = self.stop_hard(s);
                    return Err(alloc::format!("the {name} engine did not do its first job"));
                }
            }
            // The engine saves the context as it runs out of work.
            let saved = (0..100).find_map(|_| {
                let image = u.state.lock().queue.is_idle();
                if !image {
                    self.io.0.sleep_ms(s, 1);
                }
                image.then(|| first.context.saved()).flatten()
            });
            let image = saved.ok_or_else(|| alloc::format!("the {name} engine saved nothing"))?;
            let _ = u.default.set(image);
            // Without a handle, which would hold the engines.
            let pulse = self
                .add_context(u.engine, own, i32::MAX, Arc::default())
                .map_err(fail)?;
            let _ = u.pulse.set(pulse);
        }
        if !self.awake.allow_rest() {
            self.log(format_args!("the engines cannot sleep"));
        }
        Ok(())
    }

    /// A context on `e` in `space`. Of two the one of higher `priority` runs.
    pub(crate) fn context(
        self: &Arc<Self>,
        e: Engine,
        space: Arc<AddressSpace>,
        priority: i32,
    ) -> Result<Handle, Errno> {
        self.recorded_context(e, space, priority, Arc::default())
    }

    /// As [`Gt::context`], with hangs written into `record`.
    pub(crate) fn recorded_context(
        self: &Arc<Self>,
        e: Engine,
        space: Arc<AddressSpace>,
        priority: i32,
        record: Arc<Record>,
    ) -> Result<Handle, Errno> {
        if self.lost.load(Ordering::Acquire) {
            return Err(Errno::EIO);
        }
        Ok(Handle {
            context: self.add_context(e, space, priority, record)?,
            gt: Arc::clone(self),
        })
    }

    fn add_context(
        &self,
        e: Engine,
        space: Arc<AddressSpace>,
        priority: i32,
        record: Arc<Record>,
    ) -> Result<Arc<Context>, Errno> {
        // 20 bits, and never 0.
        let n = self.numbers.fetch_add(1, Ordering::Relaxed) % 0xf_ffff + 1;
        let mut c = Context::new(self, e, n, space, record)?;
        let u = self.unit(e);
        loop {
            let wants = u.state.lock().queue.wants_room();
            if let Some(n) = wants {
                let room = Vec::with_capacity(n);
                let old = u.state.lock().queue.swap_room(room);
                drop(old);
            }
            let mut state = u.state.lock();
            match state.queue.add(Arc::clone(&c), priority) {
                Ok(slot) => {
                    // Relaxed: nobody else has it yet.
                    c.seat.slot.store(slot, Ordering::Relaxed);
                    return Ok(c);
                }
                Err(back) => c = back,
            }
        }
    }

    fn submit(
        self: &Arc<Self>,
        s: &Sleepable,
        c: &Arc<Context>,
        work: &Work,
        mut waits_for: Vec<Arc<dyn Fence>>,
        patient: bool,
    ) -> Result<Arc<JobFence>, Errno> {
        if self.lost.load(Ordering::Acquire) {
            return Err(Errno::EIO);
        }
        let ring = c.ring_number();
        waits_for.retain(|f| !f.signaled() && !f.is_ordered_in(ring));
        let others = waits_for.clone();
        if !others.is_empty() {
            let slot = c.seat.slot.load(Ordering::Relaxed);
            let priority = self.unit(c.engine).state.lock().queue.priority(slot);
            others.iter().for_each(|f| f.raise(priority.unwrap_or(0)));
        }
        let fence = c.add(s, self, work, waits_for, patient, |job| {
            self.publish(c, job)
        })?;
        self.unit(c.engine).jobs.fetch_add(1, Ordering::Relaxed);
        if !others.is_empty() {
            {
                let mut held = self.held.lock();
                if !held.iter().any(|h| Arc::ptr_eq(h, c)) {
                    held.push(Arc::clone(c));
                }
            }
            let bell: Arc<dyn Wake> = Arc::new(Bell(Arc::downgrade(self)));
            // One that is done by now rings at once.
            others.iter().for_each(|f| f.register(&bell));
            self.ring_bell();
        }
        Ok(fence)
    }

    /// Shows the engine a job, in the ring's order.
    fn publish(&self, c: &Context, job: End) {
        let u = self.unit(c.engine);
        let shared = {
            let mut state = u.state.lock();
            let slot = c.seat.slot.load(Ordering::Relaxed);
            state.queue.fill(slot, job.number, job.end, job.spare);
            self.kick(u, &mut state);
            state.queue.is_shared()
        };
        // After the state's lock: the thread sees the work, or this its sleep.
        let sleeps = self.sleeps_ns.load(Ordering::Relaxed);
        if sleeps == NEVER || (shared && sleeps > TURN_NS) {
            self.ring_bell();
        }
    }

    /// Goes on with the jobs that waited for others' work.
    fn release_held(&self, s: &Sleepable) {
        let held = self.held.lock().clone();
        if held.is_empty() {
            return;
        }
        for c in &held {
            c.release(s, |job| self.publish(c, job));
        }
        // Each round takes it one job further, and it only ever goes up.
        while self.raised.swap(false, Ordering::AcqRel) {
            for c in held.iter().filter(|c| c.holds.load(Ordering::Acquire)) {
                let slot = c.seat.slot.load(Ordering::Relaxed);
                let priority = self.unit(c.engine).state.lock().queue.priority(slot);
                c.pass_on(s, priority.unwrap_or(i32::MIN));
            }
        }
        // One that holds again meanwhile stays, or is put back.
        let holds = |c: &Arc<Context>| c.holds.load(Ordering::Acquire);
        self.held.lock().retain(holds);
    }

    fn set_priority(&self, c: &Context, priority: i32) {
        let u = self.unit(c.engine);
        let mut state = u.state.lock();
        state
            .queue
            .set_priority(c.seat.slot.load(Ordering::Relaxed), priority);
        self.kick(u, &mut state);
    }

    /// Work of `priority` waits for job `number` of the context at `seat`.
    fn raise(&self, seat: &Seat, number: u32, priority: i32) {
        let u = self.unit(seat.engine);
        {
            let mut state = u.state.lock();
            // Under the lock: the place is this context's, or none.
            let slot = seat.slot.load(Ordering::Relaxed);
            if !state.queue.raise(slot, number, priority) {
                return;
            }
            self.kick(u, &mut state);
        }
        // It may wait itself: the thread passes it on.
        self.raised.store(true, Ordering::Release);
        self.ring_bell();
    }

    /// An address space with nothing in it.
    pub(crate) fn space(&self) -> Result<Arc<AddressSpace>, Errno> {
        AddressSpace::new(&self.tag, &self.void)
    }

    /// Has the thread unmap what was thrown away in `space` once no job uses it.
    pub(crate) fn clean_up(&self, space: &Arc<AddressSpace>) {
        let space = Arc::downgrade(space);
        {
            let mut all = self.littered.lock();
            if !all.iter().any(|w| w.ptr_eq(&space)) {
                all.push(space);
            }
        }
        self.ring_bell();
    }

    /// Unmaps what was thrown away; whether that was all.
    fn reap(&self, s: &Sleepable) -> bool {
        let all = core::mem::take(&mut *self.littered.lock());
        for w in all {
            let Some(space) = w.upgrade() else { continue };
            if !space.reap(s, self) {
                self.littered.lock().push(w);
            }
        }
        self.littered.lock().is_empty()
    }

    /// The render engine's clock, as programs read it.
    pub(crate) fn timestamp(&self) -> Option<u64> {
        const AT: u32 = 0x2358;
        let _up = self.up(Parts::of(Engine::Render));
        let high = || self.io.0.read(AT + 4);
        let mut before = high()?;
        loop {
            let low = self.io.0.read(AT)?;
            let after = high()?;
            if after == before {
                return Some(u64::from(after) << 32 | u64::from(low));
            }
            before = after;
        }
    }

    pub(crate) fn shape(&self) -> &Shape {
        &self.shape
    }

    pub(crate) fn is_lost(&self) -> bool {
        self.lost.load(Ordering::Acquire)
    }

    /// How fast [`Gt::timestamp`] counts, in Hz.
    pub(crate) fn clock_hz(&self) -> Option<u32> {
        self.clock_hz
    }

    /// Keeps registers awake while the result lives, and has the thread let
    /// them sleep some time after.
    fn up(&self, parts: Parts) -> Up<'_> {
        let up = self.awake.up(parts);
        // Relaxed: at worst they sleep later.
        if self.sleeps_ns.load(Ordering::Relaxed) == NEVER {
            self.ring_bell();
        }
        up
    }

    /// All resets since the start.
    pub(crate) fn resets(&self) -> u32 {
        let each = self.units.iter().map(|u| u.resets.load(Ordering::Relaxed));
        each.sum()
    }

    /// Has the engines forget page tables, while jobs run.
    pub(crate) fn forget_translations(&self) {
        let _up = self.up(Parts::ALL);
        for e in Engine::ALL {
            engine::forget_translations(&self.io, e, &|us| self.io.0.delay_us(us));
        }
    }

    /// Gives the engine what it should run, if that is something else.
    fn kick(&self, u: &Unit, state: &mut State) {
        if !state.stopped {
            self.give(u, state);
        }
        state.tally(|| self.io.0.now_ns());
        if state.up && state.queue.is_idle() {
            state.up = false;
            self.awake.put(Parts::of(u.engine));
        }
    }

    fn give(&self, u: &Unit, state: &mut State) {
        let Some(list) = state.queue.next_list() else {
            return;
        };
        let lists = list.map(|t| {
            t.and_then(|t| {
                let c = state.queue.context(t.slot)?;
                c.set_tail(t.tail);
                Some(c.descriptor(t.reload))
            })
            .unwrap_or(0)
        });
        if !state.up {
            state.up = true;
            self.awake.take(Parts::of(u.engine));
        }
        hal::dma::doorbell_barrier();
        engine::submit(&self.io, u.engine, lists);
        state.given_ns = self.io.0.now_ns();
    }

    /// Reads the engine's events.
    fn drain(u: &Unit, state: &mut State) {
        let last = u.status.get(status::WRITTEN / 4) & 0xff;
        let Some(last) = u8::try_from(last).ok().filter(|n| *n < status::COUNT) else {
            return;
        };
        hal::dma::read_barrier();
        while state.read != last {
            state.read = (state.read + 1) % status::COUNT;
            let event = u
                .status
                .get(status::EVENTS / 4 + 2 * usize::from(state.read));
            if state.queue.event(event).is_err() {
                state.broken = Some(0);
            }
        }
    }

    /// The device's interrupt said this of the engines. Whether
    /// [`Gt::wake`] is to follow, from a thread.
    pub(crate) fn interrupt(&self, words: &[Word; 4]) -> bool {
        let mut wake = false;
        for (u, w) in self.units.iter().zip(words) {
            if !w.any() {
                continue;
            }
            let mut state = u.state.lock();
            if state.stopped {
                continue;
            }
            if w.error {
                let _up = self.awake.up(Parts::of(u.engine));
                let error = engine::take_error(&self.io, u.engine);
                if error != 0 {
                    state.broken = Some(error);
                }
            }
            Self::drain(u, &mut state);
            self.kick(u, &mut state);
            wake |= w.job || state.broken.is_some();
            drop(state);
            if w.job {
                u.in_vain.store(0, Ordering::Relaxed);
            }
        }
        wake
    }

    /// Goes on with what waited for a job.
    pub(crate) fn job_done(&self, s: &Sleepable) {
        self.release_held(s);
        self.wake();
    }

    /// Tells whoever waits for a job to look again.
    pub(crate) fn wake(&self) {
        self.done.wake_all();
        let wakers = core::mem::take(&mut *self.wakers.lock());
        for w in wakers {
            w.wake();
        }
        let look =
            |u: &Unit| u.closing.load(Ordering::Acquire) != 0 || u.state.lock().broken.is_some();
        if self.units.iter().any(look) {
            self.ring_bell();
        }
    }

    fn ring_bell(&self) {
        // Release: the thread sees what it was rung for. One ring is enough.
        if !self.rung.swap(true, Ordering::AcqRel) {
            self.bell.wake_all();
        }
    }

    fn spawn(self: &Arc<Self>) -> Result<(), ()> {
        let me: Weak<Self> = Arc::downgrade(self);
        self.gone.store(false, Ordering::Release);
        let spawned = sched::spawn("i915 engines", sched::Priority::KERNEL, move |s| {
            let mut wait = NEVER;
            let mut last = 0;
            while let Some(gt) = me.upgrade() {
                let rung = &mut || gt.rung.load(Ordering::Acquire);
                let _ = bus::manager().wait_timeout(s, &gt.bell, rung, wait);
                gt.rung.store(false, Ordering::Release);
                if gt.leave.load(Ordering::Acquire) {
                    gt.gone.store(true, Ordering::Release);
                    return;
                }
                gt.release_held(s);
                let now = gt.io.0.now_ns();
                // It does not count what it slept through.
                let past = now.saturating_sub(last).min(wait);
                last = now;
                let next = gt.units.iter().map(|u| gt.look(s, u, past)).min();
                wait = next.unwrap_or(NEVER);
                // A fence wakes those who asked once, done or not.
                if !gt.held.lock().is_empty() {
                    wait = wait.min(HELD_NS);
                }
                if !gt.reap(s) {
                    wait = wait.min(REAP_NS);
                }
                let soon = gt.set_speed();
                // The clock first: it changes only while they are awake.
                let rest = (!gt.is_lost())
                    .then(|| gt.awake.look(soon.is_some()))
                    .flatten();
                for soon in [soon, rest].into_iter().flatten() {
                    wait = wait.min(soon);
                }
                gt.sleeps_ns.store(wait, Ordering::Relaxed);
                let works = |u: &Unit| {
                    let state = u.state.lock();
                    !state.stopped && state.queue.has_work()
                };
                if wait == NEVER && gt.units.iter().any(works) {
                    wait = MS;
                }
            }
        });
        spawned.map(|_| ()).map_err(|_| {
            self.gone.store(true, Ordering::Release);
        })
    }

    /// Has the clock follow the load. When to look again, if there is any.
    fn set_speed(&self) -> Option<u64> {
        let mut governor = self.governor.as_ref()?.lock();
        let now = self.io.0.now_ns();
        let each = self.units.each_ref().map(|u| u.state.lock().worked(now));
        let works = each.iter().any(|(_, works)| *works);
        let hurry = self.hurry.swap(false, Ordering::Relaxed);
        let busy = each.map(|(ns, _)| ns);
        if let Some(speed) = governor.look(now, busy, works, hurry) {
            let _up = self.awake.up(Parts::ALL);
            speed::ask(&self.io, speed);
        }
        governor.wait_ns(now)
    }

    /// Somebody waits for `job`: if it has not begun, the clock goes up now.
    fn hurry(&self, job: &JobFence) {
        if !job.signaled() && !job.has_begun() && !self.hurry.swap(true, Ordering::Relaxed) {
            self.ring_bell();
        }
    }

    /// One look at an engine, `past` after the last. When to look again.
    fn look(self: &Arc<Self>, s: &Sleepable, u: &Unit, past: u64) -> u64 {
        if Self::bar_unwanted(u)
            && let Some(p) = u.pulse.get()
        {
            // The engine leaves a context only for another one.
            let _ = self.submit(s, p, &Work::Nothing, Vec::new(), true);
        }
        let mut cut = false;
        let closing = u.closing.load(Ordering::Acquire) != 0;
        let mut at = closing.then_some(0);
        while let Some(from) = at {
            let gone;
            (gone, at) = Self::left_behind(u, from);
            if let Some((gone, true)) = gone {
                gone.give_up(s);
                cut = true;
            }
        }
        if cut {
            self.wake();
        }
        let leave = limit_ns(&self.limits.leave);
        let pulse = limit_ns(&self.limits.pulse);
        let own = u.pulse.get();
        let mut say = None;
        let mut ask = false;
        let mut next = NEVER;
        {
            let mut state = u.state.lock();
            if state.stopped {
                return NEVER;
            }
            // An interrupt may have been lost.
            Self::drain(u, &mut state);
            self.kick(u, &mut state);
            let now = self.io.0.now_ns();
            if state.broken.is_some() {
                say = state.broken;
            } else if state.queue.is_given() && now.saturating_sub(state.given_ns) > leave {
                say = Some(u32::MAX);
            }
            let running = state.queue.running();
            let leaves = running.is_some_and(|n| state.queue.is_barred(n));
            if leaves && state.queue.is_given() && now.saturating_sub(state.given_ns) > CUT_NS {
                say = Some(u32::MAX);
            }
            let running = running.and_then(|n| state.queue.context(n));
            if let Some(c) = running.filter(|c| own.is_none_or(|o| !Arc::ptr_eq(o, c))) {
                let ran = c.ran(past);
                if ran > limit_ns(&self.limits.job) {
                    say = Some(u32::MAX);
                }
                // As often as it has been at it for so long.
                ask = pulse != 0 && ran / pulse != (ran - past.min(ran)) / pulse;
            }
            if leaves {
                next = MS;
            } else if state.queue.is_shared() {
                if now.saturating_sub(state.turn_ns) >= TURN_NS && state.queue.turn_over() {
                    state.turn_ns = now;
                    self.kick(u, &mut state);
                }
                next = TURN_NS;
            } else if state.queue.has_work() || !state.queue.is_idle() {
                next = (leave.min(pulse) / 4).clamp(MS, 100 * MS);
            }
        }
        if let Some(why) = say {
            self.recover(s, u, why);
            return MS;
        }
        if ask && let Some(p) = u.pulse.get() {
            // If the engine takes it, all is well; if not, it hangs.
            let _ = self.submit(s, p, &Work::Nothing, Vec::new(), true);
        }
        next
    }

    /// Bars contexts whose jobs are not to be done, now that their program is gone. Whether the
    /// engine still has one that was not barred before.
    fn bar_unwanted(u: &Unit) -> bool {
        let mut there = false;
        let mut from = 0;
        while u.closing.load(Ordering::Acquire) != 0 {
            let mut state = u.state.lock();
            let q = &mut state.queue;
            let mut last = None;
            let mut next = None;
            for (n, c) in q.contexts_from(from).take(STEP) {
                last = Some(n);
                if c.is_unwanted() && !q.is_barred(n) {
                    next = last;
                    break;
                }
            }
            let Some(last) = last else { break };
            from = last + 1;
            if let Some(n) = next {
                there |= q.has(n) && q.waits(n);
                q.bar(n);
            }
        }
        there
    }

    /// Takes out a context nobody will add to, with nothing left to do, or barred from doing it,
    /// from place `from` on. The context, whether it was barred, and where to go on, until all
    /// were looked at.
    fn left_behind(u: &Unit, from: usize) -> (Option<(Arc<Context>, bool)>, Option<usize>) {
        let mut state = u.state.lock();
        let q = &state.queue;
        let over = |slot: usize, c: &Context| {
            c.closed.load(Ordering::Acquire)
                && !q.has(slot)
                && (q.is_barred(slot) || !c.holds.load(Ordering::Acquire) && !q.waits(slot))
        };
        let mut last = None;
        let mut found = None;
        for (n, c) in q.contexts_from(from).take(STEP) {
            last = Some(n + 1);
            if over(n, c) {
                found = Some((n, q.is_barred(n)));
                break;
            }
        }
        let gone = found.and_then(|(slot, barred)| {
            let e = state.queue.remove(slot)?;
            // A job it holds is not to land in the next one's place.
            e.context.seat.slot.store(usize::MAX, Ordering::Relaxed);
            u.closing.fetch_sub(1, Ordering::AcqRel);
            Some((e.context, barred))
        });
        (gone, last)
    }

    /// Stops an engine and reads what it still told. What it ran.
    fn halt(&self, u: &Unit) -> Option<Arc<Context>> {
        u.state.lock().stopped = true;
        engine::stop(&self.io, u.engine, &|us| self.io.0.delay_us(us));
        let mut state = u.state.lock();
        Self::drain(u, &mut state);
        let running = state.queue.running()?;
        state.queue.context(running).map(Arc::clone)
    }

    /// Starts an engine after a reset.
    fn begin(&self, u: &Unit) {
        let last = u32::from(status::COUNT) - 1;
        u.status.put(status::WRITTEN / 4, last);
        hal::dma::write_barrier();
        engine::start(&self.io, u.engine, u.status.address());
        let programs_may: &[u32] = match u.engine {
            Engine::Render => &workarounds::PROGRAMS_MAY,
            _ => &[],
        };
        if u.engine == Engine::Render
            && let Some(lost) = workarounds::render(&self.io)
        {
            self.log(format_args!(
                "register {lost:#x} does not take its workaround"
            ));
        }
        engine::allow(&self.io, u.engine, programs_may);
        let mut state = u.state.lock();
        state.read = status::COUNT - 1;
        state.queue.forget();
        state.broken = None;
        state.stopped = false;
        self.kick(u, &mut state);
    }

    /// Resets all engines. `blame`: those at fault. The caller has
    /// [`Gt::resetting`].
    fn full_reset(&self, blame: &[Engine]) -> Result<Vec<(Arc<Context>, bool)>, engine::Stuck> {
        let pause = |us| self.io.0.delay_us(us);
        let ran = self.units.iter().filter_map(|u| {
            let c = self.halt(u)?;
            Some((c, blame.contains(&u.engine)))
        });
        let ran = ran.collect();
        engine::reset(&self.io, &Engine::ALL, true, &pause)?;
        self.awake.again().map_err(|_| engine::Stuck)?;
        if let Some(lost) = workarounds::chip(&self.io, &self.shape) {
            self.log(format_args!(
                "register {lost:#x} does not take its workaround"
            ));
        }
        interrupt::listen_engines(&self.io, true);
        if let Some(g) = &self.governor {
            let g = g.lock();
            speed::enable(&self.io, g.limits());
            speed::ask(&self.io, g.asked());
        }
        if blame.is_empty() {
            self.units.iter().for_each(|u| self.begin(u));
        }
        Ok(ran)
    }

    /// Has an engine that hangs go on without the job it hangs in.
    fn recover(&self, s: &Sleepable, u: &Unit, why: u32) {
        let _one = self.resetting.lock(s);
        if self.lost.load(Ordering::Acquire) {
            return;
        }
        let _up = self.awake.up(Parts::ALL);
        let name = u.engine.name();
        let resets = u.resets.fetch_add(1, Ordering::Relaxed) + 1;
        let ran = self.halt(u);
        // People read the first ones.
        if resets <= 8 || resets.is_multiple_of(100) {
            let at = self.io.0.read(u.engine.base() + 0x74).unwrap_or(0);
            let command = self.io.0.read(u.engine.base() + 0x68).unwrap_or(0);
            let why = match why {
                0 => "is out of step",
                u32::MAX => "hangs",
                _ => "met a bad command",
            };
            self.log(format_args!(
                "the {name} engine {why} at {at:#x}, command {command:#010x}: reset {resets}"
            ));
        }
        if let Some(f) = engine::take_fault(&self.io) {
            self.log(format_args!(
                "an engine used an address nobody mapped: {f:?}"
            ));
        }
        let pause = |us| self.io.0.delay_us(us);
        let vain = u.in_vain.fetch_add(1, Ordering::Relaxed);
        if vain < TRIES && engine::reset(&self.io, &[u.engine], false, &pause).is_ok() {
            if let Some(c) = ran {
                c.reset(s, self, true);
            }
            self.begin(u);
            return;
        }
        self.full_resets.fetch_add(1, Ordering::Relaxed);
        self.log(format_args!("the {name} engine is stuck: all are reset"));
        let all = if vain < 2 * TRIES {
            self.full_reset(&[u.engine])
        } else {
            Err(engine::Stuck)
        };
        let Ok(all) = all else {
            self.give_up(s);
            return;
        };
        for (c, at_fault) in all {
            c.reset(s, self, at_fault);
        }
        self.units.iter().for_each(|u| self.begin(u));
    }

    /// Every engine's contexts, one after the other, without a lock.
    fn each_context(u: &Unit, mut f: impl FnMut(&Context)) {
        let mut n = 0;
        loop {
            let c = {
                let state = u.state.lock();
                let mut all = state.queue.contexts_from(n);
                all.next().map(|(slot, c)| (slot, Arc::clone(c)))
            };
            let Some((slot, c)) = c else { break };
            f(&c);
            n = slot + 1;
        }
    }

    /// Ends the jobs there are, whosever they are, after a while for them to end by themselves.
    fn drop_all(&self, s: &Sleepable) {
        const WHILE_MS: u32 = 200;
        let idle = || self.units.iter().all(|u| !u.state.lock().queue.has_work());
        for _ in 0..WHILE_MS {
            if idle() {
                return;
            }
            self.io.0.sleep_ms(s, 1);
        }
        let _one = self.resetting.lock(s);
        if self.is_lost() {
            return;
        }
        let _up = self.awake.up(Parts::ALL);
        if self.full_reset(&Engine::ALL).is_err() {
            self.give_up(s);
            return;
        }
        for u in &self.units {
            Self::each_context(u, |c| c.drop_jobs(s, self));
        }
        self.units.iter().for_each(|u| self.begin(u));
        self.release_held(s);
        self.wake();
    }

    /// Has a thread end the jobs there are: for tests, which leave some that never end.
    pub(crate) fn drop_jobs(self: &Arc<Self>) -> Result<(), Errno> {
        let gt = Arc::clone(self);
        let run = move |s: &Sleepable| {
            gt.drop_all(s);
            gt.drops.fetch_add(1, Ordering::Release);
        };
        let spawned = sched::spawn("i915 drop", sched::Priority::KERNEL, run);
        spawned.map(|_| ()).map_err(|_| Errno::ENOMEM)
    }

    /// They do not come back: nobody is to wait for them any more.
    fn give_up(&self, s: &Sleepable) {
        self.lost.store(true, Ordering::Release);
        self.log(format_args!(
            "the engines do not come back; there is no more drawing"
        ));
        for u in &self.units {
            u.state.lock().stopped = true;
            Self::each_context(u, |c| c.give_up(s));
        }
        self.wake();
    }

    /// Stops the engines whatever they do; whether they did.
    fn stop_hard(&self, s: &Sleepable) -> bool {
        let _one = self.resetting.lock(s);
        self.lost.store(true, Ordering::Release);
        let _up = self.awake.up(Parts::ALL);
        for u in &self.units {
            let _ = self.halt(u);
        }
        let pause = |us| self.io.0.delay_us(us);
        engine::reset(&self.io, &Engine::ALL, true, &pause).is_ok()
    }

    /// Ends it all before the driver goes: no engine uses any memory after
    /// it, if it says so.
    pub(crate) fn stop(&self, s: &Sleepable) -> bool {
        self.leave.store(true, Ordering::Release);
        self.ring_bell();
        while !self.gone.load(Ordering::Acquire) {
            self.bell.wake_all();
            self.io.0.sleep_ms(s, 1);
        }
        interrupt::listen_engines(&self.io, false);
        let stopped = self.stop_hard(s);
        if stopped {
            self.let_go(s);
            self.awake.end();
        } else {
            self.give_up(s);
        }
        stopped
    }

    /// Ends every job and lets go of the contexts, which hold the engines.
    fn let_go(&self, s: &Sleepable) {
        for u in &self.units {
            loop {
                let slot = u.state.lock().queue.contexts().next().map(|(n, _)| n);
                let Some(slot) = slot else { break };
                let entry = {
                    let mut state = u.state.lock();
                    state.queue.forget();
                    state.queue.remove(slot)
                };
                if let Some(e) = entry {
                    e.context.give_up(s);
                }
            }
        }
        self.wake();
    }

    /// How many execution units it has.
    pub(crate) fn units(&self) -> u32 {
        self.shape.count()
    }

    /// Runs the checks on a thread of their own, with `hangs` hangs; the log
    /// says how it went.
    pub(crate) fn check(self: &Arc<Self>, hangs: u32) -> Result<(), Errno> {
        let gt = Arc::clone(self);
        let run = move |s: &Sleepable| {
            let r = check::run(&gt, s, hangs);
            gt.log(format_args!(
                "checks of the engines: {}",
                match &r {
                    Ok(()) => "all good",
                    Err(why) => why,
                }
            ));
        };
        let spawned = sched::spawn("i915 checks", sched::Priority::KERNEL, run);
        spawned.map(|_| ()).map_err(|_| Errno::ENOMEM)
    }

    /// The engines, for people.
    pub(crate) fn describe(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "{} execution units; {} resets of everything; jobs dropped {} times{}",
            self.shape.count(),
            self.full_resets.load(Ordering::Relaxed),
            self.drops.load(Ordering::Acquire),
            if self.lost.load(Ordering::Acquire) {
                "; lost"
            } else {
                ""
            }
        );
        if let Some(g) = &self.governor {
            let l = *g.lock().limits();
            let slept = self.awake.slept();
            let _up = self.up(Parts::ALL);
            let _ = writeln!(
                out,
                "clock: {} MHz, of {} to {} MHz, {} MHz the most efficient",
                speed::actual(&self.io).map_or(0, speed::mhz),
                speed::mhz(l.slowest),
                speed::mhz(l.fastest),
                speed::mhz(l.efficient),
            );
            let _ = match slept {
                Some((ms, times)) => writeln!(out, "asleep {times} times, for {ms} ms"),
                None => writeln!(out, "never asleep"),
            };
        }
        for u in &self.units {
            let (contexts, idle, worked) = {
                let state = u.state.lock();
                let (worked, _) = state.worked(self.io.0.now_ns());
                (
                    state.queue.contexts().count(),
                    state.queue.is_idle(),
                    worked,
                )
            };
            let _ = writeln!(
                out,
                "{}: {} jobs in {} ms, {contexts} contexts, {} resets, {}",
                u.engine.name(),
                u.jobs.load(Ordering::Relaxed),
                worked / MS,
                u.resets.load(Ordering::Relaxed),
                if idle { "idle" } else { "at work" }
            );
        }
        out
    }
}
