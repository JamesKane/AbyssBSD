// SPDX-License-Identifier: BSD-2-Clause
//! riscv64 signal frames and user contexts.
//!
//! The handler's frame is a `struct sigframe` below the interrupted stack or
//! at the top of the alternate stack. The handler gets the signal, the
//! `siginfo` and the context in `a0` to `a2`, and returns to the trampoline
//! through `ra`. The floating-point registers are in the context of a thread
//! that has started them, which `_MC_FP_VALID` says.
//!
//! A context coming back from user mode (`sigreturn`, `setcontext`) may not
//! change `sstatus`, and leaves the thread pointer as it is.
//!
//! Behavior reference: sys/riscv/riscv/exec_machdep.c.

use core::mem::offset_of;

use abi::errno::Errno;
use abi::signal::code::*;
use abi::signal::{SIGBUS, SIGILL, SIGTRAP, StackT};
use abi::ucontext::*;

use vm::fault::Access;

use super::trap::{Cause, UserTrap};
use super::{Delivery, FpuImage, Prepared};
use crate::arch::TrapReport;
use crate::arch::fpu::{CONTROL_OFFSET, STRIDE, area_started, set_started};
use crate::arch::trap::{Trap, TrapFrame};
use crate::uaccess::UserPtr;

/// What `set_mcontext` lets a context say of `sstatus` without looking: SD, XS
/// and FS, which are not its to set, and UPIE and UIE, which mean nothing.
const SSTATUS_ANY: u64 = 1 << 63 | 3 << 15 | 3 << 13 | 1 << 4 | 1;

/// There are no I/O ports: `KDENABIO` and `KDDISABIO` change nothing.
pub(super) fn set_io_access(_frame: &mut TrapFrame, _on: bool) {}

/// The thread's registers as an `mcontext_t`.
fn mcontext(f: &TrapFrame, fpu: &FpuImage) -> McontextRiscv {
    let mut mc = McontextRiscv {
        mc_gpregs: GpregsRiscv {
            gp_ra: f.ra,
            gp_sp: f.sp,
            gp_gp: f.gp,
            gp_tp: f.tp,
            gp_t: f.t,
            gp_s: f.s,
            gp_a: f.a,
            gp_sepc: f.sepc,
            gp_sstatus: f.sstatus,
        },
        ..McontextRiscv::default()
    };
    if area_started(fpu.bytes()) {
        let w = fpu.words();
        for (x, at) in mc.mc_fpregs.fp_x.iter_mut().zip(w.chunks(STRIDE / 8)) {
            *x = [at[0], at[1]];
        }
        mc.mc_fpregs.fp_fcsr = w[CONTROL_OFFSET / 8];
        // `PCB_FP_STARTED`.
        mc.mc_fpregs.fp_flags = 1;
        mc.mc_flags = MC_FP_VALID;
    }
    mc
}

/// Builds the handler's frame and points `frame` at the handler.
pub(super) fn sendsig(frame: &mut TrapFrame, d: &Delivery<'_>) -> Result<(), ()> {
    let fpu = FpuImage::saved().ok_or(())?;
    let (alt, uc_stack) = d.stack(frame.sp);
    let top = alt.unwrap_or(frame.sp);
    let fp = top.wrapping_sub(size_of::<SigframeRiscv>() as u64) & !15;
    let mut si = *d.info;
    si.si_signo = d.sig.cast_signed();
    let sf = SigframeRiscv {
        sf_si: si,
        sf_uc: UcontextRiscv {
            uc_sigmask: d.mask,
            uc_mcontext: mcontext(frame, &fpu),
            uc_stack,
            ..UcontextRiscv::default()
        },
    };
    UserPtr::<SigframeRiscv>::new(fp)
        .write(&sf)
        .map_err(|_| ())?;
    frame.a[0] = u64::from(d.sig);
    frame.a[1] = fp + offset_of!(SigframeRiscv, sf_si) as u64;
    frame.a[2] = fp + offset_of!(SigframeRiscv, sf_uc) as u64;
    frame.sepc = d.action.sa_handler;
    frame.sp = fp;
    frame.ra = d.trampoline;
    Ok(())
}

