// SPDX-License-Identifier: BSD-2-Clause
//! An x86 core's clock rate from its performance counters, which Intel
//! and AMD processors share (`cpu_est_clockrate`).
//!
//! Behavior reference: sys/x86/x86/cpu_machdep.c.

/// `MSR_MPERF`: counts at the TSC's rate while the core runs.
pub const MSR_MPERF: u32 = 0xe7;
/// `MSR_APERF`: counts at the core's own rate.
pub const MSR_APERF: u32 = 0xe8;

/// A core's clock rate in Hz from two samples of the performance
/// counters and the time-stamp counter, taken `tsc` ticks apart over a
/// busy interval (`cpu_est_clockrate`): the TSC rate times the ratio the
/// core's own counter ran at the reference counter's. `tsc_hz` is the
/// TSC's frequency. `None` if the reference counter did not move (the
/// core was halted, or the counters do not exist).
#[must_use]
pub fn clock_rate_hz(tsc_hz: u64, mperf: u64, aperf: u64) -> Option<u64> {
    if mperf == 0 {
        return None;
    }
    let hz = u128::from(tsc_hz) * u128::from(aperf) / u128::from(mperf);
    u64::try_from(hz).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_rate_is_the_tsc_rate_scaled_by_the_counters() {
        // 4.69 GHz TSC; the core ran at 5.4 GHz: the actual counter
        // counted 1.151 times faster.
        let hz = clock_rate_hz(4_691_215_700, 4_691_000, 5_400_000).unwrap();
        assert!((5_400_000_000..=5_401_000_000).contains(&hz), "{hz}");
        assert_eq!(
            clock_rate_hz(4_000_000_000, 1000, 1000),
            Some(4_000_000_000)
        );
        assert_eq!(clock_rate_hz(4_000_000_000, 0, 1000), None);
    }
}
