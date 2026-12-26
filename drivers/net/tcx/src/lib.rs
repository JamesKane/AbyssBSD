// SPDX-License-Identifier: BSD-2-Clause
//! `tcx`: the two 2.5 GbE ports of Toshiba's TC956x, a PCIe switch with an
//! Ethernet endpoint behind it. The Radxa Dragon Q8B's NICs.
//!
//! Each port is a PCI function with a Synopsys XGMAC2, its physical coding
//! sublayer (XPCS), a SerDes, and a Qualcomm QCA8081 PHY on a management bus of
//! its own. The clocks, resets, SerDes mode and PHY reset pins of both ports
//! are in the first function's registers, which it lends the second
//! ([`driver`]).
//!
//! - [`hw`]: a port over its registers: clocks and resets, the PHY, the
//!   SerDes at each speed, the MAC, its queues, and the interrupt mask.
//! - [`ring`]: the descriptor rings.
//! - [`driver`]: `tcxN`, the PCI driver and its interface.
//! - [`regs`]: the registers and their bits.
//!
//! No emulator models the chip, so [`hw`] and [`ring`] are tested on the host
//! against a model of the register protocol.
//!
//! FreeBSD has no driver for it. Behavior reference: the clean-room
//! specification `tc956x` (01 to 03), and
//! `docs/hardware/radxa-dragon-q8b/ethernet-tc956x.md`.

#![no_std]
#![forbid(unsafe_code)]

pub use driver::DRIVER;

extern crate alloc;

pub mod driver;
pub mod hw;
pub mod regs;
pub mod ring;

#[cfg(test)]
mod tests;
