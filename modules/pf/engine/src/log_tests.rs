// SPDX-License-Identifier: BSD-2-Clause
//! What rules with `log` tell.

use alloc::sync::Arc;
use alloc::vec::Vec;

use net::bpf::{Desc, Notify};
use net::pfil::Dir;

use crate::across_tests::started;
use crate::filter_tests::{A, B, block, ip4, pass, port, quick, udp};
use crate::packet::Reason;
use crate::rule::{Settings, action, op};
use crate::tests::Process;

struct Nobody;

impl Notify for Nobody {
    fn wake(&self) {}
}

/// What was logged: the rule, or the anchor's and the one in it, the action
/// and the reason, the way, and the packet.
#[derive(Debug, PartialEq, Eq)]
struct Told {
    rule: (u32, u32),
    action: u8,
    why: u8,
    way: u8,
    packet: Vec<u8>,
}

/// Reads interface `name`.
fn reader(p: &Process, name: &[u8]) -> Arc<Desc> {
    let d = Desc::new(Arc::new(Nobody), true);
    d.set_interface(&p.vnet, name).unwrap();
    d.set_immediate(true);
    d
}

fn told(d: &Desc) -> Vec<Told> {
    let mut all = Vec::new();
    while d.readable() != 0 {
        let net::bpf::Step::Data(buf, n) = d.read_step(true, false, false).unwrap() else {
            break;
        };
        let mut b = &buf[..n];
        while b.len() > 18 {
            let word = |at: usize| u32::from_ne_bytes(b[at..at + 4].try_into().unwrap());
            let (len, head) = (
                word(16) as usize,
                usize::from(b[24]) | usize::from(b[25]) << 8,
            );
            let e = &b[head..head + len];
            assert_eq!((e[0], e[1]), (69, 2));
            assert_eq!(&e[4..8], b"lo0\0");
            let be = |at: usize| u32::from_be_bytes(e[at..at + 4].try_into().unwrap());
            all.push(Told {
                rule: (be(36), be(40)),
                action: e[2],
                why: e[3],
                way: e[60],
                packet: e[72..].to_vec(),
            });
            b = &b[(head + len).next_multiple_of(8).min(b.len())..];
        }
        d.read_done(buf);
    }
    all
}

fn seen(d: &Desc) -> Vec<(u32, u8, u8)> {
    let all = told(d);
    all.iter().map(|t| (t.rule.0, t.action, t.why)).collect()
}

const PASS: u8 = action::PASS;
const DROP: u8 = action::DROP;

fn with(rules: &[Settings]) -> (Process, Arc<Desc>) {
    let rules: Vec<_> = rules.iter().map(|s| (s.clone(), Vec::new())).collect();
    let p = started(&rules);
    net::pflog::first(&p.vnet, 0);
    let d = reader(&p, b"pflog0");
    (p, d)
}

fn packet(to: u16) -> Vec<u8> {
    ip4(A, B, 17, &[], &udp(1000, to))
}

#[test]
fn a_rule_tells_of_what_it_decides() {
    let log = |log, s| Settings { log, ..s };
    let to = |n| Settings {
        proto: 17,
        dst: port(op::EQ, n, 0),
        keep_state: 1,
        ..quick(pass())
    };
    let (p, d) = with(&[log(1, to(1)), log(3, to(2)), log(1, block())]);
    // The first of a connection, and with `all` each: as there, the first of
    // those twice.
    for _ in 0..2 {
        p.see(&packet(1), Dir::In);
    }
    assert_eq!(seen(&d), [(0, PASS, 0)]);
    for _ in 0..2 {
        p.see(&packet(2), Dir::In);
    }
    assert_eq!(seen(&d), [(1, PASS, 0); 3]);
    p.see(&packet(3), Dir::Out);
    let all = told(&d);
    assert_eq!(
        (all[0].rule, all[0].action, all[0].way),
        ((2, u32::MAX), DROP, 2)
    );
    // The checksum that it is yet to get is there.
    let mut sent = packet(3);
    assert_ne!(all[0].packet[10..12], [0, 0]);
    sent[10..12].copy_from_slice(&all[0].packet[10..12]);
    assert_eq!(all[0].packet, sent);
    // One with options passes the rules, but not the filter.
    p.see(&ip4(A, B, 17, &[7, 4, 4, 0], &udp(1000, 1)), Dir::In);
    assert_eq!(seen(&d), [(0, DROP, Reason::IpOption as u8)]);
    // One that is cut short is not shown to them.
    p.see(&packet(1)[..24], Dir::In);
    assert_eq!(seen(&d), [(u32::MAX, DROP, Reason::Short as u8)]);
}

#[test]
fn a_rule_hears_of_those_after_it() {
    let m = |log| Settings {
        action: action::MATCH,
        log,
        ..pass()
    };
    let (p, d) = with(&[m(0x11), m(0), m(1), pass()]);
    p.see(&packet(1), Dir::In);
    let m = action::MATCH;
    // Its own; the others; the last twice, as there.
    let all = [
        (0, m, 0),
        (1, m, 0),
        (2, m, 0),
        (2, m, 0),
        (3, PASS, 0),
        (3, PASS, 0),
    ];
    assert_eq!(seen(&d), all);
}

#[test]
fn one_too_many_is_told_of() {
    let limited = |log| Settings {
        max_states: 1,
        log,
        keep_state: 1,
        ..pass()
    };
    let why = Reason::StateLimit as u8;
    for (log, first, second) in [
        (1, &[(0, PASS, 0)][..], &[(0, PASS, 0), (0, DROP, why)][..]),
        (0, &[], &[]),
    ] {
        let (p, d) = with(&[limited(log)]);
        p.see(&packet(1), Dir::In);
        assert_eq!(seen(&d), first);
        p.see(&packet(2), Dir::In);
        assert_eq!(seen(&d), second);
    }
}
