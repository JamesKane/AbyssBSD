// SPDX-License-Identifier: BSD-2-Clause
//! The triggers that start and stop a D700's power management
//! (docs/graphics/southern-islands.md §13). The driver starts it by itself
//! ([`SiPower::start`]) unless `hw.drmn.kms` is 0; each run asked for by a
//! sysctl is made on its own kernel thread, and waits after it logs a step
//! and before it makes it, so that a hang names the last one. The order, the
//! checks and the lifecycle are `amdgpu::si::bring_up`'s.
//!
//! It is started from power on, or on engines that `si_engines` has brought
//! up, before `si_render` gives them to programs. It then runs beside the
//! programs' jobs, and is shut down before the engines are turned off.
//!
//! - `dev.drmn.N.si_power` (write): 0 makes the checks only, which write
//!   nothing but the power controller's index register; 1 to 5 makes the
//!   checks and then the steps up to that one (golden settings, memory
//!   engine, set up, enable, first switch; the first two are made already
//!   if the engines are up). One run that writes per boot or reset
//!   ([`super::reset`]).
//! - `dev.drmn.N.si_allow_display` (write 1 or 0): whether a run may be made
//!   on a GPU that shows a picture; 0 unless written.
//! - `dev.drmn.N.si_shutdown` (write 1): shut power management down.
//! - `dev.drmn.N.si_state` (read-only): where this GPU's has got to, and the
//!   level it runs and its temperature now.
//!
//! While power management runs, a thread of its own watches the GPU's
//! temperature every second, and the Mac's power limit as soon as `asmc` says
//! it changed.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;

use core::sync::atomic::{AtomicBool, Ordering};

use abi::errno::Errno;
use amdgpu::si::bring_up::{self, Event, Files, From, LevelClocks, Machine, Pictures, Power, Step};
use amdgpu::si::dpm::{Change, Heads, RegisterIo};
use amdgpu::si::firmware::file;
use sched::{Sleepable, WaitQueue};
use sync::SpinLock;
use vgapci::Aperture;

use super::render::SiRender;
use super::{Turn, Writing, sleep};

/// The wait after a step's line is logged, so that it reaches the screen (the
/// terminal draws later than the line is printed) and any listener before
/// the step is made: a hang then has its step named.
pub(super) const BEFORE_A_STEP_NS: u64 = 1_000_000_000;

/// How often the watching looks at the temperature.
const WATCH_EVERY_NS: u64 = 1_000_000_000;

/// The directory of the controller's and the memory engine's firmware, in
/// the images' names (`drm::read_firmware`).
pub(super) const FIRMWARE_DIRECTORY: &str = "amdgpu";

/// One D700's power management.
pub(crate) struct SiPower {
    aperture: Weak<Aperture>,
    name: String,
    /// The GPU's, which a run needs too: the engines are neither started nor
    /// stopped under it, and no program has them.
    gpu: Arc<Turn>,
    /// Whoever has this one has the state out. It is power management's own,
    /// so that it is watched over while programs have the engines.
    turn: Turn,
    state: SpinLock<Power>,
    /// The engines are up.
    on_engines: AtomicBool,
    /// Whose jobs a switch of the clocks waits for.
    jobs: SpinLock<Weak<SiRender>>,
    /// The lowest and the highest level's clocks, as the state last was.
    clocks: SpinLock<Option<[LevelClocks; 2]>>,
    /// The state in words, as it was last put back.
    words: SpinLock<Arc<str>>,
    /// The driver started it by itself: no wait before a step.
    by_itself: AtomicBool,
    /// Runs on a GPU with a picture are allowed.
    allow_display: AtomicBool,
    /// A thread is watching: there is never a second.
    watching: AtomicBool,
    /// The driver is stopping: the watching ends.
    stopping: AtomicBool,
    /// The Mac's limit changed: the watching looks at once.
    limit_changed: AtomicBool,
    wake: WaitQueue,
}

impl core::fmt::Debug for SiPower {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SiPower")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl SiPower {
    /// How long [`SiPower::start_over`] waits: a look takes far less.
    const WATCH_ENDS_MS: u32 = 5_000;

