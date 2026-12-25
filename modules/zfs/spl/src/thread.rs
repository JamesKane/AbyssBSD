// SPDX-License-Identifier: BSD-2-Clause
//! The C's threads, thread-specific data, and what it asks about the processor it runs on.
//!
//! `curthread` is the kernel thread's own view for C code ([`sched::CView`]), so a thread is
//! one pointer to `curthread`, `mutex_owner`, `rw_owner` and the task queues alike.
//!
//! Behavior reference: `thread_create(9F)`, `tsd_create(9F)`, FreeBSD's `osd(9)` for when the
//! destructors run.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int, c_void};
use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use abi::errno::Errno;
use sched::lock::{LockClass, Mutex};
use sched::{CView, Sleepable, Thread};

/// A thread's kernel stack (docs/storage/zfs.md §7).
const STACK: usize = 32 * 1024;

static STATE_LOCK: LockClass = LockClass::new_untracked("zfs threads");

/// `void (*)(void *)`.
pub(crate) type Function = unsafe extern "C" fn(*mut c_void);

struct State {
    /// The threads the layer started and that have not ended, by their C view.
    threads: BTreeMap<usize, Arc<Thread>>,
    /// Thread-specific data's keys and their destructors.
    keys: BTreeMap<u32, Option<Function>>,
    /// The values, by thread and key.
    values: BTreeMap<(usize, u32), usize>,
    /// The names `getcomm` gave out, kept while their threads live.
    names: BTreeMap<usize, Box<[u8]>>,
}

static STATE: Mutex<State> = Mutex::new(
    &STATE_LOCK,
    State {
        threads: BTreeMap::new(),
        keys: BTreeMap::new(),
        values: BTreeMap::new(),
        names: BTreeMap::new(),
    },
);
static NEXT_KEY: AtomicU32 = AtomicU32::new(1);
/// Threads the layer started that have not ended.
static LIVE: AtomicUsize = AtomicUsize::new(0);
/// The exit hook's slot, plus one.
static HOOK: AtomicUsize = AtomicUsize::new(0);
/// The processors `zfs_ncpus` counts.
#[unsafe(no_mangle)]
static zfs_ncpus: AtomicU32 = AtomicU32::new(1);

/// `p0`: every thread of C's is of one process.
#[unsafe(no_mangle)]
static p0: [u64; 8] = [0; 8];

fn state() -> sched::lock::MutexGuard<'static, State> {
    // SAFETY: what C calls here is a thread that may sleep.
    STATE.lock(&unsafe { Sleepable::assume() })
}

/// The running thread as C knows it.
fn me() -> usize {
    sched::current().c_view().addr()
}

pub(crate) fn live() -> usize {
    LIVE.load(Ordering::Acquire)
}

pub(crate) fn processors() -> usize {
    zfs_ncpus.load(Ordering::Relaxed) as usize
}

pub(crate) fn start() -> Result<(), Errno> {
    // Set before any C of OpenZFS's runs: it sizes what it keeps per processor by this.
    let processors = u32::try_from(sched::online_cpus())
        .unwrap_or(u32::MAX)
        .max(1);
    zfs_ncpus.store(processors, Ordering::Relaxed);
    let slot = sched::add_exit_hook(exiting).ok_or(Errno::EAGAIN)?;
    HOOK.store(slot + 1, Ordering::Release);
    Ok(())
}

pub(crate) fn stop(s: &Sleepable) {
    // A thread says it is done before it ends: give those on their way out a moment, so
    // that the ledger does not name them.
    for _ in 0..1000 {
        if live() == 0 {
            break;
        }
        crate::time::sleep_ns(1_000_000);
    }
    if let Some(slot) = HOOK.swap(0, Ordering::AcqRel).checked_sub(1) {
        sched::remove_exit_hook(slot);
    }
    let mut state = STATE.lock(s);
    // Keys left are a leak the ledger names; the rest goes, with the maps' own memory.
    state.names = BTreeMap::new();
    if state.threads.is_empty() {
        state.threads = BTreeMap::new();
    }
    if state.values.is_empty() {
        state.values = BTreeMap::new();
    }
    // An emptied map keeps its root, which would go unfreed with the module.
    if state.keys.is_empty() {
        state.keys = BTreeMap::new();
    }
}

