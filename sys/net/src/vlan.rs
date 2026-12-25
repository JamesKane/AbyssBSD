// SPDX-License-Identifier: BSD-2-Clause
//! `vlan`: an interface that is one 802.1Q VLAN of another, its parent
//! (docs/NET-INTERFACES.md). What it sends goes out of the parent with its
//! tag on; a tagged frame the parent receives comes in on the interface
//! that has its VLAN, the tag off. The parent may be a `vlan` too (802.1ad,
//! "Q-in-Q"), or a bridge.
//!
//! A [`Vlan`] is its interface's device ([`Link`]). The parent's interface
//! has the [`Trunk`] of the VLANs on it, which the packet paths see in the
//! VNET's view. The two may be in different VNETs, whose locks are never
//! held together: what one end tells the other is a [`Job`], done as the
//! lock it was noticed under is let go.
//!
//! Behavior reference: sys/net/if_vlan.c, sys/net/if_ethersubr.c
//! (`ether_8021q_frame`), sys/net/if_vlan_var.h.

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::any::Any;
use core::sync::atomic::{AtomicI32, Ordering};

use abi::errno::Errno;
use abi::net::{IFT_BRIDGE, IFT_ETHER, IFT_L2VLAN, LINK_STATE_UNKNOWN, ifcap, iff, nd6_iff};
use mbuf::{NoBufs, Packet, csum, flags};
use sync::SpinLock;

use crate::bpf::{Tap, Way};
use crate::clone::{self, Ctx, ETHERMTU};
use crate::ether::{self, HDR_LEN, VLAN_ENCAP_LEN};
use crate::ifnet::{Ifnet, Net, Stats};
use crate::link::{Link, LinkRef, Media};
use crate::netisr::Proto;
use crate::{Family, Vnet};

/// The cloner's name (`vlanname`).
pub const NAME: &str = "vlan";
/// `IF_DUNIT_NONE`: the unit of one named after its parent (`em0.5`).
const NO_UNIT: i32 = -1;
/// `VLAN_IFFLAGS`: what a parent must be able to do.
const IFFLAGS: u32 = iff::BROADCAST | iff::MULTICAST;
/// `ETHERMIN`: the least data an Ethernet frame has.
const ETHERMIN: usize = 46;
/// `VLAN_PCP_MAX`.
pub const PCP_MAX: u8 = 7;

/// A VNET's `net.link.vlan` settings.
#[derive(Debug, Default)]
pub struct Conf {
    /// Short frames are padded before they are tagged (`soft_pad`).
    pub soft_pad: AtomicI32,
    /// A packet keeps the priority it came with, and may be given one to
    /// leave with (`vlan_mtag_pcp`).
    pub mtag_pcp: AtomicI32,
}

impl Conf {
    // Relaxed, both: settings.
    fn pads(&self) -> bool {
        self.soft_pad.load(Ordering::Relaxed) != 0
    }

    pub(crate) fn keeps_pcp(&self) -> bool {
        self.mtag_pcp.load(Ordering::Relaxed) != 0
    }
}

/// What a new `vlan` is to be (`struct vlanreq`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Params {
    pub parent: Vec<u8>,
    pub vid: u16,
    /// Its EtherType, 0 for 802.1Q's.
    pub proto: u16,
}

/// The VLANs of a parent (`struct ifvlantrunk`), as they are at one moment:
/// a change makes another.
#[derive(Clone, Debug, Default)]
pub struct Trunk(Vec<(u16, Arc<Vlan>)>);

impl Trunk {
    fn get(&self, vid: u16) -> Option<&Arc<Vlan>> {
        let at = self.0.binary_search_by_key(&vid, |x| x.0).ok()?;
        self.0.get(at).map(|x| &x.1)
    }

