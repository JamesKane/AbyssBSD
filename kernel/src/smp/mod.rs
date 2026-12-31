// SPDX-License-Identifier: BSD-2-Clause
//! Bringing up the other CPUs, and cross-CPU TLB shootdowns.
//!
//! CPUs come from the MADT (enabled local APIC / x2APIC / GICC / RINTC
//! entries).
//! Each gets a logical number in start-up order, which is FreeBSD's: the
//! MADT's on arm64 and riscv64, APIC ID order on amd64
//! ([`acpi_tables::cpu_order`]), a kernel stack, and its
//! arch per-CPU block; it then initializes its interrupt controller and
//! becomes an idle thread in the scheduler.
//!
//! Behavior reference: sys/x86/x86/mp_x86.c, sys/arm64/arm64/mp_machdep.c,
//! sys/x86/x86/mp_x86.c (smp_targeted_tlb_shootdown).

use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use sched::PreemptGuard;

use acpi_tables::madt::HwId;
use addr::VirtAddr;
use hal::mmu::{Paging as _, SpaceTag};
use hal::{CpuId, MAX_CPUS};

use crate::arch::{self, mmu::Mmu};
use crate::mm::kstack::KernelStack;

#[cfg(target_arch = "aarch64")]
mod aarch64;
#[cfg(target_arch = "riscv64")]
mod riscv64;
#[cfg(target_arch = "x86_64")]
mod x86_64;

#[cfg(target_arch = "aarch64")]
pub(crate) use aarch64::{Machine, psci_conduit};
#[cfg(target_arch = "riscv64")]
pub(crate) use riscv64::Machine;
#[cfg(target_arch = "x86_64")]
pub(crate) use x86_64::Machine;

/// What each architecture answers so that its other CPUs can be started.
/// (Its half of what they run first is `smp::ap_start` in its `arch` crate,
/// which ends in [`ap_main`].)
pub(crate) trait Starter {
    /// The CPUs with the hardware IDs `ids`, the boot CPU's (`boot`) among
    /// them, each once, in the order FreeBSD numbers them. Leaves out IDs
    /// the interrupt controller cannot reach. (Starting a CPU that runs may
    /// reset it, and firmware may list one twice.)
    fn in_number_order(ids: Vec<u64>, boot: u64) -> Vec<u64>;

    /// Has the CPU with hardware ID `hw` run [`ap_main`] as `cpu`, on the
    /// stack that ends at `stack_top` and with interrupts masked. Does not
    /// wait for it. False if it was not started: then it never uses the
    /// number or the stack. True if that is not known.
    ///
    /// # Safety
    ///
    /// The boot CPU calls this, with its interrupt controller set up, and one
    /// call at a time. `hw` came from [`Starter::in_number_order`], is not
    /// the boot CPU's, and was not started before; `cpu` is below `MAX_CPUS`
    /// and no other CPU's number. `stack_top` is the end, aligned to 16
    /// bytes, of a mapped kernel stack that nothing else uses, and which is
    /// the CPU's for good if this returns true. Every CPU started before
    /// has checked in: they may share what they start with.
    unsafe fn start(cpu: CpuId, hw: u64, stack_top: u64) -> bool;
}

/// How long to wait for a started CPU to check in (FreeBSD's `start_ap`).
const START_TIMEOUT_NS: u64 = 5_000_000_000;

/// Set by each started CPU once it is running the scheduler.
static ONLINE: [AtomicBool; MAX_CPUS] = [const { AtomicBool::new(false) }; MAX_CPUS];

