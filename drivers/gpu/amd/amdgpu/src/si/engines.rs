// SPDX-License-Identifier: MIT
// Copyright (c) 2026 The AbyssBSD Project
//! Bringing a GPU's engines up, on request (docs/graphics/southern-islands.md §10):
//! the checks, then each step in the reference's order, each ring tested as
//! it starts. [`super::bring_up`] does the same for power management, which
//! comes after this.
//!
//! [`Engines`] is their lifecycle. The checks refuse before anything is
//! written. One run that writes is allowed since power on. A run that does
//! not get to the end, asked to or not, is taken down again before it
//! returns, so the engines are either all up or all off.

use core::sync::atomic::{AtomicU32, Ordering};

use alloc::vec::Vec;

use super::command_ring::{self, Microcode, Place, Ring, TEST_AFTER, TEST_BEFORE};
use super::dma_engine::{self, Engine};
use super::firmware::{self, Image, MemoryController};
use super::graphics::{self, Config, RunListMemory};
use super::heads::Told;
use super::interrupt_ring::{self, Entry, source};
use super::memory_engine;
use super::memory_hub::{self, Fault, GART_BYTES, Map, Setup};
use super::packets::{command, dma};
use super::page_table::{self, Access, PAGE, page_entry};
use super::survey;
use super::trial::{self, Trial};
use super::{Presence, display, golden, is_gddr5};
use crate::regs::Window;

/// Dword indices the checks read.
mod reg {
    pub(super) const MEMORY_MISC: u32 = 0xa80;
    pub(super) const MEMORY_SHAPE: u32 = 0x9d8;
    /// `IH_CNTL`, whose bit 0 lets the GPU raise interrupts.
    pub(super) const INTERRUPT_CONTROL: u32 = 0xf86;
}

/// A part of the GPU whose status is read after a failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
    Memory,
    Interrupts,
    Dma,
    Graphics,
}

/// What is read of each, the least likely to hang the GPU first: a read that
/// is never answered resets the whole machine, as one of the run list
/// controller's status (`RLC_STAT`) did on 2026-12-24. So of the graphics
/// block only what the reference lets a process read at any time
/// (`si_allowed_read_registers`) is.
const STATUS: [(Block, &[u32]); 4] = [
    // `SRBM_STATUS`, `SRBM_STATUS2`; the last fault's address and status.
    (Block::Memory, &[0x394, 0x393, 0x53f, 0x537]),
    // The ring's read and write pointers.
    (Block::Interrupts, &[0xf82, 0xf83]),
    // Each engine's status and pointers.
    (
        Block::Dma,
        &[0x340d, 0x3402, 0x3403, 0x360d, 0x3602, 0x3603],
    ),
    // `GRBM_STATUS`, `GRBM_STATUS2`, those of the shader engines, `CP_STAT`
    // and the three `CP_STALLED_STAT`s.
    (
        Block::Graphics,
        &[
            0x2004, 0x2002, 0x2005, 0x2006, 0x21a0, 0x219d, 0x219e, 0x219c,
        ],
    ),
];

/// A part that is turned off, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Dma,
    CommandProcessor,
    Interrupts,
    Translation,
    BusMastering,
}

/// Where the driver's own things are in its part of video memory, from
/// [`Area::video`].
pub(super) mod video {
    use super::{Setup, system, trial};
    pub(super) const TABLE: u64 = 0;
    pub(super) const SCRATCH: u64 = Setup::TABLE_BYTES;
    pub(super) const SAVE: u64 = SCRATCH + 0x1000;
    pub(super) const CLEAR: u64 = SCRATCH + 0x2000;
    /// A word to try the processor's window on video memory with.
    pub(super) const TRIAL: u64 = SCRATCH + 0x3000;
    /// The trials': a process's tables, and its data.
    pub(in crate::si) const TABLES: u64 = SCRATCH + 0x4000;
    pub(in crate::si) const TABLES_BYTES: u64 = trial::TABLES_BYTES;
    pub(in crate::si) const DATA: u64 = TABLES + TABLES_BYTES;
    pub(super) const END: u64 = DATA + system::DATA_BYTES as u64;
}
/// How much video memory the driver keeps.
pub const VIDEO_BYTES: u64 = video::END;

/// And in system memory: the interrupt ring, the five rings, a page of
/// words, a page for faulting accesses, and what the trials use.
pub(super) mod system {
    pub(super) const INTERRUPTS: u32 = 0;
    pub(super) const INTERRUPT_BYTES: u32 = 64 << 10;
    pub(super) const RINGS: u32 = INTERRUPT_BYTES;
    pub(super) const RING_BYTES: u32 = 32 << 10;
    pub(super) const WORDS: u32 = RINGS + 5 * RING_BYTES;
    pub(super) const DUMMY: u32 = WORDS + 0x1000;
    /// The trials' commands, and what they read and write.
    pub(in crate::si) const BUFFER: u32 = DUMMY + 0x1000;
    pub(in crate::si) const DATA_BYTES: u32 = 64 << 10;
    pub(in crate::si) const SOURCE: u32 = BUFFER + 0x1000;
    pub(in crate::si) const TARGET: u32 = SOURCE + DATA_BYTES;
    /// The words, a cache line each: the interrupt ring's write pointer,
    /// then for each ring its read pointer, its fence and its test.
    pub(super) const WRITE_BACK: u32 = WORDS;
    pub(super) const fn read_back(ring: u32) -> u32 {
        WORDS + 64 * (1 + ring)
    }
    pub(super) const fn fence(ring: u32) -> u32 {
        WORDS + 64 * (8 + ring)
    }
    pub(super) const TEST: u32 = WORDS + 64 * 15;
}
/// How much system memory the driver shares with the GPU, in one run.
pub const SYSTEM_BYTES: u32 = system::TARGET + system::DATA_BYTES;

