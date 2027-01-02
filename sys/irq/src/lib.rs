// SPDX-License-Identifier: BSD-2-Clause
//! Interrupt domains and dispatch (docs/drivers/model.md §8.3).
//!
//! Interrupts reach a CPU through a hierarchy of **domains**: a device's
//! input (an I/O APIC pin, a GIC SPI, later an MSI-X vector) is
//! *connected* by its domain to a **root id**, the number the CPU's
//! interrupt controller reports (an x86 vector on one CPU, a GIC INTID).
//! The domains that program real controllers live with the kernel's
//! platform code; this crate holds what is common:
//!
//! - [`IrqDomain`], the interface every domain implements;
//! - the handler table, indexed by root id, which [`dispatch`] reads with
//!   no lock, lookup, or allocation: one load and one indirect call;
//! - **filters**, run in interrupt context ([`IrqCx`]), and **interrupt
//!   threads** for work that must sleep ([`Sleepable`]), FreeBSD's
//!   filter/ithread split;
//! - shared lines: level-triggered handlers on one input (PCI INTx) are
//!   chained; each filter says whether the interrupt was its device's, and
//!   the line stays masked until every thread it woke has run;
//! - synchronous removal: a handler is unlinked, then removal waits until
//!   no CPU is still walking its line, so a removed handler's data can be
//!   freed at once;
//! - storm detection: a line that keeps firing with nobody claiming it is
//!   masked and reported, as FreeBSD's `hw.intr_storm_threshold` does;
//! - per-CPU allocation of root ids for controllers that have per-CPU
//!   vectors (x86);
//! - moving a connected input to another CPU ([`bind`], `cpuset -x`)
//!   without losing an interrupt or running its handlers on two CPUs;
//! - **cascaded domains** ([`cascade`]): a device that multiplexes
//!   interrupts onto one input of its own (a GPIO controller) publishes a
//!   domain whose inputs get root ids from a range no controller reports,
//!   and runs their handlers from its own filter with
//!   [`cascade::CascadeDomain::dispatch`], INTRNG's `intr_isrc_dispatch`.
//!
//! Behavior reference: sys/kern/kern_intr.c, sys/x86/x86/intr_machdep.c,
//! sys/kern/subr_intr.c (INTRNG).

#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]

extern crate alloc;

pub mod cascade;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt;
use core::ptr;
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU8, AtomicU32, AtomicU64, Ordering};

use hal::{CpuId, MAX_CPUS};
use sched::{IrqCx, Priority, Sleepable, Thread, WaitQueue};
use sync::{Once, SpinLock};

/// What a filter did, FreeBSD's `FILTER_*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    /// Not this device's interrupt.
    Stray,
    /// Handled entirely in the filter.
    Handled,
    /// Run the thread handler (the line stays masked until it has, if
    /// level-triggered).
    Schedule,
}

/// A filter: runs in interrupt context with the handler's argument.
pub type FilterFn = fn(usize, &IrqCx) -> Filter;
/// A thread handler: runs in the line's interrupt thread.
pub type ThreadFn = fn(usize, &Sleepable);

/// How a line signals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    /// Edge-triggered.
    Edge,
    /// Level-triggered.
    Level,
}

/// Which level is active.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Polarity {
    /// Active high (or rising edge).
    High,
    /// Active low (or falling edge).
    Low,
    /// Both edges (ACPI's `ActiveBoth`): edge-triggered inputs of domains
    /// that can sense both, such as GPIO controllers.
    Both,
}

/// Why a handler could not be installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IrqError {
    /// The domain has no such input.
    NoSuchInput,
    /// No free root id on the target CPU.
    NoVector,
    /// The input has a handler it cannot share (only level-triggered
    /// handlers share), or the root id is taken by another input.
    Busy,
    /// A threaded-only domain was given a filter.
    NeedsThread,
    /// Neither a filter nor a thread handler.
    NoHandler,
    /// The interrupt thread could not be started.
    NoThread,
    /// The domain cannot signal this way (both edges on an interrupt
    /// controller that senses one).
    Unsupported,
}

/// Where an input arrives: a CPU, and the root id reported there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// The CPU.
    pub cpu: CpuId,
    /// The root id.
    pub root: u32,
}

