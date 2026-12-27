// SPDX-License-Identifier: BSD-2-Clause
//! Calls to the firmware under the kernel: the RISC-V Supervisor Binary
//! Interface (SBI) 2.0. A call is an `ecall` with the extension in `a7`, the
//! function in `a6` and arguments from `a0`; it returns a status in `a0` and a
//! value in `a1` and keeps every other register.
//!
//! Behavior reference: sys/riscv/riscv/sbi.c.

use core::arch::asm;

const EXT_BASE: u64 = 0x10;
const EXT_TIME: u64 = 0x5449_4d45;
const EXT_REMOTE_FENCE: u64 = 0x5246_4e43;
const EXT_HART_STATE: u64 = 0x0048_534d;
const EXT_SYSTEM_RESET: u64 = 0x5352_5354;

/// A call that failed, with SBI's status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Error(pub i64);

/// Makes a call.
///
/// # Safety
///
/// The call must not break what the caller relies on: it may start a CPU,
/// reset the machine, or write memory it is given the address of.
#[inline]
unsafe fn call(extension: u64, function: u64, args: [u64; 5]) -> Result<u64, Error> {
    let (status, value): (i64, u64);
    // SAFETY: the caller's contract; the firmware keeps the other registers.
    unsafe {
        asm!(
            "ecall",
            inout("a0") args[0] => status,
            inout("a1") args[1] => value,
            in("a2") args[2],
            in("a3") args[3],
            in("a4") args[4],
            in("a6") function,
            in("a7") extension,
            options(nostack),
        );
    }
    if status == 0 {
        Ok(value)
    } else {
        Err(Error(status))
    }
}

/// Whether the firmware has `extension`.
fn has(extension: u64) -> bool {
    // SAFETY: a question.
    unsafe { call(EXT_BASE, 3, [extension, 0, 0, 0, 0]) }.is_ok_and(|v| v != 0)
}

/// The specification's version the firmware follows, major and minor.
#[must_use]
pub fn version() -> (u32, u32) {
    // SAFETY: a question.
    let v = unsafe { call(EXT_BASE, 0, [0; 5]) }.unwrap_or(0);
    let part = |v: u64| u32::try_from(v).unwrap_or(0);
    (part(v >> 24 & 0x7f), part(v & 0xff_ffff))
}

/// The firmware's name, as FreeBSD prints it, and its version.
#[must_use]
pub fn implementation() -> (&'static str, u64) {
    // SAFETY: questions.
    let (id, version) = unsafe {
        (
            call(EXT_BASE, 1, [0; 5]).unwrap_or(u64::MAX),
            call(EXT_BASE, 2, [0; 5]).unwrap_or(0),
        )
    };
    let name = match id {
        0 => "Berkely Boot Loader",
        1 => "OpenSBI",
        2 => "Xvisor",
        3 => "KVM",
        4 => "RustSBI",
        5 => "Diosix",
        6 => "Coffer",
        7 => "Xen Project",
        8 => "PolarFire Hart Software Services",
        9 => "coreboot",
        10 => "oreboot",
        11 => "bhyve",
        _ => "Unrecognized Implementation",
    };
    (name, version)
}

/// The CPU's vendor, architecture and implementation (`mvendorid`,
/// `marchid`, `mimpid`).
#[must_use]
pub fn machine_ids() -> [u64; 3] {
    // SAFETY: questions.
    [4, 5, 6].map(|f| unsafe { call(EXT_BASE, f, [0; 5]) }.unwrap_or(0))
}

/// The extensions the kernel cannot do without that the firmware lacks.
pub fn missing() -> impl Iterator<Item = &'static str> {
    [
        (EXT_TIME, "TIME"),
        (EXT_REMOTE_FENCE, "RFENCE"),
        (EXT_HART_STATE, "HSM"),
    ]
    .into_iter()
    .filter(|&(e, _)| !has(e))
    .map(|(_, name)| name)
}

/// Has this CPU's timer interrupt it once the counter reaches `count`.
#[inline]
pub fn set_timer(count: u64) {
    // SAFETY: only the timer changes.
    let _ = unsafe { call(EXT_TIME, 0, [count, 0, 0, 0, 0]) };
}

/// `hart_mask_base` that means every CPU.
const ALL: u64 = u64::MAX;

/// Drops every CPU's translations for `[va, va + len)`, under every tag and
/// the global ones too, and waits until they have. A CPU does its part in the
/// firmware, whether or not it has interrupts masked.
pub fn remote_sfence_vma(va: u64, len: u64) {
    // SAFETY: dropping translations changes no memory.
    let r = unsafe { call(EXT_REMOTE_FENCE, 1, [0, ALL, va, len, 0]) };
    // A CPU left with an old translation would go wrong anywhere.
    assert!(r.is_ok(), "remote sfence.vma: {r:?}");
}

/// Has every CPU fetch instructions as memory holds them now (`FENCE.I`).
pub fn remote_fence_i() {
    // SAFETY: a barrier.
    let r = unsafe { call(EXT_REMOTE_FENCE, 0, [0, ALL, 0, 0, 0]) };
    assert!(r.is_ok(), "remote fence.i: {r:?}");
}

/// Starts CPU `hart` at physical address `entry`, with translation off, its
/// hart ID in `a0` and `argument` in `a1`. It sees what was written before.
///
/// # Safety
///
/// `entry` must be code that is safe to run on that CPU with that argument.
///
/// # Errors
///
/// The firmware's status: the CPU does not run, or already did.
pub unsafe fn hart_start(hart: u64, entry: u64, argument: u64) -> Result<(), Error> {
    // SAFETY: a barrier.
    unsafe { asm!("fence iorw, iorw", options(nostack)) };
    // SAFETY: the caller's contract.
    unsafe { call(EXT_HART_STATE, 0, [hart, entry, argument, 0, 0]) }.map(|_| ())
}

/// What to do to the machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reset {
    Shutdown,
    ColdReboot,
}

/// Resets the machine. Returns only if the firmware cannot.
pub fn system_reset(how: Reset) {
    let kind = match how {
        Reset::Shutdown => 0,
        Reset::ColdReboot => 1,
    };
    // SAFETY: the caller wants the machine gone.
    let _ = unsafe { call(EXT_SYSTEM_RESET, 0, [kind, 0, 0, 0, 0]) };
}
