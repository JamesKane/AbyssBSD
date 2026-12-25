// SPDX-License-Identifier: BSD-2-Clause
//! The triggers that bring a D700's engines up and down (docs/graphics/southern-islands.md
//! §10), and the kernel's half of what they need: memory, the
//! interrupt. The driver starts them by itself ([`SiEngines::start`]) unless
//! `hw.drmn.kms` is 0, and the triggers are then for looking and for turning
//! them off. Each step is logged before it is made. The order, the checks and
//! the lifecycle are `amdgpu::si::engines`'.
//!
//! A ring that hangs under a render node has the GPU reset and started again
//! under it ([`SiEngines::recover`]; docs/graphics/southern-islands.md §14).
//!
//! - `dev.drmn.N.si_engines` (write): 0 makes the checks only, which only
//!   read; 1 to 10 makes the checks and then the steps up to that one, and
//!   turns everything off again unless that was the last. One run that
//!   writes per boot or reset ([`super::reset`]), and none after power management has run: it refuses a
//!   GPU that is not as it was at power on. Power management may be started
//!   on engines that are up ([`super::power`]).
//! - `dev.drmn.N.si_engines_try` (write): 1 has each ring move or write
//!   memory in a process's address space and checks the result; 2 has one
//!   fault on purpose first. A failure turns everything off.
//! - `dev.drmn.N.si_engines_stop` (write 1): turn them off.
//! - `dev.drmn.N.si_render` (write 1): give programs a render node on them
//!   ([`super::render`]); 0 takes it away again and leaves them up.
//! - `dev.drmn.N.si_engines_state` (read-only): where they have got to, and
//!   the interrupts there were.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;

use core::cell::Cell;
use core::sync::atomic::{self, AtomicBool, AtomicU32, AtomicU64, Ordering};

use crate::amd::render::{Render, RenderCard};
use abi::errno::Errno;
use amd_kms::AmdKms;
use amdgpu::regs::Window;
use amdgpu::si::bring_up::LevelClocks;
use amdgpu::si::device::Found;
use amdgpu::si::engines::{
    Area, Engines, Event, Files, Interrupts, Machine, Memory, SYSTEM_BYTES, Step, Up, VIDEO_BYTES,
    Versions,
};
use amdgpu::si::firmware::file;
use amdgpu::si::firmware_info::BootDefaults;
use amdgpu::si::heads::Told;
use amdgpu::si::memory_hub::{Fault, Map};
use amdgpu::si::survey;
use amdgpu::si::trial::Trial;
use amdgpu::vbios::Image;
use irq::Filter;
use sched::{IrqCx, Sleepable};
use sync::SpinLock;
use vgapci::{Aperture, InterruptSink};
use vm::dma::DmaCoherent;

use super::display::{self, Screen, Shown, SiDisplay, Taken};
use super::power::{BEFORE_A_STEP_NS, FIRMWARE_DIRECTORY, SiPower};
use super::render::{Pools, SiRender};
use super::{Registers, Turn, Writing, sleep};

/// Where the driver's part of video memory is: past any picture firmware
/// shows, and in the processor's window of 256 MiB.
pub(crate) const VIDEO_AT: u64 = 224 << 20;

/// The memory a run shares with the GPU, and the interrupts it raises. The
/// GPU does not master the bus before this is made nor after it goes.
pub(crate) struct Shared {
    name: String,
    gpu: Arc<Aperture>,
    system: DmaCoherent<u8>,
    interrupts: Interrupts,
    /// The first fault the thread has not yet told of.
    fault: SpinLock<Option<Fault>>,
    /// How many faults were told of.
    told: AtomicU32,
    /// Called at every interrupt, for those who wait for a job.
    waker: SpinLock<Option<Waker>>,
    /// Has the log told whose a fault is.
    teller: SpinLock<Option<Arc<Teller>>>,
    /// When the last frame began that the thread has not yet told of, or 0.
    frame: AtomicU64,
    /// The same, of when the last commit was taken.
    flip: AtomicU64,
    /// The card that is told of frames.
    shown: SpinLock<Option<Arc<Shown>>>,
    display: Arc<SiDisplay>,
}

type Waker = Box<dyn Fn() + Send + Sync>;
type Teller = Box<dyn Fn(Fault) + Send + Sync>;

impl Shared {
    /// A program that faults does so many times: this many are logged.
    const TOLD: u32 = 32;

