// SPDX-License-Identifier: BSD-2-Clause
//! Host tests of the packet filter hooks: a filter that drops stops each
//! way out, the remembered one included; one that changes a packet's
//! destination sends it elsewhere and is not asked again.

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::num::NonZeroU16;

use abi::errno::Errno;
use mbuf::{Packet, Pieces, csum};
use net::addr::{In6, sockaddr_in, sockaddr_in6};
use net::clone;
use net::ifnet::{Gateway, Route};
use net::pfil::{At, Dir, Filter, Point, Verdict};
use net::{Family, Vnet};
use sync::SpinLock;

use crate::state::ip6s;
use crate::wire_tests::{addr, ctx, default_via, index, pair, udp_in};
use crate::wire6_tests::{a6, addr6, enable6, pair6, udp6};
use crate::{Cred, Socket, state};

/// A filter that does what its function says to UDP and passes the rest,
/// remembering where it saw UDP.
struct Test {
    seen: SpinLock<Vec<At>>,
    act: Box<dyn Fn(Packet) -> Verdict + Send + Sync>,
}

impl Filter for Test {
    fn check(&self, _vnet: &Arc<Vnet>, _: &net::view::Section, at: At, m: Packet) -> Verdict {
        let mut b = [0u8; 10];
        m.data.copy_out(0, &mut b);
        let proto = if b[0] >> 4 == 6 { b[6] } else { b[9] };
        if proto != 17 {
            return Verdict::Pass(m);
        }
        self.seen.lock().push(at);
        (self.act)(m)
    }
}

/// Hooks such a filter at `p`: it, and as what it was hooked.
fn hook(
    v: &Vnet,
    p: Point,
    act: impl Fn(Packet) -> Verdict + Send + Sync + 'static,
) -> (Arc<Test>, Arc<dyn Filter>) {
    let t = Arc::new(Test {
        seen: SpinLock::new(Vec::new()),
        act: Box::new(act),
    });
    let f: Arc<dyn Filter> = t.clone();
    v.pfil.add(p, f.clone());
    (t, f)
}

/// The IPv4 packet with its destination `to`, and no UDP checksum.
fn turn4(mut m: Packet, to: [u8; 4]) -> Packet {
    m.data.copy_in(16, &to).unwrap();
    m.data.copy_in(26, &[0, 0]).unwrap();
    m.hdr.csum_flags &= !csum::IP_UDP;
    m
}

fn closed(socks: &[&Arc<Socket>]) {
    for s in socks {
        s.close();
    }
}

#[test]
fn a_dropping_filter_stops_the_remembered_way_too() {
    let _g = crate::tests::setup();
    let (h1, h2, _) = pair(1, 2);
    let r = udp_in(&h2);
    r.bind(&sockaddr_in([0; 4], 31001), &Cred::root()).unwrap();
    let c = udp_in(&h1);
    c.connect(&sockaddr_in([192, 0, 2, 2], 31001), &Cred::root(), false)
        .unwrap();
    let send = || c.send_dgram(b"x", None, &Cred::root());
    // The second goes by what the first left behind.
    for _ in 0..3 {
        send().unwrap();
        assert!(r.recv_dgram(10, false).is_ok());
    }
    let (t, f) = hook(&h1, Point::Ip, |_| Verdict::Dropped);
    assert_eq!(send().unwrap_err(), Errno::EACCES);
    assert_eq!(send().unwrap_err(), Errno::EACCES);
    assert_eq!(r.recv_dgram(10, false).unwrap_err(), Errno::EAGAIN);
    assert_eq!(t.seen.lock().len(), 2);
    assert!(t.seen.lock().iter().all(|a| a.dir == Dir::Out));
    h1.pfil.remove(Point::Ip, &f);
    assert!(!h1.pfil.hooked(Point::Ip));
    send().unwrap();
    assert!(r.recv_dgram(10, false).is_ok());
    // Kept by the filter: gone, and no error.
    let (_, f) = hook(&h1, Point::Ip, |_| Verdict::Consumed);
    send().unwrap();
    assert_eq!(r.recv_dgram(10, false).unwrap_err(), Errno::EAGAIN);
    h1.pfil.remove(Point::Ip, &f);
    // At the receiver, on the way in and before delivery.
    for (p, dir) in [(Point::Ip, Dir::In), (Point::IpLocal, Dir::Out)] {
        let (t, f) = hook(&h2, p, |_| Verdict::Dropped);
        send().unwrap();
        assert_eq!(r.recv_dgram(10, false).unwrap_err(), Errno::EAGAIN);
        assert_eq!(t.seen.lock()[0].dir, dir);
        h2.pfil.remove(p, &f);
    }
    closed(&[&r, &c]);
}

