// SPDX-License-Identifier: MIT
// Copyright 2015 Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! The command processor (`gfx_v6_0.c`): its three engines' microcode, and
//! its three rings, one for graphics and two for compute only. What goes in
//! a ring is [`super::packets::command`]'s.

use super::firmware::Image;
use super::graphics::idle_interrupts;
use super::packets::command::SCRATCH;
use crate::regs::Window;

/// Dword indices.
mod reg {
    pub(super) const ENGINES_CNTL: u32 = 0x21b6;
    pub(super) const SCRATCH_UMSK: u32 = 0x2150;
    pub(super) const INTERRUPTS: u32 = 0x306a;
    /// Each engine's microcode: the address, and its words.
    pub(super) const PREFETCH: (u32, u32) = (0x3054, 0x3055);
    pub(super) const CONSTANT: (u32, u32) = (0x305a, 0x305b);
    pub(super) const MICRO: (u32, u32) = (0x3057, 0x3058);
    pub(super) const MICRO_READ: u32 = 0x3056;
}

/// `CP_ME_CNTL`: the constant, prefetch and micro engines halted.
const HALTED: u32 = 1 << 24 | 1 << 26 | 1 << 28;
/// `CP_INT_CNTL_RING*`: a fence's interrupt.
const FENCE_INTERRUPT: u32 = 1 << 26;
/// `CP_RB*_CNTL`: the read pointer may be written.
const READ_WRITABLE: u32 = 1 << 31;

/// A ring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ring {
    Graphics,
    Compute0,
    Compute1,
}

/// A ring's registers.
struct Registers {
    base: u32,
    control: u32,
    read_low: u32,
    read_high: u32,
    write: u32,
}

impl Ring {
    pub const ALL: [Self; 3] = [Self::Graphics, Self::Compute0, Self::Compute1];

    /// The number its interrupts have.
    #[must_use]
    pub const fn number(self) -> u8 {
        match self {
            Self::Graphics => 0,
            Self::Compute0 => 1,
            Self::Compute1 => 2,
        }
    }

    const fn registers(self) -> Registers {
        let base = match self {
            Self::Graphics => {
                return Registers {
                    base: 0x3040,
                    control: 0x3041,
                    read_low: 0x3043,
                    read_high: 0x3044,
                    write: 0x3045,
                };
            }
            Self::Compute0 => 0x3060,
            Self::Compute1 => 0x3065,
        };
        Registers {
            base,
            control: base + 1,
            read_low: base + 2,
            read_high: base + 3,
            write: base + 4,
        }
    }
}

/// A ring's memory, by the memory controller's addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// Of 256 bytes' alignment.
    pub address: u64,
    /// A power of two, from 4 KiB.
    pub bytes: u32,
    /// Where the read pointer is copied to, in words: a word.
    pub read_back: u64,
}

impl Place {
    /// Whether the hardware takes it.
    #[must_use]
    pub fn valid(&self) -> bool {
        self.bytes.is_power_of_two()
            && (4096..=1 << 20).contains(&self.bytes)
            && self.address.is_multiple_of(256)
            && self.address >> 40 == 0
            && self.read_back.is_multiple_of(4)
            && self.read_back >> 40 == 0
    }
}

/// The three engines' microcode.
#[derive(Clone, Copy, Debug)]
pub struct Microcode<'a> {
    pub prefetch: Image<'a>,
    pub constant: Image<'a>,
    pub micro: Image<'a>,
}

/// Halts the engines.
pub fn halt(registers: &dyn Window, delay_us: &dyn Fn(u64)) {
    registers.write32(reg::ENGINES_CNTL as usize * 4, HALTED);
    registers.write32(reg::SCRATCH_UMSK as usize * 4, 0);
    delay_us(50);
}

/// Lets them run. The graphics ring must have its first packets by now.
pub fn start(registers: &dyn Window, delay_us: &dyn Fn(u64)) {
    registers.write32(reg::ENGINES_CNTL as usize * 4, 0);
    delay_us(50);
}

