// SPDX-License-Identifier: MIT
// Copyright 2015 Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! Resetting a GPU that hangs (docs/graphics/southern-islands.md §14), as the
//! reference does for these chips (`si_gpu_pci_config_reset`): the engine's
//! clock is taken off its generator, the generator is turned off, a write to
//! the PCI configuration space resets the whole chip, and the video BIOS
//! initialises it again as at power on. There is no smaller reset: the
//! reference has none for a ring of these chips.
//!
//! The image may not say which memory module the board has. Both D700s' say
//! 0, for which the BIOS has no timings, and the initialisation table then
//! programs those of another module at a higher clock. Whoever initialised
//! the chip at power on gave the right number, and the table noted it in a
//! scratch register: it is read before the reset and put in the image. The
//! reference runs the table with the image as it is.
//!
//! What the reference does first is left out, but for power management: it
//! turns every part off, and stopping the run list controller after a fault
//! hung the card for good (18.30). Power management is to be shut down
//! first ([`super::bring_up::Power::shut_down_for_reset`]): its controller
//! and the voltage it set are not reset. Afterwards **everything in video memory is to be taken as lost**,
//! and nothing of the engines or of power management runs.

use super::smc::Controller;
use super::survey::{BIOS_SCRATCH_4, memory_module};
use super::{CONFIG_MEMSIZE, Presence, presence};
use crate::atom::{self, Interpreter};
use crate::regs::Window;
use crate::vbios::Image;

/// Dword indices.
mod reg {
    pub(super) const ENGINE_CLOCK: u32 = 0x180;
    pub(super) const ENGINE_CLOCK_2: u32 = 0x181;
    pub(super) const ENGINE_CLOCK_STATUS: u32 = 0x185;
    pub(super) const ENGINE_CLOCK_MODE: u32 = 0x186;
    pub(super) const MEMORY_CLOCK_MODE: u32 = 0xaec;
    /// `BIOS_SCRATCH_3`, where the BIOS is told that the engines hang.
    pub(super) const SCRATCH_3: u32 = 0x5cc;
}

/// `ATOM_S3_ASIC_GUI_ENGINE_HUNG`.
const HUNG: u32 = 0x2000_0000;
/// What resets the chip, and where in the configuration space it is written.
pub const REQUEST: u32 = 0x39d5_e86b;
pub const REQUEST_AT: u16 = 0x7c;
/// The BIOS's table that initialises the chip.
const INITIALISE: usize = 0;
/// How long each wait may take, in microseconds: the reference's.
const WAIT_US: u32 = 100_000;

/// The function's configuration space.
pub trait Function {
    /// Lets the GPU master the bus, or not.
    fn master(&self, on: bool);
    /// Writes [`REQUEST`] at [`REQUEST_AT`].
    fn request(&self);
    /// What the configuration space holds now.
    fn space(&self) -> Space;
    /// Puts back what the configuration space held before the reset, with
    /// the GPU not mastering the bus.
    fn restore(&self);
}

/// The configuration space after the reset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Space {
    /// It does not answer.
    Away,
    /// It answers, but not with what it held: the registers may be nowhere.
    Cleared,
    Kept,
}

/// How far a reset is, told before each part: a machine that stops has the
/// last one in its log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The power management's controller still ran, and is held.
    ControllerHeld,
    ClockOff,
    Resetting,
    /// The configuration space was cleared, and is put back.
    Restoring,
    /// It answers, with this in its memory size register.
    Answers(u32),
    Initialising,
}

/// Why a reset was not made, or did not help.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The BIOS cannot initialise the chip. Nothing was written.
    NoTable,
    /// The registers do not answer. Nothing was written: an access that is
    /// never answered resets the whole machine.
    Silent,
    /// The chip did not come back.
    Gone,
    /// The BIOS's table stopped.
    Table(atom::Error),
    /// The table ran, and the chip has no memory.
    NotPosted,
}

