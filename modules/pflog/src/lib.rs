// SPDX-License-Identifier: BSD-2-Clause
//! `pflog.ko`: the `pflog` interfaces, on which `pf.ko` tells what it logged
//! (docs/net/pf.md). They are the kernel's own (`net::pflog`), so that none of
//! this module's code is left in one; it says from when until when there are
//! any.
//!
//! Unlike FreeBSD's it does not load `pf` too: without that it has nothing to
//! tell.

#![no_std]

#[cfg(target_os = "none")]
mod context {
    use abi::errno::Errno;
    use sched::Sleepable;

    pub(crate) fn load(_: &Sleepable) -> Result<(), Errno> {
        net::pflog::attach(net::realtime());
        Ok(())
    }

    pub(crate) fn unload(_: &Sleepable) -> Result<(), Errno> {
        net::pflog::detach();
        Ok(())
    }
}

module::module!(
    name: "pflog",
    version: 1,
    drivers: [],
    load: context::load,
    unload: context::unload,
);
