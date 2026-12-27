// SPDX-License-Identifier: BSD-2-Clause
//! SHA-2's block functions under the names OpenZFS gives its assembly. Its x86_64 one and
//! aarch64's `armv7` one say every processor supports them, so it measures them at load and
//! may checksum every block with them: these are the kernel's own compression functions.
//! riscv64 has none: OpenZFS uses its portable C there.
//!
//! Behavior reference: OpenZFS's module/icp/algs/sha2/sha2_generic.c, for the contract: the
//! state words, and whole blocks by their count.

#![cfg(not(target_arch = "riscv64"))]

/// # Safety
/// `state` holds eight words and `data` `blocks` blocks of `N` bytes.
unsafe fn each<const N: usize, T>(
    state: *mut [T; 8],
    data: *const u8,
    blocks: usize,
    compress: impl Fn(&mut [T; 8], &[u8; N]),
) {
    // SAFETY: the caller's contract; a block is bytes, at any alignment.
    unsafe {
        let state = &mut *state;
        for block in core::slice::from_raw_parts(data.cast::<[u8; N]>(), blocks) {
            compress(state, block);
        }
    }
}

/// # Safety
/// As [`each`].
#[cfg_attr(
    target_arch = "x86_64",
    unsafe(export_name = "zfs_sha256_transform_x64")
)]
#[cfg_attr(
    target_arch = "aarch64",
    unsafe(export_name = "zfs_sha256_block_armv7")
)]
unsafe extern "C" fn sha256(state: *mut [u32; 8], data: *const u8, blocks: usize) {
    // SAFETY: the caller's contract.
    unsafe { each(state, data, blocks, crypto::sha256::compress) };
}

/// # Safety
/// As [`each`].
#[cfg_attr(
    target_arch = "x86_64",
    unsafe(export_name = "zfs_sha512_transform_x64")
)]
#[cfg_attr(
    target_arch = "aarch64",
    unsafe(export_name = "zfs_sha512_block_armv7")
)]
unsafe extern "C" fn sha512(state: *mut [u64; 8], data: *const u8, blocks: usize) {
    // SAFETY: the caller's contract.
    unsafe { each(state, data, blocks, crypto::sha512::compress) };
}
