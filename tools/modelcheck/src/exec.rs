// SPDX-License-Identifier: BSD-2-Clause
//! Runs a test every way it can go.
//!
//! The threads of a run are real ones, of which one at a time goes on: before
//! an atomic operation a thread says what it is about to do, and whoever holds
//! the run picks who is next. Every pick, of a thread or of a value to read,
//! is a [`Choice`]; the next run repeats the choices of the last but the last
//! one that had another way to go.

use std::any::Any;
use std::cell::RefCell;
use std::fmt;
use std::panic::{AssertUnwindSafe, Location, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use crate::atomic::Cell;
use crate::memory::{MAX_THREADS, Memory};

/// Operations a run may have before it is taken to be endless.
const MAX_STEPS: usize = 10_000;

/// What a run ends in when its threads must stop where they are.
struct Abandoned;

type Job = Box<dyn FnOnce() + Send>;

/// What a thread is about to do.
#[derive(Clone, Copy, Debug)]
enum Op {
    Load {
        place: usize,
        sc: bool,
    },
    Write {
        place: usize,
        sc: bool,
    },
    /// A sequentially consistent fence. Weaker ones concern their thread only.
    Fence,
    /// Going on after a wait: has seen every store.
    Resume,
}

impl Op {
    /// Whether the order of the two can matter.
    fn depends(self, other: Self) -> bool {
        match (self, other) {
            (Self::Resume, _) | (_, Self::Resume) | (Self::Fence, Self::Fence) => true,
            (Self::Fence, Self::Load { sc, .. } | Self::Write { sc, .. })
            | (Self::Load { sc, .. } | Self::Write { sc, .. }, Self::Fence) => sc,
            // The later of two sequentially consistent loads may not read
            // the older store.
            (Self::Load { place: a, sc }, Self::Load { place: b, sc: too }) => a == b && sc && too,
            (
                Self::Load { place: a, .. } | Self::Write { place: a, .. },
                Self::Load { place: b, .. } | Self::Write { place: b, .. },
            ) => a == b,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Unstarted,
    Ready,
    /// In [`spin`]; `resumed_at` is how many stores others had made when it
    /// last went on.
    Waiting,
    Done,
}

#[derive(Clone, Copy, Debug)]
struct Choice {
    taken: usize,
    of: usize,
}

/// One line of a failure's account.
#[derive(Clone, Copy, Debug)]
struct Event {
    thread: usize,
    what: &'static str,
    order: Option<Ordering>,
    place: Option<usize>,
    value: u64,
    newer: usize,
    at: &'static Location<'static>,
}

impl fmt::Display for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  thread {}: {}", self.thread, self.what)?;
        if let Some(p) = self.place {
            // Signed: a count below zero reads better so.
            write!(f, " #{p} = {}", self.value.cast_signed())?;
        }
        if let Some(o) = self.order {
            write!(f, " {o:?}")?;
        }
        if self.newer > 0 {
            write!(f, " ({} newer)", self.newer)?;
        }
        write!(f, "  at {}:{}", self.at.file(), self.at.line())
    }
}

#[derive(Debug)]
struct State {
    memory: Memory,
    status: Vec<Status>,
    pending: Vec<Op>,
    /// The thread that goes on; 0 is the one that sets up and finishes.
    current: usize,
    /// Threads whose next operation was explored from here before, and
    /// commutes with everything done since.
    asleep: Vec<usize>,
    /// Whether to use `asleep` at all.
    cuts: bool,
    path: Vec<Choice>,
    depth: usize,
    /// Stores made, by each thread.
    stores: [u64; MAX_THREADS],
    resumed_at: [Option<u64>; MAX_THREADS],
    trace: Vec<Event>,
    /// The threads are to unwind.
    abandoned: bool,
    /// Abandoned as the same as an earlier run.
    redundant: bool,
    failure: Option<String>,
}

impl State {
    fn new(path: Vec<Choice>, cuts: bool) -> Self {
        Self {
            memory: Memory::default(),
            status: vec![Status::Ready],
            pending: vec![Op::Resume],
            current: 0,
            asleep: Vec::new(),
            cuts,
            path,
            depth: 0,
            stores: [0; MAX_THREADS],
            resumed_at: [None; MAX_THREADS],
            trace: Vec::new(),
            abandoned: false,
            redundant: false,
            failure: None,
        }
    }

    fn choose(&mut self, of: usize) -> usize {
        if self.abandoned || of <= 1 {
            return 0;
        }
        if self.depth == self.path.len() {
            self.path.push(Choice { taken: 0, of });
        }
        let choice = self.path[self.depth];
        if choice.of != of {
            self.fail("the test does not do the same thing each time it is run".into());
            return 0;
        }
        self.depth += 1;
        choice.taken
    }

    fn fail(&mut self, why: String) {
        self.failure.get_or_insert(why);
        self.abandoned = true;
    }

    fn having(&self, status: Status) -> Vec<usize> {
        (1..self.status.len())
            .filter(|&t| self.status[t] == status)
            .collect()
    }

    /// Stores made by others than `t`.
    fn stores_of_others(&self, t: usize) -> u64 {
        self.stores.iter().sum::<u64>() - self.stores[t]
    }

    /// Picks who goes on.
    fn pick(&mut self) {
        if let Some(&t) = self.having(Status::Unstarted).first() {
            self.current = t;
            return;
        }
        let ready = self.having(Status::Ready);
        let waiting = self.having(Status::Waiting);
        if !self.abandoned && self.trace.len() > MAX_STEPS {
            self.fail(format!(
                "still going after {MAX_STEPS} operations (a wait without `spin`?)"
            ));
        }
        let Some(&live) = ready.first().or(waiting.first()) else {
            self.current = 0;
            return;
        };
        self.current = live;
        if self.abandoned {
            return;
        }
        let mut able = ready;
        if able.is_empty() {
            able = waiting;
            able.retain(|&t| self.resumed_at[t] != Some(self.stores_of_others(t)));
            if able.is_empty() {
                self.fail("a wait that nothing can end".into());
                return;
            }
        }
        able.retain(|t| !self.asleep.contains(t));
        if able.is_empty() {
            self.redundant = true;
            self.abandoned = true;
            return;
        }
        let n = self.choose(able.len());
        if self.abandoned {
            return;
        }
        let next = able[n];
        if self.cuts {
            self.asleep.extend(&able[..n]);
        }
        let (pending, op) = (&self.pending, self.pending[next]);
        self.asleep.retain(|&t| !pending[t].depends(op));
        if self.status[next] == Status::Waiting {
            self.status[next] = Status::Ready;
            self.resumed_at[next] = Some(self.stores_of_others(next));
            self.memory.see_all(next);
        }
        self.current = next;
    }

    fn note(&mut self, event: Event) {
        self.trace.push(event);
    }
}

#[derive(Debug)]
struct Run {
    id: u64,
    state: Mutex<State>,
    turn: [Condvar; MAX_THREADS],
}

thread_local! {
    static CURRENT: RefCell<Option<(Arc<Run>, usize)>> = const { RefCell::new(None) };
}

fn current() -> (Arc<Run>, usize) {
    CURRENT
        .with_borrow(Clone::clone)
        .expect("a model's atomics are used inside `check` only")
}

impl Run {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Lets the picked thread go on, and waits for `t`'s turn.
    fn hand_over<'a>(&'a self, mut s: MutexGuard<'a, State>, t: usize) -> MutexGuard<'a, State> {
        if s.current != t {
            self.turn[s.current].notify_one();
            while s.current != t {
                s = self.turn[t].wait(s).unwrap_or_else(PoisonError::into_inner);
            }
        }
        s
    }

    /// Does `f`, an operation of thread `t`, when it is its turn.
    fn step<R>(&self, t: usize, op: Option<Op>, f: impl FnOnce(&mut State) -> R) -> R {
        let mut s = self.lock();
        if std::thread::panicking() {
            // What is dropped on the way out still does its operations.
            s.abandoned = true;
            return f(&mut s);
        }
        if let Some(op) = op
            && t != 0
            && !s.abandoned
        {
            s.pending[t] = op;
            s.pick();
            s = self.hand_over(s, t);
        }
        if s.abandoned {
            drop(s);
            resume_unwind(Box::new(Abandoned));
        }
        f(&mut s)
    }

    /// The location of `cell` in this run.
    fn place(&self, cell: &Cell) -> usize {
        // Relaxed: one thread of a run goes on at a time, and the state's
        // lock passes between them.
        let known = cell.place.load(Ordering::Relaxed);
        if known >> 16 == self.id {
            return usize::try_from(known & 0xffff).expect("16 bits");
        }
        let place = self.lock().memory.add_place(cell.initial);
        assert!(place < 1 << 16, "too many atomics");
        cell.place
            .store(self.id << 16 | place as u64, Ordering::Relaxed);
        place
    }
}

pub(crate) fn load(cell: &Cell, order: Ordering, at: &'static Location<'static>) -> u64 {
    let (run, t) = current();
    let place = run.place(cell);
    let sc = order == Ordering::SeqCst;
    run.step(t, Some(Op::Load { place, sc }), |s| {
        let from = s.memory.readable(t, place, order);
        let n = s.choose(from.len());
        read(s, t, place, from[n], order, "load", at)
    })
}

fn read(
    s: &mut State,
    thread: usize,
    place: usize,
    from: usize,
    order: Ordering,
    what: &'static str,
    at: &'static Location<'static>,
) -> u64 {
    let newer = s.memory.newer(place, from);
    let value = s.memory.load(thread, place, from, order);
    s.note(Event {
        thread,
        what,
        order: Some(order),
        place: Some(place),
        value,
        newer,
        at,
    });
    value
}

pub(crate) fn store(cell: &Cell, value: u64, order: Ordering, at: &'static Location<'static>) {
    let (run, t) = current();
    let place = run.place(cell);
    let sc = order == Ordering::SeqCst;
    run.step(t, Some(Op::Write { place, sc }), |s| {
        let to = s.memory.writable(t, place, order);
        let n = s.choose(to.len());
        write(s, t, place, to[n], value, order, false, at);
    });
}

#[expect(clippy::too_many_arguments, reason = "one caller of each kind")]
fn write(
    s: &mut State,
    thread: usize,
    place: usize,
    to: usize,
    value: u64,
    order: Ordering,
    rmw: bool,
    at: &'static Location<'static>,
) {
    s.memory.store(thread, place, to, value, order, rmw);
    s.stores[thread] += 1;
    let newer = s.memory.newer(place, to);
    s.note(Event {
        thread,
        what: if rmw { "  to" } else { "store" },
        order: Some(order),
        place: Some(place),
        value,
        newer,
        at,
    });
}

/// A read-modify-write: stores what `f` makes of the value read, or only
/// loads, with `failure`, if it makes nothing.
pub(crate) fn modify(
    cell: &Cell,
    success: Ordering,
    failure: Ordering,
    at: &'static Location<'static>,
    f: impl Fn(u64) -> Option<u64>,
) -> Result<u64, u64> {
    let (run, t) = current();
    let place = run.place(cell);
    let sc = success == Ordering::SeqCst || failure == Ordering::SeqCst;
    run.step(t, Some(Op::Write { place, sc }), |s| {
        let order_for = |s: &State, from| {
            if f(s.memory.value(place, from)).is_some() {
                success
            } else {
                failure
            }
        };
        let mut from = s.memory.readable(t, place, Ordering::Relaxed);
        from.retain(|&p| {
            let order = order_for(s, p);
            s.memory.readable(t, place, order).contains(&p)
                && (f(s.memory.value(place, p)).is_none() || s.memory.modifiable(place, p))
        });
        let n = s.choose(from.len());
        let from = from[n];
        let order = order_for(s, from);
        let old = read(s, t, place, from, order, "modify", at);
        match f(old) {
            Some(new) => {
                write(s, t, place, from + 1, new, order, true, at);
                Ok(old)
            }
            None => Err(old),
        }
    })
}

pub(crate) fn fence(order: Ordering, at: &'static Location<'static>) {
    let (run, t) = current();
    let op = (order == Ordering::SeqCst).then_some(Op::Fence);
    run.step(t, op, |s| {
        s.memory.fence(t, order);
        s.note(Event {
            thread: t,
            what: "fence",
            order: Some(order),
            place: None,
            value: 0,
            newer: 0,
            at,
        });
    });
}

pub(crate) fn choose(n: usize) -> usize {
    assert!(n > 0, "nothing to choose from");
    let (run, t) = current();
    run.step(t, None, |s| s.choose(n))
}

pub(crate) fn spin(at: &'static Location<'static>) {
    let (run, t) = current();
    assert!(t != 0, "a wait outside the threads would never end");
    run.step(t, None, |s| {
        s.status[t] = Status::Waiting;
        s.note(Event {
            thread: t,
            what: "waits",
            order: None,
            place: None,
            value: 0,
            newer: 0,
            at,
        });
    });
    run.step(t, Some(Op::Resume), |_| ());
}

/// Who touched a [`Data`](crate::Data) last: thread, clock and place.
#[derive(Debug, Default)]
pub(crate) struct Accesses {
    write: Option<Access>,
    reads: [Option<Access>; MAX_THREADS],
}

#[derive(Clone, Copy, Debug)]
struct Access {
    thread: usize,
    clock: u32,
    at: &'static Location<'static>,
}

pub(crate) fn access(accesses: &Mutex<Accesses>, writes: bool, at: &'static Location<'static>) {
    let (run, t) = current();
    if std::thread::panicking() {
        return;
    }
    let clock = run.step(t, None, |s| s.memory.clock(t));
    let mut a = accesses.lock().unwrap_or_else(PoisonError::into_inner);
    let reads = a.reads.iter().flatten().filter(|_| writes);
    let race = a
        .write
        .iter()
        .chain(reads)
        .find(|e| e.thread != t && clock[e.thread] < e.clock)
        .copied();
    let this = Access {
        thread: t,
        clock: clock[t],
        at,
    };
    if writes {
        a.write = Some(this);
    } else {
        a.reads[t] = Some(this);
    }
    drop(a);
    if let Some(e) = race {
        panic!(
            "data race: thread {t} at {}:{} and thread {} at {}:{}",
            at.file(),
            at.line(),
            e.thread,
            e.at.file(),
            e.at.line()
        );
    }
}

/// Takes a test's threads for one run.
#[derive(Default)]
pub struct Threads {
    jobs: Vec<Job>,
    finally: Option<Job>,
}

impl fmt::Debug for Threads {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Threads")
            .field("threads", &self.jobs.len())
            .finish_non_exhaustive()
    }
}

