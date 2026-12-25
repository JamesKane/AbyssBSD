// SPDX-License-Identifier: BSD-2-Clause
//! arm64 signal frames and user contexts.
//!
//! The handler's frame is a `struct sigframe` below the interrupted stack
//! or at the top of the alternate stack, under the list of extra register
//! contexts `mc_ptr` points at: for a thread that has started SVE (run
//! an SVE instruction since its start or `execve`), a `struct sve_context`
//! holding the Z and P registers, FFR, FPSR, and FPCR at the thread's
//! vector length, then the end marker. A context coming back may carry one SVE
//! context, of that size; the V registers in `mc_fpregs` then still set
//! the Z registers' low 128 bits (FreeBSD's `vfp_to_sve_sync`).
//! The handler gets the signal, the `siginfo`, and the context in `x0`
//! to `x2`, and the trampoline calls it through `x8`.
//!
//! A context coming back from user mode (`sigreturn`, `setcontext`) is
//! checked as FreeBSD checks it: EL0 in AArch64 state with no exception
//! masked, and a well-formed context list.
//!
//! Behavior reference: sys/arm64/arm64/exec_machdep.c.

use core::mem::offset_of;

use abi::errno::Errno;
use abi::signal::code::*;
use abi::signal::{SIGBUS, SIGFPE, SIGILL, SIGTRAP, StackT};
use abi::ucontext::*;

use vm::fault::Access;

use super::trap::{Cause, UserTrap};
use super::{Delivery, FpuImage, Prepared};
use crate::arch::TrapReport;
use crate::arch::trap::{FaultStatus, Trap, TrapFrame};
use crate::uaccess::{Plain, UserPtr};
use hal::frame::UserFrame;

// SAFETY: integers only, padding explicit (`abi-check` holds the C layout).
unsafe impl Plain for McontextArm {}
// SAFETY: as above.
unsafe impl Plain for Ucontext<McontextArm> {}
// SAFETY: as above.
unsafe impl Plain for SigframeArm {}

/// `struct arm64_reg_context`'s identifiers.
const CTX_END: u32 = 0xa5a5_a5a5;
const CTX_SVE: u32 = 0x0065_7673;
/// `struct arm64_reg_context`, and `struct sve_context` past it.
const CTX_HEADER: u32 = 8;
const SVE_HEADER: usize = 16;

/// Bytes of SVE state at vector length `vl` (FreeBSD's `sve_buf_size`): Z0
/// to Z31, P0 to P15 and FFR, then 16 bytes for FPSR and FPCR (32-bit
/// words, the rest zero).
const fn sve_buf_size(vl: usize) -> usize {
    32 * vl + 17 * vl / 8 + 16
}

/// An SVE context's size with its header (`CTX_SIZE_SVE`), kept to the
/// header's 4-byte alignment.
const fn sve_ctx_size(vl: usize) -> usize {
    (SVE_HEADER + sve_buf_size(vl)).next_multiple_of(4)
}

/// Writes an SVE context of the state in `fpu` at `at`: its header, the
/// register file as it lies in the save area, then FPSR and FPCR narrowed
/// to 32 bits and zeros to its size.
fn write_sve(at: u64, fpu: &FpuImage, vl: usize) -> Result<(), ()> {
    let size = sve_ctx_size(vl);
    let mut head = [0u8; SVE_HEADER];
    head[..4].copy_from_slice(&CTX_SVE.to_le_bytes());
    head[4..8].copy_from_slice(&u32::try_from(size).map_err(|_| ())?.to_le_bytes());
    head[8..10].copy_from_slice(&u16::try_from(vl).map_err(|_| ())?.to_le_bytes());
    let b = fpu.bytes();
    let regs = 32 * vl + 17 * vl / 8;
    let (sr, cr) = crate::arch::fpu::status_offsets();
    let mut tail = [0u8; 16];
    tail[..4].copy_from_slice(&b[sr..sr + 4]);
    tail[4..8].copy_from_slice(&b[cr..cr + 4]);
    let data = at.wrapping_add(SVE_HEADER as u64);
    crate::uaccess::copy_out(at, &head).map_err(|_| ())?;
    crate::uaccess::copy_out(data, &b[..regs]).map_err(|_| ())?;
    // The status words, then zeros to the context's end.
    let rest = size - SVE_HEADER - regs;
    let mut off = 0;
    while off < rest {
        let n = (rest - off).min(tail.len());
        let chunk = if off == 0 {
            &tail[..n]
        } else {
            &[0u8; 16][..n]
        };
        crate::uaccess::copy_out(data.wrapping_add((regs + off) as u64), chunk).map_err(|_| ())?;
        off += n;
    }
    Ok(())
}