    pub(crate) fn new(name: String, aperture: Weak<Aperture>, gpu: Arc<Turn>) -> Self {
        Self {
            aperture,
            name,
            gpu,
            turn: Turn::default(),
            state: SpinLock::new(Power::default()),
            on_engines: AtomicBool::new(false),
            jobs: SpinLock::new(Weak::new()),
            clocks: SpinLock::new(None),
            words: SpinLock::new(describe(&Power::default()).into()),
            by_itself: AtomicBool::new(false),
            allow_display: AtomicBool::new(false),
            watching: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            limit_changed: AtomicBool::new(false),
            wake: WaitQueue::new(),
        }
    }

    fn log(&self, args: core::fmt::Arguments<'_>) {
        bus::manager().log(format_args!("{}: {args}", self.name));
    }

    /// Takes the state to work on it, if no one else has it.
    fn take(&self) -> Option<Power> {
        self.turn
            .take()
            .then(|| core::mem::take(&mut *self.state.lock()))
    }

    /// [`SiPower::take`], waiting for whoever has it, for a bounded time.
    fn take_waiting(&self, s: &Sleepable) -> Option<Power> {
        self.turn
            .wait(s)
            .then(|| core::mem::take(&mut *self.state.lock()))
    }

    fn put(&self, power: Power) {
        // Put into words before the locks: that allocates.
        let words: Arc<str> = describe(&power).into();
        *self.words.lock() = words;
        *self.clocks.lock() = power.clocks();
        *self.state.lock() = power;
        self.turn.give();
    }

    /// Runs `work` with the machine over this GPU's registers.
    fn with_machine(
        &self,
        s: &Sleepable,
        gpu: &Aperture,
        work: impl FnOnce(&Machine<'_, RegisterIo<'_>>),
    ) {
        let registers = Writing(gpu);
        let delay = |us| bus::manager().delay_us(us);
        let now = || sched::now_ns() / 1000;
        let bios = bring_up::bios_registers(&registers, &delay, &super::now_us);
        let report = |event| {
            self.log(format_args!("power: {event:?}"));
            // Relaxed: set before the only runs it is for.
            if matches!(event, Event::Before(_)) && !self.by_itself.load(Ordering::Relaxed) {
                sleep(s, BEFORE_A_STEP_NS);
            }
        };
        // The lock is not held while waiting.
        let settle = || {
            let jobs = self.jobs.lock().upgrade();
            if let Some(jobs) = jobs {
                jobs.settle(s);
            }
        };
        work(&Machine {
            registers: &registers,
            bios: &bios,
            link_status: crate::amd::si::link_status(gpu),
            delay_us: &delay,
            now_us: &now,
            settle: &settle,
            report: &report,
        });
    }

    fn files(&self, s: &Sleepable, gpu: &Aperture) -> Option<Files> {
        let Some(rom) = crate::amd::si::vbios_image(gpu) else {
            self.log(format_args!("power: no video BIOS in VFCT"));
            return None;
        };
        let read = |name: &str| -> Option<Vec<u8>> {
            let path = alloc::format!("{FIRMWARE_DIRECTORY}/{name}");
            drm::read_firmware(s, &path)
                .map_err(|e| self.log(format_args!("power: {path} not read: {e:?}")))
                .ok()
        };
        Some(Files {
            rom,
            controller: read(file::SMC)?,
            memory: read(file::MC)?,
        })
    }

    /// A run: the checks, and the steps up to `last`. Whether it started
    /// power management that is to be watched.
    fn run(&self, s: &Sleepable, power: &mut Power, last: Option<Step>) -> bool {
        let Some(gpu) = self.aperture.upgrade() else {
            return false;
        };
        let Some(files) = self.files(s, &gpu) else {
            return false;
        };
        // Under the GPU's turn: it does not change meanwhile.
        let from = if self.on_engines.load(Ordering::Acquire) {
            From::Engines
        } else {
            From::PowerOn
        };
        self.log(format_args!(
            "power: checking, then steps up to {last:?}, from {from:?}"
        ));
        // Relaxed: a setting, read once for the run.
        let pictures = if self.allow_display.load(Ordering::Relaxed) {
            Pictures::Allowed
        } else {
            Pictures::Refused
        };
        let mut wrote = false;
        let mut watched = false;
        self.with_machine(s, &gpu, |machine| {
            match power.start(machine, files, last, pictures, from) {
                Ok(to_watch) => {
                    watched = to_watch;
                    wrote = last.is_some();
                    self.log(format_args!("power: finished: {}", describe(power)));
                }
                Err(refusal) => self.log(format_args!("power: refused: {refusal:?}")),
            }
        });
        // What the run left, to compare with what attach found.
        if wrote && !self.by_itself.load(Ordering::Relaxed) {
            let log = |args: core::fmt::Arguments<'_>| self.log(args);
            crate::amd::si::log_registers(&gpu, &log);
            if matches!(power, Power::Running(_)) {
                crate::amd::si::log_sensors(&gpu, &log);
            }
        }
        watched
    }

