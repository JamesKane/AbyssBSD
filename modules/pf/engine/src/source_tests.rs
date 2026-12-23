// SPDX-License-Identifier: BSD-2-Clause
//! What rules remember of where connections come from, and what they look
//! like.

use alloc::vec::Vec;

use net::pfil::{Dir, Verdict};

use crate::Limited;
use crate::filter_tests::{A, net4, pass, quick};
use crate::packet::Reason;
use crate::pools::{self, Member, by};
use crate::proxy_tests::{End, ME, WEB, tcp, with};
use crate::rule::{INET, Pool, Settings, Use, flag};
use crate::tests::Process;
use crate::track::{ACK, SYN};

const C: [u8; 4] = [10, 0, 0, 77];

fn syn(from: End) -> Vec<u8> {
    tcp((from, WEB), (100, 0, SYN), &[], 0)
}

fn limited(more: impl Fn(&mut Settings)) -> Process {
    with(1, |s| {
        s.flags |= flag::SOURCES | flag::BY_RULE;
        more(s);
    })
}

impl Process {
    fn opens(&self, from: End) -> bool {
        self.goes(&syn(from), Dir::In).is_some()
            && self
                .goes(&tcp((WEB, from), (500, 101, SYN | ACK), &[], 0), Dir::Out)
                .is_some()
            && self
                .goes(&tcp((from, WEB), (101, 501, ACK), &[], 0), Dir::In)
                .is_some()
    }

    fn limits(&self, l: Limited) -> u64 {
        let pf = self.stacks.of(&self.vnet);
        pf.limit_counters.values().nth(l as usize).unwrap().1
    }

    fn sources(&self) -> usize {
        self.stacks.of(&self.vnet).sources.len()
    }
}

#[test]
fn a_source_has_so_many_states() {
    let p = limited(|s| s.max_src_states = 2);
    for (port, goes) in [(1, true), (2, true), (3, false)] {
        assert_eq!(p.goes(&syn((A, port)), Dir::In).is_some(), goes);
    }
    // Another one has its own; more of an old one's are no more.
    assert!(p.goes(&syn((C, 3)), Dir::In).is_some());
    assert!(p.goes(&syn((A, 1)), Dir::In).is_some());
    assert_eq!((p.sources(), p.limits(Limited::SrcStates)), (2, 1));
    assert_eq!(p.reason(Reason::SrcLimit), 1);
}

#[test]
fn a_rule_has_so_many_sources() {
    let p = limited(|s| s.max_src_nodes = 1);
    assert!(p.goes(&syn((A, 1)), Dir::In).is_some());
    assert!(p.goes(&syn((A, 2)), Dir::In).is_some());
    assert!(p.goes(&syn((C, 1)), Dir::In).is_none());
    assert_eq!((p.sources(), p.limits(Limited::SrcNodes)), (1, 1));
    // Once its states are gone it is forgotten with the next purge.
    let pf = p.stacks.of(&p.vnet);
    pf.states.get().unwrap().kill((false, false), |_, _| true);
    assert_eq!(p.sources(), 1);
    pf.sources.purge(net::uptime(), 10);
    assert_eq!(p.sources(), 1);
    pf.sources.purge(net::uptime(), 0);
    assert_eq!(p.sources(), 0);
    assert!(p.goes(&syn((C, 1)), Dir::In).is_some());
    // One that is killed leaves the states it had.
    assert_eq!(pf.sources.kill(|a, _, _| a[..4] == C), 1);
    assert_eq!((p.sources(), pf.states.get().unwrap().len()), (0, 1));
    pf.states.get().unwrap().kill((false, false), |_, _| true);
    assert_eq!(p.sources(), 0);
}