/// SPSR: the mode bits (EL0t is 0), AArch32 state, and the DAIF masks.
const SPSR_M: u64 = 0xf;
const SPSR_AARCH32: u64 = 0x10;
const SPSR_DAIF: u64 = 0x3c0;
/// The software step bit (`PSR_SS`).
const SPSR_SS: u64 = 1 << 21;
/// The FPSR and FPCR bits that exist (the rest are reserved).
const FPSR_BITS: u32 = 0xf800_009f;
const FPCR_BITS: u32 = 0x07ff_9f07;

/// arm64 has no I/O ports: `KDENABIO` and `KDDISABIO` change nothing.
pub(super) fn set_io_access(_frame: &mut TrapFrame, _on: bool) {}

/// The thread's registers as an `mcontext_t`.
fn mcontext(f: &TrapFrame, fpu: &FpuImage) -> McontextArm {
    // A word at a time (the target is little-endian, and the byte view
    // would be read a byte at a time: `FpuImage::words`). Each V register
    // is a Z register's low two words, `stride` words apart.
    let (sr, cr) = crate::arch::fpu::status_offsets();
    let w = fpu.words();
    let stride = crate::arch::fpu::vreg_offset(1) / 8;
    let mut fp = Fpregs::default();
    for (q, at) in fp.fp_q.iter_mut().zip(w.chunks(stride)) {
        *q = [at[0], at[1]];
    }
    fp.fp_sr = u32::try_from(w[sr / 8] & 0xffff_ffff).unwrap_or(0);
    fp.fp_cr = u32::try_from(w[cr / 8] & 0xffff_ffff).unwrap_or(0);
    let mut gp = Gpregs::default();
    gp.gp_x.copy_from_slice(&f.x[..30]);
    gp.gp_lr = f.x[30];
    gp.gp_sp = f.sp;
    gp.gp_elr = f.elr;
    gp.gp_spsr = f.spsr;
    McontextArm {
        mc_gpregs: gp,
        mc_fpregs: fp,
        mc_flags: MC_FP_VALID,
        ..McontextArm::default()
    }
}

/// Builds the handler's frame and points `frame` at the trampoline.
pub(super) fn sendsig(frame: &mut TrapFrame, d: &Delivery<'_>) -> Result<(), ()> {
    let fpu = FpuImage::saved().ok_or(())?;
    let (alt, uc_stack) = d.stack(frame.sp);
    let top = alt.unwrap_or(frame.sp);
    // The context list, built downwards from its end (FreeBSD's
    // `ctx_funcs` order).
    let mut first = (top.wrapping_sub(u64::from(CTX_HEADER))) & !7;
    UserPtr::<[u32; 2]>::new(first)
        .write(&[CTX_END, CTX_HEADER])
        .map_err(|_| ())?;
    // An SVE context only once the thread has started SVE (FreeBSD's
    // `sendsig_ctx_sve`: "do nothing if sve hasn't started").
    if crate::arch::fpu::sve_started() {
        let vl = crate::arch::fpu::vector_length();
        first = first.wrapping_sub(sve_ctx_size(vl) as u64);
        write_sve(first, &fpu, vl)?;
    }
    let fp = first.wrapping_sub(size_of::<SigframeArm>() as u64) & !15;
    let mut mc = mcontext(frame, &fpu);
    mc.mc_ptr = first;
    let mut si = *d.info;
    si.si_signo = d.sig.cast_signed();
    let sf = SigframeArm {
        sf_si: si,
        sf_uc: Ucontext {
            uc_sigmask: d.mask,
            uc_mcontext: mc,
            uc_stack,
            ..Ucontext::default()
        },
    };
    UserPtr::<SigframeArm>::new(fp).write(&sf).map_err(|_| ())?;
    frame.x[0] = u64::from(d.sig);
    frame.x[1] = fp + offset_of!(SigframeArm, sf_si) as u64;
    frame.x[2] = fp + offset_of!(SigframeArm, sf_uc) as u64;
    frame.x[8] = d.action.sa_handler;
    frame.sp = fp;
    frame.elr = d.trampoline;
    // A debugger's step waits out the handler (`PCB_SINGLE_STEP` cleared);
    // `sigreturn` brings it back from the saved state.
    frame.set_step(false);
    Ok(())
}

