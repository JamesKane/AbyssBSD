// SPDX-License-Identifier: MIT
// Copyright 2012-15 Advanced Micro Devices, Inc.
// Copyright 2015 Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! Sound beside the picture, what both generations have alike (`dce_audio.c`,
//! `dce_v6_0.c`): the card's sound function is a codec with a pin for each
//! endpoint of the display, and the display tells an endpoint that there is a
//! monitor and what it plays. The sound driver sees that at the pin.
//!
//! The endpoints' registers are reached through an index and a data register,
//! so whoever uses them has the turn at the display. What sends the sound,
//! and its clock, are each generation's: `navi::sound` and `si::sound`.

use edid::{Edid, FORMATS};

/// An endpoint's registers, by their numbers in it.
pub trait Endpoint {
    fn read(&self, register: u32) -> u32;
    fn write(&self, register: u32, value: u32);
}

/// `CHANNEL_SPEAKER`: the speakers in the low seven bits, and what kind of
/// output it is.
pub const SPEAKERS: u32 = 0x25;
/// The first of the formats' descriptors: linear samples', format 1.
pub const DESCRIPTORS: u32 = 0x28;
/// Of the delay between picture and sound, in the low half.
const DELAYS: u32 = 0x37;
/// The monitor's maker and product; the length of its name; the name.
const SINK: u32 = 0x3a;
const SINK_NAME_LENGTH: u32 = SINK + 1;
const SINK_NAME: u32 = SINK + 4;
/// `HOT_PLUG_CONTROL`, and its bits.
pub const PRESENCE: u32 = 0x54;
const AWAKE: u32 = 1;
const PRESENT: u32 = 1 << 31;
/// `CONFIGURATION_DEFAULT`: what the board has the pin for.
pub const PIN: u32 = 0x56;

/// The most of a monitor's name that an endpoint holds.
const NAME: usize = 18;

/// What a monitor plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sink {
    speakers: u8,
    descriptors: [[u8; 3]; FORMATS],
    maker: u32,
    name: [u8; NAME],
    /// With the zero after it, as the reference counts.
    name_length: u8,
}

impl Sink {
    /// `None` if it plays nothing.
    #[must_use]
    pub fn new(edid: &Edid) -> Option<Self> {
        /// Linear samples of 16 bits in two channels, at 32, 44.1 and 48 kHz:
        /// what "basic audio" promises (CTA-861).
        const BASIC: [u8; 3] = [1 << 3 | 1, 7, 1];
        /// The front left and right.
        const TWO: u8 = 1;
        let mut descriptors = edid.audio.descriptors;
        if edid.audio.basic && descriptors[1] == [0; 3] {
            descriptors[1] = BASIC;
        }
        if descriptors.iter().all(|d| *d == [0; 3]) {
            return None;
        }
        let mut name = [0; NAME];
        let mut length = 0u8;
        // The last is always a zero.
        let bytes = edid.name.as_deref().unwrap_or("").bytes();
        for (to, from) in name[..NAME - 1].iter_mut().zip(bytes) {
            *to = from;
            length += 1;
        }
        Some(Self {
            speakers: match edid.audio.speakers & 0x7f {
                0 => TWO,
                some => some,
            },
            descriptors,
            maker: u32::from(edid.manufacturer) | u32::from(edid.product) << 16,
            name,
            name_length: length + 1,
        })
    }

    /// Which of the eight channels have a speaker, a bit for each
    /// (`speakers_to_channels`).
    #[must_use]
    pub fn channels(&self) -> u32 {
        let has = |bit: u8| (self.speakers >> bit & 1) as u32;
        let (front, low, centre) = (has(0), has(1), has(2));
        let (rear, rear_centre) = (has(3), has(4));
        // The outer ones in front, or else those behind.
        let outer = if has(5) != 0 { 1 } else { has(6) };
        let fifth = rear | rear_centre;
        let seventh = outer | (rear & rear_centre);
        (front * 3) | low << 2 | centre << 3 | fifth << 4 | rear << 5 | seventh << 6 | outer << 7
    }

