// SPDX-License-Identifier: BSD-2-Clause
//! Interface cloners (`ifconfig <name> create`, `destroy`, `-C`): `lo`,
//! further loopback interfaces; `epair`, pairs of Ethernet interfaces
//! whose frames come out of each other, either end of which can be moved
//! into a VNET jail; and `tun`, `tap`, `vmnet` ([`crate::tuntap`]),
//! `bridge` ([`crate::bridge`]), `lagg` ([`crate::lagg`]) and, from its own crate, `wg`.
//!
//! Behavior reference: sys/net/if_clone.c (`ifc_name2unit`,
//! `ifc_alloc_unit`, `if_clone_create`, `if_clone_destroy`), sys/net/if_loop.c
//! (`lo_clone_create`, `if_simloop`), sys/net/if_epair.c.

use alloc::format;
use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::any::Any;

use abi::errno::Errno;
use abi::net::{
    IFT_BRIDGE, IFT_ETHER, IFT_WIREGUARD, LINK_STATE_DOWN, LINK_STATE_UNKNOWN, LINK_STATE_UP,
    ifcap, iff, nd6_iff,
};
use mbuf::{NoBufs, Packet};
use sync::{PreemptLock, SpinLock};

use crate::ifnet::{self, Ifnet, Stats};
use crate::lagg::{self, Lagg};
use crate::link::{self, Link, LinkRef, Media, ifm};
use crate::netisr::Proto;
use crate::pflog;
use crate::vlan;
use crate::{Family, Vnet};

/// `ETHERMTU`.
pub const ETHERMTU: u32 = 1500;
/// `IF_MAXUNIT`.
const MAXUNIT: i32 = 0x7fff;

/// The cloners, as `SIOCIFGCLONERS` lists them (most recently attached
/// first: `if_lagg`, `if_bridge` and `if_epair` are modules loaded after the
/// kernel's own, `vlan`, `tuntap`'s three and `lo`).
const CLONERS: [&str; 11] = [
    pflog::NAME,
    WG,
    GIF,
    lagg::NAME,
    "bridge",
    "epair",
    vlan::NAME,
    "vmnet",
    "tap",
    "tun",
    "lo",
];

/// `wgname`: made by the `wg` crate, which is above this one.
pub const WG: &str = "wg";

/// What makes a `wg` or `gif` interface, of a unit that is taken for it.
pub type Make = fn(&Arc<Vnet>, i32, &Ctx) -> Result<String, Errno>;

/// `gifname`: made by the `inet` crate, which is above this one.
pub const GIF: &str = "gif";

static MAKE_GIF: sync::Once<Make> = sync::Once::new();

/// `gif` interfaces are made by `make`.
pub fn set_gif(make: Make) {
    let _ = MAKE_GIF.set(make);
}

static MAKE_WG: PreemptLock<Option<Make>> = PreemptLock::new(None);

/// `wg` interfaces can be made from now on, by `make` (`if_wg.ko` loaded).
/// Returns whether they could be.
pub fn attach_wg(make: Make) -> bool {
    MAKE_WG.lock().replace(make).is_some()
}

/// They cannot be any more. Returns whether they could be.
pub fn detach_wg() -> bool {
    MAKE_WG.lock().take().is_some()
}

/// Whether they can be.
#[must_use]
pub fn is_wg_attached() -> bool {
    MAKE_WG.lock().is_some()
}

/// Those there are now: `pflog`'s and `wg`'s come and go with their modules.
#[must_use]
pub fn cloners() -> Vec<&'static str> {
    let is_there = |n: &&str| match *n {
        pflog::NAME => pflog::is_attached(),
        WG => is_wg_attached(),
        GIF => MAKE_GIF.get().is_some(),
        _ => true,
    };
    CLONERS.iter().copied().filter(is_there).collect()
}

/// What a create needs from the creating thread: the time, and for
/// `epair`'s addresses the host UUID and jail name, or random bytes.
#[derive(Clone, Debug)]
pub struct Ctx {
    pub now: i64,
    pub hostuuid: String,
    pub jail: String,
    pub random: [u8; 12],
}