/// The context `getcontext` saves: the registers as the call returns 0.
pub(crate) fn get_context(
    frame: &TrapFrame,
    mask: abi::signal::Sigset,
    stack: StackT,
) -> Result<UcontextRiscv, Errno> {
    let fpu = FpuImage::saved().ok_or(Errno::ENOMEM)?;
    let mut mc = mcontext(frame, &fpu);
    mc.mc_gpregs.gp_a[0] = 0;
    mc.mc_gpregs.gp_t[0] = 0;
    Ok(UcontextRiscv {
        uc_sigmask: mask,
        uc_mcontext: mc,
        uc_stack: stack,
        ..UcontextRiscv::default()
    })
}

/// Checks `mc` and loads it into `frame` and the FPU (`sigreturn`,
/// `setcontext`). On an error nothing has changed.
///
/// A context without floating-point registers is of a thread that had not
/// started them, and the thread has not after this either. (FreeBSD's
/// `set_fpcontext` turns the unit off and still counts it as started, so that
/// the next floating-point instruction is a `SIGILL`.)
pub(crate) fn prepare_context(
    frame: &mut TrapFrame,
    mc: &McontextRiscv,
    _new_thread: bool,
) -> Result<Prepared, Errno> {
    let gp = &mc.mc_gpregs;
    if (gp.gp_sstatus ^ frame.sstatus) & !SSTATUS_ANY != 0 {
        return Err(Errno::EINVAL);
    }
    let mut img = FpuImage::zeroed().ok_or(Errno::ENOMEM)?;
    if mc.mc_flags & MC_FP_VALID != 0 {
        let w = img.words_mut();
        for (x, at) in mc.mc_fpregs.fp_x.iter().zip(w.chunks_mut(STRIDE / 8)) {
            at.copy_from_slice(x);
        }
        w[CONTROL_OFFSET / 8] = mc.mc_fpregs.fp_fcsr;
        set_started(img.bytes_mut(), true);
    }
    frame.ra = gp.gp_ra;
    frame.sp = gp.gp_sp;
    frame.gp = gp.gp_gp;
    frame.t = gp.gp_t;
    frame.s = gp.gp_s;
    frame.a = gp.gp_a;
    frame.sepc = gp.gp_sepc;
    // Any register contents load without faulting, and the control register
    // drops the bits it does not have.
    Ok(Prepared {
        fpu: Some(img),
        tls: None,
        tls2: None,
    })
}

const fn access(a: hal::FaultAccess) -> Access {
    match a {
        hal::FaultAccess::Read => Access::Read,
        hal::FaultAccess::Write => Access::Write,
        hal::FaultAccess::Execute => Access::Execute,
    }
}

/// FreeBSD's `do_trap_user`.
impl UserTrap for TrapReport {
    /// `scause`'s code.
    fn number(&self) -> i32 {
        i32::try_from(self.frame.scause & 0x7fff_ffff).unwrap_or(0)
    }

    fn classify(&self, _: &mut TrapFrame) -> Cause {
        let pc = self.pc();
        match self.trap {
            Trap::PageFault { address, access: a } => Cause::Page {
                address,
                access: access(a),
            },
            Trap::AccessFault { .. } => Cause::signal(SIGBUS, BUS_ADRERR, pc),
            Trap::Misaligned { .. } => Cause::signal(SIGBUS, BUS_ADRALN, pc),
            // The thread's first floating-point instruction, or so it is
            // taken: it runs again.
            Trap::Illegal(_) if crate::arch::fpu::start() => Cause::Settled,
            Trap::Illegal(_) => Cause::signal(SIGILL, ILL_ILLTRP, pc),
            Trap::Breakpoint => Cause::signal(SIGTRAP, TRAP_BRKPT, pc),
            // The CPU broken, or an extension this kernel turned on and
            // does not know (FreeBSD panics too).
            Trap::Call | Trap::Other(_) => crate::panic::fatal_trap(self),
        }
    }
}
