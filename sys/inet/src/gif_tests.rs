// SPDX-License-Identifier: BSD-2-Clause
//! Host tests of `gif(4)`: hosts in VNETs joined by an `epair`, with tunnels
//! between them over IPv4 and IPv6.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use abi::errno::Errno;
use abi::net::{LINK_STATE_DOWN, LINK_STATE_UNKNOWN, LINK_STATE_UP, gif as opt, iff};
use net::addr::{In6, from_v4, sockaddr_in, sockaddr_in6};
use net::clone;
use net::ifnet::Ifaddr;
use net::{Family, Vnet};

use crate::gif::{self, Ends};
use crate::ip::{Ip, proto};
use crate::state;
use crate::wire_tests::{addr, ctx, index, pair, udp_in};
use crate::wire6_tests::{a6, addr6, enable6, pair6, udp6};
use crate::{Cred, Proto, Socket};

const ONE: [u8; 4] = [192, 0, 2, 1];
const TWO: [u8; 4] = [192, 0, 2, 2];
const OUT1: In6 = [0x20, 1, 0xd, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
const OUT2: In6 = [0x20, 1, 0xd, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2];

fn setup() -> std::sync::MutexGuard<'static, ()> {
    let g = crate::tests::setup();
    clone::set_gif(|v, unit, ctx| Ok(gif::create(v, unit, ctx, 0)));
    g
}

const fn over4(src: [u8; 4], dst: [u8; 4]) -> Ends {
    Ends {
        family: Family::Inet,
        src: from_v4(src),
        dst: from_v4(dst),
        src_zone: 0,
        dst_zone: 0,
    }
}

const fn over6(src: In6, dst: In6) -> Ends {
    Ends {
        family: Family::Inet6,
        src,
        dst,
        src_zone: 0,
        dst_zone: 0,
    }
}

fn set(v: &Arc<Vnet>, name: &str, ends: Ends) -> Result<(), Errno> {
    let i = index(v, name.as_bytes());
    gif::set(&mut v.net.lock(), i, ends)
}

fn change(v: &Vnet, name: &str, on: u32, off: u32) {
    let mut n = v.net.lock();
    let f = n.by_name(name.as_bytes()).unwrap().flags;
    n.set_flags(name.as_bytes(), f & !off | on).unwrap();
}

fn state_of(v: &Vnet, name: &str) -> (bool, u8) {
    let n = v.net.lock();
    let i = n.by_name(name.as_bytes()).unwrap();
    (i.flags & iff::RUNNING != 0, i.link_state)
}

/// A new `gif` of `v` between `ends`, up.
fn tunnel(v: &Arc<Vnet>, ends: Ends) -> String {
    let name = clone::create(v, b"gif", &ctx()).unwrap();
    set(v, &name, ends).unwrap();
    change(v, &name, iff::UP, 0);
    name
}

/// `ifconfig <if> inet <a> <far>`.
fn ends(v: &Vnet, name: &str, a: [u8; 4], far: [u8; 4]) {
    let x = Ifaddr {
        family: Family::Inet,
        addr: from_v4(a),
        plen: 32,
        dst: Some(from_v4(far)),
        broadcast: None,
        flags6: 0,
        vltime: u32::MAX,
        pltime: u32::MAX,
        vhid: 0,
        created: 0,
        updated: 0,
    };
    v.net.lock().add_addr(name.as_bytes(), x).unwrap();
}

/// Two hosts with a tunnel, over IPv4 or IPv6, with 10.0.0.1 and .2 and
/// fd00::1 and ::2 inside; the tunnels' names.
fn hosts(six: bool) -> (Arc<Vnet>, Arc<Vnet>, String, String) {
    let (h1, h2, g1, g2) = if six {
        let (h1, h2, ..) = pair6(1, 2);
        let g1 = tunnel(&h1, over6(OUT1, OUT2));
        let g2 = tunnel(&h2, over6(OUT2, OUT1));
        (h1, h2, g1, g2)
    } else {
        let (h1, h2, _) = pair(1, 2);
        let g1 = tunnel(&h1, over4(ONE, TWO));
        let g2 = tunnel(&h2, over4(TWO, ONE));
        (h1, h2, g1, g2)
    };
    for (v, g, k) in [(&h1, &g1, 1u8), (&h2, &g2, 2)] {
        ends(v, g, [10, 0, 0, k], [10, 0, 0, 3 - k]);
        enable6(v, g);
        addr6(v, g, a6(&[0xfd00, 0, 0, 0, 0, 0, 0, u16::from(k)]));
    }
    crate::advance(3_000_000_000);
    (h1, h2, g1, g2)
}