    fn has(&self, v: &Vlan) -> bool {
        self.0.iter().any(|x| core::ptr::eq(Arc::as_ptr(&x.1), v))
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &Arc<Vlan>> {
        self.0.iter().map(|x| &x.1)
    }

    /// With `v` as VLAN `vid`, and as no other; `None` if another has it.
    fn with(&self, vid: u16, v: &Arc<Vlan>) -> Option<Self> {
        let mut t = self.without(v);
        let at = t.0.binary_search_by_key(&vid, |x| x.0).err()?;
        t.0.insert(at, (vid, Arc::clone(v)));
        Some(t)
    }

    fn without(&self, v: &Vlan) -> Self {
        let others = self.0.iter();
        Self(
            others
                .filter(|x| !core::ptr::eq(Arc::as_ptr(&x.1), v))
                .cloned()
                .collect(),
        )
    }

    fn or_none(self) -> Option<Arc<Self>> {
        (!self.0.is_empty()).then(|| Arc::new(self))
    }
}

/// Where an interface is: its VNET, and its index there.
type Place = (Weak<Vnet>, u16);

fn same(a: &Place, b: &Place) -> bool {
    a.1 == b.1 && Weak::ptr_eq(&a.0, &b.0)
}

/// What a `vlan` has of its parent on its interface's behalf (`ifv_pflags`,
/// `vlan_mc_listhead`): each is let go once.
#[derive(Debug, Default)]
struct Held {
    promisc: bool,
    allmulti: bool,
    groups: Vec<[u8; 6]>,
}

#[derive(Debug)]
struct State {
    home: Place,
    parent: Option<Place>,
    vid: u16,
    proto: u16,
    pcp: u8,
    /// How much less than the parent's its MTU is (`ifv_mtufudge`).
    fudge: u32,
    /// The capabilities its user wants (`ifv_capenable`).
    want: u32,
    /// Changed only under the parent's lock.
    held: Held,
}

/// A `vlan` interface's device (`struct ifvlan`).
pub struct Vlan {
    me: Weak<Vlan>,
    stats: Arc<Stats>,
    tap: Arc<Tap>,
    /// Innermost: nothing is locked under it.
    st: SpinLock<State>,
}

impl core::fmt::Debug for Vlan {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Vlan")
            .field("vid", &self.st.lock().vid)
            .finish_non_exhaustive()
    }
}

/// A tag to put on a frame (`struct ether_8021q_tag`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Tag {
    pub vid: u16,
    pub proto: u16,
    pub pcp: u8,
}

/// `ether_8021q_frame`: puts `tag` on frame `m`, leaving to the device what
/// its interface, of type `ty` with capabilities `caps`, does itself. The
/// priority the packet came with, or was given, goes before the tag's.
///
/// # Errors
///
/// `NoBufs` without buffers.
pub(crate) fn tag_frame(
    conf: &Conf,
    m: &mut Packet,
    tag: Tag,
    ty: u8,
    caps: u32,
) -> Result<(), NoBufs> {
    if conf.pads() && ty == IFT_ETHER {
        let short = (ETHERMIN + HDR_LEN).saturating_sub(m.len());
        m.data
            .extend_from_slice(&[0; ETHERMIN + HDR_LEN][..short])?;
    }
    let mut pcp = u16::from(tag.pcp);
    if m.hdr.flags & flags::VLANTAG != 0 {
        pcp = m.hdr.vlan_tag >> 13;
    }
    if m.hdr.pcp_out != 0 && conf.keeps_pcp() {
        pcp = u16::from(m.hdr.pcp_out - 1);
    }
    // `EVL_MAKETAG`.
    let t = (pcp & 7) << 13 | tag.vid & 0xfff;
    if caps & ifcap::VLAN_HWTAGGING != 0 && tag.proto == ether::ty::VLAN {
        m.hdr.vlan_tag = t;
        m.hdr.flags |= flags::VLANTAG;
        return Ok(());
    }
    ether::vlan_encap(m, t, tag.proto)?;
    m.hdr.flags &= !flags::VLANTAG;
    Ok(())
}

/// Whether an interface with flags `f` is up and running (`UP_AND_RUNNING`).
const fn runs(f: u32) -> bool {
    f & (iff::UP | iff::RUNNING) == iff::UP | iff::RUNNING
}

impl Vlan {
    pub(crate) fn arc(&self) -> Option<Arc<Self>> {
        self.me.upgrade()
    }

