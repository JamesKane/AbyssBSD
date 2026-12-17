// SPDX-License-Identifier: BSD-2-Clause
//! `re`: the Realtek RTL8168H/8111H Gigabit Ethernet controller, as
//! FreeBSD's `re` drives that revision. The Dell OptiPlex 3060's port is
//! one (tests/corpus/opt3060).
//!
//! - [`hw`]: identification, reset, the station address, MII access, the
//!   init sequence, the receive filter, `re_stop`, over [`hw::Regs`]; and
//!   the receive interrupt's moderation.
//! - [`phy`]: the internal PHY, as `rgephy` drives it.
//! - [`ring`]: the descriptor rings.
//! - [`driver`]: `reN`, the PCI driver and its interface.
//!
//! Only the 8168H is driven (hardware revision 0x54000000): FreeBSD's
//! driver takes other paths for most other revisions, and none is in a
//! machine we have. Not here: jumbo frames, Wake-on-LAN, and TSO (which
//! FreeBSD leaves off, as it "is known to generate corrupted TCP
//! segments"). No emulator models these chips, so the programming is
//! tested on the host against a model of the chip.
//!
//! Behavior reference: sys/dev/re/if_re.c, sys/dev/rl/if_rlreg.h,
//! sys/dev/mii/rgephy.c (15.2 and 16 drive this revision alike).

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod driver;
pub mod hw;
pub mod phy;
pub mod regs;
pub mod ring;

pub use driver::DRIVER;

#[cfg(test)]
mod tests;
