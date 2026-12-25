// SPDX-License-Identifier: BSD-2-Clause
//! The C's task queues (docs/storage/zfs.md §4.2): threads of the layer's own taking tasks first in,
//! first out, and delayed tasks when they are due.
//!
//! Behavior reference: `taskq(9F)`; sys/kern/subr_taskqueue.c and OpenZFS's
//! module/os/freebsd/spl/spl_taskq.c, for what waiting and cancelling answer (a delayed task
//! that is not due is not waited for).

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use core::alloc::Layout;
use core::cell::UnsafeCell;
use core::ffi::{CStr, c_char, c_int, c_long, c_void};
use core::sync::atomic::{AtomicU64, Ordering};

use abi::errno::Errno;
use sched::lock::{LockClass, Mutex, RawCv, RawMutex};
use sched::{CView, Sleepable};

use crate::queue::{Entry, List, TaskFn};
use crate::thread::{processors, spawn};
use crate::time::{lbolt, now_ns, ticks_to_ns};

static QUEUE_LOCK: LockClass = LockClass::new_untracked("zfs taskq");
static REGISTRY_LOCK: LockClass = LockClass::new_untracked("zfs taskqs");

// sys/taskq.h.
const TASKQ_THREADS_CPU_PCT: u32 = 0x0008;
const TQ_NOSLEEP: u32 = 0x01;
const TQ_FRONT: u32 = 0x08;
const INVALID: u64 = 0;

/// Ids are unique over all queues, and only grow.
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
/// The queue each worker belongs to.
static WORKERS: Mutex<BTreeMap<usize, usize>> = Mutex::new(&REGISTRY_LOCK, BTreeMap::new());

struct State {
    pending: List,
    delayed: List,
    /// The tasks running now, by id and the worker running each.
    running: Vec<(u64, usize)>,
    workers: Vec<usize>,
    /// Workers that have not ended.
    alive: usize,
    stopping: bool,
}

/// C's `taskq_t`.
pub(crate) struct Taskq {
    lock: RawMutex,
    /// Signalled when there is something to take, or a new first delayed task.
    work: RawCv,
    /// Signalled when a task, or a worker, is done.
    done: RawCv,
    state: UnsafeCell<State>,
}

/// The queue's lock held, and what it guards.
struct Held<'a> {
    queue: &'a Taskq,
}

impl core::ops::Deref for Held<'_> {
    type Target = State;
    fn deref(&self) -> &State {
        // SAFETY: the queue's lock is held.
        unsafe { &*self.queue.state.get() }
    }
}

impl core::ops::DerefMut for Held<'_> {
    fn deref_mut(&mut self) -> &mut State {
        // SAFETY: the queue's lock is held.
        unsafe { &mut *self.queue.state.get() }
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.queue.lock.unlock();
    }
}

fn sleepable() -> Sleepable {
    // SAFETY: C's contract for these names: a thread that may sleep.
    unsafe { Sleepable::assume() }
}

impl Taskq {
    fn hold(&self) -> Held<'_> {
        self.lock.lock(&sleepable());
        Held { queue: self }
    }

    /// Sleeps on `cv` with the queue's lock left for the while.
    fn sleep(&self, _held: &mut Held<'_>, cv: &RawCv, ns: Option<u64>) {
        cv.wait(&sleepable(), &self.lock, ns, false);
    }

    /// Waits until `busy` no longer holds of the queue.
    fn drain(&self, busy: impl Fn(&State) -> bool) {
        let mut held = self.hold();
        while busy(&held) {
            self.sleep(&mut held, &self.done, None);
        }
    }

    fn running(state: &State, id: u64) -> bool {
        state.running.iter().any(|&(running, _)| running == id)
    }

    /// Queues `e`, which the caller filled, giving it an id.
    ///
    /// # Safety
    /// `e` is valid and idle, and stays where it is until it is taken off.
    unsafe fn add(&self, e: *mut Entry, front: bool, due: Option<u64>) -> u64 {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let mut held = self.hold();
        // SAFETY: the caller's contract, with the queue's lock held.
        unsafe {
            (*e).id = id;
            match due {
                Some(due) => {
                    (*e).due = due;
                    held.delayed.push_due(e);
                    // Whoever sleeps until the first is due looks again.
                    self.work.broadcast();
                }
                None => {
                    if front {
                        held.pending.push_front(e);
                    } else {
                        held.pending.push_back(e);
                    }
                    self.work.signal();
                }
            }
        }
        id
    }

    /// One worker: takes tasks until the queue stops.
    fn run(&self) {
        let me = sched::current().c_view().addr();
        let mut held = self.hold();
        loop {
            let now = now_ns();
            loop {
                let e = held.delayed.first();
                // SAFETY: a task on the queue's list, which its lock guards.
                if e.is_null() || unsafe { (*e).due } > now {
                    break;
                }
                // SAFETY: as above.
                unsafe {
                    held.delayed.remove(e);
                    held.pending.push_back(e);
                }
            }
            let e = held.pending.first();
            if !e.is_null() {
                // SAFETY: as above. Read and taken off before it runs: a task may queue
                // itself again.
                let (function, argument, id, owned) = unsafe {
                    held.pending.remove(e);
                    ((*e).func, (*e).arg, (*e).id, (*e).owned != 0)
                };
                held.running.push((id, me));
                drop(held);
                if owned {
                    // SAFETY: the queue boxed it, and it is on no list.
                    drop(unsafe { Box::from_raw(e) });
                }
                if let Some(function) = function {
                    // SAFETY: the dispatcher gave the function with this argument.
                    unsafe { function(argument) };
                }
                held = self.hold();
                held.running.retain(|&r| r != (id, me));
                self.done.broadcast();
                continue;
            }
            if held.stopping {
                break;
            }
            let first = held.delayed.first();
            // SAFETY: a task on the queue's list.
            let wait = (!first.is_null()).then(|| unsafe { (*first).due }.saturating_sub(now));
            self.sleep(&mut held, &self.work, wait);
        }
        // Each worker takes itself off the list: once it has ended, another thread may have
        // its address.
        drop(held);
        WORKERS.lock(&sleepable()).remove(&me);
        let mut held = self.hold();
        held.alive -= 1;
        self.done.broadcast();
    }
}

