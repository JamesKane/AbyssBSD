// SPDX-License-Identifier: BSD-2-Clause
//! Rules that send packets another way than the routes would.

use alloc::vec::Vec;

use net::pfil::{Answer, At, Dir, Filter, Point, Verdict};

use crate::across_tests::{Did, started};
use crate::filter_tests::{A, B, block, ip4, net4, packet, pass};
use crate::packet::Reason;
use crate::pools::Member;
use crate::route::how;
use crate::rule::{INET, Settings, Use};
use crate::tests::Process;
use crate::wire::{Name, Value};

const ROUTER: [u8; 4] = [10, 9, 9, 9];

/// `pass in ... route-to (lo0 ROUTER) keep state`, or another `how`.
fn by(how: u8, direction: u8, on: &[u8]) -> (Settings, Vec<(Use, Member)>) {
    let s = Settings {
        route: how,
        direction,
        family: INET,
        keep_state: 1,
        quick: 1,
        src: net4(A, 32),
        ..pass()
    };
    let m = Member {
        address: net4(ROUTER, 32).address,
        interface: Name::read(on).unwrap(),
        family: INET,
        ..Member::default()
    };
    (s, alloc::vec![(Use::Route, m)])
}

impl Process {
    pub(crate) fn see(&self, b: &[u8], dir: Dir) -> Verdict {
        let at = At {
            point: Point::Ip,
            dir,
            ifindex: self.lo0(),
        };
        self.stacks
            .of(&self.vnet)
            .check(&self.vnet, &net::view::enter(), at, packet(b))
    }

    /// The one packet that was sent another way: how far it may go, and by
    /// which router.
    fn sent(&self) -> Option<(u8, [u8; 4])> {
        match &self.did()[..] {
            [] => None,
            [Did::Carried(b, _, Some(r))] => Some((b[8], r[12..].try_into().unwrap())),
            other => panic!("{other:?}"),
        }
    }
}

fn udp(from: ([u8; 4], u16), to: ([u8; 4], u16)) -> Vec<u8> {
    let [a, b] = [from.1, to.1].map(u16::to_be_bytes);
    ip4(from.0, to.0, 17, &[], &[a[0], a[1], b[0], b[1], 0, 8, 0, 0])
}

const HERE: ([u8; 4], u16) = (A, 1000);
const THERE: ([u8; 4], u16) = (B, 53);

#[test]
fn a_rule_says_the_way() {
    let p = started(&[by(how::TO, 1, b"lo0\0"), (pass(), Vec::new())]);
    let ttl = udp(HERE, THERE)[8];
    // The first, by the rule, and the next, by its state.
    for _ in 0..2 {
        let v = p.see(&udp(HERE, THERE), Dir::In);
        assert!(matches!(v, Verdict::Consumed), "{v:?}");
        assert_eq!(p.sent(), Some((ttl - 1, ROUTER)));
    }
    // The answers go as they would.
    let v = p.see(&udp(THERE, HERE), Dir::Out);
    assert!(matches!(v, Verdict::Pass(_)));
    assert_eq!(p.sent(), None);
    // Going out nothing is counted off.
    let p = started(&[by(how::TO, 2, b"lo0\0")]);
    p.see(&udp(HERE, THERE), Dir::Out);
    assert_eq!(p.sent(), Some((ttl, ROUTER)));
    // By an interface there is not, nowhere.
    let p = started(&[by(how::TO, 1, b"em7\0")]);
    assert!(matches!(
        p.see(&udp(HERE, THERE), Dir::In),
        Verdict::Dropped
    ));
    assert_eq!(p.sent(), None);
}

#[test]
fn the_rules_it_leaves_by_are_asked() {
    let out = Settings {
        direction: 2,
        ..block()
    };
    let p = started(&[(out, Vec::new()), by(how::TO, 1, b"lo0\0")]);
    assert!(matches!(
        p.see(&udp(HERE, THERE), Dir::In),
        Verdict::Dropped
    ));
    assert_eq!(p.sent(), None);
}

#[test]
fn answers_go_back_by_where_it_came_from() {
    let p = started(&[by(how::REPLY, 1, b"lo0\0")]);
    assert!(matches!(
        p.see(&udp(HERE, THERE), Dir::In),
        Verdict::Pass(_)
    ));
    assert_eq!(p.sent(), None);
    assert!(matches!(
        p.see(&udp(THERE, HERE), Dir::Out),
        Verdict::Consumed
    ));
    assert_eq!(p.sent().unwrap().1, ROUTER);
}

#[test]
fn a_copy_goes_another_way() {
    let p = started(&[by(how::COPY, 1, b"lo0\0")]);
    let Verdict::Pass(m) = p.see(&udp(HERE, THERE), Dir::In) else {
        panic!();
    };
    assert_eq!(p.sent().unwrap().1, ROUTER);
    // Of the one that goes on there is no other.
    assert!(m.hdr.copied);
    let at = At {
        point: Point::Ip,
        dir: Dir::In,
        ifindex: p.lo0(),
    };
    let v = p
        .stacks
        .of(&p.vnet)
        .check(&p.vnet, &net::view::enter(), at, m);
    assert!(matches!(v, Verdict::Pass(_)));
    assert_eq!(p.sent(), None);
}

#[test]
fn what_cannot_go_is_told_as_it_was() {
    let p = started(&[by(how::TO, 1, b"lo0\0")]);
    let told = |b: &[u8]| {
        let v = p.see(b, Dir::In);
        assert!(!matches!(v, Verdict::Pass(_)));
        let pf = p.stacks.of(&p.vnet);
        let all = core::mem::take(&mut *pf.answers.lock());
        let [Answer::Error { ty, code, mtu, .. }] = &all[..] else {
            panic!("{all:?}");
        };
        (*ty, *code, *mtu)
    };
    let mut last = udp(HERE, THERE);
    last[8] = 1;
    assert_eq!(told(&last), (11, 0, 0));
    // Not to be cut, and too long for `lo0`.
    let mut long = alloc::vec![1; 17000];
    long[4..6].copy_from_slice(&17000u16.to_be_bytes());
    let mut long = ip4(A, B, 17, &[], &long);
    long[6] = 0x40;
    assert_eq!(told(&long), (3, 4, 16384));
}

#[test]
fn a_packet_goes_round_only_so_often() {
    let p = started(&[by(how::TO, 2, b"lo0\0")]);
    let at = At {
        point: Point::Ip,
        dir: Dir::Out,
        ifindex: p.lo0(),
    };
    let mut m = packet(&udp(HERE, THERE));
    m.hdr.turns = 4;
    let v = p
        .stacks
        .of(&p.vnet)
        .check(&p.vnet, &net::view::enter(), at, m);
    assert!(matches!(v, Verdict::Dropped));
}

#[test]
fn a_state_knows_its_way() {
    let p = started(&[by(how::TO, 1, b"lo0\0")]);
    p.see(&udp(HERE, THERE), Dir::In);
    let pf = p.stacks.of(&p.vnet);
    let mut n = 0;
    pf.states.get().unwrap().each(|s, _| {
        let r = s.acts.route.as_ref().unwrap();
        assert_eq!(
            (&r.addr[..4], r.interface.bytes()),
            (&ROUTER[..], &b"lo0"[..])
        );
        n += 1;
    });
    assert_eq!((n, p.reason(Reason::MapFailed)), (1, 0));
}
