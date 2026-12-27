// SPDX-License-Identifier: BSD-2-Clause
//! The bring-up against a model of the hardware that hangs, as the machine does, when a register
//! is touched without its power or its clock.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::vec;
use std::vec::Vec;

use qcom_spf::gpr::Error;
use qcom_spf::resource::{self, Clock, Resource};

use crate::blocks::{Block, Io, Powered, SUPPLIES, Trouble, Unpowered};
use crate::soundwire::{Link, PLAYBACK, RECORDING};

const RX_ID: [u8; 6] = [0x24, 0x02, 0x17, 0x01, 0x0d, 0x00];
const TX_ID: [u8; 6] = [0x23, 0x02, 0x17, 0x01, 0x0d, 0x00];

#[derive(Debug, Default)]
struct Wire {
    /// The reset bit was set, and cleared after.
    pulsed: bool,
    answers: VecDeque<u32>,
    /// Answers that come only once the next command was sent.
    late: VecDeque<u32>,
}

#[derive(Debug, Default)]
struct Model {
    supplies: RefCell<Vec<Resource>>,
    regs: RefCell<BTreeMap<(Block, usize), u32>>,
    wires: RefCell<BTreeMap<Block, Wire>>,
    writes: RefCell<Vec<(Block, usize, u32)>>,
    waited: Cell<u64>,
    /// Reads whose answers come late.
    slow: Cell<u32>,
    /// The device does not answer at all.
    mute: Cell<bool>,
    no_chip: Cell<bool>,
    /// The DSP goes down after this many accesses.
    dies_after: Cell<Option<u32>>,
}

impl Model {
    fn reg(&self, b: Block, at: usize) -> u32 {
        self.regs.borrow().get(&(b, at)).copied().unwrap_or(0)
    }

    fn powered(&self, b: Block) {
        let on = self.supplies.borrow();
        assert_eq!(*on, SUPPLIES, "{b:?} was touched without its power");
        if let Some(left) = self.dies_after.get() {
            assert!(left > 0, "touched after the DSP went down");
            self.dies_after.set(Some(left - 1));
        }
        // A controller also needs its block's clock.
        let clock = match b {
            Block::PlaybackLink => self.reg(Block::Playback, 0x108),
            Block::RecordingLink => self.reg(Block::Recording, 0x08) & self.reg(Block::Voice, 0x08),
            _ => 1,
        };
        assert_eq!(clock & 3, 1, "{b:?} was touched without its clock");
    }

    /// Whether frames run and the chip can hear them.
    fn runs(&self, b: Block) -> bool {
        let first = if b == Block::PlaybackLink { 3 } else { 0 };
        let pins = (0..3).map(|p| self.reg(Block::Pins, 0x1000 * (first + p)) & 0x1ff);
        self.wires.borrow().get(&b).is_some_and(|w| w.pulsed)
            && pins.eq([4, 6, 6])
            && self.reg(b, 0x4) == 3
            && self.reg(b, 0x1044) == 2
            && self.reg(b, 0x101c) == 0x0f
    }
}

impl Io for &Model {
    fn read(&self, b: Block, at: usize) -> u32 {
        self.powered(b);
        if !matches!(b, Block::PlaybackLink | Block::RecordingLink) {
            return self.reg(b, at);
        }
        let id = if b == Block::PlaybackLink {
            RX_ID
        } else {
            TX_ID
        };
        match at {
            0x0 => 0x0106_0000,
            0x14 => u32::from(self.runs(b)),
            0x100 => 8 << 10 | 8 << 15,
            0x30c => {
                let wires = self.wires.borrow();
                u32::try_from(wires.get(&b).map_or(0, |w| w.answers.len())).unwrap() << 16
            }
            0x318 => {
                let mut wires = self.wires.borrow_mut();
                let next = wires.entry(b).or_default().answers.pop_front();
                next.expect("an empty queue was read")
            }
            0x538 => u32::from_le_bytes([id[0], id[1], id[2], id[3]]),
            0x53c => u32::from_le_bytes([id[4], id[5], 0, 0]),
            0x1090 => {
                let there = self.runs(b) && self.reg(b, 0x500) == 1 && !self.no_chip.get();
                1 | u32::from(there) << 2
            }
            0x1048 => 0x3f,
            _ => panic!("{b:?} {at:#x} is not known"),
        }
    }