    pub(crate) fn gpu(&self) -> &Arc<Aperture> {
        &self.gpu
    }

    /// As new, for a GPU that was reset. It does not master the bus, and its
    /// interrupt has no handler.
    fn clear(&self) {
        for at in (0..SYSTEM_BYTES as usize).step_by(4) {
            self.system.write_at(at, 0u32);
        }
        self.interrupts.clear();
        *self.fault.lock() = None;
    }

    /// Runs `work` with the machine over this GPU.
    pub(crate) fn with<T>(
        &self,
        report: &dyn Fn(Event),
        work: impl FnOnce(&Machine<'_>) -> T,
    ) -> T {
        let gpu = &self.gpu;
        work(&Machine {
            registers: &Writing(gpu),
            memory: self,
            area: Area {
                video: VIDEO_AT,
                window: gpu.vram_len().unwrap_or(0) as u64,
                system: self.system.bus_addr(),
            },
            interrupts: &self.interrupts,
            bus_master: &|on| gpu.pci().set_bus_master(on),
            delay_us: &|us| bus::manager().delay_us(us),
            report,
        })
    }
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
        let framed = Cell::new(false);
        let any = shared.interrupts.take(
            &Writing(&shared.gpu),
            shared,
            &mut |f| {
                shared.fault.lock().get_or_insert(f);
                told = true;
            },
            &mut |display| match display {
                // Of the one controller that is on.
                Told::Blank(_) => {
                    shared.frame.store(sched::now_ns(), Ordering::Release);
                    framed.set(true);
                }
                Told::Flip(_) => {
                    shared.flip.store(sched::now_ns(), Ordering::Release);
                    framed.set(true);
                }
                Told::Plug(_) => shared.display.plug(),
            },
        );
        let told = told || framed.get();
        if any && let Some(wake) = &*shared.waker.lock() {
            wake();
        }
        match (any, told) {
            (_, true) => Filter::Schedule,
            (true, false) => Filter::Handled,
            (false, false) => Filter::Stray,
        }
    }

    fn thread(&self, s: &Sleepable) {
        let frame = self.0.frame.swap(0, Ordering::AcqRel);
        let flip = self.0.flip.swap(0, Ordering::AcqRel);
        if frame != 0 || flip != 0 {
            let shown = self.0.shown.lock().clone();
            if let Some(shown) = shown {
                if frame != 0 {
                    shown.frame(s, frame);
                }
                if flip != 0 {
                    shown.flipped(s, flip);
                }
            }
        }
        let fault = self.0.fault.lock().take();
        if let Some(fault) = fault {
            let name = &self.0.name;
            // Relaxed: only the thread counts.
            match self.0.told.fetch_add(1, Ordering::Relaxed) {
                n if n < Shared::TOLD => {
                    bus::manager().log(format_args!("{name}: engines: {fault:x?}"));
                    let teller = self.0.teller.lock().clone();
                    if let Some(tell) = teller {
                        tell(fault);
                    }
                }
                Shared::TOLD => {
                    bus::manager().log(format_args!("{name}: engines: no more faults are told of"));
                }
                _ => {}
            }
        }
    }
}

/// One D700's engines.
pub(crate) struct SiEngines {
    pub(super) aperture: Weak<Aperture>,
    name: String,
    turn: Arc<Turn>,
    /// The GPU's power management, which goes before the engines do.
    pub(super) power: Arc<SiPower>,
    display: Arc<SiDisplay>,
    /// Whoever has the turn has it out.
    state: SpinLock<Engines>,
    /// The state in words, as it was last put back.
    words: SpinLock<Arc<str>>,
    /// What a run shares with the GPU, from its start until it is turned off.
    shared: SpinLock<Option<Arc<Shared>>>,
    /// The microcode the engines were given.
    versions: SpinLock<Versions>,
    /// The render node, whose work has the engines and the turn.
    render: SpinLock<Option<Rendering>>,
    pools: Pools,
    /// Whoever resets the GPU under the render node has it, or takes the node
    /// away.
    recovery: Turn,
    /// Itself, for the render node.
    me: Weak<Self>,
    /// The driver is stopping: no more runs.
    stopping: AtomicBool,
    /// The driver started them by itself: no wait before a step.
    by_itself: AtomicBool,
}

/// What of a render node outlives a reset of its GPU.
type Node = (Arc<SiRender>, Arc<Render<SiRender>>);