/// A source of interrupts: one interrupt controller's inputs (or, later,
/// a bus's message-signalled ones).
pub trait IrqDomain: Send + Sync {
    /// A name for reports.
    fn name(&self) -> &'static str;
    /// Programs input `hw` (masked) to arrive at `cpu`, returning the root
    /// id the CPU will report for it.
    fn connect(
        &self,
        hw: u32,
        trigger: Trigger,
        polarity: Polarity,
        cpu: CpuId,
    ) -> Result<u32, IrqError>;
    /// Undoes [`IrqDomain::connect`] (the input is masked first).
    fn disconnect(&self, hw: u32, cpu: CpuId, root: u32);
    /// Masks input `hw`.
    fn mask(&self, hw: u32);
    /// Unmasks input `hw`.
    fn unmask(&self, hw: u32);
    /// Moves connected input `hw` from `from` to `cpu` (`PIC_BIND_INTR`,
    /// `pic_assign_cpu`), returning its root id there. The input is masked
    /// and stays so, and no CPU is in its handlers.
    ///
    /// A root id other than `from`'s is given to `publish` before the
    /// hardware can report it; nothing may fail once that succeeded. The old
    /// one stays allocated until [`IrqDomain::retire`]. On an error the input
    /// is as it was.
    fn retarget(
        &self,
        hw: u32,
        from: Place,
        cpu: CpuId,
        publish: &mut dyn FnMut(u32) -> Result<(), IrqError>,
    ) -> Result<u32, IrqError> {
        let _ = (hw, from, cpu, publish);
        Err(IrqError::Unsupported)
    }
    /// Frees the root id that input `hw` had before it moved: nothing
    /// arrives there any more.
    fn retire(&self, hw: u32, old: Place) {
        let _ = (hw, old);
    }
    /// Raises input `hw`'s interrupt at `at` once by software, if one that
    /// came while the input was masked for a move may have been lost. Its
    /// handlers find out whether there was anything.
    fn raise(&self, hw: u32, at: Place) {
        let _ = (hw, at);
    }
    /// Whether handlers must run in a thread (for example GPIO behind a
    /// bus that needs I/O to acknowledge, or ACPI GED).
    fn threaded_only(&self) -> bool {
        false
    }
    /// Whether its lines take their input's number for `vmstat -i` (an
    /// interrupt pin's), rather than the next free one from
    /// [`MSI_FIRST`] (message-signalled and cascaded inputs, whose input
    /// numbers would collide with pins').
    fn pin_numbered(&self) -> bool {
        true
    }
}

/// What runs for an interrupt.
#[derive(Clone, Copy, Debug)]
pub struct Handler {
    /// A name for reports (`vmstat -i`-style).
    pub name: &'static str,
    /// The filter, if any.
    pub filter: Option<FilterFn>,
    /// The thread handler, if any.
    pub thread: Option<ThreadFn>,
    /// Passed to both.
    pub arg: usize,
}

/// One connected input: its handlers, and what they share.
struct Line {
    domain: &'static dyn IrqDomain,
    hw: u32,
    /// Its number for `vmstat -i` and `cpuset -x`, unique among lines:
    /// an interrupt pin's own, an MSI's from [`MSI_FIRST`] on (as x86's
    /// `first_msi_irq` follows the I/O APIC pins).
    number: u32,
    /// The CPU it was bound to (`ie_cpu`), if any.
    bound: SpinLock<Option<CpuId>>,
    /// The CPU its interrupt threads are bound to, if any.
    threads: SpinLock<Option<CpuId>>,
    trigger: Trigger,
    /// Where it arrives. Changed only by the thread that set `moving`.
    place: SpinLock<Place>,
    /// A thread is in [`bind`] for the line. Set under `LINES`. Until it is
    /// clear no handler is removed, so the line and its entries live.
    moving: AtomicBool,
    /// The first handler; each links to the next.
    entries: AtomicPtr<Entry>,
    /// Holds on the line's mask: threads woken for this (level-triggered)
    /// line that have not run yet, installs in progress and a move; the line
    /// is unmasked when the last is released. The mask changes under the
    /// lock, with the count: an unmask that came later than its count could
    /// land in the middle of a move.
    holds: SpinLock<u32>,
    /// Threads in [`Installed::remove`] for one of its handlers, counted
    /// under `LINES`: the one that frees the line is the last out.
    removers: AtomicU32,
    /// Its last handler is being removed: a thread finishing late must
    /// not unmask it (with no slot, a held level input would storm).
    dead: AtomicBool,
    strays: AtomicU64,
    /// Strays in the current storm window, and when it started (ticks).
    storm: SpinLock<(u64, u64)>,
    masked_by_storm: AtomicBool,
}

/// One handler on a line.
struct Entry {
    handler: Handler,
    line: *const Line,
    next: AtomicPtr<Entry>,
    count: AtomicU64,
    ithread: Option<Arc<IThread>>,
}

/// An interrupt thread's state.
struct IThread {
    pending: AtomicBool,
    exit: AtomicBool,
    q: WaitQueue,
    thread: Once<Arc<Thread>>,
    /// Its entry's address, once installed.
    entry: Once<usize>,
}

/// The platform's choices, set once by [`init`].
#[derive(Clone, Debug)]
pub struct Config {
    /// Root ids below this are per CPU (x86: 256 vectors; arm: 32 SGIs and
    /// PPIs); at or above it they are global (arm SPIs).
    pub per_cpu_ids: u32,
    /// Global root ids above `per_cpu_ids`, up to this (exclusive).
    pub global_ids: u32,
    /// Per-CPU ids a domain may allocate ([`alloc_vector`]): x86 device
    /// vectors.
    pub allocatable: core::ops::Range<u32>,
    /// The clock, for storm detection: counter ticks and their rate.
    pub now: fn() -> u64,
    /// Counter ticks per second.
    pub frequency: u64,
    /// Strays per second that mask a line (0 disables detection).
    pub storm_threshold: u64,
    /// Global root ids from `global_ids` on that no controller reports,
    /// for the inputs of cascaded domains ([`cascade`]).
    pub cascade_ids: u32,
}

