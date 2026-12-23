// SPDX-License-Identifier: BSD-2-Clause
//! `reassemble tcp`: a connection's hop limits are not let sink, and its
//! timestamps are hidden behind a number of this filter's, and used to tell
//! what cannot be part of it.
//!
//! A hop limit lower than others of the same end is how a packet is made to
//! reach whoever listens on the way but not the other end. The timestamps of a
//! host say how long it has run, and which connections behind one address are
//! the same host's. They also only grow, at 1 kHz at the most, and each end
//! repeats the other's, so a stranger who guesses the sequence numbers must
//! guess these too.
//!
//! Behavior reference: sys/netpfil/pf/pf_norm.c (`pf_normalize_tcp_init`,
//! `pf_normalize_tcp_stateful`), without what it prints.

use crate::rewrite::Shift;
use crate::scrub::{option, patch};
use crate::track::{RST, SYN, Segment, at_or_after, level};

/// `TCPOPT_TIMESTAMP` and `TCPOLEN_TIMESTAMP`.
const TIMESTAMP: u8 = 8;
const LENGTH: usize = 10;

/// `TS_MAX_IDLE`, after which one may have come round, and `TS_MAX_CONN`,
/// after which the first says nothing of the later ones: milliseconds.
const MAX_IDLE: u64 = 24 * 24 * 60 * 60 * 1000;
const MAX_CONNECTION: u64 = MAX_IDLE / 2;

/// `TS_MAXFREQ`: ticks in a second, 1000 and a tenth more.
const FASTEST: u64 = 1100;

/// Whether its data has timestamps (`PFSS_DATA_TS`, `PFSS_DATA_NOTS`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Data {
    Unknown,
    With,
    Without,
}

/// How far they are to be trusted (`PFSS_PAWS`, `PFSS_PAWS_IDLED`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Trust {
    /// None was repeated yet.
    New,
    Full,
    /// They may have come round.
    Idled,
}

/// Timestamps of an end that began with one.
#[derive(Clone, Copy, Debug)]
struct Clock {
    /// What is added to them on the way (`pfss_ts_mod`).
    offset: u32,
    /// When the last came, in milliseconds.
    at: u64,
    first: u32,
    last: u32,
    /// The other end's that it repeated last.
    echo: u32,
    data: Data,
    trust: Trust,
}

/// What is known of one end (`struct pf_state_scrub`).
#[derive(Clone, Copy, Debug)]
struct End {
    hops: u8,
    clock: Option<Clock>,
}

/// Of both ends: the one that began the connection first.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Stamps([Option<End>; 2]);

/// What a segment is looked at with.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Seen<'a> {
    pub(crate) segment: &'a Segment,
    /// Its hop limit.
    pub(crate) hops: u8,
    /// How far its sender and the other end are.
    pub(crate) levels: [u8; 2],
    /// Uptimes in milliseconds: now, and of the state's beginning.
    pub(crate) now: u64,
    pub(crate) created: u64,
    /// `set timeout tcp.tsdiff`, in seconds.
    pub(crate) slack: u32,
    pub(crate) random: fn() -> u32,
}

/// `SEQ_LT`.
fn before(a: u32, b: u32) -> bool {
    !at_or_after(a, b)
}

/// The two numbers of the timestamp option at `at` of `o`.
fn numbers(o: &[u8], at: usize) -> [u32; 2] {
    let word = |i: usize| u32::from_be_bytes([o[i], o[i + 1], o[i + 2], o[i + 3]]);
    [word(at + 2), word(at + 6)]
}