/// # Safety
/// `queue` is a queue's address, which lives until its workers have ended.
unsafe extern "C" fn worker(queue: *mut c_void) {
    // SAFETY: the caller's contract.
    unsafe { &*queue.cast::<Taskq>() }.run();
}

fn create(name: &str, threads: c_int, flags: u32) -> *mut Taskq {
    let mut threads = usize::try_from(threads).unwrap_or(0);
    if flags & TASKQ_THREADS_CPU_PCT != 0 {
        threads = processors() * threads / 100;
    }
    let threads = threads.max(1);
    let queue = Box::into_raw(Box::new(Taskq {
        lock: RawMutex::new(&QUEUE_LOCK),
        work: RawCv::new(),
        done: RawCv::new(),
        state: UnsafeCell::new(State {
            pending: List::new(),
            delayed: List::new(),
            // Room for every worker's task, so that taking one allocates nothing.
            running: Vec::with_capacity(threads),
            workers: Vec::with_capacity(threads),
            alive: 0,
            stopping: false,
        }),
    }));
    // SAFETY: just made, and freed only by `destroy`.
    let tq = unsafe { &*queue };
    for _ in 0..threads {
        tq.hold().alive += 1;
        // SAFETY: the queue outlives its workers.
        let view = unsafe { spawn(name, worker, queue.cast()) }.addr();
        tq.hold().workers.push(view);
        WORKERS
            .lock(&sleepable())
            .insert(view, queue.expose_provenance());
    }
    queue
}

/// Runs what is queued, forgets what is not yet due, ends the workers, and frees the queue.
///
/// # Safety
/// `queue` came from [`create`], and nothing dispatches to it any more.
unsafe fn destroy(queue: *mut Taskq) {
    // SAFETY: the caller's contract.
    let tq = unsafe { &*queue };
    let mut held = tq.hold();
    loop {
        let e = held.delayed.first();
        if e.is_null() {
            break;
        }
        // SAFETY: a task on the queue's list; owned ones are the queue's boxes.
        unsafe {
            held.delayed.remove(e);
            if (*e).owned != 0 {
                drop(Box::from_raw(e));
            }
        }
    }
    held.stopping = true;
    tq.work.broadcast();
    while held.alive != 0 {
        tq.sleep(&mut held, &tq.done, None);
    }
    drop(held);
    // The last worker and waiter may still be leaving the lock and the variables.
    tq.lock.retire();
    tq.work.retire();
    tq.done.retire();
    // SAFETY: boxed by `create`, and nothing refers to it now.
    drop(unsafe { Box::from_raw(queue) });
}

/// # Safety
/// `name` is a string.
unsafe fn named<'a>(name: *const c_char) -> &'a str {
    // SAFETY: the caller's contract.
    unsafe { CStr::from_ptr(name) }.to_str().unwrap_or("taskq")
}

/// # Safety
/// As `taskq_create(9F)`.
#[unsafe(no_mangle)]
unsafe extern "C" fn taskq_create(
    name: *const c_char,
    threads: c_int,
    _priority: c_int,
    _least: c_int,
    _most: c_int,
    flags: u32,
) -> *mut Taskq {
    // SAFETY: C gives a string.
    create(unsafe { named(name) }, threads, flags)
}

