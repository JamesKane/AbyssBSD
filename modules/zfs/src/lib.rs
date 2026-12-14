// SPDX-License-Identifier: BSD-2-Clause
//! `zfs.ko`: OpenZFS's portable C on a porting layer in Rust (docs/ZFS.md, ADR-0038).

#![no_std]

#[cfg(target_os = "none")]
extern crate alloc;

#[cfg(target_os = "none")]
mod context;
#[cfg(target_os = "none")]
mod os;

module::module!(
    name: "zfs",
    version: 1,
    drivers: [],
    load: context::load,
    unload: context::unload,
);