impl Stamps {
    /// Looks at a segment from the end that began the connection, or, not
    /// `forward`, from the other. The hop limit it is to have; its options `o`
    /// are changed, and by how much its checksum is goes to `by`. None if it
    /// cannot be one of the connection's.
    pub(crate) fn pass(
        &mut self,
        forward: bool,
        s: &Seen<'_>,
        o: &mut [u8],
        by: &mut Shift,
    ) -> Option<u8> {
        let (me, other) = (usize::from(!forward), usize::from(forward));
        let from = self.0[me].get_or_insert_with(|| End::new(s, o));
        from.hops = from.hops.max(s.hops);
        let hops = from.hops;
        let mut from = *from;
        let mut to = self.0[other];
        let there = to.as_mut().and_then(|t| t.clock.as_mut());
        let kept = there.as_ref().map(|c| c.offset);
        let mut got = None;
        if from.clock.is_some() || kept.is_some() {
            let mut at = 0;
            while let Some(i) = option(o, at, TIMESTAMP, LENGTH) {
                if got.is_some() {
                    return None;
                }
                let [mine, mut echo] = numbers(o, i);
                if let Some(c) = &from.clock
                    && mine != 0
                {
                    patch(o, i + 2, mine.wrapping_add(c.offset).to_be_bytes(), by);
                }
                if let Some(offset) = kept
                    && echo != 0
                {
                    echo = echo.wrapping_sub(offset);
                    patch(o, i + 6, echo.to_be_bytes(), by);
                }
                got = Some((mine, echo));
                at = i + usize::from(o[i + 1]);
            }
        }
        if let Some(c) = &mut from.clock {
            c.idle(s.now, s.now.saturating_sub(s.created) > MAX_CONNECTION);
        }
        if let Some(c) = there {
            c.idle(s.now, false);
            if let Some(f) = &from.clock
                && f.trust == Trust::Full
                && c.trust == Trust::Full
                && !f.fits(c, s, got)
            {
                return None;
            }
        }
        if let Some(c) = &mut from.clock {
            c.learn(s, got);
        }
        (self.0[me], self.0[other]) = (Some(from), to);
        Some(hops)
    }
}

impl End {
    /// `pf_normalize_tcp_init`.
    fn new(s: &Seen<'_>, o: &[u8]) -> Self {
        let at = option(o, 0, TIMESTAMP, LENGTH).filter(|_| s.segment.flags & SYN != 0);
        let clock = at.map(|i| {
            let [first, echo] = numbers(o, i);
            Clock {
                offset: (s.random)(),
                at: s.now,
                first,
                last: first,
                echo,
                data: Data::Unknown,
                trust: Trust::New,
            }
        });
        Self {
            hops: s.hops,
            clock,
        }
    }
}

impl Clock {
    fn idle(&mut self, now: u64, old: bool) {
        if self.trust == Trust::Full && (old || now.saturating_sub(self.at) > MAX_IDLE) {
            self.trust = Trust::Idled;
        }
    }

    /// Whether a segment of this one's end, with the timestamp and echo `got`,
    /// can come after what is known of both.
    fn fits(&self, other: &Self, s: &Seen<'_>, got: Option<(u32, u32)>) -> bool {
        let Some((mine, echo)) = got else {
            // Resets and acknowledgements without data often have none, and
            // some devices answer in a host's place without; but who has sent
            // data with them goes on so.
            let asked = s.segment.flags & RST == 0 && s.segment.len > 0;
            return !(asked && self.data == Data::With);
        };
        if s.levels.iter().any(|l| *l < level::ESTABLISHED) {
            return true;
        }
        let ms = s.now.saturating_sub(self.at) + u64::from(s.slack) * 1000;
        // Not past half of all numbers, which would be before again.
        let ticks = u32::try_from(ms * FASTEST / 1000).unwrap_or(u32::MAX);
        let newest = self.last.wrapping_add(ticks.min(u32::MAX / 2));
        // It is no older than the last that the other end has seen, and no
        // newer than its clock can be; and it repeats one the other end sent.
        at_or_after(mine, other.echo)
            && at_or_after(newest, mine)
            && (echo == 0 || at_or_after(other.last, echo) && at_or_after(echo, other.first))
    }

