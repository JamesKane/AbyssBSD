// SPDX-License-Identifier: BSD-2-Clause
//! Connections that rules let begin: what of them passes, and what does not.

use alloc::sync::Arc;
use alloc::vec::Vec;

use net::pfil::{Answer, At, Dir, Point, Verdict};

use crate::filter::Given;
use crate::filter_tests::{A, B, block, ip4, ip6, packet, pass, port, quick, udp};
use crate::packet::Reason;
use crate::rule::{Settings, flag, op};
use crate::states::{Key, Live, State, States};
use crate::tests::Process;
use crate::track::{ACK, FIN, RST, SYN};
use crate::{TIMEOUTS, Timeout};

fn keep(s: Settings) -> Settings {
    Settings { keep_state: 1, ..s }
}

/// `block in all`, `pass out keep state`, and the filter started.
fn guarded(more: &[Settings]) -> Process {
    let p = Process::new();
    let pf = p.stacks.of(&p.vnet);
    pf.start(&p.vnet).unwrap();
    pf.stop(&p.vnet).unwrap();
    let out = Settings {
        direction: 2,
        ..keep(pass())
    };
    let mut rules = alloc::vec![(block(), ""), (out, "")];
    rules.extend(more.iter().map(|s| (s.clone(), "")));
    p.load(&[("", &rules)]);
    p
}

impl Process {
    fn states<R>(&self, f: impl FnOnce(&States) -> R) -> R {
        f(self.stacks.of(&self.vnet).states.get().unwrap())
    }

    fn all(&self) -> Vec<Live> {
        let mut v = Vec::new();
        self.states(|s| s.each(|_: &State, l| v.push(*l)));
        v
    }
}

/// A segment from `from` to `to` with `len` bytes.
fn tcp(
    from: ([u8; 4], u16),
    to: ([u8; 4], u16),
    seq: u32,
    ack: u32,
    flags: u8,
    len: usize,
) -> Vec<u8> {
    let mut b = alloc::vec![0u8; 20 + len];
    b[..2].copy_from_slice(&from.1.to_be_bytes());
    b[2..4].copy_from_slice(&to.1.to_be_bytes());
    b[4..8].copy_from_slice(&seq.to_be_bytes());
    b[8..12].copy_from_slice(&ack.to_be_bytes());
    b[12] = 0x50;
    b[13] = flags;
    b[14..16].copy_from_slice(&8000u16.to_be_bytes());
    ip4(from.0, to.0, 6, &[], &b)
}

const ME: ([u8; 4], u16) = (A, 1024);
const WEB: ([u8; 4], u16) = (B, 80);

/// Opens a connection from here to `WEB`; the next numbers are 101 and 501.
fn open(p: &Process) {
    assert!(p.passes(&tcp(ME, WEB, 100, 0, SYN, 0), Dir::Out));
    assert!(p.passes(&tcp(WEB, ME, 500, 101, SYN | ACK, 0), Dir::In));
    assert!(p.passes(&tcp(ME, WEB, 101, 501, ACK, 0), Dir::Out));
}

