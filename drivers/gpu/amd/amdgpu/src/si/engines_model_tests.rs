// SPDX-License-Identifier: MIT
// Copyright (c) 2026 The AbyssBSD Project
//! The engines' start on request, against a model GPU that finds its rings
//! through the driver's table, runs the packets they hold, and interrupts.
//! (`engine_tests` holds the register accesses against the machine's.)

use core::cell::{Cell, RefCell};
use std::boxed::Box;
use std::collections::{BTreeMap, BTreeSet};
use std::vec::Vec;

use super::engines::{
    Area, Block, Counts, Engines, Event, Files, Interrupts, Machine, Memory, Part, QUEUES, Queue,
    Refusal, SLOTS, SYSTEM_BYTES, Step, StepError, Up, VIDEO_BYTES,
};
use super::firmware::tests::file;
use super::frame::{self, Commands, Job};
use super::memory_hub::{Fault, INVALIDATE_REQUEST, Map, PROCESS_CONTEXTS, base_register};
use super::packets::{command, dma};
use super::page_table::{Access, Memory as Place, PAGE, Space, Tables};
use super::trial::Trial;
use crate::regs::Window;

const VRAM: u64 = 0xf4_0000_0000;
const GART: u64 = 0xff_0000_0000;
const AREA: Area = Area {
    video: 16 << 20,
    window: 256 << 20,
    system: 0x1_2345_0000,
};

const COMMANDS: u32 = 0x21b6;
const TABLE: u32 = 0x54f;
const TRANSLATION: u32 = 0x504;
const RUN_LIST: u32 = 0x30c0;
const RING: u32 = 0xf80;
const DMA: [u32; 2] = [0x3400, 0x3600];
/// The command rings' first registers, and their write pointers.
const RINGS: [(u32, u32); 3] = [(0x3040, 0x3045), (0x3060, 0x3064), (0x3065, 0x3069)];

/// What is wrong with a model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Broken {
    #[default]
    Nothing,
    /// The rings are never run.
    Stuck,
    /// Video memory cannot be reached by the processor.
    Window,
    /// The process's tables are not looked at again when they change.
    Stale,
    /// Faults are not told of.
    Quiet,
    /// Something faults beside work that is right.
    Faulty,
    /// The DMA engines' copies are wrong by a byte.
    Copies,
    /// Fences are lost, or interrupts are.
    Fences,
    Interrupts,
}

struct Card {
    registers: RefCell<BTreeMap<u32, u32>>,
    video: RefCell<Vec<u32>>,
    system: RefCell<Vec<u32>>,
    interrupts: Interrupts,
    faults: RefCell<Vec<Fault>>,
    bus_master: Cell<bool>,
    /// Video memory was written and the write is not flushed.
    unflushed: Cell<bool>,
    broken: Cell<Broken>,
    writes: Cell<usize>,
    /// The registers written.
    touched: RefCell<BTreeSet<u32>>,
    /// Each context's directory as of its last invalidation.
    directories: RefCell<BTreeMap<u32, u64>>,
    /// How far each ring is run, in words.
    run: Cell<[u32; QUEUES]>,
    events: RefCell<Vec<Event>>,
}

impl Card {
    fn new() -> Self {
        let words = |bytes: u64| usize::try_from(bytes / 4).unwrap();
        Self {
            registers: RefCell::new(BTreeMap::from([
                (0x150a, 0x1800),
                (0xa80, 0x5000_66aa),
                (0x9d8, 0x262),
                (0xa3a, 0xc000_00e0),
                (0x809, 0xf57f_f400),
                (0xf86, 0x0108_0000),
                // The run list controller's block, clocked and quiet.
                (0x30d3, 0b0110),
                (0x3103, 0b0110),
                // What earlier users of video memory leave in a context.
                (TRANSLATION, 0),
            ])),
            // Not zeroes: nothing says video memory is.
            video: RefCell::new(std::vec![0xffff_ffff; words(VIDEO_BYTES)]),
            system: RefCell::new(std::vec![0; words(u64::from(SYSTEM_BYTES))]),
            interrupts: Interrupts::default(),
            faults: RefCell::default(),
            bus_master: Cell::new(false),
            unflushed: Cell::new(false),
            broken: Cell::default(),
            writes: Cell::new(0),
            touched: RefCell::default(),
            directories: RefCell::default(),
            run: Cell::default(),
            events: RefCell::default(),
        }
    }

    fn at(&self, register: u32) -> u32 {
        self.registers.borrow().get(&register).copied().unwrap_or(0)
    }

    fn set(&self, register: u32, value: u32) {
        self.registers.borrow_mut().insert(register, value);
    }

    fn video_word(at: u64) -> usize {
        usize::try_from(at.checked_sub(AREA.video).unwrap() / 4).unwrap()
    }

    fn entry(&self, offset: u64) -> u64 {
        assert!(!self.unflushed.get(), "a table not flushed is read");
        let at = Self::video_word(offset);
        let video = self.video.borrow();
        u64::from(video[at]) | u64::from(video[at + 1]) << 32
    }