/// What came of a reset under a render node.
enum After {
    /// The engines run again.
    Up(Up),
    /// The GPU was reset, and its engines do not run. It can show a picture.
    Reset,
    /// It is not to be touched.
    Gone,
}

/// A render node, and what is behind it.
struct Rendering {
    chip: Arc<SiRender>,
    interface: Arc<Render<SiRender>>,
    card: Arc<drm::Card>,
    /// The display, if the GPU has a picture: the card is both.
    screen: Option<Arc<AmdKms>>,
    behind: Option<Arc<Screen>>,
}

impl core::fmt::Debug for SiEngines {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SiEngines")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl SiEngines {
    pub(crate) fn new(
        name: String,
        aperture: Weak<Aperture>,
        turn: Arc<Turn>,
        power: Arc<SiPower>,
        display: Arc<SiDisplay>,
    ) -> Arc<Self> {
        let gpu = aperture.upgrade();
        let picture = gpu.as_ref().is_some_and(|gpu| display::has_picture(gpu));
        // Nothing past the window if it is not known how much there is.
        let past = gpu.map_or(0..0, |gpu| {
            let window = gpu.vram_len().unwrap_or(0) as u64;
            let end = Map::read(&Registers(&gpu)).map_or(0, |map| map.vram_bytes);
            window.max(VIDEO_AT + (32 << 20))..end
        });
        Arc::new_cyclic(|me| Self {
            aperture,
            name,
            turn,
            power,
            display,
            recovery: Turn::default(),
            me: me.clone(),
            state: SpinLock::new(Engines::default()),
            words: SpinLock::new(describe(&Engines::default()).into()),
            shared: SpinLock::new(None),
            versions: SpinLock::new(Versions::default()),
            render: SpinLock::new(None),
            pools: Pools::new(picture, past),
            stopping: AtomicBool::new(false),
            by_itself: AtomicBool::new(false),
        })
    }

    pub(super) fn log(&self, args: core::fmt::Arguments<'_>) {
        bus::manager().log(format_args!("{}: engines: {args}", self.name));
    }

    /// Whether the steps are made without a wait before each.
    pub(super) fn starts_by_itself(&self) -> bool {
        // Relaxed: read by the thread that has the turn, as it is written.
        self.by_itself.load(Ordering::Relaxed)
    }

    /// The runs that follow are asked for one by one.
    pub(super) fn wait_before_steps(&self) {
        self.by_itself.store(false, Ordering::Relaxed);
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
        // After a reset under a render node, what that has.
        let kept = self.shared.lock().clone();
        let shared = if let Some(kept) = kept {
            kept.clear();
            kept
        } else {
            let system = tag
                .coherent::<u8>(SYSTEM_BYTES as usize)
                .map_err(|e| self.log(format_args!("no shared memory: {e:?}")))
                .ok()?;
            Arc::new(Shared {
                name: self.name.clone(),
                gpu: Arc::clone(gpu),
                system,
                interrupts: Interrupts::default(),
                fault: SpinLock::new(None),
                told: AtomicU32::new(0),
                waker: SpinLock::new(None),
                teller: SpinLock::new(None),
                frame: AtomicU64::new(0),
                flip: AtomicU64::new(0),
                shown: SpinLock::new(None),
                display: Arc::clone(&self.display),
            })
        };
        if !gpu.set_sink(Arc::new(Sink(Arc::clone(&shared)))) {
            self.log(format_args!("the interrupt is taken"));
            return None;
        }
        *self.shared.lock() = Some(Arc::clone(&shared));
        Some(shared)
    }

