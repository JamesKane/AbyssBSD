// SPDX-License-Identifier: BSD-2-Clause
//! `lagg`: which port a frame goes out of and which it is taken from, what a
//! port gives up and is given back, and what it and its ports tell each
//! other.

use alloc::format;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};

use abi::errno::Errno;
use abi::lagg::{flag, hash, opt};
use abi::net::{
    IFT_ETHER, IFT_IEEE8023ADLAG, LINK_STATE_DOWN, LINK_STATE_UNKNOWN, LINK_STATE_UP, ifcap, iff,
};

use crate::Vnet;
use crate::clone;
use crate::lagg::{self, Lagg, Proto};
use crate::vlan_tests::{alone, ctx, get, index, make, params, received, send, up};

static NOW: AtomicU64 = AtomicU64::new(1_000_000_000);

fn add(v: &Vnet, lagg: &str, port: &str) -> Result<(), Errno> {
    let (l, p) = (index(v, lagg), index(v, port));
    lagg::add(&mut v.net.lock(), l, p)
}

fn lagg(v: &Vnet, name: &str) -> Arc<Lagg> {
    get(v, name, |i| lagg::of(i).unwrap().arc().unwrap())
}

fn remove(v: &Vnet, name: &str, port: &str) -> Result<(), Errno> {
    let p = get(v, port, |i| i.lagg.clone()).ok_or(Errno::ENOENT)?;
    lagg(v, name).remove(&p)
}

fn down(v: &Vnet, name: &str) {
    let f = get(v, name, |i| i.flags);
    v.net
        .lock()
        .set_flags(name.as_bytes(), f & !iff::UP)
        .unwrap();
}

fn is_up(v: &Vnet, name: &str) -> bool {
    get(v, name, |i| i.flags & iff::UP != 0)
}

fn link(v: &Vnet, name: &str, state: u8) {
    let i = index(v, name);
    v.net.lock().link_state_change(i, state);
}

fn address(v: &Vnet, name: &str) -> [u8; 6] {
    get(v, name, |i| i.lladdr.unwrap())
}

/// `n` `epair`s, up, from one VNET to another; the ends in the first are
/// ports of its `lagg0`, which is up.
fn bundle(n: usize) -> (Arc<Vnet>, Arc<Vnet>) {
    crate::init();
    let (a, b) = (Vnet::new(0), Vnet::new(0));
    assert_eq!(make(&a, "lagg", None).unwrap(), "lagg0");
    for i in 0..n {
        clone::create(&a, b"epair", &ctx()).unwrap();
        let (near, far) = (format!("epair{i}a"), format!("epair{i}b"));
        clone::vmove(&a, far.as_bytes(), &b).unwrap();
        // Addresses that differ.
        let ll = [2, 0, 0, 0, 1, u8::try_from(i).unwrap()];
        a.net.lock().set_lladdr(near.as_bytes(), ll).unwrap();
        up(&b, &far);
        add(&a, "lagg0", &near).unwrap();
    }
    up(&a, "lagg0");
    (a, b)
}

fn arrived(b: &Vnet, n: usize) -> Vec<u64> {
    (0..n).map(|i| received(b, &format!("epair{i}b"))).collect()
}

#[test]
fn one_is_made_with_nothing() {
    let _one = alone();
    crate::init();
    let v = Vnet::new(0);
    make(&v, "lagg", None).unwrap();
    get(&v, "lagg0", |i| {
        assert_eq!((i.ty, i.mtu, i.lladdr), (IFT_ETHER, 1500, Some([0; 6])));
        assert_eq!(i.flags, iff::BROADCAST | iff::SIMPLEX | iff::MULTICAST);
        assert_eq!(i.link_state, LINK_STATE_UNKNOWN);
    });
    let l = lagg(&v, "lagg0");
    assert_eq!(l.proto(), Proto::Failover);
    assert_eq!(l.layers(), hash::MASK);
    up(&v, "lagg0");
    assert_eq!(send(&v, "lagg0", &v), Err(Errno::ENOBUFS));
    get(&v, "lagg0", |i| {
        assert_eq!(
            i.link.0.as_ref().unwrap().ready().unwrap_err(),
            Errno::ENETDOWN
        );
        assert_eq!(i.counters().oerrors, 2);
    });
}

