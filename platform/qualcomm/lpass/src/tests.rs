// SPDX-License-Identifier: BSD-2-Clause
//! The bring-up against a model of the hardware that hangs, as the machine does, when a register
//! is touched without its power or its clock.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::vec;
use std::vec::Vec;

use qcom_spf::gpr::{self, Error};
use qcom_spf::graph;
use qcom_spf::resource::{self, Clock, Resource};

use crate::blocks::{Block, Io, Powered, SUPPLIES, Trouble, Unpowered};
use crate::chip::Chip;
use crate::playback::{
    BLOCK_BYTES, BLOCKS as SOUND, Failure, Playback, Returned, STREAM_PORT, Service,
};
use crate::route;
use crate::soundwire::{Link, PLAYBACK, RECORDING};

const RX_ID: [u8; 6] = [0x24, 0x02, 0x17, 0x01, 0x0d, 0x00];
const TX_ID: [u8; 6] = [0x23, 0x02, 0x17, 0x01, 0x0d, 0x00];

#[derive(Debug, Default)]
struct Wire {
    /// The reset bit was set, and cleared after.
    pulsed: bool,
    /// The clock was stopped: the device hears nothing.
    stopped: bool,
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
    /// The devices' registers, but for their identities.
    device: RefCell<BTreeMap<(Block, u16), u8>>,
    /// The bank of the playback link's ports that is in use.
    bank: Cell<usize>,
    /// The chip keeps nothing that is written to it.
    deaf: Cell<bool>,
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
        self.wires
            .borrow()
            .get(&b)
            .is_some_and(|w| w.pulsed && !w.stopped)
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
            // The broadcast was done.
            0x200 => 0x400,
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
        let clock = match (b, at) {
            (Block::Playback, 0x108) => Some(Block::PlaybackLink),
            (Block::Recording | Block::Voice, 0x08) => Some(Block::RecordingLink),
            _ => None,
        };
        if let Some(link) = clock
            && self.reg(b, at) & 1 != 0
            && v & 1 == 0
        {
            let stopped = self.wires.borrow().get(&link).is_some_and(|w| w.stopped);
            assert!(stopped, "{link:?} lost its clock while it ran");
        }
        if at == 0x1044 && matches!(b, Block::PlaybackLink | Block::RecordingLink) {
            let mut wires = self.wires.borrow_mut();
            let w = wires.entry(b).or_default();
            if w.pulsed {
                w.stopped = false;
            }
        }
        if at == 0x300 {
            assert!(v & 0xffff < 0x8000);
            let (to, value) = (u16::try_from(v & 0xffff).unwrap(), v.to_le_bytes()[3]);
            match v >> 20 & 0xf {
                1 => self.told(b, to, value),
                15 => self.switched(b, to, value),
                other => panic!("device {other}"),
            }
            return;
        }
        if at == 0x304 && matches!(b, Block::PlaybackLink | Block::RecordingLink) {
            let id = if b == Block::PlaybackLink {
                RX_ID
            } else {
                TX_ID
            };
            assert_eq!(v >> 20, 0x011, "one byte, of device 1");
            let from = usize::try_from(v & 0xffff).unwrap();
            let own = u16::try_from(from).unwrap();
            let kept = self.device.borrow().get(&(b, own)).copied();
            let byte = kept.unwrap_or_else(|| *id.get(from.wrapping_sub(0x50)).unwrap_or(&0));
            let answer = v >> 16 << 8 & 0xf00 | u32::from(byte);
            let mut wires = self.wires.borrow_mut();
            let w = wires.entry(b).or_default();
            let late = core::mem::take(&mut w.late);
            w.answers.extend(late);
            if self.mute.get() || w.stopped {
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

impl Model {
    fn of_chip(&self, at: u16) -> u8 {
        let all = self.device.borrow();
        all.get(&(Block::RecordingLink, at)).copied().unwrap_or(0)
    }

    /// Whether samples get from the playback block to the chip.
    fn flows(&self) -> bool {
        let bank = self.bank.get();
        let ports = [(1, 3), (2, 1), (4, 1)];
        let both = ports.iter().all(|&(n, channels): &(u16, u8)| {
            let own = 0x100 * n + 0x20 + if bank == 0 { 0 } else { 0x10 };
            let all = self.device.borrow();
            let device = all.get(&(Block::PlaybackLink, own)).copied();
            let at = 0x1124 + 0x100 * usize::from(n - 1) + 0x40 * bank;
            let controller = self.reg(Block::PlaybackLink, at).to_le_bytes()[3];
            device == Some(channels) && controller == channels
        });
        both && self.paths()
    }

    fn paths(&self) -> bool {
        [0x400, 0x480].map(|at| self.reg(Block::Playback, at)) == [0x24; 2]
    }

    /// A device got a value for its register.
    fn told(&self, b: Block, at: u16, v: u8) {
        if self.deaf.get() {
            return;
        }
        if at >= 0x3000 {
            assert_eq!(b, Block::RecordingLink, "the chip's registers are there");
        }
        if at == 0x3009 && v & 0xc0 == 0xc0 {
            assert!(self.flows(), "the amplifiers came on with nothing to play");
        }
        assert!(!self.wires.borrow()[&b].stopped, "nobody hears that");
        let mut all = self.device.borrow_mut();
        if at == 0x3471 && v & 0x10 != 0 {
            all.insert((b, 0x346e), 0);
        }
        all.insert((b, at), v);
    }

    /// Every device was told to change over to another bank.
    fn switched(&self, b: Block, at: u16, v: u8) {
        let amplified = self.of_chip(0x3009) & 0xc0 != 0;
        assert!(!amplified, "the samples ended under the amplifiers");
        if (at, v) == (0x44, 2) {
            let mut wires = self.wires.borrow_mut();
            let w = wires.get_mut(&b).unwrap();
            (w.stopped, w.pulsed) = (true, false);
            return;
        }
        assert_eq!((b, v), (Block::PlaybackLink, 0x0f));
        self.bank.set(match at {
            0x60 => 0,
            0x70 => 1,
            _ => panic!("{at:#x}"),
        });
    }

    fn quiet(&self) -> bool {
        self.of_chip(0x3009) == 0 && !self.flows() && !self.paths()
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

fn chip<'a, 'm>(hw: &'a Powered<&'m Model>) -> Result<Chip<'a, &'m Model>, Trouble> {
    hw.start_clocks()?;
    let registers = Link::start(hw, &RECORDING)?;
    let samples = Link::start(hw, &PLAYBACK)?;
    Chip::set_up(hw, registers, samples)
}

#[test]
fn a_chip_that_keeps_nothing_is_noticed() {
    let m = Model::default();
    let hw = power(&m);
    m.deaf.set(true);
    assert_eq!(chip(&hw).unwrap_err(), Trouble::NotKept(0x301c, 0));
    let m = Model::default();
    let hw = power(&m);
    chip(&hw).unwrap();
    assert_eq!(m.of_chip(0x3014), 0x8d);
    assert!(m.quiet());
}

/// The headphones come on and go off as often as wanted, and nothing stays on.
#[test]
fn the_headphones_go_on_and_off() {
    let m = Model::default();
    let hw = power(&m);
    let chip = chip(&hw).unwrap();
    for _ in 0..3 {
        chip.headphones_on().unwrap();
        assert!(m.flows());
        assert_eq!(m.of_chip(0x3009), 0xf8);
        // Port 1 for the controller: two channels, every fourth sample.
        assert_eq!(m.reg(Block::PlaybackLink, 0x1124), 0x0300_0003);
        assert_eq!(m.reg(Block::PlaybackLink, 0x1424), 0x0100_0107);
        chip.headphones_off().unwrap();
        assert!(m.quiet());
    }
}

/// A DSP that takes only what is in order.
struct Dsp<'m> {
    m: &'m Model,
    open: RefCell<Vec<u32>>,
    running: RefCell<Vec<u32>>,
    prepared: RefCell<Vec<u32>>,
    level: Cell<Option<u32>>,
    sent: RefCell<Vec<(u32, u32)>>,
    /// Which command is not taken, and how it fails.
    bad: Option<(usize, Error)>,
    asked: Cell<usize>,
}

impl<'m> Dsp<'m> {
    fn new(m: &'m Model) -> Self {
        Self {
            m,
            open: RefCell::default(),
            running: RefCell::default(),
            prepared: RefCell::default(),
            level: Cell::new(None),
            sent: RefCell::default(),
            bad: None,
            asked: Cell::new(0),
        }
    }

    fn empty(&self) -> bool {
        self.open.borrow().is_empty() && self.running.borrow().is_empty()
    }

    /// What it sends when the block `token` was played.
    fn back(&self, token: u32, status: u32) -> Vec<u8> {
        let payload = [0, 1, 7, status, 0, 0, 0, 0];
        let head = [
            56 << 8 | 0x60,
            0x0203,
            0x6001,
            STREAM_PORT,
            token,
            0x0500_1004,
        ];
        let words = [&head[..], &payload].concat();
        words.iter().flat_map(|w: &u32| w.to_le_bytes()).collect()
    }
}

fn words(p: &[u8]) -> Vec<u32> {
    let w = p
        .chunks(4)
        .map(|c| u32::from_le_bytes(c.try_into().unwrap()));
    w.collect()
}

impl Service for Dsp<'_> {
    fn command(&self, from: u32, to: u32, opcode: u32, payload: &[u8]) -> Result<(), Error> {
        let n = self.asked.replace(self.asked.get() + 1);
        let w = words(payload);
        assert_eq!((w[0], w[1], w[2]), (0, 0, 0), "in the message itself");
        assert_eq!(w[3] as usize, payload.len() - 16);
        let refused = self.bad.filter(|b| b.0 == n).map(|b| b.1);
        if matches!(refused, Some(Error::Refused(_))) {
            return Err(refused.unwrap());
        }
        let (mut open, mut running) = (self.open.borrow_mut(), self.running.borrow_mut());
        let named = w[w.len() - 1];
        match opcode {
            graph::OPEN => {
                if w[9] == 0x4011 {
                    assert_eq!(*open, [0x4001], "it goes on from the other");
                    let joined = [0x6006, 1, 0x6110, 2];
                    assert!(w.windows(4).any(|c| c == joined));
                }
                open.push(w[9]);
            }
            graph::SET if w[5] == 0x0800_1035 => {
                assert!(running.contains(&0x4001));
                self.level.set(Some(w[8]));
            }
            graph::SET => {
                assert!(open.contains(&if w[4] < 0x6100 { 0x4001 } else { 0x4011 }));
                let own = w[4] == route::FIRST;
                assert_eq!((from, to), if own { (STREAM_PORT, w[4]) } else { (1, 1) });
            }
            graph::PREPARE => {
                assert!(open.contains(&named));
                self.prepared.borrow_mut().push(named);
            }
            graph::START => {
                assert!(self.prepared.borrow().contains(&named));
                if named == 0x4011 {
                    assert!(self.m.flows() && self.level.get().is_some());
                }
                running.push(named);
            }
            graph::STOP => running.retain(|g| *g != named),
            graph::CLOSE => {
                assert!(!running.contains(&named), "closed while it ran");
                assert!(self.m.quiet() || self.m.dies_after.get() == Some(0));
                open.retain(|g| *g != named);
            }
            other => panic!("{other:#x}"),
        }
        refused.map_or(Ok(()), Err)
    }

    fn play(&self, slot: u32, sound: &[u8], token: u32) -> Result<(), Error> {
        assert_eq!(self.running.borrow().len(), 2);
        assert!(slot < SOUND && sound.len() == BLOCK_BYTES as usize);
        self.sent.borrow_mut().push((slot, token));
        Ok(())
    }
}

#[test]
fn a_stream_plays_and_ends() {
    let m = Model::default();
    let hw = power(&m);
    let chip = chip(&hw).unwrap();
    let (dsp, back) = (Dsp::new(&m), Returned::default());
    let heard = |p: Vec<u8>| back.packet(&gpr::parse(&p).unwrap());
    let mut old = 0;
    for stream in 1..4 {
        dsp.sent.borrow_mut().clear();
        let mut p = Playback::start(&dsp, &chip, &back, stream, 50, |b| b.fill(1)).unwrap();
        // 30 dB down.
        assert_eq!(dsp.level.get(), Some(259));
        let sent = dsp.sent.borrow().clone();
        assert!(sent.iter().map(|s| s.0).eq(0..8));
        assert!(!heard(dsp.back(old, 0)), "the stream before's");
        for s in &sent[..3] {
            assert!(heard(dsp.back(s.1, 0)));
        }
        assert!(back.any());
        assert_eq!(p.refill(|b| b.fill(2)), Ok(3));
        assert!(!back.any());
        let more: Vec<u32> = dsp.sent.borrow()[8..].iter().map(|s| s.0).collect();
        assert_eq!((more, p.dry, p.blocks), (vec![0, 1, 2], 0, 11));
        for s in &dsp.sent.borrow()[3..] {
            assert!(heard(dsp.back(s.1, 0)));
        }
        assert_eq!((p.refill(|_| ()), p.dry), (Ok(8), 1));
        p.volume(0).unwrap();
        assert_eq!(dsp.level.get(), Some(0));
        old = dsp.sent.borrow()[11].1;
        heard(dsp.back(old, 3));
        let e = Failure::Dsp("a block", Error::Refused(3));
        assert_eq!(p.refill(|_| ()), Err(e));
        p.stop().unwrap();
        assert!(dsp.empty() && m.quiet());
    }
}

/// Whichever command fails, all that was begun is ended, and the failure told.
#[test]
fn a_start_that_fails_leaves_nothing_on() {
    for how in [Error::Refused(5), Error::Timeout] {
        let mut failures = 0;
        for n in 0..100 {
            let m = Model::default();
            let hw = power(&m);
            let chip = chip(&hw).unwrap();
            let mut dsp = Dsp::new(&m);
            dsp.bad = Some((n, how));
            let back = Returned::default();
            let r = Playback::start(&dsp, &chip, &back, 1, 50, |_| ());
            let Err(e) = r else { break };
            assert!(matches!(e, Failure::Dsp(_, h) if h == how), "{n}: {e:?}");
            assert!(dsp.empty() && m.quiet(), "{n}: {e:?}");
            failures += 1;
        }
        // Two to open; settings for five modules and for three; two to prepare, two
        // to start, and the volume.
        assert_eq!(failures, 15);
    }
}

/// The DSP goes down with the power, anywhere in a stream: every register is left alone from then.
#[test]
fn playing_ends_with_the_dsp() {
    let mut gone = 0;
    for n in 0..1000 {
        let m = Model::default();
        let hw = power(&m);
        let chip = chip(&hw).unwrap();
        let (dsp, back) = (Dsp::new(&m), Returned::default());
        m.dies_after.set(Some(n));
        let r = Playback::start(&dsp, &chip, &back, 1, 50, |_| ()).and_then(Playback::stop);
        match r {
            Err(Failure::Hardware(_, Trouble::Gone)) => gone += 1,
            other => {
                assert_eq!(other, Ok(()));
                break;
            }
        }
    }
    assert!((200..1000).contains(&gone), "{gone}");
}

/// The formats, written out from Qualcomm's headers.
#[test]
fn the_modules_agree_on_the_format() {
    let stream = route::STREAM.modules;
    let first = &route::settings(&stream[0])[0];
    let bytes: Vec<u8> = first.value.iter().flat_map(|w| w.to_le_bytes()).collect();
    let mut want = vec![1, 0, 0, 0, 0, 0x10, 0, 9, 18, 0, 0, 0];
    want.extend(48_000u32.to_le_bytes());
    want.extend([16, 0, 1, 1, 16, 0, 15, 0, 1, 0, 2, 0, 1, 2, 0, 0]);
    assert_eq!((first.parameter, bytes), (0x0800_100c, want));
    let second = &route::settings(&stream[1])[0];
    let bytes: Vec<u8> = second.value.iter().flat_map(|w| w.to_le_bytes()).collect();
    let mut want = vec![1, 0, 0, 0, 0, 0x10, 0, 9, 18, 0, 0, 0];
    want.extend([
        16, 0, 1, 0, 16, 0, 15, 0, 1, 0, 1, 0, 0, 0, 2, 0, 1, 2, 0, 0,
    ]);
    assert_eq!((second.parameter, bytes), (0x0800_1008, want));
    let level = |v| route::volume(v).value[0];
    assert_eq!([level(100), level(0)], [0x2000, 0]);
}

/// Asleep, nothing is touched and only the blocks keep their power; awake again, it plays as
/// before, its settings kept.
#[test]
fn the_chip_sleeps_and_wakes() {
    let m = Model::default();
    let hw = power(&m);
    let chip = chip(&hw).unwrap();
    for _ in 0..3 {
        let quiet = Cell::new(false);
        chip.sleep(
            || quiet.set(m.wires.borrow().values().all(|w| w.stopped)),
            |r| {
                assert_eq!(m.supplies.borrow_mut().pop(), Some(r));
                Ok(())
            },
        )
        .unwrap();
        assert!(quiet.get(), "both links had stopped");
        for (b, at) in [
            (Block::Playback, 0x108),
            (Block::Playback, 0x100),
            (Block::Recording, 0x08),
            (Block::Recording, 0x00),
            (Block::Voice, 0x08),
            (Block::Voice, 0x00),
        ] {
            assert_eq!(m.reg(b, at) & 1, 0, "{b:?} {at:#x} is off");
        }
        assert_eq!(*m.supplies.borrow(), SUPPLIES[..2]);
        let writes = m.writes.borrow().len();
        assert_eq!(chip.plugged(), Err(Trouble::Asleep));
        assert_eq!(chip.headphones_on(), Err(Trouble::Asleep));
        assert_eq!(m.writes.borrow().len(), writes);

        let got = |r| {
            m.supplies.borrow_mut().push(r);
            Ok(())
        };
        chip.wake(got).unwrap();
        chip.headphones_on().unwrap();
        assert!(m.flows());
        chip.headphones_off().unwrap();
        assert!(m.quiet());
    }
    // No clock, no register.
    let off = |r| {
        m.supplies.borrow_mut().retain(|have| *have != r);
        Ok(())
    };
    chip.sleep(|| (), off).unwrap();
    let e = chip.wake(|_| Err(Error::Timeout)).unwrap_err();
    assert_eq!(e, Trouble::NoPower(SUPPLIES[2], Error::Timeout));
    assert_eq!(chip.plugged(), Err(Trouble::Asleep));
}

/// Each look has the chip watch for what is not the case.
#[test]
fn the_jack_is_watched() {
    let m = Model::default();
    let hw = power(&m);
    let chip = chip(&hw).unwrap();
    let set = |at, v| m.device.borrow_mut().insert((Block::RecordingLink, at), v);
    set(0x3019, 0x10);
    assert_eq!(chip.plugged(), Ok(false));
    assert_eq!(m.of_chip(0x3014), 0xad, "for a plug to go in");
    set(0x3019, 0x00);
    set(0x346e, 0x10);
    assert_eq!(chip.plugged(), Ok(true));
    assert_eq!(m.of_chip(0x3014), 0x8d, "for it to come out");
    assert_eq!((m.of_chip(0x346e), m.of_chip(0x3471)), (0, 0), "said once");
}
