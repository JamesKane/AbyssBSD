// SPDX-License-Identifier: BSD-2-Clause
//! Makes a packet of one IP version one of the other (`af-to`): the addresses
//! that hold an IPv4 one (RFC 6052), and the headers and ICMP messages (RFC
//! 7915).
//!
//! Behavior reference: sys/netpfil/pf/inet_nat64.c, pf.c
//! (`pf_translate_icmp_af`, `pf_change_icmp_af`, `pf_translate_af`,
//! `pf_change_ap`).

use mbuf::{NoBufs, Packet, csum};

use crate::packet::{Described, Ends, Head, Inner, proto};
use crate::rewrite::{Shift, word};
use crate::rule::{INET, INET6};

/// What a packet, or the one an ICMP error is about, becomes in the other
/// version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Far {
    pub(crate) family: u8,
    pub(crate) proto: u8,
    pub(crate) ends: Ends,
}

/// The protocol of the same messages in the other version.
pub(crate) fn proto_of(p: u8) -> u8 {
    match p {
        proto::ICMP => proto::ICMP6,
        proto::ICMP6 => proto::ICMP,
        p => p,
    }
}

/// The first bits of `prefix` that are its own.
fn mask(bits: usize) -> u32 {
    u32::MAX
        .checked_shl(32 - u32::try_from(bits.min(32)).unwrap_or(32))
        .unwrap_or(0)
}

fn four(a: &[u8; 16], at: usize) -> u32 {
    u32::from_be_bytes([a[at], a[at + 1], a[at + 2], a[at + 3]])
}

/// Where the four octets of an IPv4 address are behind a prefix of `bits`:
/// octet 8 is passed over.
fn places(bits: usize) -> Option<[usize; 4]> {
    matches!(bits, 32 | 40 | 48 | 56 | 64 | 96).then(|| {
        core::array::from_fn(|i| {
            let at = bits / 8 + i;
            if bits <= 64 && at >= 8 { at + 1 } else { at }
        })
    })
}

/// `inet_nat64_inet`: the IPv4 address in `a` behind a prefix of `bits`; of
/// one longer than 96 bits the prefix's own bits stay.
pub(crate) fn extract(a: &[u8; 16], prefix: &[u8; 16], bits: usize) -> Option<[u8; 16]> {
    let mut out = [0; 16];
    if let Some(at) = places(bits) {
        for (o, i) in out.iter_mut().zip(at) {
            *o = a[i];
        }
        return Some(out);
    }
    let m = mask(bits.checked_sub(96)?);
    let n = four(a, 12) & !m | four(prefix, 12) & m;
    out[..4].copy_from_slice(&n.to_be_bytes());
    Some(out)
}

/// `inet_nat64_inet6`: `prefix`, `bits` of it, with the IPv4 address `a`.
pub(crate) fn embed(a: &[u8; 16], prefix: &[u8; 16], bits: usize) -> Option<[u8; 16]> {
    let mut out = *prefix;
    if let Some(at) = places(bits) {
        out[8] = 0;
        for (i, b) in at.into_iter().zip(a) {
            out[i] = *b;
        }
        return Some(out);
    }
    let m = mask(bits.checked_sub(96)?);
    let n = four(a, 0) & !m | four(prefix, 12) & m;
    out[12..].copy_from_slice(&n.to_be_bytes());
    Some(out)
}

/// `inet_nat46_inet`: an IPv4 address of `net`, `bits` of it, whose rest is
/// the end of the IPv6 address `a`.
pub(crate) fn onto(a: &[u8; 16], net: &[u8; 16], bits: usize) -> [u8; 16] {
    let m = mask(bits);
    // A net of all there is leaves the address as it was.
    let n = four(a, 12) & !m | four(net, 0) & m;
    let mut out = [0; 16];
    out[..4].copy_from_slice(&n.to_be_bytes());
    out
}