impl Threads {
    /// A thread, which starts after all the test itself does.
    pub fn spawn(&mut self, f: impl FnOnce() + Send + 'static) {
        assert!(self.jobs.len() < MAX_THREADS - 1, "too many threads");
        self.jobs.push(Box::new(f));
    }

    /// What to do when every thread has finished.
    pub fn finally(&mut self, f: impl FnOnce() + Send + 'static) {
        self.finally = Some(Box::new(f));
    }
}

/// How a check that passed went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    /// Runs that differ in something that can matter.
    pub runs: u64,
    /// Runs cut short as the same as another.
    pub cut: u64,
}

/// The first run that failed.
#[derive(Clone, Debug)]
pub struct Failure {
    pub message: String,
    /// Its operations, a line each.
    pub trace: String,
    /// Which run it was.
    pub run: u64,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (run {})\n{}", self.message, self.run, self.trace)
    }
}

/// A check's limits.
#[derive(Clone, Copy, Debug)]
pub struct Model {
    max_runs: u64,
    cuts: bool,
}

impl Default for Model {
    fn default() -> Self {
        Self::new()
    }
}

/// Numbers the runs of the whole process, so an atomic knows a new one.
static RUNS: AtomicU64 = AtomicU64::new(1);

impl Model {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            max_runs: 1_000_000,
            cuts: true,
        }
    }

    /// How many runs, cut ones included, before the check gives up. Giving
    /// up is a failure: what was not looked at was not checked.
    #[must_use]
    pub const fn max_runs(mut self, n: u64) -> Self {
        self.max_runs = n;
        self
    }

    /// Explores every order, also of operations whose order cannot matter: to
    /// check the checker.
    #[must_use]
    pub const fn without_cuts(mut self) -> Self {
        self.cuts = false;
        self
    }

    /// Checks `test`, as [`check`](crate::check) does.
    pub fn run(self, test: impl Fn(&mut Threads)) -> Result<Report, Failure> {
        let mut workers = Workers::default();
        let mut path = Vec::new();
        let mut report = Report { runs: 0, cut: 0 };
        loop {
            let run = report.runs + report.cut + 1;
            if run > self.max_runs {
                return Err(Failure {
                    message: format!("not finished after {} runs", self.max_runs),
                    trace: String::new(),
                    run,
                });
            }
            let mut end = one(&test, State::new(path, self.cuts), &mut workers);
            if let Some(message) = end.failure {
                let trace = end.trace.iter().map(|e| format!("{e}\n")).collect();
                return Err(Failure {
                    message,
                    trace,
                    run,
                });
            }
            if end.redundant {
                report.cut += 1;
            } else {
                report.runs += 1;
            }
            while end.path.pop_if(|c| c.taken + 1 == c.of).is_some() {}
            let Some(last) = end.path.last_mut() else {
                return Ok(report);
            };
            last.taken += 1;
            path = end.path;
        }
    }
}