#[test]
fn answers_come_in_and_nothing_else_does() {
    let p = guarded(&[]);
    // Not before it is asked for.
    assert!(!p.passes(&tcp(WEB, ME, 500, 101, SYN | ACK, 0), Dir::In));
    open(&p);
    assert_eq!(p.states(States::len), 1);
    assert!(p.passes(&tcp(WEB, ME, 501, 101, ACK, 1000), Dir::In));
    // Another port or another host is none of it.
    assert!(!p.passes(&tcp((B, 81), ME, 501, 101, ACK, 0), Dir::In));
    assert!(!p.passes(&tcp((B, 80), (A, 1025), 501, 101, ACK, 0), Dir::In));
    assert!(!p.passes(&tcp(([9, 9, 9, 9], 80), ME, 501, 101, ACK, 0), Dir::In));
    // Someone who knows the ports, but not the numbers: no data, no reset.
    let bad = p.reason(Reason::BadState);
    assert!(!p.passes(&tcp(WEB, ME, 900_000, 101, ACK, 10), Dir::In));
    assert!(!p.passes(&tcp(WEB, ME, 5000, 0, RST, 0), Dir::In));
    assert_eq!(p.reason(Reason::BadState), bad + 2);
    let l = p.all()[0];
    assert_eq!((l.packets, l.timeout), ([2, 2], Timeout::TcpEstablished));
    // UDP.
    let q = |from, to, a, b| ip4(a, b, 17, &[], &udp(from, to));
    assert!(p.passes(&q(5000, 53, A, B), Dir::Out));
    assert!(p.passes(&q(53, 5000, B, A), Dir::In));
    assert!(!p.passes(&q(53, 5001, B, A), Dir::In));
    // A ping, by its identifier.
    let i = |ty: u8, id: u8, a, b| ip4(a, b, 1, &[], &[ty, 0, 0, 0, 0, id, 0, 0]);
    assert!(p.passes(&i(8, 7, A, B), Dir::Out));
    assert!(p.passes(&i(0, 7, B, A), Dir::In));
    assert!(!p.passes(&i(0, 8, B, A), Dir::In));
    // Something without ports.
    assert!(p.passes(&ip4(A, B, 47, &[], &[0; 8]), Dir::Out));
    assert!(p.passes(&ip4(B, A, 47, &[], &[0; 8]), Dir::In));
}

#[test]
fn a_connection_ends_and_another_begins() {
    let p = guarded(&[]);
    open(&p);
    // A second SYN in an open connection.
    assert!(!p.passes(&tcp(ME, WEB, 70_000, 0, SYN, 0), Dir::Out));
    assert!(p.passes(&tcp(ME, WEB, 101, 501, FIN | ACK, 0), Dir::Out));
    assert!(p.passes(&tcp(WEB, ME, 501, 102, FIN | ACK, 0), Dir::In));
    assert!(p.passes(&tcp(ME, WEB, 102, 502, ACK, 0), Dir::Out));
    assert_eq!(p.all()[0].timeout, Timeout::TcpClosed);
    // The same ports again: a new state in the old one's place.
    assert!(p.passes(&tcp(ME, WEB, 900_000, 0, SYN, 0), Dir::Out));
    let l = p.all();
    assert_eq!((l.len(), l[0].timeout), (1, Timeout::TcpFirstPacket));
}

#[test]
fn an_error_passes_if_it_is_about_a_connection() {
    let p = guarded(&[]);
    open(&p);
    assert!(p.passes(&ip4(A, B, 17, &[], &udp(5000, 53)), Dir::Out));
    // From a router on the way, about a packet of ours.
    let router = [172, 16, 0, 1];
    let about = |inner: &[u8]| {
        let mut b = alloc::vec![3u8, 4, 0, 0, 0, 0, 5, 0];
        b.extend_from_slice(&inner[..28]);
        ip4(router, A, 1, &[], &b)
    };
    assert!(p.passes(&about(&tcp(ME, WEB, 101, 501, ACK, 0)), Dir::In));
    assert!(p.passes(&about(&ip4(A, B, 17, &[], &udp(5000, 53))), Dir::In));
    // About a connection there is not, or a place in it nobody was at.
    assert!(!p.passes(&about(&tcp((A, 1025), WEB, 101, 501, ACK, 0)), Dir::In));
    assert!(!p.passes(&about(&tcp(ME, WEB, 900_000, 501, ACK, 0)), Dir::In));
    // About a packet of someone else's, sent to us.
    assert!(!p.passes(&about(&ip4(B, A, 17, &[], &udp(53, 5000))), Dir::In));
    // Too short to say, or itself about nothing.
    let mut cut = about(&tcp(ME, WEB, 101, 501, ACK, 0));
    cut.truncate(50);
    cut[3] = 50;
    assert!(!p.passes(&cut, Dir::In));
    // An error makes no state of its own.
    let before = p.states(States::len);
    assert!(p.passes(&ip4(A, B, 1, &[], &[3, 1, 0, 0, 0, 0, 0, 0]), Dir::Out));
    assert_eq!(p.states(States::len), before);
}