/// Starts every other enabled CPU. Returns how many CPUs are online. For the
/// boot CPU, once.
pub(crate) fn start_cpus() -> usize {
    static CALLED: AtomicBool = AtomicBool::new(false);
    assert!(
        !CALLED.swap(true, Ordering::AcqRel),
        "the CPUs are started once"
    );
    // The boot CPU takes part in shootdowns like the rest.
    ONLINE[CpuId::BOOT.index()].store(true, Ordering::Release);
    let madt = crate::acpi::find(*b"APIC").and_then(|t| acpi_tables::madt::parse(&t).ok());
    let Some(madt) = madt else {
        kprintln!("smp: no MADT; running on one CPU");
        return 1;
    };
    let boot = crate::intc::hw_id(CpuId::BOOT).expect("the boot CPU's own ID");
    let mut next = 1u32;
    let mut failed = 0;
    let ids: Vec<u64> = madt
        .cpus()
        .filter(|c| c.enabled)
        .filter_map(|c| match c.hw_id {
            HwId::Apic(id) => Some(u64::from(id)),
            HwId::Mpidr(m) => Some(m),
            HwId::Hart(h) => Some(h),
            HwId::GicCpuInterface(_) => None,
        })
        .collect();
    for hw in Machine::in_number_order(ids, boot) {
        if hw == boot {
            continue;
        }
        if next as usize >= MAX_CPUS {
            kprintln!("smp: more than {MAX_CPUS} CPUs; ignoring the rest");
            break;
        }
        // SAFETY: this goes once (`CALLED`) through what `in_number_order`
        // gave, without the boot CPU. A number is given again only when the
        // CPU that had it was not started, and nothing is started after one
        // that did not check in. The boot CPU set its interrupt controller
        // up before the scheduler, which `start` waits with.
        match unsafe { start(CpuId(next), hw) } {
            Started::Online => next += 1,
            // It never ran: its number and the trampoline are free.
            Started::Not => failed += 1,
            Started::Lost => {
                // It was started and may still come up, as `next`, on the
                // stack and with the per-CPU block it was given: neither
                // that number nor (on x86) the one trampoline page, whose
                // stack and argument it may not have read yet, can go to
                // another CPU. A hole in the numbers is not possible
                // either (the scheduler counts CPUs as they join), so
                // the rest stay off. (FreeBSD's `start_all_aps` panics
                // here: "AP #%d (PHY# %d) failed!".)
                failed += 1;
                kprintln!("smp: not starting the CPUs after it");
                break;
            }
        }
    }
    let online = sched::online_cpus();
    // A CPU that failed to check in might still come up and take a
    // broadcast it is not counted for.
    BROADCAST.store(failed == 0, Ordering::Release);
    kprintln!(
        "smp: {online} CPUs online{}",
        if failed > 0 {
            " (some failed to start)"
        } else {
            ""
        }
    );
    online
}

/// How [`start`] went.
enum Started {
    /// Checked in and in the scheduler.
    Online,
    /// The start itself failed: the CPU runs none of our code.
    Not,
    /// Started, but it did not check in in time; it may yet.
    Lost,
}

/// Starts one CPU as logical `cpu`; waits until it is up.
///
/// # Safety
///
/// As [`Starter::start`]'s, but for the stack.
unsafe fn start(cpu: CpuId, hw: u64) -> Started {
    let stack = KernelStack::new(crate::threads::STACK_PAGES).expect("AP stack");
    let top = stack.top().get();
    crate::intc::set_hw_id(cpu, hw);
    // SAFETY: the caller's contract; and the stack is new, and given up below
    // unless the CPU was not started.
    if !unsafe { Machine::start(cpu, hw, top) } {
        kprintln!("smp: cpu{} (id {hw:#x}) did not start", cpu.0);
        return Started::Not;
    }
    // The stack becomes the CPU's idle thread stack for good.
    core::mem::forget(stack);
    let deadline = crate::time::now_ns() + START_TIMEOUT_NS;
    // Checked in, then joined the scheduler (which publishes it).
    while !ONLINE[cpu.index()].load(Ordering::Acquire) || sched::online_cpus() <= cpu.index() {
        if crate::time::now_ns() > deadline {
            kprintln!("smp: cpu{} (id {hw:#x}) did not check in", cpu.0);
            return Started::Lost;
        }
        core::hint::spin_loop();
    }
    Started::Online
}