struct Table {
    config: Config,
    /// `per_cpu_ids` slots for each CPU, then the global slots.
    slots: Box<[AtomicPtr<Line>]>,
    /// Allocated per-CPU ids (bit per id), per CPU.
    used: SpinLock<Vec<Vec<u64>>>,
    /// Allocated cascade ids (bit per id from `global_ids`).
    cascaded: SpinLock<Vec<u64>>,
}

static TABLE: Once<Table> = Once::new();
/// How deep dispatch may nest on one CPU: a controller's line, a cascaded
/// domain's input under it, and one more level of cascade.
const NEST: usize = 4;
/// The lines each CPU is dispatching, outermost first, for synchronous
/// removal: a cascaded input's line is walked while its parent's is.
static RUNNING: [[AtomicPtr<Line>; NEST]; MAX_CPUS] =
    [const { [const { AtomicPtr::new(ptr::null_mut()) }; NEST] }; MAX_CPUS];
/// How many of each CPU's [`RUNNING`] slots are in use. Only that CPU
/// touches its count, with interrupts masked.
static DEPTH: [AtomicU8; MAX_CPUS] = [const { AtomicU8::new(0) }; MAX_CPUS];

/// Connected lines by input, for sharing. Installs and removals hold it.
struct Lines(Vec<*mut Line>);
// SAFETY: the pointers are only followed under the lock, or by the thread
// that set the line's `moving` under it, which `remove` waits for; and lines
// are freed only after being unlinked from it.
unsafe impl Send for Lines {}
static LINES: SpinLock<Lines> = SpinLock::new(Lines(Vec::new()));
/// Interrupts with no handler.
static STRAYS: AtomicU64 = AtomicU64::new(0);

/// Sets up the handler table. Call once at boot.
///
/// # Panics
///
/// If called twice.
pub fn init(config: Config) {
    let per_cpu = config.per_cpu_ids as usize;
    let n = per_cpu * MAX_CPUS
        + config.global_ids.saturating_sub(config.per_cpu_ids) as usize
        + config.cascade_ids as usize;
    let slots: Box<[AtomicPtr<Line>]> = (0..n).map(|_| AtomicPtr::new(ptr::null_mut())).collect();
    let words = (per_cpu).div_ceil(64);
    let used = SpinLock::new((0..MAX_CPUS).map(|_| alloc::vec![0u64; words]).collect());
    let cascaded = SpinLock::new(alloc::vec![0u64; (config.cascade_ids as usize).div_ceil(64)]);
    let ok = TABLE
        .set(Table {
            config,
            slots,
            used,
            cascaded,
        })
        .is_ok();
    assert!(ok, "irq::init called twice");
}

fn table() -> &'static Table {
    TABLE.get().expect("irq::init not called")
}

impl Table {
    fn slot(&self, cpu: CpuId, root: u32) -> Option<&AtomicPtr<Line>> {
        let c = &self.config;
        let i = if root < c.per_cpu_ids {
            cpu.index() * c.per_cpu_ids as usize + root as usize
        } else if root < c.global_ids + c.cascade_ids {
            MAX_CPUS * c.per_cpu_ids as usize + (root - c.per_cpu_ids) as usize
        } else {
            return None;
        };
        self.slots.get(i)
    }
}

/// Allocates a per-CPU root id on `cpu` from the configured range, for a
/// domain's [`IrqDomain::connect`].
pub fn alloc_vector(cpu: CpuId) -> Option<u32> {
    let t = table();
    let mut used = t.used.lock();
    let bits = used.get_mut(cpu.index())?;
    let id = t.config.allocatable.clone().find(|&v| {
        let (w, b) = ((v / 64) as usize, v % 64);
        bits.get(w).is_some_and(|word| word & (1 << b) == 0)
    })?;
    bits[(id / 64) as usize] |= 1 << (id % 64);
    Some(id)
}

/// Frees a root id from [`alloc_vector`].
pub fn free_vector(cpu: CpuId, id: u32) {
    let t = table();
    if let Some(bits) = t.used.lock().get_mut(cpu.index())
        && let Some(w) = bits.get_mut((id / 64) as usize)
    {
        *w &= !(1 << (id % 64));
    }
}

/// Allocates a global root id for a cascaded input: one no controller
/// reports, reached only through [`dispatch`] from its parent's filter.
pub(crate) fn alloc_cascade_id() -> Option<u32> {
    let t = table();
    let mut bits = t.cascaded.lock();
    let i = (0..t.config.cascade_ids).find(|&i| bits[(i / 64) as usize] & (1 << (i % 64)) == 0)?;
    bits[(i / 64) as usize] |= 1 << (i % 64);
    Some(t.config.global_ids + i)
}

/// Frees an id from [`alloc_cascade_id`].
pub(crate) fn free_cascade_id(root: u32) {
    let t = table();
    let Some(i) = root.checked_sub(t.config.global_ids) else {
        return;
    };
    if let Some(w) = t.cascaded.lock().get_mut((i / 64) as usize) {
        *w &= !(1 << (i % 64));
    }
}

