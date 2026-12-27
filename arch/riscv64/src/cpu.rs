// SPDX-License-Identifier: BSD-2-Clause
//! Control registers, interrupt masking, and the per-CPU block.
//!
//! In the kernel `tp` points at this CPU's [`CpuLocal`], from entry to the
//! return to user mode, where it is the program's (the trap entry changes the
//! two over through `sscratch`). The compiler never uses `tp` in code without
//! thread-local statics. Whatever one load through it can answer is safe
//! against a preemption, which may move the thread to another CPU.

use core::arch::asm;
use core::sync::atomic::Ordering::Relaxed;

use crate::Racy;

/// `sstatus.SIE`: interrupts are on.
pub(crate) const SSTATUS_SIE: u64 = 1 << 1;
/// `sstatus.SPIE`: they were, before the trap.
pub(crate) const SSTATUS_SPIE: u64 = 1 << 5;
/// `sstatus.SPP`: the trap came from S-mode.
pub(crate) const SSTATUS_SPP: u64 = 1 << 8;
/// `sstatus.FS`: the floating-point unit's state.
pub(crate) const SSTATUS_FS: u64 = 3 << 13;
/// `sstatus.SUM`: S-mode may use user pages.
pub(crate) const SSTATUS_SUM: u64 = 1 << 18;
/// `sstatus.UXL`: user mode's register width; 2 is 64 bits.
pub(crate) const SSTATUS_UXL_64: u64 = 2 << 32;

/// Reads a control and status register whose reads have no side effect. One
/// that this CPU or the firmware does not let S-mode read is a fatal trap.
macro_rules! read_csr {
    ($name:literal) => {{
        let v: u64;
        // SAFETY: reading this register has no side effects.
        unsafe { core::arch::asm!(concat!("csrr {}, ", $name), out(reg) v, options(nomem, nostack)) };
        v
    }};
}
pub(crate) use read_csr;

/// Masks interrupts on this CPU.
#[inline]
pub fn disable_interrupts() {
    // SAFETY: masking interrupts touches no memory.
    unsafe { asm!("csrci sstatus, 2", options(nostack)) };
}

/// Masks interrupts, returning whether they were enabled.
#[inline]
pub fn save_disable_interrupts() -> bool {
    let s: u64;
    // SAFETY: masking interrupts touches no memory.
    unsafe { asm!("csrrci {}, sstatus, 2", out(reg) s, options(nostack)) };
    s & SSTATUS_SIE != 0
}

/// Unmasks interrupts.
#[inline]
pub fn enable_interrupts() {
    // SAFETY: the trap vector is installed before interrupts are ever turned
    // on; not `nomem`, so what the critical region wrote is written.
    unsafe { asm!("csrsi sstatus, 2", options(nostack)) };
}

/// Whether interrupts are enabled.
#[inline]
pub fn interrupts_enabled() -> bool {
    read_csr!("sstatus") & SSTATUS_SIE != 0
}

/// Hints that `p` is about to be written: nothing, as the base ISA has no
/// such hint (Zicbop's is not in every CPU).
#[inline(always)]
pub fn prefetch_write<T>(_: *const T) {}

/// Stops this CPU for good.
pub fn halt_forever() -> ! {
    disable_interrupts();
    loop {
        // SAFETY: with interrupts masked it only waits.
        unsafe { asm!("wfi", options(nomem, nostack)) };
    }
}

/// The caller's frame pointer (`s0`).
#[inline(always)]
pub fn frame_pointer() -> u64 {
    let v;
    // SAFETY: reads a register.
    unsafe { asm!("mv {}, s0", out(reg) v, options(nomem, nostack)) };
    v
}

/// The `time` counter, in [`timestamp_frequency`] ticks.
#[inline]
pub fn timestamp() -> u64 {
    read_csr!("time")
}

/// Ticks per second of [`timestamp`].
pub fn timestamp_frequency() -> u64 {
    crate::clock::frequency()
}

/// Completes earlier writes before later ones, device registers included.
pub fn write_barrier() {
    // SAFETY: a barrier.
    unsafe { asm!("fence ow, ow", options(nostack, preserves_flags)) };
}

/// Where the trap entry finds the kernel stack of the thread in user mode.
pub(crate) const STACK_OFFSET: usize = core::mem::offset_of!(CpuLocal, stack);
/// Where it keeps the user's stack pointer while it has no other place.
pub(crate) const SCRATCH_OFFSET: usize = core::mem::offset_of!(CpuLocal, scratch);