    /// The entry of a page: in the driver's flat table for context 0, which
    /// has its window, else by the context's directory.
    fn walk(&self, context: u32, address: u64) -> u64 {
        assert_eq!(self.at(TRANSLATION) & 1, 1, "{address:#x} untranslated");
        if context == 0 {
            let page = address.checked_sub(GART).unwrap() >> 12;
            return self.entry((u64::from(self.at(TABLE)) << 12) - VRAM + page * 8);
        }
        let directories = self.directories.borrow();
        let Some(directory) = directories.get(&context) else {
            return 0;
        };
        let table = self.entry(directory - VRAM + (address >> 22) * 8);
        if table & 1 == 0 {
            return 0;
        }
        self.entry((table & 0xff_ffff_f000) - VRAM + (address >> 12 & 0x3ff) * 8)
    }

    /// The word at `address`, changed to `value` if there is one. An access
    /// with no translation is told of, and reaches nothing.
    fn access(&self, context: u32, address: u64, value: Option<u32>) -> u32 {
        assert!(self.bus_master.get(), "{address:#x} with no bus mastering");
        assert!(address.is_multiple_of(4));
        let entry = self.walk(context, address);
        let allowed = if value.is_some() { 1 << 6 } else { 1 << 5 };
        if entry & 1 == 0 || entry & allowed == 0 {
            assert_ne!(context, 0, "{address:#x}: {entry:#x}");
            if self.broken.get() != Broken::Quiet {
                self.set(0x53f, u32::try_from(address >> 12).unwrap());
                self.set(0x537, context << 25 | u32::from(value.is_some()) << 24 | 1);
                self.raise(146, 0);
            }
            return 0;
        }
        let place = (entry & 0xff_ffff_f000) | (address & 0xfff);
        let (memory, at) = if entry & 2 == 0 {
            (&self.video, Self::video_word(place))
        } else {
            // System memory is always snooped.
            assert_ne!(entry & 4, 0);
            let at = (place - AREA.system) / 4;
            (&self.system, usize::try_from(at).unwrap())
        };
        let word = &mut memory.borrow_mut()[at];
        if let Some(value) = value {
            *word = value;
        }
        *word
    }

    fn load(&self, address: u64) -> u32 {
        self.access(0, address, None)
    }

    fn store(&self, address: u64, value: u32) {
        self.access(0, address, Some(value));
    }

    /// A register written by a ring.
    fn ring_write(&self, register: u32, value: u32) {
        self.set(register, value);
        if register != INVALIDATE_REQUEST || self.broken.get() == Broken::Stale {
            return;
        }
        for context in PROCESS_CONTEXTS.filter(|c| value & 1 << c != 0) {
            let directory = u64::from(self.at(base_register(context))) << 12;
            self.directories.borrow_mut().insert(context, directory);
        }
    }

    /// Puts an entry in the interrupt ring and interrupts.
    fn raise(&self, source: u32, ring: u32) {
        if self.broken.get() == Broken::Interrupts
            || self.at(RING) & 1 == 0
            || self.at(RING + 6) & 1 == 0
        {
            return;
        }
        let base = u64::from(self.at(RING + 1)) << 8;
        let bytes = 4 << (self.at(RING) >> 1 & 0x1f);
        let write = self.at(RING + 3);
        for (n, word) in (0..).zip([source, 0, ring, 0]) {
            self.store(base + u64::from(write) + n * 4, word);
        }
        let write = (write + 16) % bytes;
        self.set(RING + 3, write);
        let copy = u64::from(self.at(RING + 5)) | u64::from(self.at(RING + 4)) << 32;
        self.store(copy, write);
        self.handle();
    }

    /// The kernel's handler.
    fn handle(&self) -> bool {
        let before = self.interrupts.counts().faults;
        let mut fault = |f: Fault| {
            // Whoever sees the count has to find the particulars.
            assert_eq!(self.interrupts.counts().faults, before);
            assert_eq!(self.interrupts.last_fault(), Some((f.page, f.context)));
            self.faults.borrow_mut().push(f);
        };
        self.interrupts
            .take(self, self, &mut fault, &mut |told| panic!("{told:?}"))
    }

    /// What a ring holds, from where it was run to up to `write`, in words.
    fn fetch(&self, queue: usize, base: u64, words: u32, write: u32) -> Vec<u32> {
        let mut run = self.run.get();
        let mut out = Vec::new();
        while run[queue] != write {
            out.push(self.load(base + u64::from(run[queue]) * 4));
            run[queue] = (run[queue] + 1) % words;
        }
        self.run.set(run);
        out
    }

    fn run_commands(&self) {
        if self.at(COMMANDS) != 0 || self.broken.get() == Broken::Stuck {
            return;
        }
        for (n, (first, write)) in (0u32..).zip(RINGS) {
            let base = u64::from(self.at(first)) << 8;
            if base == 0 {
                continue;
            }
            let queue = n as usize;
            let words = 2 << (self.at(first + 1) & 0x3f);
            let packets = self.fetch(queue, base, words, self.at(write));
            self.commands(n, 0, &packets);
            let (low, high) = (self.at(first + 2 + u32::from(n == 0)), 0xff);
            self.store(u64::from(low) | high << 32, self.run.get()[queue]);
        }
    }

