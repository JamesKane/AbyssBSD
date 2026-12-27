// SPDX-License-Identifier: BSD-2-Clause
//! The WCD9385's own registers (specification 05 §7): its settings, and its headphone amplifiers.
//! They are on the recording block's link; the samples come over the playback block's.
//!
//! The values and the waits are those of a system that played. What single bits do is known for
//! few of them.

use qcom_spf::gpr::Error;
use qcom_spf::resource::Resource;

use crate::blocks::{Io, Powered, Trouble};
use crate::soundwire::Link;

/// A register, its value, and how long the chip needs then, in microseconds.
type Step = (u16, u8, u32);

/// A pause in the settings, and the ones that follow a switch of an amplifier.
const PAUSE: u32 = 600;

/// Written once.
const SETTINGS: [Step; 54] = [
    (0x3001, 0x80, 0),
    (0x3008, 0x02, 0),
    (0x3009, 0x00, 0),
    (0x300f, 0x0a, 0),
    (0x3014, 0x8d, 0),
    (0x3015, 0xb9, 0),
    (0x301a, 0x18, 0),
    (0x301b, 0x30, 0),
    (BUTTON, 0x48, 0),
    (0x301d, 0xa0, 0),
    (0x301e, 0xa0, 0),
    (0x301f, 0xa0, 0),
    (0x3020, 0xa0, 0),
    (0x3021, 0xa0, 0),
    (0x3029, 0x85, 0),
    (0x306b, 0xfa, 0),
    (0x306e, 0xfa, PAUSE),
    (0x3071, 0xfa, 0),
    (0x3074, 0xfa, 0),
    (0x308f, 0xfa, 0),
    (0x3099, 0x02, 0),
    (0x30a5, 0xeb, 0),
    (0x30d3, 0xaf, 0),
    (0x30d6, 0xaf, 0),
    (0x30d9, 0x19, 0),
    (0x30dd, 0xa8, 0),
    (0x30e2, 0xd9, 0),
    (0x3103, 0xde, 0),
    (0x3120, 0x82, 0),
    (0x3121, 0x06, PAUSE),
    (0x3122, 0xe6, 0),
    (0x3128, 0x10, 0),
    (0x312a, 0x00, 0),
    (0x3132, 0x00, 0),
    (0x3133, 0x82, 0),
    (0x3140, 0x95, 0),
    (0x3141, 0x95, 0),
    (0x31b1, 0x08, 0),
    (0x31df, 0x08, 0),
    (0x31e1, 0x14, 0),
    (0x3408, 0x10, 0),
    (0x3409, 0xf3, 0),
    (0x340d, 0xbc, PAUSE),
    (0x340e, 0xbc, 0),
    (0x340f, 0xbc, 0),
    (0x3417, 0x1f, 0),
    (HEADPHONE_GAIN, 0x0c, 0),
    (0x345b, 0x06, 0),
    (0x346b, 0x4c, 0),
    (0x34d0, 0x55, 0),
    (0x34d1, 0x44, 0),
    (0x34d2, 0x11, 0),
    (0x34d3, 0x00, 0),
    (0x34d4, 0x00, 0),
];

/// Two that [`Chip::set_up`] reads back.
const BUTTON: u16 = 0x301c;
const HEADPHONE_GAIN: u16 = 0x344e;

/// The headphones' amplifiers on.
const ON: [Step; 25] = [
    (0x3408, 0x11, 0),
    (0x3008, 0x03, 0),
    (0x3408, 0x13, 0),
    (0x3136, 0x82, 0),
    (0x3008, 0x01, 0),
    (0x3008, 0x05, 0),
    (0x30a8, 0x8f, 0),
    (0x30af, 0xb0, 0),
    (0x3098, 0x1c, 0),
    (0x3008, 0x45, 0),
    (0x30af, 0xf0, 700),
    (0x3008, 0x4d, 0),
    (0x3008, 0xcd, 600),
    (0x3098, 0x3a, 600),
    (0x3009, 0x08, 0),
    (0x3009, 0x28, 0),
    (0x3465, 0x03, 0),
    (0x30af, 0xb0, 0),
    (0x3098, 0x1c, 0),
    (0x3009, 0x38, 0),
    (0x3466, 0x03, 0),
    (0x3009, 0xf8, 21_000),
    (0x3008, 0xcf, 0),
    (0x346c, 0xdf, 0),
    (0x346c, 0x9f, 0),
];