/// `pf_translate_icmp_af`: the start of an ICMP message, in the version of
/// `family`; none if that has nothing like it.
fn message(h: [u8; 8], family: u8) -> Option<[u8; 8]> {
    let [ty, code, a, b, rest @ ..] = h;
    let mut rest = u32::from_be_bytes(rest);
    let (ty, code) = if family == INET {
        match (ty, code) {
            (128, c) => (8, c),
            (129, c) => (0, c),
            // No route, beyond scope, address; forbidden; port.
            (1, 0 | 2 | 3) => (3, 1),
            (1, 1) => (3, 10),
            (1, 4) => (3, 3),
            (2, _) => {
                rest = rest.saturating_sub(20).min(0xffff);
                (3, 4)
            }
            (3, c) => (11, c),
            (4, 0) => {
                // Where in the header; in ICMP the first byte says it.
                rest = match rest {
                    0 => 0,
                    1 => 1,
                    4 | 5 => 2,
                    6 => 9,
                    7 => 8,
                    8..24 => 12,
                    24..40 => 16,
                    _ => return None,
                } << 24;
                (12, 0)
            }
            // The next header: a protocol nobody has there.
            (4, 1) => (3, 2),
            _ => return None,
        }
    } else {
        match (ty, code) {
            (8, c) => (128, c),
            (0, c) => (129, c),
            (3, 0 | 1 | 5..=8 | 11 | 12) => (1, 0),
            (3, 3) => (1, 4),
            (3, 9 | 10 | 13 | 15) => (1, 1),
            (3, 2) => {
                rest = 6;
                (4, 1)
            }
            (3, 4) => {
                rest = (rest & 0xffff) + 20;
                (2, 0)
            }
            (11, c) => (3, c),
            (12, 0 | 2) => {
                rest = match rest >> 24 {
                    n @ (0 | 1) => n,
                    2 | 3 => 4,
                    8 => 7,
                    9 => 6,
                    12..16 => 8,
                    16..20 => 24,
                    _ => return None,
                };
                (4, 0)
            }
            _ => return None,
        }
    };
    let [c, d, e, f] = rest.to_be_bytes();
    Some([ty, code, a, b, c, d, e, f])
}

/// Whether the other version has a message like the ICMP one that `p` is, or
/// it is none.
pub(crate) fn has_like(m: &Packet, p: &Described) -> bool {
    !matches!(p.head, Head::Icmp { .. }) || message(eight(m, p.off), other(p.family)).is_some()
}

fn other(family: u8) -> u8 {
    if family == INET { INET6 } else { INET }
}

fn eight(m: &Packet, off: usize) -> [u8; 8] {
    let mut b = [0; 8];
    m.data.copy_out(off, &mut b);
    b
}

/// The headers put in front of what is left of a packet.
struct Front {
    b: [u8; 88],
    n: usize,
}

impl Front {
    fn new() -> Self {
        Self { b: [0; 88], n: 0 }
    }

    fn put(&mut self, b: &[u8]) {
        for (to, from) in self.b.iter_mut().skip(self.n).zip(b) {
            *to = *from;
        }
        self.n += b.len();
    }

    fn bytes(&self) -> &[u8] {
        &self.b[..self.n]
    }

    /// An IP header.
    fn ip(&mut self, h: &Ip<'_>) {
        let to = h.to;
        if to.family == INET6 {
            let len = u16::try_from(h.len).unwrap_or(0).to_be_bytes();
            let (hi, lo) = (h.tos >> 4, h.tos << 4);
            self.put(&[0x60 | hi, lo, 0, 0, len[0], len[1], to.proto, h.hops]);
            self.put(&to.ends.addr[0]);
            self.put(&to.ends.addr[1]);
            return;
        }
        let mut b = [0; 20];
        (b[0], b[1]) = (0x45, h.tos);
        let len = u16::try_from(h.len + b.len()).unwrap_or(0);
        b[2..4].copy_from_slice(&len.to_be_bytes());
        b[4..6].copy_from_slice(&h.id.to_be_bytes());
        b[6] = if h.whole { 0x40 } else { 0 };
        (b[8], b[9]) = (h.hops, to.proto);
        b[12..16].copy_from_slice(&to.ends.addr[0][..4]);
        b[16..].copy_from_slice(&to.ends.addr[1][..4]);
        let mut s = Shift::default();
        s.change(&[0; 20], &b);
        // Over nothing it is all ones.
        b[10..12].copy_from_slice(&s.sum(0xffff).to_be_bytes());
        self.put(&b);
    }
}