#[test]
fn a_port_gives_up_what_it_is_given_back() {
    let _one = alone();
    crate::init();
    let v = Vnet::new(0);
    make(&v, "lagg", None).unwrap();
    make(&v, "epair", None).unwrap();
    let (la, lb) = (address(&v, "epair0a"), address(&v, "epair0b"));
    v.net.lock().set_mtu(b"epair0a", 1400).unwrap();
    add(&v, "lagg0", "epair0a").unwrap();
    add(&v, "lagg0", "epair0b").unwrap();
    for n in ["lagg0", "epair0a", "epair0b"] {
        assert_eq!(address(&v, n), la, "{n}");
        assert_eq!(get(&v, n, |i| i.mtu), 1400, "{n}");
    }
    assert_eq!(get(&v, "epair0b", |i| i.ty), IFT_IEEE8023ADLAG);
    assert_eq!(get(&v, "lagg0", |i| i.link_state), LINK_STATE_UP);
    // Not its own to change any more.
    assert_eq!(v.net.lock().set_mtu(b"epair0b", 1300), Err(Errno::EINVAL));
    lagg(&v, "lagg0").set_mtu(1300).unwrap();
    assert_eq!(get(&v, "epair0b", |i| i.mtu), 1300);
    assert_eq!(get(&v, "lagg0", |i| i.mtu), 1300);
    // The first leaves: the next one's address is everyone's.
    remove(&v, "lagg0", "epair0a").unwrap();
    assert_eq!(address(&v, "epair0a"), la);
    assert_eq!(get(&v, "epair0a", |i| i.ty), IFT_ETHER);
    for n in ["lagg0", "epair0b"] {
        assert_eq!(address(&v, n), lb, "{n}");
    }
    remove(&v, "lagg0", "epair0b").unwrap();
    assert_eq!(address(&v, "lagg0"), [0; 6]);
    assert_eq!(address(&v, "epair0b"), lb);
    assert_eq!(get(&v, "lagg0", |i| i.link_state), LINK_STATE_DOWN);
    assert_eq!(remove(&v, "lagg0", "epair0b"), Err(Errno::ENOENT));
}

#[test]
fn what_cannot_be_a_port() {
    let _one = alone();
    let (v, _w) = bundle(1);
    make(&v, "lagg", None).unwrap();
    for (l, p, want) in [
        ("lagg0", "lagg0", Errno::EINVAL),
        ("lagg0", "lagg1", Errno::EINVAL),
        ("lagg0", "lo0", Errno::EPROTONOSUPPORT),
        ("lagg0", "epair0a", Errno::EEXIST),
        ("lagg1", "epair0a", Errno::EBUSY),
    ] {
        assert_eq!(add(&v, l, p), Err(want), "{l} {p}");
    }
    // Nor what stands on it, and it cannot stand on its port's.
    make(&v, "vlan5", Some(params("lagg0", 5, 0))).unwrap();
    make(&v, "vlan6", Some(params("vlan5", 6, 0))).unwrap();
    assert_eq!(add(&v, "lagg0", "vlan6"), Err(Errno::EINVAL));
    add(&v, "lagg1", "vlan6").unwrap();
    make(&v, "vlan7", Some(params("lagg1", 7, 0))).unwrap();
    assert_eq!(add(&v, "lagg0", "vlan7"), Err(Errno::EINVAL));
}

#[test]
fn failover_uses_one_port_and_then_the_next() {
    let _one = alone();
    let (a, b) = bundle(3);
    let l = lagg(&a, "lagg0");
    let flags = || l.port_infos().iter().map(|i| i.flags).collect::<Vec<_>>();
    send(&a, "lagg0", &b).unwrap();
    assert_eq!(arrived(&b, 3), [1, 0, 0]);
    assert_eq!(flags(), [flag::MASTER | flag::ACTIVE, 0, 0]);
    link(&a, "epair0a", LINK_STATE_DOWN);
    send(&a, "lagg0", &b).unwrap();
    assert_eq!(arrived(&b, 3), [1, 1, 0]);
    assert_eq!(flags(), [flag::MASTER, flag::ACTIVE, 0]);
    down(&a, "epair1a");
    send(&a, "lagg0", &b).unwrap();
    assert_eq!(arrived(&b, 3), [1, 1, 1]);
    link(&a, "epair0a", LINK_STATE_UP);
    send(&a, "lagg0", &b).unwrap();
    assert_eq!(arrived(&b, 3), [2, 1, 1]);
    assert_eq!(get(&a, "lagg0", |i| i.counters().opackets), 4);
}

