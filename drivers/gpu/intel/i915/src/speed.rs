// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! The engines' clock follows their load (`intel_rps.c`, `intel_llc.c`): by
//! itself it stays at its slowest. Speeds are in the hardware's steps of
//! 50/3 MHz.

use crate::mailbox::{self, Error};
use crate::{Registers, Write};

const REQUEST: u32 = 0xa008;
const VIDEO: u32 = 0xa00c;
const STATUS: u32 = 0xa01c;
const CONTROL: u32 = 0xa024;
const UP_THRESHOLD: u32 = 0xa02c;
const DOWN_THRESHOLD: u32 = 0xa030;
const UP_INTERVAL: u32 = 0xa068;
const DOWN_INTERVAL: u32 = 0xa06c;
const HYSTERESIS: u32 = 0xa070;
const LIMITS: u32 = 0x14_5998;

/// The mailbox's commands: which speed does the most for its power, and how
/// fast the ring to memory is to be at a speed of ours.
const EFFICIENT: u32 = 0x1a;
const RING_SPEED: u32 = 0x08;

/// Steps in the 50 MHz the hardware tells its limits in.
const SCALE: u8 = 3;
/// Percent busy to go faster above, and slower below.
const UP: u64 = 95;
const DOWN: u64 = 85;
const MS: u64 = 1_000_000;
const LONGEST_MS: u64 = 20;

/// What the chip can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub slowest: u8,
    pub efficient: u8,
    /// Sure to be reached with everything at work.
    pub sure: u8,
    pub fastest: u8,
}

/// A speed in MHz.
#[must_use]
pub fn mhz(speed: u8) -> u32 {
    (u32::from(speed) * 50).div_ceil(3)
}

impl Limits {
    /// Asks the chip. `None` if there is nothing to choose.
    #[must_use]
    pub fn read(w: &(impl Registers + Write), pause_us: &dyn Fn(u32)) -> Option<Self> {
        let [fastest, sure, slowest, _] = w.read(LIMITS)?.to_le_bytes();
        let steps = |n: u8| n.saturating_mul(SCALE);
        let (slowest, sure, fastest) = (steps(slowest), steps(sure), steps(fastest));
        if slowest == 0 || slowest >= fastest || fastest == u8::MAX {
            return None;
        }
        let told = mailbox::read(w, EFFICIENT, 0, pause_us);
        let efficient = told.map_or(sure, |v| steps(v.to_le_bytes()[1]));
        Some(Self {
            slowest,
            efficient: efficient.clamp(slowest, fastest),
            sure: sure.clamp(slowest, fastest),
            fastest,
        })
    }
}

/// Has the ring keep up with the engines at each speed.
///
/// # Errors
///
/// [`Error`]; the ring is slower than it could be then.
pub fn set_ring(
    w: &(impl Registers + Write),
    l: &Limits,
    pause_us: &dyn Fn(u32),
) -> Result<(), Error> {
    for n in (l.slowest / SCALE..=l.fastest / SCALE).rev() {
        let n = u32::from(n);
        mailbox::read(w, RING_SPEED, n << 16 | n, pause_us)?;
    }
    Ok(())
}

/// Lets speeds be asked for (`gen9_rps_enable`). The engines must be awake.
pub fn enable(w: &impl Write, l: &Limits) {
    // Intervals of 16 beats of a 12 MHz clock. They only make interrupts
    // nobody listens to, but the hardware wants them to be there.
    let units = |us: u32| (us * 12).div_ceil(16);
    w.write(VIDEO, u32::from(l.sure) << 23);
    w.write(HYSTERESIS, 0xa);
    w.write(UP_INTERVAL, units(16_000));
    w.write(UP_THRESHOLD, units(16_000 / 100 * 95));
    w.write(DOWN_INTERVAL, units(32_000));
    w.write(DOWN_THRESHOLD, units(32_000 / 100 * 85));
    // On, for all engines, by the averages.
    w.write(CONTROL, 1 << 11 | 2 << 9 | 1 << 8 | 1 << 7 | 2 << 3 | 2);
}

/// Asks for a speed. The engines must be awake.
pub fn ask(w: &impl Write, speed: u8) {
    w.write(REQUEST, u32::from(speed) << 23);
}

