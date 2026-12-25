// SPDX-License-Identifier: BSD-2-Clause
//! ZFS's operating-system layer (docs/storage/zfs.md §3): what FreeBSD keeps in
//! `module/os/freebsd`, with those files as the behavior reference. Each file here says which.
//!
//! What C calls is exported by its C name; the porting layer's stubs hold the names not
//! written yet.

mod abd;
mod arc;
mod control;
mod create;
pub(crate) mod cred;
mod crypto;
mod disk;
mod file;
mod params;
mod refused;
pub(crate) mod root;
mod sha2;
mod spa;
pub(crate) mod stack;
mod system;
mod unmounted;
mod user;
mod zlib;
mod zvol;

pub(crate) use arc::set_ready;
pub(crate) use params::{publish, retire, tune};
pub(crate) use system::busy;
