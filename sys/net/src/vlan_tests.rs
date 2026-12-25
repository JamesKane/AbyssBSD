// SPDX-License-Identifier: BSD-2-Clause
//! `vlan`: frames tagged and untagged between VNETs joined by an `epair`,
//! VLANs on VLANs and on a bridge, and what the two ends tell each other.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::Ordering;

use abi::errno::Errno;
use abi::net::{IFT_L2VLAN, LINK_STATE_DOWN, LINK_STATE_UNKNOWN, LINK_STATE_UP, ifcap, iff};
use mbuf::{Chain, Packet, flags};

use crate::clone::{self, Ctx};
use crate::ether::{self, Header, ty};
use crate::vlan::{self, Conf, Params, Tag, Vlan};
use crate::{Vnet, netisr};

pub(crate) fn ctx() -> Ctx {
    Ctx {
        now: 0,
        hostuuid: "6b0c3f6e-1111-2222-3333-444455556666".into(),
        jail: "0".into(),
        random: [7; 12],
    }
}

pub(crate) fn params(parent: &str, vid: u16, proto: u16) -> Params {
    Params {
        parent: parent.as_bytes().to_vec(),
        vid,
        proto,
    }
}

pub(crate) fn make(v: &Arc<Vnet>, name: &str, on: Option<Params>) -> Result<String, Errno> {
    clone::create_with(v, name.as_bytes(), on.as_ref(), &ctx())
}

pub(crate) fn up(v: &Vnet, name: &str) {
    let mut n = v.net.lock();
    let f = n.by_name(name.as_bytes()).unwrap().flags;
    n.set_flags(name.as_bytes(), f | iff::UP).unwrap();
}

pub(crate) fn index(v: &Vnet, name: &str) -> u16 {
    v.net.lock().by_name(name.as_bytes()).unwrap().index
}

pub(crate) fn get<R>(v: &Vnet, name: &str, f: impl FnOnce(&crate::ifnet::Ifnet) -> R) -> R {
    f(v.net.lock().by_name(name.as_bytes()).unwrap())
}

fn config(v: &Vnet, name: &str, parent: &str, vid: u16) -> Result<(), Errno> {
    let (i, p) = (index(v, name), index(v, parent));
    vlan::config(&mut v.net.lock(), i, p, vid, 0)
}

fn unconfig(v: &Vnet, name: &str) {
    let link = get(v, name, |i| i.link.0.clone().unwrap());
    let vlan: &Vlan = link.as_any().downcast_ref().unwrap();
    vlan.unconfig();
}

/// One test at a time: what the ends tell each other is done by whoever is
/// at it, which another test's thread could be.
static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn alone() -> std::sync::MutexGuard<'static, ()> {
    ONE.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// An `epair` with an end, up, in each of two VNETs.
fn wire() -> (Arc<Vnet>, Arc<Vnet>) {
    crate::init();
    let (a, b) = (Vnet::new(0), Vnet::new(0));
    clone::create(&a, b"epair", &ctx()).unwrap();
    clone::vmove(&a, b"epair0b", &b).unwrap();
    up(&a, "epair0a");
    up(&b, "epair0b");
    (a, b)
}

pub(crate) fn frame(dst: [u8; 6], ty: u16, data: &[u8]) -> Packet {
    let h = Header {
        dst,
        src: [2, 0, 0, 0, 0, 9],
        ty,
    };
    let mut b = h.bytes().to_vec();
    b.extend_from_slice(data);
    Packet {
        hdr: mbuf::PktHdr::default(),
        data: Chain::from_slice(&b).unwrap(),
    }
}

fn bytes(m: &Packet) -> Vec<u8> {
    let mut b = alloc::vec![0; m.len()];
    m.data.copy_out(0, &mut b);
    b
}

/// Sends a frame out of `name` of `v`, and lets `to` take what arrives.
pub(crate) fn send(v: &Arc<Vnet>, name: &str, to: &Arc<Vnet>) -> Result<(), Errno> {
    let (i, f, l) = get(v, name, |i| (i.index, i.flags, i.link.0.clone().unwrap()));
    let r = ether::output_frame(v, i, &l, f, None, frame([0xff; 6], 0x1234, &[1; 60]));
    while netisr::drain(to) > 0 {}
    r
}

