// SPDX-License-Identifier: BSD-2-Clause
//! `msm.ko`: the driver of Qualcomm's Adreno graphics processors as a loadable module
//! (docs/drivers/modules.md §5.2). The driver crate is the one the kernel's table tests link in;
//! `cargo xtask` links this shim with it into a module that imports the kernel's symbols.

#![no_std]

module::module!(
    name: "msm",
    version: 1,
    drivers: [adreno_driver::DRIVER],
    depends: ["drmn"],
);