    /// The descriptor of `format` as an endpoint has it.
    fn descriptor(&self, format: usize) -> u32 {
        const LINEAR: usize = 1;
        let [first, rates, last] = self.descriptors[format];
        let in_two = if format == LINEAR { rates } else { 0 };
        u32::from_le_bytes([first & 7, rates & 0x7f, last, in_two & 0x7f])
    }
}

/// Keeps the endpoint's clock on for `work`, as its registers want.
fn awake(e: &impl Endpoint, work: impl FnOnce()) {
    e.write(PRESENCE, e.read(PRESENCE) | AWAKE);
    work();
    e.write(PRESENCE, e.read(PRESENCE) & !AWAKE);
}

/// Has the endpoint say what `sink` plays (`dce_aud_az_configure`), on a
/// `DisplayPort`. The sound driver looks at it once it is
/// [announced](announce).
pub fn describe(e: &impl Endpoint, sink: &Sink) {
    /// The speakers, the two kinds of output, and that it is another one.
    const REPLACED: u32 = 0x7f | 3 << 16 | 1 << 18;
    const DISPLAY_PORT: u32 = 1 << 17;
    /// Formats that have no descriptor: of one bit, and DST.
    const WITHOUT: [usize; 2] = [9, 13];
    awake(e, || {
        let old = e.read(SPEAKERS) & !REPLACED;
        e.write(SPEAKERS, old | DISPLAY_PORT | u32::from(sink.speakers));
        for (register, format) in (DESCRIPTORS..).zip(1..FORMATS) {
            if !WITHOUT.contains(&format) {
                e.write(register, sink.descriptor(format));
            }
        }
        // Not known.
        e.write(DELAYS, e.read(DELAYS) & !0xffff);
        e.write(SINK, sink.maker);
        e.write(SINK_NAME_LENGTH, sink.name_length.into());
        for (register, part) in (SINK_NAME..).zip(sink.name.chunks(4)) {
            let mut word = [0; 4];
            word[..part.len()].copy_from_slice(part);
            e.write(register, u32::from_le_bytes(word));
        }
    });
}

/// Says that there is a monitor that plays, or that there is none
/// (`dce_aud_az_enable`, `dce_aud_az_disable`).
pub fn announce(e: &impl Endpoint, there: bool) {
    let present = if there { PRESENT } else { 0 };
    awake(e, || {
        e.write(PRESENCE, e.read(PRESENCE) & !PRESENT | present);
    });
}

/// Whether it says there is one.
pub fn is_announced(e: &impl Endpoint) -> bool {
    e.read(PRESENCE) & PRESENT != 0
}

/// Whether the board has a use for the endpoint's pin.
pub fn is_wired(e: &impl Endpoint) -> bool {
    const NOTHING: u32 = 1;
    e.read(PIN) >> 30 != NOTHING
}

