// SPDX-License-Identifier: BSD-2-Clause
//! What a packet filter answers with in a host's place: a TCP segment, or an
//! ICMP error about a packet it refused.
//!
//! Behavior reference: sys/netpfil/pf/pf.c (`pf_build_tcp`, `pf_send_icmp`,
//! `pf_intr`, `pf_check_proto_cksum`).

use alloc::sync::Arc;

use mbuf::{Packet, csum, flags};
use net::Vnet;
use net::netisr::Proto;
use net::pfil::{Answer, Onward, Segment};

use crate::cksum;
use crate::in6::{self, is_zoned};
use crate::ip::proto;
use crate::state::{self, bandlim};
use crate::{icmp, icmp6, ip, ip6, pcb};

/// `IPTOS_LOWDELAY`.
const LOW_DELAY: u8 = 0x10;

/// [`net::pfil::Answering::send`].
pub(crate) fn send(vnet: &Arc<Vnet>, a: Answer) {
    match a {
        Answer::Tcp(s) => tcp(vnet, &s),
        Answer::Error {
            mut m,
            ty,
            code,
            v6,
            mtu,
            filtered,
        } => {
            if !filtered {
                m.hdr.flags |= flags::SKIP_FIREWALL;
            }
            if v6 {
                icmp6::error(vnet, m, ty, code, mtu as usize);
            } else {
                icmp::error(vnet, m, ty, code, [0; 4], mtu);
            }
        }
    }
}

/// [`net::pfil::Answering::carry`]: the end of `pf_route` and `pf_route6`. Who
/// sent the packet is told of nothing here: it is lost, as on the way.
pub(crate) fn carry(vnet: &Arc<Vnet>, o: Onward) {
    let _ = if o.v6 {
        ip6::carry(vnet, o.m, o.ifindex, o.router)
    } else {
        ip::carry(vnet, o.m, o.ifindex, o.router)
    };
}

/// [`net::pfil::Answering::may_tell`]. ICMPv6 sees to it as it makes the
/// error.
pub(crate) fn may_tell(vnet: &Arc<Vnet>, v6: bool) -> bool {
    v6 || icmp::bandlim(state::of(vnet), bandlim::UNREACH)
}

/// [`net::pfil::Answering::owner`].
pub(crate) fn owner(vnet: &Arc<Vnet>, e: &net::pfil::Ends) -> Option<net::pfil::Owner> {
    let table = if e.tcp { &pcb::TCB } else { &pcb::UDB };
    let ([from, to], [fport, tport]) = (&e.addr, e.port);
    let t = table.lock();
    let p = if e.v6 {
        t.lookup6(vnet.id, from, fport, to, tport, true)
    } else {
        let four = |a: &[u8; 16]| [a[0], a[1], a[2], a[3]];
        t.lookup4(vnet.id, four(from), fport, four(to), tport, true)
    };
    p.map(|p| net::pfil::Owner {
        uid: p.uid,
        gid: p.gid,
    })
}

/// `pf_check_proto_cksum`. A checksum that the sender left to the interface
/// is as good as made: FreeBSD's `pf` finds it wrong, and so answers nobody
/// on this host or across an `epair`, whatever the rule says.
pub(crate) fn is_whole(m: &Packet, v6: bool, off: usize, len: usize) -> bool {
    let f = m.hdr.csum_flags;
    if f & (csum::IP_TCP | csum::IP6_TCP) != 0 {
        return true;
    }
    if f & csum::DATA_VALID != 0 && f & csum::PSEUDO_HDR != 0 {
        return m.hdr.csum_data == 0xffff;
    }
    let sum = if v6 {
        ip6::cksum6(m, proto::TCP, off, len)
    } else {
        let (mut src, mut dst) = ([0; 4], [0; 4]);
        m.data.copy_out(12, &mut src);
        m.data.copy_out(16, &mut dst);
        let s = cksum::pseudo4(src, dst, proto::TCP, len) + cksum::sum_chain(&m.data, off, len);
        !cksum::fold(s)
    };
    sum == 0
}