/// Keys of thread-specific data not destroyed.
pub(crate) fn keys() -> usize {
    state().keys.len()
}

/// Runs on every thread as it exits: its thread-specific data's destructors.
fn exiting() {
    let me = me();
    let due: Vec<(Function, usize)> = {
        let mut state = state();
        let keys: Vec<u32> = state
            .values
            .range((me, 0)..=(me, u32::MAX))
            .map(|(&(_, key), _)| key)
            .collect();
        keys.into_iter()
            .filter_map(|key| {
                let value = state.values.remove(&(me, key))?;
                Some(((*state.keys.get(&key)?)?, value))
            })
            .collect()
    };
    for (destructor, value) in due {
        // SAFETY: the key's creator gave the destructor for the values set under it.
        unsafe { destructor(core::ptr::with_exposed_provenance_mut(value)) };
    }
    crate::lock::reads::forget(me);
    let mut state = state();
    // A destructor may have set data again, or asked the thread's name. None of it outlives
    // the thread, whose address the next one may have.
    state.values.retain(|&(thread, _), _| thread != me);
    state.names.remove(&me);
    // Listed until its destructors have run, so that a join waits for them.
    if state.threads.remove(&me).is_some() {
        LIVE.fetch_sub(1, Ordering::AcqRel);
    }
}

/// What a new thread is to run.
struct Start {
    function: Function,
    argument: *mut c_void,
}

/// Where the layer's threads begin: in the module, so that the module stays mapped while one
/// runs.
///
/// # Safety
/// `start` is a `Box<Start>` nothing else holds.
unsafe extern "C" fn begin(start: *mut c_void) {
    // SAFETY: the caller's contract. Unboxed and freed before the function runs, which may
    // end the thread from any depth.
    let Start { function, argument } = *unsafe { Box::from_raw(start.cast::<Start>()) };
    // SAFETY: `thread_create`'s caller gave the function with this argument.
    unsafe { function(argument) };
    spl_thread_exit();
}

/// Starts a thread running `function(argument)`.
///
/// # Safety
/// The call is sound on a new thread.
pub(crate) unsafe fn spawn(name: &str, function: Function, argument: *mut c_void) -> *const CView {
    let start = Box::into_raw(Box::new(Start { function, argument }));
    // Held over the start, so the thread cannot end before it is listed.
    let mut state = state();
    LIVE.fetch_add(1, Ordering::AcqRel);
    let builder = sched::Builder::new(name).stack(STACK);
    // SAFETY: `begin` takes the box just made; the caller vouches for the rest.
    let thread = unsafe { builder.spawn_extern(begin, start.cast()) }
        .expect("zfs: no memory for a thread, which C cannot be told");
    let view = thread.c_view();
    state.threads.insert(view.addr(), thread);
    view
}

/// # Safety
/// As `thread_create(9F)`: `function(argument)` is sound on a new thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn spl_thread_create(
    name: *const c_char,
    function: Function,
    argument: *mut c_void,
    _length: usize,
    _process: *const c_void,
    _priority: c_int,
) -> *const CView {
    // SAFETY: C gives a string.
    let name = unsafe { CStr::from_ptr(name) }.to_str().unwrap_or("zfs");
    // SAFETY: the caller's contract.
    unsafe { spawn(name, function, argument) }
}

/// Ends the calling thread, one the layer started.
#[unsafe(no_mangle)]
extern "C" fn spl_thread_exit() -> ! {
    sched::exit()
}

/// Waits for the thread C knows as `thread` to end.
#[unsafe(no_mangle)]
extern "C" fn spl_thread_join(thread: usize) {
    let found = state().threads.get(&thread).cloned();
    if let Some(thread) = found {
        // SAFETY: C calls this from a thread that may sleep.
        thread.join(&unsafe { Sleepable::assume() });
    }
}

#[unsafe(no_mangle)]
extern "C" fn zfs_curthread() -> *const CView {
    sched::current().c_view()
}

#[unsafe(no_mangle)]
extern "C" fn spl_curproc() -> *const [u64; 8] {
    &raw const p0
}