/// # Safety
/// As `taskq_create(9F)`.
#[unsafe(no_mangle)]
unsafe extern "C" fn taskq_create_proc(
    name: *const c_char,
    threads: c_int,
    priority: c_int,
    least: c_int,
    most: c_int,
    _process: *const c_void,
    flags: u32,
) -> *mut Taskq {
    // SAFETY: C gives a string.
    unsafe { taskq_create(name, threads, priority, least, most, flags) }
}

/// Also gives the caller the queue's threads, in an array it frees with `kmem_free`.
///
/// # Safety
/// As `taskq_create_synced`; `threads_out` is good for one pointer.
#[unsafe(no_mangle)]
unsafe extern "C" fn taskq_create_synced(
    name: *const c_char,
    threads: c_int,
    priority: c_int,
    least: c_int,
    most: c_int,
    flags: u32,
    threads_out: *mut *mut *const CView,
) -> *mut Taskq {
    // SAFETY: C gives a string.
    let queue = unsafe { taskq_create(name, threads, priority, least, most, flags) };
    // SAFETY: just made.
    let workers = unsafe { &*queue }.hold().workers.clone();
    let array = crate::mem::take(workers.len() * size_of::<*const CView>(), 0, 0);
    let array = array.cast::<*const CView>();
    // SAFETY: the array holds that many, and the caller's pointer holds one.
    unsafe {
        for (i, view) in workers.into_iter().enumerate() {
            array.add(i).write(core::ptr::with_exposed_provenance(view));
        }
        threads_out.write(array);
    }
    queue
}

/// # Safety
/// As `taskq_destroy(9F)`.
#[unsafe(no_mangle)]
unsafe extern "C" fn taskq_destroy(queue: *mut Taskq) {
    // SAFETY: the caller's contract.
    unsafe { destroy(queue) };
}

/// A task of the queue's own, or `INVALID` if `TQ_NOSLEEP` and there is no memory.
fn dispatch(
    queue: &Taskq,
    function: TaskFn,
    argument: *mut c_void,
    flags: u32,
    due: Option<u64>,
) -> u64 {
    let entry = Entry::owned(function, argument);
    let layout = Layout::new::<Entry>();
    let e = if flags & TQ_NOSLEEP != 0 {
        // SAFETY: an entry is not a type of no size.
        sched::no_wait(|| unsafe { alloc::alloc::alloc(layout) })
    } else {
        // SAFETY: without `TQ_NOSLEEP` the caller may sleep, by C's contract, and an entry
        // is not a type of no size.
        unsafe { crate::mem::alloc_wait(layout) }
    };
    let e = e.cast::<Entry>();
    if e.is_null() {
        return INVALID;
    }
    // SAFETY: just allocated as a box's, which the queue frees it as when it takes it off.
    unsafe {
        e.write(entry);
        queue.add(e, flags & TQ_FRONT != 0, due)
    }
}

#[unsafe(no_mangle)]
extern "C" fn taskq_dispatch(
    queue: &Taskq,
    function: TaskFn,
    argument: *mut c_void,
    flags: u32,
) -> u64 {
    dispatch(queue, function, argument, flags, None)
}

/// As [`taskq_dispatch`], at the tick `when`.
#[unsafe(no_mangle)]
extern "C" fn taskq_dispatch_delay(
    queue: &Taskq,
    function: TaskFn,
    argument: *mut c_void,
    flags: u32,
    when: c_long,
) -> u64 {
    let ns = ticks_to_ns(when.saturating_sub(lbolt()));
    let due = (ns != 0).then(|| now_ns().saturating_add(ns));
    dispatch(queue, function, argument, flags, due)
}

/// # Safety
/// `e` is a `taskq_ent_t` of the caller's, idle, that stays until its task has begun.
#[unsafe(no_mangle)]
unsafe extern "C" fn taskq_dispatch_ent(
    queue: &Taskq,
    function: TaskFn,
    argument: *mut c_void,
    flags: u32,
    e: *mut Entry,
) {
    // SAFETY: the caller's contract.
    unsafe {
        assert!((*e).is_idle(), "zfs: a task dispatched while it is queued");
        (*e).func = Some(function);
        (*e).arg = argument;
        (*e).owned = 0;
        queue.add(e, flags & TQ_FRONT != 0, None);
    }
}

#[unsafe(no_mangle)]
extern "C" fn taskq_init_ent(e: &mut core::mem::MaybeUninit<Entry>) {
    e.write(Entry::new());
}

/// # Safety
/// As `taskq_empty_ent(9F)`.
#[unsafe(no_mangle)]
unsafe extern "C" fn taskq_empty_ent(e: *const Entry) -> c_int {
    // SAFETY: C's entry, which lives for the call. A worker may be writing it, as with
    // FreeBSD's: only the one word is read, and volatile.
    unsafe { Entry::is_idle_at(e) }.into()
}

