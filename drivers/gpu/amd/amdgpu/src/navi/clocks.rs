// SPDX-License-Identifier: MIT
// Copyright 2018 Advanced Micro Devices, Inc.
// Copyright 2020 Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! The display's clocks (`dcn30_clk_mgr.c`, `dcn30_clk_mgr_smu_msg.c`,
//! `dcn20_clk_mgr.c`): the power firmware is asked, through a mailbox of the
//! display's own, for the least frequency of each, which sets the voltage
//! too; then the display's dividers are set to it.

use crate::regs::Window;

/// The display's mailbox to the power firmware.
const MESSAGE: usize = 0x5_8a28;
const ARGUMENT: usize = 0x5_89cc;
const RESPONSE: usize = 0x5_89d0;
/// `DENTIST_DISPCLK_CNTL`: the dividers of the display and pixel pipes'
/// clocks.
pub const DIVIDERS: usize = 0x490;
/// The frequency they divide.
const SOURCE_KHZ: u32 = 3_650_000;

/// The messages used.
mod message {
    pub(super) const VERSION: u32 = 0x4;
    pub(super) const LEAST: u32 = 0x9;
    pub(super) const LEVEL: u32 = 0xb;
    pub(super) const DEEP_SLEEP: u32 = 0xd;
    pub(super) const DISPLAYS: u32 = 0xe;
}

/// The clocks the power firmware is asked about, by its numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Clock {
    Memory = 2,
    /// The display hub's.
    Hub = 8,
    Display = 9,
    /// The pixel pipes'.
    Pipe = 10,
    /// The links' symbols'.
    Link = 11,
}

/// Why the clocks are not set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The power firmware's answer to a message: 0 is none.
    Message(u32, u32),
    /// It has no level for a clock.
    NoLevels(Clock),
    /// A divider did not change (the register).
    Dividers(u32),
    /// The mode is faster than the pipe.
    TooFast(u32),
}

/// One exchange with the power firmware.
fn ask<W: Window + ?Sized>(
    w: &W,
    message: u32,
    argument: u32,
    pause_us: &dyn Fn(u32),
) -> Result<u32, Error> {
    const TAKEN: u32 = 1;
    let answered = |tries: u32| {
        (0..tries)
            .map(|_| {
                let r = w.read32(RESPONSE);
                if r == 0 {
                    pause_us(10);
                }
                r
            })
            .find(|r| *r != 0)
            .unwrap_or(0)
    };
    // The one before, if any: none was ever sent after a reset.
    answered(1000);
    w.write32(RESPONSE, 0);
    w.write32(ARGUMENT, argument);
    w.write32(MESSAGE, message);
    match answered(200_000) {
        TAKEN => Ok(w.read32(ARGUMENT)),
        r => Err(Error::Message(message, r)),
    }
}

/// The highest frequency of `clock`, in MHz.
///
/// # Errors
///
/// [`Error`].
pub fn highest<W: Window + ?Sized>(
    w: &W,
    clock: Clock,
    pause_us: &dyn Fn(u32),
) -> Result<u32, Error> {
    const COUNT: u32 = 0xff;
    let of = |level: u32| ask(w, message::LEVEL, (clock as u32) << 16 | level, pause_us);
    let last = (of(COUNT)? & 0xff)
        .checked_sub(1)
        .ok_or(Error::NoLevels(clock))?;
    match of(last)? & 0xffff {
        0 => Err(Error::NoLevels(clock)),
        mhz => Ok(mhz),
    }
}

/// Asks for at least `mhz` of `clock`; what it runs at.
fn at_least<W: Window + ?Sized>(
    w: &W,
    clock: Clock,
    mhz: u32,
    pause_us: &dyn Fn(u32),
) -> Result<u32, Error> {
    let argument = (clock as u32) << 16 | mhz & 0xffff;
    ask(w, message::LEAST, argument, pause_us)
}

/// The divider's number for the highest frequency not below `khz`
/// (`dentist_get_did_from_divider`), in quarters.
fn divider(khz: u32) -> u32 {
    let quarters = 4 * SOURCE_KHZ / khz.max(1);
    match quarters {
        ..8 => 8,
        8..64 => 8 + (quarters - 8),
        64..128 => 0x40 + (quarters - 64) / 2,
        128..248 => 0x60 + (quarters - 128) / 4,
        _ => 0x7e,
    }
}