    /// Takes back what [`SiEngines::share`] gave, once the engines are off or
    /// are to be reset.
    pub(super) fn unshare(&self, gpu: &Aperture) {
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
            Event::Status(register, value) => {
                self.log(format_args!("  {register:x}={value:08x}"));
            }
            event => {
                self.log(format_args!("{event:x?}"));
                // Before anything that has not been seen to be harmless.
                // Relaxed: set before the only run it is for.
                if matches!(
                    event,
                    Event::Before(_)
                        | Event::Trying(_)
                        | Event::Faulted(_)
                        | Event::Failing(_)
                        | Event::Reading(_)
                        | Event::TurningOff(_)
                ) && !self.by_itself.load(Ordering::Relaxed)
                {
                    sleep(s, BEFORE_A_STEP_NS);
                }
            }
        };
        shared.with(&report, work)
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
        *self.versions.lock() = files.versions().unwrap_or_default();
        let Some(shared) = self.share(&gpu) else {
            return;
        };
        self.log(format_args!(
            "checking, then steps up to {last:?}; video memory {:#x} bytes at {VIDEO_AT:#x}, \
             system memory at {:#x}",
            VIDEO_BYTES,
            shared.system.bus_addr(),
        ));
        // A picture stays as it is, if it is one that is known: the reference
        // starts the engines under it too.
        let taken = display::take_over(&gpu, None);
        let pictures = matches!(taken, Ok(Taken::Screen(..)));
        if let Err(why) = taken {
            self.log(format_args!("the GPU's picture is not known: {why:x?}"));
        }
        let started = self.with_machine(s, &shared, |machine| {
            engines.start(machine, &files, last, pictures)
        });
        match started {
            Ok(()) => self.log(format_args!("finished: {}", describe(engines))),
            Err(refusal) => self.log(format_args!("refused: {refusal:x?}")),
        }
        self.log(format_args!("interrupts: {:?}", shared.interrupts.counts()));
        if matches!(engines, Engines::Up(_)) {
            self.power.engines_up(s, true);
        } else {
            drop(shared);
            self.unshare(&gpu);
        }
        if last.is_some() && started.is_ok() && !self.by_itself.load(Ordering::Relaxed) {
            super::log_registers(&gpu, &|args: core::fmt::Arguments<'_>| self.log(args));
        }
    }

    /// The driver's own start: the engines, power management, and the card
    /// for programs. What cannot be started leaves what was there: the
    /// firmware's picture, with the console on it, and a GPU at the
    /// firmware's clocks.
    pub(crate) fn start(&self, s: &Sleepable) {
        if !self.turn.take() {
            return;
        }
        let mut engines = core::mem::take(&mut *self.state.lock());
        if !self.bring_up(s, &mut engines) {
            self.put(engines);
            self.turn.give();
        }
    }

    /// [`SiEngines::start`] with the turn. Whether programs have the engines,
    /// and the turn with them.
    pub(super) fn bring_up(&self, s: &Sleepable, engines: &mut Engines) -> bool {
        let began = sched::now_ns();
        // Relaxed: the runs below are this thread's.
        self.by_itself.store(true, Ordering::Relaxed);
        self.run(s, engines, Some(Step::DmaRings));
        let given = matches!(engines, Engines::Up(_))
            && self.power.start(s)
            && self.begin_render(s, engines);
        if !given {
            self.turn_off(s, engines);
        }
        self.log(format_args!(
            "{} after {} ms",
            if given { "started" } else { "NOT started" },
            sched::now_ns().saturating_sub(began) / 1_000_000
        ));
        given
    }

    /// A ring hung under the render node, which has taken the GPU off the bus:
    /// resets it and starts it again on a thread, and has the node go on. The
    /// turn stays the node's.
    ///
    /// # Errors
    ///
    /// It does not begin.
    pub(super) fn recover(self: &Arc<Self>) -> Result<(), Errno> {
        if !self.recovery.take() {
            return Err(Errno::EBUSY);
        }
        let me = Arc::clone(self);
        let begun = self.can_recover().and_then(|node| {
            sched::spawn("si-recover", sched::Priority::KERNEL, move |s| {
                me.bring_back(s, &node);
                // Before the node may be taken away.
                drop(node);
                me.recovery.give();
            })
            .map(|_| ())
            .map_err(|_| Errno::EAGAIN)
        });
        if begun.is_err() {
            self.recovery.give();
        }
        begun
    }

    /// The node, if the GPU can be reset under it.
    fn can_recover(&self) -> Result<Node, Errno> {
        if self.stopping.load(Ordering::Acquire) {
            return Err(Errno::ENXIO);
        }
        let render = self.render.lock();
        let node = render.as_ref().ok_or(Errno::ENXIO)?;
        // A picture nothing would put back is worth more.
        if node.behind.as_ref().is_some_and(|b| !b.can_come_back()) {
            return Err(Errno::EOPNOTSUPP);
        }
        Ok((Arc::clone(&node.chip), Arc::clone(&node.interface)))
    }

