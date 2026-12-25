// SPDX-License-Identifier: BSD-2-Clause
//! Registers that are there only while the device has power
//! (docs/drivers/model.md §8.5).
//!
//! A driver that lets its device sleep gives its registers to a
//! [`Powered`], and reaches them only through a hold on its power: an
//! [`On`], for a scope, or a [`Kept`], for work that outlives one (a job in
//! flight). The device stays on while anyone holds it, so a hold is for a
//! busy period, not for one access. When it has been idle for a while its
//! supplies are taken down, by the [`Sequence`] that brought them up,
//! backwards.
//!
//! - [`Powered::hold`] switches the device on if it is off. It sleeps, so
//!   it is called before a driver's own locks are taken.
//! - [`Powered::try_hold`] never sleeps, and gives nothing if the device
//!   is off. An interrupt handler uses it: a device without power has not
//!   interrupted, so nothing means "not ours". While the handler has its
//!   hold the power stays, so nothing needs to wait for handlers before
//!   it falls; [`Runtime::suspend`] masks the device's interrupts.
//!
//! What a change that failed left behind has a name: [`Fault`]. When the
//! driver detaches the framework keeps the device on for `stop`, then
//! takes the power down and the registers back, whoever still refers to
//! the [`Powered`]: a hold fails with [`PowerError::Closed`] from then on.

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use sched::lock::{LockClass, Mutex};
use sched::{Sleepable, WaitQueue};
use sync::SpinLock;

use crate::holds::Holds;
pub use crate::holds::Phase;
use crate::provider::{ClockHandle, Micros, PerfLevel, PowerVote, ProviderError, ResetHandle};

/// Outside the providers' lock, inside nothing of a driver's.
static CHANGE: LockClass = LockClass::new("device power", 255);

/// How long the idle thread sleeps when there is nothing to time.
const PARKED_NS: u64 = 3_600_000_000_000;

/// One supply, or one thing to do to the supplies, on the way up; undone on
/// the way down.
pub trait Step: Send {
    /// On the way up.
    ///
    /// # Errors
    ///
    /// The step did not happen: it is not undone.
    fn up(&mut self, s: &Sleepable) -> Result<(), ProviderError>;
    /// On the way down.
    ///
    /// # Errors
    ///
    /// What it switched may still be on. The device is
    /// [`Phase::Faulted`]; this is called again when the driver detaches,
    /// and may then succeed without doing more (a clock counts its enable
    /// as gone either way).
    fn down(&mut self, s: &Sleepable) -> Result<(), ProviderError>;
}

impl Step for PowerVote {
    fn up(&mut self, s: &Sleepable) -> Result<(), ProviderError> {
        self.set(s, PerfLevel::ON)
    }
    fn down(&mut self, s: &Sleepable) -> Result<(), ProviderError> {
        self.set(s, PerfLevel::OFF)
    }
}

impl Step for ClockHandle {
    fn up(&mut self, s: &Sleepable) -> Result<(), ProviderError> {
        self.enable(s)
    }
    fn down(&mut self, s: &Sleepable) -> Result<(), ProviderError> {
        self.disable(s)
    }
}

/// A reset line pulsed on the way up; nothing on the way down.
pub(crate) struct Pulse(pub(crate) ResetHandle, pub(crate) Micros);

impl Step for Pulse {
    fn up(&mut self, s: &Sleepable) -> Result<(), ProviderError> {
        self.0.pulse(s, self.1)
    }
    fn down(&mut self, _: &Sleepable) -> Result<(), ProviderError> {
        Ok(())
    }
}

/// Time for a supply to settle.
pub(crate) struct Wait(pub(crate) Micros);

impl Step for Wait {
    fn up(&mut self, s: &Sleepable) -> Result<(), ProviderError> {
        crate::manager::try_sleep_ns(s, u64::from(self.0.0) * 1000);
        Ok(())
    }
    fn down(&mut self, _: &Sleepable) -> Result<(), ProviderError> {
        Ok(())
    }
}

/// A device's supplies in the order they come up.
pub struct Sequence {
    steps: Vec<Box<dyn Step>>,
    /// How many of them are up.
    up: usize,
}

impl core::fmt::Debug for Sequence {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Sequence({} of {})", self.up, self.steps.len())
    }
}

impl Sequence {
    /// The sequence of `steps`, none of them done.
    #[must_use]
    pub fn new(steps: Vec<Box<dyn Step>>) -> Self {
        Self { steps, up: 0 }
    }