/// What `to`, port `port`, has of `data` that `from` sends it.
fn carried(
    from: &Arc<Vnet>,
    to: &Arc<Vnet>,
    dst: [u8; 4],
    port: u16,
    data: &[u8],
) -> Option<Vec<u8>> {
    let r = udp_in(to);
    r.bind(&sockaddr_in([0; 4], port), &Cred::root()).unwrap();
    let s = udp_in(from);
    let sent = s.send_dgram(data, Some(&sockaddr_in(dst, port)), &Cred::root());
    let got = r.recv_dgram(9000, false).ok().map(|g| g.data);
    r.close();
    s.close();
    sent.ok().and(got)
}

#[test]
fn both_families_cross_either() {
    let _g = setup();
    for six in [false, true] {
        let (h1, h2, g1, g2) = hosts(six);
        assert_eq!(state_of(&h1, &g1), (true, LINK_STATE_UP));
        let got = carried(&h1, &h2, [10, 0, 0, 2], 32001, b"four");
        assert_eq!(got.as_deref(), Some(&b"four"[..]), "over IPv6: {six}");
        let r = udp6(&h2);
        let to = |a: &In6| sockaddr_in6(a, 32002, 0);
        r.bind(&to(&[0; 16]), &Cred::root()).unwrap();
        let s = udp6(&h1);
        let far = a6(&[0xfd00, 0, 0, 0, 0, 0, 0, 2]);
        s.send_dgram(b"six", Some(&to(&far)), &Cred::root())
            .unwrap();
        let got = r.recv_dgram(100, false).unwrap();
        assert_eq!(got.data, b"six");
        assert_eq!(got.meta.unwrap().ifindex, index(&h2, g2.as_bytes()));
        // In pieces, inside and out.
        let data: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
        for v in [&h1, &h2] {
            v.net.lock().set_mtu(b"gif0", 4000).unwrap();
        }
        let got = carried(&h1, &h2, [10, 0, 0, 2], 32003, &data);
        assert_eq!(got.as_deref(), Some(&data[..]), "over IPv6: {six}");
        r.close();
        s.close();
    }
}

#[test]
fn a_tunnel_runs_while_its_address_is_here() {
    let _g = setup();
    let (h1, h2, base) = pair(1, 2);
    let wire = alloc::format!("{base}a");
    let g = clone::create(&h1, b"gif", &ctx()).unwrap();
    assert_eq!(state_of(&h1, &g), (false, LINK_STATE_UNKNOWN));
    // An address brings it up, but it does not run.
    addr(&h1, g.as_bytes(), [10, 0, 0, 1]);
    assert_eq!(state_of(&h1, &g), (false, LINK_STATE_UNKNOWN));
    set(&h1, &g, over4(ONE, TWO)).unwrap();
    assert_eq!(state_of(&h1, &g), (true, LINK_STATE_UP));
    let one = from_v4(ONE);
    let mut n = h1.net.lock();
    n.delete_addr(wire.as_bytes(), Family::Inet, Some(&one))
        .unwrap();
    drop(n);
    assert_eq!(state_of(&h1, &g), (false, LINK_STATE_UP));
    addr(&h1, wire.as_bytes(), ONE);
    assert_eq!(state_of(&h1, &g), (true, LINK_STATE_UP));
    let i = index(&h1, g.as_bytes());
    gif::unset(&mut h1.net.lock(), i).unwrap();
    assert_eq!(state_of(&h1, &g), (false, LINK_STATE_DOWN));
    // One that moves to another VNET is of no use there.
    set(&h1, &g, over4(ONE, TWO)).unwrap();
    clone::vmove(&h1, g.as_bytes(), &h2).unwrap();
    assert_eq!(state_of(&h2, &g), (false, LINK_STATE_DOWN));
    let n = h2.net.lock();
    let d = gif::of(n.by_name(g.as_bytes()).unwrap()).unwrap();
    assert_eq!(d.ends(), None);
}