/// What `tp` points at in the kernel.
#[repr(C)]
#[derive(Debug)]
pub(crate) struct CpuLocal {
    /// The kernel's own per-CPU pointer.
    kernel: *mut (),
    /// The running thread.
    thread: *const (),
    /// The kernel stack pointer at the last return to user mode.
    stack: u64,
    scratch: u64,
    cpu: u32,
    critical: u32,
    owed: u32,
    interrupts: u32,
}

impl CpuLocal {
    const fn new(cpu: u32) -> Self {
        Self {
            kernel: core::ptr::null_mut(),
            thread: core::ptr::null(),
            stack: 0,
            scratch: 0,
            cpu,
            critical: 0,
            owed: 0,
            interrupts: 0,
        }
    }
}

/// The boot CPU's block.
static CPU0: Racy<CpuLocal> = Racy::new(CpuLocal::new(0));

/// Points `tp` at the boot CPU's block.
///
/// # Safety
///
/// Call once, first, on the boot CPU, with interrupts masked.
pub(crate) unsafe fn init_boot_cpu() {
    // SAFETY: the block is this CPU's for good.
    unsafe { set_block(CPU0.get()) };
}

/// Points `tp` at `block` and says so to the trap entry (`sscratch` is 0 in
/// the kernel).
///
/// # Safety
///
/// `block` is this CPU's alone from now on.
unsafe fn set_block(block: *mut CpuLocal) {
    // SAFETY: the caller's contract; nothing the compiler makes uses `tp`.
    unsafe { asm!("mv tp, {}", "csrw sscratch, zero", in(reg) block, options(nostack)) };
}

/// Another CPU's block, for the kernel to allocate.
#[derive(Debug)]
pub struct CpuBlock(CpuLocal);

impl CpuBlock {
    #[must_use]
    pub const fn new() -> Self {
        Self(CpuLocal::new(0))
    }
}

impl Default for CpuBlock {
    fn default() -> Self {
        Self::new()
    }
}

/// Gives this CPU its number and block.
///
/// # Safety
///
/// Call once, first, on a started CPU, with interrupts masked.
pub(crate) unsafe fn init_cpu(block: &'static mut CpuBlock, cpu: u32) {
    block.0.cpu = cpu;
    // SAFETY: the block was given to this CPU for good.
    unsafe { set_block(&raw mut block.0) };
}

/// This CPU's block.
#[inline(always)]
pub(crate) fn local() -> *mut CpuLocal {
    let p;
    // SAFETY: reads a register.
    unsafe { asm!("mv {}, tp", out(reg) p, options(nomem, nostack, preserves_flags)) };
    p
}

/// Loads a field of this CPU's block in one instruction.
macro_rules! load_local {
    ($insn:literal, $field:ident) => {{
        let v;
        // SAFETY: `tp` points at this CPU's block (`init_boot_cpu`,
        // `init_cpu`), whose word this loads. One instruction, so a
        // preemption cannot come between finding the block and reading it.
        unsafe {
            asm!(
                concat!($insn, " {v}, {off}(tp)"),
                v = out(reg) v,
                off = const core::mem::offset_of!(CpuLocal, $field),
                options(nostack, readonly, preserves_flags)
            );
        }
        v
    }};
}

/// This CPU's logical number.
#[inline]
pub fn cpu_id() -> u32 {
    load_local!("lwu", cpu)
}

pub(crate) fn cpu_local() -> *mut () {
    load_local!("ld", kernel)
}

pub(crate) fn set_cpu_local(v: *mut ()) {
    // SAFETY: this CPU's block, written by this CPU alone.
    unsafe { (*local()).kernel = v };
}

pub(crate) fn current_thread() -> *const () {
    load_local!("ld", thread)
}

/// Runs `f` on this CPU's block with interrupts masked.
fn with_local<R>(f: impl FnOnce(&mut CpuLocal) -> R) -> R {
    let on = save_disable_interrupts();
    // SAFETY: this CPU's block; with interrupts masked nothing else on the
    // CPU can reach it meanwhile.
    let r = f(unsafe { &mut *local() });
    if on {
        enable_interrupts();
    }
    r
}