    fn home(&self) -> (Option<Arc<Vnet>>, u16) {
        let st = self.st.lock();
        (st.home.0.upgrade(), st.home.1)
    }

    fn parent(&self) -> Option<(Arc<Vnet>, u16)> {
        let st = self.st.lock();
        let (v, i) = st.parent.as_ref()?;
        Some((v.upgrade()?, *i))
    }

    /// Its parent's index, 0 for none, its VLAN and its EtherType, as
    /// `vlan_clone_dump_nl` tells them.
    #[must_use]
    pub fn info(&self) -> (u16, u16, u16) {
        let st = self.st.lock();
        (st.parent.as_ref().map_or(0, |p| p.1), st.vid, st.proto)
    }

    /// Its parent's name, its VLAN and EtherType (`SIOCGETVLAN`); `None`
    /// without a parent. `n` is where both are.
    #[must_use]
    pub fn params(&self, n: &Net) -> Option<Params> {
        let (parent, vid, proto) = self.info();
        let p = n.by_index(parent)?;
        Some(Params {
            parent: p.name.as_bytes().to_vec(),
            vid,
            proto,
        })
    }

    /// The priority of its frames (`ifv_pcp`).
    #[must_use]
    pub fn pcp(&self) -> u8 {
        self.st.lock().pcp
    }

    pub fn set_pcp(&self, pcp: u8) {
        self.st.lock().pcp = pcp & PCP_MAX;
    }

    /// `f` on its interface in `n`, if it is there.
    fn iface<R>(&self, n: &mut Net, index: u16, f: impl FnOnce(&mut Net) -> R) -> Option<R> {
        n.by_index(index)
            .and_then(of)
            .is_some_and(|v| core::ptr::eq(v, self))
            .then(|| f(n))
    }

    /// `f` on its interface, wherever that is.
    fn at_home(&self, f: impl FnOnce(&mut Net, u16)) {
        if let (Some(v), index) = self.home() {
            let mut n = v.net.lock();
            let n = &mut *n;
            let _ = self.iface(n, index, |n| f(n, index));
        }
    }

    /// `vlan_setflags` and `vlan_setmulti`: the parent receives what this
    /// interface is to, by references that are taken and let go as that
    /// changes.
    fn tell_parent(&self) {
        let (Some(v), index) = self.home() else {
            return;
        };
        let now = {
            let n = v.net.lock();
            let i = n.by_index(index);
            i.filter(|i| of(i).is_some_and(|v| core::ptr::eq(v, self)))
                .map(|i| Held {
                    promisc: i.flags & iff::PROMISC != 0,
                    allmulti: i.flags & iff::ALLMULTI != 0,
                    groups: i.maddrs.iter().map(|m| m.0).collect(),
                })
        };
        let (Some(now), Some((pv, pi))) = (now, self.parent()) else {
            return;
        };
        let mut p = pv.net.lock();
        // Its parent still, now that nothing changes that?
        let on = p.by_index(pi).and_then(|i| i.trunk.as_ref());
        if !on.is_some_and(|t| t.has(self)) {
            return;
        }
        self.hold(&mut p, pi, now);
    }

    /// Takes what `now` has and what it holds of parent `pi` has not, and
    /// lets go of the rest.
    fn hold(&self, p: &mut Net, pi: u16, mut now: Held) {
        let had = core::mem::take(&mut self.st.lock().held);
        if now.promisc != had.promisc && p.promisc(pi, now.promisc).is_err() {
            now.promisc = had.promisc;
        }
        if now.allmulti != had.allmulti && p.allmulti(pi, now.allmulti).is_err() {
            now.allmulti = had.allmulti;
        }
        for g in had.groups.iter().filter(|g| !now.groups.contains(g)) {
            let _ = p.del_multi(pi, *g);
        }
        now.groups
            .retain(|g| had.groups.contains(g) || p.add_multi(pi, *g, false).is_ok());
        self.st.lock().held = now;
    }

    /// `vlan_unconfig`: it has no parent any more. Holding no lock.
    pub fn unconfig(&self) {
        let was = self.st.lock().parent.clone();
        if let Some(p) = was {
            self.leave(&p);
        }
    }