#[test]
fn what_is_refused() {
    let _g = setup();
    let (h1, _h2, _) = pair(1, 2);
    let a = tunnel(&h1, over4(ONE, TWO));
    let b = clone::create(&h1, b"gif", &ctx()).unwrap();
    assert_eq!(set(&h1, &a, over4(ONE, TWO)), Ok(()));
    assert_eq!(set(&h1, &b, over4(ONE, TWO)), Err(Errno::EADDRNOTAVAIL));
    assert_eq!(set(&h1, &b, over4([0; 4], TWO)), Err(Errno::EADDRNOTAVAIL));
    assert_eq!(
        set(&h1, &b, over6(OUT1, [0; 16])),
        Err(Errno::EADDRNOTAVAIL)
    );
    assert_eq!(set(&h1, "lo0", over4(ONE, TWO)), Err(Errno::EINVAL));
    let mut n = h1.net.lock();
    for (mtu, r) in [
        (1279, Err(Errno::EINVAL)),
        (1280, Ok(())),
        (8192, Ok(())),
        (8193, Err(Errno::EINVAL)),
    ] {
        assert_eq!(n.set_mtu(a.as_bytes(), mtu), r);
    }
    let d = gif::of(n.by_name(a.as_bytes()).unwrap()).unwrap();
    assert_eq!(d.set_options(&n, 4), Err(Errno::EINVAL));
    // Nothing to a tunnel over IPv4.
    d.set_options(&n, opt::NOCLAMP).unwrap();
    assert_eq!(d.options(), 0);
    d.set_options(&n, opt::NOCLAMP | opt::IGNORE_SOURCE)
        .unwrap();
    assert_eq!(d.options(), 3);
    assert_eq!(d.set_tunnel_fib(&n, net::numfibs()), Err(Errno::EINVAL));
}

#[test]
fn a_tunnel_in_a_tunnel() {
    let _g = setup();
    let (h1, h2, ..) = hosts(false);
    let near = ([10, 0, 0, 1], [10, 0, 0, 2]);
    let i1 = tunnel(&h1, over4(near.0, near.1));
    let i2 = tunnel(&h2, over4(near.1, near.0));
    ends(&h1, &i1, [10, 0, 1, 1], [10, 0, 1, 2]);
    ends(&h2, &i2, [10, 0, 1, 2], [10, 0, 1, 1]);
    let errors = |v: &Vnet| {
        let n = v.net.lock();
        n.by_name(b"gif0").unwrap().stats.oerrors.get()
    };
    assert_eq!(carried(&h1, &h2, [10, 0, 1, 2], 32010, b"deep"), None);
    assert_eq!(errors(&h1), 1);
    let most = &state::of(&h1).conf.gif_nesting;
    most.store(2, core::sync::atomic::Ordering::Relaxed);
    let got = carried(&h1, &h2, [10, 0, 1, 2], 32011, b"deep");
    assert_eq!(got.as_deref(), Some(&b"deep"[..]));
}

/// A packet for `h2` that says it is from `src`, with a UDP datagram in it
/// from 10.0.0.1 to 10.0.0.2, port `port`; the outer and the inner class.
fn forged(src: [u8; 4], port: u16, class: (u8, u8)) -> Vec<u8> {
    let mut inner = Ip::new(17, [10, 0, 0, 1], [10, 0, 0, 2], 31, 64, class.1);
    inner.sum = crate::cksum::of(&inner.bytes());
    let outer = Ip::new(proto::IPV4, src, TWO, 51, 64, class.0);
    let mut b = outer.bytes().to_vec();
    b.extend_from_slice(&inner.bytes());
    b.extend_from_slice(&40000u16.to_be_bytes());
    b.extend_from_slice(&port.to_be_bytes());
    b.extend_from_slice(&[0, 11, 0, 0, b'h', b'e', b'y']);
    b
}