/// The endpoint for encoder `encoder`, of `count`: the one of its number, or
/// else the first with a pin.
pub fn choose(encoder: u8, count: u8, wired: impl Fn(u8) -> bool) -> Option<u8> {
    core::iter::once(encoder)
        .chain(0..count)
        .find(|n| *n < count && wired(*n))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use core::cell::RefCell;
    use std::collections::BTreeMap;
    use std::vec::Vec;

    /// A monitor with two speakers.
    pub(crate) fn monitor() -> Edid {
        let mut audio = edid::Audio::default();
        audio.descriptors[1] = [1 << 3 | 1, 0x07, 0x07];
        audio.descriptors[2] = [2 << 3 | 5, 0x07, 0x50];
        audio.speakers = 1;
        Edid {
            name: Some("TESTMON".into()),
            size_mm: (0, 0),
            modes: Vec::new(),
            extensions: 1,
            bpc: None,
            manufacturer: 0xac10,
            product: 0x1234,
            audio,
        }
    }

    #[derive(Default)]
    struct Model {
        now: RefCell<BTreeMap<u32, u32>>,
        presence: RefCell<Vec<u32>>,
    }

    impl Endpoint for Model {
        fn read(&self, register: u32) -> u32 {
            self.now.borrow().get(&register).copied().unwrap_or(0)
        }
        fn write(&self, register: u32, value: u32) {
            if register == PRESENCE {
                self.presence.borrow_mut().push(value);
            } else {
                assert_eq!(self.read(PRESENCE) & AWAKE, AWAKE, "{register:#x}");
            }
            self.now.borrow_mut().insert(register, value);
        }
    }

    #[test]
    fn an_endpoint_says_what_the_monitor_plays() {
        let e = Model::default();
        // An HDMI output of before, and what is not ours.
        e.now.borrow_mut().insert(SPEAKERS, 0x0185_0003);
        e.now.borrow_mut().insert(DESCRIPTORS + 6, 0x77);
        describe(&e, &Sink::new(&monitor()).unwrap());
        assert_eq!(e.read(SPEAKERS), 0x0182_0001 & !(1 << 18) | 0x0100_0000);
        // Linear is the first; its rates are in the top byte too.
        assert_eq!(e.read(DESCRIPTORS), 0x0707_0701);
        assert_eq!(e.read(DESCRIPTORS + 1), 0x0050_0705);
        assert_eq!(e.read(DESCRIPTORS + 6), 0);
        assert_eq!(e.read(SINK), 0x1234_ac10);
        assert_eq!(e.read(SINK_NAME_LENGTH), 8);
        assert_eq!(e.read(SINK_NAME), u32::from_le_bytes(*b"TEST"));
        assert_eq!(e.read(SINK_NAME + 1), u32::from_le_bytes(*b"MON\0"));
        assert_eq!(e.read(SINK_NAME + 4), 0);
        assert!(!is_announced(&e));
        // The formats without a descriptor were not written.
        for format in [9, 13] {
            assert!(!e.now.borrow().contains_key(&(DESCRIPTORS + format - 1)));
        }
    }

    #[test]
    fn a_monitor_comes_and_goes() {
        let e = Model::default();
        announce(&e, true);
        assert!(is_announced(&e));
        assert_eq!(e.presence.take(), [1, 1 << 31 | 1, 1 << 31]);
        announce(&e, false);
        assert!(!is_announced(&e));
        assert_eq!(e.presence.take(), [1 << 31 | 1, 1, 0]);
    }

    #[test]
    fn what_plays_nothing_is_no_sink_and_basic_audio_is_two_channels() {
        let mut edid = monitor();
        edid.audio = edid::Audio::default();
        assert_eq!(Sink::new(&edid), None);
        edid.audio.basic = true;
        let sink = Sink::new(&edid).unwrap();
        assert_eq!(sink.descriptor(1), 0x0701_0701);
        assert_eq!(sink.channels(), 3);
        edid.name = Some("ABCDEFGHIJKLMNOPQRSTUVWXYZ".into());
        let sink = Sink::new(&edid).unwrap();
        assert_eq!((sink.name_length, sink.name[17]), (18, 0));
    }

    #[test]
    fn speakers_become_channels() {
        let channels = |speakers| {
            let mut edid = monitor();
            edid.audio.speakers = speakers;
            Sink::new(&edid).unwrap().channels()
        };
        assert_eq!(channels(0x01), 0b0000_0011);
        // Five and one; seven and one, with the outer ones behind.
        assert_eq!(channels(0x0f), 0b0011_1111);
        assert_eq!(channels(0x4f), 0b1111_1111);
        assert_eq!(channels(0x2f), 0b1111_1111);
        // One behind: alone, and between two.
        assert_eq!(channels(0x11), 0b0001_0011);
        assert_eq!(channels(0x19), 0b0111_0011);
    }

    #[test]
    fn an_encoder_has_its_own_endpoint_if_that_has_a_pin() {
        assert_eq!(choose(4, 6, |_| true), Some(4));
        assert_eq!(choose(4, 6, |n| n != 4), Some(0));
        assert_eq!(choose(7, 6, |n| n > 1), Some(2));
        assert_eq!(choose(4, 6, |_| false), None);
        let e = Model::default();
        // The Mac Pro's, a jack; and one that goes nowhere.
        for (pin, wired) in [(0x1856_00f0, true), (0x5856_00f0, false)] {
            e.now.borrow_mut().insert(PIN, pin);
            assert_eq!(is_wired(&e), wired);
        }
    }
}
