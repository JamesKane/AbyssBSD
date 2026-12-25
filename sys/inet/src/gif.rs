// SPDX-License-Identifier: BSD-2-Clause
//! `gif(4)`, the generic tunnel interface: IPv4 and IPv6 packets, or a
//! bridge's Ethernet frames (EtherIP), in IPv4 or IPv6 ones to another host.
//!
//! What a tunnel is set to changes under the lock of its VNET's interfaces,
//! and packets read it in an epoch section.
//!
//! Behavior reference: sys/net/if_gif.c, sys/netinet/in_gif.c,
//! sys/netinet6/in6_gif.c, sys/netinet/ip_ecn.c, sys/netinet/ip_encap.c.

use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use core::sync::atomic::{AtomicI32, AtomicU64, Ordering};

use abi::errno::Errno;
use abi::net::{IFT_ETHER, IFT_GIF, LINK_STATE_UNKNOWN, gif as opt, ifcap, iff, nd6_iff, rtf};
use mbuf::{NoBufs, Packet, flags};
use net::addr::{from_v4, v4_of};
use net::bpf::{Tap, Way};
use net::clone::{Ctx, GIF};
use net::ether;
use net::ifnet::{Gateway, Ifnet, NdInfo, Net, PCP_NONE, Route, Stats};
use net::link::{Link, LinkRef, Near, Tunnel};
use net::netisr::{self, Proto};
use net::view::{self, IfView, Published, View};
use net::{Family, Vnet};

use crate::addr::In6;
use crate::ip::{self, Ip, proto};
use crate::ip6::{self, Ip6};
use crate::state;

/// `GIF_MTU` and `GIF_MTU_MIN`, `GIF_MTU_MAX`.
const MTU: u32 = 1280;
const MTU_MAX: u32 = 8192;
/// `struct etherip_header`: version 3 (RFC 3378).
const ETHERIP: [u8; 2] = [0x30, 0];
/// `AF_LINK`, which a tap is told of a frame.
const AF_LINK: u32 = 18;
/// `IPTOS_ECN_MASK`, `IPTOS_ECN_CE`, `IPTOS_ECN_ECT1`.
const ECN: u8 = 3;
const CE: u8 = 3;
const ECT1: u8 = 1;

/// When the last tunnel was set, counted: the last one set is the first
/// looked at.
static LAST: AtomicU64 = AtomicU64::new(0);

/// The two ends of a tunnel, the near one first (`gif_iphdr`, `gif_ip6hdr`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ends {
    pub family: Family,
    pub src: In6,
    pub dst: In6,
    /// The zones of link-local ones, 0 for none.
    pub src_zone: u16,
    pub dst_zone: u16,
}

/// What is set of an interface.
#[derive(Clone, Copy, Debug)]
struct Conf {
    ends: Option<Ends>,
    /// Its place in the list, of [`LAST`].
    since: u64,
    /// The routing table of the packets outside (`gif_fibnum`).
    fib: u16,
    /// `GIF_*`.
    options: u32,
}

/// A `gif` interface's device (`struct gif_softc`).
pub struct Device {
    stats: Arc<Stats>,
    tap: Arc<Tap>,
    conf: Published<Conf>,
}

impl core::fmt::Debug for Device {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Device")
            .field("conf", &self.now())
            .finish_non_exhaustive()
    }
}

/// `gif_clone_create`: interface number `unit` in `vnet`, whose packets
/// outside go by routing table `fib`.
pub fn create(vnet: &Arc<Vnet>, unit: i32, ctx: &Ctx, fib: u16) -> String {
    let name = format!("{GIF}{unit}");
    let d = Arc::new(Device {
        stats: Arc::new(Stats::default()),
        tap: Tap::null(),
        conf: Published::new(Conf {
            ends: None,
            since: 0,
            fib,
            options: 0,
        }),
    });
    let mut n = vnet.net.lock();
    let index = n.next_index();
    n.attach(Ifnet {
        index,
        name: name.clone(),
        dname: GIF,
        dunit: unit,
        home: vnet.id,
        fib: 0,
        flags: iff::POINTOPOINT | iff::MULTICAST,
        mtu: MTU,
        metric: 0,
        ty: IFT_GIF,
        link_state: LINK_STATE_UNKNOWN,
        capabilities: ifcap::LINKSTATE,
        capenable: ifcap::LINKSTATE,
        hwassist: 0,
        nd6_flags: nd6_iff::PERFORMNUD | nd6_iff::IFDISABLED | nd6_iff::AUTO_LINKLOCAL,
        nd: NdInfo::DEFAULT,
        description: None,
        groups: alloc::vec![String::from(GIF)],
        addrs: Vec::new(),
        epoch: ctx.now,
        lastchange: (ctx.now, 0),
        stats: Arc::clone(&d.stats),
        lladdr: None,
        baudrate: 0,
        bpf: Some(Arc::clone(&d.tap)),
        pcount: 0,
        amcount: 0,
        trunk: None,
        lagg: None,
        maddrs: Vec::new(),
        pcp: PCP_NONE,
        bridge: None,
        hwaddr: None,
        link: LinkRef(Some(d)),
    });
    name
}