    /// The driver's own start, on engines that are up and under the turn the
    /// caller has at the GPU. Whether the GPU can be used: refused before
    /// anything was written, it stays at the clocks the firmware set; after a
    /// failure it is not to be used.
    pub(crate) fn start(self: &Arc<Self>, s: &Sleepable) -> bool {
        let Some(mut power) = self.take() else {
            return false;
        };
        // Relaxed: the run below is this thread's.
        self.by_itself.store(true, Ordering::Relaxed);
        self.allow_display.store(true, Ordering::Relaxed);
        let watch = self.run(s, &mut power, Some(Step::FirstSwitch));
        let refused = matches!(power, Power::Untouched);
        self.put(power);
        if !watch {
            return refused;
        }
        let me = Arc::clone(self);
        let watching = sched::spawn("si-power", sched::Priority::KERNEL, move |s| me.watch(s));
        // Not unwatched.
        if watching.is_err()
            && let Some(mut power) = self.take_waiting(s)
        {
            self.shut_down_taken(s, &mut power);
            self.put(power);
        }
        watching.is_ok()
    }

    /// `si_power`'s write: a run on its own thread.
    fn request(self: &Arc<Self>, number: i32) -> Result<(), Errno> {
        let last = match number {
            0 => None,
            n => Some(Step::from_number(n).ok_or(Errno::EINVAL)?),
        };
        if !self.gpu.take() {
            return Err(Errno::EBUSY);
        }
        let started = self.take().ok_or(Errno::EBUSY).and_then(|power| {
            self.on_a_thread(power, move |me, s, power| {
                let watch = me.run(s, power, last);
                me.gpu.give();
                watch
            })
        });
        // A thread that did not start did not give it.
        if started.is_err() {
            self.gpu.give();
        }
        started
    }

    /// Does `work` on a new kernel thread with the state taken. If it says
    /// so, the thread then watches over power management.
    fn on_a_thread(
        self: &Arc<Self>,
        power: Power,
        work: impl FnOnce(&Self, &Sleepable, &mut Power) -> bool + Send + 'static,
    ) -> Result<(), Errno> {
        // The state goes to the thread through a slot, so that it is not
        // lost if there is no thread.
        let slot = Arc::new(SpinLock::new(Some(power)));
        let (me, theirs) = (Arc::clone(self), Arc::clone(&slot));
        sched::spawn("si-power", sched::Priority::KERNEL, move |s| {
            let taken = theirs.lock().take();
            if let Some(mut power) = taken {
                let watch = work(&me, s, &mut power);
                me.put(power);
                if watch {
                    me.watch(s);
                }
            }
        })
        .map(|_| ())
        .map_err(|_| {
            let unused = slot.lock().take();
            if let Some(power) = unused {
                self.put(power);
            }
            Errno::EAGAIN
        })
    }

    /// Watches over running power management: every second, and when `asmc`
    /// says the Mac's limit changed. Ends when it no longer runs.
    fn watch(self: &Arc<Self>, s: &Sleepable) {
        if self.watching.swap(true, Ordering::AcqRel) {
            return;
        }
        // The listener only wakes this thread, which reads the limit itself:
        // `asmc` calls it without a context to work in, and its first call,
        // of the limit at registering, may arrive after a later change's.
        let me = Arc::downgrade(self);
        let listener: asmc::LimitFn = Arc::new(move |_| {
            if let Some(me) = me.upgrade() {
                me.limit_changed.store(true, Ordering::Release);
                me.wake.wake_all();
            }
        });
        asmc::on_platform_limit(Arc::clone(&listener));
        self.log(format_args!("power: watching heat and the power limit"));
        while !self.stopping.load(Ordering::Acquire) {
            // Whoever else has the state is soon done: look again later.
            if let Some(mut power) = self.take() {
                let running = self.look(s, &mut power);
                self.put(power);
                if !running {
                    break;
                }
            }
            bus::manager().wait_timeout(
                s,
                &self.wake,
                &mut || {
                    self.limit_changed.swap(false, Ordering::AcqRel)
                        || self.stopping.load(Ordering::Acquire)
                },
                WATCH_EVERY_NS,
            );
        }
        asmc::off_platform_limit(&listener);
        self.watching.store(false, Ordering::Release);
        self.log(format_args!("power: no longer watching"));
    }