/// How many pages of programs' [`Up::place`] has room for.
pub const SLOTS: u32 = 4096;
const _: () = assert!((SLOTS as u64) * PAGE + (SYSTEM_BYTES as u64) < GART_BYTES);

/// How long a fence may take, in microseconds.
const FENCE_US: u32 = 100_000;

/// The memory the driver gives the engines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    /// [`VIDEO_BYTES`] of video memory: its offset.
    pub video: u64,
    /// How much video memory the processor sees through its window.
    pub window: u64,
    /// [`SYSTEM_BYTES`] of zeroed system memory: its bus address.
    pub system: u64,
}

/// That memory, as the processor reaches it. Offsets are in bytes, whole
/// words.
pub trait Memory {
    /// Writes video memory, from the offset `at` in it.
    fn write_video(&self, at: u64, words: &[u32]);
    fn read_video(&self, at: u64) -> u32;
    /// Writes the shared system memory, from the offset `at` in it. What was
    /// written is there for the GPU before any later register write is.
    fn write_system(&self, at: u32, words: &[u32]);
    fn read_system(&self, at: u32) -> u32;
}

/// The rings, by the number they have here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Queue {
    Command(Ring),
    Dma(Engine),
}

/// How many there are.
pub const QUEUES: usize = 5;

impl Queue {
    pub const ALL: [Self; QUEUES] = [
        Self::Command(Ring::Graphics),
        Self::Command(Ring::Compute0),
        Self::Command(Ring::Compute1),
        Self::Dma(Engine::First),
        Self::Dma(Engine::Second),
    ];

    /// Its place in [`Queue::ALL`].
    #[must_use]
    pub const fn index(self) -> usize {
        self.number() as usize
    }

    pub(super) const fn number(self) -> u8 {
        match self {
            Self::Command(ring) => ring.number(),
            Self::Dma(Engine::First) => 3,
            Self::Dma(Engine::Second) => 4,
        }
    }

    /// Where its ring is in the shared memory.
    fn ring(self) -> u32 {
        system::RINGS + system::RING_BYTES * u32::from(self.number())
    }

    fn read_back(self) -> u32 {
        system::read_back(self.number().into())
    }

    fn fence(self) -> u32 {
        system::fence(self.number().into())
    }

    /// Whose fence an interrupt is for.
    #[must_use]
    pub fn of(entry: &Entry) -> Option<Self> {
        match entry.source {
            source::END_OF_PIPE => Ring::ALL
                .into_iter()
                .find(|r| r.number() == entry.ring)
                .map(Self::Command),
            s if s == source::DMA[0] => Some(Self::Dma(Engine::First)),
            s if s == source::DMA[1] => Some(Self::Dma(Engine::Second)),
            _ => None,
        }
    }
}

/// The interrupts there were, counted where they are taken: in the kernel's
/// interrupt handler.
#[derive(Debug, Default)]
pub struct Interrupts {
    read: AtomicU32,
    /// The write pointer that told of the last overflow, or 0.
    overflow: AtomicU32,
    /// Fences told of, for each of [`Queue::ALL`].
    fences: [AtomicU32; QUEUES],
    faults: AtomicU32,
    /// The last fault's page, and its context with bit 8 set.
    fault_page: AtomicU32,
    fault_context: AtomicU32,
    /// A command stream did what it may not.
    refused: AtomicU32,
    others: AtomicU32,
    overflows: AtomicU32,
}

/// [`Interrupts`]' counts at one moment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub fences: [u32; QUEUES],
    pub faults: u32,
    pub refused: u32,
    pub others: u32,
    pub overflows: u32,
}

impl Interrupts {
    /// Takes what is in the ring: for the interrupt handler, one call at a
    /// time. Whether there was anything. The particulars of the first fault
    /// of each look are given to `fault`, and what the display says to
    /// `display`.
    pub fn take(
        &self,
        registers: &dyn Window,
        memory: &dyn Memory,
        fault: &mut dyn FnMut(Fault),
        display: &mut dyn FnMut(Told),
    ) -> bool {
        /// Entries that come while others are handled may bring no interrupt
        /// of their own, so the ring is looked at again; a storm is left to
        /// the next interrupt after this many.
        const LOOKS: usize = 16;
        (0..LOOKS)
            .take_while(|_| self.look(registers, memory, fault, display))
            .count()
            > 0
    }