#[test]
fn neighbors_find_each_other() {
    let p = guarded(&[]);
    let (me, you) = (0x0b, 0x0c);
    let host = |last: u8| {
        let mut a = [0u8; 16];
        (a[0], a[1], a[15]) = (0xfe, 0x80, last);
        a
    };
    let nd = |ty: u8, target: u8, src: [u8; 16], dst: [u8; 16]| {
        let mut b = alloc::vec![0u8; 24];
        b[0] = ty;
        b[8..24].copy_from_slice(&host(target));
        let mut p = ip6(58, 255, &b);
        p[8..24].copy_from_slice(&src);
        p[24..40].copy_from_slice(&dst);
        p
    };
    // The question goes to a group; the answer comes from the neighbor.
    let mut group = [0u8; 16];
    (
        group[0], group[1], group[11], group[12], group[13], group[15],
    ) = (0xff, 2, 1, 0xff, 0, you);
    assert!(!p.passes(&nd(136, you, host(you), host(me)), Dir::In));
    assert!(p.passes(&nd(135, you, host(me), group), Dir::Out));
    assert!(p.passes(&nd(136, you, host(you), host(me)), Dir::In));
    assert!(!p.passes(&nd(136, 0x0d, host(0x0d), host(me)), Dir::In));
}

#[test]
fn limits_hold() {
    let only = |n| Settings {
        max_states: n,
        proto: 17,
        direction: 2,
        ..quick(keep(pass()))
    };
    let p = guarded(&[only(2)]);
    let q = |from| ip4(A, B, 17, &[], &udp(from, 53));
    assert!(p.passes(&q(1), Dir::Out) && p.passes(&q(2), Dir::Out));
    assert!(!p.passes(&q(3), Dir::Out));
    assert_eq!(p.reason(Reason::StateLimit), 1);
    assert!(p.passes(&q(1), Dir::Out), "one that has its state goes on");
    // `set limit states`.
    let p = guarded(&[]);
    p.ioctl(0xc008_4428, &mut [0, 0, 0, 0, 1, 0, 0, 0]).unwrap();
    assert!(p.passes(&q(1), Dir::Out));
    assert!(!p.passes(&q(2), Dir::Out));
    assert_eq!((p.reason(Reason::Memory), p.states(States::len)), (1, 1));
}

#[test]
fn states_expire_and_sooner_when_there_are_many() {
    let p = guarded(&[]);
    let q = |from| ip4(A, B, 17, &[], &udp(from, 53));
    for i in 1..=10 {
        assert!(p.passes(&q(i), Dir::Out));
    }
    let now = net::uptime();
    let mut t = [1000u32; TIMEOUTS];
    t[Timeout::UdpFirstPacket as usize] = 60;
    t[Timeout::Interval as usize] = 1;
    (
        t[Timeout::AdaptiveStart as usize],
        t[Timeout::AdaptiveEnd as usize],
    ) = (0, 0);
    let round = |now, t| (0..11).for_each(|_| p.states(|s| s.purge(now, t)));
    round(now + 59, t);
    assert_eq!(p.states(States::len), 10);
    // Half way from the start to the end, they last half as long.
    (
        t[Timeout::AdaptiveStart as usize],
        t[Timeout::AdaptiveEnd as usize],
    ) = (5, 15);
    round(now + 29, t);
    assert_eq!(p.states(States::len), 10);
    round(now + 31, t);
    // As they go there is more room, and the rest stay.
    let left = p.states(States::len);
    assert!(left < 10, "{left}");
    (
        t[Timeout::AdaptiveStart as usize],
        t[Timeout::AdaptiveEnd as usize],
    ) = (0, 0);
    round(now + 60, t);
    assert_eq!(p.states(States::len), 0);
    // And the answer does not pass any more.
    assert!(!p.passes(&ip4(B, A, 17, &[], &udp(53, 1)), Dir::In));
}

