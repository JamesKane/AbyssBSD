// SPDX-License-Identifier: BSD-2-Clause
//! `af-to`: packets that come in by one IP version and go on by the other.

use alloc::sync::Arc;
use alloc::vec::Vec;
use std::sync::Mutex;

use mbuf::csum;
use net::Family;
use net::ifnet::{Gateway, Route};
use net::pfil::{self, Answer, Answering, At, Dir, Filter, Onward, Point, Verdict};

use crate::across::{embed, extract, onto};
use crate::filter_tests::{block, net4, packet, pass};
use crate::packet::{Reason, proto};
use crate::pools::{self, Member, by};
use crate::rule::{End, INET, INET6, Pool, Settings, Use, flag};
use crate::tests::Process;
use crate::track::{ACK, SYN};

/// What a stack's filter did besides answering its caller, by the stack.
#[derive(Debug)]
pub(crate) enum Did {
    /// The bytes, the sums to be made, and the router.
    Carried(Vec<u8>, u32, Option<[u8; 16]>),
    Told(u8, u8, u32),
}
static DID: Mutex<Vec<(usize, Did)>> = Mutex::new(Vec::new());

fn bytes(m: &mbuf::Packet) -> Vec<u8> {
    let mut b = alloc::vec![0; m.len()];
    m.data.copy_out(0, &mut b);
    b
}

fn name(vnet: &Arc<net::Vnet>) -> usize {
    Arc::as_ptr(vnet).addr()
}

fn watch() {
    pfil::set_answering(Answering {
        cut: |_, m, _| alloc::vec![m],
        send: |v, a| {
            if let Answer::Error { ty, code, mtu, .. } = a {
                DID.lock()
                    .unwrap()
                    .push((name(v), Did::Told(ty, code, mtu)));
            }
        },
        whole: |_, _, _, _| true,
        may_tell: |_, _| true,
        owner: |_, _| None,
        carry: |v, o: Onward| {
            let did = Did::Carried(bytes(&o.m), o.m.hdr.csum_flags, o.router);
            DID.lock().unwrap().push((name(v), did));
        },
    });
}

const ME: [u8; 16] = [0x20, 1, 0xd, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2];
/// `64:ff9b::/96`, with the address of `WEB`.
const THERE: [u8; 16] = [0, 0x64, 0xff, 0x9b, 0, 0, 0, 0, 0, 0, 0, 0, 192, 0, 2, 2];
const WEB: [u8; 4] = [192, 0, 2, 2];
const OUT: [u8; 4] = [192, 0, 2, 1];

fn four(a: [u8; 4]) -> [u8; 16] {
    let mut out = [0; 16];
    out[..4].copy_from_slice(&a);
    out
}

fn net6(a: [u8; 16], bits: u32) -> End {
    let mut e = End::default();
    e.address.addr = a;
    let mask = u128::MAX.checked_shl(128 - bits).unwrap_or(0);
    e.address.mask = mask.to_be_bytes();
    e
}

/// `pass in inet6 from any to 64:ff9b::/96 af-to inet from OUT`.
fn six_to_four() -> (Settings, Vec<(Use, Member)>) {
    let s = Settings {
        keep_state: 1,
        direction: 1,
        family: INET6,
        new_family: INET,
        flags: flag::AF_TO,
        dst: net6(THERE, 96),
        nat: Pool {
            ports: [50001, 65535],
            ..Pool::default()
        },
        ..pass()
    };
    let m = Member {
        address: net4(OUT, 32).address,
        family: INET,
        ..Member::default()
    };
    (s, alloc::vec![(Use::Nat, m)])
}

pub(crate) fn started(rules: &[(Settings, Vec<(Use, Member)>)]) -> Process {
    watch();
    let p = Process::started(rules);
    let on = p.lo0();
    let mut n = p.vnet.net.lock();
    for (family, dst) in [
        (Family::Inet, net::addr::from_v4([0; 4])),
        (Family::Inet6, [0; 16]),
    ] {
        n.add_route(Route {
            family,
            dst,
            plen: 0,
            gateway: Gateway::Link(on),
            flags: abi::net::rtf::UP,
            ifindex: on,
            ifa: dst,
            mtu: 0,
            weight: 1,
            expire: 0,
            nhidx: 0,
            fib: 0,
        })
        .unwrap();
    }
    drop(n);
    p
}

