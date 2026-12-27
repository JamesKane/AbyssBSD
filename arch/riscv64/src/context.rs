// SPDX-License-Identifier: BSD-2-Clause
//! Context switching: the callee-saved registers of the standard calling
//! convention (`s0`-`s11`), the return address and the stack pointer, in
//! `hal::Context`'s words in that order. `tp` is the CPU's, not the thread's,
//! and `gp` is not used by the kernel.

use core::arch::global_asm;

global_asm!(
    ".pushsection .text.abyss_context_switch, \"ax\"",
    ".global abyss_context_switch",
    ".type abyss_context_switch, @function",
    "abyss_context_switch:",
    "sd s0, 0(a0)",
    "sd s1, 8(a0)",
    "sd s2, 16(a0)",
    "sd s3, 24(a0)",
    "sd s4, 32(a0)",
    "sd s5, 40(a0)",
    "sd s6, 48(a0)",
    "sd s7, 56(a0)",
    "sd s8, 64(a0)",
    "sd s9, 72(a0)",
    "sd s10, 80(a0)",
    "sd s11, 88(a0)",
    "sd ra, 96(a0)",
    "sd sp, 104(a0)",
    "ld s0, 0(a1)",
    "ld s1, 8(a1)",
    "ld s2, 16(a1)",
    "ld s3, 24(a1)",
    "ld s4, 32(a1)",
    "ld s5, 40(a1)",
    "ld s6, 48(a1)",
    "ld s7, 56(a1)",
    "ld s8, 64(a1)",
    "ld s9, 72(a1)",
    "ld s10, 80(a1)",
    "ld s11, 88(a1)",
    "ld ra, 96(a1)",
    "ld sp, 104(a1)",
    "ret",
    ".size abyss_context_switch, . - abyss_context_switch",
    // A new thread's first code: s1 = entry, s2 = its argument.
    ".global abyss_thread_start",
    ".type abyss_thread_start, @function",
    "abyss_thread_start:",
    "mv a0, s2",
    "jalr s1",
    "ebreak",
    ".size abyss_thread_start, . - abyss_thread_start",
    ".popsection",
);

unsafe extern "C" {
    fn abyss_thread_start();
}

pub(crate) fn init(c: &mut [u64; 16], stack_top: u64, entry: hal::ThreadEntry, arg: usize) {
    *c = [0; 16];
    // s0 = 0 ends a backtrace.
    c[1] = entry as *const () as u64;
    c[2] = arg as u64;
    c[12] = abyss_thread_start as *const () as u64;
    c[13] = stack_top & !0xf;
}
