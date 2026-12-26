// SPDX-License-Identifier: BSD-2-Clause
//! The rules of processes, apart from the kernel that runs them
//! (docs/designs/process-core.md): state and what changes it, without
//! locks, sleeping, or `unsafe`. The kernel keeps each structure under a
//! lock of its own and does what the rules say once it has let go.
//!
//! - [`family`]: every process, what it is to the others, and its life.
//! - [`job`]: what stops a process or holds its threads, and what its
//!   parent has yet to hear.
//! - [`signal`]: the dispositions, and the signals waiting for delivery.
//! - [`usage`]: what threads and processes have used, and its sums.
//!
//! Behavior reference: sys/kern/kern_sig.c, sys/kern/kern_thread.c,
//! sys/kern/kern_exit.c.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod family;
pub mod job;
pub mod signal;
pub mod usage;