/// The thread's name, good while the thread lives.
#[unsafe(no_mangle)]
extern "C" fn spl_getcomm() -> *const u8 {
    let name = {
        let thread = sched::current();
        let mut name = Vec::from(thread.name().as_bytes());
        name.push(0);
        name.into_boxed_slice()
    };
    state().names.entry(me()).or_insert(name).as_ptr()
}

/// # Safety
/// `key` is a key's storage, zero until it is created.
#[unsafe(no_mangle)]
unsafe extern "C" fn spl_tsd_create(key: *mut u32, destructor: Option<Function>) {
    let mut state = state();
    // SAFETY: the caller's contract; the lock keeps two creations apart.
    unsafe {
        if key.read() == 0 {
            let new = NEXT_KEY.fetch_add(1, Ordering::Relaxed);
            state.keys.insert(new, destructor);
            key.write(new);
        }
    }
}

/// Runs the destructor on every thread's value of the key, and forgets it.
///
/// # Safety
/// `key` is a key's storage, which other threads may read.
#[unsafe(no_mangle)]
unsafe extern "C" fn tsd_destroy(key: *mut u32) {
    // SAFETY: the caller's contract.
    let number = unsafe { key.read() };
    let (destructor, values) = {
        let mut state = state();
        let destructor = state.keys.remove(&number).flatten();
        let held: Vec<(usize, u32)> = state
            .values
            .keys()
            .filter(|&&(_, k)| k == number)
            .copied()
            .collect();
        let values: Vec<usize> = held
            .into_iter()
            .filter_map(|at| state.values.remove(&at))
            .collect();
        (destructor, values)
    };
    if let Some(destructor) = destructor {
        for value in values {
            // SAFETY: the key's creator gave the destructor for the values set under it.
            unsafe { destructor(core::ptr::with_exposed_provenance_mut(value)) };
        }
    }
    // SAFETY: the caller's contract.
    unsafe { key.write(0) };
}

#[unsafe(no_mangle)]
extern "C" fn tsd_get(key: u32) -> *mut c_void {
    let value = state().values.get(&(me(), key)).copied().unwrap_or(0);
    core::ptr::with_exposed_provenance_mut(value)
}

#[unsafe(no_mangle)]
extern "C" fn tsd_set(key: u32, value: *mut c_void) -> c_int {
    let me = me();
    let mut state = state();
    if value.is_null() {
        state.values.remove(&(me, key));
    } else {
        state.values.insert((me, key), value.expose_provenance());
    }
    0
}

/// The processor the thread is on, below `zfs_ncpus`.
#[unsafe(no_mangle)]
extern "C" fn zfs_cpu() -> u32 {
    let id = sched::this_cpu().id().index();
    u32::try_from(id.min(processors() - 1)).unwrap_or(0)
}

/// Whether a signal waits for the thread.
#[unsafe(no_mangle)]
extern "C" fn issig() -> c_int {
    sched::current().is_interrupted().into()
}

#[unsafe(no_mangle)]
extern "C" fn spl_sigpending(_thread: *const CView) -> c_int {
    issig()
}

#[unsafe(no_mangle)]
extern "C" fn kpreempt_disable() {
    core::mem::forget(sched::preempt_disable());
}

#[unsafe(no_mangle)]
extern "C" fn kpreempt_enable() {
    // SAFETY: C pairs each with a `kpreempt_disable`, whose guard was forgotten.
    unsafe { sched::preempt_enable() };
}

#[unsafe(no_mangle)]
extern "C" fn critical_enter() {
    kpreempt_disable();
}

#[unsafe(no_mangle)]
extern "C" fn critical_exit() {
    kpreempt_enable();
}

#[unsafe(no_mangle)]
extern "C" fn kpreempt(_how: c_int) {
    sched::preempt_point();
}

/// FreeBSD's kernel has no allocation contexts to mark, as Linux's does.
#[repr(C)]
struct Cookie {
    unused: c_int,
}

#[unsafe(no_mangle)]
extern "C" fn spl_fstrans_mark() -> Cookie {
    Cookie { unused: 0 }
}

#[unsafe(no_mangle)]
extern "C" fn spl_fstrans_unmark(_cookie: Cookie) {}

#[unsafe(no_mangle)]
extern "C" fn spl_fstrans_check() -> c_int {
    0
}
