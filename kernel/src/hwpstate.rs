// SPDX-License-Identifier: BSD-2-Clause
//! What `hwpstate_amd` and `hwpstate_intel` share: running on the core a
//! register belongs to, measuring a core's clock, and
//! `machdep.hwpstate_pkg_ctrl`.
//!
//! Behavior reference: sys/x86/cpufreq/hwpstate_common.c,
//! sys/x86/x86/cpu_machdep.c (`cpu_est_clockrate`).

use alloc::boxed::Box;
use alloc::vec::Vec;

use abi::errno::Errno;
use cpufreq::x86_clock::{self as clock, MSR_APERF, MSR_MPERF};
use cpufreq::{FreqDriver, Setting};
use hal::CpuId;
use sched::Sleepable;
use sysctl::{Number, Value};

use crate::arch::cpu::{enable_interrupts, rdmsr, save_disable_interrupts};

/// How long the clock rate is measured, with the core kept busy.
const MEASURE_US: u64 = 1000;

/// Runs `f` on `cpu`, which the thread is bound to meanwhile.
pub(crate) fn on_cpu<R>(cpu: u32, f: impl FnOnce() -> R) -> R {
    let was = sched::bound_cpu();
    sched::move_to(Some(CpuId(cpu)));
    let r = f();
    sched::move_to(was);
    r
}

/// A boolean tunable, `default` if unset.
pub(crate) fn tunable(name: &str, default: bool) -> bool {
    crate::boot::value(name).map_or(default, |v| !matches!(v, "0" | "no" | "off" | "false"))
}

/// Whether this processor mixes core types (CPUID 7 EDX bit 15).
fn hybrid() -> bool {
    core::arch::x86_64::__cpuid(0).eax >= 7
        && core::arch::x86_64::__cpuid_count(7, 0).edx & (1 << 15) != 0
}

/// `machdep.hwpstate_pkg_ctrl`: whether a request is for the whole
/// package. Never on a processor that mixes core types, where the last
/// core to write would set every core's frequency, so all of them could
/// run at the small cores'.
pub(crate) fn pkg_ctrl() -> bool {
    tunable("machdep.hwpstate_pkg_ctrl", true) && !hybrid()
}

/// Adds `machdep.hwpstate_pkg_ctrl`, once.
pub(crate) fn add_globals(s: &Sleepable) {
    const NAME: &str = "hwpstate_pkg_ctrl";
    bus::manager().sysctl(s, &mut |t| {
        let Some(md) = t.child(t.root(), "machdep") else {
            return;
        };
        if t.child(md, NAME).is_none() {
            let _ = t.add_value(
                md,
                Number::Auto,
                NAME,
                "Set 1 (default) to enable package-level control, 0 to disable",
                Value::U8(Box::new(|| u8::from(pkg_ctrl()))),
            );
        }
    });
}

/// Whether `MPERF` and `APERF` exist (CPUID 6 ECX bit 0).
fn has_perf_counters() -> bool {
    core::arch::x86_64::__cpuid(0).eax >= 6 && core::arch::x86_64::__cpuid(6).ecx & 1 != 0
}

/// The core's clock rate in MHz (`cpu_est_clockrate`): with interrupts
/// off, the reference and actual counters over a short busy interval,
/// scaled by the TSC's rate. On the core.
fn clock_mhz() -> Option<i32> {
    if !has_perf_counters() {
        return None;
    }
    let tsc_hz = crate::time::frequency();
    let irq = save_disable_interrupts();
    // SAFETY: MPERF and APERF exist (CPUID 6), and reading them has no
    // side effects.
    let (m0, a0) = unsafe { (rdmsr(MSR_MPERF), rdmsr(MSR_APERF)) };
    let start = crate::time::counter();
    let ticks = u128::from(MEASURE_US) * u128::from(tsc_hz) / 1_000_000;
    while u128::from(crate::time::counter().wrapping_sub(start)) < ticks {
        core::hint::spin_loop();
    }
    // SAFETY: as above.
    let (m1, a1) = unsafe { (rdmsr(MSR_MPERF), rdmsr(MSR_APERF)) };
    if irq {
        enable_interrupts();
    }
    let hz = clock::clock_rate_hz(tsc_hz, m1.wrapping_sub(m0), a1.wrapping_sub(a0))?;
    i32::try_from(hz / 1_000_000).ok()
}

/// A core's frequency as `cpufreq` sees it: information only.
pub(crate) struct Info;

impl FreqDriver for Info {
    fn settings(&self) -> Vec<Setting> {
        Vec::new()
    }

    fn get(&self) -> Option<i32> {
        clock_mhz()
    }

    fn set(&self, _: i32) -> Result<(), Errno> {
        Err(Errno::EOPNOTSUPP)
    }
}
