// SPDX-License-Identifier: BSD-2-Clause
//! `setjmp` and `longjmp` by their C names, for the foreign C a module links: OpenZFS's Lua
//! raises its errors with them. The buffer holds the registers a call preserves, the stack
//! pointer and where `setjmp` returns to; the C declares it as 22 words
//! (`contrib/openzfs-abyss`'s `jmp_buf`), of which these use fewer. No floating-point register
//! is among them: the C is built without any.
//!
//! Behavior reference: the C standard, and the System V, Arm 64-bit and RISC-V procedure
//! call standards for which registers a call preserves.

#![no_std]

#[cfg(all(target_os = "none", target_arch = "x86_64"))]
core::arch::global_asm!(
    ".globl setjmp",
    ".type setjmp, @function",
    "setjmp:",
    "mov [rdi], rbx",
    "mov [rdi + 8], rbp",
    "mov [rdi + 16], r12",
    "mov [rdi + 24], r13",
    "mov [rdi + 32], r14",
    "mov [rdi + 40], r15",
    // The stack pointer as it will be once this has returned.
    "lea rax, [rsp + 8]",
    "mov [rdi + 48], rax",
    "mov rax, [rsp]",
    "mov [rdi + 56], rax",
    "xor eax, eax",
    "ret",
    ".size setjmp, . - setjmp",
    ".globl longjmp",
    ".type longjmp, @function",
    "longjmp:",
    "mov rbx, [rdi]",
    "mov rbp, [rdi + 8]",
    "mov r12, [rdi + 16]",
    "mov r13, [rdi + 24]",
    "mov r14, [rdi + 32]",
    "mov r15, [rdi + 40]",
    // `setjmp` returns the value given, and 1 for 0.
    "mov eax, esi",
    "test eax, eax",
    "jnz 2f",
    "mov eax, 1",
    "2:",
    "mov rsp, [rdi + 48]",
    "jmp qword ptr [rdi + 56]",
    ".size longjmp, . - longjmp",
);

#[cfg(all(target_os = "none", target_arch = "riscv64"))]
core::arch::global_asm!(
    ".globl setjmp",
    ".type setjmp, @function",
    "setjmp:",
    "sd ra, 0(a0)",
    "sd sp, 8(a0)",
    "sd s0, 16(a0)",
    "sd s1, 24(a0)",
    "sd s2, 32(a0)",
    "sd s3, 40(a0)",
    "sd s4, 48(a0)",
    "sd s5, 56(a0)",
    "sd s6, 64(a0)",
    "sd s7, 72(a0)",
    "sd s8, 80(a0)",
    "sd s9, 88(a0)",
    "sd s10, 96(a0)",
    "sd s11, 104(a0)",
    "li a0, 0",
    "ret",
    ".size setjmp, . - setjmp",
    ".globl longjmp",
    ".type longjmp, @function",
    "longjmp:",
    "ld ra, 0(a0)",
    "ld sp, 8(a0)",
    "ld s0, 16(a0)",
    "ld s1, 24(a0)",
    "ld s2, 32(a0)",
    "ld s3, 40(a0)",
    "ld s4, 48(a0)",
    "ld s5, 56(a0)",
    "ld s6, 64(a0)",
    "ld s7, 72(a0)",
    "ld s8, 80(a0)",
    "ld s9, 88(a0)",
    "ld s10, 96(a0)",
    "ld s11, 104(a0)",
    // `setjmp` returns the value given, and 1 for 0.
    "seqz a0, a1",
    "add a0, a0, a1",
    "ret",
    ".size longjmp, . - longjmp",
);

#[cfg(all(target_os = "none", target_arch = "aarch64"))]
core::arch::global_asm!(
    ".globl setjmp",
    ".type setjmp, @function",
    "setjmp:",
    "stp x19, x20, [x0]",
    "stp x21, x22, [x0, #16]",
    "stp x23, x24, [x0, #32]",
    "stp x25, x26, [x0, #48]",
    "stp x27, x28, [x0, #64]",
    "stp x29, x30, [x0, #80]",
    "mov x2, sp",
    "str x2, [x0, #96]",
    "mov w0, #0",
    "ret",
    ".size setjmp, . - setjmp",
    ".globl longjmp",
    ".type longjmp, @function",
    "longjmp:",
    "ldp x19, x20, [x0]",
    "ldp x21, x22, [x0, #16]",
    "ldp x23, x24, [x0, #32]",
    "ldp x25, x26, [x0, #48]",
    "ldp x27, x28, [x0, #64]",
    "ldp x29, x30, [x0, #80]",
    "ldr x2, [x0, #96]",
    "mov sp, x2",
    // `setjmp` returns the value given, and 1 for 0.
    "cmp w1, #0",
    "csinc w0, w1, wzr, ne",
    "ret",
    ".size longjmp, . - longjmp",
);
