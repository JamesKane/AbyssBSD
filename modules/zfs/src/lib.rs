// SPDX-License-Identifier: BSD-2-Clause
//! `zfs.ko`: OpenZFS's portable C on a porting layer in Rust (docs/storage/zfs.md, docs/storage/zfs.md §2).

#![no_std]

#[cfg(target_os = "none")]
extern crate alloc;

// The C's Lua needs `setjmp` and `longjmp` linked in.
#[cfg(target_os = "none")]
extern crate arch_setjmp;

#[cfg(target_os = "none")]
mod context;
#[cfg(target_os = "none")]
mod os;
#[cfg(target_os = "none")]
mod zpl;

module::module!(
    name: "zfs",
    version: 1,
    drivers: [],
    load: context::load,
    unload: context::unload,
);