    /// Command ring `n`'s packets, by a context's addresses.
    fn commands(&self, n: u32, context: u32, packets: &[u32]) {
        let mut rest = packets;
        while let [header, after @ ..] = rest {
            if *header == 0x8000_0000 {
                rest = after;
                continue;
            }
            if header >> 30 != 3 {
                // Not a packet: the engine hangs.
                self.broken.set(Broken::Stuck);
            }
            if self.broken.get() == Broken::Stuck {
                return;
            }
            let (body, after) = after.split_at((header >> 16 & 0x3fff) as usize + 1);
            rest = after;
            let address =
                |at: usize, mask| u64::from(body[at]) | u64::from(body[at + 1] & mask) << 32;
            match header >> 8 & 0xff {
                // Of the configuration registers, the ring test's.
                0x68 => self.set(0x2000 + body[0], body[1]),
                0x37 if body[0] >> 8 & 0xf == 0 => {
                    assert_eq!(context, 0, "a process writes a register");
                    self.ring_write(body[1], body[3]);
                }
                // The word is already what is waited for, or never will be.
                0x3c if body[0] >> 4 & 1 == 1 => {
                    let word = self.access(context, address(1, 0xff), None);
                    assert_eq!(word, body[3], "waits for ever");
                }
                0x37 => {
                    assert_eq!(body[0] >> 8 & 0xf, 1);
                    for (at, word) in (address(1, 0xff)..).step_by(4).zip(&body[3..]) {
                        self.access(context, at, Some(*word));
                    }
                }
                0x3f => {
                    assert_eq!(context, 0, "a buffer in a buffer");
                    let context = body[2] >> 24 & 0xf;
                    let words = self.buffer(context, address(0, 0xff), body[2] & 0xf_ffff);
                    self.commands(n, context, &words);
                }
                0x47 if self.broken.get() != Broken::Fences => {
                    if self.broken.get() == Broken::Faulty {
                        self.set(0x53f, 7);
                        self.raise(147, 0);
                    }
                    self.access(context, address(1, 0xff), Some(body[3]));
                    match body[2] >> 29 {
                        1 => {}
                        2 => _ = self.access(context, address(1, 0xff) + 4, Some(body[4])),
                        what => panic!("a fence of kind {what}"),
                    }
                    if body[2] >> 24 & 3 == 2 && self.at(0x306a + n) & 1 << 26 != 0 {
                        self.raise(181, n);
                    }
                }
                _ => {}
            }
        }
    }

    fn buffer(&self, context: u32, address: u64, words: u32) -> Vec<u32> {
        (0..u64::from(words))
            .map(|n| self.access(context, address + n * 4, None))
            .collect()
    }

    fn run_dma(&self, n: usize) {
        let first = DMA[n];
        let control = self.at(first);
        if control & 1 == 0 || self.broken.get() == Broken::Stuck {
            return;
        }
        let base = u64::from(self.at(first + 1)) << 8;
        let words = 1 << (control >> 1 & 0x1f);
        let packets = self.fetch(3 + n, base, words, self.at(first + 3) / 4);
        self.dma(n, 0, &packets);
        let copy = u64::from(self.at(first + 8)) | u64::from(self.at(first + 7)) << 32;
        self.store(copy, self.run.get()[3 + n] * 4);
    }

    /// DMA engine `n`'s packets, by a context's addresses.
    fn dma(&self, n: usize, context: u32, packets: &[u32]) {
        let mut words = packets.iter().copied().enumerate();
        while let Some((at, header)) = words.next() {
            let mut next = || words.next().unwrap().1;
            let count = header & 0xf_ffff;
            let wide = |low: u32, high: u32| u64::from(low) | u64::from(high & 0xff) << 32;
            match header >> 28 {
                2 => {
                    let address = wide(next(), next());
                    for n in 0..u64::from(count) {
                        self.access(context, address + n * 4, Some(next()));
                    }
                }
                3 => {
                    assert_eq!(header >> 26 & 3, 1, "counted in bytes");
                    let (to, from) = (next(), next());
                    let (to, from) = (wide(to, next()), wide(from, next()));
                    let wrong = u32::from(self.broken.get() == Broken::Copies);
                    for at in (0..u64::from(count)).step_by(4) {
                        let word = self.access(context, from + at, None);
                        self.access(context, to + at, Some(word ^ wrong));
                    }
                }
                4 => {
                    assert_eq!(context, 0, "a buffer in a buffer");
                    assert_eq!(at % 8, 5, "the packet has to end on 8 words");
                    let context = header >> 20 & 0xf;
                    let (low, high) = (next(), next());
                    let words = self.buffer(context, wide(low, high), high >> 12);
                    self.dma(n, context, &words);
                }
                6 => {
                    let address = wide(next(), next());
                    let value = next();
                    if self.broken.get() != Broken::Fences {
                        self.access(context, address, Some(value));
                    }
                }
                7 if self.at(DMA[n] + 0xb) & 1 != 0 => self.raise([224, 244][n], 0),
                7 | 15 => {}
                9 => {
                    assert_eq!(context, 0, "a process writes a register");
                    let register = next();
                    assert_eq!(register >> 16, 0xf);
                    self.ring_write(register & 0xffff, next());
                }
                13 => {
                    let (low, value) = (next(), next());
                    let to = wide(low, next() >> 16);
                    for at in 0..u64::from(count) {
                        self.access(context, to + at * 4, Some(value));
                    }
                }
                14 if header >> 27 & 1 == 1 => {
                    let word = self.access(context, wide(next(), next()), None);
                    next();
                    assert_eq!(word, next(), "waits for ever");
                    next();
                }
                // Any other wait: whatever it is for is done.
                14 => (0..5).for_each(|_| _ = next()),
                op => panic!("DMA packet {op}"),
            }
        }
    }

