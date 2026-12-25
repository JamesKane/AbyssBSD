// SPDX-License-Identifier: BSD-2-Clause
//! `pf.ko`: the packet filter (docs/net/pf.md). What it decides is in
//! `pf-engine`; here are its load and unload, `/dev/pf`, and the netlink
//! family `pfctl`.

#![no_std]

#[cfg(target_os = "none")]
extern crate alloc;

#[cfg(target_os = "none")]
mod context;

module::module!(
    name: "pf",
    version: 1,
    drivers: [],
    load: context::load,
    unload: context::unload,
);
