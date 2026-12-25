// SPDX-License-Identifier: BSD-2-Clause
//! Interfaces of two hosts, joined by an `epair`, that talk to each other.

extern crate std;

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

use abi::errno::Errno;
use abi::net::iff;
use inet::{Cred, Proto, Socket};
use net::addr::{from_v4, sockaddr_in, v4_of};
use net::clone::{self, Ctx};
use net::ifnet::Ifaddr;
use net::{Family, Vnet, netisr};
use nv::{NvList, Value};

use crate::device::Device;
use crate::{SECOND, conf, timers, work};

static LOCK: Mutex<()> = Mutex::new(());
static NOW: AtomicU64 = AtomicU64::new(1000 * SECOND);
static SEED: AtomicU64 = AtomicU64::new(1);

fn now() -> u64 {
    NOW.load(Ordering::Relaxed)
}

fn random(b: &mut [u8]) {
    for b in b {
        let s = SEED.fetch_add(0x9e37_79b9_7f4a_7c15, Ordering::Relaxed);
        let z = (s ^ s >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ z >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        *b = (z ^ z >> 31).to_le_bytes()[0];
    }
}

fn ctx() -> Ctx {
    Ctx {
        now: 0,
        hostuuid: "6b0c3f6e-1111-2222-3333-444455556666".into(),
        jail: "0".into(),
        random: [9; 12],
    }
}

fn setup() -> MutexGuard<'static, ()> {
    let g = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    net::init();
    inet::init();
    net::set_uptime(|| now() / SECOND);
    work::set_hooks(work::Hooks {
        now,
        realtime: || 1_700_000_000 * SECOND + now(),
        random,
        kick: || {},
        timer_kick: || {},
        threads: || 1,
    });
    clone::set_leaving(conf::leaving);
    clone::attach_wg(|v, unit, ctx| conf::create(v, unit, ctx, Cred::root()));
    g
}

/// Does what the kernel's threads would, until there is nothing to do.
fn settle() {
    loop {
        let mut some = work::work();
        for v in Vnet::all() {
            some |= netisr::drain(&v) > 0;
        }
        if !some {
            return;
        }
    }
}

/// `seconds` go by.
fn pass(seconds: u64) {
    for _ in 0..seconds * 10 {
        NOW.fetch_add(SECOND / 10, Ordering::Relaxed);
        if timers::next() <= now() {
            timers::run();
        }
        settle();
    }
}