/// What the running thread keeps for the architecture, once there is one.
#[inline]
fn thread_local() -> Option<&'static hal::ThreadLocal> {
    let t = current_thread().cast::<hal::ThreadLocal>();
    // SAFETY: null, or the running thread, which starts with one and lives
    // for as long as it runs (`hal::set_current_thread`'s contract).
    unsafe { t.as_ref() }
}

pub(crate) fn critical_enter() {
    match thread_local() {
        Some(t) => t.critical.store(t.critical.load(Relaxed) + 1, Relaxed),
        None => with_local(|l| l.critical += 1),
    }
}

/// Leaves a section; whether it was the outermost.
pub(crate) fn critical_exit() -> bool {
    match thread_local() {
        Some(t) => {
            let d = t.critical.load(Relaxed) - 1;
            t.critical.store(d, Relaxed);
            d == 0
        }
        None => with_local(|l| {
            l.critical -= 1;
            l.critical == 0
        }),
    }
}

pub(crate) fn critical_depth() -> u32 {
    match thread_local() {
        Some(t) => t.critical.load(Relaxed),
        None => with_local(|l| l.critical),
    }
}

pub(crate) fn owe_preempt(owed: bool) {
    match thread_local() {
        Some(t) => t.owed.store(u32::from(owed), Relaxed),
        None => with_local(|l| l.owed = u32::from(owed)),
    }
}

pub(crate) fn preempt_owed() -> bool {
    match thread_local() {
        Some(t) => t.owed.load(Relaxed) != 0,
        None => with_local(|l| l.owed != 0),
    }
}

/// Adds `delta` to this CPU's interrupt nesting; the new value.
pub(crate) fn interrupt_nest(delta: i32) -> u32 {
    if delta == 0 {
        return load_local!("lwu", interrupts);
    }
    with_local(|l| {
        l.interrupts = l.interrupts.wrapping_add_signed(delta);
        l.interrupts
    })
}

/// Records the running thread. The first one takes over the sections this
/// CPU has entered without a thread.
///
/// # Safety
///
/// As `hal::set_current_thread`.
pub(crate) unsafe fn set_current_thread(t: *const ()) {
    let p = local();
    // SAFETY: this CPU's block, with interrupts masked; `t` is null or a
    // thread that starts with a `ThreadLocal`, by the contract.
    unsafe {
        if (*p).thread.is_null()
            && let Some(first) = t.cast::<hal::ThreadLocal>().as_ref()
        {
            first.critical.store((*p).critical, Relaxed);
            first.owed.store((*p).owed, Relaxed);
            (*p).critical = 0;
            (*p).owed = 0;
        }
        (*p).thread = t;
    }
}

/// Selects performance events: none here. [`pmu_read`] has the two counters
/// that always run.
pub fn pmu_start(_: [u16; 4]) {}

/// Cycles, instructions retired, and zeroes for the events.
#[must_use]
pub fn pmu_read() -> [u64; 5] {
    [read_csr!("cycle"), read_csr!("instret"), 0, 0, 0]
}

/// Waits for an interrupt. With interrupts masked it returns when one is
/// pending, without taking it.
pub fn wait_for_interrupt() {
    // SAFETY: it only waits; the fence completes what the waker is to see.
    unsafe { asm!("fence rw, rw", "wfi", options(nostack)) };
}

/// Whether `cpu` was woken without an interrupt: never here.
#[must_use]
pub fn wake_idle(_cpu: u32) -> bool {
    false
}

/// Ends the emulator with `code`, by a semihosting call (`SYS_EXIT_EXTENDED`,
/// RISC-V Semihosting). Only for a kernel under a debugger or emulator that
/// takes them: elsewhere it is a breakpoint trap.
pub fn semihosting_exit(code: u64) {
    // ADP_Stopped_ApplicationExit.
    let block: [u64; 2] = [0x2_0026, code];
    // SAFETY: the host reads `block` and ends. The three instructions, not
    // compressed and in one page, are what marks the call.
    unsafe {
        asm!(
            ".option push",
            ".option norvc",
            ".balign 16",
            "slli zero, zero, 0x1f",
            "ebreak",
            "srai zero, zero, 7",
            ".option pop",
            inout("a0") 0x20u64 => _,
            in("a1") block.as_ptr(),
            options(nostack, readonly),
        );
    }
}

/// A random word from the CPU: none. The entropy source (Zkr's `seed`) is
/// machine mode's unless the firmware gives it away, which cannot be asked.
#[must_use]
pub fn hardware_random() -> Option<u64> {
    None
}