/// `ifc_name2unit`: the unit at the end of `name` (`None` for none).
///
/// # Errors
///
/// `EINVAL` for a leading zero, a non-digit after the first digit, or
/// overflow.
pub fn name2unit(name: &[u8]) -> Result<Option<i32>, Errno> {
    let Some(at) = name.iter().position(u8::is_ascii_digit) else {
        return Ok(None);
    };
    let digits = &name[at..];
    if digits[0] == b'0' && digits.len() > 1 {
        return Err(Errno::EINVAL);
    }
    let mut unit: i32 = 0;
    for &c in digits {
        if !c.is_ascii_digit() {
            return Err(Errno::EINVAL);
        }
        unit = unit
            .checked_mul(10)
            .and_then(|u| u.checked_add(i32::from(c - b'0')))
            .ok_or(Errno::EINVAL)?;
    }
    Ok(Some(unit))
}

/// Whether `name` is `prefix` with nothing or digits after it
/// (`ifc_simple_match`, and `epair_clone_match`).
pub(crate) fn matches(prefix: &str, name: &[u8]) -> bool {
    name.strip_prefix(prefix.as_bytes())
        .is_some_and(|rest| rest.iter().all(u8::is_ascii_digit))
}

/// A loopback interface's device: output comes back in through `netisr`
/// (`if_simloop`).
struct Loop {
    stats: Arc<Stats>,
}

impl Link for Loop {
    fn transmit(
        &self,
        vnet: &Arc<Vnet>,
        index: u16,
        family: Option<Family>,
        mut m: Packet,
    ) -> Result<(), NoBufs> {
        let len = m.len();
        self.stats.looped(len);
        // `if_simloop`: `lo0`'s tap sees whatever any loopback interface
        // loops, as sent, behind its family in host order.
        let af = u32::from(family.map_or(0, Family::af));
        vnet.lotap
            .mtap2(&af.to_ne_bytes(), &m, crate::bpf::Way::Out);
        // `nd6_output_ifp` passes `looutput` the interface whose address
        // an IPv6 packet is for, which it arrives on; the rest arrive on
        // the loopback interface.
        if family != Some(Family::Inet6) || m.hdr.rcvif == 0 {
            m.hdr.rcvif = index;
        }
        // `looutput` with `IFCAP_RXCSUM`: whatever checksum work the
        // sender left to the device counts as done (`LO_CSUM_SET`).
        m.hdr.untag();
        m.hdr.csum_data = 0xffff;
        m.hdr.csum_flags = mbuf::csum::DATA_VALID
            | mbuf::csum::PSEUDO_HDR
            | mbuf::csum::IP_CHECKED
            | mbuf::csum::IP_VALID;
        let proto = match family {
            Some(Family::Inet6) => {
                m.hdr.flags |= mbuf::flags::LOOP;
                Proto::Ipv6
            }
            _ => Proto::Ip,
        };
        // `if_simloop` ignores `netisr_queue`'s failure ("mbuf is free'd
        // on failure"): a full queue is a loss the protocol recovers from,
        // not an error its sender sees.
        if vnet.netisr.queue(proto, m).is_err() {
            self.stats.iqdrops.add(1);
        }
        Ok(())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// One end of an `epair`.
pub struct Epair {
    stats: Arc<Stats>,
    tap: Arc<crate::bpf::Tap>,
    /// Where this end is: its VNET and index there.
    home: SpinLock<(Weak<Vnet>, u16)>,
    /// The VNET it was made in, whose cloner holds its unit.
    origin: Weak<Vnet>,
    unit: i32,
    peer: SpinLock<Weak<Epair>>,
}

impl core::fmt::Debug for Epair {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Epair")
            .field("unit", &self.unit)
            .finish_non_exhaustive()
    }
}

impl Epair {
    /// Where this end is now.
    #[must_use]
    pub fn home(&self) -> (Option<Arc<Vnet>>, u16) {
        let h = self.home.lock();
        (h.0.upgrade(), h.1)
    }