pub(crate) fn received(v: &Vnet, name: &str) -> u64 {
    get(v, name, |i| i.stats.ipackets.get())
}

#[test]
fn one_is_made_three_ways() {
    let _one = alone();
    let (v, _w) = wire();
    assert_eq!(make(&v, "vlan", None).unwrap(), "vlan0");
    let (parent, ..) = get(&v, "vlan0", |i| vlan::of(i).unwrap().info());
    assert_eq!(parent, 0);
    get(&v, "vlan0", |i| {
        assert_eq!((i.ty, i.mtu, i.lladdr), (IFT_L2VLAN, 1500, Some([0; 6])));
        assert_eq!(i.flags, iff::BROADCAST | iff::MULTICAST);
        assert_eq!(i.link_state, LINK_STATE_UNKNOWN);
    });
    let on = Some(params("epair0a", 5, 0));
    assert_eq!(make(&v, "vlan7", on).unwrap(), "vlan7");
    let ll = get(&v, "epair0a", |i| i.lladdr);
    get(&v, "vlan7", |i| {
        assert_eq!((i.lladdr, i.link_state), (ll, LINK_STATE_UP));
        assert_ne!(i.flags & iff::RUNNING, 0);
        assert_eq!(vlan::of(i).unwrap().info().1, 5);
        assert_eq!(vlan::of(i).unwrap().info().2, ty::VLAN);
    });
    assert_eq!(make(&v, "epair0a.42", None).unwrap(), "epair0a.42");
    assert_eq!(make(&v, "vlan7.8", None).unwrap(), "vlan7.8");
    let of7 = get(&v, "vlan7.8", |i| vlan::of(i).unwrap().info());
    assert_eq!(of7, (index(&v, "vlan7"), 8, ty::VLAN));
}

#[test]
fn one_that_cannot_be_leaves_nothing() {
    let _one = alone();
    let (v, _w) = wire();
    let count = || v.net.lock().ifaces.len();
    let before = count();
    let on = |p, vid| Some(params(p, vid, 0));
    for (name, p, want) in [
        ("vlan", on("nonesuch", 5), Errno::ENXIO),
        ("vlan", on("lo0", 5), Errno::EPROTONOSUPPORT),
        ("vlan", on("epair0a", 0), Errno::EINVAL),
        ("vlan", on("epair0a", 4095), Errno::EINVAL),
        ("vlan", on("epair0a", 5000), Errno::EINVAL),
        ("epair0a.70000", None, Errno::EINVAL),
        ("epair0a.", None, Errno::EINVAL),
        ("epair0a.5x", None, Errno::EINVAL),
        ("nonesuch0.5", None, Errno::EINVAL),
        ("epair0a.5", on("lo0", 5), Errno::EINVAL),
    ] {
        assert_eq!(make(&v, name, p).unwrap_err(), want, "{name}");
        assert_eq!(count(), before);
    }
    make(&v, "vlan", on("epair0a", 5)).unwrap();
    assert_eq!(make(&v, "vlan", on("epair0a", 5)), Err(Errno::EEXIST));
    // Its unit was given back.
    assert_eq!(make(&v, "vlan", None).unwrap(), "vlan1");
}

#[test]
fn frames_go_by_their_vlan() {
    let _one = alone();
    let (a, b) = wire();
    make(&a, "vlan5", Some(params("epair0a", 5, 0))).unwrap();
    make(&b, "vlan5", Some(params("epair0b", 5, 0))).unwrap();
    make(&b, "vlan6", Some(params("epair0b", 6, 0))).unwrap();
    // Not while either is down.
    assert_eq!(send(&a, "vlan5", &b), Err(Errno::ENETDOWN));
    up(&a, "vlan5");
    let missed = || get(&b, "epair0b", |i| i.stats.noproto.get());
    send(&a, "vlan5", &b).unwrap();
    assert_eq!((received(&b, "vlan5"), missed()), (0, 1));
    up(&b, "vlan5");
    up(&b, "vlan6");
    send(&a, "vlan5", &b).unwrap();
    assert_eq!((received(&b, "vlan5"), received(&b, "vlan6")), (1, 0));
    // Another VLAN, and back.
    config(&a, "vlan5", "epair0a", 6).unwrap();
    send(&a, "vlan5", &b).unwrap();
    assert_eq!((received(&b, "vlan5"), received(&b, "vlan6")), (1, 1));
    config(&a, "vlan5", "epair0a", 7).unwrap();
    send(&a, "vlan5", &b).unwrap();
    assert_eq!(missed(), 2);
    get(&a, "vlan5", |i| {
        assert_eq!(i.stats.opackets.get(), 4);
        assert_eq!(i.stats.obytes.get(), 4 * 74);
    });
}

