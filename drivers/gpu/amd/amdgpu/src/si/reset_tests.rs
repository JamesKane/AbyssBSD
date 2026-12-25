// SPDX-License-Identifier: MIT
// Copyright (c) 2026 The AbyssBSD Project
//! The reset's order against a chip that goes and comes back, and the two
//! D700s' own initialisation tables, when they are here (`rom_tests`).

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::vec;
use std::vec::Vec;

use super::super::rom_tests::rom;
use super::*;

const SIZE: u32 = 0x150a;
/// The controller's registers' index and data registers.
const CONTROLLER_INDEX: u32 = 0x80;
const CONTROLLER: u32 = 0x81;

/// What was done to the chip, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Did {
    Wrote(u32, u32),
    Master(bool),
    Request,
    Restore,
}

/// A chip: its registers read as they were written.
#[derive(Default)]
struct Chip {
    held: RefCell<BTreeMap<u32, u32>>,
    did: RefCell<Vec<Did>>,
    /// The reset was asked for, and reads are not answered for so many more.
    away: Cell<Option<u32>>,
    /// How many it takes, and what the configuration space holds after.
    takes: u32,
    space: Cell<Option<Space>>,
    /// Whether putting it back helps.
    lost: bool,
    /// What the engine clock's status reads.
    waited_us: Cell<u64>,
    /// Bits a register reads whatever was written: hardware's answers.
    answers: BTreeMap<u32, u32>,
    /// And those it clears itself.
    clears: BTreeMap<u32, u32>,
}

impl Chip {
    fn posted() -> Self {
        let chip = Self::default();
        // The controller's register reads as held in reset, its clock off.
        chip.held
            .borrow_mut()
            .extend([(SIZE, 6144), (CONTROLLER, 1)]);
        chip
    }
    fn get(&self, r: u32) -> u32 {
        let held = self.held.borrow().get(&r).copied().unwrap_or(0);
        held & !self.clears.get(&r).unwrap_or(&0) | self.answers.get(&r).unwrap_or(&0)
    }
}

impl Window for Chip {
    fn read32(&self, offset: usize) -> u32 {
        match self.away.get() {
            Some(0) | None => {
                // A read that nothing answers.
                assert!(matches!(self.space.get(), None | Some(Space::Kept)));
                self.get(u32::try_from(offset / 4).unwrap())
            }
            Some(n) => {
                self.away.set(Some(n - 1));
                u32::MAX
            }
        }
    }
    fn write32(&self, offset: usize, value: u32) {
        let r = u32::try_from(offset / 4).unwrap();
        self.did.borrow_mut().push(Did::Wrote(r, value));
        self.held.borrow_mut().insert(r, value);
    }
}

impl atom::Io for Chip {
    fn read(&self, index: u32) -> u32 {
        self.read32(index as usize * 4)
    }
    fn write(&self, index: u32, value: u32) {
        self.write32(index as usize * 4, value);
    }
    fn delay_us(&self, us: u64) {
        self.waited_us.set(self.waited_us.get() + us);
    }
}

struct Config<'a>(&'a Chip);

impl Function for Config<'_> {
    fn master(&self, on: bool) {
        self.0.did.borrow_mut().push(Did::Master(on));
    }
    fn request(&self) {
        self.0.did.borrow_mut().push(Did::Request);
        self.0.held.borrow_mut().clear();
        self.0.away.set(Some(self.0.takes));
    }
    fn restore(&self) {
        self.0.did.borrow_mut().push(Did::Restore);
        if !self.0.lost {
            self.0.space.set(Some(Space::Kept));
        }
    }
    fn space(&self) -> Space {
        self.0.space.get().unwrap_or(Space::Kept)
    }
}

/// An image whose initialisation writes the memory's size, or `other`.
fn image(clocks: (u32, u32), writes: u32) -> Image {
    let mut b = vec![0u8; 0x300];
    let put = |b: &mut Vec<u8>, at: usize, v: &[u8]| b[at..at + v.len()].copy_from_slice(v);
    put(&mut b, 0, &[0x55, 0xaa]);
    put(&mut b, 0x48, &[0x60, 0]);
    put(&mut b, 0x64, b"ATOM");
    put(&mut b, 0x7e, &[0x00, 0x01, 0x40, 0x01]);
    // The command tables: one, at 0x180. The data tables: five, the fifth at
    // 0x200.
    put(&mut b, 0x100, &[6, 0, 1, 1, 0x80, 0x01]);
    put(&mut b, 0x140, &[14, 0, 1, 1]);
    put(&mut b, 0x140 + 4 + 8, &[0x00, 0x02]);
    // Move an immediate to a register, and end.
    put(&mut b, 0x180, &[16, 0, 1, 1, 0, 0, 0x01, 0x05]);
    put(&mut b, 0x188, &u16::try_from(writes).unwrap().to_le_bytes());
    put(&mut b, 0x18a, &6144u32.to_le_bytes());
    put(&mut b, 0x18e, &[0x5b]);
    put(&mut b, 0x208, &clocks.0.to_le_bytes());
    put(&mut b, 0x20c, &clocks.1.to_le_bytes());
    Image::parse(b).unwrap()
}