    /// Records a move to `vnet` as interface `index`.
    pub fn moved(&self, vnet: &Arc<Vnet>, index: u16) {
        *self.home.lock() = (Arc::downgrade(vnet), index);
    }

    fn peer(&self) -> Option<Arc<Self>> {
        self.peer.lock().upgrade()
    }
}

/// Whether interface `index` of `vnet` is up and running.
fn running(vnet: &Vnet, index: u16) -> bool {
    let section = crate::view::enter();
    let i = vnet.net.view(&section).by_index(index);
    i.is_some_and(|i| i.flags & (iff::UP | iff::RUNNING) == iff::UP | iff::RUNNING)
}

impl Link for Epair {
    fn transmit(
        &self,
        vnet: &Arc<Vnet>,
        index: u16,
        _family: Option<Family>,
        mut m: Packet,
    ) -> Result<(), NoBufs> {
        // `epair_transmit`: refused while this end is down or too big for
        // its MTU (and a VLAN header) ...
        let mtu = {
            let section = crate::view::enter();
            let i = vnet.net.view(&section).by_index(index);
            i.map_or(0, |i| i.mtu as usize)
        };
        if !running(vnet, index) || m.len() > mtu + crate::ether::HDR_LEN + 4 {
            self.stats.oerrors.add(1);
            return Err(NoBufs);
        }
        // ... tapped going out (the other end's `ether_input` taps it
        // coming in), then dropped, without an error, if the other end
        // cannot take it.
        self.tap.mtap(&m, crate::bpf::Way::Out);
        let peer = self.peer();
        let there = peer.as_ref().map(|p| p.home());
        let ok = matches!(&there, Some((Some(v), i)) if running(v, *i));
        let (Some(peer), Some((Some(pv), pi)), true) = (peer, there, ok) else {
            self.stats.oerrors.add(1);
            return Ok(());
        };
        let len = m.len() as u64;
        self.stats.opackets.add(1);
        self.stats.obytes.add(len);
        peer.stats.ipackets.add(1);
        peer.stats.ibytes.add(len);
        m.hdr.untag();
        m.hdr.rcvif = pi;
        pv.epairs.queue(Proto::Ether, m).map_err(|_| {
            peer.stats.iqdrops.add(1);
            NoBufs
        })
    }

    fn moved(&self, vnet: &Arc<Vnet>, index: u16) {
        Epair::moved(self, vnet, index);
    }