/// Halts the engines and loads them (`gfx_v6_0_cp_gfx_load_microcode`). The
/// run list controller runs by now. Each engine takes its next word at the
/// next address by itself.
pub fn load(registers: &dyn Window, delay_us: &dyn Fn(u64), microcode: &Microcode<'_>) {
    let write = |r: u32, v: u32| registers.write32(r as usize * 4, v);
    idle_interrupts(registers, delay_us, false);
    halt(registers, delay_us);
    for ((address, data), image) in [
        (reg::PREFETCH, microcode.prefetch),
        (reg::CONSTANT, microcode.constant),
        (reg::MICRO, microcode.micro),
    ] {
        write(address, 0);
        for word in image.words() {
            write(data, word);
        }
        write(address, 0);
    }
    for r in [
        reg::PREFETCH.0,
        reg::CONSTANT.0,
        reg::MICRO.0,
        reg::MICRO_READ,
    ] {
        write(r, 0);
    }
}

/// Sets a ring up, empty. The graphics ring is first, with what is common to
/// the three. Returns whether it did: not for a place the hardware does not
/// take.
#[must_use]
pub fn set_up(registers: &dyn Window, delay_us: &dyn Fn(u64), ring: Ring, place: &Place) -> bool {
    if !place.valid() {
        return false;
    }
    let write = |r: u32, v: u32| registers.write32(r as usize * 4, v);
    #[allow(clippy::cast_possible_truncation, reason = "40-bit addresses, checked")]
    let low = |v: u64| v as u32;
    let r = ring.registers();
    if ring == Ring::Graphics {
        // Semaphores' timers, the write pointer's delay, debugging, the
        // scratch registers' copies.
        for common in [0x216f, 0x2172, 0x21c1, 0x307f, 0x2151] {
            write(common, 0);
        }
    }
    // Sizes are in 8 bytes: the ring's, and how often the read pointer is
    // copied, each 4 KiB.
    let control = 9 << 8 | (place.bytes / 8).ilog2();
    write(r.control, control);
    write(r.control, control | READ_WRITABLE);
    write(r.write, 0);
    write(r.read_low, low(place.read_back));
    write(r.read_high, low(place.read_back >> 32));
    if ring == Ring::Graphics {
        write(reg::SCRATCH_UMSK, 0);
    }
    delay_us(1000);
    write(r.control, control);
    write(r.base, low(place.address >> 8));
    true
}

/// Tells the command processor how far the ring is written, in words from
/// its start. The words are in memory by now.
pub fn publish(registers: &dyn Window, ring: Ring, words: u32) {
    let at = ring.registers().write as usize * 4;
    registers.write32(at, words);
    registers.read32(at);
}

/// The value the ring test starts from, and the one the ring writes
/// ([`super::packets::command::write_scratch`]).
pub const TEST_BEFORE: u32 = 0xcafe_dead;
pub const TEST_AFTER: u32 = 0xdead_beef;

/// Before the ring test's packet is published.
pub fn begin_test(registers: &dyn Window) {
    registers.write32(SCRATCH as usize * 4, TEST_BEFORE);
}

/// Waits for the ring test's packet to be run. Returns whether it was, in
/// the reference's tenth of a second.
#[must_use]
pub fn finish_test(registers: &dyn Window, delay_us: &dyn Fn(u64)) -> bool {
    for _ in 0..100_000 {
        if registers.read32(SCRATCH as usize * 4) == TEST_AFTER {
            return true;
        }
        delay_us(1);
    }
    false
}

/// The last step, when the rings have passed their tests: the run list
/// controller may act again.
pub fn finish(registers: &dyn Window, delay_us: &dyn Fn(u64)) {
    idle_interrupts(registers, delay_us, true);
}

/// Has a ring's fences interrupt, or not.
pub fn fence_interrupts(registers: &dyn Window, ring: Ring, on: bool) {
    let at = (reg::INTERRUPTS + u32::from(ring.number())) as usize * 4;
    let held = registers.read32(at) & !FENCE_INTERRUPT;
    registers.write32(at, held | if on { FENCE_INTERRUPT } else { 0 });
}