/// An installed handler; [`Installed::remove`] takes it away.
#[must_use = "dropping the handle leaks the handler; call remove"]
pub struct Installed {
    entry: *mut Entry,
}

// SAFETY: the handle only carries the entry's address; the entry is shared
// with dispatch under the protocol described on `remove`.
unsafe impl Send for Installed {}

impl fmt::Debug for Installed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // SAFETY: the entry, and its line, live until `remove`, which
        // consumes us.
        let (e, l) = unsafe { (&*self.entry, &*(*self.entry).line) };
        f.debug_struct("Installed")
            .field("name", &e.handler.name)
            .field("domain", &l.domain.name())
            .field("hw", &l.hw)
            .field("place", &*l.place.lock())
            .finish()
    }
}

fn same_domain(a: &'static dyn IrqDomain, b: &'static dyn IrqDomain) -> bool {
    core::ptr::addr_eq(a, b)
}

/// Connects input `hw` of `domain` to `cpu` and installs `handler` for it,
/// then unmasks the input. A level-triggered input that already has
/// level-triggered handlers gets this one too (a shared line), on the CPU
/// the first chose.
pub fn install(
    domain: &'static dyn IrqDomain,
    hw: u32,
    trigger: Trigger,
    polarity: Polarity,
    cpu: CpuId,
    handler: Handler,
) -> Result<Installed, IrqError> {
    if handler.filter.is_none() && handler.thread.is_none() {
        return Err(IrqError::NoHandler);
    }
    if domain.threaded_only() && handler.filter.is_some() {
        return Err(IrqError::NeedsThread);
    }
    // The thread first: spawning may sleep, and the lock below masks
    // interrupts. A refused install tells it to exit.
    let ithread = match handler.thread {
        Some(f) => Some(start_ithread(handler.name, f, handler.arg)?),
        None => None,
    };
    let refuse = |e: IrqError| {
        if let Some(it) = &ithread {
            it.exit.store(true, Ordering::Release);
            it.q.wake_all();
        }
        Err(e)
    };
    let mut lines = LINES.lock();
    // SAFETY: registered lines live until removed from the list, which
    // needs the lock we hold.
    let shared = lines
        .0
        .iter()
        .copied()
        .find(|&l| unsafe { same_domain((*l).domain, domain) && (*l).hw == hw });
    if let Some(l) = shared {
        // SAFETY: as above.
        let line = unsafe { &*l };
        if line.trigger != Trigger::Level || trigger != Trigger::Level {
            drop(lines);
            return refuse(IrqError::Busy);
        }
    }
    let line = match shared {
        Some(l) => l,
        None => {
            let root = match domain.connect(hw, trigger, polarity, cpu) {
                Ok(r) => r,
                Err(e) => {
                    drop(lines);
                    return refuse(e);
                }
            };
            let number = line_number(&lines, domain, hw);
            let l = Box::into_raw(Box::new(Line {
                domain,
                hw,
                number,
                bound: SpinLock::new(None),
                threads: SpinLock::new(None),
                trigger,
                place: SpinLock::new(Place { cpu, root }),
                moving: AtomicBool::new(false),
                entries: AtomicPtr::new(ptr::null_mut()),
                holds: SpinLock::new(0),
                removers: AtomicU32::new(0),
                dead: AtomicBool::new(false),
                strays: AtomicU64::new(0),
                storm: SpinLock::new((0, 0)),
                masked_by_storm: AtomicBool::new(false),
            }));
            let Some(slot) = table().slot(cpu, root) else {
                domain.disconnect(hw, cpu, root);
                // SAFETY: never published.
                drop(unsafe { Box::from_raw(l) });
                drop(lines);
                return refuse(IrqError::NoVector);
            };
            if slot
                .compare_exchange(ptr::null_mut(), l, Ordering::Release, Ordering::Relaxed)
                .is_err()
            {
                domain.disconnect(hw, cpu, root);
                // SAFETY: never published.
                drop(unsafe { Box::from_raw(l) });
                drop(lines);
                return refuse(IrqError::Busy);
            }
            lines.0.push(l);
            l
        }
    };
    let entry = Box::into_raw(Box::new(Entry {
        handler,
        line,
        next: AtomicPtr::new(ptr::null_mut()),
        count: AtomicU64::new(0),
        ithread,
    }));
    // SAFETY: the entry is ours until published below.
    if let Some(it) = unsafe { &(*entry).ithread } {
        let _ = it.entry.set(entry.expose_provenance());
        // A line whose threads are bound binds its new one too.
        // SAFETY: the line is registered and we hold the lock.
        let bound = *unsafe { &*line }.threads.lock();
        if let (Some(cpu), Some(t)) = (bound, it.thread.get()) {
            sched::set_bound(t, Some(cpu));
        }
    }
    // Append. Release: the entry is fully built before dispatch can load
    // it.
    // SAFETY: the line is registered and we hold the lock.
    let l = unsafe { &*line };
    // Held while linking, released like a thread's: a shared line that a
    // thread holds masked stays masked until that thread is done.
    l.hold(false);
    let mut link = &l.entries;
    loop {
        let next = link.load(Ordering::Acquire);
        if next.is_null() {
            break;
        }
        // SAFETY: chained entries live until unlinked under the lock.
        link = unsafe { &(*next).next };
    }
    link.store(entry, Ordering::Release);
    drop(lines);
    l.release();
    Ok(Installed { entry })
}

