// SPDX-License-Identifier: BSD-2-Clause
//! Rules loaded as `pfctl` loads them, and packets sent past them.

use alloc::sync::Arc;
use alloc::vec::Vec;

use abi::errno::Errno;
use mbuf::{Chain, Packet, PktHdr};
use net::Family;
use net::addr::from_v4;
use net::ifnet::{Gateway, Ifaddr, Route};
use net::netlink::Msg;
use net::pfil::{At, Dir, Filter, Point, Verdict};

use crate::eval::{Into, Program, Scene, World};
use crate::packet::{Head, Reason, describe4, describe6};
use crate::rule::{Address, End, INET, INET6, Rule, Settings, action, op};
use crate::rulesets::{AnchorLimits, Which};
use crate::tests::{Process, attributes, word};

const LIMITS: AnchorLimits = AnchorLimits {
    rules: 512,
    ethernet: 512,
};

pub(crate) fn block() -> Settings {
    Settings {
        action: action::DROP,
        rtable: u32::MAX,
        ..Settings::default()
    }
}

pub(crate) fn pass() -> Settings {
    Settings {
        action: action::PASS,
        ..block()
    }
}

pub(crate) fn quick(mut s: Settings) -> Settings {
    s.quick = 1;
    s
}

/// `a/bits`, IPv4.
pub(crate) fn net4(a: [u8; 4], bits: u32) -> End {
    let mut e = End::default();
    e.address.addr[..4].copy_from_slice(&a);
    let mask = u32::MAX.checked_shl(32 - bits).unwrap_or(0);
    e.address.mask[..4].copy_from_slice(&mask.to_be_bytes());
    e
}

pub(crate) fn port(o: u8, a: u16, b: u16) -> End {
    End {
        ports: [a.to_be(), b.to_be()],
        op: o,
        ..End::default()
    }
}

impl Process {
    /// Loads the filter rules of each anchor, with the anchors they call,
    /// all in one transaction.
    pub(crate) fn load(&self, sets: &[(&str, &[(Settings, &str)])]) {
        let parts: Vec<_> = sets.iter().map(|(a, _)| (1, *a, 0)).collect();
        let tickets = self.transaction(81, &parts).unwrap();
        let pf = self.stacks.of(&self.vnet);
        for ((anchor, rules), ticket) in sets.iter().zip(&tickets) {
            for (s, call) in *rules {
                s.check().unwrap();
                let which = Which {
                    anchor: anchor.as_bytes(),
                    action: s.action,
                    ticket: *ticket,
                };
                pf.rulesets
                    .lock()
                    .add(which, 0, call.as_bytes(), s.clone(), (0, 0), LIMITS)
                    .unwrap();
            }
        }
        let parts: Vec<_> = sets
            .iter()
            .zip(&tickets)
            .map(|((a, _), t)| (1, *a, *t))
            .collect();
        self.transaction(82, &parts).unwrap();
    }

    /// Whether `b` passes, on `lo0`.
    pub(crate) fn passes(&self, b: &[u8], dir: Dir) -> bool {
        let point = if b[0] >> 4 == 4 {
            Point::Ip
        } else {
            Point::Ip6
        };
        let at = At {
            point,
            dir,
            ifindex: self.lo0(),
        };
        let pf = self.stacks.of(&self.vnet);
        matches!(
            pf.check(&self.vnet, &net::view::enter(), at, packet(b)),
            Verdict::Pass(_)
        )
    }

    pub(crate) fn lo0(&self) -> u16 {
        self.vnet.net.lock().by_name(b"lo0").unwrap().index
    }

    pub(crate) fn reason(&self, r: Reason) -> u64 {
        let pf = self.stacks.of(&self.vnet);
        pf.reasons.values().nth(r as usize).unwrap().1
    }
}

/// A packet whose headers are in buffers of a few bytes each, wherever they
/// happen to end: what FreeBSD's `mbuf` cases try with `dummymbuf(4)`.
pub(crate) fn packet(b: &[u8]) -> Packet {
    let (mut data, mut rest) = (Chain::new(), b);
    for n in [1, 2, 7, 3, 11, 5, 13, 1, 9].into_iter().cycle().take(18) {
        let (here, more) = rest.split_at(rest.len().min(n));
        data.append(Chain::from_slice(here).unwrap());
        rest = more;
    }
    data.append(Chain::from_slice(rest).unwrap());
    assert_eq!(data.len(), b.len());
    Packet {
        hdr: PktHdr::default(),
        data,
    }
}

/// An IPv4 packet with `options` and `body`.
pub(crate) fn ip4(src: [u8; 4], dst: [u8; 4], proto: u8, options: &[u8], body: &[u8]) -> Vec<u8> {
    let hlen = 20 + options.len();
    let total = u16::try_from(hlen + body.len()).unwrap().to_be_bytes();
    let first = 0x40 | u8::try_from(hlen / 4).unwrap();
    let mut b = alloc::vec![first, 0, total[0], total[1], 0, 0, 0, 0, 64, proto, 0, 0];
    b.extend_from_slice(&src);
    b.extend_from_slice(&dst);
    b.extend_from_slice(options);
    b.extend_from_slice(body);
    b
}