    /// Leaves parent `was`, if that is its parent still.
    fn leave(&self, was: &Place) {
        // Under its parent's lock, so that it is not made this one's again
        // meanwhile; a VNET that is gone took its interfaces along.
        let left = |p: Option<&mut Net>| {
            let held = {
                let mut st = self.st.lock();
                if !st.parent.as_ref().is_some_and(|x| same(x, was)) {
                    return false;
                }
                st.parent = None;
                if p.is_none() {
                    st.held = Held::default();
                }
                p.is_some()
            };
            if let Some(p) = p.filter(|_| held) {
                let on = p.by_index(was.1).and_then(|i| i.trunk.clone());
                if let Some(t) = on.filter(|t| t.has(self)) {
                    self.hold(p, was.1, Held::default());
                    p.with_index(was.1, |i| i.trunk = t.without(self).or_none());
                } else {
                    // The parent left with all that was held of it.
                    self.st.lock().held = Held::default();
                }
            }
            true
        };
        let left = match was.0.upgrade() {
            Some(v) => {
                let mut n = v.net.lock();
                left(Some(&mut n))
            }
            None => left(None),
        };
        if !left {
            return;
        }
        self.at_home(|n, index| {
            if self.st.lock().parent.is_some() {
                return;
            }
            n.force_mtu(index, ETHERMTU);
            n.with_index(index, |i| {
                i.link_state = LINK_STATE_UNKNOWN;
                i.flags &= !iff::RUNNING;
            });
        });
    }

    /// `vlan_capabilities`: what the parent does for tagged frames too, and
    /// its user wants, this interface does.
    fn capabilities(&self) {
        let Some((pv, pi)) = self.parent() else {
            return;
        };
        let p = {
            let n = pv.net.lock();
            n.by_index(pi)
                .map(|p| (p.capabilities, p.capenable, p.hwassist))
        };
        let Some((has, on, assist)) = p else {
            return;
        };
        let want = self.st.lock().want;
        let (cap, ena, assist) = offloads(has, on, assist, want);
        self.at_home(|n, index| {
            let same = n
                .by_index(index)
                .is_some_and(|i| (i.capabilities, i.capenable, i.hwassist) == (cap, ena, assist));
            if !same {
                n.with_index(index, |i| {
                    (i.capabilities, i.capenable, i.hwassist) = (cap, ena, assist);
                });
                n.tell_vlans(index, Job::Caps);
            }
        });
    }
}

/// [`Vlan::capabilities`], from the parent's (`has`, those that are `on`,
/// and the checksums it computes): the capabilities, those on, and the
/// checksums.
fn offloads(has: u32, on: u32, assist: u32, want: u32) -> (u32, u32, u32) {
    const SUMS: u32 = ifcap::HWCSUM | ifcap::HWCSUM_IPV6;
    /// Passed on as they are.
    const SAME: u32 = ifcap::LINKSTATE | ifcap::MEXTPG;
    const IPV4: u32 = csum::IP | csum::IP_TCP | csum::IP_UDP;
    const IPV6: u32 = csum::IP6_TCP | csum::IP6_UDP;
    let (mut cap, mut ena, mut hw) = (0, 0, 0);
    if has & ifcap::VLAN_HWCSUM != 0 {
        cap |= has & (SUMS | ifcap::LRO);
    }
    if on & ifcap::VLAN_HWCSUM != 0 {
        // A device that computes checksums must insert the tag itself.
        if on & ifcap::VLAN_HWTAGGING != 0 {
            ena |= on & want & SUMS;
            if ena & ifcap::TXCSUM != 0 {
                hw |= assist & IPV4;
            }
            if ena & ifcap::TXCSUM_IPV6 != 0 {
                hw |= assist & IPV6;
            }
        }
        ena |= on & want & ifcap::LRO;
    }
    if has & ifcap::VLAN_HWTSO != 0 {
        cap |= has & ifcap::TSO;
    }
    if on & ifcap::VLAN_HWTSO != 0 {
        ena |= on & want & ifcap::TSO;
        if ena & ifcap::TSO != 0 {
            hw |= assist & (csum::IP_TSO | csum::IP6_TSO);
        }
    }
    (cap | has & SAME, ena | on & want & SAME, hw)
}

