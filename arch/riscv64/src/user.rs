// SPDX-License-Identifier: BSD-2-Clause
//! User mode: entering it, reaching its memory, the signal trampoline, and a
//! test program.
//!
//! The kernel may touch user pages only while `sstatus.SUM` is set, which the
//! routines here do around their accesses and nothing else does. The trap
//! entry clears it, so that what an interrupt or a fault runs is without it,
//! and the return puts it back from the frame. Unlike arm64's unprivileged
//! loads and stores these would reach kernel memory too: the caller checks the
//! range (`hal::uaccess`).
//!
//! Behavior reference: sys/riscv/riscv/copyinout.S, support.S, locore.S.

use core::arch::{asm, global_asm};

use hal::uaccess::{Fault, UserMemory};

/// `SYS_sigreturn`.
pub const SYS_SIGRETURN: u64 = 417;
/// `SYS_exit`.
pub const SYS_EXIT: u64 = 1;
/// Offset of the saved context in `struct sigframe`, after the `siginfo`.
pub const SIGF_UC: u64 = 80;

global_asm!(
    ".section .rodata.sigcode, \"a\"",
    ".balign 16",
    ".global abyss_sigcode",
    "abyss_sigcode:",
    "mv a0, sp",
    "addi a0, a0, {uc}",
    "1: li t0, {sigreturn}",
    "ecall",
    "li t0, {exit}",
    "ecall",
    "j 1b",
    ".global abyss_sigcode_end",
    "abyss_sigcode_end:",
    uc = const SIGF_UC,
    sigreturn = const SYS_SIGRETURN,
    exit = const SYS_EXIT,
);

unsafe extern "C" {
    static abyss_sigcode: u8;
    static abyss_sigcode_end: u8;
}

/// The signal trampoline, which handlers return to.
#[must_use]
pub fn sigcode() -> &'static [u8] {
    let start = &raw const abyss_sigcode;
    let end = &raw const abyss_sigcode_end;
    // SAFETY: the two symbols bracket the trampoline in read-only data.
    unsafe { core::slice::from_raw_parts(start, end.offset_from_unsigned(start)) }
}

/// Lets user mode read the counters (`cycle`, `time`, `instret`: libc's clock
/// is `rdtime`). Once on each CPU.
pub fn init_cpu() {
    // SAFETY: `scounteren` only opens the counters to user mode.
    unsafe { asm!("csrw scounteren, {}", in(reg) 7u64, options(nostack)) };
}

/// The user's thread pointer is a register of the frame.
#[must_use]
pub fn tls() -> u64 {
    0
}

/// # Safety
///
/// None needed: nothing changes.
pub unsafe fn set_tls(_: u64) {}

/// There is no second one.
#[must_use]
pub fn tls2() -> u64 {
    0
}

/// # Safety
///
/// None needed: nothing changes.
pub unsafe fn set_tls2(_: u64) {}

/// Hardware breakpoints: none are offered (FreeBSD's `struct dbreg` is empty).
///
/// # Safety
///
/// None needed: nothing changes.
pub unsafe fn load_debug(_: &[u64; 65]) {}

/// # Safety
///
/// None needed: nothing changes.
pub unsafe fn clear_debug() {}

/// Goes to user mode with the registers in `frame`, which is at the top of the
/// thread's kernel stack: the next trap's frame goes there too.
///
/// # Safety
///
/// Interrupts must be masked, the thread's address space loaded, and nothing
/// on the kernel stack below `frame` needed any more.
pub unsafe fn enter_user(frame: &crate::trap::TrapFrame) -> ! {
    // SAFETY: the caller's contract.
    unsafe {
        asm!(
            "mv sp, {}",
            "tail abyss_trap_exit",
            in(reg) core::ptr::from_ref(frame),
            options(noreturn),
        );
    }
}

