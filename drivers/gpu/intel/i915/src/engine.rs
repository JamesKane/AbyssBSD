// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! The engines (`intel_engine_cs.c`, `intel_execlists_submission.c`,
//! `intel_reset.c`, `intel_mocs.c`): their registers, how one is started, given
//! work and reset. All of it wants [`crate::wake::hold`].

use crate::interrupt::own_mask;
use crate::{Registers, Write};

/// What the chip has for programs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Engine {
    Render,
    Copy,
    /// Video decoding and encoding.
    Video,
    /// Video enhancement: scaling and the like.
    Enhance,
}

const HWSTAM: u32 = 0x98;
const STATUS_PAGE: u32 = 0x80;
const MODE_MI: u32 = 0x9c;
const NOPID: u32 = 0x94;
const MASK: u32 = 0xa8;
const EIR: u32 = 0xb0;
const EMR: u32 = 0xb4;
const RESET: u32 = 0xd0;
const SUBMIT: u32 = 0x230;
const MODE: u32 = 0x29c;
const EVENTS_AT: u32 = 0x3a0;
const NONPRIV: u32 = 0x4d0;

const STOP: u32 = 1 << 8;
const IDLE: u32 = 1 << 9;
const LISTS: u32 = 1 << 15;
/// The engine met a command that is none.
const BAD_COMMAND: u32 = 1 << 0;

const ASK_RESET: u32 = 1 << 0;
const MAY_RESET: u32 = 1 << 1;
const CATASTROPHE: u32 = 1 << 2;
const RESET_REGISTER: u32 = 0x941c;
const RESET_ALL: u32 = 1 << 0;

const FAULT: u32 = 0x4094;
const FAULT_LOW: u32 = 0x4b10;
const FAULT_HIGH: u32 = 0x4b14;

/// Sets `bits` in a register whose upper half says which bits are meant.
pub(crate) const fn set(bits: u32) -> u32 {
    bits << 16 | bits
}

pub(crate) const fn clear(bits: u32) -> u32 {
    bits << 16
}

/// The number of registers a program may be let write.
pub const NONPRIV_SLOTS: usize = 12;

impl Engine {
    pub const ALL: [Self; 4] = [Self::Render, Self::Copy, Self::Video, Self::Enhance];

    /// Its first register.
    #[must_use]
    pub const fn base(self) -> u32 {
        match self {
            Self::Render => 0x2000,
            Self::Copy => 0x2_2000,
            Self::Video => 0x1_2000,
            Self::Enhance => 0x1_a000,
        }
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Render => "render",
            Self::Copy => "copy",
            Self::Video => "video",
            Self::Enhance => "video enhancement",
        }
    }

    /// The pages of a context's image.
    #[must_use]
    pub const fn image_pages(self) -> usize {
        match self {
            Self::Render => 22,
            _ => 2,
        }
    }

    const fn reset_bit(self) -> u32 {
        match self {
            Self::Render => 1 << 1,
            Self::Video => 1 << 2,
            Self::Copy => 1 << 3,
            Self::Enhance => 1 << 4,
        }
    }

    const fn caching(self) -> u32 {
        match self {
            Self::Render => 0xc800,
            Self::Video => 0xc900,
            Self::Enhance => 0xcb00,
            Self::Copy => 0xcc00,
        }
    }
}

/// How a program's index says a buffer is cached, 64 of them: in the shared
/// cache, and in the render engine's own. Three are given out and the last is
/// the hardware's; the rest are like the second, which asks the page table.
const fn caching(index: u32) -> (u32, u16) {
    match index {
        0 => (0x09, 0x10),
        2 => (0x3b, 0x30),
        63 => (0x37, 0x10),
        _ => (0x30, 0x30),
    }
}

/// Where in its status page an engine writes its events and how far it is.
pub mod status {
    /// Eight bytes each.
    pub const EVENTS: usize = 0x40;
    pub const COUNT: u8 = 6;
    pub const WRITTEN: usize = 0x7c;
}