#[test]
fn a_state_outlives_its_rule_and_can_be_ended() {
    let p = guarded(&[]);
    open(&p);
    let answer = tcp(WEB, ME, 501, 101, ACK, 1);
    p.load(&[("", &[(block(), "")])]);
    assert!(p.passes(&answer, Dir::In));
    // Those of one connection only, and on both sides of a router.
    assert_eq!(
        p.states(|s| s.kill((false, false), |s, _| s.wire.port.contains(&81))),
        0
    );
    assert_eq!(
        p.states(|s| s.kill((false, false), |s, _| s.wire.port.contains(&80))),
        1
    );
    assert!(!p.passes(&answer, Dir::In));
    p.load(&[("", &[(keep(pass()), "")])]);
    let through = ip4(A, B, 17, &[], &udp(7, 8));
    assert!(p.passes(&through, Dir::In) && p.passes(&through, Dir::Forward));
    assert_eq!(p.states(States::len), 2);
    assert_eq!(p.states(|s| s.kill((true, false), |s, _| !s.out)), 2);
}

#[test]
fn sloppy_and_first_flags() {
    // `flags S/SA`, which `pfctl` gives by itself: only a SYN begins one.
    let web = Settings {
        proto: 6,
        dst: port(op::EQ, 80, 0),
        tcp_flags: SYN,
        tcp_flag_set: SYN | ACK,
        ..keep(pass())
    };
    let p = guarded(&[]);
    p.load(&[("", &[(block(), ""), (web.clone(), "")])]);
    assert!(!p.passes(&tcp(ME, WEB, 100, 5, ACK, 0), Dir::In));
    assert!(p.passes(&tcp(ME, WEB, 100, 0, SYN, 0), Dir::In));
    let sloppy = Settings {
        flags: flag::SLOPPY,
        ..web
    };
    let p = guarded(&[]);
    p.load(&[("", &[(block(), ""), (sloppy, "")])]);
    assert!(p.passes(&tcp(ME, WEB, 100, 0, SYN, 0), Dir::In));
    assert!(p.passes(&tcp(ME, WEB, 9_000_000, 5, ACK, 10), Dir::In));
}

#[test]
fn nobody_can_aim_at_a_row() {
    // Families of keys that a weaker hash put in one row, whatever its seed:
    // addresses and ports that undo each other, and an address that is the
    // hash's own constant.
    let s = States::new(|| 0x1234_5678);
    let mut four = Vec::new();
    let mut six = Vec::new();
    for i in 0..6400u16 {
        let [c, d] = i.to_le_bytes();
        let mut to = [0u8; 16];
        to[..4].copy_from_slice(&[198, 51, c, d]);
        four.push(s.row_of(&Key::new(true, (2, 6), (&[1; 16], i ^ 0x5555), (&to, 80))));
        let mut a = [0u8; 16];
        (a[0], a[4], a[5]) = (0x20, c, d);
        a[8..].copy_from_slice(&0xa076_1d64_78bd_642f_u64.to_le_bytes());
        six.push(s.row_of(&Key::new(false, (28, 6), (&a, i), (&[7; 16], 80))));
    }
    for rows in [four, six] {
        let mut n = [0; 64];
        rows.iter().for_each(|r| n[*r] += 1);
        // A hundred each, more or less.
        assert!(n.iter().all(|n| (50..170).contains(n)), "{n:?}");
    }
}

#[test]
fn many_at_once_agree() {
    // Four threads open, use and end the same connections while a fifth
    // forgets them: the counts come out even.
    let p = Arc::new(guarded(&[]));
    let work = |p: Arc<Process>, t: u16| {
        move || {
            for i in 0..2000u16 {
                let n = 1 + (i * 7 + t) % 50;
                // Two that begin one at once: the later packet is dropped.
                let _ = p.passes(&ip4(A, B, 17, &[], &udp(n, 53)), Dir::Out);
                if i % 16 == 0 {
                    p.states(|s| s.kill((false, false), |s, _| s.wire.port.contains(&n)));
                }
            }
        }
    };
    let all: Vec<_> = (0..4)
        .map(|t| std::thread::spawn(work(Arc::clone(&p), t)))
        .collect();
    for t in all {
        t.join().unwrap();
    }
    p.states(|s| {
        assert_eq!(s.len(), p.all().len());
        s.kill((false, false), |_, _| true);
        assert_eq!(s.len(), 0);
    });
}

