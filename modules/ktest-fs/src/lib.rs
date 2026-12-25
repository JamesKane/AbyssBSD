// SPDX-License-Identifier: BSD-2-Clause
//! `ktest_fs.ko`: a file system type a module provides, `ktestfs`, for what the virtual file
//! system gives modules (docs/storage/vfs.md §16, K1): a type registered at load and refused unload
//! while anything of a mount of it is left, its own `MNT_UPDATE`, and flags it sets on its
//! mount itself. Its tree is fixed: a root directory holding `hello`.

#![no_std]

#[cfg(target_os = "none")]
mod fs;

#[cfg(target_os = "none")]
module::module!(
    name: "ktest_fs",
    version: 1,
    drivers: [],
    load: fs::load,
    unload: fs::unload,
);