    /// One look. Whether power management still runs.
    fn look(&self, s: &Sleepable, power: &mut Power) -> bool {
        let Some(gpu) = self.aperture.upgrade() else {
            return false;
        };
        let mut looked = None;
        self.with_machine(s, &gpu, |machine| {
            looked = power.supervise(machine, asmc::platform_limit());
        });
        match looked {
            Some(Ok(look)) if look.gpu_heat.is_some() || look.platform_limit.is_some() => {
                self.log(format_args!("power: {look:?}"));
                let log = |args: core::fmt::Arguments<'_>| self.log(args);
                crate::amd::si::log_sensors(&gpu, &log);
            }
            Some(Err(e)) => self.log(format_args!(
                "power: watching failed: {e:?}: {}",
                describe(power)
            )),
            _ => {}
        }
        matches!(power, Power::Running(_))
    }

    fn shut_down_taken(&self, s: &Sleepable, power: &mut Power) {
        if !matches!(power, Power::Running(_)) {
            return;
        }
        let Some(gpu) = self.aperture.upgrade() else {
            self.log(format_args!("power: the registers are gone; not shut down"));
            return;
        };
        self.log(format_args!("power: shutting down"));
        self.with_machine(s, &gpu, |machine| power.shut_down(machine));
        self.log(format_args!("power: {}", describe(power)));
    }

    /// The engines are up, or are to go: they go after power management, which
    /// this then shuts down, as the reference does.
    pub(crate) fn engines_up(&self, s: &Sleepable, up: bool) {
        if !up {
            match self.take_waiting(s) {
                Some(mut power) => {
                    self.shut_down_taken(s, &mut power);
                    self.put(power);
                }
                None => self.log(format_args!("power: still busy; not shut down")),
            }
        }
        self.on_engines.store(up, Ordering::Release);
    }

    /// Shuts power management down for a reset of the GPU. Until
    /// [`SiPower::start_over`], nothing here reads its registers. Whether it
    /// could: not while something else has it.
    pub(super) fn set_aside(&self, s: &Sleepable, gpu: &Aperture) -> bool {
        let Some(mut power) = self.take_waiting(s) else {
            return false;
        };
        *self.clocks.lock() = None;
        if matches!(power, Power::Running(_)) {
            self.with_machine(s, gpu, |machine| power.shut_down_for_reset(machine));
            self.log(format_args!("power: for a reset: {}", describe(&power)));
        }
        true
    }

    /// After [`SiPower::set_aside`]: power management has not run on this GPU
    /// since it was reset. The watching over the last one ends.
    pub(super) fn start_over(&self, s: &Sleepable) {
        self.on_engines.store(false, Ordering::Release);
        self.put(Power::Untouched);
        // It would keep the next one's from starting.
        for _ in 0..Self::WATCH_ENDS_MS {
            if !self.watching.load(Ordering::Acquire) {
                return;
            }
            self.limit_changed.store(true, Ordering::Release);
            self.wake.wake_all();
            bus::manager().sleep_ms(s, 1);
        }
        self.log(format_args!("power: the last watching did not end"));
    }

    /// Whose jobs a switch of the clocks is to wait for from now on.
    pub(crate) fn runs_beside(&self, jobs: Weak<SiRender>) {
        *self.jobs.lock() = jobs;
    }

    /// The displays are now `heads`. Whether the GPU's levels suit them: a
    /// power management that does not run has none that change.
    pub(crate) fn displays(&self, s: &Sleepable, heads: Heads) -> bool {
        let Some(gpu) = self.aperture.upgrade() else {
            return false;
        };
        let Some(mut power) = self.take_waiting(s) else {
            self.log(format_args!("power: still busy; not told of {heads:?}"));
            return false;
        };
        let mut changed = None;
        self.with_machine(s, &gpu, |machine| {
            changed = power.displays_changed(machine, heads);
        });
        self.put(power);
        match changed {
            None | Some(Ok(Change::Unchanged)) => {}
            Some(change) => self.log(format_args!("power: {heads:?}: {change:?}")),
        }
        !matches!(changed, Some(Err(_)))
    }

