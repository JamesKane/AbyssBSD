// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! Keeping the engines' registers awake (`intel_uncore.c`): their three parts
//! sleep by themselves, and a register of one that sleeps reads as nonsense.

use crate::engine::Engine;
use crate::{Registers, Write};

/// Where a part is asked to stay awake, and where it answers: the general
/// part, render, and media.
const PARTS: [(u32, u32); 3] = [(0xa188, 0x13_0044), (0xa278, 0xd84), (0xa270, 0xd88)];
/// The driver's bit, and a second one for a request that went under.
const KERNEL: u32 = 1 << 0;
const FALLBACK: u32 = 1 << 15;
/// An answer takes some microseconds; this is far beyond.
const TRIES: u32 = 5000;

/// A part did not answer: the GPU is gone or stuck.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Asleep;

const fn on(bit: u32) -> u32 {
    bit << 16 | bit
}

const fn off(bit: u32) -> u32 {
    bit << 16
}

fn answers(r: &impl Registers, ack: u32, bit: u32, set: bool, pause_us: &dyn Fn(u32)) -> bool {
    (0..TRIES).any(|_| {
        // All ones: gone.
        let there = r.read(ack).filter(|v| *v != u32::MAX);
        let done = there.is_some_and(|v| (v & bit != 0) == set);
        if !done {
            pause_us(1);
        }
        done
    })
}

/// Display workaround `WaRsForcewakeAddDelayForAck`: the hardware's own
/// requests can swallow an answer, and a second request shakes it loose.
fn shake(w: &(impl Registers + Write), part: (u32, u32), set: bool, pause: &dyn Fn(u32)) -> bool {
    let (request, ack) = part;
    (1..10).any(|pass| {
        answers(w, ack, FALLBACK, false, pause);
        w.write(request, on(FALLBACK));
        pause(10 * pass);
        answers(w, ack, FALLBACK, true, pause);
        let done = w.read(ack).is_some_and(|v| (v & KERNEL != 0) == set);
        w.write(request, off(FALLBACK));
        done
    })
}

/// Some of the parts, a bit for each.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Parts(u8);

impl Parts {
    pub const NONE: Self = Self(0);
    pub const ALL: Self = Self(7);

    /// What an engine's registers are in, and those that all share.
    #[must_use]
    pub const fn of(e: Engine) -> Self {
        Self(match e {
            Engine::Copy => 1,
            Engine::Render => 1 | 2,
            Engine::Video | Engine::Enhance => 1 | 4,
        })
    }

    /// Part `n` of three.
    #[must_use]
    pub const fn one(n: usize) -> Self {
        Self(1 << n & 7)
    }

    #[must_use]
    pub const fn has(self, n: usize) -> bool {
        self.0 >> n & 1 != 0
    }

    #[must_use]
    pub const fn and(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[must_use]
    pub const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    #[must_use]
    pub const fn is_none(self) -> bool {
        self.0 == 0
    }

    fn each(self) -> impl Iterator<Item = (u32, u32)> {
        let has = move |(n, part)| self.has(n).then_some(part);
        PARTS.into_iter().enumerate().filter_map(has)
    }
}

/// Has all parts stay awake until [`release`], whatever was asked for before.
///
/// # Errors
///
/// [`Asleep`]; nobody is kept awake then.
pub fn hold(w: &(impl Registers + Write), pause_us: &dyn Fn(u32)) -> Result<(), Asleep> {
    for part in PARTS {
        // Whatever firmware asked for is over.
        w.write(part.0, off(0xffff));
    }
    hold_more(w, Parts::ALL, pause_us)
}

/// Has `parts`, which were let go, stay awake until [`release`].
///
/// # Errors
///
/// [`Asleep`]; none of them is kept awake then.
pub fn hold_more(
    w: &(impl Registers + Write),
    parts: Parts,
    pause_us: &dyn Fn(u32),
) -> Result<(), Asleep> {
    let settled = |part: (u32, u32), set| {
        answers(w, part.1, KERNEL, set, pause_us) || shake(w, part, set, pause_us)
    };
    // All are asked before the first is waited for.
    let mut all = true;
    for part in parts.each() {
        all &= settled(part, false);
        w.write(part.0, on(KERNEL));
    }
    if !all || !parts.each().all(|part| settled(part, true)) {
        release(w, parts);
        return Err(Asleep);
    }
    Ok(())
}

/// Lets them sleep again.
pub fn release(w: &impl Write, parts: Parts) {
    for (request, _) in parts.each() {
        w.write(request, off(KERNEL));
    }
}

#[cfg(test)]
mod tests {
    use core::cell::Cell;

    use super::*;
    use crate::model::Model;

    /// Answers each request at once.
    struct Prompt(Model, Cell<bool>);

    impl Registers for Prompt {
        fn read(&self, o: u32) -> Option<u32> {
            self.0.read(o)
        }
    }

    impl Write for Prompt {
        fn write(&self, o: u32, v: u32) {
            self.0.write(o, v);
            if let Some((_, ack)) = PARTS.into_iter().find(|p| p.0 == o)
                && self.1.get()
            {
                self.0.set(ack, self.0.get(ack) & !(v >> 16) | v & 0xffff);
            }
        }
    }

    #[test]
    fn some_parts() {
        let m = Prompt(Model::default(), Cell::new(true));
        let acks = || PARTS.map(|p| m.0.get(p.1) & 1);
        m.0.set(PARTS[0].1, 1);
        assert_eq!(hold(&m, &|_| ()), Ok(()));
        assert_eq!(acks(), [1, 1, 1]);
        release(&m, Parts::of(Engine::Video).without(Parts::one(0)));
        assert_eq!(acks(), [1, 1, 0]);
        release(&m, Parts::ALL);
        assert_eq!(hold_more(&m, Parts::of(Engine::Render), &|_| ()), Ok(()));
        assert_eq!(acks(), [1, 1, 0]);
        release(&m, Parts::ALL);
        m.1.set(false);
        assert_eq!(hold_more(&m, Parts::ALL, &|_| ()), Err(Asleep));
        assert_eq!(m.0.get(PARTS[1].0) & 1, 0);
    }
}