    /// As new, for the ring a reset GPU is given. Nothing calls
    /// [`Interrupts::take`] meanwhile.
    pub fn clear(&self) {
        let Self {
            read,
            overflow,
            fences,
            faults,
            fault_page,
            fault_context,
            refused,
            others,
            overflows,
        } = self;
        [
            read,
            overflow,
            faults,
            fault_page,
            fault_context,
            refused,
            others,
            overflows,
        ]
        .into_iter()
        .chain(fences)
        .for_each(|count| count.store(0, Ordering::Relaxed));
    }

    /// One look at the ring: whether there was anything.
    fn look(
        &self,
        registers: &dyn Window,
        memory: &dyn Memory,
        fault: &mut dyn FnMut(Fault),
        display: &mut dyn FnMut(Told),
    ) -> bool {
        // Relaxed: the handler is the only one that writes it, and a ring is
        // set up with interrupts off.
        let read = self.read.load(Ordering::Relaxed);
        let write = memory.read_system(system::WRITE_BACK);
        // An overflow's mark, bit 0, stays in the copy until the GPU writes it
        // again: seen once is enough.
        let seen = write & 1 != 0 && write == self.overflow.load(Ordering::Relaxed);
        if write == u32::MAX || seen {
            return false;
        }
        let mut faults = 0;
        let drained = interrupt_ring::drain(
            system::INTERRUPT_BYTES,
            read,
            write,
            &|at| memory.read_system(system::INTERRUPTS + at),
            &mut |entry| {
                if let Some(told) = Told::of(&entry) {
                    told.acknowledge(registers);
                    display(told);
                    return;
                }
                let counter = match (Queue::of(&entry), entry.source) {
                    (Some(queue), _) => &self.fences[queue.index()],
                    (None, s) if source::FAULT.contains(&s) => {
                        faults += 1;
                        return;
                    }
                    (None, source::PRIVILEGED_REGISTER | source::PRIVILEGED_INSTRUCTION) => {
                        &self.refused
                    }
                    (None, _) => &self.others,
                };
                counter.fetch_add(1, Ordering::Relaxed);
            },
        );
        if drained.read == read && !drained.overflowed {
            return false;
        }
        if faults != 0
            && let Some(first) = memory_hub::take_fault(registers)
        {
            self.fault_page.store(first.page, Ordering::Relaxed);
            let context = u32::from(first.context) | 1 << 8;
            // Release: with it, the page is there to be read.
            self.fault_context.store(context, Ordering::Release);
            fault(first);
        }
        // Counted last: whoever sees the count finds the particulars.
        self.faults.fetch_add(faults, Ordering::Release);
        self.read.store(drained.read, Ordering::Relaxed);
        let mark = if drained.overflowed { write } else { 0 };
        self.overflow.store(mark, Ordering::Relaxed);
        if drained.overflowed {
            self.overflows.fetch_add(1, Ordering::Relaxed);
            interrupt_ring::clear_overflow(registers);
        }
        interrupt_ring::set_read(registers, drained.read);
        true
    }

    /// The page and context of the last fault.
    #[must_use]
    pub fn last_fault(&self) -> Option<(u32, u8)> {
        let [context, there, ..] = self.fault_context.load(Ordering::Acquire).to_le_bytes();
        (there != 0).then(|| (self.fault_page.load(Ordering::Relaxed), context))
    }

    #[must_use]
    pub fn counts(&self) -> Counts {
        let get = |c: &AtomicU32| c.load(Ordering::Relaxed);
        Counts {
            fences: self.fences.each_ref().map(get),
            faults: self.faults.load(Ordering::Acquire),
            refused: get(&self.refused),
            others: get(&self.others),
            overflows: get(&self.overflows),
        }
    }
}

/// A step that writes, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Step {
    /// The golden settings.
    Golden,
    /// The memory controller's address space.
    AddressSpace,
    /// The memory engine's firmware and training.
    MemoryEngine,
    /// The driver's table, and translation on.
    Translation,
    /// The interrupt ring. The GPU may master the bus from here on.
    Interrupts,
    /// The graphics block's configuration.
    Graphics,
    /// The run list controller.
    RunList,
    /// The command processor and the graphics ring.
    GraphicsRing,
    ComputeRings,
    DmaRings,
}

impl Step {
    /// In order.
    pub const ALL: [Self; 10] = [
        Self::Golden,
        Self::AddressSpace,
        Self::MemoryEngine,
        Self::Translation,
        Self::Interrupts,
        Self::Graphics,
        Self::RunList,
        Self::GraphicsRing,
        Self::ComputeRings,
        Self::DmaRings,
    ];

    /// Counting from 1.
    #[must_use]
    pub fn from_number(n: i32) -> Option<Self> {
        let at = usize::try_from(n).ok()?.checked_sub(1)?;
        Self::ALL.get(at).copied()
    }
}

/// Why a GPU was left alone. Nothing was written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// A run that wrote has been made since this kernel started.
    AlreadyRun,
    /// A register the checks need reads all ones.
    Silent,
    NotPosted,
    NotGddr5,
    /// Not as the firmware leaves it at power on: something has been at it.
    NotCold,
    /// The memory's rows are not what the tiling table is for.
    MemoryShape(u32),
    /// Display controllers are on, a bit each: the memory would be trained
    /// under a picture.
    DisplaysOn(u32),
    MemoryEngine(memory_engine::Error),
    /// Where video memory is makes no sense.
    Map,
    /// The driver's memory is not where the GPU or the processor reach it.
    Area,
    /// A firmware file could not be read: which.
    Firmware(&'static str),
}

