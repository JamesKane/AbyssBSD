// SPDX-License-Identifier: BSD-2-Clause
//! An interface's output for a network-layer packet (`if_output`):
//! `ether_output` on an Ethernet interface, which finds the next hop's
//! link-layer address and puts the header on, and `looutput` on a
//! loopback one. Called under the interfaces' lock; the frame leaves when
//! it is let go.
//!
//! Behavior reference: sys/net/if_ethersubr.c (`ether_output`,
//! `ether_resolve_addr`), sys/net/if_loop.c (`looutput`),
//! sys/net/if.c (`if_simloop`).

use abi::errno::Errno;
use abi::net::{IFT_GIF, IFT_IEEE8023ADLAG, IFT_L2VLAN, IFT_LOOP, IFT_PPP, IFT_WIREGUARD, iff};
use mbuf::{Packet, csum, flags};

use crate::Family;
use crate::addr::{In6, router_family, v4_of};
use crate::arp::{self, Resolved};
use crate::ether::{self, Header};
use crate::ifnet::Net;
use crate::lltable::lle;
use crate::netisr::Proto;

/// Sends packet `m` of `family` out of interface `ifindex` towards
/// `nexthop` (a gateway if `is_gw`, else the destination); `now` is the
/// uptime clock ARP's entries run on. A packet waiting for ARP is held
/// and counts as sent.
///
/// # Errors
///
/// `ENETDOWN` if the interface is not up and running, `ENXIO` if it is
/// gone, ARP's errors (`EHOSTDOWN`, `EHOSTUNREACH`, ...), `EAFNOSUPPORT`
/// for an interface that carries neither.
pub fn output(
    n: &mut Net,
    ifindex: u16,
    family: Family,
    nexthop: &In6,
    is_gw: bool,
    m: Packet,
    now: u64,
) -> Result<(), Errno> {
    output_in(n, ifindex, family, nexthop, is_gw, m, now, false).map(|_| ())
}

/// A finished Ethernet frame to send once the lock is let go: what the
/// guard's release would send from the frame queue, without the queue
/// (the queue is for a frame that must wait for the release's other work).
pub struct Direct {
    pub link: alloc::sync::Arc<dyn crate::link::Link>,
    pub flags: u32,
    pub m: Packet,
    /// An IPv4 unicast frame's next hop as the table had it, for a
    /// sender to send the next frame to the same address without it
    /// (`inp_route`'s `ro_lle`).
    pub neighbor: Option<Neighbor>,
}

/// A resolved neighbor, valid while the tables are as they were
/// ([`crate::announce::NetLock::generation`]) and until `expire`.
#[derive(Debug, Clone)]
pub struct Neighbor {
    /// The interface's flags and link-layer address.
    pub ifflags: u32,
    pub src: [u8; 6],
    /// The neighbor's link-layer address.
    pub dst: [u8; 6],
    /// Seconds of uptime it is good until, `u64::MAX` for a static entry.
    pub expire: u64,
    /// Set on each use, for ARP's timer to see (`r_skip_req`).
    pub used: alloc::sync::Arc<core::sync::atomic::AtomicBool>,
}

impl core::fmt::Debug for Direct {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Direct")
            .field("flags", &self.flags)
            .field("len", &self.m.len())
            .finish_non_exhaustive()
    }
}

/// [`output`] for a caller that sends the frame itself after letting go of
/// the lock: an Ethernet frame that needs nothing from the release (no
/// bridge, no VLAN priority) comes back as [`Direct`]; any other goes in
/// the frame queue as usual, and `None` comes back.
///
/// # Errors
///
/// As [`output`].
#[allow(clippy::too_many_arguments)]
pub fn output_direct(
    n: &mut Net,
    ifindex: u16,
    family: Family,
    nexthop: &In6,
    is_gw: bool,
    m: Packet,
    now: u64,
) -> Result<Option<Direct>, Errno> {
    output_in(n, ifindex, family, nexthop, is_gw, m, now, true)
}