impl Process {
    pub(crate) fn did(&self) -> Vec<Did> {
        let pf = self.stacks.of(&self.vnet);
        for a in core::mem::take(&mut *pf.answers.lock()) {
            pfil::answer(&self.vnet, a);
        }
        let mut all = DID.lock().unwrap();
        let (mine, others) = all.drain(..).partition(|(v, _)| *v == name(&self.vnet));
        *all = others;
        let mine: Vec<(usize, Did)> = mine;
        mine.into_iter().map(|(_, d)| d).collect()
    }

    /// What `b`, which comes in, goes on as.
    fn crosses(&self, b: &[u8]) -> Vec<u8> {
        let at = At {
            point: if b[0] >> 4 == 4 {
                Point::Ip
            } else {
                Point::Ip6
            },
            dir: Dir::In,
            ifindex: self.lo0(),
        };
        let pf = self.stacks.of(&self.vnet);
        let v = pf.check(&self.vnet, &net::view::enter(), at, packet(b));
        assert!(matches!(v, Verdict::Consumed), "{v:?}");
        let mut did = self.did();
        let Some(Did::Carried(out, later, _)) = did.pop() else {
            panic!("{did:?}");
        };
        assert!(did.is_empty());
        if later == 0 {
            assert!(is_right(&out), "{out:x?}");
        }
        out
    }
}

fn sum(parts: &[&[u8]]) -> u16 {
    let mut n = 0u32;
    for w in parts.iter().flat_map(|p| p.chunks(2)) {
        n += u32::from(w[0]) << 8 | u32::from(*w.get(1).unwrap_or(&0));
    }
    while n > 0xffff {
        n = (n & 0xffff) + (n >> 16);
    }
    !u16::try_from(n).unwrap()
}

/// Its protocol, where that begins, and the sum over what is before it.
fn parts(b: &[u8]) -> (u8, usize, Vec<u8>) {
    let len = |at: usize| u16::try_from(b.len() - at).unwrap().to_be_bytes();
    if b[0] >> 4 == 4 {
        let l = len(20);
        let before = if b[9] == 1 {
            Vec::new()
        } else {
            [&b[12..20], &[0, b[9]], &l].concat()
        };
        return (b[9], 20, before);
    }
    (b[6], 40, [&b[8..40], &[0, b[6]], &len(40)].concat())
}

fn is_right(b: &[u8]) -> bool {
    let (_, at, before) = parts(b);
    (at == 40 || sum(&[&b[..20]]) == 0) && sum(&[&before, &b[at..]]) == 0
}

/// A packet between two addresses of one length, its sums made.
fn ip(from: &[u8], to: &[u8], (proto, ttl): (u8, u8), body: &[u8]) -> Vec<u8> {
    let len = u16::try_from(body.len()).unwrap();
    let mut b = Vec::new();
    if from.len() == 4 {
        b.extend([0x45, 0x10]);
        b.extend((len + 20).to_be_bytes());
        b.extend([0, 9, 0x40, 0, ttl, proto, 0, 0]);
        b.extend(from);
        b.extend(to);
        let s = sum(&[&b]);
        b[10..12].copy_from_slice(&s.to_be_bytes());
    } else {
        b.extend([0x61, 0, 0, 0]);
        b.extend(len.to_be_bytes());
        b.extend([proto, ttl]);
        b.extend(from);
        b.extend(to);
    }
    b.extend(body);
    let at = match proto {
        6 => 16,
        17 => 6,
        _ => 2,
    };
    let (_, off, before) = parts(&b);
    let s = sum(&[&before, &b[off..]]);
    b[off + at..off + at + 2].copy_from_slice(&s.to_be_bytes());
    b
}

