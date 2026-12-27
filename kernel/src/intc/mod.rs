// SPDX-License-Identifier: BSD-2-Clause
//! Interrupt controllers and dispatch.
//!
//! Each architecture's controllers and what they need done are in a file of
//! its own, behind one trait, [`Controller`] (docs/kernel/isa-seam.md §5,
//! contract 5). Its timer is `hal::clock::Clock`'s.
//!
//! Device interrupts go through `sys/irq`'s handler table: this module
//! provides the domains that program the controllers and hands every interrupt it does
//! not handle itself to `irq::dispatch`.
//!
//! Every interrupt ends with a preemption check, so a thread woken by an
//! interrupt (or a slice that ran out) gets the CPU on the way out.

use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use acpi_tables::madt;
use hal::{CpuId, MAX_CPUS};

use crate::arch;

#[cfg(target_arch = "aarch64")]
mod aarch64;
#[cfg(target_arch = "riscv64")]
mod riscv64;
#[cfg(target_arch = "x86_64")]
mod x86_64;
#[cfg(target_arch = "aarch64")]
use aarch64 as machine;
use machine::Machine;
#[cfg(target_arch = "aarch64")]
pub(crate) use machine::redistributor;
#[cfg(target_arch = "x86_64")]
pub(crate) use machine::{ioapic_pins, ioapic_windows, sci_irq};
#[cfg(target_arch = "riscv64")]
use riscv64 as machine;
#[cfg(target_arch = "x86_64")]
use x86_64 as machine;

/// What one CPU interrupts another for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ipi {
    /// To look at its run queue and its timers again.
    Resched,
    /// To answer a cross-call (`smp`).
    Call,
}

/// What an interrupt is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    /// This CPU's event timer.
    Timer,
    Ipi(Ipi),
    /// `sys/irq`'s root id.
    Device(u32),
}

/// The ids `sys/irq` keeps handlers by.
struct Ids {
    /// Below this they are each CPU's own.
    per_cpu: u32,
    /// From `per_cpu` up to this, the machine's: at most, as it is asked
    /// before the controllers are found.
    end: u32,
    /// The CPU's own ids a domain may give out (`irq::alloc_vector`).
    allocatable: core::ops::Range<u32>,
}

/// An architecture's interrupt controllers. None of it has a default that
/// could be wrong for a new architecture: it has to answer.
trait Controller {
    const IDS: Ids;

    /// Finds the controllers and sets them up for the boot CPU, with every
    /// device's interrupt off; sets up the clock (`time::init_clock`) and
    /// turns this CPU's timer interrupt on. Records the boot CPU's id
    /// ([`set_hw_id`]). Once, with interrupts masked.
    fn init_boot_cpu();

    /// The same for `cpu`, the calling one, when it starts.
    fn init_cpu(cpu: CpuId);

    /// Interrupts `cpu`. Its handler sees what the caller has written
    /// before. Nothing happens if the CPU's id is not known.
    fn send(cpu: CpuId, ipi: Ipi);

    /// Interrupts every CPU but this one with one request, if there is such
    /// a thing and it is worth it; otherwise returns false, having done
    /// nothing. Every CPU that can take it must be online.
    fn send_to_others(ipi: Ipi) -> bool;

    /// Takes the interrupt `irq`, calls `each` for what it is for, which may
    /// be several things or none, and ends it at the controller, so that the
    /// next one can come once interrupts are on. A level a device still
    /// holds comes again. Interrupts are masked all along.
    fn take(irq: arch::Interrupt, each: impl FnMut(Source));

    /// The domain of ACPI's global system interrupts.
    fn gsi_domain() -> &'static dyn ::irq::IrqDomain;

    /// The global system interrupt, trigger and polarity of ISA interrupt
    /// `irq` (by default its own number, edge, active high).
    fn isa_irq(irq: u8) -> (u32, ::irq::Trigger, ::irq::Polarity);

    /// Installs what message-signalled interrupts need, if the machine has
    /// them.
    fn init_msi();
}

/// Each CPU's interrupt-controller ID (APIC ID, or MPIDR affinity).
static HW_ID: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(u64::MAX) }; MAX_CPUS];
/// Interrupts nobody handled, for diagnostics.
static STRAY: AtomicU32 = AtomicU32::new(0);