    /// The work of [`SiEngines::recover`] (`amdgpu_device_gpu_recover`).
    fn bring_back(&self, s: &Sleepable, (chip, interface): &Node) {
        let began = sched::now_ns();
        // No one is at the registers or video memory any more: whoever writes
        // to it, or to page tables there, has seen that it is not to; nor is
        // the thread that looks at the plugs.
        let before = chip.begin_reset(s);
        interface.each_space(|_| {});
        self.display.end_watch(s);
        let shown = chip.shared().shown.lock().clone();
        let left = shown.as_ref().is_none_or(|shown| shown.screen.leave(s));
        if let Some(shown) = &shown {
            // No interrupt comes for a while.
            shown.free_waiters(s);
        }
        let finished = chip.stopped_at();
        let after = match before.filter(|_| left) {
            Some(before) => self.engines_again(s, chip, &before),
            None => After::Gone,
        };
        let touched = !matches!(after, After::Gone);
        let up = if let After::Up(up) = after {
            let mut compared = (0, 0);
            interface.each_space(|space| {
                let (seen, wrong) = chip.rebuild(space);
                compared = (compared.0 + seen, compared.1 + wrong);
            });
            // As the reference, which looks at 64 bytes of its own page table
            // (`amdgpu_device_check_vram_lost`): what is still there is what
            // the contexts had there too, and they go on.
            let lost = compared.0 == 0 || compared.1 != 0;
            let cut = interface.stopped(chip, finished);
            interface.rebuilt(lost);
            self.log(format_args!(
                "recovery: of {} page table entries looked at, the reset lost {}; {}, {cut} had \
                 unfinished work",
                compared.0,
                compared.1,
                if lost {
                    "every context ends"
                } else {
                    "contexts go on"
                }
            ));
            Some(up)
        } else {
            None
        };
        let back = up.is_some();
        chip.end_reset(up);
        self.log(format_args!(
            "recovery: {} after {} ms",
            if back {
                "programs go on"
            } else {
                "FAILED; power off to use the GPU again,"
            },
            sched::now_ns().saturating_sub(began) / 1_000_000
        ));
        match shown {
            Some(shown) => {
                if left && touched {
                    shown.screen.come_back(s);
                } else if left {
                    shown.screen.stay_away();
                }
                // With the picture as it was if it could not be turned off.
                if touched || !left {
                    self.display.begin_watch(Some(Shown::clone(&shown)));
                }
            }
            None if back => self.display.begin_watch(None),
            None => {}
        }
    }

    /// Resets the GPU and starts its engines and power management, with what
    /// the driver itself had there.
    fn engines_again(&self, s: &Sleepable, chip: &SiRender, before: &Up) -> After {
        // Relaxed: the runs below are this thread's.
        self.by_itself.store(true, Ordering::Relaxed);
        let mut engines = Engines::Up(before.clone());
        if !self.reset(s, &mut engines) {
            return After::Gone;
        }
        // The node has it: it is not made anew.
        *self.shared.lock() = Some(Arc::clone(chip.shared()));
        self.run(s, &mut engines, Some(Step::DmaRings));
        let started = matches!(engines, Engines::Up(_)) && self.power.start(s);
        if started && let Engines::Up(up) = &mut engines {
            self.gate_clocks(chip.shared(), up);
            if chip.begin_rebuilding(up, before) {
                return After::Up(up.clone());
            }
            self.log(format_args!("recovery: video memory is elsewhere"));
            self.turn_off(s, &mut engines);
            return After::Gone;
        }
        self.turn_off(s, &mut engines);
        After::Reset
    }

    /// After power management, if it was to be started, and before any
    /// program's work.
    fn gate_clocks(&self, shared: &Shared, up: &mut Up) {
        if shared.with(&|_| {}, |machine| up.gate_clocks(machine)) {
            self.log(format_args!("clock gating as the reference leaves it"));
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
            self.power.engines_up(s, false);
        }
    }