global_asm!(
    r#"
    .section .text.abyss_user, "ax"
    /*
     * An access to user memory: a fault goes to abyss_copy_fault. The other
     * side of a copy is the kernel's, whose faults are fatal.
     */
    .macro abyss_user insn:vararg
100: \insn
    .pushsection abyss_extable, "aw"
    .balign 8
    .quad 100b, abyss_copy_fault
    .popsection
    .endm
    .macro abyss_kernel insn:vararg
    \insn
    .endm

    /*
     * a0 = dst, a1 = src, a2 = len; returns 0, or 1 on a fault. Every access
     * is aligned: a CPU may trap others to the firmware. The destination is
     * aligned first; if the source is not then, each word is put together
     * from the two aligned ones it lies in (neither is in a page the range
     * does not touch), `t2` bits dropped from the lower and 64 less those
     * from the upper.
     */
    .macro abyss_copy load, store
    li t6, {sum}
    csrs sstatus, t6
    li t5, 16
    bltu a2, t5, 6f
1:  andi t0, a0, 7
    beqz t0, 2f
    \load lbu t0, 0(a1)
    \store sb t0, 0(a0)
    addi a0, a0, 1
    addi a1, a1, 1
    addi a2, a2, -1
    j 1b
2:  andi t1, a1, 7
    bnez t1, 8f
    li t5, 64
3:  bltu a2, t5, 4f
    \load ld t0, 0(a1)
    \load ld t1, 8(a1)
    \load ld t2, 16(a1)
    \load ld t3, 24(a1)
    \load ld t4, 32(a1)
    \load ld a3, 40(a1)
    \load ld a4, 48(a1)
    \load ld a5, 56(a1)
    \store sd t0, 0(a0)
    \store sd t1, 8(a0)
    \store sd t2, 16(a0)
    \store sd t3, 24(a0)
    \store sd t4, 32(a0)
    \store sd a3, 40(a0)
    \store sd a4, 48(a0)
    \store sd a5, 56(a0)
    addi a0, a0, 64
    addi a1, a1, 64
    addi a2, a2, -64
    j 3b
4:  li t5, 8
5:  bltu a2, t5, 6f
    \load ld t0, 0(a1)
    \store sd t0, 0(a0)
    addi a0, a0, 8
    addi a1, a1, 8
    addi a2, a2, -8
    j 5b
6:  beqz a2, 7f
    \load lbu t0, 0(a1)
    \store sb t0, 0(a0)
    addi a0, a0, 1
    addi a1, a1, 1
    addi a2, a2, -1
    j 6b
7:  csrc sstatus, t6
    li a0, 0
    ret
8:  slli t2, t1, 3
    neg t3, t2
    sub a3, a1, t1
    \load ld t4, 0(a3)
    li t5, 8
9:  bltu a2, t5, 6b
    \load ld a4, 8(a3)
    srl t0, t4, t2
    sll a5, a4, t3
    or t0, t0, a5
    \store sd t0, 0(a0)
    mv t4, a4
    addi a3, a3, 8
    addi a0, a0, 8
    addi a1, a1, 8
    addi a2, a2, -8
    j 9b
    .endm

    .global abyss_copy_from_user
    .type abyss_copy_from_user, @function
abyss_copy_from_user:
    abyss_copy abyss_user, abyss_kernel
    .size abyss_copy_from_user, . - abyss_copy_from_user

    .global abyss_copy_to_user
    .type abyss_copy_to_user, @function
abyss_copy_to_user:
    abyss_copy abyss_kernel, abyss_user
abyss_copy_fault:
    csrc sstatus, t6
    li a0, 1
    ret
    .size abyss_copy_to_user, . - abyss_copy_to_user

    /* Single words: a0 = address; the value in a0, 1 in a1 on a fault. */
    .macro abyss_word insn:vararg
100: \insn
    .pushsection abyss_extable, "aw"
    .balign 8
    .quad 100b, abyss_word_fault
    .popsection
    .endm

    .global abyss_user_load32
abyss_user_load32:
    li t6, {sum}
    csrs sstatus, t6
    abyss_word lwu a0, 0(a0)
    csrc sstatus, t6
    li a1, 0
    ret

    .global abyss_user_load64
abyss_user_load64:
    li t6, {sum}
    csrs sstatus, t6
    abyss_word ld a0, 0(a0)
    csrc sstatus, t6
    li a1, 0
    ret

    /* a1 = value */
    .global abyss_user_store32
abyss_user_store32:
    li t6, {sum}
    csrs sstatus, t6
    abyss_word sw a1, 0(a0)
    csrc sstatus, t6
    li a0, 0
    li a1, 0
    ret

    /* a1 = expected, a2 = new; lr.w extends the sign. */
    .global abyss_user_cas32
abyss_user_cas32:
    li t6, {sum}
    csrs sstatus, t6
    sext.w a1, a1
1:  abyss_word lr.w.aq t0, (a0)
    bne t0, a1, 2f
    abyss_word sc.w.rl t1, a2, (a0)
    bnez t1, 1b
2:  csrc sstatus, t6
    slli a0, t0, 32
    srli a0, a0, 32
    li a1, 0
    ret

    .global abyss_user_cas64
abyss_user_cas64:
    li t6, {sum}
    csrs sstatus, t6
1:  abyss_word lr.d.aq t0, (a0)
    bne t0, a1, 2f
    abyss_word sc.d.rl t1, a2, (a0)
    bnez t1, 1b
2:  csrc sstatus, t6
    mv a0, t0
    li a1, 0
    ret

abyss_word_fault:
    csrc sstatus, t6
    li a0, 0
    li a1, 1
    ret
    "#,
    sum = const crate::cpu::SSTATUS_SUM,
);

