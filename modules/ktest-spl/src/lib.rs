// SPDX-License-Identifier: BSD-2-Clause
//! `ktest_spl.ko`: `zfs.ko`'s porting layer with a test of it in C, against the headers
//! OpenZFS is compiled with (docs/storage/zfs.md §4). Loading runs the test, and fails with
//! the failing line in the console; unloading ends a thread the load left waiting, and
//! fails if anything of the test's is still out.

#![no_std]

#[cfg(target_os = "none")]
mod context;

module::module!(
    name: "ktest_spl",
    version: 1,
    drivers: [],
    load: context::load,
    unload: context::unload,
);
