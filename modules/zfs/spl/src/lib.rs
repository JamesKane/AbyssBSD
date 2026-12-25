// SPDX-License-Identifier: BSD-2-Clause
//! `zfs.ko`'s porting layer (docs/storage/zfs.md §4): the names OpenZFS's C expects of the system that
//! touch this kernel. What is self-contained is FreeBSD's C (docs/storage/zfs.md §4.1).
//!
//! The functions C calls take references and pointers into storage the C owns; what makes them
//! sound is the C's own contract for each name (`condvar(9)`, `mutex(9)`, `taskq(9F)` and the
//! rest), which only the C compiled into the module relies on.
//!
//! The formatter and the task list have no kernel in them, and are tested on the host.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod fmt;
pub mod queue;

#[cfg(target_os = "none")]
mod kstat;
#[cfg(target_os = "none")]
mod lock;
#[cfg(target_os = "none")]
mod mem;
#[cfg(target_os = "none")]
mod misc;
#[cfg(target_os = "none")]
mod print;
#[cfg(target_os = "none")]
mod procfs;
#[cfg(target_os = "none")]
mod stubs;
#[cfg(target_os = "none")]
mod taskq;
#[cfg(target_os = "none")]
mod thread;
#[cfg(target_os = "none")]
mod time;
#[cfg(target_os = "none")]
mod uio;
#[cfg(target_os = "none")]
mod va;

#[cfg(target_os = "none")]
pub use kernel::{Ledger, ledger, report, start, stop};
#[cfg(target_os = "none")]
pub use mem::{allocate, allocate_nowait, release, release_retained};

#[cfg(target_os = "none")]
mod kernel {
    use sched::Sleepable;

    use crate::{mem, taskq, thread};

    /// What the C holds of the porting layer's.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Ledger {
        /// Allocations not freed, and their bytes.
        pub allocations: usize,
        pub bytes: usize,
        /// Threads it started that have not ended.
        pub threads: usize,
        /// Keys of thread-specific data, whose destructors are the C's.
        pub keys: usize,
        /// Statistics still shown as sysctls, whose readers are the module's code.
        pub statistics: usize,
    }

    /// What is outstanding.
    #[must_use]
    pub fn ledger() -> Ledger {
        let (allocations, bytes) = mem::outstanding();
        Ledger {
            allocations,
            bytes,
            threads: thread::live(),
            keys: thread::keys(),
            statistics: crate::kstat::shown(),
        }
    }

    /// Says what was left behind.
    pub fn report(left: &Ledger) {
        crate::print::warn(
            alloc::format!(
                "zfs: left behind: {} allocations ({} bytes), {} threads, {} data keys, \
                 {} statistics\n",
                left.allocations,
                left.bytes,
                left.threads,
                left.keys,
                left.statistics
            )
            .as_bytes(),
        );
    }

    /// Readies the layer, before any C that uses it runs.
    pub fn start(s: &Sleepable) -> Result<(), abi::errno::Errno> {
        thread::start()?;
        taskq::start(s);
        Ok(())
    }

    /// Takes down what [`start`] made. Call once all of the C's own threads, queues and
    /// memory are gone; what is left is reported, and returned.
    pub fn stop(s: &Sleepable) -> Ledger {
        taskq::stop(s);
        thread::stop(s);
        mem::close_pool();
        crate::kstat::stop(s);
        ledger()
    }
}