/// The context `getcontext` saves: the registers as the call returns 0.
pub(crate) fn get_context(
    frame: &TrapFrame,
    mask: abi::signal::Sigset,
    stack: StackT,
) -> Result<Ucontext<McontextArm>, Errno> {
    let fpu = FpuImage::saved().ok_or(Errno::ENOMEM)?;
    let mut mc = mcontext(frame, &fpu);
    // As the call returns: 0, carry clear.
    mc.mc_gpregs.gp_x[0] = 0;
    mc.mc_gpregs.gp_spsr &= !(1 << 29);
    Ok(Ucontext {
        uc_sigmask: mask,
        uc_mcontext: mc,
        uc_stack: stack,
        ..Ucontext::default()
    })
}

/// Checks `mc` and loads it into `frame` and the FPU (`sigreturn`,
/// `setcontext`). On an error nothing has changed.
pub(crate) fn prepare_context(
    frame: &mut TrapFrame,
    mc: &McontextArm,
    new_thread: bool,
) -> Result<Prepared, Errno> {
    // A new thread has not started SVE, whatever its creator did
    // (`vfp_new_thread`).
    let started = !new_thread && crate::arch::fpu::sve_started();
    let gp = &mc.mc_gpregs;
    if gp.gp_spsr & (SPSR_M | SPSR_AARCH32) != 0 || gp.gp_spsr & SPSR_DAIF != frame.spsr & SPSR_DAIF
    {
        return Err(Errno::EINVAL);
    }
    let sve = sve_context(mc.mc_ptr, started)?;
    let fp_valid = mc.mc_flags & MC_FP_VALID != 0;
    let fpu = if fp_valid || sve.is_some() {
        // An SVE context alone leaves the V registers and the status as
        // they are (its low 128 bits do not set them, as FreeBSD's sync
        // goes), so the registers are saved first; any other context sets
        // everything, on an image of zeros (nothing to save).
        let restore = sve.is_some() && !fp_valid;
        let mut img = if restore {
            FpuImage::saved()
        } else {
            FpuImage::zeroed()
        }
        .ok_or(Errno::ENOMEM)?;
        let (sr, cr) = crate::arch::fpu::status_offsets();
        let vl = crate::arch::fpu::vector_length();
        let stride = crate::arch::fpu::vreg_offset(1) / 8;
        let mut keep = [[0u64; 2]; 32];
        if restore {
            for (q, at) in keep.iter_mut().zip(img.words().chunks(stride)) {
                *q = [at[0], at[1]];
            }
        }
        // The whole register file, if the context has one; FPSR and FPCR
        // come from the V state below, as FreeBSD's sync does. Without
        // one, what SVE adds to the V registers is clear: the image is
        // zeros.
        if let Some(at) = &sve {
            let regs = 32 * vl + 17 * vl / 8;
            crate::uaccess::copy_in(&mut img.bytes_mut()[..regs], *at)
                .map_err(|_| Errno::EINVAL)?;
        }
        // A word at a time (`FpuImage::words`).
        let w = img.words_mut();
        let v = if fp_valid { &mc.mc_fpregs.fp_q } else { &keep };
        if fp_valid || restore {
            for (q, at) in v.iter().zip(w.chunks_mut(stride)) {
                at[..2].copy_from_slice(q);
            }
        }
        if fp_valid {
            w[sr / 8] = u64::from(mc.mc_fpregs.fp_sr & FPSR_BITS);
            w[cr / 8] = u64::from(mc.mc_fpregs.fp_cr & FPCR_BITS);
        }
        // Loading the image does not change whether the thread has
        // started SVE.
        crate::arch::fpu::set_started(img.bytes_mut(), started);
        Some(img)
    } else {
        None
    };
    frame.x[..30].copy_from_slice(&gp.gp_x);
    frame.x[30] = gp.gp_lr;
    frame.sp = gp.gp_sp;
    frame.elr = gp.gp_elr;
    frame.spsr = gp.gp_spsr;
    if gp.gp_spsr & SPSR_SS != 0 {
        frame.set_step(true);
    }
    // A saved state with register contents changed, and only the defined
    // status and control bits set: it loads without faulting.
    Ok(Prepared {
        fpu,
        tls: None,
        tls2: None,
    })
}