/// What the display runs at, in MHz: the power firmware's answers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Granted {
    pub memory: u32,
    pub hub: u32,
    pub display: u32,
    pub pipe: u32,
    pub link: u32,
}

/// The highest frequencies, which the modes offered go by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Most {
    pub memory: u32,
    pub hub: u32,
    pub display: u32,
    pub pipe: u32,
}

impl Most {
    /// Reads them.
    ///
    /// # Errors
    ///
    /// [`Error`].
    pub fn read<W: Window + ?Sized>(w: &W, pause_us: &dyn Fn(u32)) -> Result<Self, Error> {
        ask(w, message::VERSION, 0, pause_us)?;
        let of = |clock| highest(w, clock, pause_us);
        Ok(Self {
            memory: of(Clock::Memory)?,
            hub: of(Clock::Hub)?,
            display: of(Clock::Display)?,
            pipe: of(Clock::Pipe)?,
        })
    }

    /// The highest pixel clock, in kHz: one pipe takes one pixel a tick, and
    /// a tenth is spared for the clocks' spread and the pipe's overhead.
    #[must_use]
    pub fn pixel_khz(&self) -> u32 {
        self.display.min(self.pipe).saturating_mul(1000) / 11 * 10
    }
}

/// Sets the clocks for a mode of `pixel_khz` on a link of `link_khz`. The pipe
/// is stopped.
///
/// The memory's clock is held at its highest: the pipe is not set up to be
/// without memory for the time a change takes, 404 microseconds.
///
/// # Errors
///
/// [`Error`]; the clocks changed until then stay.
pub fn set<W: Window + ?Sized>(
    w: &W,
    most: &Most,
    pixel_khz: u32,
    link_khz: u32,
    pause_us: &dyn Fn(u32),
) -> Result<Granted, Error> {
    /// The least the reference has the display run at.
    const LEAST_KHZ: u32 = 562_000;
    const DISPLAY: (u32, u32) = (0x7f, 1 << 19);
    const PIPE: (u32, u32) = (0x7f << 24, 1 << 20);
    if pixel_khz > most.pixel_khz() {
        return Err(Error::TooFast(pixel_khz));
    }
    let khz = (pixel_khz / 10 * 11).max(LEAST_KHZ);
    let mhz = khz.div_ceil(1000);
    ask(w, message::DISPLAYS, 1, pause_us)?;
    let least = |clock, mhz| at_least(w, clock, mhz, pause_us);
    let granted = Granted {
        memory: least(Clock::Memory, most.memory)?,
        hub: least(Clock::Hub, most.hub)?,
        display: least(Clock::Display, mhz)?,
        pipe: least(Clock::Pipe, mhz)?,
        link: least(Clock::Link, link_khz.div_ceil(1000))?,
    };
    ask(w, message::DEEP_SLEEP, most.hub, pause_us)?;
    let number = divider(khz);
    for ((mask, done), value) in [(DISPLAY, number), (PIPE, number << 24)] {
        w.write32(DIVIDERS, w.read32(DIVIDERS) & !mask | value);
        let changed = (0..2000).any(|_| {
            pause_us(50);
            w.read32(DIVIDERS) & done != 0
        });
        if !changed {
            return Err(Error::Dividers(w.read32(DIVIDERS)));
        }
    }
    Ok(granted)
}