/// What a step failed with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepError {
    MemoryEngine(memory_engine::Error),
    Setup(memory_hub::SetupError),
    /// Video memory did not read back what was written through the
    /// processor's window: what it read.
    VideoMemory(u32),
    Graphics(graphics::Error),
    /// The hardware would not take a ring's place.
    Place,
    /// A ring did not run its test.
    Test(Queue),
    /// Or did not write its fence.
    Fence(Queue),
    /// Or wrote it, and no interrupt came.
    Interrupt(Queue),
    /// There is no room in a ring, or in a trial's commands.
    Full(Queue),
    /// A trial's tables could not be made.
    Tables(page_table::Error),
    /// A trial's result is wrong: whose, at which byte, and what was there.
    Data(Queue, u32, u32),
    /// A trial's fault is not the one made on purpose, or was not told of:
    /// the last one's page and context.
    Fault(Option<(u32, u8)>),
}

/// The firmware files a run needs.
#[derive(Debug)]
pub struct Files {
    pub memory: Vec<u8>,
    pub run_list: Vec<u8>,
    pub prefetch: Vec<u8>,
    pub constant: Vec<u8>,
    pub micro: Vec<u8>,
}

/// The files, read.
struct Firmware<'a> {
    memory: MemoryController<'a>,
    run_list: Image<'a>,
    microcode: Microcode<'a>,
}

/// The microcode's version and feature version, by engine.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Versions {
    pub run_list: (u32, u32),
    pub prefetch: (u32, u32),
    pub constant: (u32, u32),
    pub micro: (u32, u32),
}

impl Files {
    /// The versions, if the files can be read.
    #[must_use]
    pub fn versions(&self) -> Option<Versions> {
        let Firmware {
            run_list,
            microcode,
            ..
        } = self.read().ok()?;
        let of = |image: Image<'_>| (image.version, image.feature);
        Some(Versions {
            run_list: of(run_list),
            prefetch: of(microcode.prefetch),
            constant: of(microcode.constant),
            micro: of(microcode.micro),
        })
    }

    fn read(&self) -> Result<Firmware<'_>, Refusal> {
        use firmware::file;
        let image = |name, bytes| Image::parse(bytes).map_err(|_| Refusal::Firmware(name));
        Ok(Firmware {
            memory: MemoryController::parse(&self.memory)
                .map_err(|_| Refusal::Firmware(file::MC))?,
            run_list: image(file::RLC, &self.run_list)?,
            microcode: Microcode {
                prefetch: image(file::PFP, &self.prefetch)?,
                constant: image(file::CE, &self.constant)?,
                micro: image(file::ME, &self.micro)?,
            },
        })
    }
}

/// What a run goes through, for the caller's log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Every check passed.
    Checked(Map),
    /// A step is about to be made.
    Before(Step),
    /// The memory controller was busy around [`Step::AddressSpace`], for as
    /// long as the reference waits.
    MemoryBusy,
    /// A ring passed its test, wrote its fence and interrupted.
    Works(Queue),
    /// A step or a trial failed. Nothing has been read since.
    Failing(StepError),
    /// The status of a part is about to be read, before anything is turned
    /// off; then a register's dword index and value.
    Reading(Block),
    Status(u32, u32),
    /// The fault made on purpose was told of, or was not in time: the last
    /// one's page and context.
    Faulted(Option<(u32, u8)>),
    Trying(Trial),
    Passed(Trial),
    /// A part is about to be turned off.
    TurningOff(Part),
    /// Everything is off.
    Off,
}

/// The GPU as a run reaches it.
pub struct Machine<'a> {
    pub registers: &'a dyn Window,
    pub memory: &'a dyn Memory,
    pub area: Area,
    /// Counted by the interrupt handler, which is in place.
    pub interrupts: &'a Interrupts,
    /// Lets the GPU master the bus, or not.
    pub bus_master: &'a dyn Fn(bool),
    pub delay_us: &'a dyn Fn(u64),
    pub report: &'a dyn Fn(Event),
}

impl core::fmt::Debug for Machine<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Machine").finish_non_exhaustive()
    }
}

/// A ring as it is written: how far, and its last fence.
#[derive(Clone, Copy, Debug, Default)]
struct Written {
    /// In words, from the ring's start.
    at: u32,
    fence: u32,
}

/// The engines, up.
#[derive(Clone, Debug)]
pub struct Up {
    map: Map,
    config: Config,
    written: [Written; QUEUES],
    /// [`Up::gate_clocks`] was called.
    gated: bool,
}

/// One GPU's engines since power on.
#[derive(Clone, Debug, Default)]
pub enum Engines {
    /// Nothing has been written.
    #[default]
    Untouched,
    Up(Up),
    /// Stopped after a step, as asked, and taken down.
    Stopped(Step),
    /// A step failed, and they were taken down.
    Failed(Step, StepError),
    /// A trial failed, and they were taken down.
    Broken(Trial, StepError),
    /// Taken down after they were up.
    Down,
}

