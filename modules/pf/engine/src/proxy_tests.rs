// SPDX-License-Identifier: BSD-2-Clause
//! Connections whose numbers the filter changes, or which it opens itself.

use alloc::vec::Vec;

use net::pfil::{Answer, At, Dir, Filter, Point, Segment, Verdict};

use crate::Syncookies;
use crate::filter_tests::{A, B, ip4, packet, pass, port, quick};
use crate::packet::Reason;
use crate::rule::{Settings, flag, keep, op};
use crate::scrub::SCRUB_TCP;
use crate::tests::Process;
use crate::track::{ACK, FIN, RST, SYN};

pub(crate) const ME: ([u8; 4], u16) = (A, 1024);
pub(crate) const WEB: ([u8; 4], u16) = (B, 80);

/// The checksum over `b` and an IPv4 pseudo-header from `A` and `B`, 0 if it
/// has a right one.
fn sum(b: &[u8]) -> u16 {
    let len = u16::try_from(b.len()).unwrap().to_be_bytes();
    let mut s = 0u32;
    for w in [&A[..], &B, &[0, 6], &len, b]
        .into_iter()
        .flat_map(|b| b.chunks(2))
    {
        s += u32::from(u16::from_be_bytes([w[0], *w.get(1).unwrap_or(&0)]));
    }
    while s > 0xffff {
        s = (s & 0xffff) + (s >> 16);
    }
    !u16::try_from(s).unwrap()
}

pub(crate) type End = ([u8; 4], u16);

/// A segment with a right checksum.
pub(crate) fn tcp(
    (from, to): (End, End),
    (seq, ack, flags): (u32, u32, u8),
    options: &[u8],
    data: usize,
) -> Vec<u8> {
    let mut b = alloc::vec![0u8; 20];
    b[..2].copy_from_slice(&from.1.to_be_bytes());
    b[2..4].copy_from_slice(&to.1.to_be_bytes());
    b[4..8].copy_from_slice(&seq.to_be_bytes());
    b[8..12].copy_from_slice(&ack.to_be_bytes());
    b[12] = u8::try_from((20 + options.len()) / 4 * 16).unwrap();
    b[13] = flags;
    b[14..16].copy_from_slice(&8000u16.to_be_bytes());
    b.extend(options);
    b.extend((0..data).map(|i| u8::try_from(i % 256).unwrap()));
    let s = sum(&b);
    b[16..18].copy_from_slice(&s.to_be_bytes());
    ip4(from.0, to.0, 6, &[], &b)
}

fn number(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(b[at..at + 4].try_into().unwrap())
}

impl Process {
    /// `b` past the filter, if it gets there; its transport's checksum is
    /// right.
    pub(crate) fn goes(&self, b: &[u8], dir: Dir) -> Option<Vec<u8>> {
        let at = At {
            point: Point::Ip,
            dir,
            ifindex: self.lo0(),
        };
        let pf = self.stacks.of(&self.vnet);
        let Verdict::Pass(m) = pf.check(&self.vnet, &net::view::enter(), at, packet(b)) else {
            return None;
        };
        let mut out = alloc::vec![0; m.len()];
        m.data.copy_out(0, &mut out);
        assert_eq!(sum(&out[20..]), 0, "{out:x?}");
        Some(out)
    }

    /// The segments that the filter sends itself.
    pub(crate) fn says(&self) -> Vec<Segment> {
        let all = core::mem::take(&mut *self.stacks.of(&self.vnet).answers.lock());
        let tcp = |a| match a {
            Answer::Tcp(s) => s,
            Answer::Error { .. } => panic!(),
        };
        all.into_iter().map(tcp).collect()
    }

    fn half_open(&self) -> u64 {
        self.stacks.of(&self.vnet).when().half
    }
}