/// Walks the extra-context list at `ptr` (0 for none), as FreeBSD's
/// `set_mcontext` does: each 4-byte aligned, at most one SVE context (of
/// this CPU's size, and only where there is SVE), then the end marker.
/// Returns where the SVE context's data is, if one was given.
fn sve_context(mut ptr: u64, started: bool) -> Result<Option<u64>, Errno> {
    if ptr == 0 {
        return Ok(None);
    }
    let mut sve = None;
    loop {
        if !ptr.is_multiple_of(4) {
            return Err(Errno::EINVAL);
        }
        let [id, size] = UserPtr::<[u32; 2]>::new(ptr).read()?;
        match id {
            CTX_END => return Ok(sve),
            CTX_SVE => {
                let vl = crate::arch::fpu::vector_length();
                // Only a thread that has started SVE may load one
                // (`pcb_svesaved == NULL` is `EINVAL`).
                if sve.is_some() || !started || size as usize != sve_ctx_size(vl) {
                    return Err(Errno::EINVAL);
                }
                sve = Some(ptr.wrapping_add(SVE_HEADER as u64));
            }
            _ => return Err(Errno::EINVAL),
        }
        ptr = ptr.wrapping_add(u64::from(size));
    }
}

/// The exception classes `Trap` has no name for (`EXCP_` in
/// `<machine/armreg.h>`).
mod class {
    /// A branch to where none may go (`EXCP_BTI`).
    pub(super) const BRANCH_TARGET: u8 = 0x0d;
    /// `mrs` or `msr` of a register EL0 may not have (`EXCP_MSR`).
    pub(super) const SYSTEM_REGISTER: u8 = 0x18;
    /// An SVE instruction where they are off (`EXCP_SVE`).
    pub(super) const SVE: u8 = 0x19;
    /// A pointer that failed its authentication (`EXCP_FPAC`).
    pub(super) const POINTER_AUTH: u8 = 0x1c;
    /// A memory copy or set the CPU cannot go on with (`EXCP_MOE`).
    pub(super) const MEMORY_COPY: u8 = 0x27;
    /// A floating-point exception that was unmasked (`EXCP_TRAP_FP`).
    pub(super) const FLOATING_POINT: u8 = 0x2c;
    /// A hardware breakpoint a debugger set (`EXCP_BRKPT_EL0`).
    pub(super) const BREAKPOINT: u8 = 0x30;
    /// A software step (`EXCP_SOFTSTP_EL0`).
    pub(super) const STEP: u8 = 0x32;
    /// A watchpoint a debugger set (`EXCP_WATCHPT_EL0`).
    pub(super) const WATCHPOINT: u8 = 0x34;
}

/// `PSR_N`.
const SPSR_NEGATIVE: u64 = 1 << 31;

/// A floating-point exception's code, from its syndrome (`fpe_trap`). Which one
/// it was is only told with bit 23 (`ISS_FP_TFV`).
fn fpe_code(iss: u64) -> i32 {
    if iss & (1 << 23) != 0 {
        for (bit, code) in [
            (0, FPE_FLTINV),
            (1, FPE_FLTDIV),
            (2, FPE_FLTOVF),
            (3, FPE_FLTUND),
            (4, FPE_FLTRES),
        ] {
            if iss & (1 << bit) != 0 {
                return code;
            }
        }
    }
    FPE_FLTIDO
}

/// Starts a memory copy or set (FEAT_MOPS) from its first instruction again.
///
/// They come in threes, and the first leaves the registers in a form of the
/// CPU's choice (the architecture's options A and B), which the other two go
/// by. A thread that moved to a CPU of the other choice in between traps here.
/// The registers go back to what a first instruction takes, for what is left to
/// do, by rules `CNTMJ` and `MWFQH` of the Arm Architecture Reference Manual
/// (FreeBSD's `handle_moe`).
fn restart_copy(frame: &mut TrapFrame) {
    let iss = frame.esr;
    // The instructions take no register 31 for what is used here.
    let field = |shift: u32| usize::try_from(iss >> shift & 0x1f).unwrap_or(0).min(30);
    let (to, from, size) = (field(10), field(5), field(0));
    let left = frame.x[size];
    // `ISS_MOE_FORMAT_OPTION`: 1 and 2 are option A.
    let option_a = matches!(iss >> 16 & 3, 1 | 2);
    let is_set = iss & (1 << 24) != 0;
    if option_a {
        // Forward, the addresses are the ends, and the size counts up to 0.
        // A set only goes forward; a copy's size is positive going backward.
        if is_set || left >> 63 != 0 {
            frame.x[to] = frame.x[to].wrapping_add(left);
            if !is_set {
                frame.x[from] = frame.x[from].wrapping_add(left);
            }
            frame.x[size] = left.wrapping_neg();
        }
    } else if !is_set && frame.spsr & SPSR_NEGATIVE != 0 {
        // Backward, the addresses are the ends.
        frame.x[to] = frame.x[to].wrapping_sub(left);
        frame.x[from] = frame.x[from].wrapping_sub(left);
    }
    // `ISS_MOE_FROM_EPILOGUE`: from the third instruction, else the second.
    let back = if iss & (1 << 18) != 0 { 8 } else { 4 };
    frame.elr = frame.elr.wrapping_sub(back);
}