/// The first kernel code on a started CPU (from the arch AP entry).
pub(crate) fn ap_main() -> ! {
    let cpu = hal::cpu_id();
    crate::intc::init_ap(cpu);
    crate::time::init_cpu();
    crate::prof::start_cpu();
    crate::statclock::start_cpu();
    crate::threads::init_fpu(false);
    arch::user::init_cpu();
    crate::topology::record_this_cpu(cpu);
    ONLINE[cpu.index()].store(true, Ordering::Release);
    // SAFETY: a started CPU arrives here once, with interrupts masked
    // since its first instruction, on the stack its start-up leaked for
    // it, and has no scheduler block yet.
    unsafe { sched::run_idle() }
}

/// The pending cross-call: a TLB range to flush (empty for a ping) and its
/// generation. Read-only for the targets, so every one reads the line
/// shared, without bouncing it among them.
#[repr(align(64))]
struct Call {
    busy: AtomicBool,
    va: AtomicU64,
    len: AtomicU64,
    generation: AtomicU64,
}

static CALL: Call = Call {
    busy: AtomicBool::new(false),
    va: AtomicU64::new(0),
    len: AtomicU64::new(0),
    generation: AtomicU64::new(0),
};

/// A target's answer: the generation of the last call it finished, on a
/// line of its own. A shared counter that every target decrements makes
/// them take turns on one line (a transfer each, tens of nanoseconds across
/// core complexes, times the CPUs); one line each lets them answer at once
/// and the initiator read the lines in turn (FreeBSD's `smp_tlb_done`).
#[repr(align(64))]
struct Ack(AtomicU64);

static ACKS: [Ack; hal::MAX_CPUS] = [const { Ack(AtomicU64::new(0)) }; hal::MAX_CPUS];

/// Whether a cross-call to every other CPU may use one broadcast IPI: true
/// once every CPU the firmware listed (and we could take) is online.
static BROADCAST: AtomicBool = AtomicBool::new(false);

/// Which CPUs a cross-call interrupts.
#[derive(Clone, Copy)]
enum Targets {
    AllOthers,
    One(CpuId),
    /// A set of CPUs, one bit each, never this one.
    Mask(u64),
}

/// Removes the stale kernel translations for `[va, va + len)` from every
/// CPU, this one included, and waits until the others have answered: on x86
/// each does so just before it flushes (`on_call_ipi`), and runs nothing else
/// in between. Call with
/// interrupts enabled and no spin locks held: other initiators must be able
/// to interrupt the wait.
///
/// Where this CPU's flushes broadcast (aarch64), there is no call, and
/// nothing to stay on this CPU for (FreeBSD's `pmap_s1_invalidate_page`
/// neither pins nor enters a critical section). The count a pin stores
/// would also sit in the store buffer for the flush's first barrier to
/// wait out.
pub(crate) fn shootdown_kernel(va: VirtAddr, len: u64) {
    if Mmu::BROADCASTS {
        Mmu::flush_range(va, len);
        return;
    }
    let pinned = sched::preempt_disable();
    Mmu::flush_range(va, len);
    if sched::online_cpus() <= 1 {
        return;
    }
    cross_call(&pinned, va, len, Targets::AllOthers);
}

/// Removes the translations for `[va, va + len)` from the CPUs in `mask`
/// (one bit per CPU; this CPU's is ignored): those a user address space is
/// loaded on. The caller flushes its own CPU under the same `pinned`.
pub(crate) fn shootdown_cpus(pinned: &PreemptGuard, va: VirtAddr, len: u64, mask: u64) {
    let mask = mask & !(1 << hal::cpu_id().0);
    if Mmu::BROADCASTS || mask == 0 {
        return;
    }
    cross_call(pinned, va, len, Targets::Mask(mask));
}