/// The filter with one rule, about connections to `WEB`.
pub(crate) fn with(kind: u8, more: impl Fn(&mut Settings)) -> Process {
    let p = Process::new();
    let pf = p.stacks.of(&p.vnet);
    pf.start(&p.vnet).unwrap();
    pf.stop(&p.vnet).unwrap();
    let mut s = Settings {
        proto: 6,
        dst: port(op::EQ, 80, 0),
        keep_state: kind,
        ..quick(pass())
    };
    more(&mut s);
    p.load(&[("", &[(crate::filter_tests::block(), ""), (s, "")])]);
    p
}

fn is(s: &Segment, (from, to): (End, End), says: (u32, u32, u8)) {
    let four = |a: [u8; 16]| <[u8; 4]>::try_from(&a[..4]).unwrap();
    assert_eq!((four(s.src), s.ports[0]), from);
    assert_eq!((four(s.dst), s.ports[1]), to);
    assert_eq!((s.seq, s.ack, s.flags), says);
}

#[test]
fn numbers_are_moved_and_back() {
    let p = with(keep::MODULATE, |_| ());
    let out = p
        .goes(&tcp((ME, WEB), (100, 0, SYN), &[], 0), Dir::Out)
        .unwrap();
    let by = number(&out, 24).wrapping_sub(100);
    assert_ne!(by, 0);
    assert_eq!(p.half_open(), 1);
    // Sent again it is the same.
    let again = p.goes(&tcp((ME, WEB), (100, 0, SYN), &[], 0), Dir::Out);
    assert_eq!(again.unwrap(), out);
    let theirs = 100u32.wrapping_add(by).wrapping_add(1);
    let syn = tcp((WEB, ME), (500, theirs, SYN | ACK), &[], 0);
    let back = p.goes(&syn, Dir::In).unwrap();
    assert_eq!(number(&back, 28), 101);
    let other = number(&back, 24).wrapping_sub(500);
    assert_ne!(other, 0);
    let to_me = 501u32.wrapping_add(other);
    let ack = p
        .goes(&tcp((ME, WEB), (101, to_me, ACK), &[], 33), Dir::Out)
        .unwrap();
    assert_eq!((number(&ack, 24), number(&ack, 28)), (theirs, 501));
    assert_eq!(p.half_open(), 0);
    // What it acknowledges out of order is moved as well.
    let sack = |a: u32| {
        [
            &[1, 1, 5, 10][..],
            &a.to_be_bytes(),
            &a.wrapping_add(9).to_be_bytes(),
        ]
        .concat()
    };
    let b = tcp((WEB, ME), (501, theirs, ACK), &sack(theirs + 10), 0);
    let b = p.goes(&b, Dir::In).unwrap();
    assert_eq!((number(&b, 28), number(&b, 24)), (101, to_me));
    assert_eq!((number(&b, 44), number(&b, 48)), (111, 120));
    // An error about a segment names it as its sender knows it.
    let sent = tcp((ME, WEB), (theirs, 501, ACK), &[], 33);
    let quoted = [&[3, 3, 0, 0, 0, 0, 0, 0][..], &sent].concat();
    let e = ip4([9; 4], A, 1, &[], &quoted);
    let at = At {
        point: Point::Ip,
        dir: Dir::In,
        ifindex: p.lo0(),
    };
    let pf = p.stacks.of(&p.vnet);
    let Verdict::Pass(m) = pf.check(&p.vnet, &net::view::enter(), at, packet(&e)) else {
        panic!();
    };
    let mut seq = [0; 4];
    m.data.copy_out(20 + 8 + 20 + 4, &mut seq);
    assert_eq!(u32::from_be_bytes(seq), 101);
    // A SYN into it is told where it is, in the numbers its sender sees.
    assert!(
        p.goes(&tcp((ME, WEB), (9, 0, SYN), &[], 0), Dir::Out)
            .is_none()
    );
    is(&p.says()[0], (WEB, ME), (to_me, 134, ACK));
}