    fn learn(&mut self, s: &Seen<'_>, got: Option<(u32, u32)>) {
        if s.segment.len > 0 && self.data == Data::Unknown {
            self.data = if got.is_some() {
                Data::With
            } else {
                Data::Without
            };
        }
        let Some((mine, echo)) = got.filter(|_| self.trust != Trust::Idled) else {
            return;
        };
        let new = self.trust == Trust::New;
        self.at = s.now;
        if new || at_or_after(mine, self.last) {
            self.last = mine;
        }
        if echo != 0 {
            if new || at_or_after(echo, self.echo) {
                self.echo = echo;
            }
            if new && (before(mine, self.first) || self.first == 0) {
                self.first = mine;
            }
            self.trust = Trust::Full;
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;
    use crate::track::ACK;

    /// Two ends with clocks of their own, and the filter between.
    struct Net {
        stamps: Stamps,
        now: u64,
        level: u8,
    }

    impl Net {
        /// A segment past the filter: its hop limit and numbers after it.
        fn send(
            &mut self,
            forward: bool,
            (flags, len): (u8, u32),
            hops: u8,
            t: Option<[u32; 2]>,
        ) -> Option<(u8, [u32; 2])> {
            let mut o = Vec::new();
            if let Some([a, b]) = t {
                o.extend([1, 1, 8, 10]);
                o.extend(a.to_be_bytes());
                o.extend(b.to_be_bytes());
            }
            let segment = Segment {
                flags,
                len,
                ..Segment::default()
            };
            let seen = Seen {
                segment: &segment,
                hops,
                levels: [self.level; 2],
                now: self.now,
                created: 0,
                slack: 30,
                random: || 1_000_000,
            };
            let hops = self
                .stamps
                .pass(forward, &seen, &mut o, &mut Shift::default())?;
            Some((hops, t.map_or([0; 2], |_| numbers(&o, 2))))
        }

        /// One whose ends have met: their clocks are 5000 and 70 ahead.
        fn open() -> Self {
            let mut n = Self {
                stamps: Stamps::default(),
                now: 1000,
                level: level::SYN_SENT,
            };
            let out = n.send(true, (SYN, 0), 60, Some([6000, 0])).unwrap();
            assert_eq!(out, (60, [1_006_000, 0]));
            // The other end repeats what it saw.
            let out = n.send(false, (SYN | ACK, 0), 50, Some([1070, 1_006_000]));
            assert_eq!(out.unwrap(), (50, [1_001_070, 6000]));
            let out = n.send(true, (ACK, 0), 60, Some([6001, 1_001_070]));
            assert_eq!(out.unwrap(), (60, [1_006_001, 1070]));
            n.level = level::ESTABLISHED;
            n
        }
    }

    #[test]
    fn stamps_are_hidden_and_hops_do_not_sink() {
        let mut n = Net::open();
        n.now += 500;
        let out = n.send(true, (ACK, 100), 3, Some([6500, 1_001_070]));
        assert_eq!(out.unwrap(), (60, [1_006_500, 1070]));
        let out = n.send(false, (ACK, 0), 64, Some([1571, 1_006_500]));
        assert_eq!(out.unwrap(), (64, [1_001_571, 6500]));
    }

    #[test]
    fn what_no_clock_says_is_dropped() {
        let ask = |after: u64, what, t| {
            let mut n = Net::open();
            n.now += 100;
            let first = n.send(true, (ACK, 100), 60, Some([6100, 1_001_070]));
            assert!(first.is_some());
            n.now += after;
            n.send(true, what, 60, t).is_some()
        };
        let data = (ACK, 10);
        assert!(ask(0, data, Some([6100, 1_001_070])));
        // Older than what the other end has seen; past what a clock can do;
        // an echo of what was never sent, or of before the beginning.
        assert!(!ask(0, data, Some([5999, 1_001_070])));
        assert!(ask(10_000, data, Some([6100 + 44_000, 1_001_070])));
        assert!(!ask(10_000, data, Some([6100 + 44_001, 1_001_070])));
        assert!(!ask(0, data, Some([6100, 1_001_071])));
        assert!(!ask(0, data, Some([6100, 1_001_069])));
        // Data without one, where there was some with; not so a reset.
        assert!(!ask(0, data, None));
        assert!(ask(0, (ACK, 0), None) && ask(0, (ACK | RST, 0), None));
        // After a long pause none is known to be wrong.
        assert!(ask(MAX_IDLE + 1, data, Some([3, 1_001_070])));
    }

    #[test]
    fn ends_without_stamps_are_left_alone() {
        let mut n = Net {
            stamps: Stamps::default(),
            now: 0,
            level: level::ESTABLISHED,
        };
        // Picked up midway: no SYN says that they are to be trusted.
        for t in [Some([5, 9]), None, Some([1, 1])] {
            let out = n.send(true, (ACK, 1), 64, t).unwrap();
            assert_eq!(out.1, t.unwrap_or([0; 2]));
        }
        let mut n = Net::open();
        // Two in one segment are of no TCP.
        let mut o = [8, 10, 0, 0, 0, 1, 0, 0, 0, 1].repeat(2);
        let seen = Seen {
            segment: &Segment::default(),
            hops: 1,
            levels: [level::ESTABLISHED; 2],
            now: 0,
            created: 0,
            slack: 0,
            random: || 0,
        };
        let out = n.stamps.pass(true, &seen, &mut o, &mut Shift::default());
        assert!(out.is_none());
    }
}