const CLOCKS: (u32, u32) = (45_000, 15_000);

fn run(chip: &Chip, image: &Image) -> (Result<u32, Error>, Vec<Event>) {
    let events = RefCell::new(Vec::new());
    let config = Config(chip);
    let result = reset(chip, image, chip, &config, &|e| events.borrow_mut().push(e));
    (result, events.into_inner())
}

#[test]
fn a_reset_is_made_in_the_references_order() {
    let mut chip = Chip::posted();
    chip.takes = 30;
    chip.answers.insert(reg::ENGINE_CLOCK_STATUS, 2);
    chip.held.borrow_mut().extend([
        (reg::ENGINE_CLOCK, 0x100),
        (reg::ENGINE_CLOCK_2, 0x400_0001),
        (reg::MEMORY_CLOCK_MODE, 0x801),
        (reg::SCRATCH_3, 7),
    ]);
    let (result, events) = run(&chip, &image(CLOCKS, SIZE));
    assert_eq!(result, Ok(6144));
    assert_eq!(
        events,
        [
            Event::ClockOff,
            Event::Resetting,
            Event::Answers(0),
            Event::Initialising
        ]
    );
    assert_eq!(
        *chip.did.borrow(),
        [
            // Whether the controller runs: its two registers.
            Did::Wrote(CONTROLLER_INDEX, 0x8000_0000),
            Did::Wrote(CONTROLLER_INDEX, 0x8000_0004),
            Did::Master(false),
            Did::Wrote(reg::SCRATCH_3, 7 | HUNG),
            Did::Wrote(reg::ENGINE_CLOCK, 0x108),
            Did::Wrote(reg::ENGINE_CLOCK_2, 0x480_0001),
            Did::Wrote(reg::ENGINE_CLOCK_2, 1),
            Did::Wrote(reg::MEMORY_CLOCK_MODE, 1),
            Did::Wrote(reg::ENGINE_CLOCK_MODE, 1),
            Did::Wrote(reg::ENGINE_CLOCK, 0x109),
            Did::Wrote(reg::ENGINE_CLOCK, 0x10b),
            Did::Wrote(reg::ENGINE_CLOCK_MODE, 0),
            Did::Request,
            Did::Wrote(reg::SCRATCH_3, 0),
            Did::Wrote(SIZE, 6144),
        ]
    );
}

/// The reset does not reach it, so it is held before anything else.
#[test]
fn a_controller_that_still_runs_is_held_first() {
    let chip = Chip::posted();
    chip.held.borrow_mut().insert(CONTROLLER, 0);
    let (result, events) = run(&chip, &image(CLOCKS, SIZE));
    assert_eq!(result, Ok(6144));
    assert_eq!(events[..2], [Event::ControllerHeld, Event::ClockOff]);
    let did = chip.did.borrow();
    let held = did.iter().position(|d| *d == Did::Wrote(CONTROLLER, 1));
    let master = did.iter().position(|d| *d == Did::Master(false));
    assert!(held.unwrap() < master.unwrap());
}

#[test]
fn what_cannot_be_undone_is_not_begun() {
    for (clocks, silent, why) in [
        ((0, 15_000), false, Error::NoTable),
        ((45_000, 0), false, Error::NoTable),
        (CLOCKS, true, Error::Silent),
    ] {
        let chip = Chip::posted();
        if silent {
            chip.held.borrow_mut().insert(SIZE, u32::MAX);
        }
        let (result, events) = run(&chip, &image(clocks, SIZE));
        assert_eq!(result, Err(why));
        assert!(events.is_empty() && chip.did.borrow().is_empty());
    }
}

#[test]
fn a_chip_that_forgets_its_configuration_gets_it_back() {
    let chip = Chip::posted();
    let events = RefCell::new(Vec::new());
    let config = Lost(Config(&chip), Space::Cleared);
    let result = reset(&chip, &image(CLOCKS, SIZE), &chip, &config, &|e| {
        events.borrow_mut().push(e);
    });
    assert_eq!(result, Ok(6144));
    assert!(events.borrow().contains(&Event::Restoring));
}

