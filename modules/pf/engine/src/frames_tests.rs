// SPDX-License-Identifier: BSD-2-Clause
//! Ethernet rules, given and told as `pfctl` does, and frames.

use alloc::string::String;
use alloc::vec::Vec;

use abi::errno::Errno;
use net::pfil::{At, Dir, Filter, Point, Verdict};
use nv::{NvList, Value};

use crate::filter_tests::{ip4, packet};
use crate::tests::Process;

const HERE: [u8; 6] = [2, 0, 0, 0, 0, 1];
const THERE: [u8; 6] = [2, 0, 0, 0, 0, 2];
const ALL: [u8; 6] = [0xff; 6];

fn number(n: u64) -> Value {
    Value::Number(n)
}

fn text(s: &str) -> Value {
    Value::String(s.into())
}

fn list(all: Vec<(&str, Value)>) -> NvList {
    let mut l = NvList::new();
    all.into_iter().for_each(|(n, v)| l.add(n, v));
    l
}

fn station(addr: [u8; 6], mask: [u8; 6], not: bool) -> Value {
    Value::List(list(alloc::vec![
        ("addr", Value::Binary(addr.to_vec())),
        ("mask", Value::Binary(mask.to_vec())),
        ("neg", Value::Bool(not)),
    ]))
}

/// A host, of which `neg` is 1 for all but it; or a table.
fn host(a: [u8; 4], table: &str, not: u64) -> Value {
    let sixteen = |b: [u8; 4]| {
        let mut all = b.to_vec();
        all.resize(16, 0);
        Value::List(list(alloc::vec![("addr", Value::Binary(all))]))
    };
    let mut w = list(alloc::vec![
        ("type", number(if table.is_empty() { 0 } else { 3 })),
        ("iflags", number(0)),
    ]);
    if !table.is_empty() {
        w.add("tblname", text(table));
    }
    w.add("addr", sixteen(a));
    w.add("mask", sixteen(if a == [0; 4] { a } else { [255; 4] }));
    Value::List(list(alloc::vec![
        ("addr", Value::List(w)),
        ("port", Value::Numbers(alloc::vec![0, 0])),
        ("neg", number(not)),
        ("port_op", number(0)),
    ]))
}

/// `ether pass` or `block` and what else is given, as `pfctl` says it.
fn rule(blocks: bool, with: Vec<(&str, Value)>) -> NvList {
    let mut all = alloc::vec![
        ("nr", number(0)),
        ("quick", Value::Bool(false)),
        ("ifname", text("")),
        ("ifnot", Value::Bool(false)),
        ("direction", number(0)),
        ("proto", number(0)),
        ("match_tagname", text("")),
        ("match_tag_not", Value::Bool(false)),
        ("src", station([0; 6], [0; 6], false)),
        ("dst", station([0; 6], [0; 6], false)),
        ("ipsrc", host([0; 4], "", 0)),
        ("ipdst", host([0; 4], "", 0)),
        ("qname", text("")),
        ("tagname", text("")),
        ("dnpipe", number(0)),
        ("dnflags", number(0)),
        ("bridge_to", text("")),
        ("action", number(blocks.into())),
    ];
    for (n, v) in with {
        match all.iter_mut().find(|(m, _)| *m == n) {
            Some(x) => x.1 = v,
            None => all.push((n, v)),
        }
    }
    list(all)
}

impl Process {
    /// Loads the Ethernet rules of each anchor: as `pfctl` does, all by the
    /// ticket of the main set, if that comes first.
    fn frames(&self, sets: &[(&str, &[NvList])]) -> Result<(), Errno> {
        let parts: Vec<_> = sets.iter().map(|(a, _)| (7, *a, 0)).collect();
        let tickets = self.transaction(81, &parts)?;
        for ((a, rules), t) in sets.iter().zip(&tickets) {
            let t = if sets[0].0.is_empty() { &tickets[0] } else { t };
            for r in *rules {
                let mut r = r.clone();
                r.add("ticket", number((*t).into()));
                r.add("anchor", text(a));
                self.list(97, &r)?;
            }
        }
        let all = sets.iter().zip(&tickets);
        let parts: Vec<_> = all.map(|((a, _), t)| (7, *a, *t)).collect();
        self.transaction(82, &parts).map(|_| ())
    }

    fn frame(&self, b: &[u8], dir: Dir) -> Verdict {
        let at = At {
            point: Point::Link,
            dir,
            ifindex: self.lo0(),
        };
        self.stacks
            .of(&self.vnet)
            .check(&self.vnet, &net::view::enter(), at, packet(b))
    }

