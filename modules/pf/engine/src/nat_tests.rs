// SPDX-License-Identifier: BSD-2-Clause
//! Rules that translate, and what packets become by them.

use alloc::vec::Vec;

use abi::errno::Errno;
use net::pfil::{At, Dir, Filter, Point, Verdict};

use crate::filter_tests::{block, ip4, net4, packet, pass, port};
use crate::packet::Reason;
use crate::pools::{self, Member};
use crate::rule::{Pool, Settings, Use, action, op};
use crate::rulesets::{AnchorLimits, Which};
use crate::states::States;
use crate::tests::Process;
use crate::track::{ACK, SYN};

const IN: [u8; 4] = [10, 0, 0, 5];
const OTHER: [u8; 4] = [10, 0, 0, 6];
const OUT: [u8; 4] = [192, 0, 2, 1];
const WEB: [u8; 4] = [198, 51, 100, 80];

type End = ([u8; 4], u16);

/// A rule with what it translates to.
type Full = (Settings, Vec<(Use, Member)>);

fn member(a: [u8; 4], bits: u32) -> Member {
    Member {
        address: net4(a, bits).address,
        family: 2,
        ..Member::default()
    }
}

/// An old-style rule: `nat ... -> to`.
fn old(kind: u8, direction: u8, to: Member) -> Full {
    let s = Settings {
        action: kind,
        direction,
        nat: Pool::default(),
        rdr: Pool {
            ports: if kind == action::NAT {
                [50001, 65535]
            } else {
                [0; 2]
            },
            ..Pool::default()
        },
        ..block()
    };
    (s, alloc::vec![(Use::Rdr, to)])
}

fn keep(direction: u8) -> Full {
    let s = Settings {
        keep_state: 1,
        direction,
        ..pass()
    };
    (s, Vec::new())
}

impl Process {
    /// Loads the main rule set, rules of every kind.
    fn put(&self, rules: &[Full]) -> Result<(), Errno> {
        let parts = [1, 2, 3, 4].map(|k| (k, "", 0));
        let tickets = self.transaction(81, &parts).unwrap();
        let pf = self.stacks.of(&self.vnet);
        for (s, members) in rules {
            s.check()?;
            let set = match s.action {
                action::NAT | action::NO_NAT => 1,
                action::BINAT | action::NO_BINAT => 2,
                action::RDR | action::NO_RDR => 3,
                _ => 0,
            };
            let which = Which {
                anchor: b"",
                action: s.action,
                ticket: tickets[set],
            };
            let limits = AnchorLimits {
                rules: 512,
                ethernet: 512,
            };
            let mut r = pf.rulesets.lock();
            let pool = r.begin_pools();
            for (u, m) in members {
                r.add_member(pool, *u, m.clone())?;
            }
            r.add(which, pool, b"", s.clone(), (0, 0), limits)?;
        }
        let parts: Vec<_> = (1..).zip(&tickets).map(|(k, t)| (k, "", *t)).collect();
        self.transaction(82, &parts).map(|_| ())
    }

    pub(crate) fn started(rules: &[Full]) -> Self {
        let p = Self::new();
        let pf = p.stacks.of(&p.vnet);
        pf.start(&p.vnet).unwrap();
        pf.stop(&p.vnet).unwrap();
        p.put(rules).unwrap();
        p
    }

    /// What `b` is past the filter, on `lo0`.
    fn through(&self, b: &[u8], dir: Dir) -> Option<Vec<u8>> {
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
        assert!(is_right(&out), "{out:x?}");
        Some(out)
    }

    fn count(&self) -> usize {
        let pf = self.stacks.of(&self.vnet);
        pf.states.get().map_or(0, States::len)
    }
}

fn sum(parts: &[&[u8]]) -> u16 {
    let mut n = 0u32;
    for p in parts {
        for w in p.chunks(2) {
            n += u32::from(w[0]) << 8 | u32::from(*w.get(1).unwrap_or(&0));
        }
    }
    while n > 0xffff {
        n = (n & 0xffff) + (n >> 16);
    }
    !u16::try_from(n).unwrap()
}

fn pseudo(b: &[u8]) -> Vec<u8> {
    let len = u16::try_from(b.len() - 20).unwrap().to_be_bytes();
    [&b[12..20], &[0, b[9]], &len].concat()
}

/// Whether every checksum of `b` is what it should be.
fn is_right(b: &[u8]) -> bool {
    sum(&[&b[..20]]) == 0
        && match b[9] {
            1 => sum(&[&b[20..]]) == 0,
            _ => sum(&[&pseudo(b), &b[20..]]) == 0,
        }
}

/// Fills in the checksums.
fn summed(mut b: Vec<u8>) -> Vec<u8> {
    let s = sum(&[&b[..20]]);
    b[10..12].copy_from_slice(&s.to_be_bytes());
    let (at, s) = match b[9] {
        1 => (22, sum(&[&b[20..]])),
        6 => (36, sum(&[&pseudo(&b), &b[20..]])),
        _ => (26, sum(&[&pseudo(&b), &b[20..]])),
    };
    b[at..at + 2].copy_from_slice(&s.to_be_bytes());
    b
}