/// The model panics at a register read that nothing answers.
#[test]
fn a_chip_that_does_not_come_back_is_left_alone() {
    for (space, last) in [(Space::Away, Did::Request), (Space::Cleared, Did::Restore)] {
        let mut chip = Chip::posted();
        chip.lost = true;
        // The model's own, until the reset is asked for.
        let config = Lost(Config(&chip), space);
        let image = image(CLOCKS, SIZE);
        assert_eq!(
            reset(&chip, &image, &chip, &config, &|_| {}),
            Err(Error::Gone)
        );
        assert_eq!(chip.did.borrow().last(), Some(&last));
        assert!(chip.waited_us.get() < 1_000_000);
    }
}

/// A configuration space that is `1` from the reset on.
struct Lost<'a>(Config<'a>, Space);

impl Function for Lost<'_> {
    fn master(&self, on: bool) {
        self.0.master(on);
    }
    fn request(&self) {
        self.0.request();
        self.0.0.space.set(Some(self.1));
    }
    fn restore(&self) {
        self.0.restore();
    }
    fn space(&self) -> Space {
        self.0.space()
    }
}

#[test]
fn a_table_that_leaves_no_memory_is_a_failure() {
    let chip = Chip::posted();
    let (result, _) = run(&chip, &image(CLOCKS, 0x100));
    assert_eq!(result, Err(Error::NotPosted));
}

/// A D700 as its firmware leaves it, which noted memory module 2, and what
/// the hardware answers its table: the two clock generators' changes, the
/// memory's straps, and two requests taken.
fn d700() -> Chip {
    let mut chip = Chip::posted();
    chip.held.borrow_mut().insert(BIOS_SCRATCH_4, 2 << 16);
    chip.answers = [
        (reg::ENGINE_CLOCK_STATUS, 2),
        (reg::MEMORY_CLOCK_MODE, 1 << 16),
        (0xa80, 0x6600),
    ]
    .into();
    chip.clears = [(0x1ca, 1), (0x1cd, 1)].into();
    chip
}

/// Each D700's own table, on registers that hold what is written: it ends,
/// with the memory the card has, after waiting only for these.
#[test]
fn the_real_roms_tables_run_to_their_end() {
    for name in ["vbios-gpu0.rom", "vbios-gpu1.rom"] {
        let Some(image) = rom(name) else {
            return;
        };
        let chip = d700();
        let (result, _) = run(&chip, &image);
        assert_eq!(result, Ok(6144), "{name}");
        assert!(super::super::is_gddr5(chip.get(0xa80)), "{name}");
        assert!(chip.waited_us.get() < 10_000, "{name}");
        // The PCI Express block's two ports and the memory's, by their index
        // and data registers.
        let wrote = |r| {
            let did = chip.did.borrow();
            did.iter()
                .filter(|d| matches!(d, Did::Wrote(at, _) if *at == r))
                .count()
        };
        for (index, data) in [(0xc, 0xd), (0xe, 0xf), (0xa91, 0xa92)] {
            assert!(wrote(index) > 0 && wrote(data) > 0, "{name} {index:x}");
        }
        // What the engines' start reads of it, as the machine had it.
        let map = super::super::memory_hub::Map::read(&chip).unwrap();
        assert_eq!(
            (map.vram, chip.get(0x9d8)),
            (0xf4_0000_0000, 0x262),
            "{name}"
        );
    }
}

/// The memory's timings are those the firmware left, as read on the machine
/// (`capture_tests`), which they are not with the image as it is.
#[test]
fn the_memory_gets_the_timings_it_had() {
    // The arbiter's two, the memory's five, and the module's note.
    const TIMINGS: [(u32, u32); 8] = [
        (0x9dd, 0x0f0d_0608),
        (0x9de, 0x1116_1515),
        (0xa28, 0x1333_9ca5),
        (0xa29, 0x0c0a_5540),
        (0xa2a, 0x02f3_1314),
        (0xa2b, 0x0083_2400),
        (0xa2c, 0x001c_aa22),
        (BIOS_SCRATCH_4, 2 << 16),
    ];
    for name in ["vbios-gpu0.rom", "vbios-gpu1.rom"] {
        let Some(image) = rom(name) else {
            return;
        };
        let after = |chip: &Chip| TIMINGS.map(|(r, _)| (r, chip.get(r)));
        let chip = d700();
        assert_eq!(run(&chip, &image).0, Ok(6144), "{name}");
        assert_eq!(after(&chip), TIMINGS, "{name}");

        let chip = d700();
        chip.held.borrow_mut().remove(&BIOS_SCRATCH_4);
        assert_eq!(run(&chip, &image).0, Ok(6144), "{name}");
        assert!(
            after(&chip).iter().zip(&TIMINGS).all(|(a, b)| a != b),
            "{name}"
        );
    }
}