    /// The lowest and the highest level's clocks, if it runs.
    pub(crate) fn clocks(&self) -> Option<[LevelClocks; 2]> {
        *self.clocks.lock()
    }

    /// The driver's stop, at a shutdown, a reboot or a detach: ends the
    /// watching, waits for whoever has the state, and shuts down only what a
    /// run here started.
    pub(crate) fn stop(&self, s: &Sleepable) {
        self.stopping.store(true, Ordering::Release);
        self.wake.wake_all();
        // Not put back once taken: it stays taken, so that no later write starts a run on a
        // device the driver has let go of.
        let taken = self.take_waiting(s);
        match taken {
            Some(mut power) => {
                self.shut_down_taken(s, &mut power);
                // Before `power`, and the memory it holds, is dropped.
                self.stopped();
            }
            None => {
                self.log(format_args!("power: still busy; not shut down: power off"));
                self.stopped();
            }
        }
    }

    /// Whatever the run left, the GPU makes no transaction from here: its memory goes next.
    fn stopped(&self) {
        if let Some(gpu) = self.aperture.upgrade() {
            gpu.pci().set_bus_master(false);
        }
    }

    fn state(&self) -> Arc<str> {
        Arc::clone(&self.words.lock())
    }
}

fn describe(power: &Power) -> String {
    match power {
        Power::Untouched => "untouched".into(),
        Power::Stopped(step) => alloc::format!("stopped after {step:?}, as asked; power off"),
        Power::Running(_) => "running".into(),
        Power::Failed(failure) => alloc::format!("failed: {failure:?}; power off"),
        Power::ShutDown(Ok(())) => "shut down; power off".into(),
        Power::Abandoned { error, shutdown } => {
            alloc::format!("a switch failed ({error:?}), shut down ({shutdown:?}); power off")
        }
        Power::ShutDown(Err(failures)) => {
            alloc::format!("shut down with failures: {failures:?}; power off")
        }
    }
}

/// The sysctls for `power`, under `node`.
pub(crate) fn publish(t: &mut sysctl::Tree, node: sysctl::NodeId, power: &Arc<SiPower>) {
    let p = Arc::clone(power);
    let _ = t.add_value(
        node,
        sysctl::Number::Auto,
        "si_state",
        "Where this GPU's power management has got to",
        sysctl::Value::Str(Box::new(move |out| {
            if p.turn.taken() {
                out.push_str("busy; last: ");
            }
            out.push_str(&p.state());
            // As it is now, which the words are not.
            if p.clocks().is_some()
                && let Some(gpu) = p.aperture.upgrade()
            {
                out.push_str(&crate::amd::si::sensors(&gpu));
            }
        })),
    );
    if !crate::debug_enabled() {
        return;
    }
    let p = Arc::clone(power);
    sysctl::add_trigger_with(
        t,
        node,
        "si_power",
        "Write 0 for the checks alone, or 1 to 5 to run the steps up to that one",
        move |n| p.request(n),
    );
    let p = Arc::clone(power);
    sysctl::add_trigger_with(
        t,
        node,
        "si_allow_display",
        "Write 1 to allow runs on a GPU showing a picture (the memory is retrained under it)",
        move |n| {
            let allow = match n {
                0 => false,
                1 => true,
                _ => return Err(Errno::EINVAL),
            };
            // Relaxed: a setting, read once by each run.
            p.allow_display.store(allow, Ordering::Relaxed);
            Ok(())
        },
    );
    let p = Arc::clone(power);
    sysctl::add_trigger(
        t,
        node,
        "si_shutdown",
        "Write 1 to shut power management down",
        move || {
            // On a thread, which can wait for a look in progress.
            let me = Arc::clone(&p);
            sched::spawn("si-shutdown", sched::Priority::KERNEL, move |s| {
                match me.take_waiting(s) {
                    Some(mut power) => {
                        me.shut_down_taken(s, &mut power);
                        me.put(power);
                    }
                    None => me.log(format_args!("power: still busy; not shut down")),
                }
            })
            .map(|_| ())
            .map_err(|_| Errno::EAGAIN)
        },
    );
}
