// SPDX-License-Identifier: BSD-2-Clause
//! The triggers that bring a D700's engines up and down (docs/GRAPHICS.md
//! section 18.30), and the kernel's half of what they need: memory, the
//! interrupt. Like [`super::power`]'s, nothing runs at attach, and each step
//! is logged before it is made. The order, the checks and the lifecycle are
//! `amdgpu::si::engines`'.
//!
//! - `dev.drmn.N.si_engines` (write): 0 makes the checks only, which only
//!   read; 1 to 10 makes the checks and then the steps up to that one, and
//!   turns everything off again unless that was the last. One run that
//!   writes per boot, and none after power management has run (nor the
//!   other way round): each refuses a GPU that is not as it was at power on.
//! - `dev.drmn.N.si_engines_try` (write): 1 has each ring move or write
//!   memory in a process's address space and checks the result; 2 has one
//!   fault on purpose first. A failure turns everything off.
//! - `dev.drmn.N.si_engines_stop` (write 1): turn them off.
//! - `dev.drmn.N.si_engines_state` (read-only): where they have got to, and
//!   the interrupts there were.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;

use core::sync::atomic::{self, AtomicBool, Ordering};

use abi::errno::Errno;
use amdgpu::si::engines::{
    Area, Engines, Event, Files, Interrupts, Machine, Memory, SYSTEM_BYTES, Step, VIDEO_BYTES,
};
use amdgpu::si::firmware::file;
use amdgpu::si::memory_hub::Fault;
use amdgpu::si::trial::Trial;
use irq::Filter;
use sched::{IrqCx, Sleepable};
use sync::SpinLock;
use vgapci::{Aperture, InterruptSink};
use vm::dma::DmaCoherent;

use super::power::{BEFORE_A_STEP_NS, FIRMWARE_DIRECTORY};
use super::{Turn, Writing, sleep};

/// Where the driver's part of video memory is: past any picture firmware
/// shows, and in the processor's window of 256 MiB.
const VIDEO_AT: u64 = 224 << 20;

/// The memory a run shares with the GPU, and the interrupts it raises. The
/// GPU does not master the bus before this is made nor after it goes.
struct Shared {
    name: String,
    gpu: Arc<Aperture>,
    system: DmaCoherent<u8>,
    interrupts: Interrupts,
    /// The first fault the thread has not yet told of.
    fault: SpinLock<Option<Fault>>,
}

impl Memory for Shared {
    fn write_video(&self, at: u64, words: &[u32]) {
        for (offset, word) in (at..).step_by(4).zip(words) {
            if let Ok(offset) = usize::try_from(offset) {
                self.gpu.vram_write32(offset, *word);
            }
        }
        // The window combines writes: they are out before any later one.
        atomic::fence(Ordering::SeqCst);
    }

    fn read_video(&self, at: u64) -> u32 {
        usize::try_from(at)
            .ok()
            .and_then(|at| self.gpu.vram_read32(at))
            .unwrap_or(u32::MAX)
    }

    fn write_system(&self, at: u32, words: &[u32]) {
        for (offset, word) in (at as usize..).step_by(4).zip(words) {
            self.system.write_at(offset, *word);
        }
        // Before the register write that tells the GPU of them.
        atomic::fence(Ordering::SeqCst);
    }

    fn read_system(&self, at: u32) -> u32 {
        let word = self.system.read_at(at as usize);
        // What a pointer or a fence says is there is read after it.
        atomic::fence(Ordering::Acquire);
        word
    }
}

/// The interrupt's handler. [`Aperture::clear_sink`] waits until no one else
/// holds it, so it is not [`Shared`] itself, which others do.
struct Sink(Arc<Shared>);

impl InterruptSink for Sink {
    fn interrupt(&self, _: &IrqCx) -> Filter {
        let shared = &*self.0;
        let mut told = false;
        let any = shared
            .interrupts
            .take(&Writing(&shared.gpu), shared, &mut |f| {
                shared.fault.lock().get_or_insert(f);
                told = true;
            });
        match (any, told) {
            (_, true) => Filter::Schedule,
            (true, false) => Filter::Handled,
            (false, false) => Filter::Stray,
        }
    }