/// The speed they have now.
#[must_use]
pub fn actual(r: &impl Registers) -> Option<u8> {
    u8::try_from(r.read(STATUS)? >> 23).ok()
}

/// Chooses the speed.
#[derive(Debug)]
pub struct Governor {
    limits: Limits,
    speed: u8,
    /// The last change; the next one the same way is twice that.
    step: i16,
    awake: bool,
    /// When it last looked, and for how long each engine had worked by then.
    at_ns: u64,
    busy_ns: [u64; 4],
    every_ms: u64,
}

impl Governor {
    #[must_use]
    pub const fn new(limits: Limits) -> Self {
        Self {
            limits,
            speed: limits.efficient,
            step: 0,
            awake: false,
            at_ns: 0,
            busy_ns: [0; 4],
            every_ms: 1,
        }
    }

    #[must_use]
    pub const fn limits(&self) -> &Limits {
        &self.limits
    }

    /// What it last asked for.
    #[must_use]
    pub const fn asked(&self) -> u8 {
        if self.awake {
            self.speed
        } else {
            self.limits.slowest
        }
    }

    /// How long until it wants to look again; `None` while there is no work.
    #[must_use]
    pub fn wait_ns(&self, now: u64) -> Option<u64> {
        let next = self.at_ns + self.every_ms * MS;
        self.awake.then(|| next.saturating_sub(now).max(1))
    }

    /// Looks at the load: how long each engine has worked in all, and whether
    /// any does. `hurry`: somebody waits for them. The speed to ask for, if
    /// it is another.
    pub fn look(&mut self, now: u64, busy: [u64; 4], works: bool, hurry: bool) -> Option<u8> {
        if !self.awake {
            if !works {
                return None;
            }
            self.awake = true;
            self.start_over(now, busy);
            if hurry {
                self.speed = self.limits.fastest;
            }
            return Some(self.speed);
        }
        if hurry && self.speed < self.limits.fastest {
            self.step = 0;
            self.start_over(now, busy);
            self.speed = self.limits.fastest;
            return Some(self.speed);
        }
        let past = now.saturating_sub(self.at_ns);
        if past < self.every_ms * MS {
            return None;
        }
        let load = Self::load(&self.busy_ns, &busy);
        self.at_ns = now;
        self.busy_ns = busy;
        if load == 0 && !works {
            return Some(self.sleep());
        }
        let up = 100 * load > UP * past && self.speed < self.limits.fastest;
        let down = 100 * load < DOWN * past && self.speed > self.limits.slowest;
        if !up && !down {
            self.step = 0;
            self.every_ms = (self.every_ms * 2).min(LONGEST_MS);
            return None;
        }
        let same_way = if up { self.step > 0 } else { self.step < 0 };
        self.step = match (same_way, up) {
            (true, _) => self.step.saturating_mul(2),
            (false, true) => 1,
            (false, false) => -1,
        };
        self.every_ms = 1;
        self.speed = self.moved(self.step, self.limits.slowest);
        Some(self.speed)
    }

    /// The most an engine worked, and some of what the others did: work may
    /// go through them one after another.
    fn load(before: &[u64; 4], now: &[u64; 4]) -> u64 {
        let mut each = [0; 4];
        for (e, (b, n)) in each.iter_mut().zip(before.iter().zip(now)) {
            *e = n.saturating_sub(*b);
        }
        each.sort_unstable_by(|a, b| b.cmp(a));
        (0..3).map(|n| each[n] >> n).sum()
    }

    fn moved(&self, by: i16, least: u8) -> u8 {
        let to = i16::from(self.speed).saturating_add(by);
        let to = to.clamp(i16::from(least), i16::from(self.limits.fastest));
        u8::try_from(to).unwrap_or(least)
    }

    const fn start_over(&mut self, now: u64, busy: [u64; 4]) {
        self.at_ns = now;
        self.busy_ns = busy;
        self.every_ms = 1;
    }

