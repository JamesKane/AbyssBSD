// SPDX-License-Identifier: MIT
// Copyright 2012-15 Advanced Micro Devices, Inc.
// Copyright 2020 Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! Sound on a `DisplayPort` output of display core next 3.0: the endpoint's
//! clock, the formatter that makes packets of its samples (`dcn30_afmt.c`),
//! and sending them between the pixels (`dcn30_dio_stream_encoder.c`). In the
//! order of `dce110_enable_audio_stream` and `dce110_disable_audio_stream`.

use super::pipe::RATIO_KHZ;
use crate::regs::Window;
use crate::sound::{self, Endpoint, Sink};

/// From one encoder's registers to the next's, and one endpoint's.
const ENCODER_STRIDE: usize = 0x400;
const ENDPOINT_STRIDE: usize = 0x18;
/// Endpoints, one for each encoder.
const ENDPOINTS: u8 = 6;

/// The first endpoint's index and data registers.
const ENDPOINT_INDEX: usize = 0xe118;
const ENDPOINT_DATA: usize = 0xe11c;
/// What the whole codec says of itself: its rates, and its power states.
const CODEC_RATES: usize = 0xe32c;
const CODEC_POWER: usize = 0xe334;
/// Which clock the endpoints have, and the second one's ratio.
const CLOCK_SOURCE: usize = 0x5ac;
const CLOCK_PHASE: usize = 0x5b8;
const CLOCK_MODULE: usize = 0x5bc;

/// The first encoder's registers.
mod encoder {
    pub(super) const CHANNELS: usize = 0x1_54d4;
    pub(super) const STATUS_BITS: usize = 0x1_54e0;
    pub(super) const STATUS: usize = 0x1_5504;
    pub(super) const PACKETS: usize = 0x1_5508;
    pub(super) const DESCRIPTION: usize = 0x1_550c;
    pub(super) const SOURCE: usize = 0x1_5514;
    pub(super) const MEMORY: usize = 0x1_551c;
    pub(super) const CLOCK: usize = 0x1_55bc;
    pub(super) const SENDING: usize = 0x1_57ac;
    pub(super) const N: usize = 0x1_57c4;
    pub(super) const N_USED: usize = 0x1_57c8;
    pub(super) const M_USED: usize = 0x1_57d0;
    pub(super) const TIMESTAMPS: usize = 0x1_57d4;
}

/// Bits of `PACKETS`.
const SAMPLES: u32 = 1;
const STATUS_UPDATE: u32 = 1 << 26;
/// Bits of `SENDING` (`DP_SEC_CNTL`): anything at all; the samples, their time
/// stamps, and what describes them; copy management.
const ANYTHING: u32 = 1;
const SOUND: u32 = 1 << 4 | 1 << 8 | 1 << 12;
const COPY_MANAGEMENT: u32 = 1 << 16;

struct At<'a, W: Window + ?Sized>(&'a W, u8);

impl<W: Window + ?Sized> Endpoint for At<'_, W> {
    fn read(&self, register: u32) -> u32 {
        let stride = ENDPOINT_STRIDE * usize::from(self.1);
        self.0.write32(ENDPOINT_INDEX + stride, register);
        self.0.read32(ENDPOINT_DATA + stride)
    }
    fn write(&self, register: u32, value: u32) {
        let stride = ENDPOINT_STRIDE * usize::from(self.1);
        self.0.write32(ENDPOINT_INDEX + stride, register);
        self.0.write32(ENDPOINT_DATA + stride, value);
    }
}

/// The sound of an encoder.
pub(super) struct Sound<'a, W: Window + ?Sized> {
    pub(super) registers: &'a W,
    pub(super) encoder: u8,
    pub(super) pause_us: &'a dyn Fn(u32),
}

