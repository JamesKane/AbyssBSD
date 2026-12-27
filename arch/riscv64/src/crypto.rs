// SPDX-License-Identifier: BSD-2-Clause
//! The AES and GHASH routines `hal::crypto` names. RISC-V's scalar and vector
//! cryptography extensions are not used: `available` says no, and `sys/crypto`
//! then uses its own code. The symbols are here for the linker; a call is a
//! breakpoint trap.

use core::arch::global_asm;

global_asm!(
    ".pushsection .text.abyss_crypto, \"ax\"",
    ".global abyss_aes_ecb_encrypt",
    ".global abyss_aes_ctr32",
    ".global abyss_aes_cbc_encrypt",
    ".global abyss_aes_cbc_decrypt",
    ".global abyss_ghash",
    "abyss_aes_ecb_encrypt:",
    "abyss_aes_ctr32:",
    "abyss_aes_cbc_encrypt:",
    "abyss_aes_cbc_decrypt:",
    "abyss_ghash:",
    "ebreak",
    ".popsection",
);

pub(crate) const fn available() -> bool {
    false
}