#[test]
fn only_what_opens_is_a_connection() {
    let p = limited(|s| s.max_src_connections = 2);
    for port in 1..9 {
        assert!(p.goes(&syn((A, port)), Dir::In).is_some());
    }
    assert!(p.opens((A, 11)) && p.opens((A, 12)));
    assert!(!p.opens((A, 13)));
    assert_eq!(p.limits(Limited::SrcConnections), 1);
    // Its state is gone, and the others are not.
    assert!(
        p.goes(&tcp(((A, 12), WEB), (101, 501, ACK), &[], 0), Dir::In)
            .is_some()
    );
    let states = p.stacks.of(&p.vnet).states.get().unwrap().len();
    assert_eq!(states, 10);
    assert!(p.opens((C, 13)));
}

#[test]
fn a_source_opens_only_so_fast() {
    let p = limited(|s| (s.max_src_rate_limit, s.max_src_rate_seconds) = (3, 3600));
    for port in 1..=3 {
        assert!(p.opens((A, port)));
    }
    assert!(!p.opens((A, 4)));
    assert_eq!(p.limits(Limited::SrcRate), 1);
    assert!(p.opens((C, 1)));
}

#[test]
fn a_connection_is_translated_to_what_the_last_was() {
    // `nat-to { ... } round-robin sticky-address`.
    let nat = |options| {
        let s = Settings {
            keep_state: 1,
            direction: 2,
            family: INET,
            nat: Pool {
                options,
                ports: [50001, 65535],
                ..Pool::default()
            },
            ..quick(pass())
        };
        let m = Member {
            address: net4([192, 0, 2, 0], 29).address,
            family: INET,
            ..Member::default()
        };
        Process::started(&[(s, alloc::vec![(Use::Nat, m)])])
    };
    let got = |p: &Process, port| {
        let Verdict::Pass(m) = p.see(&syn((A, port)), Dir::Out) else {
            panic!();
        };
        let mut b = [0; 16];
        m.data.copy_out(0, &mut b);
        b[15]
    };
    let p = nat(by::ROUND_ROBIN | pools::STICKY);
    let first = got(&p, 1);
    assert_eq!([got(&p, 2), got(&p, 3)], [first; 2]);
    assert_eq!(p.sources(), 1);
    let p = nat(by::ROUND_ROBIN);
    assert_ne!(got(&p, 1), got(&p, 2));
    assert_eq!(p.sources(), 0);
}

#[test]
fn a_rule_knows_a_system_by_its_look() {
    // Window 8000, segments of 1460, nothing else: `os` 0x100401.
    let mut b = [0u8; 136];
    b[8..12].copy_from_slice(&0x0010_0401u32.to_ne_bytes());
    b[112] = 2;
    b[120..122].copy_from_slice(&8000u16.to_ne_bytes());
    b[122..124].copy_from_slice(&44u16.to_ne_bytes());
    b[124..126].copy_from_slice(&1460u16.to_ne_bytes());
    let head = tcp((ME, WEB), (1, 0, SYN), &[2, 4, 5, 0xb4], 0);
    let whole: u16 = if head[6] & 0x40 != 0 { 0x1000 } else { 0 };
    b[126..128].copy_from_slice(&whole.to_ne_bytes());
    b[128] = 1;
    b[130] = 64;
    for (os, goes) in [
        (0x0010_0401, true),
        // Any version of the class.
        (0x0010_0000, true),
        (0x0010_0402, false),
        (0x0020_0000, false),
        // One that is not known.
        (u32::MAX, false),
    ] {
        let p = with(1, |s| s.fingerprint = os);
        p.ioctl(0xc088_444f, &mut b.clone()).unwrap();
        // What no rule matches passes: whether it has a state tells.
        p.goes(&head, Dir::In);
        let n = p.stacks.of(&p.vnet).states.get().unwrap().len();
        assert_eq!(n == 1, goes, "{os:x}");
        p.goes(&tcp((ME, WEB), (1, 0, SYN), &[], 0), Dir::In);
        let n = p.stacks.of(&p.vnet).states.get().unwrap().len();
        assert_eq!(n == 1, goes || os == u32::MAX, "{os:x}");
    }
}