/// A single access's result, in `a0` and `a1`.
#[repr(C)]
struct Word {
    value: u64,
    faulted: u64,
}

unsafe extern "C" {
    fn abyss_copy_from_user(dst: *mut u8, src: u64, len: usize) -> u64;
    fn abyss_copy_to_user(dst: u64, src: *const u8, len: usize) -> u64;
    fn abyss_user_load32(addr: u64) -> Word;
    fn abyss_user_load64(addr: u64) -> Word;
    fn abyss_user_store32(addr: u64, v: u64) -> Word;
    fn abyss_user_cas32(addr: u64, old: u64, new: u64) -> Word;
    fn abyss_user_cas64(addr: u64, old: u64, new: u64) -> Word;
}

fn word(w: Word) -> Result<u64, Fault> {
    if w.faulted == 0 {
        Ok(w.value)
    } else {
        Err(Fault)
    }
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "a 32-bit access leaves the upper half clear"
)]
fn word32(w: Word) -> Result<u32, Fault> {
    word(w).map(|v| v as u32)
}

/// RISC-V's implementation of the user memory contract.
#[derive(Debug)]
pub struct Memory;

impl UserMemory for Memory {
    const CHECKS_EMPTY: bool = false;

    /// No bits are ignored (Ssnpm's pointer masking is not turned on).
    #[inline]
    fn address(addr: u64) -> u64 {
        addr
    }

    const MARKS_SINCE: Option<i32> = None;

    unsafe fn copy_in(dst: *mut u8, src: u64, len: usize) -> Result<(), Fault> {
        // SAFETY: the caller's contract; user faults are fixed up.
        let faulted = unsafe { abyss_copy_from_user(dst, src, len) };
        if faulted == 0 { Ok(()) } else { Err(Fault) }
    }

    unsafe fn copy_out(dst: u64, src: *const u8, len: usize) -> Result<(), Fault> {
        // SAFETY: as above.
        let faulted = unsafe { abyss_copy_to_user(dst, src, len) };
        if faulted == 0 { Ok(()) } else { Err(Fault) }
    }

    unsafe fn load_u32(addr: u64) -> Result<u32, Fault> {
        // SAFETY: as above.
        word32(unsafe { abyss_user_load32(addr) })
    }

    unsafe fn load_u64(addr: u64) -> Result<u64, Fault> {
        // SAFETY: as above.
        word(unsafe { abyss_user_load64(addr) })
    }

    unsafe fn store_u32(addr: u64, v: u32) -> Result<(), Fault> {
        // SAFETY: as above.
        word(unsafe { abyss_user_store32(addr, u64::from(v)) }).map(|_| ())
    }

    unsafe fn cas_u32(addr: u64, old: u32, new: u32) -> Result<u32, Fault> {
        // SAFETY: as above.
        word32(unsafe { abyss_user_cas32(addr, u64::from(old), u64::from(new)) })
    }

    unsafe fn cas_u64(addr: u64, old: u64, new: u64) -> Result<u64, Fault> {
        // SAFETY: as above.
        word(unsafe { abyss_user_cas64(addr, old, new) })
    }
}

// The kernel's test program: writes "hello\n", makes a call that fails, and
// exits with 6000 for the write's result + 22 for the error's number, plus
// what shows a wrong answer (7: the second result was not cleared; 5000: the
// error was not marked).
global_asm!(
    r#"
    .section .rodata.abyss_user_test, "a"
    .balign 4
    .global abyss_user_test_start
abyss_user_test_start:
    li t0, 4                       /* write(1, text, 6) */
    li a0, 1
    lla a1, 2f
    li a2, 6
    ecall
    mv s1, a0
    li s4, 0
    beqz a1, 3f
    li s4, 7
3:  li t0, 37                      /* kill(0, 1000): EINVAL */
    li a0, 0
    li a1, 1000
    ecall
    mv s2, a0
    li s3, 0
    bnez t0, 1f
    li s3, 5000
1:  li t1, 1000
    mul a0, s1, t1
    add a0, a0, s2
    add a0, a0, s3
    add a0, a0, s4
    li t0, 1                       /* exit */
    ecall
    ebreak
2:  .ascii "hello\n"
    .global abyss_user_test_end
abyss_user_test_end:
    "#
);

unsafe extern "C" {
    static abyss_user_test_start: u8;
    static abyss_user_test_end: u8;
}

/// The test program's code, position-independent.
#[must_use]
pub fn test_program() -> &'static [u8] {
    let start = &raw const abyss_user_test_start;
    let end = &raw const abyss_user_test_end;
    // SAFETY: the two symbols bracket the program in read-only data.
    unsafe { core::slice::from_raw_parts(start, end as usize - start as usize) }
}