    fn media(&self) -> Option<Media> {
        Some(Media {
            current: ifm::ETHER | ifm::T10G,
            active: ifm::ETHER | ifm::T10G | ifm::FDX,
            status: ifm::AVALID | ifm::ACTIVE,
            supported: ifm::ETHER | ifm::T10G,
        })
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// `epair_setup_ifp` and `ether_ifattach`: an `epair` end, running.
fn epair_ifnet(
    name: String,
    unit: i32,
    index: u16,
    now: i64,
    lladdr: [u8; 6],
    link: Arc<Epair>,
) -> Ifnet {
    let caps = ifcap::VLAN_MTU
        | ifcap::VLAN_HWTAGGING
        | ifcap::TXCSUM
        | ifcap::RXCSUM
        | ifcap::TXCSUM_IPV6
        | ifcap::RXCSUM_IPV6;
    Ifnet {
        index,
        name,
        dname: "epair",
        dunit: unit,
        home: 0,
        fib: 0,
        flags: iff::BROADCAST | iff::SIMPLEX | iff::MULTICAST | iff::RUNNING,
        mtu: ETHERMTU,
        metric: 0,
        ty: IFT_ETHER,
        // Up once both ends are there ([`create_epair`]).
        link_state: LINK_STATE_UNKNOWN,
        capabilities: caps,
        capenable: caps,
        hwassist: 0,
        // `nd6_ifattach`: IPv6 off until enabled (`ifdisabled`).
        nd6_flags: nd6_iff::PERFORMNUD | nd6_iff::IFDISABLED | nd6_iff::AUTO_LINKLOCAL,
        nd: crate::ifnet::NdInfo::DEFAULT,
        description: None,
        groups: alloc::vec![String::from("epair")],
        addrs: Vec::new(),
        epoch: now,
        lastchange: (now, 0),
        stats: Arc::clone(&link.stats),
        lladdr: Some(lladdr),
        baudrate: 10_000_000_000,
        bpf: Some(Arc::clone(&link.tap)),
        pcount: 0,
        amcount: 0,
        trunk: None,
        lagg: None,
        maddrs: Vec::new(),
        pcp: crate::ifnet::PCP_NONE,
        bridge: None,
        hwaddr: None,
        link: LinkRef(Some(link)),
    }
}

/// A loopback interface with `stats` (`lo_clone_create`).
#[must_use]
pub fn lo_ifnet(unit: i32, index: u16, now: i64, stats: Arc<Stats>) -> Ifnet {
    let mut i = ifnet::loopback(index, now, Arc::clone(&stats));
    i.name = format!("lo{unit}");
    i.dunit = unit;
    i.link = LinkRef(Some(Arc::new(Loop { stats })));
    i
}

impl Vnet {
    /// Takes `unit` of cloner `dname`, or the lowest free one
    /// (`ifc_alloc_unit`); an interface already named with it is
    /// `EEXIST` too.
    fn alloc_unit(
        &self,
        dname: &'static str,
        unit: Option<i32>,
        taken: &dyn Fn(i32) -> bool,
    ) -> Result<i32, Errno> {
        let mut units = self.units.lock();
        let free = |u: i32| !units.contains(&(dname, u)) && !taken(u);
        let u = match unit {
            Some(u) if u > MAXUNIT => return Err(Errno::ENOSPC),
            Some(u) if !free(u) => return Err(Errno::EEXIST),
            Some(u) => u,
            None => (0..=MAXUNIT).find(|u| free(*u)).ok_or(Errno::ENOSPC)?,
        };
        units.push((dname, u));
        Ok(u)
    }

    pub(crate) fn free_unit(&self, dname: &'static str, unit: i32) {
        self.units.lock().retain(|x| *x != (dname, unit));
    }
}

/// `if_clone_create`: makes the interface `name` asks for in `vnet` and
/// returns its name (`epair` makes two, and names the first).
///
/// # Errors
///
/// `EEXIST` if it exists, `EINVAL` for no cloner of that name or a bad
/// unit, `ENOSPC` for no unit left.
pub fn create(vnet: &Arc<Vnet>, name: &[u8], ctx: &Ctx) -> Result<String, Errno> {
    create_with(vnet, name, None, ctx)
}

/// [`create`], of a `vlan` as `params` says.
///
/// # Errors
///
/// As [`create`]; and `vlan`'s: `ENXIO` for no such parent, `EINVAL` for a
/// VLAN that cannot be, `EEXIST` if the parent has it, `EPROTONOSUPPORT` if
/// the parent can have none.
pub fn create_with(
    vnet: &Arc<Vnet>,
    name: &[u8],
    params: Option<&vlan::Params>,
    ctx: &Ctx,
) -> Result<String, Errno> {
    if vnet.net.lock().by_name(name).is_some() {
        return Err(Errno::EEXIST);
    }
    if vlan::is_name(vnet, name) {
        return vlan::create(vnet, name, params, ctx);
    }
    let unit = name2unit(name)?;
    if matches("epair", name) {
        return create_epair(vnet, unit, ctx);
    }
    if let Some((kind, unit)) = crate::tuntap::Kind::parse(name) {
        return crate::tuntap::create(vnet, kind, unit, ctx);
    }
    if matches("bridge", name) {
        let u = self::unit(vnet, "bridge", unit)?;
        return Ok(crate::bridge::create(vnet, u, ctx));
    }
    if matches(lagg::NAME, name) {
        let u = self::unit(vnet, lagg::NAME, unit)?;
        return Ok(lagg::create(vnet, u, ctx));
    }
    if pflog::is_attached() && matches(pflog::NAME, name) {
        let u = self::unit(vnet, pflog::NAME, unit)?;
        return Ok(pflog::create(vnet, u, ctx.now));
    }
    if let Some(make) = MAKE_GIF.get().filter(|_| matches(GIF, name)) {
        let u = self::unit(vnet, GIF, unit)?;
        return make(vnet, u, ctx).inspect_err(|_| vnet.free_unit(GIF, u));
    }
    let make = *MAKE_WG.lock();
    if let Some(make) = make.filter(|_| matches(WG, name)) {
        let u = self::unit(vnet, WG, unit)?;
        return make(vnet, u, ctx).inspect_err(|_| vnet.free_unit(WG, u));
    }
    if matches("lo", name) {
        let u = self::unit(vnet, "lo", unit)?;
        let mut n = vnet.net.lock();
        let mut i = lo_ifnet(u, n.next_index(), ctx.now, Arc::new(Stats::default()));
        i.home = vnet.id;
        let out = i.name.clone();
        n.attach(i);
        return Ok(out);
    }
    Err(Errno::EINVAL)
}

/// Takes unit `unit` of cloner `name`, whose interfaces are named so, or the
/// lowest free one.
pub(crate) fn unit(vnet: &Arc<Vnet>, name: &'static str, unit: Option<i32>) -> Result<i32, Errno> {
    let named = |u: i32| {
        let n = vnet.net.lock();
        n.by_name(format!("{name}{u}").as_bytes()).is_some()
    };
    vnet.alloc_unit(name, unit, &named)
}

fn create_epair(vnet: &Arc<Vnet>, unit: Option<i32>, ctx: &Ctx) -> Result<String, Errno> {
    let named = |u: i32| {
        let n = vnet.net.lock();
        n.by_name(format!("epair{u}a").as_bytes()).is_some()
            || n.by_name(format!("epair{u}b").as_bytes()).is_some()
    };
    let u = vnet.alloc_unit("epair", unit, &named)?;
    let (na, nb) = (format!("epair{u}a"), format!("epair{u}b"));
    let addr = |name: &str, r: &[u8]| {
        link::gen_addr(&ctx.hostuuid, name, &ctx.jail)
            .unwrap_or_else(|| link::random_addr([r[0], r[1], r[2], r[3], r[4], r[5]]))
    };
    let (la, lb) = (addr(&na, &ctx.random[..6]), addr(&nb, &ctx.random[6..]));
    let end = || {
        Arc::new(Epair {
            stats: Arc::new(Stats::default()),
            tap: crate::bpf::Tap::ether(),
            home: SpinLock::new((Arc::downgrade(vnet), 0)),
            origin: Arc::downgrade(vnet),
            unit: u,
            peer: SpinLock::new(Weak::new()),
        })
    };
    let (a, b) = (end(), end());
    *a.peer.lock() = Arc::downgrade(&b);
    *b.peer.lock() = Arc::downgrade(&a);
    let mut n = vnet.net.lock();
    let ia = n.next_index();
    a.moved(vnet, ia);
    let mut ea = epair_ifnet(na.clone(), u, ia, ctx.now, la, Arc::clone(&a));
    ea.home = vnet.id;
    n.attach(ea);
    let ib = n.next_index();
    b.moved(vnet, ib);
    let mut eb = epair_ifnet(nb, u, ib, ctx.now, lb, b);
    eb.home = vnet.id;
    n.attach(eb);
    // "Tell the world, that we are ready to rock" (`epair_set_state`).
    n.link_state_change(ia, LINK_STATE_UP);
    n.link_state_change(ib, LINK_STATE_UP);
    Ok(na)
}

/// `if_clone_destroy`: destroys the cloned interface `name` of `vnet`
/// (both ends of an `epair`, wherever the other is). Returns the
/// interfaces removed, with their VNETs, for the announcements.
///
/// # Errors
///
/// `ENXIO` if there is no such interface, `EINVAL` if no cloner made it
/// or it is `lo0` or `pflog0`.
pub fn destroy(vnet: &Arc<Vnet>, name: &[u8]) -> Result<Vec<(Arc<Vnet>, Ifnet)>, Errno> {
    let first = vnet
        .net
        .lock()
        .by_name(name)
        .is_some_and(|i| i.dname == pflog::NAME && i.dunit == 0);
    if first {
        return Err(Errno::EINVAL);
    }
    remove(vnet, name)
}

/// [`destroy`], with `pflog0` too (`IFC_F_FORCE`).
pub(crate) fn remove(vnet: &Arc<Vnet>, name: &[u8]) -> Result<Vec<(Arc<Vnet>, Ifnet)>, Errno> {
    let (dname, dunit, link, index, home) = {
        let n = vnet.net.lock();
        let i = n.by_name(name).ok_or(Errno::ENXIO)?;
        (i.dname, i.dunit, i.link.clone(), i.index, i.home)
    };
    if !CLONERS.contains(&dname) || dname == "lo" && dunit == 0 {
        return Err(Errno::EINVAL);
    }
    let vlan = {
        let n = vnet.net.lock();
        let i = n.by_name(name);
        // One with VLANs on it stays (`vlan_clone_destroy`).
        if i.is_some_and(|i| dname == vlan::NAME && i.trunk.is_some()) {
            return Err(Errno::EBUSY);
        }
        link.0.clone().filter(|_| dname == vlan::NAME)
    };
    let mut gone = Vec::new();
    if let Some(e) = link
        .0
        .as_ref()
        .and_then(|l| l.as_any().downcast_ref::<Epair>())
    {
        // `epair_clone_destroy` takes the links down first.
        vnet.net.lock().link_state_change(index, LINK_STATE_DOWN);
        if let Some(p) = e.peer()
            && let (Some(pv), pi) = p.home()
            && let Some(i) = {
                let mut n = pv.net.lock();
                n.link_state_change(pi, LINK_STATE_DOWN);
                n.detach(pi)
            }
        {
            untap(&i);
            ifnet::Net::free_index(pi);
            gone.push((Arc::clone(&pv), i));
        }
        if let Some(origin) = e.origin.upgrade() {
            origin.free_unit("epair", e.unit);
        }
    } else if let Some(t) = link
        .0
        .as_ref()
        .and_then(|l| l.as_any().downcast_ref::<crate::tuntap::Tun>())
    {
        crate::tuntap::destroy(t);
    } else {
        // The unit is its home VNET's, which made it.
        let v = Vnet::all()
            .into_iter()
            .find(|v| v.id == home)
            .unwrap_or_else(|| Arc::clone(vnet));
        v.free_unit(dname, dunit);
        if dname == pflog::NAME {
            v.logs.remove(dunit);
        }
    }
    if let Some(l) = link
        .0
        .as_ref()
        .and_then(|l| l.as_any().downcast_ref::<Lagg>())
    {
        l.dissolve();
    }
    // Let go of the lock before what follows, which takes others.
    let i = vnet.net.lock().detach(index);
    if let Some(i) = i {
        untap(&i);
        if let Some(v) = vlan.and_then(|_| vlan::of(&i)) {
            v.unconfig();
        }
        ifnet::Net::free_index(index);
        gone.insert(0, (Arc::clone(vnet), i));
    }
    // No view still holds the device once it is destroyed.
    crate::view::drain();
    if let Some(l) = &link.0 {
        l.gone();
    }
    Ok(gone)
}

/// `bpf_ifdetach`: the descriptors on a departing interface let go.
pub(crate) fn untap(i: &Ifnet) {
    if let Some(t) = &i.bpf {
        t.detach_all();
    }
}

/// Sends `m` out of interface `index` of `vnet`, an IPv4 or IPv6 packet
/// for a loopback interface (`if_output`).
///
/// # Errors
///
/// `ENETDOWN` if it is down, `ENXIO` if it is gone, `ENOBUFS` if its
/// device cannot take it.
pub fn output(vnet: &Arc<Vnet>, index: u16, family: Family, m: Packet) -> Result<(), Errno> {
    let link = {
        let n = vnet.net.lock();
        let i = n.by_index(index).ok_or(Errno::ENXIO)?;
        if i.flags & iff::UP == 0 {
            return Err(Errno::ENETDOWN);
        }
        i.link.0.clone().ok_or(Errno::ENXIO)?
    };
    link.transmit(vnet, index, Some(family), m)
        .map_err(Errno::from)
}

/// `if_vmove`: moves interface `name` of `from` into `to`, down and
/// without its addresses and routes, under the lowest index free there.
///
/// # Errors
///
/// `ENXIO` if there is no such interface, `EEXIST` if `to` has one of
/// that name.
pub fn vmove(from: &Arc<Vnet>, name: &[u8], to: &Arc<Vnet>) -> Result<(), Errno> {
    if from.net.lock().by_name(name).is_none() {
        return Err(Errno::ENXIO);
    }
    if to.net.lock().by_name(name).is_some() {
        return Err(Errno::EEXIST);
    }
    move_to(from, name, to)
}

/// `if_vmove`: whether or not there is one of its name.
fn move_to(from: &Arc<Vnet>, name: &[u8], to: &Arc<Vnet>) -> Result<(), Errno> {
    let index = from.net.lock().by_name(name).ok_or(Errno::ENXIO)?.index;
    let mut i = from.net.lock().detach(index).ok_or(Errno::ENXIO)?;
    untap(&i);
    let was = i.flags;
    i.flags &= !iff::UP;
    i.addrs.clear();
    // `nd6_ifattach` in the other VNET: what was set here is forgotten.
    i.nd = crate::ifnet::NdInfo::DEFAULT;
    i.nd6_flags = nd6_iff::PERFORMNUD | nd6_iff::IFDISABLED;
    if !matches!(i.ty, IFT_BRIDGE | IFT_WIREGUARD) {
        i.nd6_flags |= nd6_iff::AUTO_LINKLOCAL;
    }
    let mut n = to.net.lock();
    if i.flags != was {
        i.tell_flags();
    }
    if let Some(l) = &i.link.0 {
        l.moved(to, i.index);
    }
    let index = i.index;
    n.attach(i);
    n.tell_settle(index);
    Ok(())
}

static LEAVING: sync::Once<fn(&Arc<Vnet>)> = sync::Once::new();

/// Sets what is told that a VNET is about to go, for the devices elsewhere
/// that have sockets in it (`wg_prison_remove`).
pub fn set_leaving(f: fn(&Arc<Vnet>)) {
    let _ = LEAVING.set(f);
}

/// `vnet_destroy`'s interface teardown: interfaces from other VNETs go
/// home (`if_vnet_shutdown`); the ones made here are destroyed, an
/// `epair`'s other end with it wherever that is.
pub fn shutdown(vnet: &Arc<Vnet>) {
    if let Some(h) = LEAVING.get() {
        h(vnet);
    }
    let all: Vec<(Vec<u8>, u32)> = vnet
        .net
        .lock()
        .ifaces
        .iter()
        .map(|i| (i.name.as_bytes().to_vec(), i.home))
        .collect();
    for (name, home) in all {
        if home != vnet.id
            && let Some(h) = Vnet::all().into_iter().find(|v| v.id == home)
            // Even to a name taken there meanwhile, as FreeBSD: it may be a
            // device, which must not be lost.
            && move_to(vnet, &name, &h).is_ok()
        {
            continue;
        }
        if destroy(vnet, &name).is_err() {
            // `lo0`, and a vlan with VLANs on it: they go with the VNET.
            let gone = {
                let mut n = vnet.net.lock();
                let index = n.by_name(&name).map(|i| i.index);
                index.and_then(|index| n.detach(index))
            };
            if let Some(i) = gone {
                untap(&i);
                if let Some(v) = vlan::of(&i) {
                    v.unconfig();
                }
                ifnet::Net::free_index(i.index);
            }
        }
    }
}
