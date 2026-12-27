// SPDX-License-Identifier: BSD-2-Clause
//! What a thread or a process has used, and how it adds up as threads
//! leave and children are reaped.
//!
//! Behavior reference: sys/kern/kern_resource.c (`ruadd`, `calcru`).

use abi::resource::Rusage;
use abi::time::Timeval;

/// Resource use, as FreeBSD's `struct rusage` keeps it, plus the run time
/// behind its times.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub utime_us: u64,
    pub stime_us: u64,
    pub maxrss_kb: i64,
    pub nvcsw: u64,
    pub nivcsw: u64,
    /// `ru_minflt`, `ru_majflt`, `ru_nsignals`, and the pages copied for
    /// writes, which no `rusage` shows.
    pub tallies: [u64; 4],
    /// `ru_inblock`, `ru_oublock`, `ru_msgsnd`, `ru_msgrcv`.
    pub io: [u64; 4],
}

impl Usage {
    /// `ruadd`: sums, and the larger peak.
    pub fn add(&mut self, o: &Self) {
        self.utime_us += o.utime_us;
        self.stime_us += o.stime_us;
        self.maxrss_kb = self.maxrss_kb.max(o.maxrss_kb);
        self.nvcsw += o.nvcsw;
        self.nivcsw += o.nivcsw;
        for (a, b) in self.tallies.iter_mut().zip(o.tallies) {
            *a += b;
        }
        for (a, b) in self.io.iter_mut().zip(o.io) {
            *a += b;
        }
    }

    /// As user programs read it.
    #[must_use]
    pub fn rusage(&self) -> Rusage {
        let count = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
        let [minor, major, signals, _] = self.tallies.map(count);
        let [inblock, oublock, msgsnd, msgrcv] = self.io.map(count);
        Rusage {
            ru_minflt: minor,
            ru_majflt: major,
            ru_nsignals: signals,
            ru_utime: Timeval::from_us(self.utime_us),
            ru_stime: Timeval::from_us(self.stime_us),
            ru_maxrss: self.maxrss_kb,
            ru_nvcsw: count(self.nvcsw),
            ru_nivcsw: count(self.nivcsw),
            ru_inblock: inblock,
            ru_oublock: oublock,
            ru_msgsnd: msgsnd,
            ru_msgrcv: msgrcv,
            ..Rusage::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn used(n: u64) -> Usage {
        Usage {
            utime_us: 1_500_000 * n,
            stime_us: 10 * n,
            maxrss_kb: i64::try_from(100 * n).unwrap(),
            nvcsw: n,
            nivcsw: 2 * n,
            tallies: [3 * n, 4 * n, 5 * n, 10 * n],
            io: [6 * n, 7 * n, 8 * n, 9 * n],
        }
    }

    #[test]
    fn all_is_summed_but_the_peak() {
        let mut u = used(2);
        u.add(&used(1));
        assert_eq!(
            u,
            Usage {
                maxrss_kb: 200,
                ..used(3)
            }
        );
        u.add(&used(4));
        assert_eq!(u.maxrss_kb, 400);
    }

    #[test]
    fn each_count_has_its_field() {
        let r = used(1).rusage();
        assert_eq!((r.ru_utime.tv_sec, r.ru_utime.tv_usec), (1, 500_000));
        assert_eq!((r.ru_stime.tv_sec, r.ru_stime.tv_usec), (0, 10));
        assert_eq!((r.ru_maxrss, r.ru_nvcsw, r.ru_nivcsw), (100, 1, 2));
        assert_eq!((r.ru_minflt, r.ru_majflt, r.ru_nsignals), (3, 4, 5));
        assert_eq!((r.ru_inblock, r.ru_oublock), (6, 7));
        assert_eq!((r.ru_msgsnd, r.ru_msgrcv), (8, 9));
    }

    #[test]
    fn a_count_too_large_is_the_largest() {
        let u = Usage {
            nvcsw: u64::MAX,
            ..Usage::default()
        };
        assert_eq!(u.rusage().ru_nvcsw, i64::MAX);
    }
}