/// Whether `h2` takes [`forged`] packets, sent by `h1` over the wire.
fn takes(h1: &Arc<Vnet>, h2: &Arc<Vnet>, src: [u8; 4], class: (u8, u8)) -> bool {
    let r = udp_in(h2);
    r.bind(&sockaddr_in([0; 4], 32020), &Cred::root()).unwrap();
    let raw = Socket::new_in(h1, Family::Inet, Proto::Raw(255), &Cred::root());
    let on = 1i32.to_ne_bytes();
    let hdrincl = abi::inet::ip::IP_HDRINCL;
    raw.setopt(abi::inet::IPPROTO_IP, hdrincl, &on, &Cred::root())
        .unwrap();
    let to = sockaddr_in(TWO, 0);
    raw.send_dgram(&forged(src, 32020, class), Some(&to), &Cred::root())
        .unwrap();
    let got = r.recv_dgram(100, false);
    r.close();
    raw.close();
    got.is_ok()
}

#[test]
fn whose_packets_are_taken() {
    let _g = setup();
    let (h1, h2, _g1, g2) = hosts(false);
    let stranger = [192, 0, 2, 77];
    assert!(takes(&h1, &h2, ONE, (0, 0)));
    assert!(!takes(&h1, &h2, stranger, (0, 0)));
    let options = |o| {
        let n = h2.net.lock();
        let d = gif::of(n.by_name(g2.as_bytes()).unwrap()).unwrap();
        d.set_options(&n, o).unwrap();
    };
    options(opt::IGNORE_SOURCE);
    assert!(takes(&h1, &h2, stranger, (0, 0)));
    // From where no route goes back by the wire that it came by.
    let nowhere = [203, 0, 113, 1];
    assert!(!takes(&h1, &h2, nowhere, (0, 0)));
    change(&h2, &g2, iff::LINK2, 0);
    assert!(takes(&h1, &h2, nowhere, (0, 0)));
    change(&h2, &g2, 0, iff::UP);
    assert!(!takes(&h1, &h2, ONE, (0, 0)));
}

#[test]
fn congestion_outside_is_told_inside() {
    let _g = setup();
    let (h1, h2, _g1, g2) = hosts(false);
    // Not looked at, unless asked for.
    assert!(takes(&h1, &h2, ONE, (3, 0)));
    change(&h2, &g2, iff::LINK1, 0);
    assert!(!takes(&h1, &h2, ONE, (3, 0)));
    // Marked, and its checksum right, or it would not arrive.
    assert!(takes(&h1, &h2, ONE, (3, 2)));
    assert!(takes(&h1, &h2, ONE, (2, 1)));
}

/// EtherIP: two bridges, one on each host, that a tunnel makes one network.
#[test]
fn bridges_are_joined() {
    let _g = setup();
    for six in [false, true] {
        let (h1, h2, g1, g2) = hosts(six);
        for (v, g, k) in [(&h1, &g1, 1), (&h2, &g2, 2)] {
            let name = clone::create(v, b"bridge", &ctx()).unwrap();
            let mut n = v.net.lock();
            let b = net::bridge::of(n.by_name(name.as_bytes()).unwrap());
            let b = b.and_then(net::bridge::Bridge::arc).unwrap();
            // A `gif`'s own addresses are not in the way.
            b.add(v, &mut n, g.as_bytes()).unwrap();
            // Two hosts made on one have the same made-up address.
            n.set_lladdr(name.as_bytes(), [2, 0, 0, 0, 0, k]).unwrap();
            drop(n);
            addr(v, name.as_bytes(), [10, 9, 0, k]);
        }
        let got = carried(&h1, &h2, [10, 9, 0, 2], 32030, b"framed");
        assert_eq!(got.as_deref(), Some(&b"framed"[..]), "over IPv6: {six}");
        // And its own packets still pass.
        let got = carried(&h2, &h1, [10, 0, 0, 1], 32031, b"bare");
        assert_eq!(got.as_deref(), Some(&b"bare"[..]), "over IPv6: {six}");
    }
}