#[test]
fn a_vlan_may_be_on_a_vlan() {
    let _one = alone();
    let (a, b) = wire();
    for (v, e) in [(&a, "epair0a"), (&b, "epair0b")] {
        make(v, "vlan5", Some(params(e, 5, ty::QINQ))).unwrap();
        make(v, "vlan6", Some(params("vlan5", 6, ty::QINQ))).unwrap();
        make(v, "vlan6.42", None).unwrap();
        for n in ["vlan5", "vlan6", "vlan6.42"] {
            up(v, n);
        }
    }
    send(&a, "vlan6.42", &b).unwrap();
    for n in ["vlan5", "vlan6", "vlan6.42"] {
        assert_eq!(received(&b, n), 1, "{n}");
    }
    // One with VLANs on it stays; and none is on itself.
    assert_eq!(clone::destroy(&a, b"vlan5").unwrap_err(), Errno::EBUSY);
    unconfig(&a, "vlan5");
    assert_eq!(config(&a, "vlan5", "vlan6.42", 1), Err(Errno::EINVAL));
    assert_eq!(config(&a, "vlan5", "vlan5", 1), Err(Errno::EINVAL));
}

#[test]
fn a_taken_vlan_is_kept() {
    let _one = alone();
    let (v, _w) = wire();
    make(&v, "vlan0", Some(params("epair0a", 100, 0))).unwrap();
    make(&v, "vlan1", Some(params("epair0a", 101, 0))).unwrap();
    assert_eq!(config(&v, "vlan0", "epair0a", 101), Err(Errno::EEXIST));
    let vid = |n| get(&v, n, |i| vlan::of(i).unwrap().info().1);
    assert_eq!(vid("vlan0"), 100);
    config(&v, "vlan0", "epair0a", 100).unwrap();
    assert_eq!(config(&v, "vlan0", "vlan1", 5), Err(Errno::EBUSY));
}

#[test]
fn the_parent_receives_what_its_vlans_want() {
    let _one = alone();
    let (v, _w) = wire();
    let group = [1, 0, 0x5e, 0, 0, 9];
    make(&v, "vlan5", None).unwrap();
    let i = index(&v, "vlan5");
    v.net.lock().add_multi(i, group, false).unwrap();
    config(&v, "vlan5", "epair0a", 5).unwrap();
    make(&v, "vlan5.6", None).unwrap();
    let parent = |f: u32| get(&v, "epair0a", |i| i.flags & f != 0);
    let joined = |g| get(&v, "epair0a", |i| i.maddrs.iter().any(|m| m.0 == g));
    assert!(joined(group) && !parent(iff::PROMISC));
    let q = index(&v, "vlan5.6");
    v.net.lock().promisc(q, true).unwrap();
    v.net.lock().allmulti(q, true).unwrap();
    v.net.lock().add_multi(q, [3; 6], false).unwrap();
    assert!(parent(iff::PROMISC) && parent(iff::ALLMULTI) && joined([3; 6]));
    v.net.lock().promisc(q, false).unwrap();
    assert!(!parent(iff::PROMISC) && parent(iff::ALLMULTI));
    clone::destroy(&v, b"vlan5.6").unwrap();
    assert!(!parent(iff::ALLMULTI) && !joined([3; 6]) && joined(group));
    unconfig(&v, "vlan5");
    assert!(!joined(group));
    assert!(get(&v, "epair0a", |i| i.trunk.is_none()));
}