impl<W: Window + ?Sized> Sound<'_, W> {
    fn at(&self, register: usize) -> usize {
        register + ENCODER_STRIDE * usize::from(self.encoder)
    }

    fn get(&self, register: usize) -> u32 {
        self.registers.read32(self.at(register))
    }

    /// Replaces the bits of `mask` in the register at `at`.
    fn update(&self, at: usize, mask: u32, value: u32) {
        let old = self.registers.read32(at);
        self.registers.write32(at, old & !mask | value);
    }

    fn change(&self, register: usize, mask: u32, value: u32) {
        self.update(self.at(register), mask, value);
    }

    /// The endpoint whose samples the encoder takes.
    fn endpoint(&self) -> At<'_, W> {
        let number = self.get(encoder::SOURCE) & 7;
        At(self.registers, u8::try_from(number).unwrap_or(0))
    }

    /// Whether samples are sent.
    pub(super) fn is_on(&self) -> bool {
        self.get(encoder::SENDING) & SOUND != 0
    }

    /// Before the stream of pixels starts: which endpoint, what it says of
    /// `sink`, and its clock. `false` if no endpoint has a pin.
    pub(super) fn prepare(&self, sink: &Sink) -> bool {
        const CHANNELS: u32 = 0xff << 8;
        const FORCED_OFF: u32 = 3 << 4;
        let w = self.registers;
        let wired = |n| sound::is_wired(&At(w, n));
        let Some(number) = sound::choose(self.encoder, ENDPOINTS, wired) else {
            return false;
        };
        self.describe_codec();
        w.write32(self.at(encoder::SOURCE), number.into());
        self.change(encoder::CHANNELS, CHANNELS, sink.channels() << 8);
        self.change(encoder::MEMORY, FORCED_OFF, 0);
        sound::describe(&At(w, number), sink);
        self.start_clock();
        true
    }

    /// What the sound driver reads of the codec as a whole
    /// (`dce_aud_hw_init`).
    fn describe_codec(&self) {
        const RATES: u32 = 0xfff;
        /// 32, 44.1 and 48 kHz.
        const COMMON: u32 = 0x70;
        /// It can stop its clock, and be put to sleep and woken as wanted.
        const SLEEPS: u32 = 3 << 30;
        let first = At(self.registers, 0);
        let was = first.read(sound::PRESENCE);
        first.write(sound::PRESENCE, was | 1);
        self.update(CODEC_RATES, RATES, COMMON);
        self.update(CODEC_POWER, SLEEPS, SLEEPS);
        first.write(sound::PRESENCE, was & !1);
    }

    /// 24 MHz from the links' reference clock (`dce_aud_wall_dto_setup`).
    fn start_clock(&self) {
        const WHICH: u32 = 3 << 4;
        const SECOND: u32 = 1 << 4;
        const TIMES_512: u32 = 1 << 20;
        /// Both are in units of 100 Hz.
        const WANTED: u32 = 240_000;
        self.update(CLOCK_SOURCE, WHICH, SECOND);
        self.registers.write32(CLOCK_MODULE, RATIO_KHZ * 10);
        self.registers.write32(CLOCK_PHASE, WANTED);
        self.update(CLOCK_SOURCE, TIMES_512, TIMES_512);
    }

    /// Once pixels are sent, after [`Self::prepare`]: tells the sound driver
    /// of the monitor and sends what it plays. Whether the encoder's clock for
    /// it runs.
    pub(super) fn start(&self) -> bool {
        const N: u32 = 0x8000;
        const WHOLE: u32 = 0xff_ffff;
        const BY_ITSELF: u32 = 1;
        /// The layout, and how the samples' rate is told, are not ours to say.
        const OVERRIDES: u32 = 1 | 1 << 28;
        const UPDATE: u32 = 1 << 7;
        const ACCURACY: u32 = 3 << 28;
        const CLOCK: u32 = 1;
        const CLOCK_RUNS: u32 = 1 << 8;
        sound::announce(&self.endpoint(), true);

        self.change(encoder::CLOCK, CLOCK, CLOCK);
        let runs = (0..100).any(|_| {
            self.get(encoder::CLOCK) & CLOCK_RUNS != 0 || {
                (self.pause_us)(10);
                false
            }
        });
        self.change(encoder::N, WHOLE, N);
        self.change(encoder::TIMESTAMPS, BY_ITSELF, BY_ITSELF);
        self.change(encoder::PACKETS, STATUS_UPDATE, STATUS_UPDATE);
        self.change(encoder::CHANNELS, OVERRIDES, 0);
        self.change(encoder::DESCRIPTION, UPDATE, UPDATE);
        self.change(encoder::STATUS_BITS, ACCURACY, 0);
        self.change(encoder::SENDING, SOUND, SOUND);
        self.change(encoder::SENDING, ANYTHING, ANYTHING);
        self.change(encoder::PACKETS, SAMPLES, SAMPLES);
        runs
    }

    /// Before the pixels stop, or when the monitor is gone. Nothing is written
    /// if no sound is on.
    pub(super) fn stop(&self) {
        if !self.is_on() {
            return;
        }
        self.change(encoder::PACKETS, SAMPLES, 0);
        self.change(encoder::SENDING, SOUND | COPY_MANAGEMENT | ANYTHING, 0);
        // Other packets go on.
        if self.get(encoder::SENDING) != 0 {
            self.change(encoder::SENDING, ANYTHING, ANYTHING);
        }
        self.change(encoder::CLOCK, 1, 0);
        sound::announce(&self.endpoint(), false);
    }

    /// What it does, for a report. `M_USED` to `N_USED` is as 512 times the
    /// samples' rate to the link's clock.
    pub(super) fn state(&self) -> [(&'static str, u32); 11] {
        let e = self.endpoint();
        [
            ("sending", self.get(encoder::SENDING)),
            ("packets", self.get(encoder::PACKETS)),
            ("status", self.get(encoder::STATUS)),
            ("clock", self.get(encoder::CLOCK)),
            ("m", self.get(encoder::M_USED)),
            ("n", self.get(encoder::N_USED)),
            ("endpoint", e.1.into()),
            ("pin", e.read(sound::PIN)),
            ("presence", e.read(sound::PRESENCE)),
            ("speakers", e.read(sound::SPEAKERS)),
            ("linear", e.read(sound::DESCRIPTORS)),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::RefCell;
    use std::collections::BTreeMap;

    /// Registers that keep what is written, and endpoints behind theirs.
    #[derive(Default)]
    struct Card {
        plain: RefCell<BTreeMap<usize, u32>>,
        endpoints: RefCell<BTreeMap<(usize, u32), u32>>,
    }

    impl Card {
        fn get(&self, at: usize) -> u32 {
            self.plain.borrow().get(&at).copied().unwrap_or(0)
        }
        fn endpoint(&self, number: usize, register: u32) -> u32 {
            let all = self.endpoints.borrow();
            all.get(&(number, register)).copied().unwrap_or(0)
        }
        /// The endpoint whose data register is at `at`.
        fn data(at: usize) -> Option<usize> {
            let from = at.checked_sub(ENDPOINT_DATA)?;
            (from.is_multiple_of(0x18) && from < 6 * 0x18).then_some(from / 0x18)
        }
    }

    impl Window for Card {
        fn read32(&self, at: usize) -> u32 {
            match Self::data(at) {
                Some(n) => self.endpoint(n, self.get(at - 4)),
                None => self.get(at),
            }
        }
        fn write32(&self, at: usize, value: u32) {
            if let Some(n) = Self::data(at) {
                let register = self.get(at - 4);
                self.endpoints.borrow_mut().insert((n, register), value);
                return;
            }
            // The encoder's clock runs when it is turned on.
            let value = match at {
                0x1_65bc => value & 1 | (value & 1) << 8,
                _ => value,
            };
            self.plain.borrow_mut().insert(at, value);
        }
    }

    fn fifth(card: &Card) -> Sound<'_, Card> {
        Sound {
            registers: card,
            encoder: 4,
            pause_us: &|_| {},
        }
    }

    #[test]
    fn a_monitor_that_plays_has_sound_with_the_picture() {
        let card = Card::default();
        // A packet that is not ours, and a forced bit.
        card.write32(0x1_67ac, 1 << 20);
        card.write32(0x1_651c, 3 << 4);
        let sink = Sink::new(&crate::sound::tests::monitor()).unwrap();
        let sound = fifth(&card);
        assert!(sound.prepare(&sink) && !sound.is_on());
        // The fifth encoder takes the fifth endpoint, in two channels.
        assert_eq!(card.get(0x1_6514), 4);
        assert_eq!(card.get(0x1_64d4), 0x300);
        assert_eq!(card.get(0x1_651c), 0);
        assert_eq!(card.endpoint(4, 0x28), 0x0707_0701);
        assert_eq!(card.endpoint(4, 0x54), 0, "not announced yet");
        // 24 MHz of 730 MHz.
        assert_eq!((card.get(0x5b8), card.get(0x5bc)), (240_000, 7_300_000));
        assert_eq!(card.get(0x5ac), 1 << 4 | 1 << 20);
        assert_eq!((card.get(0xe32c), card.get(0xe334)), (0x70, 0xc000_0000));

        assert!(sound.start() && sound.is_on());
        assert_eq!(card.endpoint(4, 0x54), 1 << 31);
        assert_eq!(card.get(0x1_67ac), 1 << 20 | 0x1111);
        assert_eq!((card.get(0x1_67c4), card.get(0x1_67d4)), (0x8000, 1));
        assert_eq!(card.get(0x1_6508), 1 << 26 | 1);
        assert_eq!(card.get(0x1_650c), 1 << 7);

        sound.stop();
        assert!(!sound.is_on());
        assert_eq!(card.endpoint(4, 0x54), 0);
        assert_eq!(card.get(0x1_67ac), 1 << 20 | 1, "the other packet goes on");
        assert_eq!(card.get(0x1_65bc), 0);
    }

    #[test]
    fn stopping_what_is_off_writes_nothing() {
        let card = Card::default();
        fifth(&card).stop();
        assert!(card.plain.borrow().is_empty());
    }

    #[test]
    fn without_a_pin_there_is_no_sound() {
        let card = Card::default();
        for n in 0..6 {
            card.endpoints.borrow_mut().insert((n, 0x56), 1 << 30);
        }
        let sink = Sink::new(&crate::sound::tests::monitor()).unwrap();
        assert!(!fifth(&card).prepare(&sink));
        assert_eq!(card.get(0x5b8), 0);
        // Another's is taken if its own has none.
        card.endpoints.borrow_mut().insert((2, 0x56), 0x1856_00f0);
        assert!(fifth(&card).prepare(&sink));
        assert_eq!(card.get(0x1_6514), 2);
    }
}