    fn lets(&self, b: &[u8]) -> bool {
        matches!(self.frame(b, Dir::In), Verdict::Pass(_))
    }

    /// Rule `nr`, whose counters are cleared if `clear`.
    fn frame_rule(&self, anchor: &str, nr: u64, clear: bool) -> Result<NvList, Errno> {
        let info = self.list(99, &list(alloc::vec![("anchor", text(anchor))]))?;
        let ticket = info.get_number("ticket").unwrap();
        self.list(
            98,
            &list(alloc::vec![
                ("anchor", text(anchor)),
                ("ticket", number(ticket)),
                ("nr", number(nr)),
                ("clear", Value::Bool(clear)),
            ]),
        )
    }
}

fn frame(proto: u16, body: &[u8]) -> Vec<u8> {
    [&THERE[..], &HERE[..], &proto.to_be_bytes()[..], body].concat()
}

fn ip() -> Vec<u8> {
    frame(0x0800, &ip4([10, 0, 0, 1], [10, 0, 0, 2], 17, &[], &[0; 8]))
}

#[test]
fn frames_go_by_their_stations_types_and_hosts() {
    let p = Process::new();
    let near = |mask, not| ("src", station(HERE, mask, not));
    let other = [2, 0, 0, 0, 9, 9];
    let cases: Vec<(Vec<(&str, Value)>, bool)> = alloc::vec![
        (alloc::vec![], true),
        (alloc::vec![near(ALL, false)], true),
        (alloc::vec![near(ALL, true)], false),
        (alloc::vec![("dst", station(HERE, ALL, false))], false),
        (alloc::vec![("src", station(other, ALL, false))], false),
        (
            alloc::vec![("src", station(other, [255, 255, 255, 255, 0, 0], false))],
            true
        ),
        (alloc::vec![("proto", number(0x0800))], true),
        (alloc::vec![("proto", number(0x0806))], false),
        (alloc::vec![("direction", number(2))], false),
        (alloc::vec![("ifname", text("lo0"))], true),
        (
            alloc::vec![("ifname", text("lo0")), ("ifnot", Value::Bool(true))],
            false
        ),
        (alloc::vec![("ipsrc", host([10, 0, 0, 1], "", 0))], true),
        (alloc::vec![("ipsrc", host([10, 0, 0, 1], "", 1))], false),
        (alloc::vec![("ipdst", host([10, 0, 0, 1], "", 0))], false),
        // There is nothing in it.
        (alloc::vec![("ipsrc", host([0; 4], "t", 0))], false),
        (alloc::vec![("ipsrc", host([0; 4], "t", 1))], true),
    ];
    for (with, blocked) in cases {
        let r = rule(true, with);
        p.frames(&[("", core::slice::from_ref(&r))]).unwrap();
        assert_eq!(p.lets(&ip()), !blocked, "{r:?}");
    }
    // Hosts are asked of IP only, and too short a packet of it is no frame.
    let r = rule(true, alloc::vec![("ipsrc", host([10, 0, 0, 9], "", 0))]);
    p.frames(&[("", &[r])]).unwrap();
    assert!(p.lets(&ip()));
    assert!(!p.lets(&frame(0x0806, &[0; 28])));
    assert!(!p.lets(&frame(0x0800, &[0x45; 19])));
}

#[test]
fn the_last_or_a_quick_rule_decides_in_anchors_too() {
    let p = Process::new();
    let quick = || ("quick", Value::Bool(true));
    let call = |a| ("anchor_call", text(a));
    let one = |r| [r];
    p.frames(&[("", &[rule(true, alloc::vec![]), rule(false, alloc::vec![])])])
        .unwrap();
    assert!(p.lets(&ip()));
    p.frames(&[(
        "",
        &[rule(true, alloc::vec![quick()]), rule(false, alloc::vec![])],
    )])
    .unwrap();
    assert!(!p.lets(&ip()));
    let main = [
        rule(false, alloc::vec![call("a/*")]),
        rule(false, alloc::vec![]),
    ];
    let stops = one(rule(true, alloc::vec![quick()]));
    p.frames(&[("", &main), ("a/b", &[]), ("a/c", &stops)])
        .unwrap();
    assert!(!p.lets(&ip()));
    let told = p.frame_rule("", 0, false).unwrap();
    assert_eq!(told.get_string("anchor_call"), Some("a/*"));
    assert_eq!(told.get_number("anchor_wildcard"), Some(1));
    // Not quick, the one after the anchor decides; an anchor that calls
    // itself ends.
    let blocks = one(rule(true, alloc::vec![]));
    let again = one(rule(true, alloc::vec![call("/a/c")]));
    p.frames(&[("a/c", &blocks)]).unwrap();
    assert!(p.lets(&ip()));
    p.frames(&[("a/c", &again)]).unwrap();
    assert!(p.lets(&ip()));
}