/// Says that no display is on, and lets the clocks go down.
///
/// # Errors
///
/// [`Error`].
pub fn release<W: Window + ?Sized>(w: &W, pause_us: &dyn Fn(u32)) -> Result<(), Error> {
    ask(w, message::DISPLAYS, 0, pause_us)?;
    ask(w, message::DEEP_SLEEP, 0, pause_us)?;
    for clock in [Clock::Memory, Clock::Hub] {
        // Its lowest level: the first.
        let level = (clock as u32) << 16;
        let mhz = ask(w, message::LEVEL, level, pause_us)? & 0xffff;
        at_least(w, clock, mhz, pause_us)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::RefCell;
    use std::vec::Vec;

    /// A power firmware with three levels of every clock, and dividers that
    /// change at once.
    #[derive(Default)]
    struct Firmware {
        argument: RefCell<u32>,
        response: RefCell<u32>,
        dividers: RefCell<u32>,
        log: RefCell<Vec<(u32, u32)>>,
        refuses: Option<u32>,
    }

    impl Window for Firmware {
        fn read32(&self, offset: usize) -> u32 {
            match offset {
                ARGUMENT => *self.argument.borrow(),
                RESPONSE => *self.response.borrow(),
                DIVIDERS => *self.dividers.borrow() | 1 << 19 | 1 << 20,
                _ => panic!("read of {offset:#x}"),
            }
        }
        fn write32(&self, offset: usize, value: u32) {
            match offset {
                ARGUMENT => *self.argument.borrow_mut() = value,
                RESPONSE => *self.response.borrow_mut() = value,
                DIVIDERS => *self.dividers.borrow_mut() = value,
                MESSAGE => {
                    let argument = *self.argument.borrow();
                    self.log.borrow_mut().push((value, argument));
                    if self.refuses == Some(value) {
                        *self.response.borrow_mut() = 0xff;
                        return;
                    }
                    *self.response.borrow_mut() = 1;
                    *self.argument.borrow_mut() = match (value, argument & 0xffff) {
                        (message::LEVEL, 0xff) => 0x1000_0003,
                        (message::LEVEL, level) => [100, 500, 1200][level as usize],
                        (_, mhz) => mhz,
                    };
                }
                _ => panic!("write of {offset:#x}"),
            }
        }
    }

    #[test]
    fn the_dividers_give_no_less_than_was_asked() {
        // 3,650 MHz over 6.25 and over 5.5.
        assert_eq!(divider(562_000), 8 + 25 - 8);
        assert_eq!(divider(660_000), 22);
        assert_eq!(divider(4_000_000), 8);
        for khz in (60_000..1_800_000).step_by(1777) {
            let number = divider(khz);
            let quarters = match number {
                ..0x40 => number,
                0x40..0x60 => 64 + 2 * (number - 0x40),
                0x60..0x7e => 128 + 4 * (number - 0x60),
                _ => 248,
            };
            assert!(
                u64::from(SOURCE_KHZ) * 4 / u64::from(quarters) >= u64::from(khz) || khz < 58_871
            );
        }
    }

    #[test]
    fn a_mode_asks_for_its_clocks_and_sets_both_dividers() {
        let f = Firmware::default();
        let most = Most::read(&f, &|_| {}).unwrap();
        assert_eq!((most.memory, most.pixel_khz()), (1200, 1_090_900));
        f.log.borrow_mut().clear();
        let granted = set(&f, &most, 241_500, 270_000, &|_| {}).unwrap();
        assert_eq!(
            granted,
            Granted {
                memory: 1200,
                hub: 1200,
                display: 562,
                pipe: 562,
                link: 270
            }
        );
        assert_eq!(
            f.log.borrow()[..],
            [
                (0xe, 1),
                (9, 2 << 16 | 1200),
                (9, 8 << 16 | 1200),
                (9, 9 << 16 | 562),
                (9, 10 << 16 | 562),
                (9, 11 << 16 | 270),
                (0xd, 1200),
            ]
        );
        assert_eq!(*f.dividers.borrow() & 0x7f00_007f, 25 << 24 | 25);
        assert_eq!(
            set(&f, &most, 1_200_000, 810_000, &|_| {}),
            Err(Error::TooFast(1_200_000))
        );
    }

    #[test]
    fn a_refused_message_says_which() {
        let f = Firmware {
            refuses: Some(message::LEAST),
            ..Firmware::default()
        };
        let most = Most::read(&f, &|_| {}).unwrap();
        assert_eq!(
            set(&f, &most, 241_500, 270_000, &|_| {}),
            Err(Error::Message(message::LEAST, 0xff))
        );
        // The dividers are left alone.
        assert_eq!(*f.dividers.borrow(), 0);
    }
}