impl Process {
    /// What the filter has to send, taken.
    fn answers(&self) -> Vec<Answer> {
        core::mem::take(&mut *self.stacks.of(&self.vnet).answers.lock())
    }
}

/// A segment to send: from, to, its numbers and flags, and whether it is
/// filtered.
fn sent(a: &Answer) -> ([u8; 4], u16, [u8; 4], u16, u32, u32, u8, bool) {
    let Answer::Tcp(s) = a else {
        panic!("{a:?}");
    };
    let four = |a: &[u8; 16]| [a[0], a[1], a[2], a[3]];
    let ([from, to], [src, dst]) = (s.ports, [four(&s.src), four(&s.dst)]);
    (src, from, dst, to, s.seq, s.ack, s.flags, !s.unfiltered)
}

#[test]
fn a_refused_packet_is_answered() {
    let back = Settings {
        flags: flag::RETURN,
        return_icmp: 3 << 8 | 3,
        return_icmp6: 1 << 8 | 4,
        ..block()
    };
    let p = Process::new();
    p.load(&[("", &[(back.clone(), "")])]);
    // A SYN counts for one: its reset says so.
    assert!(!p.passes(&tcp(ME, WEB, 100, 0, SYN, 0), Dir::In));
    assert_eq!(
        sent(&p.answers()[0]),
        (B, 80, A, 1024, 0, 101, RST | ACK, false)
    );
    // Data and a FIN.
    assert!(!p.passes(&tcp(ME, WEB, 100, 7, FIN | ACK, 10), Dir::In));
    assert_eq!(
        sent(&p.answers()[0]),
        (B, 80, A, 1024, 7, 111, RST | ACK, false)
    );
    // UDP: port unreachable, of each family; ICMP, none.
    assert!(!p.passes(&ip4(A, B, 17, &[], &udp(1, 2)), Dir::In));
    assert!(!p.passes(&ip6(17, 64, &udp(1, 2)), Dir::In));
    let a = p.answers();
    assert!(
        matches!(
            &a[0],
            Answer::Error {
                ty: 3,
                code: 3,
                v6: false,
                ..
            }
        ),
        "{a:?}"
    );
    assert!(
        matches!(
            &a[1],
            Answer::Error {
                ty: 1,
                code: 4,
                v6: true,
                ..
            }
        ),
        "{a:?}"
    );
    assert!(!p.passes(&ip4(A, B, 1, &[], &[8, 0, 0, 0, 0, 0, 0, 0]), Dir::In));
    // Nor a piece of a packet; nor what is dropped, plainly.
    let mut piece = ip4(A, B, 17, &[], &[0; 16]);
    piece[6] = 0x20;
    assert!(!p.passes(&piece, Dir::In));
    p.load(&[("", &[(block(), "")])]);
    assert!(!p.passes(&tcp(ME, WEB, 100, 0, SYN, 0), Dir::In));
    assert_eq!(p.answers().len(), 0);
    // A flood is not answered without end.
    p.load(&[("", &[(back, "")])]);
    for i in 0..3000 {
        assert!(!p.passes(&tcp(ME, WEB, i, 0, SYN, 0), Dir::In));
    }
    assert_eq!(p.answers().len(), 1024);
}

#[test]
fn ends_that_disagree_are_told() {
    let p = guarded(&[]);
    open(&p);
    // (No data has moved this end past its SYN.) The other end was restarted, and does not know of the connection: it is
    // shown where that is, and will end it. This is filtered like any other.
    assert!(!p.passes(&tcp(ME, WEB, 70_000, 0, SYN, 0), Dir::Out));
    assert_eq!(sent(&p.answers()[0]), (B, 80, A, 1024, 501, 100, ACK, true));
    // An answer to another SYN than ours, as the two meet.
    let p = guarded(&[]);
    assert!(p.passes(&tcp(ME, WEB, 100, 0, SYN, 0), Dir::Out));
    assert!(p.passes(&tcp(WEB, ME, 500, 0, SYN, 0), Dir::In));
    assert!(!p.passes(&tcp(WEB, ME, 500, 900_000, SYN | ACK, 0), Dir::In));
    assert_eq!(
        sent(&p.answers()[0]),
        (A, 1024, B, 80, 900_000, 0, RST, false)
    );
}

