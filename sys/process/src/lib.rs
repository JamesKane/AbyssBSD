// SPDX-License-Identifier: BSD-2-Clause
//! The rules of processes, apart from the kernel that runs them
//! (docs/designs/process-core.md): state and what changes it, without
//! locks, sleeping, or `unsafe`. The kernel keeps each structure under a
//! lock of its own and does what the rules say once it has let go.
//!
//! - [`signal`]: the dispositions, and the signals waiting for delivery.
//!
//! Behavior reference: sys/kern/kern_sig.c.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod signal;