#[test]
fn a_vlan_follows_its_parent() {
    let _one = alone();
    let (v, w) = wire();
    make(&v, "vlan5", Some(params("epair0a", 5, 0))).unwrap();
    // In a jail, with the parent outside.
    clone::vmove(&v, b"vlan5", &w).unwrap();
    let ll = [2, 0, 0, 0, 0, 1];
    v.net.lock().set_lladdr(b"epair0a", ll).unwrap();
    assert_eq!(get(&w, "vlan5", |i| i.lladdr), Some(ll));
    let p = index(&v, "epair0a");
    v.net.lock().link_state_change(p, LINK_STATE_DOWN);
    assert_eq!(get(&w, "vlan5", |i| i.link_state), LINK_STATE_DOWN);
    let i = index(&w, "vlan5");
    w.net.lock().promisc(i, true).unwrap();
    assert_ne!(get(&v, "epair0a", |i| i.flags & iff::PROMISC), 0);
    // Its parent goes elsewhere: it has none.
    clone::vmove(&v, b"epair0a", &w).unwrap();
    get(&w, "vlan5", |i| {
        assert_eq!(vlan::of(i).unwrap().info().0, 0);
        assert_eq!((i.mtu, i.link_state), (1500, LINK_STATE_UNKNOWN));
        assert_eq!(i.flags & iff::RUNNING, 0);
    });
    assert!(get(&w, "epair0a", |i| i.trunk.is_none()));
    clone::destroy(&w, b"vlan5").unwrap();
}

#[test]
fn a_vlan_goes_from_a_jail_that_ends() {
    let _one = alone();
    let (v, w) = wire();
    make(&v, "vlan5", Some(params("epair0a", 5, 0))).unwrap();
    clone::vmove(&v, b"vlan5", &w).unwrap();
    clone::shutdown(&w);
    assert_eq!(get(&v, "vlan5", |i| vlan::of(i).unwrap().info().1), 5);
    clone::shutdown(&v);
    assert!(v.net.lock().ifaces.is_empty());
}

/// The lower one is met first, which a request could not destroy.
#[test]
fn a_jail_ends_with_vlans_on_vlans() {
    let _one = alone();
    let (v, _w) = wire();
    make(&v, "vlan7", None).unwrap();
    let e = clone::create(&v, b"epair", &ctx()).unwrap();
    config(&v, "vlan7", &e, 7).unwrap();
    make(&v, "vlan8", Some(params("vlan7", 8, 0))).unwrap();
    assert_eq!(clone::destroy(&v, b"vlan7").unwrap_err(), Errno::EBUSY);
    let links = ["vlan7", "vlan8"].map(|n| get(&v, n, |i| i.link.0.clone().unwrap()));
    clone::shutdown(&v);
    assert!(v.net.lock().ifaces.is_empty());
    for l in links {
        let vlan: &Vlan = l.as_any().downcast_ref().unwrap();
        assert_eq!(vlan.info().0, 0);
    }
}

#[test]
fn the_mtu_is_at_most_the_parents() {
    let _one = alone();
    let (v, _w) = wire();
    make(&v, "vlan5", None).unwrap();
    let set = |n: &str, m| v.net.lock().set_mtu(n.as_bytes(), m);
    assert_eq!(set("vlan5", 1400), Err(Errno::EINVAL));
    config(&v, "vlan5", "epair0a", 5).unwrap();
    assert_eq!(set("vlan5", 1501), Err(Errno::EINVAL));
    set("vlan5", 1500).unwrap();
    set("epair0a", 9000).unwrap();
    set("vlan5", 9000).unwrap();
    // A parent that sends no longer frames leaves room for the tag.
    let p = index(&v, "epair0a");
    v.net.lock().set_caps(p, 0);
    make(&v, "vlan6", Some(params("epair0a", 6, 0))).unwrap();
    assert_eq!(get(&v, "vlan6", |i| i.mtu), 8996);
    assert_eq!(set("vlan6", 8997), Err(Errno::EINVAL));
}