/// How many frames sent into port `i` from outside come out on a VLAN of the
/// `lagg`, which counts them.
fn taken(a: &Arc<Vnet>, b: &Arc<Vnet>, i: usize) -> u64 {
    let was = received(a, "vlan5");
    let far = format!("vlan{}", 10 + i);
    if b.net.lock().by_name(far.as_bytes()).is_none() {
        make(b, &far, Some(params(&format!("epair{i}b"), 5, 0))).unwrap();
        up(b, &far);
    }
    send(b, &far, a).unwrap();
    received(a, "vlan5") - was
}

#[test]
fn failover_receives_from_the_port_in_use() {
    let _one = alone();
    let (a, b) = bundle(3);
    make(&a, "vlan5", Some(params("lagg0", 5, 0))).unwrap();
    up(&a, "vlan5");
    let each = |want: [u64; 3]| {
        for (i, w) in want.into_iter().enumerate() {
            assert_eq!(taken(&a, &b, i), w, "port {i} of {want:?}");
        }
    };
    each([1, 0, 0]);
    link(&a, "epair0a", LINK_STATE_DOWN);
    // What still comes from the first port is taken.
    each([1, 1, 0]);
    a.lagg.failover_rx_all.store(1, Ordering::Relaxed);
    each([1, 1, 1]);
    let l = lagg(&a, "lagg0");
    l.set_proto(Proto::None);
    each([0, 0, 0]);
    l.set_proto(Proto::LoadBalance);
    each([1, 1, 1]);
    down(&a, "lagg0");
    for p in ["epair0a", "epair1a", "epair2a"] {
        assert!(!is_up(&a, p));
        up(&a, p);
    }
    each([0, 0, 0]);
}

#[test]
fn the_others_use_all_ports() {
    let _one = alone();
    let (a, b) = bundle(3);
    let l = lagg(&a, "lagg0");
    let sent = |n: usize| {
        let was = arrived(&b, 3);
        for _ in 0..n {
            send(&a, "lagg0", &b).unwrap();
        }
        let now = arrived(&b, 3);
        now.iter().zip(was).map(|(n, w)| n - w).collect::<Vec<_>>()
    };
    l.set_proto(Proto::RoundRobin);
    assert_eq!(sent(6), [2, 2, 2]);
    assert_eq!(l.set_option(opt::RR_LIMIT, 0, 0), Err(Errno::EINVAL));
    l.set_proto(Proto::RoundRobin);
    l.set_option(opt::RR_LIMIT, 0, 3).unwrap();
    assert_eq!(sent(4), [3, 1, 0]);
    l.set_proto(Proto::Broadcast);
    assert_eq!(sent(2), [2, 2, 2]);
    link(&a, "epair2a", LINK_STATE_DOWN);
    assert_eq!(sent(2), [2, 2, 0]);
    link(&a, "epair2a", LINK_STATE_UP);
    // One flow, one port.
    l.set_proto(Proto::LoadBalance);
    let mut one = sent(5);
    one.sort_unstable();
    assert_eq!(one, [0, 0, 5]);
    assert_eq!(l.set_option(opt::RR_LIMIT, 0, 3), Err(Errno::EINVAL));
    assert_eq!(l.set_option(opt::LACP_STRICT, 0, 0), Err(Errno::EINVAL));
    l.set_option(-opt::USE_NUMA, 0, 0).unwrap();
    assert_eq!(l.options().opts, 0);
    assert_eq!(l.options().active, 3);
}