/// What the filter of `p` makes of `b`: by [`crate::Pf::in_short`] if it may,
/// or never by that.
fn made(p: &Process, b: &[u8], dir: Dir, short: bool) -> Option<(Vec<u8>, u16, u16)> {
    let at = At {
        point: Point::Ip,
        dir,
        ifindex: p.lo0(),
    };
    let (pf, section) = (p.stacks.of(&p.vnet), net::view::enter());
    let given = Given::default();
    let v = if short {
        pf.test_in((&p.vnet, &section), at, packet(b), given)
    } else {
        let v = p.vnet.net.view(&section);
        pf.test_with((&p.vnet, v, &section), at, packet(b), (given, None))
    };
    let Verdict::Pass(m) = v else {
        return None;
    };
    let mut out = alloc::vec![0; m.len()];
    m.data.copy_out(0, &mut out);
    Some((out, m.hdr.fib, m.hdr.tag))
}

#[test]
fn the_short_way_comes_to_the_same() {
    let with = |f: &dyn Fn(&mut Settings)| {
        let mut s = Settings {
            direction: 2,
            ..keep(pass())
        };
        f(&mut s);
        s
    };
    let rules = [
        with(&|_| {}),
        with(&|s| s.min_ttl = 200),
        with(&|s| s.rtable = 0),
        with(&|s| s.log = 3),
        with(&|s| s.flags |= flag::SLOPPY),
        with(&|s| {
            s.rate.limit = 3;
            s.rate.seconds = 1000;
        }),
    ];
    for (i, r) in rules.iter().enumerate() {
        let [a, b] = [(); 2].map(|()| guarded(core::slice::from_ref(r)));
        let same = |bytes: &[u8], dir: Dir| {
            let [x, y] = [(&a, true), (&b, false)].map(|(p, short)| made(p, bytes, dir, short));
            assert_eq!(x, y, "rule {i}: {bytes:?}");
        };
        let there = ip4(A, B, 17, &[], &[&udp(5000, 53)[..], &[7; 9]].concat());
        let back = ip4(B, A, 17, &[], &udp(53, 5000));
        for _ in 0..3 {
            same(&there, Dir::Out);
            same(&back, Dir::In);
        }
        same(&ip4(A, B, 17, &[1, 1, 1, 0], &udp(5000, 53)), Dir::Out);
        for (whole, dir) in [(&there, Dir::Out), (&back, Dir::In)] {
            for at in 0..28 {
                for bit in 0..8 {
                    let mut m = whole.clone();
                    m[at] ^= 1 << bit;
                    same(&m, dir);
                }
            }
            for n in 20..whole.len() {
                same(&whole[..n], dir);
            }
        }
        let [x, y] = [&a, &b].map(|p| {
            let pf = p.stacks.of(&p.vnet);
            let mut live: Vec<_> = p
                .all()
                .iter()
                .map(|l| (l.packets, l.bytes, l.timeout, l.from.level, l.to.level))
                .collect();
            live.sort_by_key(|l| (l.0, l.1, l.3, l.4));
            let why: Vec<u64> = pf.reasons.values().map(|(_, n)| n).collect();
            (live, why, crate::ifaces::counts(&p.vnet, b"lo0"))
        });
        assert_eq!(x, y, "rule {i}");
        // And it is taken when nothing is asked, by the last of the rules.
        a.states(|s| {
            s.each(|s, _| {
                let nothing = s.rule.number != 2 || i == 0 || i == 4;
                assert_eq!(s.plain, nothing, "rule {i}");
            });
        });
    }
}