/// Gets `e` ready to take lists of contexts; `page`: its status page's address
/// in the global address space (`execlists_resume`).
pub fn start(w: &(impl Registers + Write), e: Engine, page: u32) {
    let at = |r| e.base() + r;
    for i in 0..64 {
        w.write(e.caching() + i * 4, caching(i).0);
    }
    if e == Engine::Render {
        for i in 0..32 {
            let pair = u32::from(caching(2 * i).1) | u32::from(caching(2 * i + 1).1) << 16;
            w.write(0xb020 + i * 4, pair);
        }
    }
    w.write(at(HWSTAM), u32::MAX);
    w.write(at(MODE), set(LISTS));
    w.write(at(MODE_MI), clear(STOP));
    w.write(at(STATUS_PAGE), page);
    let _ = w.read(at(STATUS_PAGE));
    w.write(at(EMR), u32::MAX);
    w.write(at(EIR), u32::MAX);
    w.write(at(EMR), !BAD_COMMAND);
    w.write(at(MASK), own_mask(e));
    forget_events(w, e);
}

/// Has the next event be the first of the status page. The page's own count
/// must be set to the last, too.
pub fn forget_events(w: &(impl Registers + Write), e: Engine) {
    let last = u32::from(status::COUNT) - 1;
    w.write(e.base() + EVENTS_AT, 0xffff << 16 | last << 8 | last);
    let _ = w.read(e.base() + EVENTS_AT);
}

/// Lets programs write `registers` on `e`, and no others.
pub fn allow(w: &impl Write, e: Engine, registers: &[u32]) {
    let none = e.base() + NOPID;
    let all = registers.iter().copied().chain(core::iter::repeat(none));
    for (at, r) in (e.base() + NONPRIV..)
        .step_by(4)
        .zip(all)
        .take(NONPRIV_SLOTS)
    {
        w.write(at, r);
    }
}

/// Gives `e` one context or two, as their descriptors; 0 for none.
pub fn submit(w: &impl Write, e: Engine, lists: [u64; 2]) {
    #[allow(clippy::cast_possible_truncation, reason = "by halves")]
    for d in [lists[1], lists[0]] {
        w.write(e.base() + SUBMIT, (d >> 32) as u32);
        w.write(e.base() + SUBMIT, d as u32);
    }
}

/// The error `e` reports, taken; silent until it is started anew.
pub fn take_error(w: &(impl Registers + Write), e: Engine) -> u32 {
    let error = w.read(e.base() + EIR).unwrap_or(0) & 0xffff;
    if error != 0 {
        w.write(e.base() + EMR, u32::MAX);
        w.write(e.base() + EIR, error);
    }
    error
}

/// An address nothing is mapped at was used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault {
    pub address: u64,
    /// In the global address space, not a context's.
    pub global: bool,
    /// The hardware's number of the engine, and of the unit in it.
    pub engine: u8,
    pub unit: u8,
}

/// The first fault since the last time, forgotten (`gen8_check_faults`).
pub fn take_fault(w: &(impl Registers + Write)) -> Option<Fault> {
    let fault = w.read(FAULT).filter(|f| f & 1 != 0 && *f != u32::MAX)?;
    let (low, high) = (w.read(FAULT_LOW)?, w.read(FAULT_HIGH)?);
    w.write(FAULT, fault & !1);
    let _ = w.read(FAULT);
    Some(Fault {
        address: u64::from(high & 0xf) << 44 | u64::from(low) << 12,
        global: high & 1 << 4 != 0,
        engine: ((fault >> 12) & 7) as u8,
        unit: ((fault >> 3) & 0xff) as u8,
    })
}

/// How fast the engines' clock counts, in Hz (`gen9_read_clock_frequency`).
pub fn clock_hz(r: &impl Registers) -> Option<u32> {
    const CRYSTAL: u32 = 24_000_000;
    let mode = r.read(0xa26c)?;
    if mode & 1 == 0 {
        return Some(CRYSTAL >> (3 - ((mode >> 1) & 3)));
    }
    let set = r.read(0x4_4074)?;
    let whole = ((set & 0x3ff) + 1) * 1_000_000;
    Some(whole + 1_000_000 / (((set >> 12) & 0xf) + 1))
}

/// Has `e` forget what it knows of page tables, for memory that goes while a job runs
/// (`mmu_invalidate_full`). Each job begins with that anyway.
pub fn forget_translations(w: &(impl Registers + Write), e: Engine, pause_us: &dyn Fn(u32)) {
    let at = match e {
        Engine::Render => 0x4260,
        Engine::Video => 0x4264,
        Engine::Copy => 0x426c,
        Engine::Enhance => 0x4270,
    };
    w.write(at, 1);
    let _ = wait(w, at, 1, 0, 4000, pause_us);
}

/// The engine or the GPU does not come back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stuck;

