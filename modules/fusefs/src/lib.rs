// SPDX-License-Identifier: BSD-2-Clause
//! `fusefs.ko`: file systems whose server is a program (docs/storage/fusefs.md). What it decides without
//! a kernel is in `fusefs-engine`; here are its load and unload ([`context`]), `/dev/fuse`
//! ([`device`]), a session's sleepers ([`session`]), and the file system type ([`mount`]) with
//! its files ([`fs`]).

#![no_std]

#[cfg(target_os = "none")]
extern crate alloc;

#[cfg(target_os = "none")]
mod context;
#[cfg(target_os = "none")]
mod device;
#[cfg(target_os = "none")]
mod file;
#[cfg(target_os = "none")]
mod fs;
#[cfg(target_os = "none")]
mod kernel;
#[cfg(target_os = "none")]
mod mount;
#[cfg(target_os = "none")]
mod session;

#[cfg(target_os = "none")]
module::module!(
    name: "fusefs",
    version: 1,
    drivers: [],
    load: context::load,
    unload: context::unload,
);
