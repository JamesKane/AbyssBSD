// SPDX-License-Identifier: BSD-2-Clause
//! `panthor.ko`: the Sky1's Mali GPU driver as a loadable module (docs/drivers/modules.md §5.2). The
//! driver crate is the one the kernel links in; `cargo xtask` links this shim with it into a
//! module that imports the kernel's symbols.

#![no_std]

module::module!(
    name: "panthor",
    version: 1,
    drivers: [panthor_driver::POWER_DRIVER, panthor_driver::DRIVER],
    depends: ["drmn"],
);