    /// Adds a step at the end (what only the driver can do, such as a
    /// register of a block of its own).
    pub fn push(&mut self, step: Box<dyn Step>) {
        self.steps.push(step);
    }

    fn raise(&mut self, s: &Sleepable) -> Result<(), Fault> {
        while let Some(step) = self.steps.get_mut(self.up) {
            step.up(s).map_err(|why| Fault {
                step: self.up,
                rising: true,
                why,
            })?;
            self.up += 1;
        }
        Ok(())
    }

    /// Gives the supplies' handles back, the last to come up first: a step
    /// that did not go down withdraws what it asked for as it drops.
    fn release(&mut self) {
        while self.steps.pop().is_some() {}
        self.up = 0;
    }

    fn lower(&mut self, s: &Sleepable) -> Result<(), Fault> {
        while let Some(at) = self.up.checked_sub(1) {
            self.steps[at].down(s).map_err(|why| Fault {
                step: at,
                rising: false,
                why,
            })?;
            self.up = at;
        }
        Ok(())
    }
}

/// Where a change of power stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault {
    /// The step that failed, from 0 in the order they come up.
    pub step: usize,
    /// On the way up, or down.
    pub rising: bool,
    /// What its provider said.
    pub why: ProviderError,
}

/// Why there is no hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerError {
    /// A supply did not come up. Those before it are down again: the
    /// device is off, and another try may work.
    Supply(Fault),
    /// The supplies came up and the device did not
    /// ([`Runtime::resume`]). It is off again.
    Device(&'static str),
    /// An earlier change stopped part-way and could not be undone. The
    /// device stays as it is until its driver detaches.
    Faulted(Fault),
    /// The driver has detached.
    Closed,
}

impl From<PowerError> for crate::AttachError {
    fn from(e: PowerError) -> Self {
        match e {
            PowerError::Supply(f) | PowerError::Faulted(f) => {
                Self::Resource(crate::ResourceError::Provider(f.why))
            }
            PowerError::Device(why) => Self::Device(why),
            PowerError::Closed => Self::Device("its power is closed"),
        }
    }
}

/// The device has work after all: its power stays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stay;

/// What a driver keeps behind its device's power: the registers, and what it
/// needs to put them back.
///
/// Both functions run with the power's lock held: of the [`Powered`] they
/// may call [`Powered::try_hold`] (which gives nothing) and
/// [`Powered::phase`], and nothing that sleeps for that lock.
pub trait Runtime: Send + Sync + 'static {
    /// The supplies are up: makes the device usable. No one else reaches
    /// the registers meanwhile. The first time is at the first hold, which
    /// may be detach's if attach took none.
    ///
    /// # Errors
    ///
    /// What did not work: the supplies are taken down again.
    fn resume(&self, s: &Sleepable) -> Result<(), &'static str>;

    /// The device has been idle and is about to lose its power. No one
    /// else reaches the registers meanwhile. It masks the device's
    /// interrupts, stops its direct memory access, and takes back any
    /// mapping of the registers a program has.
    ///
    /// # Errors
    ///
    /// [`Stay`], having changed nothing.
    fn suspend(&self, s: &Sleepable) -> Result<(), Stay>;
}

struct Change {
    sequence: Sequence,
    fault: Option<Fault>,
}

/// A device's registers, `T`, and its power.
pub struct Powered<T> {
    /// `None` once closed.
    regs: UnsafeCell<Option<T>>,
    holds: Holds,
    change: Mutex<Change>,
    /// When the last hold was dropped.
    since: AtomicU64,
    /// Where the idle thread sleeps.
    idle: WaitQueue,
    quit: AtomicBool,
    thread: SpinLock<Option<Arc<sched::Thread>>>,
}

// SAFETY: every field but `regs` may be shared already (`Change` is `Send`,
// as `Step` is, and behind a mutex). `regs` is read through a shared reference by whoever has a hold,
// and by the one thread that has `change` locked while no one can take a
// hold; it is written only by `close`, which has `change` locked, after new
// holds are refused and the last one is gone.
unsafe impl<T: Send + Sync> Sync for Powered<T> {}

impl<T> core::fmt::Debug for Powered<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Powered")
            .field("phase", &self.holds.phase())
            .field("holds", &self.holds.count())
            .finish_non_exhaustive()
    }
}