    fn write(&self, b: Block, at: usize, v: u32) {
        self.powered(b);
        self.writes.borrow_mut().push((b, at, v));
        let link = match b {
            Block::PlaybackLinkReset => Some(Block::PlaybackLink),
            Block::RecordingLinkReset => Some(Block::RecordingLink),
            _ => None,
        };
        if let Some(link) = link {
            let mut wires = self.wires.borrow_mut();
            let w = wires.entry(link).or_default();
            w.pulsed = self.reg(b, at) & 2 != 0 && v & 2 == 0;
        }
        if at == 0x304 && matches!(b, Block::PlaybackLink | Block::RecordingLink) {
            let id = if b == Block::PlaybackLink {
                RX_ID
            } else {
                TX_ID
            };
            assert_eq!(v >> 20, 0x011, "one byte, of device 1");
            let from = usize::try_from(v & 0xffff).unwrap();
            let byte = id[from - 0x50];
            let answer = v >> 16 << 8 & 0xf00 | u32::from(byte);
            let mut wires = self.wires.borrow_mut();
            let w = wires.entry(b).or_default();
            let late = core::mem::take(&mut w.late);
            w.answers.extend(late);
            if self.mute.get() {
            } else if self.slow.get() > 0 {
                self.slow.set(self.slow.get() - 1);
                w.late.push_back(answer);
            } else {
                w.answers.push_back(answer);
            }
            return;
        }
        self.regs.borrow_mut().insert((b, at), v);
    }

    fn wait_us(&self, us: u64) {
        self.waited.set(self.waited.get() + us);
    }

    fn alive(&self) -> bool {
        self.dies_after.get() != Some(0)
    }
}

fn power(m: &Model) -> Powered<&Model> {
    let hw = Unpowered::new(m).power(|r| {
        m.supplies.borrow_mut().push(r);
        Ok(())
    });
    hw.unwrap()
}

#[test]
fn the_chip_is_found_on_both_links() {
    let m = Model::default();
    let hw = power(&m);
    hw.start_clocks().unwrap();
    for (place, id, text) in [
        (&RECORDING, TX_ID, "0x230217010d00"),
        (&PLAYBACK, RX_ID, "0x240217010d00"),
    ] {
        let link = Link::start(&hw, place).unwrap();
        let seen = link.device().unwrap();
        assert_eq!(std::format!("{seen}"), text);
        assert_eq!(link.ask_device(), Ok(seen));
        assert_eq!((seen.maker(), seen.part()), (0x0217, 0x010d));
        assert_eq!(link.read(0x50), Ok(id[0]));
    }
}

/// The DSP is asked for the clocks at 19.2 MHz, after the blocks they are in.
#[test]
fn the_supplies_are_the_specifications() {
    let hz = 19_200_000;
    assert_eq!(
        SUPPLIES,
        [
            Resource::Block(resource::Block::Core),
            Resource::Block(resource::Block::Codec),
            Resource::Clock(Clock::Record, hz),
            Resource::Clock(Clock::RecordDouble, hz),
            Resource::Clock(Clock::PlaybackRecord, hz),
            Resource::Clock(Clock::PlaybackRecordDouble, hz),
        ]
    );
    assert_eq!(Clock::PlaybackRecord as u32, 0x312);
}