/// `pf_send_ip_direct`: to this host's own input, past the filter: on its
/// way in by `lo0`, the rule that refused the packet would refuse this.
fn to_self(vnet: &Arc<Vnet>, mut m: Packet, v6: bool) {
    m.hdr.flags |= flags::SKIP_FIREWALL;
    m.hdr.csum_flags = csum::DATA_VALID | csum::PSEUDO_HDR;
    m.hdr.csum_data = 0xffff;
    let to = if v6 {
        m.hdr.flags |= flags::LOOP;
        Proto::Ipv6
    } else {
        m.hdr.csum_flags |= csum::IP_CHECKED | csum::IP_VALID;
        Proto::Ip
    };
    let _ = vnet.netisr.queue(to, m);
}

/// `pf_build_tcp`, and its way out.
fn tcp(vnet: &Arc<Vnet>, s: &Segment) {
    let mut t = [0u8; 24];
    t[..2].copy_from_slice(&s.ports[0].to_be_bytes());
    t[2..4].copy_from_slice(&s.ports[1].to_be_bytes());
    t[4..8].copy_from_slice(&s.seq.to_be_bytes());
    t[8..12].copy_from_slice(&s.ack.to_be_bytes());
    t[13] = s.flags;
    t[14..16].copy_from_slice(&s.window.to_be_bytes());
    // The largest segment is its only option.
    t[20..22].copy_from_slice(&[2, 4]);
    t[22..24].copy_from_slice(&s.size.to_be_bytes());
    let n: u8 = if s.size == 0 { 20 } else { 24 };
    t[12] = (n / 4) << 4;
    let t = &mut t[..n.into()];
    let hlen = if s.v6 { 40 } else { 20 };
    let Ok(mut m) = Packet::for_output(hlen + t.len()) else {
        return;
    };
    m.hdr.fib = s.fib;
    m.hdr.tag = s.tag;
    let four = |a: &[u8; 16]| [a[0], a[1], a[2], a[3]];
    let (src, dst) = (four(&s.src), four(&s.dst));
    let here = {
        let section = net::view::enter();
        let v = vnet.net.view(&section);
        m.hdr.rcvif = v.loif();
        if s.v6 {
            in6::is_local(v, &s.dst)
        } else {
            v.is_local4(&dst)
        }
    };
    if s.unfiltered {
        m.hdr.flags |= flags::SKIP_FIREWALL;
    }
    if s.v6 {
        let h = ip6::Ip6::new(proto::TCP, s.src, s.dst, n.into(), crate::udp::hops(-1), 0);
        if m.data.extend_from_slice(&h.bytes()).is_err() || m.data.extend_from_slice(t).is_err() {
            return;
        }
        let sum = ip6::cksum6(&m, proto::TCP, hlen, t.len());
        if m.data.copy_in(hlen + 16, &sum.to_be_bytes()).is_err() {
            return;
        }
        if here {
            return to_self(vnet, m, true);
        }
        let zone = if is_zoned(&s.dst) { s.zone } else { 0 };
        let o = ip6::Opts6 {
            fib: s.fib,
            zone,
            src_zone: if is_zoned(&s.src) { s.zone } else { 0 },
            ..ip6::Opts6::default()
        };
        let _ = ip6::output(vnet, m, &o);
        return;
    }
    let sum = !cksum::fold(cksum::pseudo4(src, dst, proto::TCP, t.len()) + cksum::sum(t));
    t[16..18].copy_from_slice(&sum.to_be_bytes());
    let ttl = if s.ttl == 0 {
        state::of(vnet).conf.hops()
    } else {
        s.ttl
    };
    let mut h = ip::Ip::new(proto::TCP, src, dst, 20 + u16::from(n), ttl, LOW_DELAY);
    if state::on(&state::of(vnet).tcp.conf.path_mtu_discovery) {
        h.off = ip::DF;
    }
    if m.data.extend_from_slice(&h.bytes()).is_err() || m.data.extend_from_slice(t).is_err() {
        return;
    }
    if here {
        return to_self(vnet, m, false);
    }
    let o = ip::Opts {
        fib: s.fib,
        ..ip::Opts::default()
    };
    let _ = ip::output(vnet, m, &o);
}