fn udp(from: End, to: End) -> Vec<u8> {
    let mut b = [from.1.to_be_bytes(), to.1.to_be_bytes()].concat();
    b.extend([0, 13, 0, 0, 1, 2, 3, 4, 5]);
    summed(ip4(from.0, to.0, 17, &[], &b))
}

fn tcp(from: End, to: End, (seq, ack, flags): (u32, u32, u8)) -> Vec<u8> {
    let mut b = [from.1.to_be_bytes(), to.1.to_be_bytes()].concat();
    b.extend(seq.to_be_bytes());
    b.extend(ack.to_be_bytes());
    b.extend([0x50, flags, 0x20, 0, 0, 0, 0, 0]);
    summed(ip4(from.0, to.0, 6, &[], &b))
}

fn echo(from: [u8; 4], to: [u8; 4], ty: u8, id: u16) -> Vec<u8> {
    let [a, b] = id.to_be_bytes();
    summed(ip4(from, to, 1, &[], &[ty, 0, 0, 0, a, b, 0, 1]))
}

fn ends(b: &[u8]) -> (End, End) {
    let four = |i: usize| [b[i], b[i + 1], b[i + 2], b[i + 3]];
    let two = |i: usize| u16::from_be_bytes([b[i], b[i + 1]]);
    ((four(12), two(20)), (four(16), two(22)))
}

#[test]
fn many_go_out_by_one_address_and_each_gets_its_answers() {
    let p = Process::started(&[
        old(action::NAT, 2, member(OUT, 32)),
        (block(), Vec::new()),
        keep(2),
    ]);
    let go = |from: End| {
        let b = p.through(&udp(from, (WEB, 53)), Dir::Out).unwrap();
        let (src, dst) = ends(&b);
        assert_eq!((src.0, dst), (OUT, (WEB, 53)));
        assert!(src.1 >= 50001);
        src
    };
    let (a, b) = (go((IN, 4000)), go((OTHER, 4000)));
    assert_ne!(a, b);
    // The same again is the same connection.
    assert_eq!(go((IN, 4000)), a);
    assert_eq!(p.count(), 2);
    for (there, inside) in [(a, IN), (b, OTHER)] {
        let b = p.through(&udp((WEB, 53), there), Dir::In).unwrap();
        assert_eq!(ends(&b), ((WEB, 53), (inside, 4000)));
    }
    // What nobody asked for finds nobody.
    assert!(p.through(&udp((OTHER, 53), a), Dir::In).is_none());
    // A ping's identifier is its port.
    let b = p.through(&echo(IN, WEB, 8, 7), Dir::Out).unwrap();
    assert_eq!(ends(&b).0.0, OUT);
    let id = u16::from_be_bytes([b[24], b[25]]);
    let b = p.through(&echo(WEB, OUT, 0, id), Dir::In).unwrap();
    assert_eq!((ends(&b).1.0, b[25]), (IN, 7));
}

#[test]
fn an_error_about_a_translated_packet_reaches_who_sent_it() {
    let p = Process::started(&[
        old(action::NAT, 2, member(OUT, 32)),
        (block(), Vec::new()),
        keep(2),
    ]);
    let router = [203, 0, 113, 9];
    for sent in [udp((IN, 4000), (WEB, 53)), echo(IN, WEB, 8, 7)] {
        let there = p.through(&sent, Dir::Out).unwrap();
        let mut body = alloc::vec![3, 1, 0, 0, 0, 0, 0, 0];
        body.extend(&there);
        let e = summed(ip4(router, OUT, 1, &[], &body));
        let b = p.through(&e, Dir::In).unwrap();
        assert_eq!((ends(&b).0.0, ends(&b).1.0), (router, IN));
        // It holds the packet as it was sent, but for the checksum of an
        // ICMP message, which FreeBSD leaves as well.
        let mut held = b[28..].to_vec();
        if sent[9] == 1 {
            held[22..24].copy_from_slice(&sent[22..24]);
        }
        assert_eq!(held, sent);
    }
}

#[test]
fn a_port_leads_to_a_host_inside() {
    let mut r = old(action::RDR, 1, member(IN, 32));
    r.0.proto = 6;
    r.0.dst = net4(OUT, 32);
    let ports = port(op::RRG, 8000, 8009);
    (r.0.dst.ports, r.0.dst.op) = (ports.ports, ports.op);
    r.0.rdr.ports = [80, 89];
    // The rules after it see where it goes then.
    let mut to = keep(1);
    to.0.dst = net4(IN, 32);
    let p = Process::started(&[r, (block(), Vec::new()), to]);
    let me = (WEB, 1024);
    let b = p.through(&tcp(me, (OUT, 8003), (1, 0, SYN)), Dir::In);
    assert_eq!(ends(&b.unwrap()), (me, (IN, 83)));
    let b = p.through(&tcp((IN, 83), me, (9, 2, SYN | ACK)), Dir::Out);
    assert_eq!(ends(&b.unwrap()), ((OUT, 8003), me));
    assert!(
        p.through(&tcp(me, (OUT, 9000), (1, 0, SYN)), Dir::In)
            .is_none()
    );
}