impl<T: Runtime> Powered<T> {
    /// See [`crate::AttachCx::powered`]: whoever makes one closes it, in
    /// thread context, or its last reference would take the registers with
    /// it wherever that is dropped.
    pub(crate) fn new(regs: T, sequence: Sequence) -> Arc<Self> {
        Arc::new(Self {
            regs: UnsafeCell::new(Some(regs)),
            holds: Holds::new(),
            change: Mutex::new(
                &CHANGE,
                Change {
                    sequence,
                    fault: None,
                },
            ),
            since: AtomicU64::new(0),
            idle: WaitQueue::new(),
            quit: AtomicBool::new(false),
            thread: SpinLock::new(None),
        })
    }

    /// What the power is doing.
    #[must_use]
    pub fn phase(&self) -> Phase {
        self.holds.phase()
    }

    /// Where a change stopped, if the device is [`Phase::Faulted`].
    pub fn fault(&self, s: &Sleepable) -> Option<Fault> {
        self.change.lock(s).fault
    }

    /// A hold if the device is on, in any context.
    #[must_use]
    pub fn try_hold(&self) -> Option<On<'_, T>> {
        // Made only if there is a hold: dropping an `On` gives one back.
        self.holds.take().then(|| On(self))
    }

    /// A hold, switching the device on if it is off. Not for the threaded
    /// interrupt handler of a driver whose handlers are serialized: the
    /// serializer's lock is inside this one.
    ///
    /// # Errors
    ///
    /// See [`PowerError`].
    pub fn hold(&self, s: &Sleepable) -> Result<On<'_, T>, PowerError> {
        if let Some(on) = self.try_hold() {
            return Ok(on);
        }
        // Whoever is changing it finishes first.
        let mut c = self.change.lock(s);
        match self.holds.phase() {
            Phase::Closed => return Err(PowerError::Closed),
            Phase::Faulted => {
                return Err(c.fault.map_or(PowerError::Closed, PowerError::Faulted));
            }
            // Someone else switched it on, and only one who has the lock
            // switches it off.
            Phase::On => return self.try_hold().ok_or(PowerError::Closed),
            Phase::Off | Phase::Rising | Phase::Falling => {}
        }
        self.holds.set(Phase::Rising, 0);
        let failed = match c.sequence.raise(s) {
            Err(f) => Some(PowerError::Supply(f)),
            Ok(()) => self
                .behind()
                .and_then(|r| r.resume(s).err())
                .map(PowerError::Device),
        };
        if let Some(e) = failed {
            return Err(match c.sequence.lower(s) {
                Ok(()) => {
                    self.holds.set(Phase::Off, 0);
                    e
                }
                Err(f) => PowerError::Faulted(self.break_off(&mut c, f)),
            });
        }
        self.holds.set(Phase::On, 1);
        drop(c);
        self.idle.wake_all();
        Ok(On(self))
    }

    /// The registers, for the one who changes the power.
    fn behind(&self) -> Option<&T> {
        // SAFETY: called with `change` locked and the phase rising or
        // falling: `close`, the only writer, waits for the lock.
        unsafe { &*self.regs.get() }.as_ref()
    }

    fn break_off(&self, c: &mut Change, f: Fault) -> Fault {
        c.fault = Some(f);
        self.holds.set(Phase::Faulted, 0);
        if let Some(m) = crate::manager::try_manager() {
            m.log(format_args!(
                "power: step {} failed on the way {}: {:?}; the device stays as it is",
                f.step,
                if f.rising { "up" } else { "down" },
                f.why
            ));
        }
        f
    }

    /// Switches the device off if no one holds it; whether it did. The
    /// idle thread does this ([`crate::StartCx::sleep_when_idle`]).
    pub fn fall(&self, s: &Sleepable) -> bool {
        let mut c = self.change.lock(s);
        // Not while its driver stops ([`Managed::pin`]).
        if self.quit.load(Ordering::Relaxed) || !self.holds.fall() {
            return false;
        }
        if self.behind().is_some_and(|r| r.suspend(s).is_err()) {
            // Not before another idle period.
            self.since.store(sched::now_ns(), Ordering::Relaxed);
            self.holds.set(Phase::On, 0);
            // The idle thread may have seen it falling, and gone to sleep.
            self.idle.wake_all();
            return false;
        }
        match c.sequence.lower(s) {
            Ok(()) => {
                self.holds.set(Phase::Off, 0);
                true
            }
            Err(f) => {
                self.break_off(&mut c, f);
                false
            }
        }
    }

    /// The idle thread: switches the device off once no one has held it
    /// for `after` nanoseconds.
    fn watch(&self, s: &Sleepable, after: u64) {
        while !self.quit.load(Ordering::Acquire) {
            let on = self.holds.phase() == Phase::On;
            let left = if !on {
                PARKED_NS
            } else if self.holds.count() > 0 {
                after
            } else {
                let idle = sched::now_ns().saturating_sub(self.since.load(Ordering::Relaxed));
                after.saturating_sub(idle)
            };
            if left == 0 {
                self.fall(s);
                continue;
            }
            crate::manager().wait_timeout(
                s,
                &self.idle,
                &mut || self.quit.load(Ordering::Acquire) || !on && self.holds.phase() == Phase::On,
                left,
            );
        }
    }

    pub(crate) fn start_watch(self: &Arc<Self>, after: Micros) -> bool {
        if self.thread.lock().is_some() {
            return false;
        }
        let me = Arc::clone(self);
        let ns = (u64::from(after.0) * 1000).max(1);
        match sched::Builder::new("devpower")
            .priority(sched::Priority::KERNEL)
            .spawn(move |s| me.watch(s, ns))
        {
            Ok(t) => {
                *self.thread.lock() = Some(t);
                true
            }
            Err(_) => false,
        }
    }
}