fn ports(a: u16, b: u16) -> Vec<u8> {
    [a.to_be_bytes(), b.to_be_bytes()].concat()
}

fn tcp(a: u16, b: u16, (seq, ack, flags): (u32, u32, u8)) -> Vec<u8> {
    let mut t = ports(a, b);
    t.extend(seq.to_be_bytes());
    t.extend(ack.to_be_bytes());
    t.extend([0x50, flags, 0x20, 0, 0, 0, 0, 0]);
    t
}

fn udp(a: u16, b: u16) -> Vec<u8> {
    [&ports(a, b)[..], &[0, 13, 0, 0, 1, 2, 3, 4, 5]].concat()
}

fn port(b: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([b[at], b[at + 1]])
}

#[test]
fn an_ipv4_address_is_in_an_ipv6_one() {
    // The examples of RFC 6052, section 2.4.
    let a = [192, 0, 2, 33];
    let prefix = |tail: &[u8]| {
        let mut p = [0; 16];
        p[..4].copy_from_slice(&[0x20, 1, 0xd, 0xb8]);
        p[4..4 + tail.len()].copy_from_slice(tail);
        p
    };
    for (bits, tail, end) in [
        (32, &[][..], [192, 0, 2, 33, 0, 0, 0, 0, 0, 0, 0, 0]),
        (40, &[1], [1, 192, 0, 2, 0, 33, 0, 0, 0, 0, 0, 0]),
        (48, &[1, 0x22], [1, 0x22, 192, 0, 0, 2, 33, 0, 0, 0, 0, 0]),
        (
            56,
            &[1, 0x22, 3],
            [1, 0x22, 3, 192, 0, 0, 2, 33, 0, 0, 0, 0],
        ),
        (
            64,
            &[1, 0x22, 3, 0x44],
            [1, 0x22, 3, 0x44, 0, 192, 0, 2, 33, 0, 0, 0],
        ),
        (
            96,
            &[1, 0x22, 3, 0x44],
            [1, 0x22, 3, 0x44, 0, 0, 0, 0, 192, 0, 2, 33],
        ),
    ] {
        let p = prefix(tail);
        let six = embed(&four(a), &p, bits).unwrap();
        assert_eq!(six[4..], end, "{bits}");
        assert_eq!(extract(&six, &p, bits), Some(four(a)));
    }
    // Longer ones keep their own bits, and others cannot be.
    let six = embed(&four(a), &THERE, 120).unwrap();
    assert_eq!(six[12..], [192, 0, 2, 33]);
    let of = |bits| extract(&six, &THERE, bits);
    assert_eq!(of(128).unwrap(), four(WEB));
    assert_eq!((of(33), embed(&four(a), &THERE, 0)), (None, None));
    assert_eq!(onto(&THERE, &four([10, 1, 9, 9]), 16), four([10, 1, 2, 2]));
    assert_eq!(onto(&THERE, &four([10, 1, 9, 9]), 32), four([10, 1, 9, 9]));
}

#[test]
fn a_connection_goes_across_and_its_answers_come_back() {
    let p = started(&[(block(), Vec::new()), six_to_four()]);
    let syn = ip(&ME, &THERE, (6, 64), &tcp(1024, 80, (1, 0, SYN)));
    let b = p.crosses(&syn);
    assert_eq!((b[8], b[9], b[1]), (63, 6, 0x10));
    assert_eq!((&b[12..16], &b[16..20]), (&OUT[..], &WEB[..]));
    // It keeps its port, but one from the same port of another host cannot.
    let mine = port(&b, 20);
    assert_eq!((mine, port(&b, 22)), (1024, 80));
    let mut other = ME;
    other[15] = 3;
    let syn = ip(&other, &THERE, (6, 64), &tcp(1024, 80, (1, 0, SYN)));
    let other = port(&p.crosses(&syn), 20);
    assert!(other >= 50001, "{other}");
    let back = ip(&WEB, &OUT, (6, 60), &tcp(80, mine, (7, 2, SYN | ACK)));
    let b = p.crosses(&back);
    assert_eq!((b[7], b[6], &b[..2]), (59, 6, &[0x61, 0][..]));
    assert_eq!((&b[8..24], &b[24..40]), (&THERE[..], &ME[..]));
    assert_eq!((port(&b, 40), port(&b, 42)), (80, 1024));
    let ack = ip(&ME, &THERE, (6, 64), &tcp(1024, 80, (2, 8, ACK)));
    assert_eq!(port(&p.crosses(&ack), 20), mine);
    // One connection, one state, which counts each way.
    let pf = p.stacks.of(&p.vnet);
    let states = pf.states.get().unwrap();
    let mut seen = Vec::new();
    states.each(|_, l| seen.push(l.packets));
    seen.sort_unstable();
    assert_eq!(seen, [[1, 0], [2, 1]]);
    // What nobody asked for does not.
    let other = ip(&WEB, &OUT, (6, 60), &tcp(81, mine, (7, 2, SYN | ACK)));
    assert!(!p.passes(&other, Dir::In));
}