/// What an IP header says.
struct Ip<'a> {
    to: &'a Far,
    tos: u8,
    hops: u8,
    id: u16,
    /// It is not to be cut.
    whole: bool,
    /// How much is behind it.
    len: usize,
}

const fn header(family: u8) -> usize {
    if family == INET { 20 } else { 40 }
}

/// How long the headers of a packet that an error is about may be.
const MOST: usize = 256;

/// How long `p` is in the other version; `inner` if it is an ICMP error.
pub(crate) fn len(p: &Described, inner: Option<&Inner>) -> usize {
    let total = usize::try_from(p.total).unwrap_or(0);
    let to = header(other(p.family));
    let behind = total.saturating_sub(p.off);
    match inner {
        None => to + behind,
        Some(i) => to + (behind + to).saturating_sub(i.off - i.at),
    }
}

/// The type of service, or the traffic class, and the time to live of the
/// header at `at`.
fn tos_and_hops(m: &Packet, at: usize, family: u8) -> (u8, u8) {
    let mut h = [0; 9];
    m.data.copy_out(at, &mut h);
    if family == INET {
        (h[1], h[8])
    } else {
        (h[0] << 4 | h[1] >> 4, h[7])
    }
}

/// How many hops packet `m` of `family` has left.
pub(crate) fn hops(m: &Packet, family: u8) -> u8 {
    tos_and_hops(m, 0, family).1
}

/// `IPV6_DEFHLIM`: no more in a header made here for IPv6.
fn clamped(hops: u8, family: u8) -> u8 {
    if family == INET6 && (hops == 0 || hops > 64) {
        64
    } else {
        hops
    }
}

/// What a sum that covers the addresses `from`, a length and a protocol has
/// of them (RFC 8200, section 8.1).
fn pseudo(s: &mut Shift, family: u8, ends: &Ends, (proto, len): (u8, usize), old: bool) {
    let n = if family == INET { 4 } else { 16 };
    let len = u32::try_from(len).unwrap_or(0).to_be_bytes();
    let last = [0, proto];
    for part in [&ends.addr[0][..n], &ends.addr[1][..n], &len, &last] {
        let none = &[0; 16][..part.len()];
        if old {
            s.change(part, none);
        } else {
            s.change(none, part);
        }
    }
}

