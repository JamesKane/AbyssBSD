// SPDX-License-Identifier: BSD-2-Clause
//! Trap entry, exit and decoding (the Privileged Architecture's supervisor
//! trap handling, `scause`).
//!
//! `sscratch` tells the entry where the trap came from: 0 in the kernel, this
//! CPU's block in user mode, where `tp` is the program's. A trap from user mode
//! takes the thread's kernel stack from the block; the exit put it there.
//!
//! The entry stores the frame at `sp` without checking it. A kernel stack
//! that ran into its guard page faults again in the entry, each time a frame
//! lower, until the stack pointer has left the guard page; only then is the
//! fatal trap reported. There is no emergency stack: what is below the guard
//! page, which may be another thread's stack, is written over, and the kernel
//! is lost already.
//!
//! Behavior reference: sys/riscv/riscv/exception.S, trap.c.

use core::arch::{asm, global_asm};
use core::fmt;

use crate::cpu::{
    SCRATCH_OFFSET, SSTATUS_FS, SSTATUS_SPIE, SSTATUS_SPP, SSTATUS_SUM, SSTATUS_UXL_64,
    STACK_OFFSET, read_csr,
};

/// Registers saved on trap entry, in the order of FreeBSD's `struct reg` and
/// `struct gpregs`. The layout is shared with the assembly below.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct TrapFrame {
    /// The return address (`x1`).
    pub ra: u64,
    /// The interrupted stack pointer.
    pub sp: u64,
    pub gp: u64,
    /// The program's thread pointer; in a frame from the kernel, the CPU's
    /// block, which the exit leaves alone.
    pub tp: u64,
    /// `t0`-`t6`.
    pub t: [u64; 7],
    /// `s0`-`s11`.
    pub s: [u64; 12],
    /// `a0`-`a7`.
    pub a: [u64; 8],
    /// Where to resume.
    pub sepc: u64,
    /// The interrupted state. The exit takes the floating-point unit's
    /// (`FS`) from the CPU instead.
    pub sstatus: u64,
    /// The faulting address, or the instruction that was illegal.
    pub stval: u64,
    /// What happened: [`Trap`]. The top bit marks an interrupt.
    pub scause: u64,
    /// To a multiple of 16.
    pad: u64,
}

const SCAUSE_INTERRUPT: u64 = 1 << 63;
const SCAUSE_ECALL_USER: u64 = 8;

impl TrapFrame {
    /// Whether the frame is user mode's.
    #[must_use]
    pub fn from_user(&self) -> bool {
        self.sstatus & SSTATUS_SPP == 0
    }
}

impl hal::frame::UserFrame for TrapFrame {
    const REG_ARGS: usize = 8;
    /// `cpu_fetch_syscall_args` copies the seven after the number.
    const INDIRECT_REG_ARGS: usize = 7;
    const CAN_STEP: bool = false;
    const SIGRETURN_ENDS_CALL: bool = false;

    fn user(entry: u64, sp: u64, arg: u64) -> Self {
        let mut f = Self {
            sp,
            sepc: entry,
            sstatus: SSTATUS_SPIE | SSTATUS_UXL_64,
            ..Self::default()
        };
        f.a[0] = arg;
        f
    }

    #[inline]
    fn set_pc(&mut self, pc: u64) {
        self.sepc = pc;
    }

    #[inline]
    fn sp(&self) -> u64 {
        self.sp
    }

    #[inline(always)]
    fn call_number(&self) -> u64 {
        self.t[0]
    }

    #[inline(always)]
    fn reg_args(&self) -> [u64; hal::frame::MAX_ARGS] {
        self.a
    }

    #[inline]
    fn indirect_call(&self) -> (u64, [u64; hal::frame::MAX_ARGS]) {
        let a = &self.a;
        (a[0], [a[1], a[2], a[3], a[4], a[5], a[6], a[7], 0])
    }

    #[inline]
    fn stack_args(&self) -> u64 {
        self.sp
    }

    #[inline(always)]
    fn set_result(&mut self, value: u64) {
        self.a[0] = value;
        self.a[1] = 0;
        self.t[0] = 0;
    }

    #[inline]
    fn set_error(&mut self, number: u32) {
        self.a[0] = u64::from(number);
        self.t[0] = 1;
    }

    #[inline]
    fn second_result(&self) -> u64 {
        self.a[1]
    }

    #[inline]
    fn set_second_result(&mut self, value: u64) {
        self.a[1] = value;
    }

    /// `ecall` is 4 bytes; `t0` and the arguments are as they were.
    #[inline]
    fn restart_call(&mut self) {
        self.sepc = self.sepc.wrapping_sub(4);
    }