    /// What programs are told of this GPU, beside its configuration.
    fn found(&self, gpu: &Aperture) -> Option<Found> {
        let registers = Writing(gpu);
        let ident = gpu.pci().function.header.ident;
        let rom = super::vbios_image(gpu)?;
        let boot = Image::parse(rom)
            .ok()
            .and_then(|image| BootDefaults::read(&image).ok())?;
        let speed = super::link_status(gpu).and_then(amdgpu::si::pcie_speed_from_status);
        let versions = *self.versions.lock();
        // Without power management they stay as the firmware set them.
        let started = LevelClocks {
            engine: boot.engine,
            memory: boot.memory,
        };
        let [lowest, highest] = self.power.clocks().unwrap_or([started; 2]);
        Some(Found {
            device: ident.device,
            pci_revision: ident.revision,
            revision: survey::revision(registers.read32(survey::REVISION_STRAP as usize * 4))
                .into(),
            counter: u32::from(boot.reference) * 10,
            engine: highest.engine * 10,
            memory: highest.memory * 10,
            lowest_engine: lowest.engine * 10,
            lowest_memory: lowest.memory * 10,
            link: speed.map_or(1, |s| u32::from(s) + 1),
            prefetch: versions.prefetch,
            micro: versions.micro,
            constant: versions.constant,
            run_list: versions.run_list,
        })
    }

    /// Gives programs a render node on the engines, which it has until
    /// [`SiEngines::end_render`]. Whether it did.
    fn begin_render(&self, s: &Sleepable, engines: &mut Engines) -> bool {
        let shared = self.shared.lock().clone();
        let (Engines::Up(up), Some(shared)) = (&mut *engines, shared) else {
            self.log(format_args!("not up: {}", describe(engines)));
            return false;
        };
        self.gate_clocks(&shared, up);
        let gpu = Arc::clone(shared.gpu());
        let Some(found) = self.found(&gpu) else {
            self.log(format_args!("no render node: the video BIOS was not read"));
            return false;
        };
        let monitors = self.display.look(s);
        let (screen, behind) = match display::take_over(&gpu, Some((&self.display, &monitors))) {
            Ok(Taken::Screen(screen, behind)) => (Some(screen), Some(behind)),
            Ok(Taken::NoPicture) => (None, None),
            Err(why) => {
                self.log(format_args!("no render node: the GPU's picture: {why:x?}"));
                return false;
            }
        };
        let chip = SiRender::new(
            self.name.clone(),
            Arc::clone(&shared),
            self.me.clone(),
            Arc::clone(&self.pools.tables),
            up.clone(),
            found,
            screen.is_some(),
        );
        self.power.runs_beside(Arc::downgrade(&chip));
        let interface = Render::new(Arc::downgrade(&chip), self.pools.buffers.clone());
        let (kick, queue) = (interface.kick(), interface.queue());
        *shared.waker.lock() = Some(Box::new(move || {
            kick.fetch_add(1, Ordering::AcqRel);
            queue.wake_all();
        }));
        let whose = (Arc::downgrade(&interface), Arc::downgrade(&chip));
        *shared.teller.lock() = Some(Arc::new(Box::new(move |fault| {
            let (Some(interface), Some(chip)) = (whose.0.upgrade(), whose.1.upgrade()) else {
                return;
            };
            // The driver's own has no client.
            if let Some(slot) = usize::from(fault.context).checked_sub(1) {
                interface.tell_of_fault(&chip, slot, u64::from(fault.page) << 12);
            }
        })));
        let driver: Arc<dyn drm::DrmDriver> = match &screen {
            Some(screen) => {
                screen.set_render(Arc::clone(&interface) as _);
                Arc::clone(screen) as _
            }
            None => Arc::new(RenderCard(Arc::clone(&interface))),
        };
        let card = match drm::register(driver) {
            Ok(card) => card,
            Err(e) => {
                let waker = shared.waker.lock().take();
                drop(waker);
                let teller = shared.teller.lock().take();
                drop(teller);
                self.log(format_args!("no render node: {e:?}"));
                return false;
            }
        };
        let at = gpu.pci().function.addr;
        let busid = alloc::format!(
            "pci:{:04x}:{:02x}:{:02x}.{}",
            at.domain,
            at.bus,
            at.slot,
            at.function
        );
        card.publish_bus_info(s, &busid, screen.is_some());
        if screen.is_some() {
            let gone = drm::retire_firmware_cards(s);
            self.log(format_args!(
                "the display is dri/card{}, in place of {gone} of the firmware's",
                card.unit()
            ));
        }
        self.log(format_args!("render node dri/renderD{}", 128 + card.unit()));
        let shown = || {
            Some(Shown {
                kms: Arc::clone(screen.as_ref()?),
                screen: Arc::clone(behind.as_ref()?),
                unit: card.unit(),
            })
        };
        *shared.shown.lock() = shown().map(Arc::new);
        self.display.begin_watch(shown());
        // Before the node can be taken away, which puts them back as they are
        // then.
        self.put(core::mem::take(engines));
        *self.render.lock() = Some(Rendering {
            chip,
            interface,
            card,
            screen,
            behind,
        });
        true
    }

