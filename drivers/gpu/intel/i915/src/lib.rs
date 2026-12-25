// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! Intel graphics, display and engine generation 9.5, without a kernel in it
//! (docs/graphics/intel-uhd630.md): what the registers and the firmware's tables mean.
//! The driver, `drmn-intel`, does the reading.
//!
//! The reference is the MIT-licensed `i915` of FreeBSD's `drm-kmod`.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod checker;
pub mod clock;
pub mod commands;
pub mod context;
pub mod display;
pub mod dp;
pub mod engine;
pub mod first_state;
pub mod gmbus;
pub mod gtt;
pub mod interrupt;
pub mod mailbox;
#[cfg(test)]
mod model;
pub mod modeset;
pub mod packet;
pub mod plane;
pub mod pll;
pub mod queue;
pub mod regs;
pub mod rest;
pub mod sound;
pub mod space;
pub mod speed;
pub mod vbt;
pub mod wake;
pub mod watermark;
pub mod workarounds;

/// Intel's PCI vendor ID.
pub const VENDOR: u16 = 0x8086;

/// The size of BAR 0: registers in the lower half, the global page table's
/// entries in the upper.
pub const BAR0_LEN: u64 = 0x100_0000;

/// A GPU this driver knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chip {
    /// Coffee Lake-S with 24 execution units or fewer (UHD Graphics 630).
    CoffeeLakeS,
}

impl Chip {
    /// The chip with this PCI device ID. Only what has been run is listed.
    #[must_use]
    pub const fn from_device_id(device: u16) -> Option<Self> {
        match device {
            0x3e91 => Some(Self::CoffeeLakeS),
            _ => None,
        }
    }

    /// Its name, for people.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::CoffeeLakeS => "Coffee Lake-S GT2",
        }
    }
}

/// Reads of the register half of BAR 0.
pub trait Registers {
    /// The 32-bit register at byte `offset`, `None` outside the window.
    fn read(&self, offset: u32) -> Option<u32>;
}

/// Writes to it.
pub trait Write {
    /// Sets the 32-bit register at byte `offset`; one outside the window is
    /// not written.
    fn write(&self, offset: u32, value: u32);
}