/// Opens a connection past a filter that does so itself, from the segment that
/// is its answer to the client on; what is added to each end's numbers.
fn opened(p: &Process, cookie: u32) -> [u32; 2] {
    let ack = (101, cookie.wrapping_add(1), ACK);
    assert!(p.goes(&tcp((ME, WEB), ack, &[], 0), Dir::In).is_none());
    let s = p.says();
    assert_eq!(s.len(), 1);
    is(&s[0], (ME, WEB), (s[0].seq, 0, SYN));
    assert!(!s[0].unfiltered && s[0].size > 0);
    let mine = s[0].seq;
    // Not what was asked.
    let wrong = tcp((WEB, ME), (700, mine, SYN | ACK), &[], 0);
    assert!(p.goes(&wrong, Dir::Out).is_none() && p.says().is_empty());
    let yes = (700, mine.wrapping_add(1), SYN | ACK);
    assert!(p.goes(&tcp((WEB, ME), yes, &[], 0), Dir::Out).is_none());
    let s = p.says();
    assert_eq!(s.len(), 2);
    is(&s[0], (ME, WEB), (mine.wrapping_add(1), 701, ACK));
    is(&s[1], (WEB, ME), (cookie.wrapping_add(1), 101, ACK));
    assert_eq!((s[0].window, s[1].window), (8000, 8000));
    [mine.wrapping_sub(100), cookie.wrapping_sub(700)]
}

/// Both ends of it talk.
fn talk(p: &Process, [mine, theirs]: [u32; 2]) {
    let b = tcp((ME, WEB), (101, 701u32.wrapping_add(theirs), ACK), &[], 50);
    let b = p.goes(&b, Dir::In).unwrap();
    assert_eq!(
        (number(&b, 24), number(&b, 28)),
        (101u32.wrapping_add(mine), 701)
    );
    let b = tcp((WEB, ME), (701, 151u32.wrapping_add(mine), ACK), &[], 70);
    let b = p.goes(&b, Dir::Out).unwrap();
    assert_eq!(
        (number(&b, 24), number(&b, 28)),
        (701u32.wrapping_add(theirs), 151)
    );
    assert_eq!(p.half_open(), 0);
}

#[test]
fn the_filter_opens_a_connection_with_each_end() {
    let p = with(keep::SYNPROXY, |_| ());
    let syn = tcp((ME, WEB), (100, 0, SYN), &[2, 4, 1, 0xf4], 0);
    assert!(p.goes(&syn, Dir::In).is_none());
    let s = p.says();
    assert_eq!(s.len(), 1);
    let seq = s[0].seq;
    is(&s[0], (WEB, ME), (seq, 101, SYN | ACK));
    // Nothing may be sent yet, and what was asked for stands.
    assert_eq!((s[0].window, s[0].size, s[0].unfiltered), (0, 500, true));
    // Once more; then what does not answer it, and the other end too soon.
    assert!(p.goes(&syn, Dir::In).is_none());
    is(&p.says()[0], (WEB, ME), (seq, 101, SYN | ACK));
    for (from, to, says, dir) in [
        (ME, WEB, (101, seq, ACK), Dir::In),
        (ME, WEB, (101, seq.wrapping_add(1), ACK | FIN), Dir::In),
        (ME, WEB, (7, 0, SYN), Dir::In),
        (WEB, ME, (1, 1, SYN | ACK), Dir::Out),
    ] {
        assert!(p.goes(&tcp((from, to), says, &[], 0), dir).is_none());
        assert!(p.says().is_empty());
    }
    assert_eq!((p.reason(Reason::SynProxy), p.half_open()), (6, 1));
    let by = opened(&p, seq);
    talk(&p, by);
    // On the way out it is no more than a state.
    let p = with(keep::SYNPROXY, |_| ());
    assert!(p.goes(&syn, Dir::Out).is_some() && p.says().is_empty());
}