fn device(l: &LinkRef) -> Option<&Device> {
    l.0.as_ref()?.as_any().downcast_ref()
}

/// The device of interface `i`, if it is a `gif`.
#[must_use]
pub fn of(i: &Ifnet) -> Option<&Device> {
    device(&i.link)
}

/// `gif_delete_tunnel` of interface `index` (`SIOCDIFPHYADDR`).
///
/// # Errors
///
/// `EINVAL` for one that is no `gif`.
pub fn unset(n: &mut Net, index: u16) -> Result<(), Errno> {
    let d = n.by_index(index).and_then(of).ok_or(Errno::EINVAL)?;
    d.change(|c| c.ends = None);
    n.settle_tunnels();
    Ok(())
}

/// `in_gif_ioctl` and `in6_gif_ioctl` with `SIOCSIFPHYADDR`: interface
/// `index`'s tunnel is between `ends` from now on.
///
/// # Errors
///
/// `EADDRNOTAVAIL` for an address that is none, or the ends of another
/// tunnel; `EINVAL` for an interface that is no `gif`.
pub fn set(n: &mut Net, index: u16, ends: Ends) -> Result<(), Errno> {
    let none = |a: &In6| match ends.family {
        Family::Inet => v4_of(a) == [0; 4],
        Family::Inet6 => *a == [0; 16],
    };
    if none(&ends.src) || none(&ends.dst) {
        return Err(Errno::EADDRNOTAVAIL);
    }
    let d = n.by_index(index).and_then(of).ok_or(Errno::EINVAL)?;
    if d.now().ends == Some(ends) {
        return Ok(());
    }
    let others = n.ifaces.iter().filter(|i| i.index != index);
    // One that takes packets from anywhere is not in the way
    // (`in_gif_checkdup` looks where those are not).
    let is_taken = |c: Conf| c.ends == Some(ends) && c.options & opt::IGNORE_SOURCE == 0;
    if others.filter_map(of).any(|d| is_taken(d.now())) {
        return Err(Errno::EADDRNOTAVAIL);
    }
    d.change(|c| {
        c.ends = Some(ends);
        c.since = next();
    });
    n.settle_tunnels();
    Ok(())
}

