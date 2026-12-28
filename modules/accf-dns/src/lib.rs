// SPDX-License-Identifier: BSD-2-Clause
//! `accf_dns.ko`: the accept filter `dnsready` (docs/net/networking.md §14). It is the kernel's own
//! (`inet::accf`), so that none of this module's code is left in a listener; it says from when
//! until when it can be asked for.

#![no_std]

#[cfg(target_os = "none")]
mod context {
    use abi::errno::Errno;
    use inet::accf::{self, Filter};
    use sched::Sleepable;

    pub(crate) fn load(_: &Sleepable) -> Result<(), Errno> {
        accf::attach(Filter::Dns);
        Ok(())
    }

    pub(crate) fn unload(_: &Sleepable) -> Result<(), Errno> {
        accf::detach(Filter::Dns)
    }
}

module::module!(
    name: "accf_dns",
    version: 1,
    drivers: [],
    load: context::load,
    unload: context::unload,
);
