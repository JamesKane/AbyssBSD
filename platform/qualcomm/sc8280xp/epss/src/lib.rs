// SPDX-License-Identifier: BSD-2-Clause
//! `epss`: the CPUs' clock on Qualcomm's SC8280XP, a cpufreq(4) driver.
//!
//! The chip's "embedded power subsystem" runs each group of four cores, its
//! clock and voltage, from a table of steps the firmware wrote. The OS votes
//! for a step by its number. The hardware lowers the clock by itself when the
//! cores are too hot.
//!
//! - `dev.cpu.0.freq`, `dev.cpu.4.freq` and `freq_levels`: as cpufreq(4) has
//!   them, for the small cores (CPUs 0 to 3) and the big ones (4 to 7).
//! - `dev.epss.N.current_mhz`: the clock the hardware runs the group at.
//! - `dev.epss.N.freq_settings`: the steps.
//!
//! The firmware leaves both groups voting for the fastest step, or near it.
//! Attaching changes nothing, and detaching gives the firmware's votes back.
//!
//! No ACPI device stands for the groups; the platform description names them
//! and `acpi0` adds them.
//!
//! - [`hw`]: a group over its registers.
//! - [`driver`]: the driver, `epssN`.
//!
//! FreeBSD has no driver for it. Behavior reference: OpenBSD's
//! sys/dev/fdt/qccpu.c (Dale Rahn, ISC licence), and the registers of a Radxa
//! Dragon Q8B (docs/hardware/radxa-dragon-q8b/dumps/freebsd/qcpeek-out.txt).

#![no_std]
#![forbid(unsafe_code)]

pub use driver::DRIVER;

extern crate alloc;

pub mod driver;
pub mod hw;

#[cfg(test)]
mod tests;