#[test]
fn ports_go_up_and_down_with_it() {
    let _one = alone();
    let (a, _b) = bundle(2);
    let both = |want: bool| {
        assert_eq!((is_up(&a, "epair0a"), is_up(&a, "epair1a")), (want, want));
    };
    both(true);
    down(&a, "lagg0");
    both(false);
    // Its address is theirs once it is up.
    a.net
        .lock()
        .change_lladdr(b"lagg0", [2, 0, 0, 0, 9, 9])
        .unwrap();
    assert_eq!(address(&a, "epair1a"), [2, 0, 0, 0, 1, 0]);
    up(&a, "lagg0");
    both(true);
    assert_eq!(address(&a, "epair1a"), [2, 0, 0, 0, 9, 9]);
    a.net
        .lock()
        .change_lladdr(b"lagg0", [2, 0, 0, 0, 9, 8])
        .unwrap();
    assert_eq!(address(&a, "epair0a"), [2, 0, 0, 0, 9, 8]);
    clone::destroy(&a, b"lagg0").unwrap();
    both(false);
    assert_eq!(address(&a, "epair1a"), [2, 0, 0, 0, 1, 1]);
}

#[test]
fn what_it_receives_its_ports_receive() {
    let _one = alone();
    let (a, _b) = bundle(2);
    let l = index(&a, "lagg0");
    let group = [0x01, 0, 0x5e, 1, 2, 3];
    a.net.lock().promisc(l, true).unwrap();
    a.net.lock().allmulti(l, true).unwrap();
    a.net.lock().add_multi(l, group, false).unwrap();
    let has = |p: &str| {
        get(&a, p, |i| {
            (i.pcount, i.amcount, i.maddrs.iter().any(|m| m.0 == group))
        })
    };
    assert_eq!(has("epair0a"), (1, 1, true));
    // Also one that comes later, until it goes.
    remove(&a, "lagg0", "epair1a").unwrap();
    assert_eq!(has("epair1a"), (0, 0, false));
    add(&a, "lagg0", "epair1a").unwrap();
    assert_eq!(has("epair1a"), (1, 1, true));
    a.net.lock().promisc(l, false).unwrap();
    a.net.lock().allmulti(l, false).unwrap();
    a.net.lock().del_multi(l, group).unwrap();
    assert_eq!(has("epair0a"), (0, 0, false));
    assert_eq!(has("epair1a"), (0, 0, false));
}

#[test]
fn it_can_do_what_all_its_ports_can() {
    let _one = alone();
    let (a, _b) = bundle(2);
    let on = |n: &str| get(&a, n, |i| i.capenable);
    let all = on("lagg0");
    assert_ne!(all & ifcap::TXCSUM, 0);
    let p = index(&a, "epair1a");
    a.net.lock().set_caps(p, all & !ifcap::TXCSUM);
    for n in ["lagg0", "epair0a", "epair1a"] {
        assert_eq!(on(n), all & !ifcap::TXCSUM, "{n}");
    }
    let l = index(&a, "lagg0");
    a.net.lock().set_caps(l, all);
    for n in ["lagg0", "epair0a", "epair1a"] {
        assert_eq!(on(n), all, "{n}");
    }
}

#[test]
fn a_port_that_leaves_is_forgotten() {
    let _one = alone();
    let (a, b) = bundle(3);
    send(&a, "lagg0", &b).unwrap();
    let ports = || {
        let l = lagg(&a, "lagg0").port_infos();
        l.into_iter().map(|i| i.name).collect::<Vec<_>>()
    };
    // To another VNET, with nothing held of it.
    let l = index(&a, "lagg0");
    a.net.lock().promisc(l, true).unwrap();
    clone::vmove(&a, b"epair0a", &b).unwrap();
    assert_eq!(ports(), ["epair1a", "epair2a"]);
    get(&b, "epair0a", |i| {
        assert_eq!((i.ty, i.pcount), (IFT_ETHER, 0));
        assert!(i.lagg.is_none());
    });
    assert_eq!(address(&a, "lagg0"), [2, 0, 0, 0, 1, 1]);
    clone::destroy(&a, b"epair2a").unwrap();
    assert_eq!(ports(), ["epair1a"]);
    // What it sent stays counted.
    send(&a, "lagg0", &b).unwrap();
    assert_eq!(get(&a, "lagg0", |i| i.counters().opackets), 2);
}