/// Resets the chip and has its BIOS initialise it. The answer is its video
/// memory, in MiB. The GPU does not master the bus afterwards.
///
/// The caller has seen to it that nothing else touches the GPU.
///
/// # Errors
///
/// [`Error`].
pub fn reset<B: atom::Io>(
    registers: &dyn Window,
    image: &Image,
    bios: &B,
    function: &dyn Function,
    report: &dyn Fn(Event),
) -> Result<u32, Error> {
    let clocks = match image.boot_clocks() {
        Some((engine, memory)) if engine != 0 && memory != 0 => (engine, memory),
        _ => return Err(Error::NoTable),
    };
    if image.command_table(INITIALISE).is_none() {
        return Err(Error::NoTable);
    }
    if presence(registers) == Presence::Silent {
        return Err(Error::Silent);
    }
    let image = match memory_module(registers.read32(BIOS_SCRATCH_4 as usize * 4)) {
        0 => image.clone(),
        module => image.with_memory_module(module),
    };
    let change = |r: u32, clear: u32, set: u32| {
        let at = r as usize * 4;
        registers.write32(at, registers.read32(at) & !clear | set);
    };

    // The reset does not reach the power management's controller: it would go
    // on with what it did, on a chip that is as at power on.
    let delay = |us| bios.delay_us(us);
    let mut controller = Controller::new(registers, &delay);
    if controller.is_running() {
        report(Event::ControllerHeld);
        controller.hold();
    }
    report(Event::ClockOff);
    function.master(false);
    change(reg::SCRATCH_3, 0, HUNG);
    bypass(registers, bios, &change);
    power_down(&change);

    report(Event::Resetting);
    function.request();
    bios.delay_us(100);
    // The reference reads a register at once. Here the configuration space
    // is asked first: a register read that nothing answers can reset the
    // machine, one of the configuration space does not.
    match until(bios, || {
        Some(function.space()).filter(|s| *s != Space::Away)
    }) {
        None => return Err(Error::Gone),
        Some(Space::Kept) => {}
        Some(_) => {
            report(Event::Restoring);
            function.restore();
            if function.space() != Space::Kept {
                return Err(Error::Gone);
            }
        }
    }
    let size = until(bios, || {
        Some(registers.read32(CONFIG_MEMSIZE)).filter(|size| *size != u32::MAX)
    })
    .ok_or(Error::Gone)?;
    report(Event::Answers(size));
    change(reg::SCRATCH_3, HUNG, 0);

    report(Event::Initialising);
    let mut parameters = [0; 16];
    (parameters[0], parameters[1]) = clocks;
    Interpreter::new(&image, bios)
        .run(INITIALISE, &mut parameters)
        .map_err(Error::Table)?;
    match presence(registers) {
        Presence::Posted { vram_mib } => Ok(vram_mib),
        Presence::NotPosted => Err(Error::NotPosted),
        Presence::Silent => Err(Error::Gone),
    }
}

/// Runs the engine and the memory without their clock generators
/// (`si_set_clk_bypass_mode`). As there, a change that is not told of is not
/// a failure: the reset follows either way.
fn bypass<B: atom::Io>(registers: &dyn Window, bios: &B, change: &dyn Fn(u32, u32, u32)) {
    const BYPASS: u32 = 1 << 3;
    const REQUESTED: u32 = 1 << 23;
    const SWITCH: u32 = 1 << 26;
    const CHANGED: u32 = 1 << 1;
    const MEMORY_FROM_GENERATOR: u32 = 1 << 11;
    change(reg::ENGINE_CLOCK, 0, BYPASS);
    change(reg::ENGINE_CLOCK_2, 0, REQUESTED);
    for _ in 0..WAIT_US {
        if registers.read32(reg::ENGINE_CLOCK_STATUS as usize * 4) & CHANGED != 0 {
            break;
        }
        bios.delay_us(1);
    }
    change(reg::ENGINE_CLOCK_2, REQUESTED | SWITCH, 0);
    change(reg::MEMORY_CLOCK_MODE, MEMORY_FROM_GENERATOR, 0);
}

/// Turns the engine's clock generator off (`si_spll_powerdown`).
fn power_down(change: &dyn Fn(u32, u32, u32)) {
    const BY_REGISTER: u32 = 1 << 0;
    const RESET: u32 = 1 << 0;
    const SLEEP: u32 = 1 << 1;
    change(reg::ENGINE_CLOCK_MODE, 0, BY_REGISTER);
    change(reg::ENGINE_CLOCK, 0, RESET);
    change(reg::ENGINE_CLOCK, 0, SLEEP);
    change(reg::ENGINE_CLOCK_MODE, BY_REGISTER, 0);
}

/// What `look` finds, when it does.
fn until<B: atom::Io, T>(bios: &B, look: impl Fn() -> Option<T>) -> Option<T> {
    for _ in 0..WAIT_US {
        let found = look();
        if found.is_some() {
            return found;
        }
        bios.delay_us(1);
    }
    None
}

#[cfg(test)]
#[path = "reset_tests.rs"]
mod tests;