#[test]
fn a_tag_goes_with_the_packet() {
    let p = Process::new();
    let tag = |t| ("tagname", text(t));
    let tagged = |t| ("match_tagname", text(t));
    p.frames(&[("", &[rule(false, alloc::vec![tag("x")])])])
        .unwrap();
    let Verdict::Pass(m) = p.frame(&ip(), Dir::In) else {
        panic!();
    };
    assert_eq!(m.hdr.tag, 1);
    // Asked of a frame that an earlier rule tagged.
    let gives = rule(false, alloc::vec![tag("x")]);
    p.frames(&[("", &[gives.clone(), rule(true, alloc::vec![tagged("x")])])])
        .unwrap();
    assert!(!p.lets(&ip()));
    p.frames(&[("", &[gives, rule(true, alloc::vec![tagged("y")])])])
        .unwrap();
    assert!(p.lets(&ip()));
}

#[test]
fn rules_are_told_as_they_were_given() {
    let p = Process::new();
    let r = rule(
        false,
        alloc::vec![
            (
                "labels",
                Value::Strings(alloc::vec!["a".into(), "b".into()])
            ),
            ("ridentifier", number(7)),
            ("src", station(THERE, ALL, true)),
            ("ipdst", host([0; 4], "t", 1)),
            ("bridge_to", text("em9")),
            ("tagname", text("x")),
        ],
    );
    p.frames(&[("", &[rule(true, alloc::vec![]), r.clone()])])
        .unwrap();
    // Out of an interface there is not: gone.
    let b = ip();
    assert!(matches!(p.frame(&b, Dir::Out), Verdict::Consumed));
    let t = p.frame_rule("", 1, true).unwrap();
    let labels = ["a", "b", "", "", ""].map(String::from);
    assert_eq!(t.get_strings("labels"), Some(&labels[..]));
    for name in ["ridentifier", "src", "bridge_to", "tagname", "action"] {
        assert_eq!(t.get(name), r.get(name), "{name}");
    }
    let table = t.get_list("ipdst").unwrap().get_list("addr").unwrap();
    assert_eq!(table.get_string("tblname"), Some("t"));
    assert_eq!(table.get_number("tblcnt"), Some(u64::MAX));
    let len = b.len() as u64;
    let counts = |t: &NvList| {
        [
            "nr",
            "evaluations",
            "packets-in",
            "packets-out",
            "bytes-out",
        ]
        .map(|n| t.get_number(n).unwrap())
    };
    assert_eq!(counts(&t), [1, 1, 0, 1, len]);
    assert_eq!(
        counts(&p.frame_rule("", 1, false).unwrap()),
        [1, 0, 0, 0, 0]
    );
    assert_eq!(p.frame_rule("", 2, false), Err(Errno::ENOENT));
    assert_eq!(p.frame_rule("z", 0, false), Err(Errno::ENOENT));
}

#[test]
fn what_cannot_be_is_refused() {
    let p = Process::new();
    let refused = |name, v| {
        let r = rule(true, alloc::vec![(name, v)]);
        p.frames(&[("", &[r])]).unwrap_err()
    };
    assert_eq!(refused("action", number(2)), Errno::EBADMSG);
    assert_eq!(refused("proto", number(0x1_0000)), Errno::ERANGE);
    assert_eq!(refused("ifname", text("0123456789abcdef")), Errno::EINVAL);
    assert_eq!(refused("anchor_call", text("../a")), Errno::EINVAL);
    let labels = alloc::vec![String::new(); 6];
    assert_eq!(refused("labels", Value::Strings(labels)), Errno::E2BIG);
    let mut late = rule(true, alloc::vec![]);
    late.add("ticket", number(77));
    assert_eq!(p.list(97, &late), Err(Errno::EBUSY));
}

#[test]
fn frames_come_only_while_there_are_rules() {
    let p = Process::new();
    let pf = p.stacks.of(&p.vnet);
    let hooked = || p.vnet.pfil.hooked(Point::Link);
    p.frames(&[("", &[rule(true, alloc::vec![])])]).unwrap();
    assert!(!hooked());
    pf.start(&p.vnet).unwrap();
    assert!(hooked());
    p.frames(&[("", &[])]).unwrap();
    assert!(!hooked());
    p.frames(&[("", &[rule(true, alloc::vec![])])]).unwrap();
    assert!(hooked());
    pf.stop(&p.vnet).unwrap();
    assert!(!hooked());
}
