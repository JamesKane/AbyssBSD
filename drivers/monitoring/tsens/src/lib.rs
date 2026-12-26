// SPDX-License-Identifier: BSD-2-Clause
//! `tsens`: Qualcomm's on-die temperature sensors (TSENS version 2), as the
//! SC8280XP has them: four controllers of up to sixteen sensors.
//!
//! - `dev.tsens.N.<name>`: a sensor's temperature (deciKelvin, the `IK`
//!   format, which `sysctl` prints in Celsius), named for what it is beside
//!   (`cpu4-0`, `gpuss-1`, `mem-0`), or `sensorN` where the firmware does not
//!   name it.
//! - `dev.cpu.N.temperature`: the hottest of CPU N's sensors.
//!
//! Every second each controller's sensors are looked at. One at 110 °C is
//! logged and sent to `devd` (`system=tsens subsystem=Thermal`,
//! `notify=0xcc`, as `coretemp` does); if it stays there for three looks the
//! system powers off, as for a critical `acpi_tz` zone.
//!
//! The firmware sets the controllers up. The driver only reads: thresholds and
//! interrupts stay as the firmware left them.
//!
//! No ACPI device stands for the controllers; the platform description
//! (`platform/qualcomm/sc8280xp`) names them and `acpi0` adds them.
//!
//! - [`hw`]: the registers, the names, and the watch.
//! - [`driver`]: the driver, `tsensN`.
//!
//! FreeBSD has no driver for them. Behavior reference: OpenBSD's
//! sys/dev/fdt/qctsens.c (Patrick Wildt, ISC licence), and the registers of a
//! Radxa Dragon Q8B
//! (docs/hardware/radxa-dragon-q8b/dumps/freebsd/qcpeek-out.txt).

#![no_std]
#![forbid(unsafe_code)]

pub use driver::DRIVER;

extern crate alloc;

pub mod driver;
pub mod hw;

#[cfg(test)]
mod tests;