#[test]
fn a_refused_supply_leaves_the_registers_alone() {
    for (bad, supply) in SUPPLIES.into_iter().enumerate() {
        let m = Model::default();
        let mut asked = 0;
        let r = Unpowered::new(&m).power(|_| {
            asked += 1;
            if asked > bad {
                Err(Error::Refused(7))
            } else {
                Ok(())
            }
        });
        let e = r.unwrap_err();
        assert_eq!(e, Trouble::NoPower(supply, Error::Refused(7)));
        assert_eq!(asked, bad + 1);
        assert!(m.writes.borrow().is_empty());
    }
}

/// Other bits of the shared registers stay as they were.
#[test]
fn the_clocks_change_only_their_bits() {
    let m = Model::default();
    for at in [0x00, 0x04, 0x80, 0x08] {
        m.regs.borrow_mut().insert((Block::Voice, at), 0xf0);
    }
    power(&m).start_clocks().unwrap();
    let voice = [0x00, 0x04, 0x80, 0x08].map(|at| m.reg(Block::Voice, at));
    assert_eq!(voice, [0xf1, 0xf1, 0xf2, 0xf1]);
    let playback = [0x100, 0x104, 0x108].map(|at| m.reg(Block::Playback, at));
    assert_eq!(playback, [3, 1, 1]);
    let recording = [0x90, 0x00, 0x04, 0x08].map(|at| m.reg(Block::Recording, at));
    assert_eq!(recording, [1, 1, 1, 1]);
}

#[test]
fn the_pins_keep_the_other_links_settings() {
    let m = Model::default();
    let hw = power(&m);
    hw.start_clocks().unwrap();
    m.regs.borrow_mut().insert((Block::PinSlew, 0), 0xffff_ffff);
    m.regs.borrow_mut().insert((Block::Pins, 0), 0xe00);
    Link::start(&hw, &RECORDING).unwrap();
    assert_eq!(m.reg(Block::PinSlew, 0), 0xffff_ffd5);
    assert_eq!(m.reg(Block::Pins, 0), 0xe04);
    Link::start(&hw, &PLAYBACK).unwrap();
    assert_eq!(m.reg(Block::PinSlew, 0), 0xffff_d5d5);
}

/// The answer to a read that was given up is not the next one's.
#[test]
fn a_late_answer_is_dropped() {
    let m = Model::default();
    let hw = power(&m);
    hw.start_clocks().unwrap();
    let link = Link::start(&hw, &PLAYBACK).unwrap();
    m.slow.set(1);
    assert_eq!(link.read(0x50), Err(Trouble::NoAnswer));
    assert_eq!(link.read(0x51), Ok(RX_ID[1]));
    assert_eq!(link.read(0x52), Ok(RX_ID[2]));
    // The numbers wrap before the broadcasts'.
    for _ in 0..40 {
        assert_eq!(link.read(0x53), Ok(RX_ID[3]));
    }
}

#[test]
fn every_wait_ends() {
    let m = Model::default();
    let hw = power(&m);
    hw.start_clocks().unwrap();
    m.no_chip.set(true);
    assert_eq!(Link::start(&hw, &RECORDING).unwrap_err(), Trouble::NoDevice);
    assert!(m.waited.get() < 1_000_000);
    m.no_chip.set(false);
    let link = Link::start(&hw, &RECORDING).unwrap();
    m.mute.set(true);
    assert_eq!(link.read(0x50), Err(Trouble::NoAnswer));
}

/// Wherever the DSP goes down, nothing is touched after it.
#[test]
fn nothing_is_touched_once_the_dsp_is_down() {
    let whole = |m: &Model| -> Result<(), Trouble> {
        let hw = power(m);
        hw.start_clocks()?;
        for place in [&RECORDING, &PLAYBACK] {
            Link::start(&hw, place)?.ask_device()?;
        }
        Ok(())
    };
    let mut gone = vec![];
    for n in 0..1000 {
        let m = Model::default();
        m.dies_after.set(Some(n));
        match whole(&m) {
            Err(Trouble::Gone) => gone.push(n),
            other => {
                assert_eq!(other, Ok(()));
                break;
            }
        }
    }
    assert!((100..1000).contains(&gone.len()), "{}", gone.len());
}