#[test]
fn a_datagram_without_a_checksum_gets_one() {
    let p = started(&[(block(), Vec::new()), six_to_four()]);
    let b = p.crosses(&ip(&ME, &THERE, (17, 64), &udp(1024, 53)));
    let mut back = ip(&WEB, &OUT, (17, 60), &udp(53, port(&b, 20)));
    let b = p.crosses(&back);
    assert_eq!((b[6], port(&b, 42)), (17, 1024));
    back[26..28].fill(0);
    let at = At {
        point: Point::Ip,
        dir: Dir::In,
        ifindex: p.lo0(),
    };
    let pf = p.stacks.of(&p.vnet);
    let _ = pf.check(&p.vnet, &net::view::enter(), at, packet(&back));
    let Some(Did::Carried(mut b, later, _)) = p.did().pop() else {
        panic!();
    };
    // The way out sums up from there.
    assert_eq!(later, csum::IP6_UDP);
    let s = sum(&[&b[40..]]);
    b[46..48].copy_from_slice(&s.to_be_bytes());
    assert!(is_right(&b));
}

#[test]
fn pings_and_errors_go_across() {
    let p = started(&[(block(), Vec::new()), six_to_four()]);
    let ask = ip(&ME, &THERE, (58, 64), &[128, 0, 0, 0, 0, 7, 0, 1, 5]);
    let b = p.crosses(&ask);
    assert_eq!((b[9], b[20], port(&b, 24)), (1, 8, 7));
    let answer = ip(&WEB, &OUT, (1, 64), &[0, 0, 0, 0, 0, 7, 0, 1, 5]);
    let b = p.crosses(&answer);
    assert_eq!((b[6], b[40], port(&b, 44)), (58, 129, 7));
    // A router tells of a packet what it was after.
    let router = [203, 0, 113, 9];
    for sent in [
        ask,
        ip(&ME, &THERE, (17, 64), &udp(1024, 53)),
        ip(&ME, &THERE, (6, 64), &tcp(1024, 80, (1, 0, SYN))),
    ] {
        let there = p.crosses(&sent);
        let mut body = alloc::vec![3, 4, 0, 0, 0, 0, 0x05, 0];
        body.extend(&there);
        let b = p.crosses(&ip(&router, &OUT, (1, 64), &body));
        // Too big, by what the longer header takes more.
        assert_eq!((b[6], b[40], b[41]), (58, 2, 0));
        assert_eq!(b[44..48], [0, 0, 5, 20]);
        let mut from = THERE;
        from[12..].copy_from_slice(&router);
        assert_eq!((&b[8..24], &b[24..40]), (&from[..], &ME[..]));
        let held = &b[48..];
        assert_eq!((&held[4..7], &held[8..40]), (&sent[4..7], &sent[8..40]));
        // But for the sum of an ICMP message and of what has it past those.
        let n = if sent[6] == proto::ICMP6 { 2 } else { 8 };
        assert_eq!(held[40..40 + n], sent[40..40 + n]);
    }
    // At its last hop, it is told so in its own version.
    let last = ip(&ME, &THERE, (17, 1), &udp(1024, 53));
    assert!(!p.passes(&last, Dir::In));
    assert!(matches!(p.did()[..], [Did::Told(3, 0, 0)]));
}

