// SPDX-License-Identifier: BSD-2-Clause
//! Page table isolation, against Meltdown: a CPU that lets user mode read
//! what its tables map for the kernel runs user mode on tables that do not
//! map it (docs/kernel/hardening.md §3).
//!
//! A space has two roots, a pair of frames ([`USER_ROOT`] apart) with the
//! same user half. The first has the kernel's half; the second has only
//! what [`shared`] lists and each CPU's block: what a CPU needs to take a
//! trap and load the first. The entry code (`trap`) switches between them.
//!
//! With process-context identifiers each keeps its translations across the
//! switches: the kernel's tables are 0, user mode's 1. Flushes here reach
//! 0; those of user pages also have the next return to user mode drop all
//! of 1. No translation is global, as those outlive the switch.
//!
//! Behavior reference: sys/amd64/amd64/pmap.c (`pti`), sys/amd64/amd64/
//! exception.S (`PTI_*`), sys/x86/x86/identcpu.c (`pti_get_default`).

use core::arch::x86_64::{__cpuid, __cpuid_count};
use core::sync::atomic::{AtomicBool, Ordering};

use crate::{cpu, gdt};

/// Whether it is on. Set once, before user mode and other CPUs run.
pub(crate) static ON: AtomicBool = AtomicBool::new(false);
/// Whether `CR4.PCIDE` is set on every CPU.
static PCID: AtomicBool = AtomicBool::new(false);

/// How far a space's second root is from its first.
pub const USER_ROOT: u64 = 4096;

const CR4_PGE: u64 = 1 << 7;
const CR4_PCIDE: u64 = 1 << 17;
/// User mode's process-context identifier.
const USER_PCID: u64 = 1;
/// In a value loaded into `CR3`: keep the identifier's translations.
const KEEP: u64 = 1 << 63;
const MSR_ARCH_CAPABILITIES: u32 = 0x10a;
/// The CPU does not have the fault.
const RDCL_NO: u64 = 1;

/// Whether this CPU needs it (`pti_get_default`): all do but AMD's and
/// Hygon's, and those that say they do not.
#[must_use]
pub fn needed() -> bool {
    let v = __cpuid(0);
    let vendor = [v.ebx, v.edx, v.ecx].map(u32::to_le_bytes);
    if matches!(vendor.as_flattened(), b"AuthenticAMD" | b"HygonGenuine") {
        return false;
    }
    let told = v.eax >= 7 && __cpuid_count(7, 0).edx & (1 << 29) != 0;
    // SAFETY: the register exists where CPUID says so, and reading it
    // changes nothing.
    !(told && unsafe { cpu::rdmsr(MSR_ARCH_CAPABILITIES) } & RDCL_NO != 0)
}

/// Whether it is on.
#[inline]
#[must_use]
pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Whether process-context identifiers are used.
#[must_use]
pub fn has_pcid() -> bool {
    PCID.load(Ordering::Relaxed)
}

/// A range of kernel memory that user mode's tables map.
#[derive(Clone, Copy, Debug)]
pub struct Shared {
    /// Its first address and its length, whole pages.
    pub start: u64,
    pub len: u64,
    /// It is code; else data, and the entry code writes it if `write`.
    pub exec: bool,
    pub write: bool,
}

unsafe extern "C" {
    /// The pages of the entry code (kernel.ld).
    static __entry_start: u8;
    static __entry_end: u8;
}

/// What every CPU shares, and the boot CPU's block.
#[must_use]
pub fn shared() -> [Shared; 3] {
    let start = (&raw const __entry_start) as u64;
    let (idt, idt_len) = crate::trap::idt_span();
    [
        Shared {
            start,
            len: (&raw const __entry_end) as u64 - start,
            exec: true,
            write: false,
        },
        Shared {
            start: idt,
            len: idt_len,
            exec: false,
            write: false,
        },
        block(gdt::boot_block()),
    ]
}

/// A CPU's block, for the tables.
#[must_use]
pub fn block(b: *const gdt::CpuBlock) -> Shared {
    Shared {
        start: b as u64,
        len: size_of::<gdt::CpuBlock>() as u64,
        exec: false,
        write: true,
    }
}

/// Turns it on, on this CPU and those started later.
///
/// # Safety
///
/// Once, on the boot CPU, before user mode and other CPUs run and before
/// `user::init_cpu`, with interrupts masked and the kernel's own tables
/// loaded. Every space made from now on has two roots as described above.
pub unsafe fn enable() {
    PCID.store(__cpuid(1).ecx & (1 << 17) != 0, Ordering::Relaxed);
    ON.store(true, Ordering::Relaxed);
    // SAFETY: per the caller's contract; the block is ready for the vectors.
    unsafe {
        init_cpu();
        crate::trap::use_isolated_vectors();
    }
}

/// Readies this CPU, if it is on.
///
/// # Safety
///
/// Before the CPU runs a user thread, with interrupts masked and the
/// kernel's own tables loaded.
pub(crate) unsafe fn init_cpu() {
    if !on() {
        return;
    }
    let mut cr4 = cpu::cr4() & !CR4_PGE;
    // SAFETY: without `CR4.PGE` the global translations go and none are
    // made. `CR4.PCIDE` may be set in long mode while `CR3` has
    // identifier 0, as every load before this gives it.
    unsafe {
        cpu::set_cr4(cr4);
        if has_pcid() {
            cr4 |= CR4_PCIDE;
            cpu::set_cr4(cr4);
        }
    }
    // SAFETY: per the caller's contract.
    unsafe {
        gdt::set_tables(kernel_side(cpu::cr3()), 0, 0);
        gdt::use_entry_stack();
    }
}

/// What entry from user mode loads for `root`. The kernel's translations
/// are kept: all flushes reach them, and loading another space, or the
/// firmware's tables, drops them.
fn kernel_side(root: u64) -> u64 {
    if has_pcid() { root | KEEP } else { root }
}

/// Notes `root`, about to be loaded, as this CPU's space, whose user mode
/// starts with no translations.
///
/// # Safety
///
/// Not preempted until it is loaded; if isolation is on, the first of a
/// space's two roots.
#[inline]
pub(crate) unsafe fn enter_space(root: u64) {
    if on() {
        let user = root + USER_ROOT;
        if has_pcid() {
            let user = user | USER_PCID;
            // SAFETY: per the caller's contract.
            unsafe { gdt::set_tables(kernel_side(root), user, user | KEEP) };
        } else {
            // SAFETY: per the caller's contract.
            unsafe { gdt::set_tables(kernel_side(root), user, user) };
        }
    }
}

/// Notes the kernel's own tables, about to be loaded: no user mode.
///
/// # Safety
///
/// Not preempted until they are loaded, and `root` is theirs.
#[inline]
pub(crate) unsafe fn leave_space(root: u64) {
    if on() {
        // SAFETY: per the caller's contract.
        unsafe { gdt::set_tables(kernel_side(root), 0, 0) };
    }
}

/// Drops user mode's translations before it runs again on this CPU.
/// (Without identifiers, every return does.)
#[inline]
pub(crate) fn flush_user_side() {
    if on() && has_pcid() {
        gdt::flush_on_return();
    }
}
