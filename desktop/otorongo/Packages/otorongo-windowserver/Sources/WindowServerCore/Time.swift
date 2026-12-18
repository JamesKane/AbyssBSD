// SPDX-License-Identifier: BSD-2-Clause
//
// Monotonic time in nanoseconds. From ADE (e329b0c2^/381a0bc4, undertow
// Time.swift), relicensed BSD-2-Clause by the owner.
//
// Everything the frame clock does is an absolute CLOCK_MONOTONIC nanosecond
// count: the present loop compares deadlines to now thousands of times a
// second, and a UInt64 costs nothing to read, compare or record. Both calls
// are allocation-free and must stay so; they are on the present path.

#if canImport(Glibc)
import Glibc
#endif

package enum Mono {
    /// Now, as CLOCK_MONOTONIC nanoseconds.
    @inline(__always)
    package static func now() -> UInt64 {
        var ts = timespec()
        unsafe clock_gettime(CLOCK_MONOTONIC, &ts)
        return UInt64(ts.tv_sec) &* 1_000_000_000 &+ UInt64(ts.tv_nsec)
    }

    /// Sleep until an absolute monotonic deadline. Absolute (`TIMER_ABSTIME`),
    /// because sleeping for an interval brings back the drift the frame clock
    /// exists to remove. A deadline already past returns at once.
    @inline(__always)
    package static func sleep(untilNs deadline: UInt64) {
        var ts = timespec(tv_sec: Int(deadline / 1_000_000_000),
                          tv_nsec: Int(deadline % 1_000_000_000))
        while unsafe clock_nanosleep(CLOCK_MONOTONIC, TIMER_ABSTIME, &ts, nil) == EINTR {}
    }

    /// `a - b`, clamped at zero. A UInt64 that went negative would wrap to
    /// ~584 years, which as a deadline means "sleep for ever".
    @inline(__always)
    package static func since(_ b: UInt64, _ a: UInt64) -> UInt64 {
        a > b ? a &- b : 0
    }
}