#[test]
fn one_for_one_goes_both_ways() {
    let mut r = old(action::BINAT, 0, member([192, 0, 2, 0], 24));
    r.0.src = net4([10, 0, 0, 0], 24);
    let p = Process::started(&[r, keep(0)]);
    let b = p.through(&udp((IN, 4000), (WEB, 53)), Dir::Out).unwrap();
    assert_eq!(ends(&b), (([192, 0, 2, 5], 4000), (WEB, 53)));
    let b = p.through(&udp((WEB, 9), ([192, 0, 2, 6], 7)), Dir::In);
    assert_eq!(ends(&b.unwrap()), ((WEB, 9), (OTHER, 7)));
    let b = p.through(&udp((WEB, 9), (OUT, 7)), Dir::Out).unwrap();
    assert_eq!(ends(&b), ((WEB, 9), (OUT, 7)));
}

#[test]
fn a_filter_rule_translates_and_the_first_no_ends_it() {
    let mut nat = keep(2);
    nat.1.push((Use::Nat, member(OUT, 32)));
    nat.0.nat.ports = [6000, 6000];
    let p = Process::started(&[nat.clone()]);
    let b = p.through(&udp((IN, 4000), (WEB, 53)), Dir::Out).unwrap();
    assert_eq!(ends(&b).0, (OUT, 6000));
    // The one port there is is taken.
    let failed = p.reason(Reason::MapFailed);
    assert!(
        p.through(&udp((OTHER, 4000), (WEB, 53)), Dir::Out)
            .is_none()
    );
    assert_eq!(p.reason(Reason::MapFailed), failed + 1);
    // To another host it is not.
    assert!(
        p.through(&udp((OTHER, 4000), (WEB, 54)), Dir::Out)
            .is_some()
    );
    // By two rules it cannot be translated.
    let p = Process::started(&[old(action::NAT, 2, member(OUT, 32)), nat]);
    assert!(p.through(&udp((IN, 4000), (WEB, 53)), Dir::Out).is_none());
    assert_eq!(p.reason(Reason::Translate), 1);
    let no = Settings {
        action: action::NO_NAT,
        ..block()
    };
    let p = Process::started(&[
        (no, Vec::new()),
        old(action::NAT, 2, member(OUT, 32)),
        keep(2),
    ]);
    let b = p.through(&udp((IN, 4000), (WEB, 53)), Dir::Out).unwrap();
    assert_eq!(ends(&b).0, (IN, 4000));
}

#[test]
fn a_pool_takes_turns() {
    let mut r = old(action::NAT, 2, member([192, 0, 2, 0], 30));
    r.0.rdr.options = pools::by::ROUND_ROBIN;
    r.1.push((Use::Rdr, member([203, 0, 113, 7], 32)));
    let p = Process::started(&[r, keep(2)]);
    let mut got = Vec::new();
    for i in 0..6 {
        let b = p.through(&udp((IN, 4000 + i), (WEB, 53)), Dir::Out);
        got.push(ends(&b.unwrap()).0.0[3]);
    }
    // From the second on: 0.0.0.0, where it begins, is not of the first.
    assert_eq!(got, [7, 0, 1, 2, 3, 7]);
}

#[test]
fn an_endpoint_is_the_same_for_all() {
    let mut nat = keep(2);
    nat.1.push((Use::Nat, member(OUT, 32)));
    nat.0.nat.ports = [50001, 65535];
    nat.0.nat.options = pools::ENDPOINT;
    let p = Process::started(&[nat]);
    let from = |to: End| {
        let b = p.through(&udp((IN, 4000), to), Dir::Out).unwrap();
        ends(&b).0
    };
    let first = from((WEB, 53));
    assert_eq!(from((WEB, 99)), first);
    assert_eq!(from((OTHER, 53)), first);
    let pf = p.stacks.of(&p.vnet);
    let states = pf.states.get().unwrap();
    assert_eq!(states.mappings.len(), 2);
    states.kill((false, false), |_, _| true);
    assert_eq!(states.mappings.len(), 0);
}

#[test]
fn what_translates_has_to_say_to_what() {
    let p = Process::new();
    let mut r = old(action::NAT, 2, member(OUT, 32));
    r.1.clear();
    assert_eq!(p.put(&[r]), Err(Errno::EINVAL));
    let odd = Member {
        family: 7,
        ..member(OUT, 32)
    };
    let e = p.put(&[old(action::NAT, 2, odd)]);
    assert_eq!(e, Err(Errno::EAFNOSUPPORT));
}
