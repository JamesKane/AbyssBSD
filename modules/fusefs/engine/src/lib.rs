// SPDX-License-Identifier: BSD-2-Clause
//! What `fusefs.ko` decides without a kernel (docs/storage/fusefs.md): the messages of the FUSE protocol
//! ([`wire`]), a session's queues and what a daemon's writes do to them ([`session`]), what the
//! two sides agree on at the start ([`agree`]), the mount options ([`options`]), and what is
//! known of a file ([`node`]) and of names ([`names`]).
//!
//! A daemon is an ordinary user's program: nothing it sends is trusted.
//!
//! Behavior reference: FreeBSD release/15.2.0, sys/fs/fuse. The message formats are
//! `fuse_kernel.h`'s, used under its BSD-2-Clause licence.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod agree;
pub mod errnos;
pub mod names;
pub mod node;
pub mod options;
pub mod session;
#[cfg(test)]
mod tests;
pub mod wire;
pub mod xattr;
