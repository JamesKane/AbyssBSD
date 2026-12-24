// SPDX-License-Identifier: MIT
// Copyright 2015 Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! The two DMA engines (`si_dma.c`), a ring each. What goes in a ring is
//! [`super::packets::dma`]'s. They need no microcode from the driver.

use crate::regs::Window;

/// Dword indices, of the first engine.
mod reg {
    pub(super) const RING_CNTL: u32 = 0x3400;
    pub(super) const RING_BASE: u32 = 0x3401;
    pub(super) const RING_READ: u32 = 0x3402;
    pub(super) const RING_WRITE: u32 = 0x3403;
    pub(super) const READ_BACK_HIGH: u32 = 0x3407;
    pub(super) const READ_BACK_LOW: u32 = 0x3408;
    pub(super) const BUFFER_CNTL: u32 = 0x3409;
    pub(super) const CNTL: u32 = 0x340b;
    pub(super) const SEMAPHORE_TIMERS: [u32; 2] = [0x3411, 0x3412];
    pub(super) const POWER_CNTL: u32 = 0x342f;
    pub(super) const CLOCK_CNTL: u32 = 0x3430;
}

const RING_ENABLE: u32 = 1 << 0;
const READ_BACK: u32 = 1 << 12;
/// `DMA_CNTL`: a trap packet interrupts; so does an empty context.
const TRAP: u32 = 1 << 0;
const CONTEXT_EMPTY: u32 = 1 << 28;

/// An engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    First,
    Second,
}

impl Engine {
    pub const ALL: [Self; 2] = [Self::First, Self::Second];

    const fn at(self, register: u32) -> usize {
        let offset = match self {
            Self::First => 0,
            Self::Second => 0x200,
        };
        (register + offset) as usize * 4
    }
}

/// A ring's memory: as the command processor's rings have it, but the read
/// pointer is copied in bytes, and the ring may be no larger than 256 KiB.
pub use super::command_ring::Place;

/// Sets an engine's ring up, empty, and starts it. Returns whether it did:
/// not for a place the hardware does not take.
#[must_use]
pub fn start(registers: &dyn Window, engine: Engine, place: &Place) -> bool {
    if !place.valid() || place.bytes > 1 << 18 {
        return false;
    }
    let write = |r: u32, v: u32| registers.write32(engine.at(r), v);
    #[allow(clippy::cast_possible_truncation, reason = "40-bit addresses, checked")]
    let low = |v: u64| v as u32;
    for timer in reg::SEMAPHORE_TIMERS {
        write(timer, 0);
    }
    let control = (place.bytes / 4).ilog2() << 1;
    write(reg::RING_CNTL, control);
    write(reg::RING_READ, 0);
    write(reg::RING_WRITE, 0);
    write(reg::READ_BACK_LOW, low(place.read_back));
    write(reg::READ_BACK_HIGH, low(place.read_back >> 32));
    write(reg::RING_BASE, low(place.address >> 8));
    // Indirect buffers, in the context their packet says.
    write(reg::BUFFER_CNTL, 1 << 31 | 1);
    let held = registers.read32(engine.at(reg::CNTL));
    write(reg::CNTL, held & !CONTEXT_EMPTY);
    write(reg::RING_WRITE, 0);
    write(reg::RING_CNTL, control | READ_BACK | RING_ENABLE);
    true
}

/// Stops an engine.
pub fn stop(registers: &dyn Window, engine: Engine) {
    let at = engine.at(reg::RING_CNTL);
    registers.write32(at, registers.read32(at) & !RING_ENABLE);
}

/// Lets an engine's clocks stop, and its memory sleep, when it has no work
/// (`si_dma_set_clockgating_state`).
pub(super) fn gate_clocks(registers: &dyn Window, engine: Engine) {
    const MEMORY_STAYS_ON: u32 = 1 << 8;
    let at = engine.at(reg::POWER_CNTL);
    let held = registers.read32(at);
    if held & MEMORY_STAYS_ON != 0 {
        registers.write32(at, held & !MEMORY_STAYS_ON);
    }
    registers.write32(engine.at(reg::CLOCK_CNTL), 0x100);
}

/// Tells an engine how far its ring is written, in words from its start.
/// The words are in memory by now.
pub fn publish(registers: &dyn Window, engine: Engine, words: u32) {
    registers.write32(engine.at(reg::RING_WRITE), (words << 2) & 0x3_fffc);
}

/// Has an engine's trap packets interrupt, or not.
pub fn trap_interrupts(registers: &dyn Window, engine: Engine, on: bool) {
    let at = engine.at(reg::CNTL);
    let held = registers.read32(at) & !TRAP;
    registers.write32(at, held | u32::from(on));
}