fn start_ithread(name: &'static str, f: ThreadFn, arg: usize) -> Result<Arc<IThread>, IrqError> {
    let it = Arc::new(IThread {
        pending: AtomicBool::new(false),
        exit: AtomicBool::new(false),
        q: WaitQueue::new(),
        thread: Once::new(),
        entry: Once::new(),
    });
    let me = Arc::clone(&it);
    let t = sched::Builder::new(name)
        .priority(Priority::INTERRUPT)
        .spawn(move |s| {
            loop {
                me.q.wait_until(s, || {
                    me.pending.load(Ordering::Acquire) || me.exit.load(Ordering::Acquire)
                });
                if me.exit.load(Ordering::Acquire) {
                    break;
                }
                me.pending.store(false, Ordering::Release);
                f(arg, s);
                me.done();
            }
        })
        .map_err(|_| IrqError::NoThread)?;
    let _ = it.thread.set(t);
    Ok(it)
}

impl IThread {
    /// The thread ran for its line: the last of a level line's woken
    /// threads unmasks it.
    fn done(&self) {
        let Some(&e) = self.entry.get() else { return };
        // SAFETY: the thread is joined before its entry and line are freed.
        let line = unsafe { &*(*core::ptr::with_exposed_provenance::<Entry>(e)).line };
        if line.trigger == Trigger::Level {
            line.release();
        }
    }
}

impl Line {
    /// Adds a hold on the line's mask, masking it now if `mask`.
    fn hold(&self, mask: bool) {
        let mut holds = self.holds.lock();
        *holds += 1;
        if mask {
            self.domain.mask(self.hw);
        }
    }

    /// Drops one hold on the line's mask; the last unmasks it.
    fn release(&self) {
        let mut holds = self.holds.lock();
        *holds -= 1;
        if *holds == 0 && !self.dead.load(Ordering::SeqCst) {
            self.domain.unmask(self.hw);
        }
    }

    /// Binds its interrupt threads to `cpu`, or frees them. With the list
    /// locked, no entry comes or goes meanwhile.
    fn bind_threads(&self, cpu: Option<CpuId>) {
        let _lines = LINES.lock();
        *self.threads.lock() = cpu;
        let mut e = self.entries.load(Ordering::Acquire);
        // SAFETY: a registered line's entries live under the lock.
        while let Some(en) = unsafe { e.as_ref() } {
            if let Some(t) = en.ithread.as_ref().and_then(|it| it.thread.get()) {
                sched::set_bound(t, cpu);
            }
            e = en.next.load(Ordering::Acquire);
        }
    }

    /// Moves the interrupt to `cpu` (`intr_assign_cpu`). `moving` is ours.
    ///
    /// The line is masked all the while, and the CPU it leaves takes what
    /// was under way before and after the hardware changes: so its handlers
    /// never run on both CPUs at once, a level's end of interrupt reaches the
    /// controller before the route changes, and nothing arrives at the old
    /// root id once it is free.
    fn move_to(&self, cpu: CpuId) -> Result<(), IrqError> {
        let from = *self.place.lock();
        if from.cpu == cpu {
            return Ok(());
        }
        let t = table();
        let old = t.slot(from.cpu, from.root).ok_or(IrqError::NoVector)?;
        let me = ptr::from_ref(self).cast_mut();
        self.hold(true);
        settle(from.cpu);
        let mut published = None;
        let moved = self.domain.retarget(self.hw, from, cpu, &mut |root| {
            if published.is_some() {
                return Err(IrqError::Busy);
            }
            let slot = t.slot(cpu, root).ok_or(IrqError::NoVector)?;
            slot.compare_exchange(ptr::null_mut(), me, Ordering::Release, Ordering::Relaxed)
                .map_err(|_| IrqError::Busy)?;
            published = Some(slot);
            Ok(())
        });
        // The slot it arrives at must have the line: the one published, or
        // the old one if the id is the whole machine's (a GIC's).
        let to = moved.and_then(|root| {
            t.slot(cpu, root)
                .filter(|new| ptr::eq(*new, published.unwrap_or(old)))
                .map(|_| Place { cpu, root })
                .ok_or(IrqError::NoVector)
        });
        match to {
            Ok(to) => {
                *self.place.lock() = to;
                settle(from.cpu);
                if published.is_some() {
                    old.store(ptr::null_mut(), Ordering::Release);
                    self.domain.retire(self.hw, from);
                }
            }
            // No slot but `place`'s may have the line when it is freed.
            Err(_) => {
                if let Some(slot) = published {
                    slot.store(ptr::null_mut(), Ordering::Release);
                }
            }
        }
        if self.masked_by_storm.load(Ordering::Relaxed) {
            // It stays masked.
            *self.holds.lock() -= 1;
            return to.map(|_| ());
        }
        self.release();
        // One lost while it was masked, even if it did not move.
        self.domain.raise(self.hw, to.unwrap_or(from));
        to.map(|_| ())
    }
}