/// Emulates a read of the ID registers (FreeBSD's `undef_insn` and `undef_sys`
/// handlers): whether that is what the trap was.
fn emulated(trap: Trap, frame: &mut TrapFrame) -> bool {
    let read = match trap {
        Trap::Undefined => UserPtr::<u32>::new(frame.elr)
            .read()
            .ok()
            .and_then(idregs::MrsRead::from_insn),
        _ => idregs::MrsRead::from_iss(frame.esr & 0x01ff_ffff),
    };
    crate::idregs::emulate_mrs(frame, read)
}

/// An access that failed (`abort_handlers`). Accesses that were not aligned
/// report the instruction, not the address.
fn abort(address: u64, access: Access, status: FaultStatus, pc: u64) -> Cause {
    match status {
        FaultStatus::Translation(_) | FaultStatus::Permission(_) | FaultStatus::AccessFlag(_) => {
            Cause::Page { address, access }
        }
        FaultStatus::Alignment => Cause::signal(SIGBUS, BUS_ADRALN, pc),
        FaultStatus::Other(_) => Cause::signal(SIGBUS, BUS_OBJERR, address),
    }
}

/// FreeBSD's `do_el0_sync` and `do_serror`.
impl UserTrap for TrapReport {
    /// The exception class. (For a floating-point exception FreeBSD passes the
    /// whole syndrome where the class belongs; that is not copied.)
    fn number(&self) -> i32 {
        i32::try_from(self.frame.esr >> 26 & 0x3f).unwrap_or(0)
    }

    fn classify(&self, frame: &mut TrapFrame) -> Cause {
        let pc = self.pc();
        match self.trap {
            Trap::DataAbort {
                address,
                write,
                status,
                ..
            } => {
                let access = if write { Access::Write } else { Access::Read };
                abort(address, access, status, pc)
            }
            Trap::InstructionAbort {
                address, status, ..
            } => abort(address, Access::Execute, status, pc),
            Trap::Undefined if emulated(self.trap, frame) => Cause::Settled,
            Trap::Undefined => Cause::signal(SIGILL, ILL_ILLTRP, self.frame.far),
            // Only a system call with a number other than 0 (`svc_handler`).
            Trap::Svc(_) => Cause::signal(SIGILL, ILL_ILLOPN, pc),
            Trap::Breakpoint(_) => Cause::signal(SIGTRAP, TRAP_BRKPT, pc),
            Trap::PcAlignment => Cause::signal(SIGBUS, BUS_ADRALN, pc),
            Trap::SpAlignment => Cause::signal(SIGBUS, BUS_ADRALN, self.frame.sp),
            Trap::Other(class::SYSTEM_REGISTER) if emulated(self.trap, frame) => Cause::Settled,
            Trap::Other(class::SYSTEM_REGISTER) => Cause::signal(SIGILL, ILL_PRVOPC, pc),
            // The thread's first one: it runs again, with SVE started
            // (`sve_restore_state`).
            Trap::Other(class::SVE) if crate::arch::fpu::start_sve() => Cause::Settled,
            Trap::Other(class::SVE) => Cause::signal(SIGILL, ILL_ILLTRP, pc),
            Trap::Other(class::BRANCH_TARGET) => Cause::signal(SIGILL, ILL_ILLOPC, pc),
            Trap::Other(class::POINTER_AUTH) => Cause::signal(SIGILL, ILL_ILLOPN, pc),
            Trap::Other(class::MEMORY_COPY) => {
                restart_copy(frame);
                Cause::Settled
            }
            Trap::Other(class::FLOATING_POINT) => {
                Cause::signal(SIGFPE, fpe_code(self.frame.esr), pc)
            }
            Trap::Other(class::BREAKPOINT) => Cause::signal(SIGTRAP, TRAP_BRKPT, pc),
            Trap::Other(class::WATCHPOINT) => Cause::signal(SIGTRAP, TRAP_TRACE, self.frame.far),
            Trap::Other(class::STEP) => Cause::Step,
            // A device access that failed after the instruction that made it,
            // most likely the kernel's: this thread only ran when it was
            // reported (`do_serror` panics from either mode).
            Trap::SError => crate::panic::fatal_trap(self),
            // An illegal execution state among them.
            Trap::IllegalState | Trap::Interrupt | Trap::Other(_) => {
                Cause::signal(SIGBUS, BUS_OBJERR, pc)
            }
        }
    }
}
