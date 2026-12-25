// SPDX-License-Identifier: MIT
// Copyright (c) 2026 The AbyssBSD Project
//! The outputs, by the Mac Pro's own video BIOSes (see `rom_tests`), and a
//! monitor behind the registers their side channel table uses.

use core::cell::{Cell, RefCell};
use std::vec::Vec;

use displayport::aux::Error;

use super::outputs::*;
use super::rom_tests::rom;
use crate::atom;
use crate::regs::Window;
use crate::vbios::Image;

/// The registers of the fifth output's channel (`mmDP_AUX4_*`).
const CHANNEL: u32 = 0x18d4;
const GO: u32 = CHANNEL + 1;
const ARBITER: u32 = CHANNEL + 2;
const ACKNOWLEDGE: u32 = CHANNEL + 3;
const STATUS: u32 = CHANNEL + 4;
const DATA: u32 = CHANNEL + 6;
const PAD: u32 = 0x195c;

#[derive(Default)]
struct Wires {
    /// The channel's memory, and the byte it is at.
    bytes: [u8; 32],
    at: usize,
    /// Reads of it move on, not writes.
    reading: bool,
    status: u32,
    go: u32,
    /// The I2C device's: the offset and segment it was given.
    offset: usize,
    segment: usize,
}

/// A monitor on the fifth output.
pub(super) struct Desk {
    wires: RefCell<Wires>,
    /// The receiver's registers; what it is sent of a pattern is told back.
    pub(super) receiver: RefCell<Vec<u8>>,
    /// The patterns it was sent.
    pub(super) patterns: RefCell<Vec<u8>>,
    /// The lanes' state it gives while it is trained.
    pub(super) trained: Cell<u8>,
    identification: Vec<u8>,
    pub(super) plugged: bool,
    /// How many messages go unanswered first.
    deaf: Cell<u32>,
    sent: Cell<u32>,
}

fn identification(blocks: u8) -> Vec<u8> {
    let mut all = Vec::new();
    for block in 0..blocks {
        let mut b: Vec<u8> = (0..127u8).map(|i| i ^ block.wrapping_mul(0x35)).collect();
        if block == 0 {
            b[..8].copy_from_slice(&[0, 255, 255, 255, 255, 255, 255, 0]);
            b[126] = blocks - 1;
        }
        let sum = b.iter().fold(0u8, |s, x| s.wrapping_add(*x));
        b.push(sum.wrapping_neg());
        all.extend(b);
    }
    all
}

impl Desk {
    pub(super) fn new(blocks: u8) -> Self {
        let mut receiver = std::vec![0; 0x300];
        receiver[..3].copy_from_slice(&[0x12, 0x14, 0xc4]);
        receiver[0x100] = 0x14;
        receiver[0x101] = 0x84;
        receiver[0x202] = 0x77;
        receiver[0x203] = 0x77;
        Self {
            wires: RefCell::default(),
            receiver: RefCell::new(receiver),
            patterns: RefCell::default(),
            trained: Cell::new(0x77),
            identification: identification(blocks),
            plugged: true,
            deaf: Cell::new(0),
            sent: Cell::new(0),
        }
    }

    /// The message is on the wires.
    fn answer(&self, w: &mut Wires) {
        const DONE: u32 = 1;
        const TIMEOUT: u32 = 1 << 7;
        self.sent.set(self.sent.get() + 1);
        if !self.plugged || self.deaf.get() > 0 {
            self.deaf.set(self.deaf.get().saturating_sub(1));
            w.status = DONE | TIMEOUT;
            return;
        }
        let count = (w.go >> 16 & 0x1f) as usize;
        let m = w.bytes;
        let address = usize::from(m[0] & 0xf) << 16 | usize::from(m[1]) << 8 | usize::from(m[2]);
        let length = if count > 3 { usize::from(m[3]) + 1 } else { 0 };
        let mut reply = std::vec![0u8];
        match m[0] >> 4 {
            8 => {
                let mut receiver = self.receiver.borrow_mut();
                receiver.resize(0x700, 0);
                receiver[address..address + length].copy_from_slice(&m[4..4 + length]);
                if address == 0x102 {
                    self.patterns.borrow_mut().push(m[4] & 0x1f);
                    receiver[0x202..0x204].fill(self.trained.get());
                    receiver[0x204] = 1;
                }
            }
            9 => reply.extend(&self.receiver.borrow()[address..address + length]),
            // The segment, or the offset: one byte, if any.
            0 | 4 if address == 0x30 && length == 1 => w.segment = usize::from(m[4]),
            0 | 4 if address == 0x50 && length == 1 => w.offset = usize::from(m[4]),
            0 | 4 if matches!(address, 0x30 | 0x50) => {}
            1 | 5 if address == 0x50 => {
                let at = w.segment * 256 + w.offset;
                reply.extend(&self.identification[at..at + length]);
                w.offset += length;
                if m[0] >> 4 == 1 {
                    (w.offset, w.segment) = (0, 0);
                }
            }
            // No such device.
            0 | 1 | 4 | 5 => reply[0] = 0x40,
            other => panic!("the monitor was sent a request {other}"),
        }
        w.bytes[..reply.len()].copy_from_slice(&reply);
        w.status = DONE | u32::try_from(reply.len()).unwrap() << 24;
    }
}