/// Returns once CPU `cpu` has taken every interrupt that was pending on it:
/// the calling thread runs there, with interrupts on, and goes back
/// (FreeBSD's `sched_bind` in `apic_free_vector`).
fn settle(cpu: CpuId) {
    let was = sched::bound_cpu();
    sched::move_to(Some(cpu));
    sched::move_to(was);
}

/// Waits until no CPU that began to dispatch `line` before now still does.
fn wait_for_dispatch(line: &Line) {
    core::sync::atomic::fence(Ordering::SeqCst);
    for (cpu, r) in RUNNING
        .iter()
        .enumerate()
        .flat_map(|(cpu, rs)| rs.iter().map(move |r| (cpu, r)))
    {
        let mut spins = 0u64;
        while ptr::eq(r.load(Ordering::Acquire), line) {
            core::hint::spin_loop();
            spins += 1;
            if spins == 1 << 30 {
                sched::lock::report(format_args!(
                    "irq: waiting for hw {}: CPU {cpu} is still dispatching its line",
                    line.hw
                ));
            }
        }
    }
}

impl Installed {
    #[inline]
    fn line(&self) -> &Line {
        // SAFETY: the entry and its line live until `remove`.
        unsafe { &*(*self.entry).line }
    }

    /// The line's number, as `vmstat -i` shows it: its pin's, or an
    /// MSI's from [`MSI_FIRST`] on.
    #[must_use]
    #[inline]
    pub fn number(&self) -> u32 {
        self.line().number
    }

    /// The root id the input arrives at.
    #[must_use]
    pub fn root(&self) -> u32 {
        self.line().place.lock().root
    }

    /// Interrupts handled so far (filter or thread).
    #[must_use]
    pub fn count(&self) -> u64 {
        // SAFETY: as in `line`.
        unsafe { (*self.entry).count.load(Ordering::Relaxed) }
    }

    /// Whether storm detection masked the line.
    #[must_use]
    pub fn storm_masked(&self) -> bool {
        self.line().masked_by_storm.load(Ordering::Relaxed)
    }

    /// Waits until no CPU is still walking the handler's line: a call of its
    /// filter that began before this has ended. Its thread may still run.
    pub fn drain(&self) {
        wait_for_dispatch(self.line());
    }

    /// Unlinks the handler, waits until no CPU is still walking its line,
    /// stops its interrupt thread, and, for the line's last handler, masks
    /// and disconnects the input. When this returns nothing will call the
    /// handler again.
    pub fn remove(self, s: &Sleepable) {
        let e = self.entry;
        // SAFETY: the entry and its line live until freed below.
        let (entry, lp) = unsafe { (&*e, (*e).line.cast_mut()) };
        // SAFETY: as above.
        let line = unsafe { &*lp };
        // The lock keeps the chain still, and the line where it arrives, once
        // nobody is moving it.
        let mut lines = lock_unmoving(s, |_| Some(lp)).0;
        let mut link = &line.entries;
        loop {
            let cur = link.load(Ordering::Acquire);
            if cur.is_null() {
                break;
            }
            if cur == e {
                link.store(entry.next.load(Ordering::Acquire), Ordering::Release);
                break;
            }
            // SAFETY: chained entries live until unlinked under the lock.
            link = unsafe { &(*cur).next };
        }
        line.removers.fetch_add(1, Ordering::Relaxed);
        let last = line.entries.load(Ordering::Acquire).is_null();
        if last {
            let holds = line.holds.lock();
            line.dead.store(true, Ordering::SeqCst);
            line.domain.mask(line.hw);
            drop(holds);
            let at = *line.place.lock();
            if let Some(slot) = table().slot(at.cpu, at.root) {
                slot.store(ptr::null_mut(), Ordering::Release);
            }
            lines.0.retain(|&l| l != lp);
        }
        drop(lines);
        // A CPU that loaded the line before the unlink marked it running
        // first; wait for every such CPU to finish walking it.
        wait_for_dispatch(line);
        if let Some(it) = &entry.ithread {
            it.exit.store(true, Ordering::Release);
            it.q.wake_all();
            if let Some(t) = it.thread.get() {
                let mut yields = 0u64;
                while !t.has_exited() {
                    sched::yield_now();
                    yields += 1;
                    if yields == 1 << 20 {
                        sched::lock::report(format_args!(
                            "irq: removing {} (hw {}): its thread has not exited (state {:?}, \
                             pending {})",
                            entry.handler.name,
                            line.hw,
                            t.state(),
                            it.pending.load(Ordering::Relaxed)
                        ));
                    }
                }
                t.join(s);
            }
            // Woken but never run: it no longer holds the line masked.
            if it.pending.swap(false, Ordering::AcqRel) && !last {
                it.done();
            }
        }
        if last {
            // Another handler's thread may be finishing still, and releases
            // the line then.
            let mut tries = 0;
            while line.removers.load(Ordering::Acquire) != 1 {
                sched::let_run(s, &mut tries);
            }
            let at = *line.place.lock();
            line.domain.disconnect(line.hw, at.cpu, at.root);
        }
        // SAFETY: unlinked, no CPU is walking the line, and its thread is
        // gone: nothing else holds the entry (or, for the last, the line:
        // every other remover is done with it).
        unsafe {
            drop(Box::from_raw(e));
            if last {
                drop(Box::from_raw(lp));
            } else {
                // Not touched after this.
                line.removers.fetch_sub(1, Ordering::Release);
            }
        }
    }
}