/// Makes `m`, which is `p`, packet `to` of the other version; with `inner`,
/// `m` is an ICMP error about that, which is to become `to`. It has gone
/// `less` hops more. False if there is nothing like it.
///
/// # Errors
///
/// No memory for the new headers; it is not to be sent then.
pub(crate) fn rewrite(
    m: &mut Packet,
    p: &Described,
    inner: Option<&Inner>,
    to: &Far,
    (less, id): (u8, u32),
) -> Result<bool, NoBufs> {
    let (tos, ttl) = tos_and_hops(m, 0, p.family);
    let [a, b, c, d] = id.to_be_bytes();
    let ids = [u16::from_be_bytes([a, b]), u16::from_be_bytes([c, d])];
    let total = usize::try_from(p.total).unwrap_or(0);
    let mut front = Front::new();
    let mut outer = Ip {
        to,
        tos,
        hops: clamped(ttl, to.family).saturating_sub(less),
        id: ids[0],
        whole: false,
        len: total.saturating_sub(p.off),
    };
    let before = Ends {
        addr: [p.src, p.dst],
        port: [0; 2],
    };
    let Some(i) = inner else {
        front.ip(&outer);
        if let Head::Icmp { query, .. } = p.head {
            let old = eight(m, p.off);
            let Some(mut new) = message(old, to.family) else {
                return Ok(false);
            };
            if let Some(q) = query {
                let id = to.ends.port[usize::from(!q.asks)];
                new[4..6].copy_from_slice(&id.to_be_bytes());
            }
            let mut s = Shift::default();
            s.change(&old, &new);
            shift_pseudo(&mut s, (p, &before, outer.len), (to, outer.len));
            let sum = s.sum(u16::from_be_bytes([old[2], old[3]]));
            new[2..4].copy_from_slice(&sum.to_be_bytes());
            m.data.copy_in(p.off, &new)?;
        } else {
            transport(m, p, to, outer.len)?;
        }
        return replace(m, p.off, &front, p.family).map(|()| true);
    };
    // The error goes the other way than the packet it is about. Who in the
    // old internet tells of it still shows, in the last bits.
    let mut ends = Ends {
        addr: [to.ends.addr[1], to.ends.addr[0]],
        port: [0; 2],
    };
    if to.family == INET6 {
        ends.addr[0][12..].copy_from_slice(&p.src[..4]);
    }
    let error = Far {
        family: to.family,
        proto: proto_of(p.proto),
        ends,
    };
    let old = eight(m, p.off);
    let Some(mut new) = message(old, to.family) else {
        return Ok(false);
    };
    let (mut about, about_total) = quoted(m, i, p.family);
    let hlen = i.off - i.at;
    if hlen > MOST {
        return Ok(false);
    }
    about.to = to;
    about.id = ids[1];
    about.hops = clamped(about.hops, to.family);
    about.len = about_total.saturating_sub(hlen);
    let before_len = outer.len;
    outer.to = &error;
    outer.len = (before_len + header(to.family)).saturating_sub(hlen);
    // All that the error's sum is over and that changes.
    let mut s = Shift::default();
    s.change(&old, &new);
    let mut h = [0u8; MOST];
    let h = &mut h[..hlen];
    m.data.copy_out(i.at, h);
    s.change(h, &[0; MOST][..hlen]);
    let mut inside = Front::new();
    inside.ip(&about);
    s.change(&[0; 40][..inside.n], inside.bytes());
    quoted_ports(m, i, to, &mut s)?;
    shift_pseudo(&mut s, (p, &before, before_len), (&error, outer.len));
    let sum = s.sum(u16::from_be_bytes([old[2], old[3]]));
    new[2..4].copy_from_slice(&sum.to_be_bytes());
    front.ip(&outer);
    front.put(&new);
    front.put(inside.bytes());
    replace(m, i.off, &front, p.family).map(|()| true)
}

/// ICMPv6's sum is over the addresses, ICMP's is not.
fn shift_pseudo(s: &mut Shift, old: (&Described, &Ends, usize), new: (&Far, usize)) {
    let (p, ends, len) = old;
    if p.family == INET6 {
        pseudo(s, INET6, ends, (p.proto, len), true);
    }
    let (to, len) = new;
    if to.family == INET6 {
        pseudo(s, INET6, &to.ends, (to.proto, len), false);
    }
}

/// The header of the packet that an error is about, as it is, and how long
/// that packet was.
fn quoted(m: &Packet, i: &Inner, family: u8) -> (Ip<'static>, usize) {
    const NOBODY: &Far = &Far {
        family: INET,
        proto: 0,
        ends: Ends {
            addr: [[0; 16]; 2],
            port: [0; 2],
        },
    };
    let (_, hops) = tos_and_hops(m, i.at, family);
    let total = if family == INET {
        usize::from(word(m, i.at + 2))
    } else {
        header(INET6) + usize::from(word(m, i.at + 4))
    };
    let h = Ip {
        to: NOBODY,
        tos: 0,
        hops,
        id: 0,
        whole: true,
        len: 0,
    };
    (h, total)
}