fn next() -> u64 {
    // Relaxed: only an order, among changes that a lock puts in one.
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

impl Device {
    fn now(&self) -> Conf {
        *self.conf.get(&view::enter())
    }

    /// Under the lock of the VNET's interfaces.
    fn change(&self, f: impl FnOnce(&mut Conf)) {
        let mut c = self.now();
        f(&mut c);
        self.conf.replace(c);
    }

    /// Its tunnel's ends, if it is set.
    #[must_use]
    pub fn ends(&self) -> Option<Ends> {
        self.now().ends
    }

    /// `SIOCGTUNFIB`.
    #[must_use]
    pub fn tunnel_fib(&self) -> u16 {
        self.now().fib
    }

    /// `SIOCSTUNFIB`, with the interfaces' lock held.
    ///
    /// # Errors
    ///
    /// `EINVAL` for a routing table that there is not.
    pub fn set_tunnel_fib(&self, _n: &Net, fib: u32) -> Result<(), Errno> {
        let fib = u16::try_from(fib).ok().filter(|_| fib < net::numfibs());
        let fib = fib.ok_or(Errno::EINVAL)?;
        self.change(|c| c.fib = fib);
        Ok(())
    }

    /// `GIFGOPTS`.
    #[must_use]
    pub fn options(&self) -> u32 {
        self.now().options
    }

    /// `GIFSOPTS`, with the interfaces' lock held.
    ///
    /// # Errors
    ///
    /// `EINVAL` for an option that there is not.
    pub fn set_options(&self, _n: &Net, options: u32) -> Result<(), Errno> {
        if options & !(opt::NOCLAMP | opt::IGNORE_SOURCE) != 0 {
            return Err(Errno::EINVAL);
        }
        let c = self.now();
        let moves = (c.options ^ options) & opt::IGNORE_SOURCE != 0;
        // `in_gif_setopts`: `NOCLAMP` alone is nothing to a tunnel over
        // IPv4, and is not kept.
        if !moves && c.ends.is_some_and(|e| e.family == Family::Inet) {
            return Ok(());
        }
        self.change(|c| {
            c.options = options;
            if moves {
                c.since = next();
            }
        });
        Ok(())
    }

    /// `gif_transmit`: packet `m` of `family`, or a bridge's frame, goes
    /// into the tunnel of interface `index`.
    fn send(
        &self,
        vnet: &Arc<Vnet>,
        index: u16,
        family: Option<Family>,
        mut m: Packet,
    ) -> Result<(), Errno> {
        let st = state::of(vnet);
        let section = view::enter();
        let i = vnet.net.view(&section).by_index(index);
        let i = i.ok_or(Errno::ENETDOWN)?;
        let conf = self.conf.get(&section);
        let ends = conf.ends.ok_or(Errno::ENETDOWN)?;
        if !is_open(i.flags) {
            return Err(Errno::ENETDOWN);
        }
        let Some(within) = m.hdr.gifs.within(index, most(&st.conf.gif_nesting)) else {
            net::log(
                5,
                &format!(
                    "{}: if_output recursively called too many times({})\n",
                    i.names.name,
                    m.hdr.gifs.depth + 1
                ),
            );
            return Err(Errno::EIO);
        };
        m.hdr.gifs = within;
        m.hdr.flags &= !(flags::BCAST | flags::MCAST);
        m.hdr.fib = conf.fib;
        let af = family.map_or(AF_LINK, |f| u32::from(f.af()));
        self.tap.mtap2(&af.to_ne_bytes(), &m, Way::Out);
        self.stats.opackets.add(1);
        self.stats.obytes.add(m.len() as u64);
        let (p, class) = match family {
            Some(Family::Inet) => {
                let h = m.header::<Ip>(0).map_err(|_| Errno::ENOBUFS)?;
                (proto::IPV4, h.tos)
            }
            Some(Family::Inet6) => {
                let h = m.header::<Ip6>(0).map_err(|_| Errno::ENOBUFS)?;
                (proto::IPV6, h.tclass())
            }
            None => {
                let h = m.prepend(ETHERIP.len()).map_err(|_| Errno::ENOBUFS)?;
                h.copy_from_slice(&ETHERIP);
                (proto::ETHERIP, 0)
            }
        };
        let class = ecn_in(i.flags & iff::LINK1 != 0, class);
        // Of the packet inside, whose checksums are all in it.
        m.hdr.csum_flags = 0;
        let (fib, flowid) = (conf.fib, m.hdr.flowid);
        match ends.family {
            Family::Inet => {
                m.prepend(ip::HDR_LEN).map_err(|_| Errno::ENOBUFS)?;
                let len = u16::try_from(m.len()).map_err(|_| Errno::EMSGSIZE)?;
                let (src, dst) = (v4_of(&ends.src), v4_of(&ends.dst));
                let h = Ip::new(p, src, dst, len, hops(&st.conf.gif_ttl), class);
                let o = ip::Opts {
                    fib,
                    flowid,
                    ..ip::Opts::default()
                };
                ip::output_parsed(vnet, m, h, &o)
            }
            Family::Inet6 => {
                let len = u16::try_from(m.len()).map_err(|_| Errno::EMSGSIZE)?;
                let h = Ip6::new(p, ends.src, ends.dst, len, hops(&st.conf6.gif_hlim), class);
                m.prepend(ip6::HDR_LEN)
                    .map_err(|_| Errno::ENOBUFS)?
                    .copy_from_slice(&h.bytes());
                // Never told that a packet is too big, the tunnel sends
                // none that may be (`GIF_NOCLAMP`).
                let clamp = conf.options & opt::NOCLAMP == 0;
                let o = ip6::Opts6 {
                    flags: if clamp { ip6::out::MINMTU } else { 0 },
                    fib,
                    flowid,
                    zone: ends.dst_zone,
                    src_zone: ends.src_zone,
                    ..ip6::Opts6::default()
                };
                ip6::output(vnet, m, &o)
            }
        }
    }

    /// `gif_input`: what was in packet `m`, off its header, whose traffic
    /// class was `class`, came out of the tunnel of `i`. `queued` if its own
    /// packet is not to be taken in at once, on this stack.
    fn receive(
        &self,
        vnet: &Arc<Vnet>,
        view: &View,
        i: &IfView,
        mut m: Packet,
        (p, class, queued): (u8, u8, bool),
    ) {
        m.hdr.rcvif = i.index;
        m.hdr.flags &= !(flags::LOOP | flags::RTALERT_MLD | flags::FRAGMENTED);
        // What a device said was of the packet outside.
        m.hdr.csum_flags = 0;
        let allowed = i.flags & iff::LINK1 != 0;
        let (af, to) = match p {
            proto::IPV4 => {
                let Ok(h) = m.header::<Ip>(0) else {
                    return self.stats.ierrors.add(1);
                };
                let Some(tos) = ecn_out(allowed, class, h.tos) else {
                    return self.stats.ierrors.add(1);
                };
                if tos != h.tos && remark4(&mut m, &h, tos).is_err() {
                    return self.stats.ierrors.add(1);
                }
                (u32::from(Family::Inet.af()), Some(Proto::Ip))
            }
            proto::IPV6 => {
                let Ok(h) = m.header::<Ip6>(0) else {
                    return self.stats.ierrors.add(1);
                };
                let Some(tc) = ecn_out(allowed, class, h.tclass()) else {
                    return self.stats.ierrors.add(1);
                };
                if tc != h.tclass() {
                    let flow = h.flow & !(0xff << 20) | u32::from(tc) << 20;
                    if m.data.copy_in(0, &flow.to_be_bytes()).is_err() {
                        return self.stats.ierrors.add(1);
                    }
                }
                (u32::from(Family::Inet6.af()), Some(Proto::Ipv6))
            }
            _ => (AF_LINK, None),
        };
        self.tap.mtap2(&af.to_ne_bytes(), &m, Way::In);
        if i.flags & iff::MONITOR != 0 {
            self.stats.ipackets.add(1);
            self.stats.ibytes.add(m.len() as u64);
            return;
        }
        let Some(to) = to else {
            return self.receive_frame(vnet, view, i, m);
        };
        self.stats.ipackets.add(1);
        self.stats.ibytes.add(m.len() as u64);
        m.hdr.fib = i.fib;
        if queued {
            // The queue counts what it has no room for.
            let _ = vnet.netisr.queue(to, m);
        } else {
            netisr::dispatch(vnet, to, m);
        }
    }

    /// EtherIP packet `m`: the frame in it is for the bridge that `i` is a
    /// member of, or no one.
    fn receive_frame(&self, vnet: &Arc<Vnet>, view: &View, i: &IfView, mut m: Packet) {
        let mut head = [0u8; ETHERIP.len()];
        if m.data.copy_out(0, &mut head) != head.len() || head[0] >> 4 != ETHERIP[0] >> 4 {
            return self.stats.ierrors.add(1);
        }
        m.data.trim_front(ETHERIP.len());
        m.hdr.flags &= !(flags::BCAST | flags::MCAST | flags::VLANTAG);
        let Ok(eh) = m.header::<ether::Header>(0) else {
            return self.stats.ierrors.add(1);
        };
        let Some(b) = &i.bridge else {
            return;
        };
        if ether::is_multicast(&eh.dst) {
            m.hdr.flags |= if eh.dst == ether::BROADCAST {
                flags::BCAST
            } else {
                flags::MCAST
            };
            self.stats.imcasts.add(1);
        }
        let Some(m) = b.input(vnet, view, m, &eh) else {
            return;
        };
        // The bridge's, or a member's that has its address.
        if m.hdr.rcvif != i.index
            && let Some(to) = view.by_index(m.hdr.rcvif)
        {
            ether::demux_later(vnet, to, eh.ty, m);
        }
    }
}

impl Link for Device {
    fn transmit(
        &self,
        vnet: &Arc<Vnet>,
        index: u16,
        family: Option<Family>,
        m: Packet,
    ) -> Result<(), NoBufs> {
        // A tunnel in a tunnel, or one behind a filter with much to do.
        if net::is_stack_half() {
            return vnet.netisr.leave_deep(index, family, m).inspect_err(|_| {
                self.stats.oerrors.add(1);
            });
        }
        self.send(vnet, index, family, m).map_err(|_| {
            self.stats.oerrors.add(1);
            NoBufs
        })
    }

    /// Why [`Device::send`] would not send it, as far as can be told before:
    /// it, or that of a tunnel that the packet then goes into in turn.
    fn admit(&self, n: &Net, index: u16, _family: Family, m: &Packet) -> Result<(), Errno> {
        let section = view::enter();
        let v = n.owner.upgrade().ok_or(Errno::ENETDOWN)?;
        let most = most(&state::of(&v).conf.gif_nesting);
        let (mut index, mut gifs) = (index, m.hdr.gifs);
        let mut conf = self.conf.get(&section);
        loop {
            let ends = conf.ends.ok_or(Errno::ENETDOWN)?;
            if !n.by_index(index).is_some_and(|i| is_open(i.flags)) {
                return Err(Errno::ENETDOWN);
            }
            // Once more in each turn, of which there are so many at most.
            gifs = gifs.within(index, most).ok_or(Errno::EIO)?;
            let r = match ends.family {
                Family::Inet => n.route_in(conf.fib, Family::Inet, &ends.dst),
                Family::Inet6 => n.route6(conf.fib, &ends.dst, ends.dst_zone),
            };
            let out = r
                .filter(|r| r.flags & rtf::REJECT == 0)
                .and_then(|r| n.by_index(r.ifindex))
                .filter(|i| !i.is_link_dead())
                .ok_or(Errno::EHOSTUNREACH)?;
            let link = out.link.0.as_ref().map(|l| l.as_any());
            let Some(d) = link.and_then(|l| l.downcast_ref::<Self>()) else {
                return Ok(());
            };
            index = out.index;
            conf = d.conf.get(&section);
        }
    }

    fn tunnel(&self) -> Tunnel {
        self.ends().map_or(Tunnel::Unset, |e| {
            Tunnel::From(Near {
                family: e.family,
                addr: e.src,
                zone: e.src_zone,
            })
        })
    }

    /// `gif_reassign`: another VNET has other addresses.
    fn moved(&self, _vnet: &Arc<Vnet>, _index: u16) {
        self.change(|c| c.ends = None);
    }

    fn min_mtu(&self) -> u32 {
        MTU
    }

    fn max_mtu(&self) -> u32 {
        MTU_MAX
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Whether an interface with flags `f` sends.
const fn is_open(f: u32) -> bool {
    f & (iff::UP | iff::RUNNING | iff::MONITOR) == iff::UP | iff::RUNNING
}

/// `net.link.gif.max_nesting`.
fn most(a: &AtomicI32) -> u8 {
    // Relaxed: a setting.
    u8::try_from(a.load(Ordering::Relaxed).max(0)).unwrap_or(u8::MAX)
}

/// A setting that goes in a byte of a header.
fn hops(a: &AtomicI32) -> u8 {
    // Relaxed: a setting.
    a.load(Ordering::Relaxed).to_le_bytes()[0]
}

/// `ip_ecn_ingress`: the class outside of a packet of class `inner`.
const fn ecn_in(allowed: bool, inner: u8) -> u8 {
    if allowed && inner & ECN == CE {
        inner & !ECT1
    } else {
        inner
    }
}

/// `ip_ecn_egress`: the class of a packet of class `inner` that came in one
/// of class `outer`; `None` if it was in congestion, and cannot be told.
const fn ecn_out(allowed: bool, outer: u8, inner: u8) -> Option<u8> {
    if !allowed || outer & ECN != CE {
        return Some(inner);
    }
    if inner & ECN == 0 {
        return None;
    }
    Some(inner | CE)
}

/// Header `h` of packet `m` gets class `tos`, and its checksum follows
/// (RFC 1624), which FreeBSD leaves as it was, so that the packet is lost.
fn remark4(m: &mut Packet, h: &Ip, tos: u8) -> Result<(), NoBufs> {
    let word = |tos: u8| u32::from(h.v << 4 | h.hl >> 2) << 8 | u32::from(tos);
    let mut s = u32::from(!h.sum) + (!word(h.tos) & 0xffff) + word(tos);
    while s > 0xffff {
        s = (s & 0xffff) + (s >> 16);
    }
    let sum = !u16::try_from(s).unwrap_or(0);
    m.data.copy_in(1, &[tos])?;
    m.data.copy_in(10, &sum.to_be_bytes())
}

/// The packet outside of what [`input`] is given.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Outer {
    pub family: Family,
    pub src: In6,
    pub dst: In6,
    pub class: u8,
    /// How long its headers are.
    pub len: usize,
}

impl Outer {
    pub(crate) fn v4(h: &Ip) -> Self {
        Self {
            family: Family::Inet,
            src: from_v4(h.src),
            dst: from_v4(h.dst),
            class: h.tos,
            len: usize::from(h.hl),
        }
    }

    pub(crate) fn v6(h: &Ip6, len: usize) -> Self {
        Self {
            family: Family::Inet6,
            src: h.src,
            dst: h.dst,
            class: h.tclass(),
            len,
        }
    }
}

/// `encap_input`: packet `m` for this host, of protocol `p` inside `o`, to
/// the `gif` whose tunnel it came by; back if there is none.
pub(crate) fn input(vnet: &Arc<Vnet>, mut m: Packet, o: &Outer, p: u8) -> Option<Packet> {
    let least = match p {
        proto::IPV4 => ip::HDR_LEN,
        proto::IPV6 => ip6::HDR_LEN,
        proto::ETHERIP => ETHERIP.len() + ether::HDR_LEN,
        _ => return Some(m),
    };
    let head = match o.family {
        Family::Inet => ip::HDR_LEN,
        Family::Inet6 => ip6::HDR_LEN,
    };
    if m.len() < head + least {
        return Some(m);
    }
    let section = view::enter();
    let view = vnet.net.view(&section);
    let Some((i, d)) = find(view, &section, o, m.hdr.rcvif) else {
        return Some(m);
    };
    // A packet in a packet in a packet, of which someone may send many, is
    // not taken out all on this stack: only from a wire directly.
    let queued = view.by_index(m.hdr.rcvif).is_none_or(|r| r.ty != IFT_ETHER);
    m.data.trim_front(o.len);
    d.receive(vnet, view, i, m, (p, o.class, queued));
    None
}

/// `in_gif_lookup` and `in6_gif_lookup`: the interface whose tunnel is
/// between the addresses of `o`, or else goes to its destination from
/// anywhere, if packets from there do come by interface `rcvif`.
fn find<'v>(
    view: &'v View,
    section: &view::Section,
    o: &Outer,
    rcvif: u16,
) -> Option<(&'v IfView, &'v Device)> {
    let zone = |a: &In6| {
        let zoned = o.family == Family::Inet6 && crate::in6::is_zoned(a);
        if zoned { rcvif } else { 0 }
    };
    let (from, to) = (zone(&o.src), zone(&o.dst));
    let gifs = view.ifaces.iter().filter(|i| i.ty == IFT_GIF);
    let (_, i, d, fib) = gifs
        .filter_map(|i| {
            let d = device(&i.link)?;
            let c = d.conf.get(section);
            let e = c.ends?;
            if e.family != o.family || e.src != o.dst || e.src_zone != to {
                return None;
            }
            let exact = c.options & opt::IGNORE_SOURCE == 0;
            if exact && (e.dst != o.src || e.dst_zone != from) {
                return None;
            }
            Some(((exact, c.since), i, d, c.fib))
        })
        .max_by_key(|x| x.0)?;
    if i.flags & iff::UP == 0 {
        return None;
    }
    let is_checked = i.flags & iff::LINK2 == 0;
    (!is_checked || comes_by(view, fib, o, from, rcvif)).then_some((i, d))
}

/// `fib4_check_urpf` and `fib6_check_urpf`: whether a route of table `fib`
/// to the source of `o`, of zone `zone`, goes by interface `rcvif`.
fn comes_by(view: &View, fib: u16, o: &Outer, zone: u16, rcvif: u16) -> bool {
    let best = match o.family {
        Family::Inet => view.route_in(fib, Family::Inet, &o.src),
        Family::Inet6 => net::ifnet::route6_in(&view.routes, fib, &o.src, zone),
    };
    let Some(best) = best else {
        return false;
    };
    // `nh_aifp`: of an address of this host, the interface that has it.
    let by = |r: &Route| {
        let loops = view
            .by_index(r.ifindex)
            .is_some_and(|i| i.flags & iff::LOOPBACK != 0);
        match r.gateway {
            Gateway::Link(i) if loops => i,
            _ => r.ifindex,
        }
    };
    let same = |r: &&Route| {
        (r.family, r.fib, r.plen, &r.dst) == (best.family, best.fib, best.plen, &best.dst)
    };
    by(best) == rcvif || view.routes.iter().filter(same).any(|r| by(r) == rcvif)
}