impl Engines {
    /// Checks the GPU and, if `last` names a step, makes the steps up to it.
    /// With `None` only the checks are made, which may be done again. With
    /// `pictures`, a GPU that shows one is not refused.
    ///
    /// # Errors
    ///
    /// [`Refusal`]: nothing was written. A step that fails is not one: it is
    /// [`Engines::Failed`].
    pub fn start(
        &mut self,
        machine: &Machine<'_>,
        files: &Files,
        last: Option<Step>,
        pictures: bool,
    ) -> Result<(), Refusal> {
        if !matches!(self, Self::Untouched) {
            return Err(Refusal::AlreadyRun);
        }
        let firmware = files.read()?;
        let map = check(machine, pictures)?;
        (machine.report)(Event::Checked(map));
        let Some(last) = last else {
            return Ok(());
        };
        let mut run = Run {
            machine,
            firmware,
            setup: setup(map, machine.area),
            config: None,
            written: [Written::default(); QUEUES],
        };
        for step in Step::ALL {
            (machine.report)(Event::Before(step));
            if let Err(error) = run.make(step) {
                tell_failing(machine, error);
                take_down(machine);
                *self = Self::Failed(step, error);
                return Ok(());
            }
            if step == last {
                break;
            }
        }
        *self = match run.config {
            Some(config) if last == Step::DmaRings => Self::Up(Up {
                map,
                config,
                written: run.written,
                gated: false,
            }),
            _ => {
                take_down(machine);
                Self::Stopped(last)
            }
        };
        Ok(())
    }

    /// Tries the engines out. Whether they were up to be tried; if the trial
    /// failed they no longer are.
    pub fn try_out(&mut self, machine: &Machine<'_>, trial: Trial) -> bool {
        let Self::Up(up) = self else {
            return false;
        };
        (machine.report)(Event::Trying(trial));
        match trial.run(up, machine) {
            Ok(()) => (machine.report)(Event::Passed(trial)),
            Err(error) => {
                tell_failing(machine, error);
                take_down(machine);
                *self = Self::Broken(trial, error);
            }
        }
        true
    }

    /// Takes the engines down if they are up; any other state is left as it
    /// is. Work in them is lost.
    pub fn stop(&mut self, machine: &Machine<'_>) {
        if matches!(self, Self::Up(_)) {
            take_down(machine);
            *self = Self::Down;
        }
    }
}

impl Up {
    #[must_use]
    pub fn map(&self) -> Map {
        self.map
    }

    #[must_use]
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// The last of the reference's start, made once the rest is done, power
    /// management's included (`amdgpu_device_set_cg_state`): the clock gating
    /// it leaves the engines with. Once, and not after a fault, when what it
    /// reads would hang the machine. It is not undone: the engines are not
    /// started again before a power off. Whether it was made now.
    pub fn gate_clocks(&mut self, machine: &Machine<'_>) -> bool {
        if self.gated || machine.interrupts.counts().faults != 0 {
            return false;
        }
        self.gated = true;
        graphics::gate_clocks(machine.registers, machine.delay_us);
        for engine in Engine::ALL {
            dma_engine::gate_clocks(machine.registers, engine);
        }
        true
    }

    /// Numbers the jobs that follow on from `before`'s, the engines before the
    /// GPU was reset: all of those count as finished. For engines that have
    /// just come up, with nothing in their rings.
    pub fn follow(&mut self, machine: &Machine<'_>, before: &Self) {
        for queue in Queue::ALL {
            let last = before.last(queue);
            self.written[queue.index()].fence = last;
            machine.memory.write_system(queue.fence(), &[last]);
        }
    }

    /// Gives `queue` the packets `write` appends, with a fence after
    /// them. The answer is the fence's number, for [`Up::finished`].
    ///
    /// # Errors
    ///
    /// [`StepError::Full`]: nothing was given.
    pub fn submit(
        &mut self,
        machine: &Machine<'_>,
        queue: Queue,
        write: impl FnOnce(&mut Vec<u32>),
    ) -> Result<u32, StepError> {
        submit(machine, self.map, &mut self.written, queue, write)
    }

    /// The number of the last job `queue` was given.
    #[must_use]
    pub fn last(&self, queue: Queue) -> u32 {
        self.written[queue.index()].fence
    }

    /// Where `queue`'s jobs write their numbers, by the memory controller's
    /// address.
    #[must_use]
    pub fn fence_address(&self, queue: Queue) -> u64 {
        self.map.gart + u64::from(queue.fence())
    }

    /// Puts the page of system memory at `bus`, or nothing, in one of the
    /// driver's own address space's [`SLOTS`]: the page's address there, which
    /// jobs use outside their buffers. The caller sees to it that no job
    /// still uses what was in it. `None` if there is no such slot or page.
    pub fn place(&self, machine: &Machine<'_>, slot: u32, bus: Option<u64>) -> Option<u64> {
        self.place_run(machine, slot, &[bus])
    }

