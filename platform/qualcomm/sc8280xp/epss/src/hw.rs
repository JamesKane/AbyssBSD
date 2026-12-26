// SPDX-License-Identifier: BSD-2-Clause
//! A frequency domain over its registers: the table of its steps, the vote
//! for one, and the clock it runs at.
//!
//! The only registers ever written are the votes ([`vote`]), and only with
//! the number of a step the table has. The hardware finds the step's voltage
//! itself.

use alloc::vec::Vec;

/// The domain is on, in bit 0.
pub const ENABLE: usize = 0x000;
/// The clock now: its multiplier, in bits 7:0.
pub const STATE: usize = 0x020;
/// Bit 0: each core has a vote of its own.
pub const CONTROL: usize = 0x0b0;
/// The window's length.
pub const WINDOW: usize = 0x1000;

/// The table's rows.
pub const ROWS: usize = 40;
/// The cores one domain can have.
pub const CORES: usize = 4;

/// Row `i`'s clock.
#[must_use]
pub const fn clock(i: usize) -> usize {
    0x100 + 4 * i
}
/// Row `i`'s voltage.
#[must_use]
pub const fn voltage(i: usize) -> usize {
    0x200 + 4 * i
}
/// Core `c`'s vote: the number of a row.
#[must_use]
pub const fn vote(c: usize) -> usize {
    0x320 + 4 * c
}

/// The crystal, which the multipliers multiply.
const CRYSTAL_KHZ: u32 = 19_200;
/// The clock of a row that does not run from the domain's own oscillator
/// (half of the global one's 600 MHz).
const ALTERNATE_KHZ: u32 = 300_000;

/// A domain's registers.
pub trait Registers {
    /// Reads the register at `at`.
    fn read(&self, at: usize) -> u32;
    /// Writes it.
    fn write(&self, at: usize, v: u32);
}

/// One step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    /// The clock, in kHz.
    pub khz: u32,
    /// The core voltage, in millivolts.
    pub millivolts: u32,
    /// The multiplier the hardware reports while it runs at this step.
    multiplier: u32,
}

impl Step {
    /// The clock in whole MHz, as cpufreq(4) has it.
    #[must_use]
    pub fn mhz(&self) -> i32 {
        i32::try_from(self.khz / 1000).unwrap_or(0)
    }
}

/// A domain whose table made sense.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Domain {
    /// The steps, slowest first: a step's place is its number.
    pub steps: Vec<Step>,
    /// How many votes count.
    votes: usize,
    /// The votes the firmware left.
    firmware: [u32; CORES],
}

/// Why a domain is left alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refused(pub &'static str);

impl Domain {
    /// Reads the domain of `cores` CPUs. Nothing is written.
    ///
    /// # Errors
    ///
    /// If it is off, or its table is not one of rising clocks and voltages
    /// for that many cores, each row under its own number.
    pub fn read(r: &impl Registers, cores: usize) -> Result<Self, Refused> {
        let on = r.read(ENABLE);
        if on == u32::MAX || on & 1 == 0 {
            return Err(Refused("the firmware left the domain off"));
        }
        let mut steps: Vec<Step> = Vec::new();
        let mut last = None;
        for i in 0..ROWS {
            let row = r.read(clock(i));
            // The last step fills the rest of the table.
            if last == Some(row) {
                break;
            }
            last = Some(row);
            let volt = r.read(voltage(i));
            let multiplier = row & 0xff;
            let step = Step {
                khz: if row >> 30 == 0 {
                    ALTERNATE_KHZ
                } else {
                    multiplier * CRYSTAL_KHZ
                },
                millivolts: volt & 0xfff,
                multiplier,
            };
            if usize::try_from((row >> 16) & 7) != Ok(cores) {
                return Err(Refused("a step is for another number of cores"));
            }
            if usize::try_from((volt >> 16) & 0x3f) != Ok(i) {
                return Err(Refused("a step's voltage is another's"));
            }
            let rises = steps
                .last()
                .is_none_or(|p| p.mhz() < step.mhz() && p.millivolts <= step.millivolts);
            if step.mhz() == 0 || step.millivolts == 0 || !rises {
                return Err(Refused("the steps do not rise"));
            }
            steps.push(step);
        }
        if steps.len() < 2 {
            return Err(Refused("there is nothing to choose from"));
        }
        let votes = if r.read(CONTROL) & 1 != 0 { cores } else { 1 };
        if votes > CORES {
            return Err(Refused("more cores than votes"));
        }
        let mut firmware = [0; CORES];
        for (c, v) in firmware.iter_mut().enumerate().take(votes) {
            *v = r.read(vote(c));
        }
        Ok(Self {
            steps,
            votes,
            firmware,
        })
    }

    /// Votes for the step of `mhz`, for every core. `false`, with nothing
    /// written, if there is none.
    pub fn set(&self, r: &impl Registers, mhz: i32) -> bool {
        let Some(n) = self.steps.iter().position(|s| s.mhz() == mhz) else {
            return false;
        };
        for c in 0..self.votes {
            r.write(vote(c), u32::try_from(n).unwrap_or(0));
        }
        true
    }

    /// Gives back the firmware's votes: the fastest step for one that is
    /// none.
    pub fn restore(&self, r: &impl Registers) {
        let top = self.steps.len() - 1;
        for (c, &v) in self.firmware.iter().enumerate().take(self.votes) {
            let known = usize::try_from(v).is_ok_and(|v| v <= top);
            let v = if known {
                v
            } else {
                u32::try_from(top).unwrap_or(0)
            };
            r.write(vote(c), v);
        }
    }

    /// The clock the domain runs at, in MHz, which the hardware may hold
    /// below the vote.
    pub fn current(&self, r: &impl Registers) -> Option<i32> {
        let state = r.read(STATE);
        let multiplier = state & 0xff;
        if state == u32::MAX || multiplier == 0 {
            return None;
        }
        let khz = self
            .steps
            .iter()
            .find(|s| s.multiplier == multiplier)
            .map_or(multiplier * CRYSTAL_KHZ, |s| s.khz);
        i32::try_from(khz / 1000).ok()
    }
}