impl<T> Powered<T> {
    /// The registers, for one who has a hold.
    fn held(&self) -> &T {
        // SAFETY: there is a hold, so `close` has not got to writing.
        match unsafe { &*self.regs.get() } {
            Some(r) => r,
            None => unreachable!("a hold on closed registers"),
        }
    }

    fn let_go(&self) {
        // Before the hold goes: the idle thread reads it after.
        self.since.store(sched::now_ns(), Ordering::Relaxed);
        self.holds.drop_one();
    }
}

/// A hold for a scope: the device is on, and these are its registers.
#[must_use = "the device may be switched off once this is dropped"]
pub struct On<'a, T>(&'a Powered<T>);

impl<T> On<'_, T> {
    /// A hold that outlives the scope. `of` is what this is a hold on.
    ///
    /// # Panics
    ///
    /// If `of` is another device's.
    pub fn keep(&self, of: &Arc<Powered<T>>) -> Kept<T> {
        assert!(core::ptr::eq(self.0, &raw const **of), "another device");
        of.holds.again();
        Kept(Arc::clone(of))
    }
}

impl<T> core::ops::Deref for On<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.0.held()
    }
}

impl<T> Drop for On<'_, T> {
    fn drop(&mut self) {
        self.0.let_go();
    }
}

/// A hold for work that outlives a scope, dropped in any context when it is
/// done. A driver drops those it has in `stop`: closing waits for them.
#[must_use = "the device may be switched off once this is dropped"]
pub struct Kept<T>(Arc<Powered<T>>);

impl<T> core::ops::Deref for Kept<T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.0.held()
    }
}

impl<T> Drop for Kept<T> {
    fn drop(&mut self) {
        self.0.let_go();
    }
}

impl<T> core::fmt::Debug for On<'_, T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "On({:?})", self.0)
    }
}

impl<T> core::fmt::Debug for Kept<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Kept({:?})", self.0)
    }
}

/// Ends what a device's driver kept behind its power, the last made first
/// (it may hold an earlier one): switched off and taken back if the device
/// has `stopped`, and otherwise left as it is until the next boot.
pub(crate) fn end(power: Vec<Arc<dyn Managed>>, stopped: bool, s: &Sleepable) {
    for p in power.into_iter().rev() {
        if stopped {
            p.close(s);
        } else {
            // Its last reference would give the supplies back.
            core::mem::forget(p);
        }
    }
}

/// A binding's side of a [`Powered`]: what detach does with it. Public only
/// for the kernel's export table to name (docs/drivers/modules.md §5.3).
#[doc(hidden)]
pub trait Managed: Send + Sync {
    /// Before `stop`: ends the idle thread and switches the device on, to
    /// stay on.
    fn pin(&self, s: &Sleepable) -> Result<(), PowerError>;
    /// After the instance has gone: waits for the last hold, takes the
    /// power down and drops the registers.
    fn close(&self, s: &Sleepable);
}

impl<T: Runtime> Managed for Powered<T> {
    fn pin(&self, s: &Sleepable) -> Result<(), PowerError> {
        {
            // Under the lock: from here on `fall` leaves it on.
            let _c = self.change.lock(s);
            self.quit.store(true, Ordering::Release);
        }
        self.idle.wake_all();
        let t = self.thread.lock().take();
        if let Some(t) = t {
            t.join(s);
        }
        self.hold(s).map(drop)
    }