/// Interrupts `cpu` and waits until it has acknowledged (an IPI round
/// trip). Same calling rules as [`shootdown_kernel`].
#[cfg_attr(feature = "ktest", allow(dead_code))]
pub(crate) fn ping(cpu: CpuId) {
    let pinned = sched::preempt_disable();
    if cpu != hal::cpu_id() {
        cross_call(&pinned, VirtAddr::new(0), 0, Targets::One(cpu));
    }
}

/// Makes every CPU in `mask` (one bit each) execute a full memory
/// barrier, and waits until each has (`membarrier`'s
/// `smp_rendezvous_cpus`): the cross-call interrupt, whose handler
/// fences. This CPU fences itself. Same calling rules as
/// [`shootdown_kernel`].
pub(crate) fn barrier_cpus(mask: u64) {
    // The CPU that fences itself is the one left out of the call.
    let pinned = sched::preempt_disable();
    core::sync::atomic::fence(Ordering::SeqCst);
    let others = mask & !(1 << hal::cpu_id().0);
    if others != 0 && sched::online_cpus() > 1 {
        cross_call(&pinned, VirtAddr::new(0), 0, Targets::Mask(others));
    }
    core::sync::atomic::fence(Ordering::SeqCst);
}

/// As [`barrier_cpus`], and each CPU then runs a program's code as memory
/// holds it (`cpu_sync_core`). On x86_64 and aarch64 the return from the
/// interrupt, or from this system call, does that. On riscv64 it takes
/// `fence.i`, on the CPUs too that come to run the program later.
pub(crate) fn sync_cores(mask: u64) {
    barrier_cpus(mask);
    #[cfg(target_arch = "riscv64")]
    arch::sbi::remote_fence_i();
}

/// Sends the cross-call IPI to `targets`, asking each to flush
/// `[va, va + len)`, and waits for all to acknowledge.
///
/// With preemption held off (`pinned`), as FreeBSD's
/// `smp_targeted_tlb_shootdown` runs in a critical section, from before the
/// caller looks at which CPU it is on. A holder of the one call slot
/// switched out leaves every other initiator spinning for it, and one of a
/// better priority on its CPU never lets it back. One moved to another CPU
/// waits for that CPU's answer, which a call to all but itself never asks
/// for; and a caller moved between flushing its own CPU and leaving "this
/// one" out of the call leaves a CPU with the old translation.
fn cross_call(_pinned: &PreemptGuard, va: VirtAddr, len: u64, targets: Targets) {
    // With interrupts masked this CPU cannot answer another initiator's
    // call while it waits for CALL.busy: both stop forever.
    if !arch::cpu::interrupts_enabled() {
        sched::lock::report(format_args!("smp: cross-call with interrupts masked"));
    }
    while CALL
        .busy
        .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        core::hint::spin_loop();
    }
    CALL.va.store(va.get(), Ordering::Relaxed);
    CALL.len.store(len, Ordering::Relaxed);
    let me = hal::cpu_id();
    let selected = |c: CpuId| match targets {
        Targets::AllOthers => c != me,
        Targets::One(t) => c == t,
        Targets::Mask(m) => c != me && m & (1 << c.0) != 0,
    };
    let online = || {
        (0..sched::online_cpus())
            .filter_map(|i| u32::try_from(i).ok().map(CpuId))
            .filter(|&c| selected(c) && ONLINE[c.index()].load(Ordering::Acquire))
    };
    // The CPUs to wait for, one bit each. A ping or a one-CPU barrier is
    // the common case: no walk of the CPUs.
    let waiting = match targets {
        Targets::One(t) => u64::from(ONLINE[t.index()].load(Ordering::Acquire)) << t.0,
        _ => online().fold(0u64, |m, c| m | 1 << c.0),
    };
    // Release: the range is visible to targets before they see the new
    // generation (and the interrupt follows).
    let generation = CALL.generation.load(Ordering::Relaxed) + 1;
    CALL.generation.store(generation, Ordering::Release);
    let sent = matches!(targets, Targets::AllOthers)
        && BROADCAST.load(Ordering::Acquire)
        && crate::intc::send_call_to_others();
    match targets {
        _ if sent => {}
        Targets::One(t) if waiting != 0 => crate::intc::send_call(t),
        _ => online().for_each(crate::intc::send_call),
    }
    let mut left = waiting;
    while left != 0 {
        let c = left.trailing_zeros() as usize;
        if ACKS[c].0.load(Ordering::Acquire) == generation {
            left &= left - 1;
        } else {
            core::hint::spin_loop();
        }
    }
    CALL.busy.store(false, Ordering::Release);
}

