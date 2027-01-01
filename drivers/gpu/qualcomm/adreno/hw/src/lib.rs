// SPDX-License-Identifier: BSD-2-Clause
//! Qualcomm's Adreno 690 (the graphics processor of the SC8280XP, on the Radxa Dragon Q8B),
//! without hardware: the image of its management unit's firmware, the message queues the host
//! shares with that unit, and the tables of frequencies and power votes it is given.
//!
//! The management unit (GMU) is a small processor beside the graphics core that switches the
//! core's power and clocks. The host loads its firmware, starts it, and talks to it through
//! queues in shared memory ([`hfi`]).
//!
//! Everything read from the device, its firmware file or the shared memory is untrusted: a value
//! that cannot be right is an error, never a panic.
//!
//! Written from the clean-room specification in `~/Projects/OS/chinese-wall/specs/adreno-a690`
//! (chapter 02). The unit tests run the code against a model written from the same
//! specification, so they show the code agrees with it, not that the silicon does.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod core3d;
pub mod gmu;
pub mod gmu_fw;
pub mod hfi;
pub mod power;
pub mod ring;
pub mod smmu;
pub mod space;
pub mod uapi;
pub mod votes;

#[cfg(test)]
mod core3d_tests;
#[cfg(test)]
mod gmu_fw_tests;
#[cfg(test)]
mod gmu_tests;
#[cfg(test)]
mod hfi_tests;
#[cfg(test)]
mod power_tests;
#[cfg(test)]
mod smmu_tests;
#[cfg(test)]
mod uapi_tests;
#[cfg(test)]
mod votes_tests;

/// The Adreno 690's chip number.
pub const A690: u32 = 0x0609_0000;

/// The chip number as the management unit wants it (02 §2.1): the two low bytes each moved up
/// to a nibble.
#[must_use]
pub fn gmu_chip_id(chip: u32) -> u32 {
    (chip & 0xFFFF_0000) | ((chip << 4) & 0xF000) | ((chip << 8) & 0x0F00)
}