/// The interrupt-controller ID of `cpu`.
pub(crate) fn hw_id(cpu: CpuId) -> Option<u64> {
    let v = HW_ID.get(cpu.index())?.load(Ordering::Acquire);
    (v != u64::MAX).then_some(v)
}

fn read_madt() -> Option<madt::Madt<'static>> {
    let t = crate::acpi::find(*b"APIC")?;
    madt::parse(&t).ok()
}

/// Records `cpu`'s interrupt-controller ID (before starting it).
pub(crate) fn set_hw_id(cpu: CpuId, id: u64) {
    HW_ID[cpu.index()].store(id, Ordering::Release);
}

/// Sends the cross-call IPI (TLB shootdowns, pings) to `cpu`.
pub(crate) fn send_call(cpu: CpuId) {
    Machine::send(cpu, Ipi::Call);
}

/// Sends the cross-call IPI to every CPU but this one with one request, or
/// returns false. Every CPU that can take it must be online: see
/// `smp::BROADCAST`.
pub(crate) fn send_call_to_others() -> bool {
    Machine::send_to_others(Ipi::Call)
}

/// Asks `cpu` to reschedule.
pub(crate) fn send_resched(cpu: CpuId) {
    Machine::send(cpu, Ipi::Resched);
}

/// Sets up interrupt controllers and the clock on the boot CPU.
pub(crate) fn init_boot_cpu() {
    Machine::init_boot_cpu();
}

/// Sets up the calling CPU's, `cpu`'s, interrupts and timer.
pub(crate) fn init_ap(cpu: CpuId) {
    Machine::init_cpu(cpu);
}

/// The domain for global system interrupts.
pub(crate) fn gsi_domain() -> &'static dyn ::irq::IrqDomain {
    Machine::gsi_domain()
}

/// The global system interrupt, trigger and polarity of an ISA interrupt.
pub(crate) fn isa_irq(irq: u8) -> (u32, ::irq::Trigger, ::irq::Polarity) {
    Machine::isa_irq(irq)
}

/// Handles one interrupt (from the arch trap code, interrupts masked),
/// then switches threads if the handler asked for it.
pub(crate) fn dispatch(irq: arch::Interrupt) {
    hal::interrupt::enter();
    crate::prof::interrupted(irq.pc, irq.fp, irq.from_user);
    crate::statclock::interrupted(irq.from_user);
    handle(irq);
    hal::interrupt::exit();
    sched::preempt_point();
}

fn handle(irq: arch::Interrupt) {
    // SAFETY: we are the interrupt dispatcher, interrupts masked.
    let cx = unsafe { sched::IrqCx::assume() };
    Machine::take(irq, |source| match source {
        Source::Timer => crate::time::on_timer(&cx),
        // The waker set `need_resched` if the newcomer should preempt;
        // either way, re-arm for the changed run queue.
        Source::Ipi(Ipi::Resched) => crate::time::rearm(),
        Source::Ipi(Ipi::Call) => crate::smp::on_call_ipi(),
        Source::Device(id) => {
            if !::irq::dispatch(id, &cx) {
                stray(id);
            }
        }
    });
}

fn stray(id: u32) {
    if STRAY.fetch_add(1, Ordering::Relaxed) < 8 {
        kprintln!("irq: unexpected interrupt {id}");
    }
}

/// Sets up `sys/irq`'s handler table for this platform. Call once, on the
/// boot CPU, after the clock is calibrated.
pub(crate) fn init_dispatch() {
    let ids = Machine::IDS;
    ::irq::init(::irq::Config {
        per_cpu_ids: ids.per_cpu,
        global_ids: ids.end,
        allocatable: ids.allocatable,
        now: crate::time::counter_unordered,
        frequency: crate::time::frequency(),
        storm_threshold: 1000,
        // GPIO pins and the like, above every id a controller reports.
        cascade_ids: 1024,
    });
}

/// Installs the platform's MSI support. FreeBSD's
/// `hw.pci.enable_msix=0` (or `enable_msi=0`) leaves functions on INTx.
pub(crate) fn init_msi() {
    if crate::boot::value("hw.pci.enable_msix") == Some("0")
        || crate::boot::value("hw.pci.enable_msi") == Some("0")
    {
        kprintln!("pci: message-signalled interrupts off (hw.pci.enable_msi[x]=0)");
        return;
    }
    Machine::init_msi();
}