pub(crate) fn ip6(proto: u8, hops: u8, body: &[u8]) -> Vec<u8> {
    let len = u16::try_from(body.len()).unwrap().to_be_bytes();
    let mut b = alloc::vec![0x60, 0, 0, 0, len[0], len[1], proto, hops];
    b.extend_from_slice(&[0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
    b.extend_from_slice(&[0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2]);
    b.extend_from_slice(body);
    b
}

pub(crate) fn udp(from: u16, to: u16) -> Vec<u8> {
    let (f, t) = (from.to_be_bytes(), to.to_be_bytes());
    alloc::vec![f[0], f[1], t[0], t[1], 0, 8, 0, 0]
}

fn tcp(to: u16, flags: u8) -> Vec<u8> {
    let t = to.to_be_bytes();
    let mut b = alloc::vec![0u8; 20];
    b[..4].copy_from_slice(&[4, 0, t[0], t[1]]);
    b[12] = 0x50;
    b[13] = flags;
    b
}

/// A message with nothing in it yet but its header, 16 bytes.
fn msg() -> Msg {
    Msg::new(0, 0, 0, 0)
}

pub(crate) const A: [u8; 4] = [10, 0, 0, 1];
pub(crate) const B: [u8; 4] = [10, 0, 1, 2];

#[test]
fn the_last_match_decides_unless_one_is_quick() {
    let p = Process::new();
    let to = |port| ip4(A, B, 17, &[], &udp(9, port));
    // With no rules everything passes.
    assert!(p.passes(&to(53), Dir::In));
    let dns = Settings {
        proto: 17,
        dst: port(op::EQ, 53, 0),
        ..pass()
    };
    p.load(&[("", &[(block(), ""), (dns.clone(), "")])]);
    assert!(p.passes(&to(53), Dir::In));
    assert!(!p.passes(&to(54), Dir::In));
    assert!(!p.passes(&ip4(A, B, 6, &[], &tcp(53, 2)), Dir::In));
    // Quick, the block comes first.
    p.load(&[("", &[(quick(block()), ""), (dns, "")])]);
    assert!(!p.passes(&to(53), Dir::In));
    // One way only.
    let out = Settings {
        direction: 2,
        ..block()
    };
    p.load(&[("", &[(out, "")])]);
    assert!(p.passes(&to(53), Dir::In));
    assert!(!p.passes(&to(53), Dir::Out) && !p.passes(&to(53), Dir::Forward));
    // Nothing again.
    p.load(&[("", &[])]);
    assert!(p.passes(&to(53), Dir::Out));
}

#[test]
fn rules_choose_by_what_a_packet_has() {
    let p = Process::new();
    let only = |s: Settings, yes: &[u8], no: &[u8]| {
        p.load(&[("", &[(s.clone(), "")])]);
        assert!(!p.passes(yes, Dir::In), "{s:?} blocks");
        assert!(p.passes(no, Dir::In), "{s:?} lets by");
    };
    let u = |src, dst, port| ip4(src, dst, 17, &[], &udp(1000, port));
    let src = Settings {
        src: net4([10, 0, 0, 0], 24),
        ..block()
    };
    only(src.clone(), &u(A, B, 1), &u(B, A, 1));
    let mut not = src;
    not.src.not = 1;
    only(not, &u(B, A, 1), &u(A, B, 1));
    let mut range = End {
        address: Address {
            kind: 5,
            ..Address::default()
        },
        ..End::default()
    };
    range.address.addr[..4].copy_from_slice(&[10, 0, 0, 200]);
    range.address.mask[..4].copy_from_slice(&[10, 0, 1, 2]);
    let dst = Settings {
        dst: range,
        ..block()
    };
    only(dst, &u(A, B, 1), &u(A, [10, 0, 1, 3], 1));
    for (o, a, b, yes, no) in [
        (op::IRG, 10, 20, 11, 10),
        (op::XRG, 10, 20, 9, 10),
        (op::RRG, 10, 20, 20, 21),
        (op::NE, 10, 0, 11, 10),
        (op::LT, 10, 0, 9, 10),
        (op::LE, 10, 0, 10, 11),
        (op::GT, 10, 0, 11, 10),
        (op::GE, 10, 0, 10, 9),
    ] {
        let s = Settings {
            proto: 17,
            dst: port(o, a, b),
            ..block()
        };
        only(s, &u(A, B, yes), &u(A, B, no));
    }
    // `flags S/SA`.
    let syn = Settings {
        proto: 6,
        tcp_flags: 0x02,
        tcp_flag_set: 0x12,
        ..block()
    };
    let t = |f| ip4(A, B, 6, &[], &tcp(80, f));
    only(syn, &t(0x02), &t(0x12));
    // `icmp-type echoreq`: one more than on the wire.
    let ping = Settings {
        proto: 1,
        icmp_type: 9,
        ..block()
    };
    let i = |ty| ip4(A, B, 1, &[], &[ty, 0, 0, 0, 0, 0, 0, 0]);
    only(ping, &i(8), &i(0));
    // By family, and by interface: `lo0`, its group, `any`, which it is not.
    let six = Settings {
        family: INET6,
        ..block()
    };
    only(six, &ip6(17, 64, &udp(1, 2)), &u(A, B, 1));
    let named = |name: &str, not| {
        let mut m = msg();
        m.string(5, name.as_bytes());
        m.u8(34, action::DROP);
        m.u32(13, u32::MAX);
        m.u8(39, not);
        Settings::read(&m.finish()[16..]).unwrap()
    };
    for (name, not, blocked) in [
        ("lo0", 0, true),
        ("lo", 0, true),
        ("all", 0, true),
        ("any", 0, false),
        ("em0", 0, false),
        ("em0", 1, true),
        ("lo", 1, false),
    ] {
        p.load(&[("", &[(named(name, not), "")])]);
        assert_eq!(p.passes(&u(A, B, 1), Dir::In), !blocked, "{name} {not}");
    }
}

#[test]
fn anchors_are_gone_into() {
    let p = Process::new();
    let u = |port| ip4(A, B, 17, &[], &udp(1, port));
    let to = |s: Settings, n| Settings {
        proto: 17,
        dst: port(op::EQ, n, 0),
        ..s
    };
    p.load(&[
        ("", &[(block(), ""), (pass(), "web"), (pass(), "each/*")]),
        ("web", &[(to(pass(), 80), ""), (pass(), "deep")]),
        ("web/deep", &[(to(pass(), 81), "")]),
        ("each/a", &[(to(pass(), 82), "")]),
        ("each/b", &[(to(pass(), 83), "")]),
    ]);
    for (n, ok) in [(80, true), (81, true), (82, true), (83, true), (84, false)] {
        assert_eq!(p.passes(&u(n), Dir::In), ok, "{n}");
    }
    // The names come back as they were given.
    let pf = p.stacks.of(&p.vnet);
    let call = |anchor: &str, nr| {
        let mut r = pf.rulesets.lock();
        let which = Which {
            anchor: anchor.as_bytes(),
            action: 0,
            ticket: r.info(anchor.as_bytes(), 0).unwrap().1,
        };
        let rule = r.rule(which, nr).unwrap();
        let mut m = msg();
        rule.tell(&mut m, anchor.as_bytes(), [0; 2]);
        let b = m.finish();
        attributes(&b[16..])
            .into_iter()
            .find(|a| a.0 == 72)
            .unwrap()
            .1
    };
    assert_eq!(call("", 1), b"web\0");
    assert_eq!(call("", 2), b"each/*\0");
    assert_eq!(call("web", 1), b"deep\0");
    // An anchor that is called stays when its rules go; when nothing calls
    // it, it goes.
    p.load(&[("web/deep", &[])]);
    assert_eq!(p.anchors("web").unwrap(), [b"deep"]);
    p.load(&[("web", &[]), ("each/a", &[]), ("each/b", &[])]);
    assert_eq!(p.anchors("").unwrap(), [&b"each"[..], b"web"]);
    p.load(&[("", &[])]);
    assert_eq!(p.anchors("").unwrap().len(), 0);
    // One that calls itself does not hang: the packet is dropped.
    p.load(&[("", &[(pass(), "loop")]), ("loop", &[(pass(), "/loop")])]);
    assert!(!p.passes(&u(1), Dir::In));
}

#[test]
fn packets_that_do_not_parse_are_dropped() {
    let whole = ip4(A, B, 17, &[], &udp(1, 2));
    assert_eq!(describe4(&packet(&whole), false).unwrap().total, 28);
    for n in 0..whole.len() {
        assert_eq!(
            describe4(&packet(&whole[..n]), false).unwrap_err(),
            Reason::Short,
            "{n}"
        );
    }
    let six = ip6(17, 64, &udp(1, 2));
    for n in 0..six.len() {
        assert_eq!(
            describe6(&packet(&six[..n]), false).unwrap_err(),
            Reason::Short,
            "{n}"
        );
    }
    let bad4 = |p: Vec<u8>| describe4(&packet(&p), false).unwrap_err();
    let bad6 = |p: Vec<u8>| describe6(&packet(&p), false).unwrap_err();
    // A header longer than the packet, a transport's cut short, a port 0.
    let mut h = whole.clone();
    h[0] = 0x4f;
    assert_eq!(bad4(h), Reason::Normalize);
    assert_eq!(bad4(ip4(A, B, 6, &[], &[0; 19])), Reason::Short);
    assert_eq!(bad4(ip4(A, B, 17, &[], &udp(1, 0))), Reason::Short);
    // Options without an end, or longer than there are.
    assert_eq!(
        bad4(ip4(A, B, 17, &[7, 1, 0, 0], &udp(1, 2))),
        Reason::IpOption
    );
    assert_eq!(
        bad4(ip4(A, B, 17, &[1, 1, 1, 7], &udp(1, 2))),
        Reason::IpOption
    );
    // Each family's control messages in the other.
    assert_eq!(bad4(ip4(A, B, 58, &[], &[0; 8])), Reason::Normalize);
    assert_eq!(bad6(ip6(1, 64, &[0; 8])), Reason::Normalize);
    // Neighbor discovery from off the link, a listener report routed here.
    let mut ns = alloc::vec![0u8; 24];
    ns[0] = 135;
    assert_eq!(bad6(ip6(58, 64, &ns)), Reason::Normalize);
    assert!(describe6(&packet(&ip6(58, 255, &ns)), false).is_ok());
    ns[0] = 131;
    assert_eq!(bad6(ip6(58, 64, &ns)), Reason::IpOption);
    // Routing header 0, two fragment headers, hop-by-hop not first.
    let ext = |next: u8, ty: u8| [next, 0, ty, 0, 0, 0, 0, 0];
    assert_eq!(
        bad6(ip6(43, 64, &[&ext(17, 0)[..], &udp(1, 2)].concat())),
        Reason::IpOption
    );
    let two = [&ext(44, 0)[..], &ext(17, 0), &udp(1, 2)].concat();
    assert_eq!(bad6(ip6(44, 64, &two)), Reason::Fragment);
    let hop = [&[0, 0, 1, 4, 0, 0, 0, 0][..], &ext(17, 0), &udp(1, 2)].concat();
    assert_eq!(bad6(ip6(60, 64, &hop)), Reason::IpOption);
    // No end of headers.
    let many: Vec<u8> = (0..40).flat_map(|_| [60, 0, 1, 4, 0, 0, 0, 0]).collect();
    assert_eq!(bad6(ip6(60, 64, &many)), Reason::IpOption);
    // Any bytes at all: an answer, and no panic.
    let mut x = 1u32;
    for _ in 0..20000 {
        let mut b = alloc::vec![0u8; 96];
        for c in &mut b {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
            *c = (x >> 16).to_le_bytes()[0];
        }
        b[2..6].copy_from_slice(&[0, 90, 0, 50]);
        b[6] = [0, 43, 44, 51, 58, 60, 6, 17][usize::from(b[6] & 7)];
        b[9] = [51, 1, 2, 6][usize::from(b[9] & 3)];
        let _ = describe4(&packet(&b), false);
        let _ = describe6(&packet(&b), false);
    }
}

#[test]
fn fragments_and_options_are_not_trusted() {
    let p = Process::new();
    let mut frag = ip4(A, B, 17, &[], &udp(1, 53));
    frag[6] = 0x20;
    assert_eq!(
        describe4(&packet(&frag), false).unwrap().head,
        Head::Fragment
    );
    // Its port is not looked at: a rule with one is not about it.
    let dns = Settings {
        proto: 17,
        dst: port(op::EQ, 53, 0),
        ..pass()
    };
    p.load(&[("", &[(block(), ""), (dns, "")])]);
    assert!(!p.passes(&frag, Dir::In));
    assert_eq!(p.reason(Reason::Fragment), 1);
    // A packet with options passes only by a rule that says so, even where
    // there are no rules.
    let source_route = ip4(A, B, 17, &[131, 4, 4, 0], &udp(1, 53));
    p.load(&[("", &[])]);
    assert!(!p.passes(&source_route, Dir::In));
    assert_eq!(p.reason(Reason::IpOption), 1);
    let allow = Settings {
        allow_options: 1,
        ..pass()
    };
    p.load(&[("", &[(allow, "")])]);
    assert!(p.passes(&source_route, Dir::In));
}

#[test]
fn a_rule_comes_back_as_it_was_given() {
    // Every attribute there is, each with a value of its own.
    let mut m = msg();
    let mut s = Settings {
        src: net4([192, 0, 2, 0], 24),
        ..Settings::default()
    };
    s.src.op = op::RRG;
    s.src.ports = [1u16.to_be(), 2u16.to_be()];
    s.max_states = 7;
    s.timeouts.0[3] = 9;
    s.icmp_type = 300;
    s.route = 0;
    let r = Rule::new(s.clone(), 4, None, (1001, 77));
    r.did.matched(true, 100, net::uptime());
    r.did.evaluated();
    r.tell(&mut m, b"", [0; 2]);
    let b = m.finish();
    assert_eq!(Settings::read(&b[16..]).unwrap(), s);
    let a = attributes(&b[16..]);
    let get = |ty: u16| &a.iter().find(|x| x.0 == ty).unwrap().1;
    assert_eq!((word(get(23)), word(get(25)), word(get(26))), (4, 1001, 77));
    for (ty, v) in [(63, 0u64), (64, 1), (66, 100), (67, 1)] {
        assert_eq!(get(ty)[..], v.to_ne_bytes(), "{ty}");
    }
    r.clear();
    let mut m = msg();
    r.tell(&mut m, b"", [0; 2]);
    let b = m.finish();
    let a = attributes(&b[16..]);
    assert_eq!(a.iter().find(|x| x.0 == 66).unwrap().1, [0; 8]);
    // Values of the wrong size, and too many labels.
    let one = |ty, d: &[u8]| {
        let mut m = msg();
        m.attr(ty, d);
        Settings::read(&m.finish()[16..])
    };
    assert_eq!(one(15, &[1, 2]).unwrap_err(), Errno::EINVAL);
    assert_eq!(one(5, b"no end").unwrap_err(), Errno::EINVAL);
    assert_eq!(one(5, b"sixteen-letters-\0").unwrap_err(), Errno::EINVAL);
    let mut m = msg();
    for _ in 0..6 {
        m.string(1, b"l");
    }
    assert_eq!(one(4, &m.finish()[16..]).unwrap_err(), Errno::E2BIG);
}

#[test]
fn what_is_not_there_yet_is_refused() {
    let no = |f: &dyn Fn(&mut Settings)| {
        let mut s = pass();
        f(&mut s);
        s.check().unwrap_err()
    };
    let missing: [&dyn Fn(&mut Settings); 2] = [&|s| s.divert_port = 1, &|s| s.flags = 0x80];
    for f in missing {
        assert_eq!(no(f), Errno::EOPNOTSUPP);
    }
    assert_eq!(no(&|s| s.rtable = 60000), Errno::EBUSY);
    assert_eq!(no(&|s| s.family = 3), Errno::EPFNOSUPPORT);
    assert_eq!(no(&|s| s.dst = port(op::RRG, 9, 8)), Errno::EINVAL);
    assert_eq!(no(&|s| s.return_icmp = 41 << 8), Errno::EINVAL);
}

#[test]
fn counters_go_on_when_asked_to() {
    let p = Process::new();
    let u = ip4(A, B, 17, &[], &udp(1, 2));
    let get = |i: u16| {
        let pf = p.stacks.of(&p.vnet);
        let mut r = pf.rulesets.lock();
        let which = Which {
            anchor: b"",
            action: 0,
            ticket: r.info(b"", 0).unwrap().1,
        };
        let mut m = msg();
        r.rule(which, 0).unwrap().tell(&mut m, b"", [0; 2]);
        let b = m.finish();
        let a = attributes(&b[16..]);
        let v = &a.iter().find(|x| x.0 == i).unwrap().1;
        u64::from_ne_bytes(v[..].try_into().unwrap())
    };
    p.load(&[("", &[(pass(), "")])]);
    for _ in 0..3 {
        assert!(p.passes(&u, Dir::In));
    }
    assert_eq!((get(63), get(65), get(67)), (3, 84, 3));
    p.load(&[("", &[(pass(), "")])]);
    assert_eq!(get(63), 0);
    assert!(p.passes(&u, Dir::In));
    p.stacks.of(&p.vnet).settings.lock().keep_counters = true;
    p.load(&[("", &[(pass(), "")])]);
    assert_eq!((get(63), get(67)), (1, 1));
}

#[test]
fn skipping_never_changes_an_answer() {
    let mut x = 7u32;
    let mut pick = |n: u32| {
        x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
        (x >> 16) % n
    };
    let p = Process::new();
    for (name, all) in [
        ("few", &["10.0.0.1"][..]),
        ("most", &["0.0.0.0/0", "!11.0.0.0/8"]),
    ] {
        p.fill(name, all);
    }
    let pf = p.stacks.of(&p.vnet);
    let mut held = pf.rulesets.lock();
    let mut attach = |name: &str| held.attach(b"", name.as_bytes(), 0, 0).unwrap();
    let tables = [("few", attach("few")), ("most", attach("most"))];
    let section = net::view::enter();
    let view = p.vnet.net.view(&section);
    let on = view.by_index(p.lo0()).unwrap();
    let host = crate::tests::host();
    for _ in 0..300 {
        // Few values of each kind, so that neighbors often have the same.
        let mut rules = Vec::new();
        for n in 0..12 {
            let mut s = if pick(2) == 0 { block() } else { pass() };
            s.quick = u8::from(pick(6) == 0);
            s.direction = u8::try_from(pick(3)).unwrap();
            s.family = [0, INET, INET6][pick(3) as usize];
            s.proto = [0, 6, 17][pick(3) as usize];
            s.src = net4([10, 0, 0, 0], [0, 16, 24][pick(3) as usize]);
            let table = tables.get(pick(4) as usize);
            if let Some((name, _)) = table {
                s.src = crate::table_tests::of(name, 0);
            }
            s.src.not = u8::from(pick(4) == 0);
            if s.proto != 0 {
                s.dst = port([0, op::EQ, op::GT][pick(3) as usize], 80, 0);
            }
            let mut rule = Rule::new(s, n, None, (0, 0));
            rule.tables[0] = table.map(|t| Arc::clone(&t.1));
            rules.push((Arc::new(rule), ()));
        }
        let sets = || {
            let r = rules.iter().map(|(r, ())| (Arc::clone(r), Into::Nowhere));
            let mut all: [crate::eval::Sets; crate::rulesets::KINDS] = Default::default();
            all[crate::rulesets::Kind::Filter as usize] = alloc::vec![r.collect::<Vec<_>>()];
            Program::new(all, Vec::new(), &[], Rule::fallback())
        };
        let world = |g| World::new(Arc::new(g), &held.tables);
        let (fast, plain) = (sets(), sets().plain());
        let (fast, plain) = (world(fast), world(plain));
        for _ in 0..20 {
            let to = [80, 81][pick(2) as usize];
            let body = [(6, tcp(to, 2)), (17, udp(5, to))][pick(2) as usize].clone();
            let out = pick(2) == 0;
            let d = if pick(3) == 0 {
                describe6(&packet(&ip6(body.0, 64, &body.1)), out)
            } else {
                let src = [A, B, [11, 0, 0, 1]][pick(3) as usize];
                describe4(&packet(&ip4(src, B, body.0, &[], &body.1)), out)
            };
            let d = d.unwrap();
            let sources = crate::sources::Sources::default();
            let scene = Scene {
                vnet: &p.vnet,
                view,
                on,
                received: None,
                host: &host,
                states: None,
                sources: &sources,
                packet: None,
                systems: None,
                fib: 0,
                tag: 0,
                priority: 0,
            };
            let ask = |g: &World| {
                let v = g.ask(&d, &scene).unwrap();
                v.rule.map(|r| r.number)
            };
            assert_eq!(ask(&fast), ask(&plain));
        }
    }
}

#[test]
fn what_no_tcp_sends_is_dropped() {
    let p = Process::new();
    p.load(&[("", &[(pass(), "")])]);
    let t = |f| ip4(A, B, 6, &[], &tcp(80, f));
    // SYN; SYN and ACK; ACK; RST; FIN and ACK; all that go with an ACK.
    for f in [0x02, 0x12, 0x10, 0x04, 0x11, 0x39, 0xc2] {
        assert!(p.passes(&t(f), Dir::In), "{f:#x}");
    }
    // A null scan, FIN, SYN with FIN, SYN with RST, FIN with PUSH and URG,
    // PUSH with RST.
    for f in [0x00, 0x01, 0x03, 0x06, 0x29, 0x0c] {
        assert!(!p.passes(&t(f), Dir::In), "{f:#x}");
    }
    assert_eq!(p.reason(Reason::Normalize), 6);
    let mut short = t(0x02);
    short[32] = 0x40;
    assert!(!p.passes(&short, Dir::In));
}

#[test]
fn reserved_bits_are_cleared_and_the_checksum_follows() {
    let sum = |b: &[u8]| {
        let s: u32 = b
            .chunks(2)
            .map(|w| u32::from(u16::from_be_bytes([w[0], w[1]])))
            .sum();
        let s = (s & 0xffff) + (s >> 16);
        u16::try_from((s & 0xffff) + (s >> 16)).unwrap()
    };
    let mut b = tcp(80, 0x12);
    b[12] = 0x5f;
    b[18..20].copy_from_slice(&[0x12, 0x34]);
    let c = !sum(&b);
    b[16..18].copy_from_slice(&c.to_be_bytes());
    assert_eq!(sum(&b), 0xffff);
    let mut m = packet(&b);
    crate::packet::clean_tcp(&mut m, 0).unwrap();
    let mut n = [0u8; 20];
    m.data.copy_out(0, &mut n);
    assert_eq!((n[12], n[18], n[19]), (0x51, 0, 0));
    assert_eq!(sum(&n), 0xffff);
    // Left to the interface, it stays what it was.
    let mut m = packet(&b);
    m.hdr.csum_flags = mbuf::csum::IP_TCP;
    crate::packet::clean_tcp(&mut m, 0).unwrap();
    m.data.copy_out(0, &mut n);
    assert_eq!(n[16..18], c.to_be_bytes());
}

#[test]
fn pieces_do_not_get_by() {
    let p = Process::new();
    p.load(&[("", &[(pass(), "")])]);
    // IPv4: one that may not be in pieces, a piece not of whole units, one
    // past the end. A good one is a fragment to the rules.
    let piece = |field: u16, len| {
        let mut b = ip4(A, B, 17, &[], &alloc::vec![0; len]);
        b[6..8].copy_from_slice(&field.to_be_bytes());
        b
    };
    assert!(p.passes(&piece(0x2000, 16), Dir::In));
    assert!(p.passes(&piece(0x0002, 13), Dir::In));
    for b in [piece(0x6000, 16), piece(0x2000, 13), piece(0x1fff, 16)] {
        assert!(!p.passes(&b, Dir::In));
    }
    assert_eq!(p.reason(Reason::Fragment), 3);
    // IPv6's are put together; one that is all, is none.
    let six = |field: u8| {
        ip6(
            44,
            64,
            &[&[17, 0, 0, field, 0, 0, 0, 1][..], &udp(1, 2)].concat(),
        )
    };
    assert!(p.passes(&six(0), Dir::In));
    assert!(!p.passes(&six(1), Dir::In) && p.passes(&six(8), Dir::In));
    // `flags` are looked at in fragments of TCP only.
    let syn = Settings {
        tcp_flags: 0x02,
        tcp_flag_set: 0x12,
        ..block()
    };
    p.load(&[("", &[(syn, "")])]);
    assert!(!p.passes(&piece(0x2000, 16), Dir::In));
    let mut t = piece(0x2000, 24);
    t[9] = 6;
    assert!(p.passes(&t, Dir::In));
}

#[test]
fn sctp_has_ports_and_whole_chunks() {
    let p = Process::new();
    let web = Settings {
        proto: 132,
        dst: port(op::EQ, 80, 0),
        ..pass()
    };
    p.load(&[("", &[(block(), ""), (web, "")])]);
    let s = |to: u8, chunks: &[u8]| {
        let h = [9, 9, 0, to, 1, 1, 1, 1, 0, 0, 0, 0];
        ip4(A, B, 132, &[], &[&h[..], chunks].concat())
    };
    let cookie_ack = [11, 0, 0, 4];
    assert!(p.passes(&s(80, &cookie_ack), Dir::In));
    assert!(!p.passes(&s(81, &cookie_ack), Dir::In));
    let bad = |b: Vec<u8>| assert_eq!(describe4(&packet(&b), false).unwrap_err(), Reason::Short);
    bad(s(0, &cookie_ack));
    bad(s(80, &[11, 0, 0, 3]));
    bad(s(80, &[11, 0, 0, 9, 0, 0, 0, 0]));
    // An abort with data, a shutdown's end that is not alone.
    bad(s(80, &[6, 0, 0, 4, 0, 0, 0, 4]));
    bad(s(80, &[14, 0, 0, 4, 11, 0, 0, 4]));
    // A first packet that answers to a tag.
    let init = [1, 0, 0, 20, 0, 0, 0, 1, 0, 1, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0];
    bad(s(80, &init));
}

#[test]
fn a_looped_ipv6_packet_is_on_lo0() {
    let p = Process::new();
    let mut lo = block();
    lo.not_interface = 0;
    let mut m = msg();
    m.string(5, b"lo0");
    m.u8(34, action::DROP);
    m.u32(13, u32::MAX);
    let lo = Settings {
        interface: Settings::read(&m.finish()[16..]).unwrap().interface,
        ..lo
    };
    p.load(&[("", &[(lo, "")])]);
    let mut m = packet(&ip6(17, 64, &udp(1, 2)));
    m.hdr.flags = mbuf::flags::LOOP;
    // It says it came in by an interface that is not `lo0`.
    let at = At {
        point: Point::Ip6,
        dir: Dir::In,
        ifindex: 999,
    };
    let pf = p.stacks.of(&p.vnet);
    assert!(matches!(
        pf.check(&p.vnet, &net::view::enter(), at, m),
        Verdict::Dropped
    ));
    assert_eq!(p.reason(Reason::Match), 1, "by the rule");
}

#[test]
fn an_anchors_name_may_be_written_loosely() {
    let p = Process::new();
    let u = ip4(A, B, 17, &[], &udp(1, 2));
    for name in ["guard/", "//guard"] {
        p.load(&[("", &[(pass(), name)]), ("guard", &[(quick(block()), "")])]);
        assert!(!p.passes(&u, Dir::In), "{name}");
        p.load(&[("guard", &[]), ("", &[])]);
        assert_eq!(p.anchors("").unwrap().len(), 0, "{name}");
    }
}

#[test]
fn the_last_window_scale_counts() {
    let scale = |o: &[u8]| {
        let mut t = tcp(80, 2);
        t.extend_from_slice(o);
        t[12] = u8::try_from(t.len() / 4).unwrap() << 4;
        let d = describe4(&packet(&ip4(A, B, 6, &[], &t)), false).unwrap();
        let Head::Tcp { segment, .. } = d.head else {
            panic!("{d:?}");
        };
        segment.scale
    };
    assert_eq!(scale(&[2, 4, 5, 180, 1, 3, 3, 7]), 0x87);
    assert_eq!(scale(&[3, 3, 2, 1, 3, 3, 0, 0]), 0x80);
    assert_eq!(scale(&[3, 3, 200, 0]), 0x8e, "no more than 14");
    for none in [
        &[1, 1, 1, 1][..],
        &[3, 0, 0, 0],
        &[3, 9, 1, 1],
        &[1, 1, 1, 3],
    ] {
        assert_eq!(scale(none), 0, "{none:?}");
    }
}

fn addr4(a: [u8; 4], plen: u8) -> Ifaddr {
    Ifaddr {
        family: Family::Inet,
        addr: from_v4(a),
        plen,
        dst: None,
        broadcast: None,
        flags6: 0,
        vltime: u32::MAX,
        pltime: u32::MAX,
        vhid: 0,
        created: 0,
        updated: 0,
    }
}

/// A route to `dst/plen` out of interface `ifindex`.
fn route4(dst: [u8; 4], plen: u8, ifindex: u16) -> Route {
    Route {
        family: Family::Inet,
        dst: from_v4(dst),
        plen,
        gateway: Gateway::Link(ifindex),
        flags: abi::net::rtf::UP,
        ifindex,
        ifa: from_v4(dst),
        mtu: 0,
        weight: 1,
        expire: 0,
        nhidx: 0,
        fib: 0,
    }
}

/// An address of interface `name`, by `PFI_AFLAG_*`.
fn of_interface(name: &str, flags: u8) -> End {
    let mut m = msg();
    m.string(3, name.as_bytes());
    m.u8(5, 2);
    m.u8(6, flags);
    m.attr(2, &[0xff; 16]);
    End {
        address: Address::read(&m.finish()[16..]).unwrap(),
        ..End::default()
    }
}

#[test]
fn an_interface_stands_for_its_addresses_of_the_moment() {
    let p = Process::new();
    let to = |a: [u8; 4]| p.passes(&ip4(A, a, 17, &[], &udp(1, 2)), Dir::In);
    let add = |a: [u8; 4], plen| {
        let mut n = p.vnet.net.lock();
        n.add_addr(b"lo0", addr4(a, plen)).unwrap();
    };
    let mut s = quick(pass());
    s.dst = of_interface("lo0", 0);
    p.load(&[("", &[(s.clone(), ""), (block(), "")])]);
    assert!(!to([10, 1, 0, 1]));
    add([10, 1, 0, 1], 24);
    add([10, 2, 0, 1], 24);
    assert!(to([10, 1, 0, 1]) && to([10, 2, 0, 1]) && !to([10, 1, 0, 2]));
    // `:0`, the first; `:network`, all of its net; `self`; a group.
    let mut with = |e: End| {
        s.dst = e;
        p.load(&[("", &[(s.clone(), ""), (block(), "")])]);
    };
    with(of_interface("lo0", 8));
    assert!(to([10, 1, 0, 1]) && !to([10, 2, 0, 1]));
    with(of_interface("lo0", 1));
    assert!(to([10, 1, 0, 9]) && to([10, 2, 0, 9]) && !to([10, 3, 0, 1]));
    with(of_interface("self", 0));
    assert!(to([10, 1, 0, 1]) && !to([10, 1, 0, 9]));
    with(of_interface("lo", 0));
    assert!(to([10, 2, 0, 1]));
    let named = p.stacks.of(&p.vnet).rulesets.lock().interfaces();
    assert_eq!(named.into_iter().collect::<Vec<_>>(), [(b"lo".to_vec(), 1)]);
    with(of_interface("em7", 0));
    assert!(!to([10, 2, 0, 1]));
    // Not any of them.
    let mut e = of_interface("em7", 0);
    e.not = 1;
    with(e);
    assert!(to([10, 2, 0, 1]));
}

#[test]
fn a_source_may_be_asked_for_its_route() {
    let p = Process::new();
    let mut s = quick(block());
    s.src.address.kind = 1;
    p.load(&[("", &[(s.clone(), ""), (pass(), "")])]);
    let from = |a: [u8; 4]| p.passes(&ip4(a, B, 17, &[], &udp(1, 2)), Dir::In);
    assert!(!from([10, 9, 0, 1]));
    {
        let other = net::clone::create(&p.vnet, b"lo", &crate::tests::cloner()).unwrap();
        let mut n = p.vnet.net.lock();
        let i = n.by_name(b"lo0").unwrap().index;
        let other = n.by_name(other.as_bytes()).unwrap().index;
        n.add_route(route4([10, 9, 0, 0], 24, i)).unwrap();
        n.add_route(route4([10, 8, 0, 0], 24, other)).unwrap();
    }
    assert!(from([10, 9, 0, 1]) && from([10, 8, 0, 1]) && !from([10, 7, 0, 1]));
    // By this interface, too.
    s.src.address.kind = 4;
    p.load(&[("", &[(s, ""), (pass(), "")])]);
    assert!(from([10, 9, 0, 1]) && !from([10, 8, 0, 1]));
}

#[test]
fn a_tag_is_given_and_asked_for() {
    let p = Process::new();
    let name = |n: &[u8]| {
        let mut m = msg();
        m.string(1, n);
        crate::wire::Value::read(&m.finish()[20..]).unwrap()
    };
    let mut gives = pass();
    (gives.action, gives.tag) = (action::MATCH, name(b"IN\0"));
    gives.dst = port(op::EQ, 80, 0);
    let mut asks = quick(pass());
    asks.tagged = name(b"IN\0");
    p.load(&[("", &[(gives, ""), (asks.clone(), ""), (block(), "")])]);
    let to = |n| ip4(A, B, 17, &[], &udp(1, n));
    assert!(p.passes(&to(80), Dir::In) && !p.passes(&to(81), Dir::In));
    // `! tagged`.
    asks.not_tagged = 1;
    p.load(&[("", &[(asks, ""), (block(), "")])]);
    assert!(p.passes(&to(81), Dir::In));
}

#[test]
fn a_rate_is_kept() {
    let p = Process::new();
    let mut s = quick(pass());
    s.rate = crate::rule::Rate {
        limit: 3,
        seconds: 10,
    };
    p.load(&[("", &[(s.clone(), ""), (block(), "")])]);
    let u = ip4(A, B, 17, &[], &udp(1, 2));
    let n = || (0..9).filter(|_| p.passes(&u, Dir::In)).count();
    assert_eq!(n(), 3);
    // With a state, too.
    p.stacks.of(&p.vnet).start(&p.vnet).unwrap();
    s.keep_state = 1;
    p.load(&[("", &[(s, ""), (block(), "")])]);
    assert_eq!(n(), 3);
}

#[test]
fn an_interface_counts_what_is_filtered_on_it() {
    let p = Process::new();
    let mut s = block();
    s.dst = port(op::EQ, 9, 0);
    p.load(&[("", &[(s, "")])]);
    let u = |n| ip4(A, B, 17, &[], &udp(1, n));
    let len = u64::try_from(u(1).len()).unwrap();
    for n in [1, 1, 9] {
        p.passes(&u(n), Dir::In);
    }
    p.passes(&u(1), Dir::Out);
    let c = crate::ifaces::counts(&p.vnet, b"lo0");
    assert_eq!(c[..8], [2, 1, 1, 0, 0, 0, 0, 0]);
    assert_eq!(c[8..12], [2 * len, len, len, 0]);
    assert_eq!(crate::ifaces::counts(&p.vnet, b"lo"), c);
}
