// SPDX-License-Identifier: MIT
// Copyright 2015 Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! Sound on a `DisplayPort` output of a D700: the endpoint, its clock, and
//! the packets of its samples (`dce_v6_0_afmt_setmode`). The picture runs
//! before it starts and after it ends.
//!
//! The clock is 24 MHz, as a ratio of the links' reference clock. The
//! reference takes the video BIOS's display engine clock for that one, raised
//! to 600 MHz or more; here it is another (about 499 MHz), which the pixel
//! clock's own ratio tells: the video BIOS set that up from it.

use super::survey::DISPLAY_OFFSETS;
use crate::regs::Window;
use crate::sound::{self, Endpoint, Sink};

/// Dword indices. The first endpoint's index and data registers, and where
/// each endpoint's are from them, as `dce_6_0_d.h` has them. (The reference's
/// `pin_offsets` is one short for the last.)
const ENDPOINT_INDEX: u32 = 0x1780;
const ENDPOINT_DATA: u32 = 0x1781;
const ENDPOINTS: [u32; 6] = [0, 0x6, 0xc, 0x12, 0x18, 0x1e];
/// Which clock the endpoints have, and the second one's ratio.
const CLOCK_SOURCE: u32 = 0x16b;
const CLOCK_PHASE: u32 = 0x170;
const CLOCK_MODULE: u32 = 0x171;
/// The two halves of the first controller's pixel clock's ratio
/// (`DP_DTO0_PHASE`, `DP_DTO0_MODULO`); each controller's are four on.
const PIXEL_PHASE: u32 = 0x141;
const PIXEL_MODULO: u32 = 0x142;

/// The first encoder's registers.
mod encoder {
    pub(super) const CHANNELS: u32 = 0x1c17;
    /// The channels' numbers: the left one's, the right one's, the others'.
    pub(super) const NUMBERS: [u32; 3] = [0x1c41, 0x1c42, 0x1c48];
    pub(super) const STATUS: u32 = 0x1c4a;
    pub(super) const PACKETS: u32 = 0x1c4b;
    pub(super) const DESCRIPTION: u32 = 0x1c4d;
    pub(super) const SOURCE: u32 = 0x1c4f;
    pub(super) const SENDING: u32 = 0x1ca0;
    pub(super) const N: u32 = 0x1ca5;
    pub(super) const N_USED: u32 = 0x1ca6;
    pub(super) const M_USED: u32 = 0x1ca8;
    pub(super) const TIMESTAMPS: u32 = 0x1ca9;
}

const SAMPLES: u32 = 1;
/// Bits of `SENDING` (`DP_SEC_CNTL`): anything at all; the samples, their time
/// stamps, and what describes them.
const ANYTHING: u32 = 1;
const SOUND: u32 = 1 << 4 | 1 << 8 | 1 << 12;

struct At<'a>(&'a dyn Window, u32);

impl Endpoint for At<'_> {
    fn read(&self, register: u32) -> u32 {
        self.0
            .write32((ENDPOINT_INDEX + self.1) as usize * 4, register);
        self.0.read32((ENDPOINT_DATA + self.1) as usize * 4)
    }
    fn write(&self, register: u32, value: u32) {
        const WRITE: u32 = 1 << 8;
        self.0
            .write32((ENDPOINT_INDEX + self.1) as usize * 4, register | WRITE);
        self.0.write32((ENDPOINT_DATA + self.1) as usize * 4, value);
    }
}

/// The links' reference clock in kHz, by the ratio that has controller
/// `controller` show `pixel_khz`. `None` if it says no such clock.
pub fn reference_khz(registers: &dyn Window, controller: u8, pixel_khz: u32) -> Option<u32> {
    /// Around the 500 MHz it is.
    const LIKELY: core::ops::RangeInclusive<u64> = 400_000..=700_000;
    let at = |first: u32| registers.read32((first + 4 * u32::from(controller)) as usize * 4);
    let (phase, modulo) = (at(PIXEL_PHASE), at(PIXEL_MODULO));
    let khz = (u64::from(pixel_khz) * u64::from(modulo)).checked_div(phase.into())?;
    u32::try_from(khz).ok().filter(|_| LIKELY.contains(&khz))
}

/// The sound of an encoder.
#[allow(missing_debug_implementations, reason = "it holds a register window")]
pub struct Sound<'a> {
    registers: &'a dyn Window,
    offset: u32,
    encoder: u8,
}

impl<'a> Sound<'a> {
    /// `None` for an encoder there is not.
    #[must_use]
    pub fn new(registers: &'a dyn Window, encoder: u8) -> Option<Self> {
        Some(Self {
            registers,
            offset: *DISPLAY_OFFSETS.get(usize::from(encoder))?,
            encoder,
        })
    }