fn wait(
    r: &impl Registers,
    at: u32,
    mask: u32,
    value: u32,
    us: u32,
    pause_us: &dyn Fn(u32),
) -> Result<(), Stuck> {
    for _ in 0..us {
        if r.read(at).ok_or(Stuck)? & mask == value {
            return Ok(());
        }
        pause_us(1);
    }
    Err(Stuck)
}

/// Has `e` stop at the next command, if it still can. A reset while a batch
/// runs has been seen to hang the machine.
pub fn stop(w: &(impl Registers + Write), e: Engine, pause_us: &dyn Fn(u32)) {
    w.write(e.base() + MODE_MI, set(STOP));
    let _ = wait(w, e.base() + MODE_MI, IDLE, IDLE, 1000, pause_us);
    let _ = w.read(e.base() + MODE_MI);
}

/// Resets `engines`, which are stopped, or everything with `all`. They have to
/// be started again.
///
/// # Errors
///
/// [`Stuck`] when one is not ready for it or does not come back.
pub fn reset(
    w: &(impl Registers + Write),
    engines: &[Engine],
    all: bool,
    pause_us: &dyn Fn(u32),
) -> Result<(), Stuck> {
    let ask = |e: &Engine| {
        let at = e.base() + RESET;
        let now = w.read(at).ok_or(Stuck)?;
        if now & CATASTROPHE != 0 {
            w.write(at, set(CATASTROPHE));
            wait(w, at, CATASTROPHE, 0, 700, pause_us)
        } else if now & MAY_RESET == 0 {
            w.write(at, set(ASK_RESET));
            wait(w, at, MAY_RESET, MAY_RESET, 700, pause_us)
        } else {
            Ok(())
        }
    };
    let mut done = engines.iter().try_for_each(ask);
    // For everything there is no better way left, ready or not.
    if done.is_ok() || all {
        let bits = if all {
            RESET_ALL
        } else {
            engines.iter().fold(0, |b, e| b | e.reset_bit())
        };
        // Twice: the state may still move after the first.
        done = (0..2).try_for_each(|_| {
            w.write(RESET_REGISTER, bits);
            wait(w, RESET_REGISTER, bits, 0, 2000, pause_us)
        });
        pause_us(50);
    }
    for e in engines {
        w.write(e.base() + RESET, clear(ASK_RESET));
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Model;

    #[test]
    fn a_reset() {
        let m = Model::default();
        let e = [Engine::Copy];
        // The model never says that it is ready.
        assert_eq!(reset(&m, &e, false, &|_| ()), Err(Stuck));
        assert!(m.take_log().iter().all(|(at, _)| *at != RESET_REGISTER));
        m.set(0x2_20d0, MAY_RESET);
        // It takes the bit and keeps it: no reset either.
        assert_eq!(reset(&m, &e, false, &|_| ()), Err(Stuck));
        assert!(m.take_log().contains(&(RESET_REGISTER, 1 << 3)));
    }

    #[test]
    fn caching_as_the_reference_has_it() {
        let m = Model::default();
        start(&m, Engine::Render, 0x5000);
        assert_eq!(
            (m.get(0xc800), m.get(0xc804), m.get(0xc808)),
            (9, 0x30, 0x3b)
        );
        assert_eq!((m.get(0xc80c), m.get(0xc8fc)), (0x30, 0x37));
        assert_eq!((m.get(0xb020), m.get(0xb024)), (0x30_0010, 0x30_0030));
        assert_eq!(m.get(0xb09c), 0x10_0030);
        assert_eq!(m.get(0x2080), 0x5000);
        assert_eq!(m.get(0x20a8), !0x109);
        start(&m, Engine::Copy, 0x6000);
        assert_eq!(m.get(0x2_20a8), !0x109_0000);
        allow(&m, Engine::Render, &[0x2248]);
        assert_eq!(
            (m.get(0x24d0), m.get(0x24d4), m.get(0x24fc)),
            (0x2248, 0x2094, 0x2094)
        );
    }

    #[test]
    fn a_fault_is_told_once() {
        let m = Model::default();
        m.set(FAULT, 1 | 5 << 3 | 1 << 12);
        m.set(FAULT_LOW, 0x1234);
        m.set(FAULT_HIGH, 0x12);
        let f = Fault {
            address: 0x2000_0123_4000,
            global: true,
            engine: 1,
            unit: 5,
        };
        assert_eq!(take_fault(&m), Some(f));
        assert_eq!(take_fault(&m), None);
    }
}