#[test]
fn a_changed_destination_is_routed_again() {
    let _g = crate::tests::setup();
    let (h1, h2, base) = pair(1, 2);
    addr(&h2, alloc::format!("{base}b").as_bytes(), [192, 0, 2, 3]);
    let r = udp_in(&h2);
    r.bind(&sockaddr_in([192, 0, 2, 3], 31001), &Cred::root())
        .unwrap();
    let s = udp_in(&h1);
    let to = |a| sockaddr_in(a, 31001);
    // In: to another address of the receiver.
    let (_, f) = hook(&h2, Point::Ip, |m| Verdict::Pass(turn4(m, [192, 0, 2, 3])));
    s.send_dgram(b"in", Some(&to([192, 0, 2, 2])), &Cred::root())
        .unwrap();
    assert_eq!(r.recv_dgram(10, false).unwrap().data, b"in");
    h2.pfil.remove(Point::Ip, &f);
    // Out: to another host, asked once.
    let (t, f) = hook(&h1, Point::Ip, |m| Verdict::Pass(turn4(m, [192, 0, 2, 3])));
    s.send_dgram(b"out", Some(&to([192, 0, 2, 77])), &Cred::root())
        .unwrap();
    assert_eq!(r.recv_dgram(10, false).unwrap().data, b"out");
    assert_eq!(t.seen.lock().len(), 1);
    h1.pfil.remove(Point::Ip, &f);
    // Out: to the sender itself, whose input does not ask either.
    let mine = udp_in(&h1);
    mine.bind(&to([192, 0, 2, 1]), &Cred::root()).unwrap();
    let (t, f) = hook(&h1, Point::Ip, |m| Verdict::Pass(turn4(m, [192, 0, 2, 1])));
    s.send_dgram(b"self", Some(&to([192, 0, 2, 2])), &Cred::root())
        .unwrap();
    assert_eq!(mine.recv_dgram(10, false).unwrap().data, b"self");
    assert_eq!(t.seen.lock().len(), 1);
    h1.pfil.remove(Point::Ip, &f);
    closed(&[&r, &s, &mine]);
}

/// A router between two hosts: them, it, and the names of its interfaces'
/// pairs.
fn routed() -> [Arc<Vnet>; 3] {
    let [h1, rt, h2] = [Vnet::new(0), Vnet::new(0), Vnet::new(0)];
    for (h, net) in [(&h1, 1u8), (&h2, 2)] {
        let e = clone::create(&rt, b"epair", &ctx()).unwrap();
        let base = e.trim_end_matches('a');
        let (hif, rif) = (alloc::format!("{base}a"), alloc::format!("{base}b"));
        clone::vmove(&rt, hif.as_bytes(), h).unwrap();
        let (a, gw) = ([10, net, 0, 1], [10, net, 0, 254]);
        addr(h, hif.as_bytes(), a);
        addr(&rt, rif.as_bytes(), gw);
        default_via(h, hif.as_bytes(), gw, a);
        let (a, gw) = (host6(net, 1), host6(net, 0xfe));
        enable6(h, &hif);
        enable6(&rt, &rif);
        addr6(h, &hif, a);
        addr6(&rt, &rif, gw);
        let route = Route {
            family: Family::Inet6,
            dst: [0; 16],
            plen: 0,
            gateway: Gateway::Addr(gw),
            flags: abi::net::rtf::UP | abi::net::rtf::GATEWAY | abi::net::rtf::STATIC,
            ifindex: index(h, hif.as_bytes()),
            ifa: a,
            mtu: 0,
            weight: 1,
            expire: 0,
            nhidx: 0,
            fib: 0,
        };
        h.net.lock().add_route(route).unwrap();
    }
    crate::advance(3_000_000_000);
    let conf = state::of(&rt);
    for on in [&conf.conf.forwarding, &conf.conf6.forwarding] {
        // Relaxed: a test's setting.
        on.store(1, core::sync::atomic::Ordering::Relaxed);
    }
    [h1, rt, h2]
}

fn host6(net: u8, host: u16) -> In6 {
    a6(&[0x2001, 0xdb8, 0, u16::from(net), 0, 0, 0, host])
}