fn addr(v: &Vnet, name: &str, a: [u8; 4]) {
    let x = Ifaddr {
        family: Family::Inet,
        addr: from_v4(a),
        plen: 24,
        dst: None,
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

fn set_up(v: &Vnet, name: &str, up: bool) {
    let mut n = v.net.lock();
    let f = n.by_name(name.as_bytes()).unwrap().flags;
    let f = if up { f | iff::UP } else { f & !iff::UP };
    n.set_flags(name.as_bytes(), f).unwrap();
}

fn flags(v: &Vnet, name: &str) -> u32 {
    v.net.lock().by_name(name.as_bytes()).unwrap().flags
}

fn device(v: &Vnet, name: &str) -> Arc<Device> {
    conf::of(v.net.lock().by_name(name.as_bytes()).unwrap()).unwrap()
}

fn list(pairs: &[(&str, Value)]) -> NvList {
    let mut l = NvList::new();
    for (n, v) in pairs {
        l.add(n, v.clone());
    }
    l
}

fn allow(a: [u8; 4], len: u64) -> NvList {
    list(&[
        ("ipv4", Value::Binary(a.to_vec())),
        ("cidr", Value::Number(len)),
    ])
}

fn public(d: &Device) -> Vec<u8> {
    d.get(true).get_binary("public-key").unwrap().to_vec()
}

struct Host {
    v: Arc<Vnet>,
    d: Arc<Device>,
    name: String,
}

/// 192.0.2.1 and .2 on an `epair`, and `wg` interfaces with 10.0.0.1 and .2,
/// up, on ports 1001 and 1002; no peers.
fn hosts() -> [Host; 2] {
    let (a, b) = (Vnet::new(0), Vnet::new(0));
    let ea = clone::create(&a, b"epair", &ctx()).unwrap();
    let eb = alloc::format!("{}b", ea.trim_end_matches('a'));
    clone::vmove(&a, eb.as_bytes(), &b).unwrap();
    addr(&a, &ea, [192, 0, 2, 1]);
    addr(&b, &eb, [192, 0, 2, 2]);
    [(a, 1), (b, 2)].map(|(v, i)| {
        let name = clone::create(&v, b"wg", &ctx()).unwrap();
        let d = device(&v, &name);
        d.set(&list(&[
            ("private-key", Value::Binary(alloc::vec![i; 32])),
            ("listen-port", Value::Number(1000 + u64::from(i))),
        ]))
        .unwrap();
        addr(&v, &name, [10, 0, 0, i]);
        assert_eq!(flags(&v, &name) & (iff::UP | iff::RUNNING), 0);
        set_up(&v, &name, true);
        assert_ne!(flags(&v, &name) & iff::RUNNING, 0);
        Host { v, d, name }
    })
}

/// Has `h` know the other, number `i`; at its address if `is_told`.
fn know(h: &Host, other: &Host, i: u8, is_told: bool) {
    let mut p = list(&[
        ("public-key", Value::Binary(public(&other.d))),
        (
            "allowed-ips",
            Value::Lists(alloc::vec![allow([10, 0, 0, i], 32)]),
        ),
    ]);
    if is_told {
        let at = sockaddr_in([192, 0, 2, i], 1000 + u16::from(i));
        p.add("endpoint", Value::Binary(at));
    }
    h.d.set(&list(&[("peers", Value::Lists(alloc::vec![p]))]))
        .unwrap();
}

fn udp(h: &Host, port: u16) -> Arc<Socket> {
    let so = Socket::new_in(&h.v, Family::Inet, Proto::Udp, &Cred::root());
    so.bind(&sockaddr_in([0; 4], port), &Cred::root()).unwrap();
    so
}

fn send(from: &Socket, to: u8, port: u16, data: &[u8]) -> Result<usize, Errno> {
    from.send_dgram(
        data,
        Some(&sockaddr_in([10, 0, 0, to], port)),
        &Cred::root(),
    )
}

fn peer(h: &Host) -> NvList {
    h.d.get(true).get_lists("peers").unwrap()[0].clone()
}

fn done(hosts: [Host; 2]) {
    for h in hosts {
        clone::shutdown(&h.v);
    }
    settle();
}

#[test]
fn a_datagram_waits_for_the_handshake_and_is_answered() {
    let _g = setup();
    let [a, b] = hosts();
    know(&a, &b, 2, true);
    // B learns from A's handshake where A is.
    know(&b, &a, 1, false);
    let (sa, sb) = (udp(&a, 5001), udp(&b, 5002));
    for data in [&b"hello"[..], &[7; 1400], &[8; 3000]] {
        assert_eq!(send(&sa, 2, 5002, data), Ok(data.len()));
        settle();
        let got = sb.recv_dgram(4000, false).unwrap();
        assert_eq!(got.data, data);
        assert_eq!(v4_of(&got.from.unwrap().addr), [10, 0, 0, 1]);
        send(&sb, 1, 5001, data).unwrap();
        settle();
        assert_eq!(sa.recv_dgram(4000, false).unwrap().data, data);
    }
    let p = peer(&b);
    let at = p.get_binary("endpoint").unwrap();
    assert_eq!(at, &sockaddr_in([192, 0, 2, 1], 1001)[..]);
    // What arrives is counted without what it was padded with: 15 bytes, and
    // 4 and 12 in the last fragments.
    let count = |l: &NvList, name| l.get_number(name).unwrap();
    assert_eq!(count(&p, "rx-bytes") + 31, count(&peer(&a), "tx-bytes"));
    let time = p.get_binary("last-handshake-time").unwrap();
    assert!(u64::from_ne_bytes(time[..8].try_into().unwrap()) > 1_700_000_000);
    done([a, b]);
}

#[test]
fn its_sender_learns_that_there_is_no_way() {
    let _g = setup();
    let [a, b] = hosts();
    know(&a, &b, 2, false);
    let sa = udp(&a, 5001);
    assert_eq!(send(&sa, 3, 9, b"x"), Err(Errno::ENETUNREACH));
    assert_eq!(send(&sa, 2, 9, b"x"), Err(Errno::EHOSTUNREACH));
    done([a, b]);
}

#[test]
fn a_peer_has_no_address_but_those_allowed() {
    let _g = setup();
    let [a, b] = hosts();
    know(&a, &b, 2, true);
    // B takes only 10.0.0.9 from A.
    know(&b, &a, 9, false);
    let (sa, sb) = (udp(&a, 5001), udp(&b, 5002));
    send(&sa, 2, 5002, b"x").unwrap();
    settle();
    assert_eq!(sb.recv_dgram(9, false).unwrap_err(), Errno::EAGAIN);
    assert_ne!(b.d.stats.ierrors.get(), 0);
    done([a, b]);
}

#[test]
fn keys_are_renewed_and_silence_is_noticed() {
    let _g = setup();
    let [a, b] = hosts();
    know(&a, &b, 2, true);
    know(&b, &a, 1, true);
    let (sa, sb) = (udp(&a, 5001), udp(&b, 5002));
    let when = |h: &Host| {
        let p = peer(h);
        let t = p.get_binary("last-handshake-time").unwrap();
        u64::from_ne_bytes(t[..8].try_into().unwrap())
    };
    send(&sa, 2, 5002, b"1").unwrap();
    settle();
    let first = when(&a);
    assert_ne!(first, 0);
    for _ in 0..200 {
        send(&sa, 2, 5002, b"2").unwrap();
        pass(1);
        sb.recv_dgram(9, false).unwrap();
    }
    assert!(when(&a) > first + 100);
    // B is gone, and A begins anew without anything to send.
    pass(30);
    set_up(&b.v, &b.name, false);
    assert_eq!(flags(&b.v, &b.name) & iff::RUNNING, 0);
    send(&sa, 2, 5002, b"3").unwrap();
    settle();
    let tx = |h: &Host| peer(h).get_number("tx-bytes").unwrap();
    let was = tx(&a);
    pass(17);
    assert!(tx(&a) > was);
    // It is back, and so is what is sent.
    set_up(&b.v, &b.name, true);
    pass(10);
    send(&sa, 2, 5002, b"4").unwrap();
    settle();
    let mut last = Vec::new();
    while let Ok(d) = sb.recv_dgram(9, false) {
        last = d.data;
    }
    assert_eq!(last, b"4");
    // After nine minutes without either, no keys are left.
    pass(600);
    let r = &a.d.remotes()[0];
    assert!(r.current(&work::env()).is_none());
    done([a, b]);
}

#[test]
fn a_persistent_keepalive_needs_nothing_sent() {
    let _g = setup();
    let [a, b] = hosts();
    know(&a, &b, 2, true);
    know(&b, &a, 1, false);
    let p = list(&[
        ("public-key", Value::Binary(public(&b.d))),
        ("persistent-keepalive-interval", Value::Number(7)),
    ]);
    a.d.set(&list(&[("peers", Value::Lists(alloc::vec![p]))]))
        .unwrap();
    settle();
    let rx = || peer(&b).get_number("rx-bytes").unwrap();
    let was = rx();
    assert_ne!(was, 0);
    pass(22);
    // Three empty messages of 32 bytes.
    assert_eq!(rx(), was + 3 * 32);
    done([a, b]);
}

#[test]
fn what_is_set_is_what_is_asked() {
    let _g = setup();
    let [a, b] = hosts();
    let set = |h: &Host, l: &[(&str, Value)]| h.d.set(&list(l));
    let ips = |h: &Host, i: usize| {
        let l = h.d.get(false);
        let p = l.get_lists("peers").unwrap()[i].clone();
        let all = p.get_lists("allowed-ips").unwrap_or_default().to_vec();
        let one = |a: &NvList| a.get_binary("ipv4").unwrap()[3];
        all.iter().map(one).collect::<Vec<_>>()
    };
    let peer_of = |key: u8, l: &[(&str, Value)]| {
        let mut p = list(&[("public-key", Value::Binary(alloc::vec![key; 32]))]);
        for (n, v) in l {
            p.add(n, v.clone());
        }
        [("peers", Value::Lists(alloc::vec![p]))]
    };
    let allowed = |l: &[NvList]| [("allowed-ips", Value::Lists(l.to_vec()))];
    set(
        &a,
        &peer_of(
            5,
            &allowed(&[allow([1, 1, 1, 1], 32), allow([1, 1, 1, 2], 32)]),
        ),
    )
    .unwrap();
    set(&a, &peer_of(6, &allowed(&[allow([1, 1, 1, 3], 32)]))).unwrap();
    assert_eq!(
        (ips(&a, 0), ips(&a, 1)),
        (alloc::vec![2, 1], alloc::vec![3])
    );
    // Another's is not taken away, but is moved.
    let mut gone = allow([1, 1, 1, 3], 32);
    gone.add("flags", Value::Number(1));
    set(&a, &peer_of(5, &allowed(core::slice::from_ref(&gone)))).unwrap();
    assert_eq!(ips(&a, 1), [3]);
    set(&a, &peer_of(5, &allowed(&[allow([1, 1, 1, 3], 32)]))).unwrap();
    assert_eq!(
        (ips(&a, 0), ips(&a, 1)),
        (alloc::vec![3, 2, 1], alloc::vec![])
    );
    set(&a, &peer_of(5, &allowed(&[gone]))).unwrap();
    assert_eq!(ips(&a, 0), [2, 1]);
    // What cannot be. A new peer that fails is none.
    let bad = peer_of(7, &allowed(&[allow([1, 1, 1, 3], 33)]));
    assert_eq!(set(&a, &bad), Err(Errno::EINVAL));
    let short = [("private-key", Value::Binary(alloc::vec![1; 31]))];
    assert_eq!(set(&a, &short), Err(Errno::EINVAL));
    let port = [("listen-port", Value::Number(65536))];
    assert_eq!(set(&a, &port), Err(Errno::EINVAL));
    assert_eq!(a.d.get(true).get_lists("peers").unwrap().len(), 2);
    // Secrets are told to some only.
    assert!(a.d.get(false).get_binary("private-key").is_none());
    assert!(a.d.get(true).get_binary("private-key").is_some());
    // Nobody is a peer of itself, neither before nor after.
    let own: [u8; 32] = public(&a.d).try_into().unwrap();
    let me = list(&[("public-key", Value::Binary(own.to_vec()))]);
    set(&a, &[("peers", Value::Lists(alloc::vec![me.clone()]))]).unwrap();
    assert_eq!(a.d.get(true).get_lists("peers").unwrap().len(), 2);
    set(&b, &[("peers", Value::Lists(alloc::vec![me]))]).unwrap();
    assert!(b.d.get(true).get_lists("peers").is_some());
    set(&b, &[("private-key", Value::Binary(alloc::vec![1; 32]))]).unwrap();
    assert!(b.d.get(true).get_lists("peers").is_none());
    // No key.
    set(&b, &[("private-key", Value::Binary(alloc::vec![0; 32]))]).unwrap();
    assert!(b.d.get(true).get_binary("public-key").is_none());
    set(&a, &[("replace-peers", Value::Bool(true))]).unwrap();
    assert!(a.d.get(true).get_lists("peers").is_none());
    done([a, b]);
}

#[test]
fn a_port_that_is_taken_is_refused_and_the_old_one_kept() {
    let _g = setup();
    let [a, b] = hosts();
    let _s = udp(&a, 1500);
    let port = |p| list(&[("listen-port", Value::Number(p))]);
    assert_eq!(a.d.set(&port(1500)), Err(Errno::EADDRINUSE));
    assert_eq!(a.d.get(false).get_number("listen-port"), Some(1001));
    a.d.set(&port(1600)).unwrap();
    // The one before is free again.
    udp(&a, 1001);
    a.d.set(&port(0)).unwrap();
    assert!(a.d.get(false).get_number("listen-port").unwrap() > 1600);
    done([a, b]);
}

#[test]
fn its_sockets_stay_where_it_was_made() {
    let _g = setup();
    let [a, b] = hosts();
    let inside = Vnet::new(0);
    clone::vmove(&a.v, a.name.as_bytes(), &inside).unwrap();
    assert_eq!(flags(&inside, &a.name) & (iff::UP | iff::RUNNING), 0);
    addr(&inside, &a.name, [10, 0, 0, 1]);
    know(&a, &b, 2, true);
    know(&b, &a, 1, false);
    set_up(&inside, &a.name, true);
    let moved = Host {
        v: Arc::clone(&inside),
        d: Arc::clone(&a.d),
        name: a.name.clone(),
    };
    let (sa, sb) = (udp(&moved, 5001), udp(&b, 5002));
    send(&sa, 2, 5002, b"x").unwrap();
    settle();
    assert_eq!(sb.recv_dgram(9, false).unwrap().data, b"x");
    // The host that it was made on goes, and its sockets.
    clone::shutdown(&a.v);
    // `wg_prison_remove`: its link is down, so no route goes out of it.
    assert!(send(&sa, 2, 5002, b"y").is_err());
    settle();
    assert_eq!(sb.recv_dgram(9, false).unwrap_err(), Errno::EAGAIN);
    set_up(&inside, &a.name, false);
    set_up(&inside, &a.name, true);
    assert_eq!(flags(&inside, &a.name) & iff::RUNNING, 0);
    clone::shutdown(&inside);
    done([a, b]);
}

#[test]
fn one_that_would_go_through_itself_ends() {
    let _g = setup();
    let [a, b] = hosts();
    know(&a, &b, 2, true);
    know(&b, &a, 1, false);
    let (sa, sb) = (udp(&a, 5001), udp(&b, 5002));
    send(&sa, 2, 5002, b"x").unwrap();
    settle();
    sb.recv_dgram(9, false).unwrap();
    // From now on the way to B's address is through the tunnel to B.
    let p = list(&[
        ("public-key", Value::Binary(public(&b.d))),
        ("endpoint", Value::Binary(sockaddr_in([10, 0, 0, 2], 1002))),
    ]);
    a.d.set(&list(&[("peers", Value::Lists(alloc::vec![p]))]))
        .unwrap();
    let (sent, failed) = (a.d.stats.opackets.get(), a.d.stats.oerrors.get());
    send(&sa, 2, 5002, b"y").unwrap();
    settle();
    assert_eq!(a.d.stats.opackets.get(), sent);
    assert_ne!(a.d.stats.oerrors.get(), failed);
    assert_eq!(sb.recv_dgram(9, false).unwrap_err(), Errno::EAGAIN);
    done([a, b]);
}

#[test]
fn nothing_is_left_of_one_destroyed() {
    let _g = setup();
    let [a, b] = hosts();
    know(&a, &b, 2, true);
    know(&b, &a, 1, false);
    let sa = udp(&a, 5001);
    send(&sa, 2, 5002, b"x").unwrap();
    settle();
    let (d, r) = (Arc::downgrade(&a.d), Arc::downgrade(&a.d.remotes()[0]));
    let Host { v, d: held, name } = a;
    drop(held);
    clone::destroy(&v, name.as_bytes()).unwrap();
    settle();
    net::view::drain();
    assert!(r.upgrade().is_none());
    assert!(d.upgrade().is_none());
    clone::shutdown(&v);
    clone::shutdown(&b.v);
}