impl Desk {
    /// Whether a register is the channel's, or its pad's.
    pub(super) fn has(index: u32) -> bool {
        matches!(index, CHANNEL..=DATA | PAD)
    }
}

impl atom::Io for Desk {
    fn read(&self, index: u32) -> u32 {
        let mut w = self.wires.borrow_mut();
        match index {
            STATUS => w.status,
            // The channel is ours to use.
            ARBITER => 1 << 2,
            DATA => {
                let byte = w.bytes[w.at];
                w.at += usize::from(w.reading);
                u32::from(byte) << 8
            }
            GO => w.go,
            _ => 0,
        }
    }

    fn write(&self, index: u32, value: u32) {
        let mut w = self.wires.borrow_mut();
        match index {
            DATA => {
                if value >> 31 != 0 {
                    w.at = (value >> 16 & 0x1f) as usize;
                }
                w.reading = value & 1 != 0;
                if !w.reading {
                    let at = w.at;
                    w.bytes[at] = value.to_le_bytes()[1];
                    w.at += 1;
                }
            }
            GO => {
                // It clears itself.
                w.go = value & !1;
                if value & 1 != 0 {
                    self.answer(&mut w);
                }
            }
            ACKNOWLEDGE => w.status = 0,
            CHANNEL | ARBITER | PAD => {}
            other => panic!("the side channel wrote register {other:#x}"),
        }
    }

    fn delay_us(&self, _: u64) {}
}

fn on_each(desk: &Desk, check: impl Fn(SideChannel<'_, Desk>)) {
    for name in ["vbios-gpu0.rom", "vbios-gpu1.rom"] {
        let Some(image) = rom(name) else {
            return;
        };
        let output = outputs(&image)[4];
        check(SideChannel {
            image: &image,
            bios: desk,
            output,
        });
    }
}

#[test]
fn each_d700_has_six_displayport_outputs() {
    for name in ["vbios-gpu0.rom", "vbios-gpu1.rom"] {
        let Some(image) = rom(name) else {
            return;
        };
        let all = outputs(&image);
        let channels: Vec<_> = all.iter().map(|o| o.channel).collect();
        assert_eq!(channels, [0x92, 0x93, 0x90, 0x91, 0x94, 0x95]);
        for (n, output) in (0..).zip(&all) {
            assert_eq!(u16::from(output.pin), n);
            assert_eq!(output.connector, 0x3113 + 0x100 * n);
        }
        let encoders: Vec<_> = all.iter().map(|o| o.encoder).collect();
        assert_eq!(encoders, [0x2120, 0x2220, 0x2121, 0x2221, 0x211e, 0x221e]);
    }
}

#[test]
fn an_image_cut_short_gives_no_outputs_and_no_panic() {
    let Some(image) = rom("vbios-gpu1.rom") else {
        return;
    };
    for length in (0x100..image.bytes.len()).step_by(97) {
        if let Ok(cut) = Image::parse(image.bytes[..length].to_vec()) {
            assert!(outputs(&cut).len() <= 6);
        }
    }
}

#[test]
fn a_monitor_is_read_through_the_bioses_own_table() {
    for blocks in 1..=4 {
        let desk = Desk::new(blocks);
        on_each(&desk, |channel| {
            let monitor = ask(&channel).unwrap();
            assert_eq!(monitor.link, (0x14, 4));
            assert!(monitor.holds);
            assert_eq!(monitor.receiver.unwrap().max_lanes, 4);
            assert!(monitor.identification == desk.identification);
        });
    }
}

#[test]
fn a_lane_that_does_not_hold_is_told() {
    let desk = Desk::new(1);
    desk.receiver.borrow_mut()[0x203] = 0x07;
    on_each(&desk, |channel| assert!(!ask(&channel).unwrap().holds));
}

#[test]
fn a_monitor_that_misses_a_few_is_asked_again_and_a_gone_one_given_up() {
    let desk = Desk::new(1);
    on_each(&desk, |channel| {
        desk.deaf.set(3);
        assert!(ask(&channel).is_ok());
    });
    let mut desk = Desk::new(1);
    desk.plugged = false;
    on_each(&desk, |channel| {
        desk.sent.set(0);
        assert_eq!(ask(&channel), Err(Error::NoAnswer));
        assert_eq!(desk.sent.get(), 32);
    });
}

struct Pins(u32, u32);

impl Window for Pins {
    fn read32(&self, offset: usize) -> u32 {
        if offset == self.0 as usize * 4 {
            self.1
        } else {
            0
        }
    }

    fn write32(&self, _: usize, _: u32) {
        panic!("looking whether something is plugged in writes nothing");
    }
}

#[test]
fn a_plug_is_sensed_at_its_own_pin() {
    let output = Output {
        connector: 0x3613,
        encoder: 0x221e,
        pin: 5,
        channel: 0x95,
    };
    // `mmDC_HPD6_INT_STATUS`
    assert!(output.plugged(&Pins(0x1816, 2)));
    assert!(!output.plugged(&Pins(0x1816, 0x10)));
    assert!(!output.plugged(&Pins(0x1813, 2)));
    assert!(!output.plugged(&Pins(0x1816, u32::MAX)));
}