    /// No work: the slowest until there is, and then nearly as before.
    fn sleep(&mut self) -> u8 {
        self.awake = false;
        self.step = if self.step < 0 {
            self.step.saturating_mul(2)
        } else {
            -2
        };
        self.speed = self.moved(self.step, self.limits.efficient);
        if self.speed == self.limits.efficient {
            self.step = 0;
        }
        self.limits.slowest
    }
}

#[cfg(test)]
mod tests {
    use std::vec::Vec;

    use super::*;
    use crate::model::Model;

    const DELL: Limits = Limits {
        slowest: 21,
        efficient: 21,
        sure: 21,
        fastest: 66,
    };

    #[test]
    fn limits() {
        let m = Model::default();
        assert_eq!(Limits::read(&m, &|_| ()), None);
        m.set(LIMITS, 7 << 16 | 7 << 8 | 22);
        assert_eq!(Limits::read(&m, &|_| ()), Some(DELL));
        m.answer(EFFICIENT, 0, 12 << 8);
        let l = Limits::read(&m, &|_| ()).unwrap();
        assert_eq!((l.efficient, mhz(l.efficient)), (36, 600));
        m.answer(EFFICIENT, 0, 1 << 8);
        assert_eq!(Limits::read(&m, &|_| ()), Some(DELL));
        assert_eq!((mhz(21), mhz(66)), (350, 1100));
        m.set(LIMITS, u32::MAX);
        assert_eq!(Limits::read(&m, &|_| ()), None);

        assert_eq!(set_ring(&m, &DELL, &|_| ()), Err(Error::Refused(1)));
        for n in 7..=22 {
            m.answer(RING_SPEED, n << 16 | n, 0);
        }
        assert_eq!(set_ring(&m, &DELL, &|_| ()), Ok(()));
        enable(&m, &DELL);
        assert_eq!(m.get(CONTROL), 0xd92);
        assert_eq!((m.get(UP_INTERVAL), m.get(DOWN_INTERVAL)), (12000, 24000));
        ask(&m, 66);
        m.set(STATUS, m.get(REQUEST) | 0x1234);
        assert_eq!(actual(&m), Some(66));
    }

    #[test]
    fn follows_the_load() {
        let mut g = Governor::new(DELL);
        assert_eq!(
            (g.look(0, [0; 4], false, false), g.wait_ns(0)),
            (None, None)
        );
        let mut now = 5 * MS;
        let mut busy = [0; 4];
        assert_eq!(g.look(now, busy, true, false), Some(21));
        assert_eq!(g.wait_ns(now), Some(MS));
        assert_eq!(g.asked(), 21);
        // Not before its time.
        assert_eq!(g.look(now + MS / 2, busy, true, false), None);
        let mut run = |g: &mut Governor, now: &mut u64, percent: u64| {
            let wait = g.wait_ns(*now).unwrap();
            *now += wait;
            busy[0] += wait * percent / 100;
            g.look(*now, busy, percent != 0, false)
        };
        let up: Vec<_> = (0..7).map(|_| run(&mut g, &mut now, 100)).collect();
        assert_eq!(up[..5], [22, 24, 28, 36, 52].map(Some));
        assert_eq!(up[5..], [Some(66), None]);
        // Less often when nothing changes.
        assert_eq!(g.wait_ns(now), Some(2 * MS));
        assert_eq!(run(&mut g, &mut now, 90), None);
        assert_eq!(g.wait_ns(now), Some(4 * MS));
        assert_eq!(run(&mut g, &mut now, 50), Some(65));
        assert_eq!(run(&mut g, &mut now, 50), Some(63));
        // No work at all: the slowest, and later on from about there.
        assert_eq!(run(&mut g, &mut now, 0), Some(21));
        assert_eq!(g.wait_ns(now), None);
        assert_eq!(g.asked(), 21);
        assert_eq!(g.look(now, busy, true, false), Some(59));
        assert_eq!(g.asked(), 59);
        assert_eq!(g.look(now, busy, true, true), Some(66));
        assert_eq!(g.look(now, busy, true, true), None);
    }

    #[test]
    fn work_in_turns() {
        assert_eq!(Governor::load(&[0; 4], &[40, 0, 60, 0]), 80);
        assert_eq!(Governor::load(&[5; 4], &[5; 4]), 0);
    }
}