    fn thread(&self, _: &Sleepable) {
        let fault = self.0.fault.lock().take();
        if let Some(fault) = fault {
            bus::manager().log(format_args!("{}: engines: {fault:x?}", self.0.name));
        }
    }
}

/// One D700's engines.
pub(crate) struct SiEngines {
    aperture: Weak<Aperture>,
    name: String,
    turn: Arc<Turn>,
    /// Whoever has the turn has it out.
    state: SpinLock<Engines>,
    /// The state in words, as it was last put back.
    words: SpinLock<Arc<str>>,
    /// What a run shares with the GPU, from its start until it is turned off.
    shared: SpinLock<Option<Arc<Shared>>>,
    /// The driver is stopping: no more runs.
    stopping: AtomicBool,
}

impl core::fmt::Debug for SiEngines {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SiEngines")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl SiEngines {
    pub(crate) fn new(name: String, aperture: Weak<Aperture>, turn: Arc<Turn>) -> Self {
        Self {
            aperture,
            name,
            turn,
            state: SpinLock::new(Engines::default()),
            words: SpinLock::new(describe(&Engines::default()).into()),
            shared: SpinLock::new(None),
            stopping: AtomicBool::new(false),
        }
    }

    fn log(&self, args: core::fmt::Arguments<'_>) {
        bus::manager().log(format_args!("{}: engines: {args}", self.name));
    }

    fn put(&self, engines: Engines) {
        // Put into words before the locks: that allocates.
        let words: Arc<str> = describe(&engines).into();
        *self.words.lock() = words;
        *self.state.lock() = engines;
    }

    /// What a run shares with the GPU, with its interrupts taken.
    fn share(&self, gpu: &Arc<Aperture>) -> Option<Arc<Shared>> {
        let Some(tag) = gpu.dma_tag() else {
            self.log(format_args!("no DMA tag"));
            return None;
        };
        if !gpu.has_interrupt() {
            self.log(format_args!("no message-signalled interrupt"));
            return None;
        }
        // Firmware's use of the bus was ended at attach; the memory below is
        // the first the GPU is given.
        gpu.pci().set_bus_master(false);
        let system = tag
            .coherent::<u8>(SYSTEM_BYTES as usize)
            .map_err(|e| self.log(format_args!("no shared memory: {e:?}")))
            .ok()?;
        let shared = Arc::new(Shared {
            name: self.name.clone(),
            gpu: Arc::clone(gpu),
            system,
            interrupts: Interrupts::default(),
            fault: SpinLock::new(None),
        });
        if !gpu.set_sink(Arc::new(Sink(Arc::clone(&shared)))) {
            self.log(format_args!("the interrupt is taken"));
            return None;
        }
        *self.shared.lock() = Some(Arc::clone(&shared));
        Some(shared)
    }

    /// Takes back what [`SiEngines::share`] gave, once the engines are off.
    fn unshare(&self, gpu: &Aperture) {
        gpu.pci().set_bus_master(false);
        gpu.clear_sink();
        let shared = self.shared.lock().take();
        drop(shared);
    }