#[test]
fn ipv4_goes_to_ipv6() {
    let mut s = Settings {
        dst: net4(WEB, 32),
        family: INET,
        new_family: INET6,
        ..six_to_four().0
    };
    let six = |a, bits| Member {
        address: net6(a, bits).address,
        family: INET6,
        ..Member::default()
    };
    // Without a place to go it is behind the source's prefix.
    let p = started(&[(s.clone(), alloc::vec![(Use::Nat, six(THERE, 96))])]);
    let from = [10, 0, 0, 5];
    let b = p.crosses(&ip(&from, &[192, 0, 2, 2], (17, 64), &udp(9, 53)));
    assert_eq!((b[6], b[7], port(&b, 42)), (17, 63, 53));
    assert_eq!((&b[8..24], &b[24..40]), (&THERE[..], &THERE[..]));
    let to = alloc::vec![(Use::Nat, six(ME, 128)), (Use::Rdr, six(ME, 128))];
    s.rdr.ports = [5353, 5353];
    let p = started(&[(s, to)]);
    let b = p.crosses(&ip(&from, &WEB, (17, 64), &udp(9, 53)));
    assert_eq!((&b[24..40], port(&b, 42)), (&ME[..], 5353));
    let b = p.crosses(&ip(&from, &WEB, (1, 64), &[8, 0, 0, 0, 0, 7, 0, 1]));
    assert_eq!((b[6], b[40], port(&b, 44)), (58, 128, 7));
    let b = p.crosses(&ip(&ME, &ME, (58, 64), &[129, 0, 0, 0, 0, 7, 0, 1]));
    assert_eq!((b[9], b[20], port(&b, 24)), (1, 0, 7));
    assert_eq!((&b[12..16], &b[16..20]), (&WEB[..], &from[..]));
    // Nothing in IPv6 is like a question for the time.
    let time = ip(&from, &WEB, (1, 64), &[13, 0, 0, 0, 0, 7, 0, 1]);
    assert!(!p.passes(&time, Dir::In));
    assert_eq!(p.reason(Reason::Translate), 1);
}

#[test]
fn a_rule_goes_from_one_version_to_the_other() {
    let ok = six_to_four().0;
    assert_eq!(ok.check(), Ok(()));
    for (family, new_family, flags) in [
        (INET6, INET6, flag::AF_TO),
        (0, INET, flag::AF_TO),
        (INET6, INET, 0),
        (INET, 0, flag::AF_TO),
    ] {
        let s = Settings {
            family,
            new_family,
            flags,
            ..ok.clone()
        };
        assert_eq!(s.check(), Err(abi::errno::Errno::EPFNOSUPPORT));
    }
}

#[test]
fn a_host_keeps_its_address_across() {
    // `af-to inet from 192.0.2.0/29 round-robin sticky-address`. FreeBSD looks
    // for the host as one of the new version, and so never finds it.
    let across = |sticky| {
        let (mut s, mut to) = six_to_four();
        s.nat.options = by::ROUND_ROBIN | sticky;
        to[0].1.address = net4([192, 0, 2, 0], 29).address;
        started(&[(s, to)])
    };
    let got = |p: &Process, host, port| {
        let mut from = ME;
        from[15] = host;
        let b = ip(&from, &THERE, (17, 64), &udp(port, 9));
        <[u8; 4]>::try_from(&p.crosses(&b)[12..16]).unwrap()
    };
    let p = across(pools::STICKY);
    let first = got(&p, 1, 4201);
    assert_eq!(got(&p, 1, 4202), first);
    assert_ne!(got(&p, 2, 4203), first);
    assert_eq!(p.stacks.of(&p.vnet).sources.len(), 2);
    let p = across(0);
    assert_ne!(got(&p, 1, 4201), got(&p, 1, 4202));
}
