// SPDX-License-Identifier: BSD-2-Clause
//! `sdhci`: SD card controllers that follow the SD Host Controller
//! standard. The card itself is the `mmc` crate's.
//!
//! - [`slot`]: a slot over its registers, which is all the standard covers.
//! - [`watch`]: its thread, for cards that come and go.
//! - [`pci`]: `sdhci_pci`; [`acpi`]: `sdhci_acpi`.
//!
//! Differences from FreeBSD's driver, all in docs/overview/deviations.md: data goes
//! by descriptors or through the port, never by the older DMA; the 1.8 V
//! signalling and the speeds that need it are left out.
//!
//! Behavior reference: sys/dev/sdhci/sdhci.c, sdhci_pci.c, sdhci_acpi.c.

#![no_std]
// The tests have memory for the simulated controller's DMA; the driver has
// no unsafe code.
#![cfg_attr(not(test), forbid(unsafe_code))]
#![cfg_attr(test, deny(unsafe_code))]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod acpi;
pub mod pci;
pub mod reg;
pub mod slot;
pub mod watch;

#[cfg(test)]
#[allow(unsafe_code)]
mod tests;