    /// Runs `work` with the machine over this GPU.
    fn with_machine<T>(
        &self,
        s: &Sleepable,
        shared: &Shared,
        work: impl FnOnce(&Machine<'_>) -> T,
    ) -> T {
        let report = |event| match event {
            Event::Failing(error, registers) => {
                self.log(format_args!("failed: {error:x?}; before turning off:"));
                for some in registers.chunks(6) {
                    let mut line = String::new();
                    for (register, value) in some {
                        line.push_str(&alloc::format!(" {register:x}={value:08x}"));
                    }
                    self.log(format_args!("{line}"));
                }
            }
            event => {
                self.log(format_args!("{event:x?}"));
                if matches!(event, Event::Before(_) | Event::Trying(_)) {
                    sleep(s, BEFORE_A_STEP_NS);
                }
            }
        };
        let gpu = &shared.gpu;
        work(&Machine {
            registers: &Writing(gpu),
            memory: shared,
            area: Area {
                video: VIDEO_AT,
                window: gpu.vram_len().unwrap_or(0) as u64,
                system: shared.system.bus_addr(),
            },
            interrupts: &shared.interrupts,
            bus_master: &|on| gpu.pci().set_bus_master(on),
            delay_us: &|us| bus::manager().delay_us(us),
            report: &report,
        })
    }

    fn files(&self, s: &Sleepable) -> Option<Files> {
        let read = |name: &str| -> Option<Vec<u8>> {
            let path = alloc::format!("{FIRMWARE_DIRECTORY}/{name}");
            drm::read_firmware(s, &path)
                .map_err(|e| self.log(format_args!("{path} not read: {e:?}")))
                .ok()
        };
        Some(Files {
            memory: read(file::MC)?,
            run_list: read(file::RLC)?,
            prefetch: read(file::PFP)?,
            constant: read(file::CE)?,
            micro: read(file::ME)?,
        })
    }

    /// A run: the checks, and the steps up to `last`.
    fn run(&self, s: &Sleepable, engines: &mut Engines, last: Option<Step>) {
        if !matches!(engines, Engines::Untouched) {
            self.log(format_args!("refused: {}", describe(engines)));
            return;
        }
        let Some(gpu) = self.aperture.upgrade() else {
            return;
        };
        let Some(files) = self.files(s) else {
            return;
        };
        let Some(shared) = self.share(&gpu) else {
            return;
        };
        self.log(format_args!(
            "checking, then steps up to {last:?}; video memory {:#x} bytes at {VIDEO_AT:#x}, \
             system memory at {:#x}",
            VIDEO_BYTES,
            shared.system.bus_addr(),
        ));
        let started = self.with_machine(s, &shared, |machine| {
            engines.start(machine, &files, last, false)
        });
        match started {
            Ok(()) => self.log(format_args!("finished: {}", describe(engines))),
            Err(refusal) => self.log(format_args!("refused: {refusal:x?}")),
        }
        self.log(format_args!("interrupts: {:?}", shared.interrupts.counts()));
        if !matches!(engines, Engines::Up(_)) {
            drop(shared);
            self.unshare(&gpu);
        }
        if last.is_some() && started.is_ok() {
            super::log_registers(&gpu, &|args: core::fmt::Arguments<'_>| self.log(args));
        }
    }

    /// Tries the engines out, if they are up.
    fn try_out(&self, s: &Sleepable, engines: &mut Engines, trial: Trial) {
        let shared = self.shared.lock().clone();
        let (Engines::Up(_), Some(shared)) = (&engines, shared) else {
            self.log(format_args!("not up: {}", describe(engines)));
            return;
        };
        self.with_machine(s, &shared, |machine| engines.try_out(machine, trial));
        self.log(format_args!("interrupts: {:?}", shared.interrupts.counts()));
        if !matches!(engines, Engines::Up(_)) {
            let gpu = Arc::clone(&shared.gpu);
            drop(shared);
            self.unshare(&gpu);
            self.log(format_args!("{}", describe(engines)));
        }
    }

    /// Turns the engines off if a run left them up.
    fn turn_off(&self, s: &Sleepable, engines: &mut Engines) {
        if !matches!(engines, Engines::Up(_)) {
            return;
        }
        let shared = self.shared.lock().clone();
        if let Some(shared) = shared {
            self.with_machine(s, &shared, |machine| engines.stop(machine));
            let gpu = Arc::clone(&shared.gpu);
            drop(shared);
            self.unshare(&gpu);
        }
        self.log(format_args!("{}", describe(engines)));
    }

    /// Does `work` on a new kernel thread, when it is this GPU's turn: now,
    /// or not at all.
    fn on_a_thread(
        self: &Arc<Self>,
        work: impl FnOnce(&Self, &Sleepable, &mut Engines) + Send + 'static,
    ) -> Result<(), Errno> {
        if !self.turn.take() {
            return Err(Errno::EBUSY);
        }
        if self.stopping.load(Ordering::Acquire) {
            self.turn.give();
            return Err(Errno::ENXIO);
        }
        let me = Arc::clone(self);
        sched::spawn("si-engines", sched::Priority::KERNEL, move |s| {
            let mut engines = core::mem::take(&mut *me.state.lock());
            work(&me, s, &mut engines);
            me.put(engines);
            me.turn.give();
        })
        .map(|_| ())
        .map_err(|_| {
            self.turn.give();
            Errno::EAGAIN
        })
    }

    /// The driver's stop: waits for whoever has the turn, and turns off what
    /// a run here left up.
    pub(crate) fn stop(&self, s: &Sleepable) {
        self.stopping.store(true, Ordering::Release);
        if self.turn.wait(s) {
            let mut engines = core::mem::take(&mut *self.state.lock());
            self.turn_off(s, &mut engines);
            self.put(engines);
            self.turn.give();
        } else {
            // The shared memory stays, with the run that has it.
            self.log(format_args!("still busy; not turned off: power off"));
        }
    }
}

fn describe(engines: &Engines) -> String {
    match engines {
        Engines::Untouched => "untouched".into(),
        Engines::Up(up) => {
            let units = up.config().compute_unit_count();
            alloc::format!("up, {units} compute units")
        }
        Engines::Stopped(step) => {
            alloc::format!("turned off after {step:?}, as asked; power off")
        }
        Engines::Failed(step, error) => {
            alloc::format!("{step:?} failed ({error:x?}), turned off; power off")
        }
        Engines::Broken(trial, error) => {
            alloc::format!("the {trial:?} trial failed ({error:x?}), turned off; power off")
        }
        Engines::Down => "turned off; power off".into(),
    }
}

/// The sysctls for `engines`, under `node`.
pub(crate) fn publish(t: &mut sysctl::Tree, node: sysctl::NodeId, engines: &Arc<SiEngines>) {
    let e = Arc::clone(engines);
    let _ = t.add_value(
        node,
        sysctl::Number::Auto,
        "si_engines_state",
        "Where this GPU's engines have got to, and their interrupts",
        sysctl::Value::Str(Box::new(move |out| {
            if e.turn.taken() {
                out.push_str("busy; last: ");
            }
            let words = Arc::clone(&e.words.lock());
            out.push_str(&words);
            let shared = e.shared.lock().clone();
            if let Some(shared) = shared {
                out.push_str(&alloc::format!("; {:?}", shared.interrupts.counts()));
            }
        })),
    );
    if !crate::debug_enabled() {
        return;
    }
    let e = Arc::clone(engines);
    sysctl::add_trigger_with(
        t,
        node,
        "si_engines",
        "Write 0 for the checks alone, or 1 to 10 to run the steps up to that one",
        move |n| {
            let last = match n {
                0 => None,
                n => Some(Step::from_number(n).ok_or(Errno::EINVAL)?),
            };
            e.on_a_thread(move |me, s, engines| me.run(s, engines, last))
        },
    );
    let e = Arc::clone(engines);
    sysctl::add_trigger_with(
        t,
        node,
        "si_engines_try",
        "Write 1 to have each ring work for a process, or 2 to have one fault first",
        move |n| {
            let trial = Trial::from_number(n).ok_or(Errno::EINVAL)?;
            e.on_a_thread(move |me, s, engines| me.try_out(s, engines, trial))
        },
    );
    let e = Arc::clone(engines);
    sysctl::add_trigger(
        t,
        node,
        "si_engines_stop",
        "Write 1 to turn this GPU's engines off",
        move || e.on_a_thread(SiEngines::turn_off),
    );
}