#[test]
fn a_router_asks_on_the_way_in_and_on() {
    let _g = crate::tests::setup();
    let [h1, rt, h2] = routed();
    let (r4, r6) = (udp_in(&h2), udp6(&h2));
    r4.bind(&sockaddr_in([0; 4], 31001), &Cred::root()).unwrap();
    r6.bind(&sockaddr_in6(&[0; 16], 31002, 0), &Cred::root())
        .unwrap();
    let (s4, s6) = (udp_in(&h1), udp6(&h1));
    let to4 = sockaddr_in([10, 2, 0, 1], 31001);
    let to6 = sockaddr_in6(&host6(2, 1), 31002, 0);
    for (p, s, r, to) in [
        (Point::Ip, &s4, &r4, &to4[..]),
        (Point::Ip6, &s6, &r6, &to6[..]),
    ] {
        let (t, f) = hook(&rt, p, Verdict::Pass);
        s.send_dgram(b"on", Some(to), &Cred::root()).unwrap();
        assert_eq!(r.recv_dgram(10, false).unwrap().data, b"on");
        let seen: Vec<At> = t.seen.lock().clone();
        assert_eq!(
            seen.iter().map(|a| a.dir).collect::<Vec<_>>(),
            [Dir::In, Dir::Forward]
        );
        assert_ne!(seen[0].ifindex, seen[1].ifindex);
        rt.pfil.remove(p, &f);
        let (_, f) = hook(&rt, p, |_| Verdict::Dropped);
        s.send_dgram(b"no", Some(to), &Cred::root()).unwrap();
        assert_eq!(r.recv_dgram(10, false).unwrap_err(), Errno::EAGAIN);
        rt.pfil.remove(p, &f);
    }
    closed(&[&r4, &r6, &s4, &s6]);
}

#[test]
fn ipv6_is_filtered_out_in_and_turned() {
    let _g = crate::tests::setup();
    let (h1, h2, _, _) = pair6(1, 2);
    let r = udp6(&h2);
    r.bind(&sockaddr_in6(&[0; 16], 31001, 0), &Cred::root())
        .unwrap();
    let s = udp6(&h1);
    let b = a6(&[0x2001, 0xdb8, 0, 0, 0, 0, 0, 2]);
    let send = |a: In6| s.send_dgram(b"six", Some(&sockaddr_in6(&a, 31001, 0)), &Cred::root());
    send(b).unwrap();
    assert!(r.recv_dgram(10, false).is_ok());
    let (_, f) = hook(&h1, Point::Ip6, |_| Verdict::Dropped);
    assert_eq!(send(b).unwrap_err(), Errno::EACCES);
    h1.pfil.remove(Point::Ip6, &f);
    for p in [Point::Ip6, Point::Ip6Local] {
        let (_, f) = hook(&h2, p, |_| Verdict::Dropped);
        send(b).unwrap();
        assert_eq!(r.recv_dgram(10, false).unwrap_err(), Errno::EAGAIN);
        h2.pfil.remove(p, &f);
    }
    // To another host; the checksum's pseudo-header goes with it. `::4d`
    // is what was asked for.
    let (t, f) = hook(&h1, Point::Ip6, move |mut m| {
        m.data.copy_in(24, &b).unwrap();
        let mut c = [0u8; 2];
        m.data.copy_out(46, &mut c);
        let sum = u32::from(u16::from_be_bytes(c)) + u32::from(!0x4du16) + 2;
        let c = u16::try_from((sum & 0xffff) + (sum >> 16)).unwrap();
        m.data.copy_in(46, &c.to_be_bytes()).unwrap();
        Verdict::Pass(m)
    });
    send(a6(&[0x2001, 0xdb8, 0, 0, 0, 0, 0, 0x4d])).unwrap();
    assert_eq!(r.recv_dgram(10, false).unwrap().data, b"six");
    assert_eq!(t.seen.lock().len(), 1);
    h1.pfil.remove(Point::Ip6, &f);
    closed(&[&r, &s]);
}

/// What a filter put together goes on in pieces like those that came, though
/// it would fit: a sender's path MTU discovery is by their size.
#[test]
fn what_a_filter_joined_is_cut_again() {
    let _g = crate::tests::setup();
    let [h1, rt, h2] = routed();
    let r = udp6(&h2);
    r.bind(&sockaddr_in6(&[0; 16], 31001, 0), &Cred::root())
        .unwrap();
    let s = udp6(&h1);
    let to = sockaddr_in6(&host6(2, 1), 31001, 0);
    let count = |i| state::of(&h2).ip6stat.get(i);
    let sent = alloc::vec![7; 1300];
    for (v, dir) in [(&rt, Dir::In), (&rt, Dir::Forward), (&h1, Dir::Out)] {
        let before = (count(ip6s::FRAGMENTS), count(ip6s::REASSEMBLED));
        // Whichever way it is asked, the packet keeps the mark to its end.
        let (t, f) = hook(v, Point::Ip6, |mut m| {
            m.hdr.pieces = Some(Pieces {
                most: NonZeroU16::new(1003).unwrap(),
                unfragmentable: 40,
                id: 77,
            });
            Verdict::Pass(m)
        });
        s.send_dgram(&sent, Some(&to), &Cred::root()).unwrap();
        assert_eq!(r.recv_dgram(2000, false).unwrap().data, sent);
        assert!(t.seen.lock().iter().any(|a| a.dir == dir));
        // 1000 of the 1308 bytes, and the rest.
        let after = (count(ip6s::FRAGMENTS), count(ip6s::REASSEMBLED));
        assert_eq!(after, (before.0 + 2, before.1 + 1));
        v.pfil.remove(Point::Ip6, &f);
    }
    closed(&[&r, &s]);
}