/// The ports of the packet that an error is about, or an echo's type and
/// identifier, and its own sum if that is among the bytes that are there.
fn quoted_ports(m: &mut Packet, i: &Inner, to: &Far, s: &mut Shift) -> Result<(), NoBufs> {
    let old = eight(m, i.off);
    let mut new = old;
    match i.proto {
        proto::ICMP | proto::ICMP6 => {
            if let Some(n) = message(old, to.family) {
                new = n;
            }
            let id = to.ends.port[usize::from(i.asks == Some(false))];
            new[4..6].copy_from_slice(&id.to_be_bytes());
        }
        proto::TCP | proto::UDP => {
            for (at, port) in to.ends.port.iter().enumerate() {
                new[2 * at..2 * at + 2].copy_from_slice(&port.to_be_bytes());
            }
            if i.proto == proto::UDP && old[6..] != [0; 2] {
                let mut own = Shift::default();
                own.change(&old[..4], &new[..4]);
                addresses(&mut own, &i.ends, other(to.family), to);
                let sum = own.sum(u16::from_be_bytes([old[6], old[7]]));
                new[6..].copy_from_slice(&sum.to_be_bytes());
            }
        }
        _ => return Ok(()),
    }
    s.change(&old, &new);
    m.data.copy_in(i.off, &new)
}

/// From the addresses of `from`, of `family`, to those of `to`.
fn addresses(s: &mut Shift, from: &Ends, family: u8, to: &Far) {
    let n = if family == INET { 4 } else { 16 };
    let k = if to.family == INET { 4 } else { 16 };
    for (a, b) in from.addr.iter().zip(&to.ends.addr) {
        s.change(&a[..n], &[0; 16][..n]);
        s.change(&[0; 16][..k], &b[..k]);
    }
}

/// The transport header of `m`, which is `p` with `len` bytes behind its IP
/// header.
fn transport(m: &mut Packet, p: &Described, to: &Far, len: usize) -> Result<(), NoBufs> {
    if !matches!(p.head, Head::Tcp { .. } | Head::Udp { .. }) {
        return Ok(());
    }
    let from = p.ends();
    let mut ports = Shift::default();
    for i in 0..2 {
        ports.port(from.port[i], to.ends.port[i]);
        let b = to.ends.port[i].to_be_bytes();
        m.data.copy_in(p.off + 2 * i, &b)?;
    }
    let sum = match p.proto {
        proto::TCP => p.off + 16,
        proto::UDP => p.off + 6,
        // SCTP's is over other things.
        _ => return Ok(()),
    };
    let mut all = Shift::default();
    addresses(&mut all, &from, p.family, to);
    let is_udp = p.proto == proto::UDP;
    let later = csum::IP_TCP | csum::IP_UDP | csum::IP6_TCP | csum::IP6_UDP;
    let old = word(m, sum);
    let new = if m.hdr.csum_flags & later != 0 {
        // What is there is the sum over the addresses alone; the interface
        // does the rest.
        !all.sum(!old)
    } else if is_udp && old == 0 {
        if to.family == INET {
            return Ok(());
        }
        // It has none, and with IPv6 must: the way out makes it.
        let mut s = Shift::default();
        pseudo(&mut s, INET6, &to.ends, (proto::UDP, len), false);
        m.hdr.csum_flags |= csum::IP_UDP;
        m.hdr.csum_data = 6;
        !s.sum(0xffff)
    } else {
        all.add(ports);
        all.sum(old)
    };
    let new = if new == 0 && is_udp { 0xffff } else { new };
    m.data.copy_in(sum, &new.to_be_bytes())
}

/// `front` in place of the first `n` bytes of `m`, which was of `family`; what
/// the interface is still to do is said in the other version's way.
fn replace(m: &mut Packet, n: usize, front: &Front, family: u8) -> Result<(), NoBufs> {
    m.data.trim_front(n);
    let to = m.prepend(front.n)?;
    for (to, from) in to.iter_mut().zip(front.bytes()) {
        *to = *from;
    }
    let f = &mut m.hdr.csum_flags;
    let pairs = [(csum::IP_TCP, csum::IP6_TCP), (csum::IP_UDP, csum::IP6_UDP)];
    for (four, six) in pairs {
        let (from, to) = if family == INET {
            (four, six)
        } else {
            (six, four)
        };
        if *f & from != 0 {
            *f = *f & !from | to;
        }
    }
    *f &= !(csum::IP | csum::IP_CHECKED | csum::IP_VALID | csum::IP_TSO | csum::IP6_TSO);
    Ok(())
}