/// And off.
const OFF: [Step; 20] = [
    (0x346c, 0xbf, 22_000),
    (0x3009, 0x78, 0),
    (0x346c, 0xff, 22_000),
    (0x3009, 0x38, 23_000),
    (0x3009, 0x18, 0),
    (0x3465, 0x00, 0),
    (0x3009, 0x10, 0),
    (0x3008, 0xcb, 0),
    (0x30a8, 0x7f, 0),
    (0x3008, 0xc3, 0),
    (0x3009, 0x00, 0),
    (0x3466, 0x00, 0),
    (0x3008, 0x83, 0),
    (0x30af, 0xf0, 600),
    (0x3008, 0x03, 600),
    (0x3098, 0x3a, 600),
    (0x3136, 0x81, 0),
    (0x3008, 0x02, 0),
    (0x3408, 0x11, 0),
    (0x3408, 0x10, 0),
];

/// The jack: what is watched for, whether it is empty, and that the switch in it moved.
const JACK: u16 = 0x3014;
const WATCH_INSERTION: u8 = 1 << 5;
const JACK_STATE: u16 = 0x3019;
const EMPTY: u8 = 1 << 4;
const NEWS: u16 = 0x346e;
const NEWS_CLEAR: u16 = 0x3471;
const MOVED: u8 = 1 << 4;

/// The chip, its settings made.
#[derive(Debug)]
pub struct Chip<'a, I> {
    hw: &'a Powered<I>,
    registers: Link<'a, I>,
    samples: Link<'a, I>,
}

impl<'a, I: Io> Chip<'a, I> {
    /// Makes the settings, once, through `registers`, the recording block's link. `samples` is
    /// the playback block's.
    pub fn set_up(
        hw: &'a Powered<I>,
        registers: Link<'a, I>,
        samples: Link<'a, I>,
    ) -> Result<Self, Trouble> {
        let chip = Self {
            hw,
            registers,
            samples,
        };
        chip.steps(&SETTINGS)?;
        chip.registers.settle(PAUSE.into())?;
        // Nothing else tells that the writes arrive.
        for (at, want) in [(BUTTON, 0x48), (HEADPHONE_GAIN, 0x0c)] {
            let is = chip.registers.read(at)?;
            if is != want {
                return Err(Trouble::NotKept(at, is));
            }
        }
        Ok(chip)
    }

    fn steps(&self, steps: &[Step]) -> Result<(), Trouble> {
        for &(at, v, wait) in steps {
            self.registers.write(at, v)?;
            if wait > 0 {
                self.registers.settle(wait.into())?;
            }
        }
        Ok(())
    }

    /// Whether something is in the jack. The chip is told to watch for the opposite.
    pub fn plugged(&self) -> Result<bool, Trouble> {
        let link = &self.registers;
        let news = link.read(NEWS)?;
        let empty = link.read(JACK_STATE)? & EMPTY != 0;
        let watch = link.read(JACK)?;
        if news & MOVED != 0 {
            link.write(NEWS_CLEAR, MOVED)?;
            link.write(NEWS_CLEAR, 0)?;
        }
        let other = if empty { WATCH_INSERTION } else { 0 };
        link.write(JACK, watch & !WATCH_INSERTION | other)?;
        Ok(!empty)
    }

    /// Stops the links and the clocks, the headphones being off. The chip then asks for the clock
    /// when the jack changes; `quiet` is called once such a request counts, as the line also moves
    /// while the clock stops.
    pub fn sleep(
        &self,
        quiet: impl FnOnce(),
        release: impl FnMut(Resource) -> Result<(), Error>,
    ) -> Result<(), Trouble> {
        self.samples.stop()?;
        self.registers.stop()?;
        quiet();
        self.hw.stop_clocks(release)
    }

    /// Starts them again.
    pub fn wake(&self, request: impl FnMut(Resource) -> Result<(), Error>) -> Result<(), Trouble> {
        self.hw.restart_clocks(request)?;
        self.registers.restart()?;
        self.samples.restart()
    }

    /// Opens the way from the DSP's samples to the jack.
    pub fn headphones_on(&self) -> Result<(), Trouble> {
        self.hw.paths_on()?;
        self.samples.ports_on()?;
        self.steps(&ON)
    }

    /// Closes it. A part that fails does not keep the rest on: the first failure is told.
    pub fn headphones_off(&self) -> Result<(), Trouble> {
        let chip = self.steps(&OFF);
        let ports = self.samples.ports_off();
        chip.and(ports).and(self.hw.paths_off())
    }
}