    fn get(&self, register: u32) -> u32 {
        self.registers.read32((register + self.offset) as usize * 4)
    }

    fn put(&self, register: u32, value: u32) {
        self.registers
            .write32((register + self.offset) as usize * 4, value);
    }

    /// Replaces the bits of `mask` in one of the encoder's registers.
    fn change(&self, register: u32, mask: u32, value: u32) {
        self.put(register, self.get(register) & !mask | value);
    }

    fn endpoint(&self) -> At<'a> {
        let number = (self.get(encoder::SOURCE) & 7) as usize;
        At(self.registers, ENDPOINTS.get(number).copied().unwrap_or(0))
    }

    /// Whether samples are sent.
    #[must_use]
    pub fn is_on(&self) -> bool {
        self.get(encoder::SENDING) & SOUND != 0
    }

    /// Lets sound for `sink` through: the encoder sends the picture of
    /// `controller`, from the links' clock of `reference` kHz. `false`, and
    /// nothing is on, if no endpoint has a pin.
    pub fn start(&self, sink: &Sink, controller: u8, reference: u32) -> bool {
        const NUMBER: u32 = 0xf << 20;
        const ALL_CHANNELS: u32 = 0xff << 8;
        const EMPTY_WHEN_OFF: u32 = 1 << 11;
        const STATUS_UPDATE: u32 = 1 << 26;
        const UPDATE: u32 = 1 << 7;
        const N: u32 = 0x8000;
        let w = self.registers;
        let endpoint = |n: u8| ENDPOINTS.get(usize::from(n)).map(|offset| At(w, *offset));
        let wired = |n| endpoint(n).is_some_and(|e| sound::is_wired(&e));
        let chosen = sound::choose(self.encoder, 6, wired);
        for offset in ENDPOINTS {
            // One picture, one monitor; and not while its data changes.
            let e = At(w, offset);
            if sound::is_announced(&e) {
                sound::announce(&e, false);
            }
        }
        let Some((number, e)) = chosen.and_then(|n| Some((n, endpoint(n)?))) else {
            return false;
        };
        sound::describe(&e, sink);
        self.start_clock(controller, reference);

        self.change(encoder::DESCRIPTION, UPDATE, UPDATE);
        let [left, right, others] = encoder::NUMBERS;
        self.change(left, NUMBER, 1 << 20);
        self.change(right, NUMBER, 2 << 20);
        self.change(others, 0xff_ffff, 0x87_6543);
        self.change(encoder::CHANNELS, ALL_CHANNELS, ALL_CHANNELS);
        let packets = EMPTY_WHEN_OFF | STATUS_UPDATE;
        self.change(encoder::PACKETS, packets, packets);
        self.change(encoder::SOURCE, 7, number.into());

        self.change(encoder::PACKETS, SAMPLES, SAMPLES);
        self.change(encoder::N, 0xff_ffff, N);
        // It finds the other half by itself.
        self.change(encoder::TIMESTAMPS, 1, 1);
        self.change(encoder::SENDING, SOUND | ANYTHING, SOUND | ANYTHING);
        sound::announce(&e, true);
        true
    }

    /// `dce_v6_0_audio_set_dto`: the source first, or there is no sound.
    fn start_clock(&self, controller: u8, reference: u32) {
        const CONTROLLER: u32 = 7;
        const SECOND: u32 = 1 << 4;
        /// Both are in units of 100 Hz.
        const WANTED: u32 = 240_000;
        let w = self.registers;
        let source = CLOCK_SOURCE as usize * 4;
        let old = w.read32(source) & !(CONTROLLER | SECOND);
        w.write32(source, old | u32::from(controller) & CONTROLLER | SECOND);
        w.write32(CLOCK_PHASE as usize * 4, WANTED);
        w.write32(CLOCK_MODULE as usize * 4, reference * 10);
    }

    /// Ends it. Nothing is written if it is off.
    pub fn stop(&self) {
        if !self.is_on() {
            return;
        }
        sound::announce(&self.endpoint(), false);
        self.change(encoder::PACKETS, SAMPLES, 0);
        self.put(encoder::SENDING, 0);
    }

    /// What it does, for a report. `m` to `n` is as 512 times the samples'
    /// rate to the link's clock.
    #[must_use]
    pub fn state(&self) -> [(&'static str, u32); 12] {
        let e = self.endpoint();
        let plain = |r: u32| self.registers.read32(r as usize * 4);
        [
            ("sending", self.get(encoder::SENDING)),
            ("packets", self.get(encoder::PACKETS)),
            ("status", self.get(encoder::STATUS)),
            ("m", self.get(encoder::M_USED)),
            ("n", self.get(encoder::N_USED)),
            ("phase", plain(CLOCK_PHASE)),
            ("module", plain(CLOCK_MODULE)),
            ("endpoint", self.get(encoder::SOURCE)),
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
    struct Gpu {
        plain: RefCell<BTreeMap<u32, u32>>,
        endpoints: RefCell<BTreeMap<(u32, u32), u32>>,
    }

    impl Gpu {
        fn get(&self, index: u32) -> u32 {
            self.plain.borrow().get(&index).copied().unwrap_or(0)
        }
        fn endpoint(&self, offset: u32, register: u32) -> u32 {
            let all = self.endpoints.borrow();
            all.get(&(offset, register)).copied().unwrap_or(0)
        }
        fn data(index: u32) -> Option<u32> {
            let offset = index.checked_sub(ENDPOINT_DATA)?;
            ENDPOINTS.contains(&offset).then_some(offset)
        }
    }

    impl Window for Gpu {
        fn read32(&self, at: usize) -> u32 {
            let index = u32::try_from(at / 4).unwrap();
            match Self::data(index) {
                Some(offset) => self.endpoint(offset, self.get(index - 1) & 0xff),
                None => self.get(index),
            }
        }
        fn write32(&self, at: usize, value: u32) {
            let index = u32::try_from(at / 4).unwrap();
            if let Some(offset) = Self::data(index) {
                let register = self.get(index - 1);
                assert_ne!(register & 0x100, 0, "a write that says so");
                let key = (offset, register & 0xff);
                self.endpoints.borrow_mut().insert(key, value);
                return;
            }
            self.plain.borrow_mut().insert(index, value);
        }
    }

    #[test]
    fn the_macs_links_have_a_clock_of_their_own() {
        let gpu = Gpu::default();
        // The Mac Pro's fifth controller, at 241.5 MHz.
        gpu.write32(0x151 * 4, 0x47f8_fce0);
        gpu.write32(0x152 * 4, 0x94ba_7e50);
        assert_eq!(reference_khz(&gpu, 4, 241_500), Some(499_050));
        // A controller that shows nothing, and a ratio that is none of it.
        assert_eq!(reference_khz(&gpu, 0, 241_500), None);
        assert_eq!(reference_khz(&gpu, 4, 24_150), None);
    }

    #[test]
    fn a_monitor_that_plays_has_sound() {
        let gpu = Gpu::default();
        // The firmware left another endpoint on.
        gpu.endpoints.borrow_mut().insert((0, 0x54), 1 << 31);
        let sink = Sink::new(&crate::sound::tests::monitor()).unwrap();
        let sound = Sound::new(&gpu, 1).unwrap();
        // And a packet of its own, which is no sound.
        gpu.write32(0x1fa0 * 4, 1 | 1 << 20);
        assert!(!sound.is_on());
        assert!(sound.start(&sink, 4, 499_050) && sound.is_on());
        assert_eq!(gpu.endpoint(0, 0x54), 0);
        assert_eq!(gpu.endpoint(6, 0x54), 1 << 31);
        assert_eq!(gpu.endpoint(6, 0x25), 1 << 17 | 1);
        assert_eq!(gpu.endpoint(6, 0x28), 0x0707_0701);
        // The fifth controller's; 24 MHz of 499.05 MHz.
        assert_eq!(gpu.get(0x16b), 4 | 1 << 4);
        assert_eq!((gpu.get(0x170), gpu.get(0x171)), (240_000, 4_990_500));
        // The second encoder's registers.
        assert_eq!(gpu.get(0x1f4f), 1);
        assert_eq!(gpu.get(0x1fa0), 0x1111 | 1 << 20);
        assert_eq!((gpu.get(0x1fa5), gpu.get(0x1fa9)), (0x8000, 1));
        assert_eq!(gpu.get(0x1f4b), 1 << 26 | 1 << 11 | 1);
        assert_eq!(gpu.get(0x1f48), 0x87_6543);

        sound.stop();
        assert!(!sound.is_on());
        assert_eq!(gpu.endpoint(6, 0x54), 0);
        assert_eq!(gpu.get(0x1f4b) & 1, 0);
    }

    #[test]
    fn stopping_what_is_off_writes_nothing() {
        let gpu = Gpu::default();
        Sound::new(&gpu, 5).unwrap().stop();
        assert!(gpu.plain.borrow().is_empty());
        assert!(Sound::new(&gpu, 6).is_none());
    }
}
