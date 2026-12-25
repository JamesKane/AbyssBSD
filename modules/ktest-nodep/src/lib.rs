// SPDX-License-Identifier: BSD-2-Clause
//! `ktest_nodep.ko`: a module that depends on one there is not, for the load that must fail
//! (docs/drivers/modules.md §9).

#![no_std]

module::module!(
    name: "ktest_nodep",
    version: 1,
    drivers: [edu::DRIVER],
    depends: ["ktest_absent"],
);