    /// `cpu_fork`.
    fn fork_child(&mut self) {
        self.t[0] = 0;
        self.a[0] = 0;
        self.a[1] = 0;
    }

    /// `cpu_set_upcall`, but for the frame pointer and the return address,
    /// which FreeBSD leaves as the creator's: zero ends the unwinding.
    fn start_thread(&mut self, entry: u64, arg: u64, top: u64) -> Option<u64> {
        self.sp = top;
        self.sepc = entry;
        self.a[0] = arg;
        self.ra = 0;
        self.s[0] = 0;
        None
    }

    /// `TP_OFFSET`: past the thread control block.
    #[inline]
    fn set_thread_pointer(&mut self, base: u64) {
        self.tp = base.wrapping_add(16);
    }

    fn set_step(&mut self, _: bool) -> bool {
        false
    }

    #[inline(always)]
    fn sync_step(&self) {}
}

const FRAME_SIZE: usize = size_of::<TrapFrame>();
const _: () = assert!(FRAME_SIZE == 288 && FRAME_SIZE.is_multiple_of(16));

global_asm!(
    r#"
    .section .text.trap, "ax"
    .balign 4
    .global abyss_trap
    .type abyss_trap, @function
abyss_trap:
    csrrw tp, sscratch, tp
    bnez tp, 1f
    /* From the kernel. */
    csrr tp, sscratch
    csrw sscratch, zero
    addi sp, sp, -{frame}
    sd t0, 32(sp)
    addi t0, sp, {frame}
    sd t0, 8(sp)
    sd tp, 24(sp)
    j 2f
1:  /* From user mode: `tp` is this CPU's block, `sscratch` the program's. */
    sd sp, {scratch}(tp)
    ld sp, {stack}(tp)
    addi sp, sp, -{frame}
    sd t0, 32(sp)
    ld t0, {scratch}(tp)
    sd t0, 8(sp)
    csrr t0, sscratch
    sd t0, 24(sp)
    csrw sscratch, zero
2:  sd ra, 0(sp)
    sd gp, 16(sp)
    sd t1, 40(sp)
    sd t2, 48(sp)
    sd t3, 56(sp)
    sd t4, 64(sp)
    sd t5, 72(sp)
    sd t6, 80(sp)
    sd s0, 88(sp)
    sd s1, 96(sp)
    sd s2, 104(sp)
    sd s3, 112(sp)
    sd s4, 120(sp)
    sd s5, 128(sp)
    sd s6, 136(sp)
    sd s7, 144(sp)
    sd s8, 152(sp)
    sd s9, 160(sp)
    sd s10, 168(sp)
    sd s11, 176(sp)
    sd a0, 184(sp)
    sd a1, 192(sp)
    sd a2, 200(sp)
    sd a3, 208(sp)
    sd a4, 216(sp)
    sd a5, 224(sp)
    sd a6, 232(sp)
    sd a7, 240(sp)
    csrr t0, sepc
    csrr t1, sstatus
    csrr t2, stval
    csrr t3, scause
    sd t0, 248(sp)
    sd t1, 256(sp)
    sd t2, 264(sp)
    sd t3, 272(sp)
    /* A user copy that was interrupted keeps its access in its frame. */
    li t0, {sum}
    csrc sstatus, t0
    mv a0, sp
    call {dispatch}
    .global abyss_trap_exit
abyss_trap_exit:
    ld t0, 256(sp)
    csrr t1, sstatus
    li t2, {fs}
    and t1, t1, t2
    not t2, t2
    and t0, t0, t2
    or t0, t0, t1
    csrw sstatus, t0
    ld t1, 248(sp)
    csrw sepc, t1
    /* Drops a reservation the interrupted code or this one may hold. */
    addi t2, sp, 248
    sc.d zero, t1, (t2)
    andi t0, t0, {spp}
    bnez t0, 3f
    addi t1, sp, {frame}
    sd t1, {stack}(tp)
    csrw sscratch, tp
    ld gp, 16(sp)
    ld tp, 24(sp)
3:  ld ra, 0(sp)
    ld t0, 32(sp)
    ld t1, 40(sp)
    ld t2, 48(sp)
    ld t3, 56(sp)
    ld t4, 64(sp)
    ld t5, 72(sp)
    ld t6, 80(sp)
    ld s0, 88(sp)
    ld s1, 96(sp)
    ld s2, 104(sp)
    ld s3, 112(sp)
    ld s4, 120(sp)
    ld s5, 128(sp)
    ld s6, 136(sp)
    ld s7, 144(sp)
    ld s8, 152(sp)
    ld s9, 160(sp)
    ld s10, 168(sp)
    ld s11, 176(sp)
    ld a0, 184(sp)
    ld a1, 192(sp)
    ld a2, 200(sp)
    ld a3, 208(sp)
    ld a4, 216(sp)
    ld a5, 224(sp)
    ld a6, 232(sp)
    ld a7, 240(sp)
    ld sp, 8(sp)
    sret
    .size abyss_trap, . - abyss_trap
    "#,
    frame = const FRAME_SIZE,
    stack = const STACK_OFFSET,
    scratch = const SCRATCH_OFFSET,
    sum = const SSTATUS_SUM,
    fs = const SSTATUS_FS,
    spp = const SSTATUS_SPP,
    dispatch = sym dispatch,
);