impl Link for Vlan {
    /// `vlan_transmit`: out of the parent, straight to its device, tagged.
    fn transmit(
        &self,
        _vnet: &Arc<Vnet>,
        _index: u16,
        _family: Option<Family>,
        mut m: Packet,
    ) -> Result<(), NoBufs> {
        let tag = {
            let st = self.st.lock();
            Tag {
                vid: st.vid,
                proto: st.proto,
                pcp: st.pcp,
            }
        };
        let failed = || {
            self.stats.oerrors.add(1);
            NoBufs
        };
        let (pv, pi) = self.parent().ok_or_else(failed)?;
        let len = m.len() as u64;
        let mcast = m.hdr.flags & (flags::BCAST | flags::MCAST) != 0;
        self.tap.mtap(&m, Way::Out);
        // VLANs on VLANs, however many, are not to end the stack.
        if crate::is_stack_ending() {
            return Err(failed());
        }
        let section = crate::view::enter();
        let p = pv.net.view(&section).by_index(pi);
        let p = p.filter(|p| runs(p.flags)).ok_or_else(failed)?;
        let link = p.link.0.as_ref().ok_or_else(failed)?;
        if tag_frame(&pv.vlan, &mut m, tag, p.ty, p.capenable).is_err() {
            self.stats.oerrors.add(1);
            return Ok(());
        }
        link.transmit(&pv, pi, None, m).map_err(|_| failed())?;
        self.stats.opackets.add(1);
        self.stats.obytes.add(len);
        if mcast {
            self.stats.omcasts.add(1);
        }
        Ok(())
    }

    /// The parent's, of which only the present one can be had.
    fn media(&self) -> Option<Media> {
        let (pv, pi) = self.parent()?;
        let section = crate::view::enter();
        let p = pv.net.view(&section).by_index(pi)?;
        let m = p.link.0.as_ref()?.media()?;
        Some(Media {
            supported: m.current,
            ..m
        })
    }

    fn moved(&self, vnet: &Arc<Vnet>, index: u16) {
        self.st.lock().home = (Arc::downgrade(vnet), index);
    }

    fn caps_changed(&self, capenable: u32) {
        self.st.lock().want = capenable;
    }