    /// The same for a run of slots from `first`: the first page's address.
    /// None of them is changed if one cannot be.
    pub fn place_run(
        &self,
        machine: &Machine<'_>,
        first: u32,
        pages: &[Option<u64>],
    ) -> Option<u64> {
        let Machine {
            registers,
            memory,
            area,
            ..
        } = *machine;
        let end = u64::from(first) + pages.len() as u64;
        let bad = |b: &u64| !b.is_multiple_of(PAGE) || *b >= 1 << 40;
        if pages.is_empty() || end > u64::from(SLOTS) || pages.iter().flatten().any(bad) {
            return None;
        }
        let page = u64::from(SYSTEM_BYTES) / PAGE + u64::from(first);
        let words: Vec<u32> = pages
            .iter()
            .flat_map(|bus| {
                let entry = bus.map_or(0, |bus| {
                    page_entry(page_table::Memory::System(bus), Access::READ_WRITE, 0)
                });
                #[allow(clippy::cast_possible_truncation, reason = "the halves")]
                [entry as u32, (entry >> 32) as u32]
            })
            .collect();
        memory.write_video(area.video + video::TABLE + page * 8, &words);
        memory_hub::flush_host_writes(registers);
        memory_hub::invalidate(registers, 0);
        Some(self.map.gart + page * PAGE)
    }

    /// The last fence `queue` has written.
    #[must_use]
    pub fn finished(memory: &dyn Memory, queue: Queue) -> u32 {
        memory.read_system(queue.fence())
    }
}

fn setup(map: Map, area: Area) -> Setup {
    let video = map.vram + area.video;
    Setup {
        map,
        table: video + video::TABLE,
        scratch: video + video::SCRATCH,
        dummy: area.system + u64::from(system::DUMMY),
    }
}

/// Everything that can refuse, before the first write.
fn check(machine: &Machine<'_>, pictures: bool) -> Result<Map, Refusal> {
    let registers = machine.registers;
    let answer = |r: u32| match registers.read32(r as usize * 4) {
        u32::MAX => Err(Refusal::Silent),
        value => Ok(value),
    };
    match super::presence(registers) {
        Presence::Silent => return Err(Refusal::Silent),
        Presence::NotPosted => return Err(Refusal::NotPosted),
        Presence::Posted { .. } => {}
    }
    if !is_gddr5(answer(reg::MEMORY_MISC)?) {
        return Err(Refusal::NotGddr5);
    }
    let engines = survey::Engines::from_registers(
        answer(survey::MEMORY_ENGINE)?,
        answer(survey::MEMORY_TRAINING)?,
        answer(survey::RUN_LIST_CONTROL)?,
        answer(survey::INTERRUPT_RING_CONTROL)?,
    )
    .ok_or(Refusal::Silent)?;
    if engines.memory
        || engines.run_list
        || engines.interrupt_ring
        || answer(reg::INTERRUPT_CONTROL)? & 1 != 0
    {
        return Err(Refusal::NotCold);
    }
    let shape = answer(reg::MEMORY_SHAPE)?;
    if !graphics::takes_memory(shape) {
        return Err(Refusal::MemoryShape(shape));
    }
    let on = display::controllers(registers).map_err(|display::Silent| Refusal::Silent)?;
    if on != 0 && !pictures {
        return Err(Refusal::DisplaysOn(on));
    }
    memory_engine::check(registers).map_err(Refusal::MemoryEngine)?;
    let map = Map::read(registers).ok_or(Refusal::Map)?;
    let Area {
        video,
        window,
        system,
    } = machine.area;
    let end = video.checked_add(VIDEO_BYTES).ok_or(Refusal::Area)?;
    let shared_end = system
        .checked_add(u64::from(SYSTEM_BYTES))
        .ok_or(Refusal::Area)?;
    if end > window.min(map.vram_bytes)
        || shared_end > 1 << 40
        || !system.is_multiple_of(PAGE)
        || setup(map, machine.area).check().is_err()
    {
        return Err(Refusal::Area);
    }
    Ok(map)
}

/// A ring's place, by the memory controller's address.
fn place(map: Map, queue: Queue) -> Place {
    Place {
        address: map.gart + u64::from(queue.ring()),
        bytes: system::RING_BYTES,
        read_back: map.gart + u64::from(queue.read_back()),
    }
}

/// Puts packets in a ring, padded as it needs, and tells the engine.
fn append(
    machine: &Machine<'_>,
    written: &mut [Written; QUEUES],
    queue: Queue,
    mut packets: Vec<u32>,
) -> Result<(), StepError> {
    const WORDS: u32 = system::RING_BYTES / 4;
    let index = queue.index();
    let read = machine.memory.read_system(queue.read_back());
    let read = match queue {
        Queue::Command(_) => {
            command::pad(&mut packets, command::RING_ALIGN);
            read
        }
        Queue::Dma(_) => {
            dma::pad(&mut packets, dma::RING_ALIGN);
            read / 4
        }
    } % WORDS;
    let at = written[index].at;
    // One word is never used: a full ring would look empty.
    let used = at.wrapping_sub(read) % WORDS;
    let count = u32::try_from(packets.len()).map_err(|_| StepError::Full(queue))?;
    if count >= WORDS - used {
        return Err(StepError::Full(queue));
    }
    let start = queue.ring();
    let first = packets.len().min((WORDS - at) as usize);
    machine
        .memory
        .write_system(start + at * 4, &packets[..first]);
    if first < packets.len() {
        machine.memory.write_system(start, &packets[first..]);
    }
    let at = (at + count) % WORDS;
    written[index].at = at;
    match queue {
        Queue::Command(ring) => command_ring::publish(machine.registers, ring, at),
        Queue::Dma(engine) => dma_engine::publish(machine.registers, engine, at),
    }
    Ok(())
}