unsafe extern "C" {
    static abyss_trap: u8;
}

/// Installs the trap vector.
///
/// # Safety
///
/// Call once per CPU, after its block is in `tp`, before traps can occur.
pub(crate) unsafe fn init_cpu() {
    // SAFETY: the entry is 4-byte aligned, which selects direct mode.
    unsafe { asm!("csrw stvec, {}", in(reg) &raw const abyss_trap, options(nostack)) };
}

/// What interrupts a CPU, as `scause` tells them apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Another CPU's, by way of the firmware.
    Software,
    /// The CPU's own timer.
    Timer,
    /// The interrupt controller's.
    External,
    /// Any other number.
    Other(u8),
}

/// An interrupt; the kernel asks the controller which.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Interrupt {
    /// Taken from user mode rather than the kernel.
    pub from_user: bool,
    /// Where it interrupted, and its frame pointer.
    pub pc: u64,
    pub fp: u64,
    pub source: Source,
}

/// Called from the entry with interrupts masked.
extern "C" fn dispatch(frame: &mut TrapFrame) {
    handle(frame);
    if frame.from_user() {
        // SAFETY: defined by `kernel_hooks!`; interrupts are masked.
        let _ = unsafe { crate::abyss_user_return(frame) };
    }
}

fn handle(frame: &mut TrapFrame) {
    let from_user = frame.from_user();
    if frame.scause & SCAUSE_INTERRUPT != 0 {
        let source = match frame.scause & !SCAUSE_INTERRUPT {
            1 => Source::Software,
            5 => Source::Timer,
            9 => Source::External,
            n => Source::Other(u8::try_from(n).unwrap_or(u8::MAX)),
        };
        // SAFETY: defined by `kernel_hooks!`; interrupts are masked.
        unsafe {
            crate::abyss_interrupt(Interrupt {
                from_user,
                pc: frame.sepc,
                fp: frame.s[0],
                source,
            });
        }
        return;
    }
    if from_user && frame.scause == SCAUSE_ECALL_USER {
        // The CPU leaves `sepc` at the instruction.
        frame.sepc = frame.sepc.wrapping_add(4);
        // SAFETY: defined by `kernel_hooks!`; interrupts are masked.
        unsafe { crate::abyss_syscall(frame) };
        return;
    }
    let trap = Trap::decode(frame);
    let fixup = if from_user {
        None
    } else {
        crate::fixup::lookup(frame.sepc)
    };
    // `probe_exec`'s callee could not be fetched.
    if !from_user
        && matches!(
            trap,
            Trap::PageFault {
                access: hal::FaultAccess::Execute,
                ..
            } | Trap::AccessFault {
                access: hal::FaultAccess::Execute,
                ..
            }
        )
        && frame.stval == frame.sepc
        && let Some(fixup) = crate::fixup::exec_fixup(frame.ra)
    {
        frame.sepc = fixup;
        return;
    }
    if let Trap::PageFault { address, access } = trap {
        let fault = hal::PageFault {
            address,
            access,
            user: from_user,
            in_copy: fixup.is_some() && !crate::fixup::is_probe(frame.sepc),
            interrupts_enabled: frame.sstatus & SSTATUS_SPIE != 0,
        };
        // SAFETY: defined by `kernel_hooks!`; interrupts are masked.
        if unsafe { crate::abyss_page_fault(&fault) } {
            return;
        }
    }
    if matches!(
        trap,
        Trap::PageFault { .. } | Trap::AccessFault { .. } | Trap::Misaligned { .. }
    ) && let Some(fixup) = fixup
    {
        frame.sepc = fixup;
        return;
    }
    let report = TrapReport {
        frame: *frame,
        trap,
        satp: read_csr!("satp"),
    };
    if from_user {
        // SAFETY: defined by `kernel_hooks!`; interrupts are masked.
        unsafe { crate::abyss_user_trap(&report, frame) };
        return;
    }
    // SAFETY: defined by `kernel_hooks!`.
    unsafe { crate::abyss_fatal_trap(&report) }
}