/// Runs the handlers for root id `root` on this CPU. Called by the
/// kernel's interrupt entry with interrupts masked, before it signals end
/// of interrupt to the controller, and by a cascaded domain's filter for
/// its inputs. Returns false for an interrupt with no handler.
pub fn dispatch(root: u32, cx: &IrqCx) -> bool {
    let cpu = hal::cpu_id();
    let Some(t) = TABLE.get() else {
        return false;
    };
    let Some(slot) = t.slot(cpu, root) else {
        return false;
    };
    let depth = &DEPTH[cpu.index()];
    let d = depth.load(Ordering::Relaxed);
    let Some(running) = RUNNING[cpu.index()].get(usize::from(d)) else {
        // Cascaded deeper than any platform nests: a loop of domains.
        STRAYS.fetch_add(1, Ordering::Relaxed);
        return false;
    };
    // Load, mark, fence, re-check. A remover unlinks, fences, then waits
    // for marks: either it sees our mark, or we see its unlink.
    let l = slot.load(Ordering::Acquire);
    if l.is_null() {
        STRAYS.fetch_add(1, Ordering::Relaxed);
        return false;
    }
    running.store(l, Ordering::Relaxed);
    core::sync::atomic::fence(Ordering::SeqCst);
    if slot.load(Ordering::Acquire) != l {
        running.store(ptr::null_mut(), Ordering::Release);
        return false;
    }
    // Interrupts are masked: nothing else on this CPU changes the depth
    // until we put it back.
    depth.store(d + 1, Ordering::Relaxed);
    // SAFETY: published by `install` or `move_to`, and `remove` cannot free
    // the line or an entry on it while this CPU's mark names the line (it
    // begins after a move is over, when one slot has the line).
    let line = unsafe { &*l };
    #[cfg(feature = "ktest")]
    if let Some(l) = LAST_CPU.get(line.number as usize) {
        l.store(cpu.0, Ordering::Relaxed);
    }
    let mut claimed = false;
    let mut masked = false;
    let mut e = line.entries.load(Ordering::Acquire);
    while !e.is_null() {
        // SAFETY: as above.
        let entry = unsafe { &*e };
        let result = match entry.handler.filter {
            Some(f) => f(entry.handler.arg, cx),
            None => Filter::Schedule,
        };
        match result {
            Filter::Handled => {
                claimed = true;
                entry.count.fetch_add(1, Ordering::Relaxed);
            }
            Filter::Schedule => {
                claimed = true;
                entry.count.fetch_add(1, Ordering::Relaxed);
                if let Some(it) = &entry.ithread
                    && !it.pending.swap(true, Ordering::AcqRel)
                {
                    if line.trigger == Trigger::Level {
                        line.hold(!masked);
                        masked = true;
                    }
                    it.q.wake_one();
                }
            }
            Filter::Stray => {}
        }
        e = entry.next.load(Ordering::Acquire);
    }
    if !claimed {
        storm_check(t, line);
    }
    depth.store(d, Ordering::Relaxed);
    running.store(ptr::null_mut(), Ordering::Release);
    true
}

/// Counts a stray and masks the line if strays exceed the threshold
/// within a second.
fn storm_check(t: &Table, l: &Line) {
    l.strays.fetch_add(1, Ordering::Relaxed);
    let c = &t.config;
    if c.storm_threshold == 0 {
        return;
    }
    let now = (c.now)();
    let mut w = l.storm.lock();
    if now.saturating_sub(w.1) > c.frequency {
        *w = (0, now);
    }
    w.0 += 1;
    if w.0 > c.storm_threshold && !l.masked_by_storm.swap(true, Ordering::Relaxed) {
        l.domain.mask(l.hw);
    }
}

/// The first number an MSI line gets.
pub const MSI_FIRST: u32 = 64;

/// A new line's number: its pin's, unless it signals by message (or that
/// number is taken), else the first free one from [`MSI_FIRST`].
fn line_number(lines: &Lines, domain: &dyn IrqDomain, hw: u32) -> u32 {
    // SAFETY: registered lines live while the list's lock is held.
    let taken = |n: u32| lines.0.iter().any(|&l| unsafe { (*l).number } == n);
    if domain.pin_numbered() && hw < MSI_FIRST && !taken(hw) {
        return hw;
    }
    (MSI_FIRST..).find(|&n| !taken(n)).unwrap_or(u32::MAX)
}