fn submit(
    machine: &Machine<'_>,
    map: Map,
    written: &mut [Written; QUEUES],
    queue: Queue,
    write: impl FnOnce(&mut Vec<u32>),
) -> Result<u32, StepError> {
    let index = queue.index();
    let number = written[index].fence.wrapping_add(1);
    let address = map.gart + u64::from(queue.fence());
    let mut packets = Vec::new();
    write(&mut packets);
    match queue {
        Queue::Command(_) => {
            command::fence(&mut packets, address, u64::from(number), false, true);
        }
        Queue::Dma(_) => dma::fence(&mut packets, address, u64::from(number), false, true),
    }
    append(machine, written, queue, packets)?;
    written[index].fence = number;
    Ok(number)
}

/// Waits until `done`, for as long as a fence may take.
pub(super) fn wait(machine: &Machine<'_>, done: impl Fn() -> bool) -> bool {
    for _ in 0..FENCE_US {
        if done() {
            return true;
        }
        (machine.delay_us)(1);
    }
    done()
}

/// A run under way.
struct Run<'a> {
    machine: &'a Machine<'a>,
    firmware: Firmware<'a>,
    setup: Setup,
    config: Option<Config>,
    written: [Written; QUEUES],
}

impl Run<'_> {
    fn make(&mut self, step: Step) -> Result<(), StepError> {
        let Machine {
            registers,
            memory,
            delay_us,
            area,
            ..
        } = *self.machine;
        match step {
            Step::Golden => golden::apply(registers, golden::tahiti()),
            Step::AddressSpace => {
                let idle = memory_hub::program(registers, delay_us, &self.setup)
                    .map_err(StepError::Setup)?;
                if !idle {
                    (self.machine.report)(Event::MemoryBusy);
                }
            }
            Step::MemoryEngine => {
                memory_engine::load(registers, delay_us, &self.firmware.memory)
                    .map_err(StepError::MemoryEngine)?;
            }
            Step::Translation => {
                self.write_table()?;
                memory_hub::flush_host_writes(registers);
                memory_hub::enable(registers, &self.setup).map_err(StepError::Setup)?;
            }
            Step::Interrupts => {
                let ring = interrupt_ring::Ring {
                    address: self.setup.map.gart + u64::from(system::INTERRUPTS),
                    bytes: system::INTERRUPT_BYTES,
                    write_back: self.setup.map.gart + u64::from(system::WRITE_BACK),
                    dummy: self.setup.dummy,
                };
                (self.machine.bus_master)(true);
                if !interrupt_ring::enable(registers, &ring) {
                    return Err(StepError::Place);
                }
                memory_hub::fault_interrupts(registers, true);
            }
            Step::Graphics => {
                let config =
                    graphics::configure(registers, delay_us).map_err(StepError::Graphics)?;
                self.config = Some(config);
            }
            Step::RunList => {
                let lists = RunListMemory {
                    save: self.setup.map.vram + area.video + video::SAVE,
                    clear: self.setup.map.vram + area.video + video::CLEAR,
                };
                if let Some(config) = &self.config {
                    memory.write_video(area.video + video::SAVE, graphics::save_list());
                    let block = graphics::clear_state_block(lists.clear, config);
                    memory.write_video(area.video + video::CLEAR, &block);
                    memory_hub::flush_host_writes(registers);
                }
                graphics::start_run_list(registers, delay_us, &self.firmware.run_list, &lists);
            }
            Step::GraphicsRing => {
                command_ring::load(registers, delay_us, &self.firmware.microcode);
                self.set_up(Ring::Graphics)?;
                let queue = Queue::Command(Ring::Graphics);
                let mut packets = Vec::new();
                command::initialize(&mut packets);
                self.append(queue, packets)?;
                command_ring::start(registers, delay_us);
                let mut packets = Vec::new();
                command::clear_state(&mut packets);
                self.append(queue, packets)?;
                self.test(queue)?;
                self.fence(queue)?;
            }
            Step::ComputeRings => {
                let rings = [Ring::Compute0, Ring::Compute1];
                for ring in rings {
                    self.set_up(ring)?;
                }
                for ring in rings {
                    self.test(Queue::Command(ring))?;
                }
                command_ring::finish(registers, delay_us);
                for ring in rings {
                    self.fence(Queue::Command(ring))?;
                }
            }
            Step::DmaRings => {
                for engine in Engine::ALL {
                    let queue = Queue::Dma(engine);
                    if !dma_engine::start(registers, engine, &place(self.setup.map, queue)) {
                        return Err(StepError::Place);
                    }
                    self.test(queue)?;
                    self.fence(queue)?;
                }
            }
        }
        Ok(())
    }

    /// The driver's table: the shared memory at the window's start, and
    /// nothing after it.
    fn write_table(&self) -> Result<(), StepError> {
        let Machine { memory, area, .. } = *self.machine;
        let trial = area.video + video::TRIAL;
        for pattern in [0x5aa5_c33c, 0xa55a_3cc3] {
            memory.write_video(trial, &[pattern]);
            memory_hub::flush_host_writes(self.machine.registers);
            let read = memory.read_video(trial);
            if read != pattern {
                return Err(StepError::VideoMemory(read));
            }
        }
        // Video memory may hold anything: what is not mapped must be zeroes.
        let table = area.video + video::TABLE;
        let mapped = u64::from(SYSTEM_BYTES) / PAGE;
        let mut page = Vec::with_capacity(1024);
        for first in (0..GART_BYTES / PAGE).step_by(512) {
            page.clear();
            for index in first..first + 512 {
                let entry = if index < mapped {
                    let bus = area.system + index * PAGE;
                    page_entry(page_table::Memory::System(bus), Access::READ_WRITE, 0)
                } else {
                    0
                };
                #[allow(clippy::cast_possible_truncation, reason = "the halves")]
                page.extend([entry as u32, (entry >> 32) as u32]);
            }
            memory.write_video(table + first * 8, &page);
        }
        Ok(())
    }

    fn set_up(&self, ring: Ring) -> Result<(), StepError> {
        let place = place(self.setup.map, Queue::Command(ring));
        if command_ring::set_up(self.machine.registers, self.machine.delay_us, ring, &place) {
            Ok(())
        } else {
            Err(StepError::Place)
        }
    }

    fn append(&mut self, queue: Queue, packets: Vec<u32>) -> Result<(), StepError> {
        append(self.machine, &mut self.written, queue, packets)
    }

    /// The reference's ring tests: a register written by the command
    /// processor, a word of memory by a DMA engine.
    fn test(&mut self, queue: Queue) -> Result<(), StepError> {
        let Machine {
            registers,
            memory,
            delay_us,
            ..
        } = *self.machine;
        let mut packets = Vec::new();
        let passed = match queue {
            Queue::Command(_) => {
                command_ring::begin_test(registers);
                command::write_scratch(&mut packets, TEST_AFTER);
                self.append(queue, packets)?;
                command_ring::finish_test(registers, delay_us)
            }
            Queue::Dma(_) => {
                memory.write_system(system::TEST, &[TEST_BEFORE]);
                let address = self.setup.map.gart + u64::from(system::TEST);
                dma::write(&mut packets, address, &[TEST_AFTER]);
                self.append(queue, packets)?;
                wait(self.machine, || {
                    memory.read_system(system::TEST) == TEST_AFTER
                })
            }
        };
        if passed {
            Ok(())
        } else {
            Err(StepError::Test(queue))
        }
    }

    /// A fence by itself, which is to be written and to interrupt.
    fn fence(&mut self, queue: Queue) -> Result<(), StepError> {
        let Machine {
            registers,
            memory,
            interrupts,
            ..
        } = *self.machine;
        match queue {
            Queue::Command(ring) => command_ring::fence_interrupts(registers, ring, true),
            Queue::Dma(engine) => dma_engine::trap_interrupts(registers, engine, true),
        }
        let index = queue.index();
        let before = interrupts.counts().fences[index];
        let map = self.setup.map;
        let number = submit(self.machine, map, &mut self.written, queue, |_| {})?;
        if !wait(self.machine, || Up::finished(memory, queue) == number) {
            return Err(StepError::Fence(queue));
        }
        if !wait(self.machine, || interrupts.counts().fences[index] != before) {
            return Err(StepError::Interrupt(queue));
        }
        (self.machine.report)(Event::Works(queue));
        Ok(())
    }
}