/// Set by a panic: every other CPU stops at its next cross-call
/// interrupt (FreeBSD's `stop_cpus_hard`).
static STOPPING: AtomicBool = AtomicBool::new(false);
/// Whether a panic has asked the other CPUs to stop ([`stop_others`] has
/// run): the console's lock may be broken only then.
pub(crate) fn stopping() -> bool {
    STOPPING.load(Ordering::Acquire)
}

/// How many CPUs have stopped for a panic.
static STOPPED: AtomicU32 = AtomicU32::new(0);

/// Stops every other CPU, as FreeBSD's `panic` does with
/// `stop_cpus_hard`: each halts, interrupts masked, where the cross-call
/// interrupt finds it, so nothing goes on running (and patting a
/// watchdog) beside a panic. Waits up to `wait_ns` for them; returns how
/// many stopped of how many were asked. A CPU spinning with interrupts
/// masked does not stop; its wait for a lock panics in time, and halts.
/// Takes no lock and allocates nothing.
pub(crate) fn stop_others(wait_ns: u64) -> (u32, u32) {
    STOPPING.store(true, Ordering::Release);
    let me = hal::cpu_id();
    let mut asked = 0;
    for cpu in (0..sched::online_cpus()).filter_map(|i| u32::try_from(i).ok().map(CpuId)) {
        if cpu != me && ONLINE[cpu.index()].load(Ordering::Acquire) {
            crate::intc::send_call(cpu);
            asked += 1;
        }
    }
    let start = crate::time::now_ns();
    // Bounded by spins too: the clock reads 0 before it is set up.
    for _ in 0..1_000_000_000u64 {
        if STOPPED.load(Ordering::Acquire) >= asked
            || crate::time::now_ns().saturating_sub(start) > wait_ns
        {
            break;
        }
        core::hint::spin_loop();
    }
    (STOPPED.load(Ordering::Acquire), asked)
}

/// The cross-call IPI arrived: flush the range and acknowledge (or stop,
/// for a panic).
pub(crate) fn on_call_ipi() {
    if STOPPING.load(Ordering::Acquire) {
        STOPPED.fetch_add(1, Ordering::AcqRel);
        arch::cpu::halt_forever();
    }
    let generation = CALL.generation.load(Ordering::Acquire);
    let va = VirtAddr::new(CALL.va.load(Ordering::Acquire));
    let len = CALL.len.load(Ordering::Acquire);
    if len == 0 {
        // A full barrier for `membarrier`'s callers (and a ping), before
        // the answer.
        core::sync::atomic::fence(Ordering::SeqCst);
    }
    // The request is read; answer before invalidating, as FreeBSD's
    // `invlop_handler` does: this CPU runs nothing else until the handler
    // returns (interrupts are masked; only an NMI preempts it, and that
    // touches neither the range nor user tables), so the initiator may go
    // on while the flush finishes.
    ACKS[hal::cpu_id().index() % hal::MAX_CPUS]
        .0
        .store(generation, Ordering::Release);
    if len > 64 * 4096 {
        // A user range needs only the user entries gone: they have no tags
        // where CPUs are called to flush (asserted in `mm::space`).
        if va.get() < crate::mm::space::user_end() {
            Mmu::flush_space(SpaceTag::SHARED);
        } else {
            Mmu::flush_all();
        }
    } else if len > 0 {
        Mmu::flush_range(va, len);
    }
}