/// What of a line [`bind`] binds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bind {
    /// The interrupt and its threads (`CPU_WHICH_IRQ`, `intr_event_bind`).
    Both,
    /// The interrupt alone (`CPU_WHICH_INTRHANDLER`).
    Interrupt,
    /// Its threads alone (`CPU_WHICH_ITHREAD`).
    Threads,
}

/// The list of lines, locked while nobody is moving the line `find` names.
fn lock_unmoving(
    s: &Sleepable,
    find: impl Fn(&Lines) -> Option<*mut Line>,
) -> (sync::SpinGuard<'static, Lines>, Option<*mut Line>) {
    let mut tries = 0;
    loop {
        let lines = LINES.lock();
        let l = find(&lines);
        // SAFETY: what `find` names is registered, or its caller's own.
        if l.is_none_or(|l| !unsafe { &*l }.moving.load(Ordering::Acquire)) {
            return (lines, l);
        }
        drop(lines);
        sched::let_run(s, &mut tries);
    }
}

/// The registered line `number`.
fn numbered(lines: &Lines, number: u32) -> Option<*mut Line> {
    // SAFETY: registered lines live while the list's lock is held.
    lines
        .0
        .iter()
        .copied()
        .find(|&l| unsafe { (*l).number } == number)
}

/// Binds line `number`'s interrupt, its threads or both to `cpu`, moving the
/// interrupt there; `None` unbinds, and the interrupt stays where it is
/// (`_intr_event_bind`). It may be in use: no interrupt is lost.
///
/// # Errors
///
/// [`IrqError::NoSuchInput`] if there is no such line, or why its domain
/// cannot move it; nothing is bound then.
pub fn bind(s: &Sleepable, number: u32, cpu: Option<CpuId>, what: Bind) -> Result<(), IrqError> {
    let (lines, l) = lock_unmoving(s, |lines| numbered(lines, number));
    let l = l.ok_or(IrqError::NoSuchInput)?;
    // SAFETY: registered, and not freed before `moving` is clear again.
    let line = unsafe { &*l };
    line.moving.store(true, Ordering::Release);
    drop(lines);
    let threads = *line.threads.lock();
    if what != Bind::Interrupt {
        line.bind_threads(cpu);
    }
    let r = match cpu {
        Some(cpu) if what != Bind::Threads => line.move_to(cpu),
        _ => Ok(()),
    };
    if r.is_ok() && what != Bind::Threads {
        *line.bound.lock() = cpu;
    }
    if r.is_err() && what != Bind::Interrupt {
        line.bind_threads(threads);
    }
    line.moving.store(false, Ordering::Release);
    r
}

/// The CPU line `number`'s interrupt is bound to: `None` if there is no such
/// line, `Some(None)` if it is not bound.
#[must_use]
pub fn bound_cpu(number: u32) -> Option<Option<CpuId>> {
    let lines = LINES.lock();
    // SAFETY: registered lines live while the list's lock is held.
    numbered(&lines, number).map(|l| *unsafe { &*l }.bound.lock())
}

/// As [`bound_cpu`], for the line's interrupt threads.
#[must_use]
pub fn ithread_cpu(number: u32) -> Option<Option<CpuId>> {
    let lines = LINES.lock();
    // SAFETY: as in `bound_cpu`.
    numbered(&lines, number).map(|l| *unsafe { &*l }.threads.lock())
}

/// The CPU that dispatched line `number` last.
#[cfg(feature = "ktest")]
#[must_use]
pub fn last_cpu(number: u32) -> Option<CpuId> {
    let c = LAST_CPU.get(number as usize)?.load(Ordering::Relaxed);
    (c != u32::MAX).then_some(CpuId(c))
}

/// For [`last_cpu`], by the lines' numbers. (Not in the lines: a module's
/// copy of this crate must lay them out as the kernel's does.)
#[cfg(feature = "ktest")]
static LAST_CPU: [AtomicU32; 256] = [const { AtomicU32::new(u32::MAX) }; 256];

/// Every connected line, in the order connected (`intrcnt`'s sources): its
/// number, its handlers' names joined by spaces (`ie_fullname`), and the
/// interrupts its handlers took.
#[must_use]
pub fn sources() -> Vec<(u32, String, u64)> {
    let lines = LINES.lock();
    let mut out = Vec::with_capacity(lines.0.len());
    for &l in &lines.0 {
        // SAFETY: registered lines live until removed from the list, which
        // needs the lock we hold.
        let line = unsafe { &*l };
        let mut names = String::new();
        let mut count = 0;
        let mut e = line.entries.load(Ordering::Acquire);
        // SAFETY: a line's entries live while it is registered.
        while let Some(en) = unsafe { e.as_ref() } {
            if !names.is_empty() {
                names.push(' ');
            }
            names.push_str(en.handler.name);
            count += en.count.load(Ordering::Relaxed);
            e = en.next.load(Ordering::Acquire);
        }
        out.push((line.number, names, count));
    }
    out
}

/// Interrupts that arrived with no handler installed.
#[must_use]
pub fn strays() -> u64 {
    STRAYS.load(Ordering::Relaxed)
}
