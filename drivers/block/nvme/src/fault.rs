// SPDX-License-Identifier: BSD-2-Clause
//! Faults the kernel's tests inject into one controller, to drive the
//! timeout recovery: interrupts that do nothing (a missed interrupt the
//! watchdog's poll must make up for), completions the driver drops as if
//! they never came (a command the controller never answers, which only a
//! reset recovers), and a short I/O timeout. Nothing is injected until a
//! test selects a controller.

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

/// The unit faults are injected into; `u32::MAX` for none.
static UNIT: AtomicU32 = AtomicU32::new(u32::MAX);
static IGNORE_INTERRUPTS: AtomicBool = AtomicBool::new(false);
static LOSE: AtomicU32 = AtomicU32::new(0);
static LOSE_ADMIN: AtomicU32 = AtomicU32::new(0);
/// The timeout in milliseconds, 0 for the controller's own.
static TIMEOUT_MS: AtomicU64 = AtomicU64::new(0);

// Relaxed throughout: the hooks are set before the I/O they affect is
// started, by the thread that starts it.

/// Injects into `nvme<unit>`, or clears every fault with `None`.
pub fn target(unit: Option<u32>) {
    if unit.is_none() {
        IGNORE_INTERRUPTS.store(false, Ordering::Relaxed);
        LOSE.store(0, Ordering::Relaxed);
        LOSE_ADMIN.store(0, Ordering::Relaxed);
        TIMEOUT_MS.store(0, Ordering::Relaxed);
    }
    UNIT.store(unit.unwrap_or(u32::MAX), Ordering::Relaxed);
}

/// What the dump queue is made to do (docs/kernel/dumps.md §8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DumpFault {
    /// Nothing.
    None,
    /// The controller never answers a dump command, so the deadline ends it.
    NoAnswer,
    /// The controller counts as failed.
    Failed,
}

static DUMP_FAULT: AtomicU32 = AtomicU32::new(0);

/// Makes the dump queue fail as `f` says.
pub fn dump(f: DumpFault) {
    DUMP_FAULT.store(f as u32, Ordering::Relaxed);
}

pub(crate) fn dump_fault() -> DumpFault {
    match DUMP_FAULT.load(Ordering::Relaxed) {
        1 => DumpFault::NoAnswer,
        2 => DumpFault::Failed,
        _ => DumpFault::None,
    }
}

/// How an attach is made to fail once the controller is enabled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailAttach {
    /// It is not.
    No,
    /// As one whose identify command fails: the driver turns the
    /// controller off.
    TurnedOff,
    /// As a driver with a mistake does: the controller stays enabled, and
    /// what it was given is the framework's to look after.
    LeftOn,
}

static FAIL_ATTACH: AtomicU32 = AtomicU32::new(FailAttach::No as u32);
/// What a failed attach left: bit 63 set, and the controller's
/// configuration register in the low 32 bits.
static GAVE_UP: AtomicU64 = AtomicU64::new(0);

/// Makes the next attach fail after it has enabled the controller.
pub fn fail_next_attach(how: FailAttach) {
    GAVE_UP.store(0, Ordering::Relaxed);
    FAIL_ATTACH.store(how as u32, Ordering::Relaxed);
}

pub(crate) fn take_fail_attach() -> FailAttach {
    match FAIL_ATTACH.swap(FailAttach::No as u32, Ordering::Relaxed) {
        1 => FailAttach::TurnedOff,
        2 => FailAttach::LeftOn,
        _ => FailAttach::No,
    }
}

pub(crate) fn record_gave_up(cc: u32) {
    GAVE_UP.store(1 << 63 | u64::from(cc), Ordering::Relaxed);
}

/// The controller's configuration register as the driver last left a
/// controller it turned off (a failed attach, or a stop), read back from
/// the hardware; `None` if it turned none off since [`fail_next_attach`].
pub fn gave_up() -> Option<u32> {
    let v = GAVE_UP.load(Ordering::Relaxed);
    (v >> 63 != 0).then_some(v as u32)
}

/// Makes the controller's interrupt handlers do nothing.
pub fn ignore_interrupts(on: bool) {
    IGNORE_INTERRUPTS.store(on, Ordering::Relaxed);
}

/// Drops the controller's next `n` I/O completions.
pub fn lose_completions(n: u32) {
    LOSE.store(n, Ordering::Relaxed);
}

/// Drops the controller's next `n` admin completions.
pub fn lose_admin_completions(n: u32) {
    LOSE_ADMIN.store(n, Ordering::Relaxed);
}

/// Times the controller's commands out after `ms` milliseconds (below the
/// sysctl's five-second floor), or after its own period with `None`.
pub fn timeout_ms(ms: Option<u64>) {
    TIMEOUT_MS.store(ms.unwrap_or(0), Ordering::Relaxed);
}

fn targets(unit: u32) -> bool {
    UNIT.load(Ordering::Relaxed) == unit
}

pub(crate) fn ignoring(unit: u32) -> bool {
    IGNORE_INTERRUPTS.load(Ordering::Relaxed) && targets(unit)
}

/// Whether to drop this completion of `unit`'s.
pub(crate) fn lose(unit: u32) -> bool {
    take_one(&LOSE, unit)
}

/// The same for an admin completion.
pub(crate) fn lose_admin(unit: u32) -> bool {
    take_one(&LOSE_ADMIN, unit)
}

fn take_one(left: &AtomicU32, unit: u32) -> bool {
    left.load(Ordering::Relaxed) != 0
        && targets(unit)
        && left
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
            .is_ok()
}

pub(crate) fn timeout_override_ns(unit: u32) -> Option<u64> {
    let ms = TIMEOUT_MS.load(Ordering::Relaxed);
    (ms != 0 && targets(unit)).then(|| ms.saturating_mul(1_000_000))
}

/// The same for admin commands, in milliseconds.
pub(crate) fn admin_timeout_ms(unit: u32) -> Option<u64> {
    timeout_override_ns(unit).map(|ns| ns / 1_000_000)
}
