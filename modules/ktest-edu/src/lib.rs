// SPDX-License-Identifier: BSD-2-Clause
//! `ktest_edu.ko`: the test driver for QEMU's `edu` device as a loadable module (docs/MODULES.md §9).

#![no_std]

module::module!(
    name: "ktest_edu",
    version: 1,
    drivers: [edu::DRIVER],
);