/// One run of `test` from `state`, with the choices of its path first.
fn one(test: &impl Fn(&mut Threads), state: State, workers: &mut Workers) -> State {
    // Relaxed: only the number's being new matters.
    let id = RUNS.fetch_add(1, Ordering::Relaxed);
    let run = Arc::new(Run {
        id,
        state: Mutex::new(state),
        turn: [const { Condvar::new() }; MAX_THREADS],
    });
    run.lock().memory.start(0, 0);
    CURRENT.set(Some((run.clone(), 0)));

    let mut threads = Threads::default();
    let set_up = catch_unwind(AssertUnwindSafe(|| test(&mut threads)));
    let Threads { jobs, finally } = threads;
    let n = jobs.len();
    if ended(&run, set_up) {
        {
            let mut s = run.lock();
            for t in 1..=n {
                s.status.push(Status::Unstarted);
                s.pending.push(Op::Resume);
                s.memory.start(0, t);
            }
        }
        for (i, job) in jobs.into_iter().enumerate() {
            let run = run.clone();
            workers.give(i, Box::new(move || thread(&run, i + 1, job)));
        }
        let mut s = run.lock();
        s.pick();
        s = run.hand_over(s, 0);
        for t in 1..=n {
            s.memory.finish(0, t);
        }
        let go_on = !s.abandoned;
        drop(s);
        if let (true, Some(f)) = (go_on, finally) {
            let end = catch_unwind(AssertUnwindSafe(f));
            ended(&run, end);
        }
    }
    CURRENT.set(None);
    let mut s = run.lock();
    std::mem::replace(&mut *s, State::new(Vec::new(), true))
}

