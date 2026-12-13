// SPDX-License-Identifier: BSD-2-Clause
//! `zfs.ko`'s porting layer (docs/ZFS.md §5): the names OpenZFS's C expects of the system that
//! touch this kernel. What is self-contained is FreeBSD's C (ADR-0038 decision 7).

#![no_std]
#![cfg(target_os = "none")]

mod stubs;
mod va;
pub use stubs::set_cpus;
