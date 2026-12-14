// SPDX-License-Identifier: BSD-2-Clause
//! ZFS's operating-system layer (ADR-0038 decision 5): what FreeBSD keeps in
//! `module/os/freebsd`, with those files as the behavior reference. Each file here says which.
//!
//! What C calls is exported by its C name; the porting layer's stubs hold the names not
//! written yet.

mod abd;
mod arc;
mod sha2;
mod system;

pub(crate) use arc::set_ready;
pub(crate) use system::busy;