/// A decoded exception.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trap {
    /// The tables do not allow the access.
    PageFault {
        address: u64,
        access: hal::FaultAccess,
    },
    /// Nothing there answers it, or a physical memory rule forbids it.
    AccessFault {
        address: u64,
        access: hal::FaultAccess,
    },
    /// An address the instruction cannot take.
    Misaligned {
        address: u64,
        access: hal::FaultAccess,
    },
    /// An illegal instruction: its bits, or 0 where the CPU does not say.
    Illegal(u64),
    /// `ebreak`.
    Breakpoint,
    /// `ecall`, which only user mode's is a system call.
    Call,
    /// Any other cause.
    Other(u64),
}

impl Trap {
    fn decode(f: &TrapFrame) -> Self {
        use hal::FaultAccess::{Execute, Read, Write};
        let address = f.stval;
        match f.scause {
            0 => Self::Misaligned {
                address,
                access: Execute,
            },
            1 => Self::AccessFault {
                address,
                access: Execute,
            },
            2 => Self::Illegal(f.stval),
            3 => Self::Breakpoint,
            4 => Self::Misaligned {
                address,
                access: Read,
            },
            5 => Self::AccessFault {
                address,
                access: Read,
            },
            6 => Self::Misaligned {
                address,
                access: Write,
            },
            7 => Self::AccessFault {
                address,
                access: Write,
            },
            8 | 9 => Self::Call,
            12 => Self::PageFault {
                address,
                access: Execute,
            },
            13 => Self::PageFault {
                address,
                access: Read,
            },
            15 => Self::PageFault {
                address,
                access: Write,
            },
            n => Self::Other(n),
        }
    }
}

impl fmt::Display for Trap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = |a: hal::FaultAccess| match a {
            hal::FaultAccess::Read => "read",
            hal::FaultAccess::Write => "write",
            hal::FaultAccess::Execute => "instruction fetch",
        };
        match *self {
            Self::PageFault { address, access } => {
                write!(f, "page fault at {address:#018x}: {}", what(access))
            }
            Self::AccessFault { address, access } => {
                write!(f, "access fault at {address:#018x}: {}", what(access))
            }
            Self::Misaligned { address, access } => {
                write!(f, "misaligned {} at {address:#018x}", what(access))
            }
            Self::Illegal(bits) => write!(f, "illegal instruction {bits:#010x}"),
            other => write!(f, "{other:?}"),
        }
    }
}

/// Everything known about an exception, for the kernel to report.
#[derive(Clone, Copy, Debug)]
pub struct TrapReport {
    /// The saved registers.
    pub frame: TrapFrame,
    /// What happened.
    pub trap: Trap,
    /// `satp` at the time.
    pub satp: u64,
}

impl TrapReport {
    /// The interrupted instruction.
    pub fn pc(&self) -> u64 {
        self.frame.sepc
    }

    /// The interrupted code's frame pointer, for a backtrace.
    pub fn frame_pointer(&self) -> u64 {
        self.frame.s[0]
    }
}

impl fmt::Display for TrapReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let r = &self.frame;
        writeln!(
            f,
            "exception from {}: {} (scause {:#x}) on cpu {}",
            if r.from_user() {
                "user mode"
            } else {
                "the kernel"
            },
            self.trap,
            r.scause,
            crate::cpu::cpu_id()
        )?;
        let mut n = 0;
        let mut show = |f: &mut fmt::Formatter<'_>, name: &str, i: usize, v: u64| {
            n += 1;
            write!(f, "{name:>5}{i:<2} {v:#018x}")?;
            if n % 3 == 0 { writeln!(f) } else { Ok(()) }
        };
        for (name, regs) in [("t", &r.t[..]), ("s", &r.s[..]), ("a", &r.a[..])] {
            for (i, &v) in regs.iter().enumerate() {
                show(f, name, i, v)?;
            }
        }
        writeln!(
            f,
            "     ra {:#018x}     sp {:#018x}     gp {:#018x}",
            r.ra, r.sp, r.gp
        )?;
        writeln!(
            f,
            "     tp {:#018x}   sepc {:#018x} status {:#018x}",
            r.tp, r.sepc, r.sstatus
        )?;
        writeln!(f, "  stval {:#018x}   satp {:#018x}", r.stval, self.satp)
    }
}