    fn close(&self, s: &Sleepable) {
        {
            let _c = self.change.lock(s);
            self.holds.close();
        }
        // Without the lock: a holder may ask for one more hold, and is
        // refused under it.
        let mut waited_ms = 0u64;
        while self.holds.count() != 0 {
            sched::yield_now();
            waited_ms += crate::manager::try_sleep_ms(s, 1);
            if waited_ms >= 5000 {
                waited_ms = 0;
                if let Some(m) = crate::manager::try_manager() {
                    m.log(format_args!(
                        "power: {} hold(s) still there after 5 s of closing",
                        self.holds.count()
                    ));
                }
            }
        }
        let mut c = self.change.lock(s);
        let lowered = c.sequence.lower(s);
        if let Err(f) = lowered
            && let Some(m) = crate::manager::try_manager()
        {
            m.log(format_args!(
                "power: step {} did not go down at detach: {:?}",
                f.step, f.why
            ));
        }
        // Its supplies' handles go back with the binding's other grants.
        c.sequence.release();
        // SAFETY: closed, so no new holds, and the last one is gone (seen
        // with acquire ordering); the other reader has `change` locked.
        let regs = unsafe { &mut *self.regs.get() }.take();
        drop(c);
        drop(regs);
    }
}

/// What a module's [`Powered`] calls: it is generic, so its code is the module's
/// (docs/drivers/modules.md §5.3).
pub(crate) fn exports() {
    export::keep!(
        Holds::again,
        Holds::close,
        Holds::count,
        Holds::drop_one,
        Holds::fall,
        Holds::new,
        Holds::phase,
        Holds::set,
        Holds::take,
        Sequence::lower,
        Sequence::raise,
        Sequence::release,
        <crate::AttachError as From<PowerError>>::from,
        &raw const CHANGE,
    );
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::sync::Mutex as StdMutex;

    use super::*;

    /// A device of three supplies, 0 the first up. Its register may be
    /// touched only while all are on.
    #[derive(Default)]
    struct Device {
        on: StdMutex<[bool; 3]>,
        /// The step and direction that fail, each time.
        fails: StdMutex<Vec<(usize, bool)>>,
        broken: AtomicBool,
        busy: AtomicBool,
        resumed: AtomicU64,
        dropped: AtomicBool,
    }

    struct Supply(Arc<Device>, usize);

    impl Supply {
        fn set(&self, up: bool) -> Result<(), ProviderError> {
            if self.0.fails.lock().unwrap().contains(&(self.1, up)) {
                return Err(ProviderError::Timeout);
            }
            let mut on = self.0.on.lock().unwrap();
            // In order up, backwards down.
            assert!(on[..self.1].iter().all(|&x| x));
            assert!(on[self.1 + 1..].iter().all(|&x| !x));
            on[self.1] = up;
            Ok(())
        }
    }

    impl Step for Supply {
        fn up(&mut self, _: &Sleepable) -> Result<(), ProviderError> {
            self.set(true)
        }
        fn down(&mut self, _: &Sleepable) -> Result<(), ProviderError> {
            self.set(false)
        }
    }

    struct Regs(Arc<Device>);

    impl Regs {
        fn touch(&self) {
            assert_eq!(*self.0.on.lock().unwrap(), [true; 3], "touched while off");
        }
    }

    impl Drop for Regs {
        fn drop(&mut self) {
            self.0.dropped.store(true, Ordering::SeqCst);
        }
    }

    impl Runtime for Regs {
        fn resume(&self, _: &Sleepable) -> Result<(), &'static str> {
            self.touch();
            self.0.resumed.fetch_add(1, Ordering::SeqCst);
            if self.0.broken.load(Ordering::SeqCst) {
                return Err("no answer");
            }
            Ok(())
        }
        fn suspend(&self, _: &Sleepable) -> Result<(), Stay> {
            self.touch();
            if self.0.busy.load(Ordering::SeqCst) {
                return Err(Stay);
            }
            Ok(())
        }
    }

    fn device() -> (Arc<Device>, Arc<Powered<Regs>>) {
        let d = Arc::new(Device::default());
        let steps = (0..3)
            .map(|k| Box::new(Supply(d.clone(), k)) as Box<dyn Step>)
            .collect();
        let p = Powered::new(Regs(d.clone()), Sequence::new(steps));
        (d, p)
    }

    fn s() -> Sleepable {
        // SAFETY: a host thread may block.
        unsafe { Sleepable::assume() }
    }

    fn on(d: &Device) -> [bool; 3] {
        *d.on.lock().unwrap()
    }

    #[test]
    fn a_hold_brings_it_up_and_keeps_it() {
        let (d, p) = device();
        assert_eq!(p.phase(), Phase::Off);
        assert!(p.try_hold().is_none(), "an interrupt while off is not ours");
        assert!(!p.fall(&s()), "it is off");
        let a = p.hold(&s()).unwrap();
        a.touch();
        // Others join without another change.
        let b = p.try_hold().unwrap();
        let job = b.keep(&p);
        drop((a, b));
        assert!(!p.fall(&s()), "the job has it");
        job.touch();
        drop(job);
        assert!(p.fall(&s()));
        assert_eq!((p.phase(), on(&d)), (Phase::Off, [false; 3]));
        assert!(p.try_hold().is_none());
        p.hold(&s()).unwrap().touch();
        assert_eq!(d.resumed.load(Ordering::SeqCst), 2);
        // Work that came in keeps it on.
        d.busy.store(true, Ordering::SeqCst);
        assert!(!p.fall(&s()));
        p.try_hold().unwrap().touch();
    }

    #[test]
    fn a_supply_that_does_not_come_up_leaves_it_off() {
        let (d, p) = device();
        d.fails.lock().unwrap().push((2, true));
        let fault = Fault {
            step: 2,
            rising: true,
            why: ProviderError::Timeout,
        };
        assert_eq!(p.hold(&s()).unwrap_err(), PowerError::Supply(fault));
        assert_eq!((p.phase(), on(&d)), (Phase::Off, [false; 3]));
        d.fails.lock().unwrap().clear();
        // The device itself does not come up: off too.
        d.broken.store(true, Ordering::SeqCst);
        assert_eq!(p.hold(&s()).unwrap_err(), PowerError::Device("no answer"));
        assert_eq!((p.phase(), on(&d)), (Phase::Off, [false; 3]));
        d.broken.store(false, Ordering::SeqCst);
        p.hold(&s()).unwrap().touch();
    }

    #[test]
    fn a_change_that_can_not_be_undone_has_a_name() {
        let (d, p) = device();
        drop(p.hold(&s()).unwrap());
        d.fails.lock().unwrap().push((1, false));
        assert!(!p.fall(&s()));
        let fault = Fault {
            step: 1,
            rising: false,
            why: ProviderError::Timeout,
        };
        assert_eq!(p.phase(), Phase::Faulted);
        assert_eq!(p.fault(&s()), Some(fault));
        assert_eq!(on(&d), [true, true, false]);
        // Nothing reaches the registers, and nothing changes it.
        assert!(p.try_hold().is_none());
        assert_eq!(p.hold(&s()).unwrap_err(), PowerError::Faulted(fault));
        assert!(!p.fall(&s()));
        // Detach tries once more to take down what is left.
        d.fails.lock().unwrap().clear();
        assert!(p.pin(&s()).is_err());
        p.close(&s());
        assert_eq!(on(&d), [false; 3]);
        assert!(d.dropped.load(Ordering::SeqCst));

        // The same on the way up: step 2 fails, and undoing step 0 does.
        let (d, p) = device();
        d.fails.lock().unwrap().extend([(2, true), (0, false)]);
        assert!(matches!(
            p.hold(&s()).unwrap_err(),
            PowerError::Faulted(Fault { step: 0, .. })
        ));
        assert_eq!(on(&d), [true, false, false]);
    }

    #[test]
    fn detach_takes_the_registers_whoever_still_refers_to_them() {
        let (d, p) = device();
        drop(p.hold(&s()).unwrap());
        assert!(p.fall(&s()));
        // `stop` finds it on, and there until it returns.
        p.pin(&s()).unwrap();
        p.try_hold().unwrap().touch();
        assert!(!p.fall(&s()));
        p.close(&s());
        assert_eq!((p.phase(), on(&d)), (Phase::Closed, [false; 3]));
        assert!(d.dropped.load(Ordering::SeqCst), "with `p` still there");
        assert!(p.try_hold().is_none());
        assert_eq!(p.hold(&s()).unwrap_err(), PowerError::Closed);
        assert!(!p.fall(&s()));
    }
}