#[allow(clippy::too_many_arguments)]
fn output_in(
    n: &mut Net,
    ifindex: u16,
    family: Family,
    nexthop: &In6,
    is_gw: bool,
    m: Packet,
    now: u64,
    direct: bool,
) -> Result<Option<Direct>, Errno> {
    let ifp = n.by_index(ifindex).ok_or(Errno::ENXIO)?;
    if ifp.flags & (iff::UP | iff::RUNNING) != iff::UP | iff::RUNNING {
        return Err(Errno::ENETDOWN);
    }
    let (ifty, ifflags, lladdr) = (ifp.ty, ifp.flags, ifp.lladdr);
    match ifty {
        IFT_LOOP => {
            n.txq.push((ifindex, Some(family), m));
            Ok(None)
        }
        // A point-to-point link with no link layer (`tunoutput`): the
        // packet as it is, with its family.
        IFT_PPP => {
            if let Some(l) = &ifp.link.0 {
                l.ready()?;
            }
            n.txq.push((ifindex, Some(family), m));
            Ok(None)
        }
        // A tunnel (`wg_output`, `gif_output`), which tells the source of a packet that it
        // cannot take, as well as its sender.
        IFT_WIREGUARD | IFT_GIF => {
            let l = ifp.link.0.as_ref().ok_or(Errno::ENXIO)?;
            let r = l.admit(n, ifindex, family, &m);
            n.txq.push((ifindex, Some(family), m));
            r.map(|()| None)
        }
        t if ether::is_ether(t) => {
            let src = lladdr.ok_or(Errno::EAFNOSUPPORT)?;
            let mut slot = Some(m);
            let dst = match router_family(family, nexthop) {
                Family::Inet => {
                    match arp::resolve(n, ifindex, is_gw, &mut slot, v4_of(nexthop), now)? {
                        Resolved::Addr(a) => a,
                        // `ether_output` turns `EWOULDBLOCK` into success.
                        Resolved::Held => return Ok(None),
                    }
                }
                Family::Inet6 => match resolve6(n, ifindex, nexthop, &mut slot)? {
                    Resolved::Addr(a) => a,
                    Resolved::Held => return Ok(None),
                },
            };
            let Some(mut m) = slot else {
                return Ok(None);
            };
            let ty = match family {
                Family::Inet => ether::ty::IP,
                Family::Inet6 => ether::ty::IPV6,
            };
            // What the next frame to this address needs, if the entry is
            // one `arp::resolve` takes as it is.
            let neighbor = (direct
                && family == Family::Inet
                && m.hdr.flags & (flags::BCAST | flags::MCAST) == 0)
                .then(|| n.lle(ifindex, Family::Inet, nexthop))
                .flatten()
                .filter(|e| {
                    e.flags & lle::VALID != 0
                        && (e.flags & lle::STATIC != 0 || e.expire > now)
                        && e.lladdr == dst
                })
                .map(|e| Neighbor {
                    ifflags,
                    src,
                    dst,
                    expire: if e.flags & lle::STATIC != 0 {
                        u64::MAX
                    } else {
                        e.expire
                    },
                    used: alloc::sync::Arc::clone(&e.used),
                });
            // A broadcast on a simplex interface does not come back from
            // the wire: a copy goes up as if it had (`if_simloop`).
            if m.hdr.flags & flags::BCAST != 0
                && ifflags & iff::SIMPLEX != 0
                && let Ok(mut c) = m.copy()
            {
                looped_csum(&mut c);
                c.hdr.rcvif = ifindex;
                let proto = match family {
                    Family::Inet => Proto::Ip,
                    Family::Inet6 => {
                        c.hdr.flags |= flags::LOOP;
                        Proto::Ipv6
                    }
                };
                n.isrq.push((proto, c));
            }
            ether::encap(&mut m, &Header { dst, src, ty })?;
            can_send(n, ifindex)?;
            if direct
                && m.hdr.flags & flags::VLANTAG == 0
                && let Some(i) = n.by_index(ifindex)
                && i.bridge.is_none()
                && i.pcp == crate::ifnet::PCP_NONE
                && let Some(link) = i.link.0.clone()
            {
                return Ok(Some(Direct {
                    link,
                    flags: i.flags,
                    m,
                    neighbor,
                }));
            }
            n.txq.push((ifindex, None, m));
            Ok(None)
        }
        // `lagg_port_output`.
        IFT_IEEE8023ADLAG => Err(Errno::ENETDOWN),
        _ => Err(Errno::EAFNOSUPPORT),
    }
}

/// Tells the sender of a frame of a `vlan` whose parent is down
/// (`vlan_transmit`), and of a `lagg` with no port that is up.
pub(crate) fn can_send(n: &Net, ifindex: u16) -> Result<(), Errno> {
    match n.by_index(ifindex) {
        Some(i) if i.ty == IFT_L2VLAN || i.dname == crate::lagg::NAME => {
            i.link.0.as_ref().map_or(Ok(()), |l| l.ready())
        }
        _ => Ok(()),
    }
}

/// An IPv6 next hop's link-layer address (`nd6_resolve`): a multicast
/// group's mapped address, else what neighbor discovery finds, which may
/// hold the packet while it solicits the neighbor.
fn resolve6(
    n: &mut Net,
    ifindex: u16,
    nexthop: &In6,
    m: &mut Option<Packet>,
) -> Result<Resolved, Errno> {
    if n.by_index(ifindex)
        .is_some_and(|i| i.nd6_flags & abi::net::nd6_iff::IFDISABLED != 0)
    {
        return Err(Errno::ENETDOWN);
    }
    if m.as_ref().is_some_and(|m| m.hdr.flags & flags::MCAST != 0) || nexthop[0] == 0xff {
        // `ETHER_MAP_IPV6_MULTICAST`.
        return Ok(Resolved::Addr([
            0x33,
            0x33,
            nexthop[12],
            nexthop[13],
            nexthop[14],
            nexthop[15],
        ]));
    }
    match crate::in6_hooks() {
        Some(h) => (h.resolve)(n, ifindex, nexthop, m),
        None => n
            .lle(ifindex, Family::Inet6, nexthop)
            .filter(|e| e.flags & crate::lltable::lle::VALID != 0)
            .map(|e| Resolved::Addr(e.lladdr))
            .ok_or(Errno::EHOSTUNREACH),
    }
}

/// `update_mbuf_csumflags`: what a looped copy's sender left for the
/// device to do is taken as done.
fn looped_csum(m: &mut Packet) {
    if m.hdr.csum_flags & (csum::IP_UDP | csum::IP_TCP) != 0 {
        m.hdr.csum_flags |= csum::DATA_VALID | csum::PSEUDO_HDR;
        m.hdr.csum_data = 0xffff;
    }
    if m.hdr.csum_flags & csum::IP != 0 {
        m.hdr.csum_flags |= csum::IP_CHECKED | csum::IP_VALID;
    }
}