/// Waits for every task queued and running.
#[unsafe(no_mangle)]
extern "C" fn taskq_wait(queue: &Taskq) {
    queue.drain(|state| !state.pending.is_empty() || !state.running.is_empty());
}

/// Waits for the task `id`. A delayed one not yet due is taken off instead, and never runs:
/// FreeBSD's drain stops its callout. (FreeBSD then leaks the entry, which nothing can see;
/// this frees it.)
#[unsafe(no_mangle)]
extern "C" fn taskq_wait_id(queue: &Taskq, id: u64) {
    let mut held = queue.hold();
    // SAFETY: the queue's list, under its lock; owned tasks are the queue's boxes.
    unsafe {
        let e = held.delayed.find(id);
        if !e.is_null() && (*e).due > now_ns() {
            held.delayed.remove(e);
            if (*e).owned != 0 {
                drop(Box::from_raw(e));
            }
            queue.done.broadcast();
            return;
        }
    }
    // SAFETY: the queue's lists, under its lock.
    while unsafe {
        !held.pending.find(id).is_null()
            || !held.delayed.find(id).is_null()
            || Taskq::running(&held, id)
    } {
        queue.sleep(&mut held, &queue.done, None);
    }
}

/// Waits for every task dispatched no later than `id`, or all for `id` 0.
#[unsafe(no_mangle)]
extern "C" fn taskq_wait_outstanding(queue: &Taskq, id: u64) {
    let id = if id == INVALID { u64::MAX } else { id };
    queue.drain(|state| {
        // SAFETY: the queue's list, under its lock.
        unsafe { state.pending.has_up_to(id) || state.running.iter().any(|&(r, _)| r <= id) }
    });
}

/// 0 if the task was taken off before it ran. A running one answers `EBUSY`, or with `wait`
/// is waited for and then, like one that is not there, answers `ENOENT`.
#[unsafe(no_mangle)]
extern "C" fn taskq_cancel_id(queue: &Taskq, id: u64, wait: c_int) -> c_int {
    let mut held = queue.hold();
    let State {
        pending, delayed, ..
    } = &mut *held;
    for list in [pending, delayed] {
        // SAFETY: the queue's lists, under its lock; owned tasks are the queue's boxes.
        unsafe {
            let e = list.find(id);
            if !e.is_null() {
                list.remove(e);
                if (*e).owned != 0 {
                    drop(Box::from_raw(e));
                }
                queue.done.broadcast();
                return 0;
            }
        }
    }
    if !Taskq::running(&held, id) {
        return Errno::ENOENT as c_int;
    }
    if wait == 0 {
        return Errno::EBUSY as c_int;
    }
    while Taskq::running(&held, id) {
        queue.sleep(&mut held, &queue.done, None);
    }
    Errno::ENOENT as c_int
}

#[unsafe(no_mangle)]
extern "C" fn taskq_member(queue: &Taskq, thread: *const CView) -> c_int {
    queue.hold().workers.contains(&thread.addr()).into()
}

#[unsafe(no_mangle)]
extern "C" fn taskq_of_curthread() -> *mut Taskq {
    let me = sched::current().c_view().addr();
    let found = WORKERS.lock(&sleepable()).get(&me).copied().unwrap_or(0);
    core::ptr::with_exposed_provenance_mut(found)
}

#[unsafe(no_mangle)]
static system_taskq: core::sync::atomic::AtomicPtr<Taskq> =
    core::sync::atomic::AtomicPtr::new(core::ptr::null_mut());
#[unsafe(no_mangle)]
static system_delay_taskq: core::sync::atomic::AtomicPtr<Taskq> =
    core::sync::atomic::AtomicPtr::new(core::ptr::null_mut());

pub(crate) fn start(_s: &Sleepable) {
    let threads = c_int::try_from(processors()).unwrap_or(1).max(4);
    system_taskq.store(create("system_taskq", threads, 0), Ordering::Release);
    system_delay_taskq.store(create("system_delay_taskq", 4, 0), Ordering::Release);
}

pub(crate) fn stop(s: &Sleepable) {
    for queue in [&system_delay_taskq, &system_taskq] {
        let queue = queue.swap(core::ptr::null_mut(), Ordering::AcqRel);
        if !queue.is_null() {
            // SAFETY: made by `start`, and the C that used it is gone.
            unsafe { destroy(queue) };
        }
    }
    // An emptied map keeps its root, which would go unfreed with the module.
    let mut workers = WORKERS.lock(s);
    if workers.is_empty() {
        *workers = BTreeMap::new();
    }
}