#[test]
fn it_may_be_in_another_vnet_than_its_ports() {
    let _one = alone();
    let (a, b) = bundle(2);
    let c = Vnet::new(0);
    clone::vmove(&a, b"lagg0", &c).unwrap();
    assert!(is_up(&a, "epair0a"));
    up(&c, "lagg0");
    send(&c, "lagg0", &b).unwrap();
    assert_eq!(arrived(&b, 2), [1, 0]);
    make(&c, "vlan5", Some(params("lagg0", 5, 0))).unwrap();
    up(&c, "vlan5");
    make(&b, "vlan10", Some(params("epair0b", 5, 0))).unwrap();
    up(&b, "vlan10");
    send(&b, "vlan10", &a).unwrap();
    assert_eq!(received(&c, "vlan5"), 1);
    down(&c, "lagg0");
    assert!(!is_up(&a, "epair1a"));
    clone::destroy(&c, b"lagg0").unwrap();
    assert_eq!(get(&a, "epair1a", |i| i.ty), IFT_ETHER);
}

#[test]
fn lacp_uses_what_the_other_end_agrees_to() {
    let _one = alone();
    let (a, b) = bundle(3);
    let far = "lagg1";
    crate::set_clock(|| NOW.load(Ordering::Relaxed));
    make(&b, far, None).unwrap();
    for i in 0..3 {
        add(&b, far, &format!("epair{i}b")).unwrap();
    }
    up(&b, far);
    let (la, lb) = (lagg(&a, "lagg0"), lagg(&b, far));
    let group = crate::lacp::GROUP;
    let joined = |on: bool| {
        for i in 0..3 {
            let has = get(&a, &format!("epair{i}a"), |i| {
                i.maddrs.iter().any(|m| m.0 == group)
            });
            assert_eq!(has, on);
        }
    };
    joined(false);
    la.set_proto(Proto::Lacp);
    lb.set_proto(Proto::Lacp);
    joined(true);
    // Not until they agree.
    assert!(ready(&a).is_err());
    send(&a, "lagg0", &b).unwrap_err();
    assert_eq!(get(&b, far, |i| i.counters().imcasts), 0);
    let run = |n: u32| {
        for _ in 0..n {
            // Relaxed: one test at a time.
            NOW.fetch_add(1_000_000_000, Ordering::Relaxed);
            lagg::tick();
            for _ in 0..4 {
                while crate::netisr::drain(&a) + crate::netisr::drain(&b) > 0 {}
            }
        }
    };
    run(12);
    assert!(ready(&a).is_ok());
    assert_eq!(
        get(&a, "lagg0", |i| (i.link_state, i.baudrate)),
        (LINK_STATE_UP, 30_000_000_000)
    );
    let all = flag::ACTIVE | flag::COLLECTING | flag::DISTRIBUTING;
    let flags = |l: &Lagg| l.port_infos().iter().map(|i| i.flags).collect::<Vec<_>>();
    assert_eq!(
        (flags(&la), flags(&lb)),
        (alloc::vec![all; 3], alloc::vec![all; 3])
    );
    assert_eq!(la.lacp_info().partner_mac, address(&b, far));
    send(&a, "lagg0", &b).unwrap();
    // A link that goes, and a port that leaves.
    link(&a, "epair1a", LINK_STATE_DOWN);
    assert_eq!(flags(&la), [all, 0, all]);
    remove(&a, "lagg0", "epair2a").unwrap();
    assert_eq!(la.options().active, 1);
    // The first one's address was the system's: they agree anew.
    remove(&a, "lagg0", "epair0a").unwrap();
    assert_eq!(get(&a, "lagg0", |i| i.link_state), LINK_STATE_DOWN);
    link(&a, "epair1a", LINK_STATE_UP);
    run(40);
    assert_eq!(flags(&la), [all]);
    la.set_option(opt::LACP_FAST_TIMO, 0, 0).unwrap();
    assert_eq!(
        la.options().opts,
        opt::USE_NUMA | opt::LACP_STRICT | opt::LACP_FAST_TIMO
    );
    la.set_proto(Proto::Failover);
    assert_eq!(get(&a, "lagg0", |i| i.link_state), LINK_STATE_UP);
    assert_eq!(la.set_option(opt::LACP_STRICT, 0, 0), Err(Errno::EINVAL));
}

fn ready(v: &Vnet) -> Result<(), Errno> {
    get(v, "lagg0", |i| i.link.0.clone()).unwrap().ready()
}