/// Says what failed, then how the GPU is, a part at a time.
fn tell_failing(machine: &Machine<'_>, error: StepError) {
    (machine.report)(Event::Failing(error));
    for (block, registers) in STATUS {
        (machine.report)(Event::Reading(block));
        for r in registers {
            let value = machine.registers.read32(*r as usize * 4);
            (machine.report)(Event::Status(*r, value));
        }
    }
}

/// Turns everything off, in the reverse order, however far a run got; the
/// GPU does not master the bus after it.
///
/// Everything but the run list controller, which works in video memory alone.
/// The reference stops it here, but on the Mac Pro, after a translation
/// fault, a read of its status that follows was never answered and the machine
/// was reset, twice (2026-12-24). With no fault before, it can be stopped.
fn take_down(machine: &Machine<'_>) {
    let Machine {
        registers,
        delay_us,
        ..
    } = *machine;
    let turning = |part| (machine.report)(Event::TurningOff(part));
    turning(Part::Dma);
    for engine in Engine::ALL {
        dma_engine::trap_interrupts(registers, engine, false);
        dma_engine::stop(registers, engine);
    }
    turning(Part::CommandProcessor);
    for ring in Ring::ALL {
        command_ring::fence_interrupts(registers, ring, false);
    }
    command_ring::halt(registers, delay_us);
    turning(Part::Interrupts);
    memory_hub::fault_interrupts(registers, false);
    interrupt_ring::disable(registers);
    delay_us(1000);
    turning(Part::Translation);
    memory_hub::disable(registers);
    turning(Part::BusMastering);
    (machine.bus_master)(false);
    (machine.report)(Event::Off);
}
