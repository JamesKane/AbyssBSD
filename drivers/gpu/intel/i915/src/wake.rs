// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! Keeping the engines' registers awake (`intel_uncore.c`): their three parts
//! sleep by themselves, and a register of one that sleeps reads as nonsense.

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

/// Has all parts stay awake until [`release`].
///
/// # Errors
///
/// [`Asleep`]; nobody is kept awake then.
pub fn hold(w: &(impl Registers + Write), pause_us: &dyn Fn(u32)) -> Result<(), Asleep> {
    let settled = |part: (u32, u32), set| {
        answers(w, part.1, KERNEL, set, pause_us) || shake(w, part, set, pause_us)
    };
    for part in PARTS {
        // Whatever firmware asked for is over.
        w.write(part.0, off(0xffff));
    }
    let all = PARTS.into_iter().all(|part| {
        let clear = settled(part, false);
        w.write(part.0, on(KERNEL));
        clear && settled(part, true)
    });
    if !all {
        release(w);
        return Err(Asleep);
    }
    Ok(())
}

/// Lets them sleep again.
pub fn release(w: &impl Write) {
    for (request, _) in PARTS {
        w.write(request, off(KERNEL));
    }
}