/// Notes a panic as the run's failure. Whether there was none.
fn ended(run: &Run, end: Result<(), Box<dyn Any + Send>>) -> bool {
    let Err(payload) = end else {
        return true;
    };
    if !payload.is::<Abandoned>() {
        let message = payload
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| payload.downcast_ref::<&str>().map(ToString::to_string))
            .unwrap_or_else(|| "a panic".into());
        run.lock().fail(message);
    }
    false
}

/// A thread of a run, from its first turn to its last.
fn thread(run: &Arc<Run>, t: usize, job: Job) {
    let mut s = run.lock();
    while s.current != t {
        s = run.turn[t].wait(s).unwrap_or_else(PoisonError::into_inner);
    }
    s.status[t] = Status::Ready;
    let abandoned = s.abandoned;
    drop(s);
    CURRENT.set(Some((run.clone(), t)));
    if !abandoned {
        let end = catch_unwind(AssertUnwindSafe(job));
        ended(run, end);
    }
    CURRENT.set(None);
    let mut s = run.lock();
    s.status[t] = Status::Done;
    s.pick();
    run.turn[s.current].notify_one();
}

/// Threads kept from run to run.
#[derive(Default)]
struct Workers(Vec<Sender<Job>>);

impl Workers {
    fn give(&mut self, i: usize, job: Job) {
        while self.0.len() <= i {
            let (to, jobs) = channel::<Job>();
            std::thread::spawn(move || {
                for job in jobs {
                    job();
                }
            });
            self.0.push(to);
        }
        self.0[i].send(job).expect("a worker lives as long as us");
    }
}