    /// Takes the render node away, if there is one, and puts the engines
    /// back; whoever has the turn for it gives it. A reset under the node is
    /// waited for, and none begins any more.
    fn end_render(&self, s: &Sleepable) {
        if !self.recovery.wait(s) {
            self.log(format_args!("the GPU's reset does not end"));
            return;
        }
        self.end_render_alone(s);
        self.recovery.give();
    }

    fn end_render_alone(&self, s: &Sleepable) {
        let Some(rendering) = self.render.lock().take() else {
            return;
        };
        self.display.end_watch(s);
        // Before the buffers on show can go, and again for a frame shown while
        // the card went.
        let restore = || rendering.screen.iter().for_each(|screen| screen.restore());
        restore();
        rendering.card.unregister(s);
        restore();
        if let Some(behind) = &rendering.behind {
            // The console's mode, which no thread sets any more. Logged if it
            // fails.
            let _ = behind.follow(s, false);
        }
        if let Some(screen) = &rendering.screen {
            screen.end_frames();
        }
        let up = rendering.chip.end(s);
        let shared = self.shared.lock().clone();
        if let Some(shared) = shared {
            // Dropped with the lock let go: it holds the queue.
            let waker = shared.waker.lock().take();
            drop(waker);
            let teller = shared.teller.lock().take();
            drop(teller);
            let shown = shared.shown.lock().take();
            drop(shown);
        }
        // One that hangs is off the bus, and is not touched any more.
        if up.is_none() {
            let gpu = self.aperture.upgrade();
            gpu.inspect(|gpu| self.unshare(gpu));
        }
        self.put(up.map_or(Engines::Down, Engines::Up));
        self.log(format_args!("render node gone"));
        self.turn.give();
    }

    /// Turns the engines off if a run left them up.
    fn turn_off(&self, s: &Sleepable, engines: &mut Engines) {
        if !matches!(engines, Engines::Up(_)) {
            return;
        }
        self.power.engines_up(s, false);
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
    /// or not at all. It answers whether to keep
    /// the turn; if so it has put the engines back itself.
    pub(super) fn on_a_thread(
        self: &Arc<Self>,
        work: impl FnOnce(&Self, &Sleepable, &mut Engines) -> bool + Send + 'static,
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
            let keep = work(&me, s, &mut engines);
            if !keep {
                me.put(engines);
                me.turn.give();
            } else if me.stopping.load(Ordering::Acquire) {
                // The stop came before there was anything to end.
                me.end_render(s);
            }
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
        self.end_render(s);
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
            let rendering = e.render.lock().as_ref().map(|r| Arc::clone(&r.interface));
            if let Some(interface) = rendering {
                out.push_str("render node: ");
                out.push_str(&interface.summary());
                out.push_str("; ");
            } else if e.turn.taken() {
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
            e.on_a_thread(move |me, s, engines| {
                me.run(s, engines, last);
                false
            })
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
            e.on_a_thread(move |me, s, engines| {
                me.try_out(s, engines, trial);
                false
            })
        },
    );
    let e = Arc::clone(engines);
    sysctl::add_trigger(
        t,
        node,
        "si_engines_stop",
        "Write 1 to turn this GPU's engines off",
        move || {
            e.on_a_thread(|me, s, engines| {
                me.turn_off(s, engines);
                false
            })
        },
    );
    let e = Arc::clone(engines);
    sysctl::add_trigger_with(t, node, "si_reset", super::reset::HELP, move |n| {
        super::reset::request(&e, n)
    });
    let e = Arc::clone(engines);
    sysctl::add_trigger_with(
        t,
        node,
        "si_render",
        "Write 1 to give programs a render node on the engines, 0 to take it away",
        move |n| match n {
            0 => {
                let me = Arc::clone(&e);
                sched::spawn("si-render", sched::Priority::KERNEL, move |s| {
                    me.end_render(s);
                })
                .map(|_| ())
                .map_err(|_| Errno::EAGAIN)
            }
            1 => e.on_a_thread(SiEngines::begin_render),
            _ => Err(Errno::EINVAL),
        },
    );
}
