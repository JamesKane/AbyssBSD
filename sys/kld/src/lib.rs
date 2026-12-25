// SPDX-License-Identifier: BSD-2-Clause
//! Loading modules (docs/drivers/modules.md §7): a module file is checked and relocated ([`image`]), and
//! the files loaded and the modules in them are kept in a table ([`files`]) that answers the
//! `kld*` and `mod*` system calls. Mapping the image, running it, and registering its drivers are
//! the kernel's (`kernel/src/kld.rs`).
//!
//! FreeBSD's counterparts are `kern_linker.c` and `kern_module.c`; the loading itself is not
//! theirs, since a module here is a shared object of one build and not a relocatable object.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod files;
pub mod image;

#[cfg(test)]
mod tests;