    /// `ENETDOWN` with no parent that is up and running.
    fn ready(&self) -> Result<(), Errno> {
        let up = self.parent().is_some_and(|(pv, pi)| {
            let section = crate::view::enter();
            let p = pv.net.view(&section).by_index(pi);
            p.is_some_and(|p| runs(p.flags))
        });
        if up {
            return Ok(());
        }
        self.stats.oerrors.add(1);
        Err(Errno::ENETDOWN)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// The device of interface `i`, if it is a `vlan`.
#[must_use]
pub fn of(i: &Ifnet) -> Option<&Vlan> {
    if i.ty != IFT_L2VLAN {
        return None;
    }
    let l = i.link.0.as_ref()?;
    l.as_any().downcast_ref::<Vlan>()
}

/// `vlan_input`: frame `m`, whose tag is in its header, arrived on an
/// interface of `vnet` with VLANs `trunk` and counters `stats`.
pub(crate) fn input(vnet: &Arc<Vnet>, trunk: &Trunk, stats: &Stats, mut m: Packet) {
    let tag = m.hdr.vlan_tag;
    m.hdr.flags &= !(flags::VLANTAG | flags::PROMISC);
    let v = trunk.get(tag & 0xfff);
    let Some((v, (Some(home), index))) = v.map(|v| (v, v.home())) else {
        stats.noproto.add(1);
        return;
    };
    {
        let section = crate::view::enter();
        let i = home.net.view(&section).by_index(index);
        if !i.is_some_and(|i| runs(i.flags)) {
            stats.noproto.add(1);
            return;
        }
    }
    if vnet.vlan.keeps_pcp() {
        m.hdr.pcp_in = u8::try_from(tag >> 13).unwrap_or(0) + 1;
    }
    m.hdr.rcvif = index;
    m.hdr.vnet = home.id;
    v.stats.ipackets.add(1);
    v.stats.ibytes.add(m.len() as u64);
    if crate::is_stack_low() {
        if home.netisr.queue(Proto::Ether, m).is_err() {
            v.stats.iqdrops.add(1);
        }
        return;
    }
    ether::input(&home, m);
}

/// The interface and VLAN that `name` is of, if it is `<interface>.<digits>`
/// (`vlan_clone_match_ethervid`).
fn subinterface(n: &Net, name: &[u8]) -> Option<(u16, u16)> {
    let dot = name.iter().rposition(|&c| c == b'.')?;
    let digits = &name[dot + 1..];
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let p = n.by_name(&name[..dot])?;
    let vid = digits.iter().fold(0u16, |v, c| {
        v.saturating_mul(10).saturating_add(u16::from(c - b'0'))
    });
    Some((p.index, vid))
}

/// Whether the cloner makes interfaces of name `name` in `vnet`
/// (`vlan_clone_match`).
#[must_use]
pub fn is_name(vnet: &Vnet, name: &[u8]) -> bool {
    clone::matches(NAME, name) || subinterface(&vnet.net.lock(), name).is_some()
}

/// `vlan_clone_create`: a `vlan` by the name `name`, the VLAN that `params`
/// says, or that the name does, or none yet.
///
/// # Errors
///
/// `ENXIO` for no such parent, `EINVAL` if the name is of another than
/// `params`, [`config`]'s, and a unit's.
pub(crate) fn create(
    vnet: &Arc<Vnet>,
    name: &[u8],
    params: Option<&Params>,
    ctx: &Ctx,
) -> Result<String, Errno> {
    let mut on = None;
    if let Some(p) = params {
        let i = vnet.net.lock().by_name(&p.parent).map(|i| i.index);
        on = Some((i.ok_or(Errno::ENXIO)?, p.vid));
    }
    let proto = params.map_or(0, |p| p.proto);
    let text = core::str::from_utf8(name).map_err(|_| Errno::EINVAL)?;
    let (name, unit) = match clone::name2unit(name) {
        Ok(unit) => {
            let u = clone::unit(vnet, NAME, unit)?;
            let whole = unit.map_or_else(|| alloc::format!("{text}{u}"), |_| String::from(text));
            (whole, u)
        }
        Err(_) => {
            let of = subinterface(&vnet.net.lock(), name).ok_or(Errno::ENXIO)?;
            if on.is_some_and(|(p, _)| p != of.0) {
                return Err(Errno::EINVAL);
            }
            on = Some(of);
            (String::from(text), NO_UNIT)
        }
    };
    let mut n = vnet.net.lock();
    let index = n.next_index();
    let v = Arc::new_cyclic(|me| Vlan {
        me: me.clone(),
        stats: Arc::new(Stats::default()),
        tap: Tap::ether(),
        st: SpinLock::new(State {
            home: (Arc::downgrade(vnet), index),
            parent: None,
            vid: 0,
            proto: 0,
            pcp: 0,
            fudge: 0,
            want: !0,
            held: Held::default(),
        }),
    });
    n.attach(ifnet(name.clone(), unit, index, vnet.id, ctx.now, v));
    let Some((parent, vid)) = on else {
        return Ok(name);
    };
    if let Err(e) = config(&mut n, index, parent, vid, proto) {
        let gone = n.detach(index);
        drop(n);
        if let Some(i) = gone {
            clone::untap(&i);
        }
        Net::free_index(index);
        if unit != NO_UNIT {
            vnet.free_unit(NAME, unit);
        }
        return Err(e);
    }
    Ok(name)
}

fn ifnet(name: String, unit: i32, index: u16, home: u32, now: i64, v: Arc<Vlan>) -> Ifnet {
    Ifnet {
        index,
        name,
        dname: NAME,
        dunit: unit,
        home,
        fib: 0,
        flags: IFFLAGS,
        mtu: ETHERMTU,
        metric: 0,
        ty: IFT_L2VLAN,
        link_state: LINK_STATE_UNKNOWN,
        capabilities: 0,
        capenable: 0,
        hwassist: 0,
        nd6_flags: nd6_iff::PERFORMNUD | nd6_iff::IFDISABLED | nd6_iff::AUTO_LINKLOCAL,
        nd: crate::ifnet::NdInfo::DEFAULT,
        description: None,
        groups: alloc::vec![String::from(NAME)],
        addrs: Vec::new(),
        epoch: now,
        lastchange: (now, 0),
        stats: Arc::clone(&v.stats),
        lladdr: Some([0; 6]),
        baudrate: 0,
        bpf: Some(Arc::clone(&v.tap)),
        pcount: 0,
        amcount: 0,
        maddrs: Vec::new(),
        pcp: crate::ifnet::PCP_NONE,
        bridge: None,
        trunk: None,
        hwaddr: None,
        link: LinkRef(Some(v)),
    }
}

/// Whether `vlan` `index` is `on`, or one of those that `on` is on.
fn is_under(n: &Net, index: u16, mut on: u16) -> bool {
    // As many steps as there are interfaces go round any circle.
    for _ in 0..=n.ifaces.len() {
        if on == index {
            return true;
        }
        match n.by_index(on).and_then(of) {
            Some(v) => on = v.info().0,
            None => return false,
        }
    }
    true
}

/// `vlan_config`: `vlan` `index` is VLAN `vid`, of EtherType `proto` (0 for
/// 802.1Q's), of interface `parent`, both in `n`.
///
/// # Errors
///
/// `EPROTONOSUPPORT` if the parent is no Ethernet, `EINVAL` for a VLAN that
/// cannot be, or a parent that is on this one, `EBUSY` if it has another
/// parent, `EEXIST` if the parent has that VLAN.
pub fn config(n: &mut Net, index: u16, parent: u16, vid: u16, proto: u16) -> Result<(), Errno> {
    let proto = if proto == 0 { ether::ty::VLAN } else { proto };
    let v = n.by_index(index).and_then(of).and_then(Vlan::arc);
    let v = v.ok_or(Errno::EINVAL)?;
    let p = n.by_index(parent).ok_or(Errno::ENXIO)?;
    let ether = matches!(p.ty, IFT_ETHER | IFT_L2VLAN | IFT_BRIDGE);
    if !ether && p.capenable & ifcap::VLAN_HWTAGGING == 0 || p.flags & IFFLAGS != IFFLAGS {
        return Err(Errno::EPROTONOSUPPORT);
    }
    if vid == 0 || vid >= 0xfff || is_under(n, index, parent) {
        return Err(Errno::EINVAL);
    }
    let here: Place = (n.owner.clone(), parent);
    let trunk = p.trunk.as_deref().cloned().unwrap_or_default();
    let had = v.st.lock().parent.clone();
    if had.as_ref().is_some_and(|x| !same(x, &here)) {
        return Err(Errno::EBUSY);
    }
    if had.is_some() {
        v.st.lock().proto = proto;
    }
    let trunk = trunk.with(vid, &v).ok_or(Errno::EEXIST)?;
    let (mtu, baudrate, state) = (p.mtu, p.baudrate, p.link_state);
    let (simplex, lladdr) = (p.flags & iff::SIMPLEX, p.lladdr);
    let (has, on, assist) = (p.capabilities, p.capenable, p.hwassist);
    n.with_index(parent, |p| p.trunk = trunk.or_none());
    if had.is_some() {
        v.st.lock().vid = vid;
        return Ok(());
    }
    // A parent that cannot send longer frames has them shortened.
    let fudge = if on & ifcap::VLAN_MTU != 0 {
        0
    } else {
        u32::try_from(VLAN_ENCAP_LEN).unwrap_or(4)
    };
    {
        let mut st = v.st.lock();
        st.parent = Some(here);
        (st.vid, st.proto, st.pcp) = (vid, proto, 0);
        (st.fudge, st.want) = (fudge, !0);
    }
    n.force_mtu(index, mtu.saturating_sub(fudge));
    let (cap, ena, assist) = offloads(has, on, assist, !0);
    let name = n.with_index(index, |i| {
        i.baudrate = baudrate;
        i.link_state = state;
        i.pcp = 0;
        i.flags = i.flags & !iff::SIMPLEX | simplex | iff::RUNNING;
        (i.capabilities, i.capenable, i.hwassist) = (cap, ena, assist);
        (i.name.clone(), i.lladdr)
    });
    if let (Some((name, own)), Some(ll)) = (name, lladdr)
        && own != Some(ll)
    {
        n.set_lladdr(name.as_bytes(), ll)?;
    }
    n.jobs.push(Job::Parent(v));
    Ok(())
}

/// `vlan_ioctl`'s `SIOCSIFMTU`: whether interface `i` may have MTU `mtu`.
///
/// # Errors
///
/// `EINVAL` for a `vlan` without a parent, or if its frames would not be
/// the parent's to send.
pub(crate) fn check_mtu(i: &Ifnet, mtu: u32) -> Result<(), Errno> {
    let Some(v) = of(i) else {
        return Ok(());
    };
    let (pv, pi) = v.parent().ok_or(Errno::EINVAL)?;
    let section = crate::view::enter();
    let p = pv.net.view(&section).by_index(pi).ok_or(Errno::EINVAL)?;
    let fudge = v.st.lock().fudge;
    if mtu > p.mtu.saturating_sub(fudge) || mtu + fudge < 46 {
        return Err(Errno::EINVAL);
    }
    Ok(())
}

/// What a `vlan` or its parent is told of the other, or a device of its
/// interface, once the lock is let go that the change was made under.
#[derive(Clone, Debug)]
pub enum Job {
    /// Its interface is to receive more, or less, than it did.
    Parent(Arc<Vlan>),
    /// Its parent's link state and speed (`vlan_link_state`).
    Link(Arc<Vlan>, u8, u64),
    /// Its parent's address (`vlan_iflladdr`).
    Address(Arc<Vlan>, [u8; 6]),
    /// Its parent's capabilities, or those its user wants, changed
    /// (`vlan_trunk_capabilities`).
    Caps(Arc<Vlan>),
    /// Its parent left (`vlan_ifdetach`), which was there.
    Gone(Arc<Vlan>, Weak<Vnet>, u16),
    /// Its interface goes up or down, or moved ([`Link::settle`]).
    Settle(LinkRef),
}

impl Job {
    fn run(self) {
        match self {
            Self::Parent(v) => v.tell_parent(),
            Self::Link(v, state, baudrate) => v.at_home(|n, index| {
                n.with_index(index, |i| i.baudrate = baudrate);
                n.link_state_change(index, state);
            }),
            Self::Address(v, ll) => v.at_home(|n, index| {
                let name = n.by_index(index).map(|i| i.name.clone());
                let _ = n.set_lladdr(name.unwrap_or_default().as_bytes(), ll);
            }),
            Self::Caps(v) => v.capabilities(),
            Self::Gone(v, vnet, index) => v.leave(&(vnet, index)),
            Self::Settle(l) => {
                if let Some(l) = l.0 {
                    l.settle();
                }
            }
        }
    }
}

/// Jobs to do, and whether someone is at them.
static JOBS: SpinLock<(VecDeque<Job>, bool)> = SpinLock::new((VecDeque::new(), false));

/// Does `jobs`, holding no lock. One at a time in the system: those that a
/// job leads to, and other CPUs' meanwhile, are done by whoever is at it, so
/// that VLANs on VLANs take no more stack than one does.
pub(crate) fn run(jobs: Vec<Job>) {
    {
        let mut q = JOBS.lock();
        q.0.extend(jobs);
        if core::mem::replace(&mut q.1, true) {
            return;
        }
    }
    loop {
        let job = {
            let mut q = JOBS.lock();
            let job = q.0.pop_front();
            q.1 = job.is_some();
            job
        };
        match job {
            Some(j) => j.run(),
            None => return,
        }
    }
}