#[test]
fn capabilities_are_the_parents_for_tagged_frames() {
    let _one = alone();
    let (v, _w) = wire();
    let p = index(&v, "epair0a");
    make(&v, "vlan5", Some(params("epair0a", 5, 0))).unwrap();
    let caps = || get(&v, "vlan5", |i| (i.capabilities, i.capenable));
    assert_eq!(caps(), (0, 0));
    let all = get(&v, "epair0a", |i| i.capabilities) | ifcap::VLAN_HWCSUM;
    v.net.lock().with_index(p, |i| i.capabilities = all);
    v.net.lock().set_caps(p, all);
    let sums = ifcap::HWCSUM | ifcap::HWCSUM_IPV6;
    assert_eq!(caps(), (sums, sums));
    let i = index(&v, "vlan5");
    v.net.lock().set_caps(i, ifcap::RXCSUM);
    assert_eq!(caps(), (sums, ifcap::RXCSUM));
    // What its user turned off stays so.
    v.net.lock().set_caps(p, all & !ifcap::RXCSUM);
    assert_eq!(caps(), (sums, 0));
    v.net.lock().set_caps(p, all);
    assert_eq!(caps(), (sums, ifcap::RXCSUM));
}

#[test]
fn a_bridge_has_vlans() {
    let _one = alone();
    let (a, b) = wire();
    let br = clone::create(&b, b"bridge", &ctx()).unwrap();
    let bridge = get(&b, &br, |i| crate::bridge::of(i).unwrap().arc().unwrap());
    bridge.add(&b, &mut b.net.lock(), b"epair0b").unwrap();
    up(&b, &br);
    make(&b, "vlan5", Some(params(&br, 5, 0))).unwrap();
    up(&b, "vlan5");
    make(&a, "vlan5", Some(params("epair0a", 5, 0))).unwrap();
    up(&a, "vlan5");
    // It is the host's, not another member.
    let add = bridge.add(&b, &mut b.net.lock(), b"vlan5");
    assert_eq!(add, Err(Errno::EINVAL));
    send(&a, "vlan5", &b).unwrap();
    assert_eq!(received(&b, "vlan5"), 1);
    // To its address alone, too.
    let to = get(&b, "vlan5", |i| i.lladdr.unwrap());
    let (i, f, l) = get(&a, "vlan5", |i| {
        (i.index, i.flags, i.link.0.clone().unwrap())
    });
    let m = frame(to, 0x1234, &[1; 60]);
    ether::output_frame(&a, i, &l, f, None, m).unwrap();
    while netisr::drain(&b) > 0 {}
    assert_eq!(received(&b, "vlan5"), 2);
    // And back, by what the bridge learned or to all.
    send(&b, "vlan5", &a).unwrap();
    assert_eq!(received(&a, "vlan5"), 1);
}

#[test]
fn a_tag_is_the_devices_or_in_the_frame() {
    let conf = Conf::default();
    let tag = Tag {
        vid: 42,
        proto: ty::VLAN,
        pcp: 3,
    };
    let hw = ifcap::VLAN_HWTAGGING;
    let ether = abi::net::IFT_ETHER;
    let mut m = frame([1; 6], ty::IP, &[9; 4]);
    vlan::tag_frame(&conf, &mut m, tag, ether, hw).unwrap();
    assert_eq!((m.hdr.vlan_tag, m.len()), (0x602a, 18));
    ether::insert_tag(&mut m).unwrap();
    assert_eq!(m.hdr.flags & flags::VLANTAG, 0);
    let b = bytes(&m);
    assert_eq!(b[12..], [0x81, 0, 0x60, 42, 8, 0, 9, 9, 9, 9]);
    // An 802.1ad one no device inserts; padded, if that is asked for; with
    // the priority the packet has.
    conf.soft_pad.store(1, Ordering::Relaxed);
    conf.mtag_pcp.store(1, Ordering::Relaxed);
    let mut m = frame([1; 6], ty::IP, &[9; 4]);
    m.hdr.pcp_out = 7;
    let qinq = Tag {
        proto: ty::QINQ,
        ..tag
    };
    vlan::tag_frame(&conf, &mut m, qinq, ether, hw).unwrap();
    let b = bytes(&m);
    assert_eq!(b[12..18], [0x88, 0xa8, 0xc0, 42, 8, 0]);
    assert_eq!(b.len(), 64);
}