#[test]
fn a_flood_leaves_no_states() {
    let p = with(1, |_| ());
    let pf = p.stacks.of(&p.vnet);
    *pf.cookies_when.lock() = (Syncookies::Adaptive, [2, 1]);
    let syn = |n: u16| {
        tcp(
            ((A, 2000 + n), WEB),
            (100, 0, SYN),
            &[2, 4, 5, 0xb4, 3, 3, 7, 0],
            0,
        )
    };
    for n in 0..3 {
        assert!(p.goes(&syn(n), Dir::In).is_some());
    }
    // More than two are half open.
    let one = tcp((ME, WEB), (100, 0, SYN), &[2, 4, 5, 0xb4], 0);
    for b in (3..50).map(syn).chain([one]) {
        assert!(p.goes(&b, Dir::In).is_none());
    }
    let s = p.says();
    assert_eq!((s.len(), p.half_open()), (48, 3));
    let s = s.last().unwrap();
    is(s, (WEB, ME), (s.seq, 101, SYN | ACK));
    // A guess is judged by the rules, which want a SYN here.
    let guess = tcp((ME, WEB), (101, s.seq, ACK), &[], 0);
    let strict = Settings {
        tcp_flags: SYN,
        tcp_flag_set: SYN | ACK,
        proto: 6,
        keep_state: 1,
        ..quick(pass())
    };
    p.load(&[("", &[(crate::filter_tests::block(), ""), (strict, "")])]);
    assert!(p.goes(&guess, Dir::In).is_none() && p.says().is_empty());
    // The right answer makes the state, and the filter asks the other end.
    let by = opened(&p, s.seq);
    let b = tcp((ME, WEB), (101, 701u32.wrapping_add(by[1]), ACK), &[], 50);
    let b = p.goes(&b, Dir::In).unwrap();
    assert_eq!(number(&b, 28), 701);
    let counts: Vec<u64> = pf.limit_counters.values().map(|c| c.1).collect();
    assert_eq!(counts[7..], [1, 48, 1]);
}

#[test]
fn a_reset_ends_a_moved_connection() {
    let p = with(keep::SYNPROXY, |_| ());
    let syn = tcp((ME, WEB), (100, 0, SYN), &[], 0);
    assert!(p.goes(&syn, Dir::In).is_none());
    let [mine, _] = opened(&p, p.says()[0].seq);
    let mine = 101u32.wrapping_add(mine);
    let far = tcp((WEB, ME), (90_000, mine, RST | ACK), &[], 0);
    assert!(p.goes(&far, Dir::Out).is_none());
    let right = tcp((WEB, ME), (700, mine, RST | ACK), &[], 0);
    assert!(p.goes(&right, Dir::Out).is_some());
}

#[test]
fn timestamps_are_hidden_by_a_rule_that_says_so() {
    let stamp = |a: u32, b: u32| [&[1, 1, 8, 10][..], &a.to_be_bytes(), &b.to_be_bytes()].concat();
    let p = with(1, |s| s.scrub_flags = SCRUB_TCP);
    let b = tcp((ME, WEB), (100, 0, SYN), &stamp(5000, 0), 0);
    let b = p.goes(&b, Dir::Out).unwrap();
    let hidden = number(&b, 44);
    assert_ne!(hidden, 5000);
    let b = tcp((WEB, ME), (500, 101, SYN | ACK), &stamp(80, hidden), 0);
    let b = p.goes(&b, Dir::In).unwrap();
    assert_eq!(number(&b, 48), 5000);
    let theirs = number(&b, 44);
    let mut b = tcp((ME, WEB), (101, 501, ACK), &stamp(5001, theirs), 10);
    b[8] = 3;
    let out = p.goes(&b, Dir::Out).unwrap();
    // The hop limit is that of the others.
    assert_eq!((number(&out, 48), out[8]), (80, 64));
    // An echo of nothing that was sent.
    let b = tcp((ME, WEB), (111, 501, ACK), &stamp(5001, theirs + 1), 10);
    assert!(p.goes(&b, Dir::Out).is_none());
    assert_eq!(p.reason(Reason::BadTimestamp), 1);
    // `sloppy` looks at none.
    let p = with(1, |s| {
        s.scrub_flags = SCRUB_TCP;
        s.flags |= flag::SLOPPY;
    });
    let b = tcp((ME, WEB), (100, 0, SYN), &stamp(5000, 0), 0);
    assert_eq!(p.goes(&b, Dir::Out).unwrap(), b);
}