    /// With the machine as a caller has it.
    fn with<T>(&self, area: Area, run: impl FnOnce(&Machine<'_>) -> T) -> T {
        run(&Machine {
            registers: self,
            memory: self,
            area,
            interrupts: &self.interrupts,
            bus_master: &|on| self.bus_master.set(on),
            delay_us: &|_| {},
            report: &|e| self.events.borrow_mut().push(e),
        })
    }

    fn start(&self, engines: &mut Engines, last: Option<Step>) -> Result<(), Refusal> {
        self.with(AREA, |m| engines.start(m, &files(), last, false))
    }

    fn all_off(&self) {
        assert!(!self.bus_master.get());
        assert_ne!(self.at(COMMANDS), 0, "the command processor runs");
        assert_eq!(self.at(TRANSLATION) & 1, 0);
        assert_eq!((self.at(RING) | self.at(RING + 6)) & 1, 0);
        for dma in DMA {
            assert_eq!(self.at(dma) & 1, 0);
        }
    }
}

impl Window for Card {
    fn read32(&self, offset: usize) -> u32 {
        self.at(u32::try_from(offset / 4).unwrap())
    }

    fn write32(&self, offset: usize, value: u32) {
        self.writes.set(self.writes.get() + 1);
        let register = u32::try_from(offset / 4).unwrap();
        self.set(register, value);
        self.touched.borrow_mut().insert(register);
        match register {
            0x1520 => self.unflushed.set(false),
            TRANSLATION | RUN_LIST if value & 1 != 0 => assert!(!self.unflushed.get()),
            COMMANDS => self.run_commands(),
            0x3403 => self.run_dma(0),
            0x3603 => self.run_dma(1),
            r if RINGS.iter().any(|(_, write)| *write == r) => {
                if value == 0 && self.at(r - 1) == 0 {
                    // Being set up.
                    return;
                }
                self.run_commands();
            }
            _ => {}
        }
    }
}

impl Memory for Card {
    fn write_video(&self, at: u64, words: &[u32]) {
        self.unflushed.set(true);
        let at = Self::video_word(at);
        if self.broken.get() != Broken::Window {
            self.video.borrow_mut()[at..at + words.len()].copy_from_slice(words);
        }
    }
    fn read_video(&self, at: u64) -> u32 {
        assert!(!self.unflushed.get());
        self.video.borrow()[Self::video_word(at)]
    }
    fn write_system(&self, at: u32, words: &[u32]) {
        let at = at as usize / 4;
        self.system.borrow_mut()[at..at + words.len()].copy_from_slice(words);
    }
    fn read_system(&self, at: u32) -> u32 {
        self.system.borrow()[at as usize / 4]
    }
}

fn files() -> Files {
    let image = || file([0, 0], &[], &[1, 0, 0, 0, 2, 0, 0, 0]);
    Files {
        memory: file([8, 0x40], &[0x9f, 0, 0, 0, 1, 0, 0, 0], &[0; 8]),
        run_list: image(),
        prefetch: image(),
        constant: image(),
        micro: image(),
    }
}

fn up(engines: &mut Engines) -> &mut Up {
    match engines {
        Engines::Up(up) => up,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_whole_run_has_every_ring_work_and_a_stop_turns_all_off() {
    let card = Card::new();
    let mut engines = Engines::default();
    assert_eq!(card.start(&mut engines, None), Ok(()));
    assert!(matches!(engines, Engines::Untouched));
    assert_eq!(card.writes.get(), 0, "checks alone");
    let map = Map {
        vram: VRAM,
        vram_bytes: 6 << 30,
        gart: GART,
    };
    assert_eq!(card.events.take(), [Event::Checked(map)]);

    assert_eq!(card.start(&mut engines, Some(Step::DmaRings)), Ok(()));
    assert_eq!(up(&mut engines).map(), map);
    let mut expected = std::vec![Event::Checked(map)];
    for step in Step::ALL {
        expected.push(Event::Before(step));
        expected.extend(
            match step {
                Step::GraphicsRing => &Queue::ALL[..1],
                Step::ComputeRings => &Queue::ALL[1..3],
                Step::DmaRings => &Queue::ALL[3..],
                _ => &[],
            }
            .iter()
            .map(|q| Event::Works(*q)),
        );
    }
    assert_eq!(card.events.take(), expected);
    let one_each = Counts {
        fences: [1; QUEUES],
        ..Counts::default()
    };
    assert_eq!(card.interrupts.counts(), one_each);

    // Far enough to go round every ring, the interrupts' included.
    for n in 2..=1200u32 {
        for queue in Queue::ALL {
            let fence = card.with(AREA, |m| up(&mut engines).submit(m, queue, |_| {}));
            assert_eq!(fence, Ok(n));
            assert_eq!(Up::finished(&card, queue), n);
            // Told of at once, wherever in its ring the interrupt is.
            assert_eq!(card.interrupts.counts().fences[queue.index()], n);
        }
    }
    let counts = card.interrupts.counts();
    assert_eq!(counts.fences, [1200; QUEUES]);
    assert_eq!((counts.others, counts.overflows), (0, 0));

    card.with(AREA, |m| engines.stop(m));
    assert!(matches!(engines, Engines::Down));
    card.all_off();
    assert_eq!(
        card.start(&mut engines, Some(Step::DmaRings)),
        Err(Refusal::AlreadyRun)
    );
}

#[test]
fn a_stop_after_any_step_turns_all_off() {
    for last in Step::ALL.into_iter().filter(|s| *s != Step::DmaRings) {
        let card = Card::new();
        let mut engines = Engines::default();
        assert_eq!(card.start(&mut engines, Some(last)), Ok(()));
        assert!(matches!(engines, Engines::Stopped(s) if s == last));
        card.all_off();
        assert_eq!(
            card.start(&mut engines, Some(last)),
            Err(Refusal::AlreadyRun)
        );
    }
}

/// The engines' clocks stop unit by unit and not as a whole, which the
/// golden settings turn on and the reference turns off again.
#[test]
fn the_clock_gating_ends_as_the_references_does_and_is_set_once() {
    const COARSE: u32 = 0x3101;
    let card = Card::new();
    card.set(0x342f, 0x180);
    let mut engines = Engines::default();
    assert_eq!(card.start(&mut engines, Some(Step::DmaRings)), Ok(()));
    assert_eq!(card.at(COARSE), 0x0020_003f);
    assert_eq!(card.at(0x3100), 0xffff_fffc);

    card.touched.borrow_mut().clear();
    assert!(card.with(AREA, |m| up(&mut engines).gate_clocks(m)));
    assert_eq!(card.at(COARSE), 0x0020_003c);
    assert_eq!(card.at(0x3100), 0xffff_ffc0);
    assert_eq!(card.at(0x342f), 0x80);
    assert_eq!((card.at(0x3430), card.at(0x3630)), (0x100, 0x100));
    // The run list controller runs again, and is told of idleness.
    assert_eq!(card.at(RUN_LIST), 1);
    assert_eq!(card.at(0x306a) & 0x18_0000, 0x18_0000);
    // What the golden settings had right already is not written.
    let written: Vec<u32> = card.touched.borrow().iter().copied().collect();
    assert_eq!(
        written,
        [
            0x306a, RUN_LIST, 0x3100, COARSE, 0x3115, 0x3116, 0x3117, 0x342f, 0x3430, 0x3630
        ]
    );

    // Once is enough, and the engines still work.
    card.touched.borrow_mut().clear();
    assert!(!card.with(AREA, |m| up(&mut engines).gate_clocks(m)));
    assert!(card.touched.borrow().is_empty());
    assert!(card.with(AREA, |m| engines.try_out(m, Trial::Process)));
    assert!(matches!(engines, Engines::Up(_)));
}

/// After a fault, what it reads would hang the machine.
#[test]
fn after_a_fault_the_clock_gating_is_left_alone() {
    let card = Card::new();
    let mut engines = Engines::default();
    assert_eq!(card.start(&mut engines, Some(Step::DmaRings)), Ok(()));
    assert!(card.with(AREA, |m| engines.try_out(m, Trial::Fault)));
    card.touched.borrow_mut().clear();
    assert!(!card.with(AREA, |m| up(&mut engines).gate_clocks(m)));
    assert!(card.touched.borrow().is_empty());
}

/// The picture's controller is not written, whether the engines come up, are
/// stopped or fail: only the golden settings reach the display's block, as
/// the reference's do under a picture.
#[test]
fn a_picture_is_left_as_it_is() {
    let golden: BTreeSet<u32> = super::golden::tahiti()
        .map(|entry| u32::try_from(entry.offset() / 4).unwrap())
        .collect();
    for broken in [Broken::Nothing, Broken::Stuck] {
        let card = Card::new();
        card.set(0x1b9c + 0x2f00, 0x1021_3001);
        card.broken.set(broken);
        let mut engines = Engines::default();
        let last = Some(Step::DmaRings);
        let started = card.with(AREA, |m| engines.start(m, &files(), last, true));
        assert_eq!(started, Ok(()));
        assert_eq!(matches!(engines, Engines::Up(_)), broken == Broken::Nothing);
        card.with(AREA, |m| engines.stop(m));
        card.all_off();
        // The display's block: clocks, links, and the six controllers.
        let display: Vec<u32> = card
            .touched
            .borrow()
            .iter()
            .copied()
            .filter(|r| (0x1600..0x2000).contains(r) || (0x4000..0x5000).contains(r))
            .collect();
        assert_eq!(display, [0x16ec, 0x16f0, 0x17bc, 0x1c0c]);
        assert!(display.iter().all(|r| golden.contains(r)));
    }
}

/// After a failure each part is named before it is read, all before
/// anything is turned off, and then before it is turned off.
fn told_then_off(events: &[Event]) {
    let off = [
        Part::Dma,
        Part::CommandProcessor,
        Part::Interrupts,
        Part::Translation,
        Part::BusMastering,
    ];
    let (read, turned) = events.split_at(events.len() - off.len() - 1);
    assert_eq!(turned[..off.len()], off.map(Event::TurningOff));
    assert_eq!(turned[off.len()], Event::Off);
    assert_eq!(read[0], Event::Reading(Block::Memory));
    let mut blocks = Vec::new();
    for event in read {
        match event {
            Event::Reading(block) => blocks.push(*block),
            // `RLC_STAT` once reset the machine.
            Event::Status(register, _) => assert_ne!(*register, 0x30d3),
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(
        blocks,
        [
            Block::Memory,
            Block::Interrupts,
            Block::Dma,
            Block::Graphics
        ]
    );
}

#[test]
fn a_step_that_fails_turns_all_off() {
    let graphics = Queue::ALL[0];
    for (broken, step, error) in [
        (
            Broken::Window,
            Step::Translation,
            StepError::VideoMemory(u32::MAX),
        ),
        (Broken::Stuck, Step::GraphicsRing, StepError::Test(graphics)),
        (
            Broken::Fences,
            Step::GraphicsRing,
            StepError::Fence(graphics),
        ),
        (
            Broken::Interrupts,
            Step::GraphicsRing,
            StepError::Interrupt(graphics),
        ),
    ] {
        let card = Card::new();
        card.broken.set(broken);
        let mut engines = Engines::default();
        assert_eq!(card.start(&mut engines, Some(Step::DmaRings)), Ok(()));
        match engines {
            Engines::Failed(s, e) => assert_eq!((s, e), (step, error), "{broken:?}"),
            other => panic!("{broken:?}: {other:?}"),
        }
        let events = card.events.take();
        let failing = events
            .iter()
            .position(|e| matches!(e, Event::Failing(_)))
            .unwrap();
        assert_eq!(events[failing - 1], Event::Before(step));
        assert_eq!(events[failing], Event::Failing(error));
        told_then_off(&events[failing + 1..]);
        card.all_off();
    }
}

#[test]
fn a_refused_gpu_is_not_written() {
    type Break = Box<dyn Fn(&Card)>;
    let set = |r: u32, v: u32| -> Break { Box::new(move |c: &Card| c.set(r, v)) };
    for (change, refusal) in [
        (set(0x150a, u32::MAX), Refusal::Silent),
        (set(0x150a, 0), Refusal::NotPosted),
        (set(0xa80, 0xb000_0000), Refusal::NotGddr5),
        (set(0xa32, 1), Refusal::NotCold),
        (set(RUN_LIST, 1), Refusal::NotCold),
        (set(RING, 1), Refusal::NotCold),
        (set(0xf86, 1), Refusal::NotCold),
        (set(0x9d8, 0x2a2), Refusal::MemoryShape(0x2a2)),
        (set(0x1b9c + 0x2f00, 1), Refusal::DisplaysOn(1 << 5)),
        (set(0x809, 0xffff), Refusal::Map),
    ] {
        let card = Card::new();
        change(&card);
        let mut engines = Engines::default();
        assert_eq!(card.start(&mut engines, Some(Step::DmaRings)), Err(refusal));
        assert!(matches!(engines, Engines::Untouched));
        assert_eq!(card.writes.get(), 0, "{refusal:?}");
    }
    let card = Card::new();
    let last = Some(Step::DmaRings);
    for area in [
        // Not all in the processor's window, not of pages, too high.
        Area {
            video: AREA.window - 0x1000,
            ..AREA
        },
        Area {
            video: AREA.video + 256,
            ..AREA
        },
        Area {
            video: u64::MAX,
            ..AREA
        },
        Area {
            system: AREA.system + 256,
            ..AREA
        },
        Area {
            system: (1 << 40) - 0x1000,
            ..AREA
        },
    ] {
        let refused = card.with(area, |m| Engines::default().start(m, &files(), last, false));
        assert_eq!(refused, Err(Refusal::Area), "{area:x?}");
    }
    for (n, name) in [
        "tahiti_mc.bin",
        "tahiti_rlc.bin",
        "tahiti_pfp.bin",
        "tahiti_ce.bin",
        "tahiti_me.bin",
    ]
    .into_iter()
    .enumerate()
    {
        let mut files = files();
        let Files {
            memory,
            run_list,
            prefetch,
            constant,
            micro,
        } = &mut files;
        [memory, run_list, prefetch, constant, micro][n].pop();
        let refused = card.with(AREA, |m| Engines::default().start(m, &files, last, false));
        assert!(
            matches!(refused, Err(Refusal::Firmware(f)) if f.ends_with(name)),
            "{refused:?}"
        );
    }
    assert_eq!(card.writes.get(), 0);
}

#[test]
fn a_stuck_ring_fills_and_is_not_overrun() {
    let card = Card::new();
    let mut engines = Engines::default();
    card.start(&mut engines, Some(Step::DmaRings)).unwrap();
    card.broken.set(Broken::Stuck);
    for queue in Queue::ALL {
        let mut last = Ok(0);
        let mut given = 0;
        while given < 10_000 {
            last = card.with(AREA, |m| up(&mut engines).submit(m, queue, |_| {}));
            if last.is_err() {
                break;
            }
            given += 1;
        }
        assert_eq!(last, Err(StepError::Full(queue)));
        assert!(given > 20, "{queue:?} took {given}");
        assert_eq!(Up::finished(&card, queue), 1);
    }
    // What was given is all there, and runs once the rings do.
    card.broken.set(Broken::Nothing);
    for queue in Queue::ALL {
        let index = queue.index();
        match index {
            0..3 => card.run_commands(),
            _ => card.run_dma(index - 3),
        }
        let next = card.with(AREA, |m| up(&mut engines).submit(m, queue, |_| {}));
        assert_eq!(Ok(Up::finished(&card, queue)), next);
    }
}

#[test]
fn interrupts_are_counted_by_what_they_are_and_a_fault_is_told() {
    let card = Card::new();
    let mut engines = Engines::default();
    card.start(&mut engines, Some(Step::DmaRings)).unwrap();
    card.set(0x53f, 0x1234);
    card.set(0x537, 3 << 25 | 1 << 24 | 0x45 << 12 | 8);
    card.raise(146, 0);
    card.raise(184, 0);
    card.raise(185, 0);
    card.raise(233, 0);
    let counts = card.interrupts.counts();
    assert_eq!((counts.faults, counts.refused, counts.others), (1, 2, 1));
    let faults = card.faults.take();
    assert_eq!(
        faults,
        [Fault {
            page: 0x1234,
            context: 3,
            write: true,
            protections: 8,
            client: 0x45,
        }]
    );
    // Nothing new.
    assert!(!card.handle());
    // An overflow, told of once though its mark stays in memory.
    let copy = u64::from(card.at(RING + 5)) | u64::from(card.at(RING + 4)) << 32;
    card.store(copy, card.load(copy) | 1);
    assert!(card.handle());
    assert!(!card.handle());
    assert_eq!(card.interrupts.counts().overflows, 1);
}

fn started() -> (Card, Engines) {
    let card = Card::new();
    let mut engines = Engines::default();
    card.start(&mut engines, Some(Step::DmaRings)).unwrap();
    up(&mut engines);
    card.events.take();
    (card, engines)
}

#[test]
fn a_process_has_every_ring_do_its_work_and_a_fault_does_no_harm() {
    let (card, mut engines) = started();
    for _ in 0..3 {
        assert!(card.with(AREA, |m| engines.try_out(m, Trial::Process)));
    }
    assert_eq!(card.interrupts.counts().faults, 0);
    assert_eq!(card.interrupts.last_fault(), None);
    assert!(card.with(AREA, |m| engines.try_out(m, Trial::Fault)));
    assert_eq!(card.interrupts.counts().faults, 1);
    let fault = card.faults.take()[0];
    assert_eq!((fault.page, fault.context), (0x51_2345, 1));
    assert!(fault.write);
    let process = [Event::Trying(Trial::Process), Event::Passed(Trial::Process)];
    let mut expected = process.repeat(3);
    expected.extend([
        Event::Trying(Trial::Fault),
        Event::Faulted(Some((0x51_2345, 1))),
        Event::Passed(Trial::Fault),
    ]);
    assert_eq!(card.events.take(), expected);
    up(&mut engines);
}

#[test]
fn a_trial_that_fails_turns_all_off() {
    let dma = Queue::ALL[3];
    let graphics = Queue::ALL[0];
    for (broken, trial, wanted) in [
        (Broken::Stuck, Trial::Process, StepError::Fence(graphics)),
        (Broken::Quiet, Trial::Fault, StepError::Fault(None)),
        (
            Broken::Faulty,
            Trial::Process,
            StepError::Fault(Some((7, 0))),
        ),
        // Two copies, of a wrong bit each, are right again at the target:
        // video memory tells.
        (Broken::Copies, Trial::Process, StepError::Data(dma, 0, 0)),
        // Its commands are not where they were: the ring hangs.
        (Broken::Stale, Trial::Process, StepError::Fence(graphics)),
    ] {
        let (card, mut engines) = started();
        card.broken.set(broken);
        assert!(card.with(AREA, |m| engines.try_out(m, trial)));
        match engines {
            Engines::Broken(t, e) => {
                let same = match (e, wanted) {
                    (StepError::Data(q, ..), StepError::Data(w, ..)) => q == w,
                    _ => e == wanted,
                };
                assert!(t == trial && same, "{broken:?}: {e:?}");
            }
            ref other => panic!("{broken:?}: {other:?}"),
        }
        card.all_off();
        // Nothing to try any more.
        assert!(!card.with(AREA, |m| engines.try_out(m, trial)));
    }
}

/// A program's tables in video memory, from an offset up.
struct Tabled<'a> {
    card: &'a Card,
    next: u64,
}

impl Tables for Tabled<'_> {
    fn allocate(&mut self, bytes: u64) -> Option<u64> {
        let at = self.next;
        self.next += bytes;
        let zeroes = std::vec![0; usize::try_from(bytes / 4).unwrap()];
        self.card.write_video(at, &zeroes);
        Some(VRAM + at)
    }
    fn write(&mut self, table: u64, index: u32, entry: u64) {
        let words = [entry & 0xffff_ffff, entry >> 32].map(|w| u32::try_from(w).unwrap());
        self.card
            .write_video(table - VRAM + u64::from(index) * 8, &words);
    }
    fn free(&mut self, _: u64, _: u64) {}
}

/// The GPU is reset and started anew in the same shared memory: the numbers
/// programs have of their jobs keep their meaning.
#[test]
fn engines_started_again_number_their_jobs_from_where_they_were() {
    let (mut card, mut engines) = started();
    for n in 2..=40 {
        for queue in Queue::ALL.into_iter().take(1 + n % 5) {
            let done = card.with(AREA, |m| up(&mut engines).submit(m, queue, |_| {}));
            done.unwrap();
        }
    }
    let before = up(&mut engines).clone();
    let last = Queue::ALL.map(|q| before.last(q));
    assert!(last[0] > last[4]);

    let Card {
        interrupts,
        system: old,
        ..
    } = core::mem::replace(&mut card, Card::new());
    assert_ne!(interrupts.counts(), Counts::default());
    interrupts.clear();
    assert_eq!(interrupts.counts(), Counts::default());
    // The driver clears the memory it keeps, too.
    old.borrow_mut().fill(0);
    card.interrupts = interrupts;
    card.system = old;
    let mut engines = Engines::default();
    card.start(&mut engines, Some(Step::DmaRings)).unwrap();
    let up = up(&mut engines);
    card.with(AREA, |m| up.follow(m, &before));
    assert_eq!(Queue::ALL.map(|q| up.last(q)), last);
    assert_eq!(Queue::ALL.map(|q| Up::finished(&card, q)), last);
    for (queue, last) in Queue::ALL.into_iter().zip(last) {
        let number = card.with(AREA, |m| up.submit(m, queue, |_| {}));
        assert_eq!(number, Ok(last + 1));
        assert_eq!(Up::finished(&card, queue), last + 1);
    }
    assert_eq!(card.interrupts.counts().fences, [2; QUEUES]);
}

/// Two programs, whose addresses are the same and whose memory is not, on
/// every ring in turn.
#[test]
fn programs_jobs_reach_their_own_memory_and_tell_them() {
    const HERE: u64 = 0x1_0000;
    /// Pages of the shared memory past what the driver uses.
    const FIRST: u32 = SYSTEM_BYTES;
    let (card, mut engines) = started();
    card.system
        .borrow_mut()
        .resize(SYSTEM_BYTES as usize / 4 + 6 * 1024, 0);
    card.video
        .borrow_mut()
        .resize(usize::try_from(VIDEO_BYTES / 4).unwrap() + (2 << 20) / 4, 0);
    let page = |client: u32, n: u32| FIRST + (client * 3 + n) * 0x1000;
    let bus = |at: u32| AREA.system + u64::from(at);
    let programs = [0u32, 1].map(|client| {
        let mut space = Space::new(Tabled {
            card: &card,
            next: AREA.video + VIDEO_BYTES + (u64::from(client) << 20),
        })
        .unwrap();
        // Its commands, and what they write, the wrong way round in memory.
        space
            .map_pages(HERE, 2 * PAGE, Access::READ_WRITE, |n| {
                Place::System(bus(page(client, 1 - n)))
            })
            .unwrap();
        space
    });
    // The page a program is told in, by the driver's own addresses.
    let tells = [0u32, 1].map(|client| {
        let up = up(&mut engines);
        let at = card.with(AREA, |m| {
            up.place(m, client * 7, Some(bus(page(client, 2))))
        });
        at.unwrap()
    });
    for (round, queue) in (0u32..).zip(Queue::ALL.into_iter().cycle().take(15)) {
        for client in [0u32, 1] {
            let value = round << 8 | client | 0x55_0000;
            let mut commands = Vec::new();
            match queue {
                Queue::Command(_) => {
                    command::write_memory(&mut commands, HERE + PAGE + 0x40, &[value]);
                    command::pad(&mut commands, 8);
                }
                Queue::Dma(_) => {
                    dma::write(&mut commands, HERE + PAGE + 0x40, &[value]);
                    dma::pad(&mut commands, dma::BUFFER_ALIGN);
                }
            }
            card.write_system(page(client, 1), &commands);
            let commands = [Commands {
                address: HERE,
                bytes: u32::try_from(commands.len() * 4).unwrap(),
                constant: false,
            }];
            commands[0].check(queue).unwrap();
            let up = up(&mut engines);
            let job = Job {
                context: 3 + client,
                // Known to the GPU after the first time on any ring.
                directory: (round == 0).then_some(programs[client as usize].directory()),
                switched: true,
                read_again: false,
                last: (up.fence_address(queue), up.last(queue)),
                tell: Some((tells[client as usize] + 8, u64::from(value) << 32 | 9)),
            };
            let number = card
                .with(AREA, |m| {
                    super::memory_hub::flush_host_writes(&card);
                    up.submit(m, queue, |out| frame::write(out, queue, &job, &commands))
                })
                .unwrap();
            assert_eq!(Up::finished(&card, queue), number);
            assert_eq!(up.last(queue), number);
            assert_eq!(card.read_system(page(client, 0) + 0x40), value);
            assert_eq!(card.read_system(page(client, 2) + 8), 9);
            assert_eq!(card.read_system(page(client, 2) + 12), value);
            // The other's is as it was.
            let other = card.read_system(page(1 - client, 0) + 0x40);
            assert_ne!(other, value);
        }
    }
    // Every job was told of through the driver's own pages, which the
    // programs' are not in the place of.
    let counts = card.interrupts.counts();
    assert_eq!((counts.fences, counts.faults), ([7; QUEUES], 0));
    // No slot past the last, and no page the GPU cannot reach.
    let up = up(&mut engines);
    let place = |slot, bus| card.with(AREA, |m| up.place(m, slot, bus));
    assert_eq!(place(SLOTS, None), None);
    assert_eq!(place(1, Some(0x1001)), None);
    assert_eq!(place(1, Some(1 << 40)), None);
    assert!(place(SLOTS - 1, None).is_some());
    let run = |first, pages: &[Option<u64>]| card.with(AREA, |m| up.place_run(m, first, pages));
    let pages = [Some(0x5000), None, Some(0x9000)];
    assert_eq!(run(4, &pages), place(4, Some(0x5000)));
    assert_eq!(run(SLOTS - 2, &pages), None);
    assert_eq!(run(4, &[Some(0x5000), Some(0x9001)]), None);
    assert_eq!(run(4, &[]), None);
    assert!(run(SLOTS - 3, &pages).is_some());
}
