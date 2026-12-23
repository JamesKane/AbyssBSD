// SPDX-License-Identifier: BSD-2-Clause
//! What a filter needs to know of a packet (`struct pf_pdesc`), read once
//! with every length checked. One that does not parse is dropped, with why.
//!
//! Behavior reference: sys/netpfil/pf/pf.c (`pf_setup_pdesc`,
//! `pf_walk_header`, `pf_walk_header6`, `pf_walk_option`,
//! `pf_walk_option6`, `pf_scan_sctp`), pf_norm.c (`pf_normalize_ip`,
//! `pf_normalize_ip6`, `pf_normalize_tcp`), as far as they apply without
//! `scrub` rules.

use mbuf::{Packet, csum};

use crate::rule::{INET, INET6};

/// Why a packet was dropped: places in `REASONS` (`PFRES_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Reason {
    Match = 0,
    Fragment = 2,
    Short = 3,
    Normalize = 4,
    Memory = 5,
    IpOption = 8,
    /// Not counted: past the last of them (`PFRES_MAX`).
    None = 17,
}

pub(crate) mod proto {
    pub(crate) const HOP_BY_HOP: u8 = 0;
    pub(crate) const ICMP: u8 = 1;
    pub(crate) const IGMP: u8 = 2;
    pub(crate) const TCP: u8 = 6;
    pub(crate) const UDP: u8 = 17;
    pub(crate) const ROUTING: u8 = 43;
    pub(crate) const FRAGMENT: u8 = 44;
    pub(crate) const AH: u8 = 51;
    pub(crate) const ICMP6: u8 = 58;
    pub(crate) const DESTINATION: u8 = 60;
    pub(crate) const SCTP: u8 = 132;
}

/// The transport's header, as far as rules look at it. Ports are in the
/// host's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Head {
    Tcp {
        ports: [u16; 2],
        flags: u8,
    },
    /// UDP or SCTP.
    Udp {
        ports: [u16; 2],
    },
    Icmp {
        ty: u8,
        code: u8,
    },
    /// A fragment that is not put together: no transport header is trusted.
    Fragment,
    Other,
}

/// A packet described.
#[derive(Clone, Debug)]
pub(crate) struct Described {
    pub(crate) out: bool,
    /// `AF_INET` or `AF_INET6`.
    pub(crate) family: u8,
    /// An IPv4 address is the first four bytes.
    pub(crate) src: [u8; 16],
    pub(crate) dst: [u8; 16],
    /// Past the extension headers.
    pub(crate) proto: u8,
    /// Without the congestion bits.
    pub(crate) tos: u8,
    /// Its length by its own header.
    pub(crate) total: u32,
    /// Where the transport's header is.
    pub(crate) off: usize,
    pub(crate) head: Head,
    /// IPv4 options, or IPv6 headers that are as suspect: such a packet
    /// passes only by a rule that says `allow-opts`.
    pub(crate) options: bool,
}

/// `PF_HDR_LIMIT`.
const HEADERS: usize = 20;

/// What the walk over a packet's headers found.
#[derive(Debug, Default)]
struct Walk {
    off: usize,
    proto: u8,
    fragment: bool,
    /// `PF_OPT_OTHER` and `PF_OPT_JUMBO`, and `PF_OPT_ROUTER_ALERT`.
    other: bool,
    router_alert: bool,
}

/// `N` bytes at `off` (`pf_pull_hdr`), which must be before `end`.
fn pull<const N: usize>(m: &Packet, off: usize, end: usize) -> Result<[u8; N], Reason> {
    let mut b = [0; N];
    if off + N > end || m.data.copy_out(off, &mut b) != N {
        return Err(Reason::Short);
    }
    Ok(b)
}

/// Describes `m`, which begins with an IPv4 header.
///
/// # Errors
///
/// Why it is to be dropped.
pub(crate) fn describe4(m: &Packet, out: bool) -> Result<Described, Reason> {
    let h: [u8; 20] = pull(m, 0, m.len())?;
    let total = usize::from(u16::from_be_bytes([h[2], h[3]]));
    let hlen = usize::from(h[0] & 0xf) * 4;
    if m.len() < total {
        return Err(Reason::Short);
    }
    if hlen < h.len() || hlen > total {
        return Err(Reason::Normalize);
    }
    // A fragment that may not be one, that is not of whole units, or that
    // ends past what a packet can be.
    let frag = u16::from_be_bytes([h[6], h[7]]);
    let (more, at) = (frag & 0x2000 != 0, usize::from(frag & 0x1fff) * 8);
    if (more || at != 0)
        && (frag & 0x4000 != 0 || (more && (total - hlen) % 8 != 0) || at + total - hlen > 65535)
    {
        return Err(Reason::Fragment);
    }
    let mut w = Walk {
        off: hlen,
        proto: h[9],
        ..Walk::default()
    };
    if hlen > h.len() {
        let mut o = [0u8; 40];
        let o = &mut o[..hlen - h.len()];
        m.data.copy_out(h.len(), o);
        options4(&mut w, o)?;
    }
    let mut dst = [0; 16];
    dst[..4].copy_from_slice(&h[16..20]);
    let mut src = [0; 16];
    src[..4].copy_from_slice(&h[12..16]);
    if w.proto == proto::IGMP {
        // To all hosts a report has a time to live of 1 (RFC 1112).
        if h[8] != 1 && dst[..4] == [224, 0, 0, 1] {
            return Err(Reason::IpOption);
        }
        w.router_alert = false;
    }
    w.fragment = more || at != 0;
    // Behind a later fragment's header is no header.
    if at == 0 {
        authentication4(&mut w, m, total)?;
    }
    let head = transport(&w, m, total, INET, h[8])?;
    Ok(Described {
        out,
        family: INET,
        src,
        dst,
        proto: w.proto,
        tos: h[1] & !3,
        total: u32::try_from(total).unwrap_or(0),
        off: w.off,
        head,
        options: w.other || w.router_alert,
    })
}

/// `pf_walk_option`, over the options in `o`.
fn options4(w: &mut Walk, o: &[u8]) -> Result<(), Reason> {
    let mut at = 0;
    while let Some(&ty) = o.get(at) {
        match ty {
            // `IPOPT_EOL`, `IPOPT_NOP`.
            0 => break,
            1 => {
                at += 1;
                continue;
            }
            // `IPOPT_RA`.
            148 => w.router_alert = true,
            _ => w.other = true,
        }
        let len = usize::from(*o.get(at + 1).ok_or(Reason::IpOption)?);
        if len < 2 || at + len > o.len() {
            return Err(Reason::IpOption);
        }
        at += len;
    }
    // Options that are only padding are suspect.
    if !w.router_alert {
        w.other = true;
    }
    Ok(())
}

/// The authentication headers after an IPv4 header.
fn authentication4(w: &mut Walk, m: &Packet, end: usize) -> Result<(), Reason> {
    for _ in 0..HEADERS {
        if w.proto != proto::AH {
            return Ok(());
        }
        if w.fragment && end < w.off + 8 {
            return Ok(());
        }
        let ah: [u8; 8] = pull(m, w.off, end)?;
        let len = (usize::from(ah[1]) + 2) * 4;
        if end < w.off + len {
            return if w.fragment {
                Ok(())
            } else {
                Err(Reason::Short)
            };
        }
        w.off += len;
        w.proto = ah[0];
    }
    Err(Reason::IpOption)
}

/// Describes `m`, which begins with an IPv6 header.
///
/// # Errors
///
/// Why it is to be dropped.
pub(crate) fn describe6(m: &Packet, out: bool) -> Result<Described, Reason> {
    let h: [u8; 40] = pull(m, 0, m.len())?;
    let plen = usize::from(u16::from_be_bytes([h[4], h[5]]));
    let end = h.len() + plen;
    if m.len() < end {
        return Err(Reason::Short);
    }
    // Jumbograms are not looked into; FreeBSD drops them without a reason.
    if plen == 0 {
        return Err(Reason::None);
    }
    let mut src = [0; 16];
    src.copy_from_slice(&h[8..24]);
    let mut dst = [0; 16];
    dst.copy_from_slice(&h[24..40]);
    let mut w = Walk {
        off: h.len(),
        proto: h[6],
        ..Walk::default()
    };
    headers6(&mut w, m, end, h[7], &src)?;
    // FreeBSD puts these together first, always. Until this does (docs/PF.md,
    // stage F4) none passes: in pieces, a packet would go by the rules about
    // its ports.
    if w.fragment {
        return Err(Reason::Fragment);
    }
    let head = transport(&w, m, end, INET6, h[7])?;
    Ok(Described {
        out,
        family: INET6,
        src,
        dst,
        proto: w.proto,
        tos: (h[0] << 4 | h[1] >> 4) & !3,
        total: u32::try_from(end).unwrap_or(0),
        off: w.off,
        head,
        options: w.other || w.router_alert,
    })
}

/// `pf_walk_header6`. In the first of several fragments a header may be cut
/// off: the packet is then the fragment, and nothing in it.
fn headers6(
    w: &mut Walk,
    m: &Packet,
    end: usize,
    hop_limit: u8,
    src: &[u8; 16],
) -> Result<(), Reason> {
    // Where the fragment header is, of a packet in more than one.
    let mut fragment_at = None;
    let (mut fragments, mut routings) = (0, 0);
    let cut = |w: &mut Walk, at: usize| {
        w.off = at;
        w.proto = proto::FRAGMENT;
        Ok(())
    };
    for n in 0..HEADERS {
        match w.proto {
            proto::ROUTING | proto::DESTINATION => w.other = true,
            proto::HOP_BY_HOP => {
                let e: [u8; 2] = pull(m, w.off, end)?;
                let to = w.off + (usize::from(e[1]) + 1) * 8;
                options6(w, m, (w.off + 2, to), end)?;
            }
            _ => {}
        }
        let need = match w.proto {
            proto::FRAGMENT => {
                fragments += 1;
                if fragments > 1 {
                    return Err(Reason::Fragment);
                }
                let f: [u8; 8] = pull(m, w.off, end)?;
                let field = u16::from_be_bytes([f[2], f[3]]);
                if field & !7 != 0 {
                    w.fragment = true;
                    return Ok(());
                }
                // One that is all there is, is no fragment (RFC 6946).
                if field & 1 != 0 {
                    w.fragment = true;
                    fragment_at = Some(w.off);
                }
                w.off += f.len();
                w.proto = f[0];
                continue;
            }
            proto::ROUTING => {
                routings += 1;
                if routings > 1 {
                    return Err(Reason::IpOption);
                }
                4
            }
            proto::HOP_BY_HOP if n > 0 => return Err(Reason::IpOption),
            // Cut off, these are an error even in a fragment.
            proto::HOP_BY_HOP | proto::AH | proto::DESTINATION => 0,
            proto::ICMP6 | proto::UDP => 8,
            proto::SCTP => 12,
            proto::TCP => 20,
            _ => return Ok(()),
        };
        if let Some(at) = fragment_at
            && end < w.off + need
        {
            return cut(w, at);
        }
        match w.proto {
            proto::TCP | proto::UDP | proto::SCTP => return Ok(()),
            proto::ICMP6 => {
                let i: [u8; 8] = pull(m, w.off, end)?;
                // Multicast listener messages carry a router alert; they
                // stay on the link (RFC 2710).
                if matches!(i[0], 130..=132 | 143) {
                    if hop_limit != 1 || src[0] != 0xfe || src[1] & 0xc0 != 0x80 {
                        return Err(Reason::IpOption);
                    }
                    w.router_alert = false;
                }
                return Ok(());
            }
            proto::ROUTING => {
                let r: [u8; 4] = pull(m, w.off, end)?;
                // Type 0 lets a sender bounce a packet about (RFC 5095).
                if r[2] == 0 {
                    return Err(Reason::IpOption);
                }
            }
            _ => {}
        }
        let e: [u8; 2] = pull(m, w.off, end)?;
        let len = if w.proto == proto::AH {
            (usize::from(e[1]) + 2) * 4
        } else {
            (usize::from(e[1]) + 1) * 8
        };
        if end < w.off + len {
            return match fragment_at {
                Some(at) => cut(w, at),
                None => Err(Reason::Short),
            };
        }
        w.off += len;
        w.proto = e[0];
    }
    Err(Reason::IpOption)
}

/// `pf_walk_option6`, over the hop-by-hop options from `at` to `to`.
fn options6(
    w: &mut Walk,
    m: &Packet,
    (mut at, to): (usize, usize),
    end: usize,
) -> Result<(), Reason> {
    while at < to {
        let [ty]: [u8; 1] = pull(m, at, end)?;
        // `IP6OPT_PAD1`.
        if ty == 0 {
            at += 1;
            continue;
        }
        let o: [u8; 2] = pull(m, at, end)?;
        let next = at + 2 + usize::from(o[1]);
        if next > to {
            return Err(Reason::IpOption);
        }
        match ty {
            // `IP6OPT_PADN`.
            1 => {}
            5 => w.router_alert = true,
            // A jumbogram's, in a packet that has a length.
            0xc2 => return Err(Reason::IpOption),
            _ => w.other = true,
        }
        at = next;
    }
    if !w.router_alert {
        w.other = true;
    }
    Ok(())
}

/// The transport's header, where the walk ended.
fn transport(w: &Walk, m: &Packet, end: usize, family: u8, ttl: u8) -> Result<Head, Reason> {
    if w.fragment {
        return Ok(Head::Fragment);
    }
    let ports = |b: &[u8]| {
        [
            u16::from_be_bytes([b[0], b[1]]),
            u16::from_be_bytes([b[2], b[3]]),
        ]
    };
    match (w.proto, family) {
        (proto::TCP, _) => {
            let h: [u8; 20] = pull(m, w.off, end)?;
            legal_tcp(&h)?;
            Ok(Head::Tcp {
                ports: ports(&h),
                flags: h[13],
            })
        }
        (proto::UDP, _) => {
            let h: [u8; 8] = pull(m, w.off, end)?;
            let len = usize::from(u16::from_be_bytes([h[4], h[5]]));
            if h[2..4] == [0, 0] || len > m.len() - w.off || len < h.len() {
                return Err(Reason::Short);
            }
            Ok(Head::Udp { ports: ports(&h) })
        }
        (proto::SCTP, _) => {
            let h: [u8; 12] = pull(m, w.off, end)?;
            let ports = ports(&h);
            if ports.contains(&0) {
                return Err(Reason::Short);
            }
            chunks(m, w.off + h.len(), end, h[4..8] == [0; 4])?;
            Ok(Head::Udp { ports })
        }
        (proto::ICMP, INET) => {
            let h: [u8; 8] = pull(m, w.off, end)?;
            Ok(Head::Icmp {
                ty: h[0],
                code: h[1],
            })
        }
        (proto::ICMP6, INET6) => {
            let h: [u8; 8] = pull(m, w.off, end)?;
            match h[0] {
                130 | 131 => {
                    let _: [u8; 24] = pull(m, w.off, end)?;
                }
                // Neighbor discovery that came from off the link is forged.
                133..=137 if ttl != 255 => return Err(Reason::Normalize),
                135 | 136 => {
                    let _: [u8; 24] = pull(m, w.off, end)?;
                }
                _ => {}
            }
            Ok(Head::Icmp {
                ty: h[0],
                code: h[1],
            })
        }
        // One family's control messages in the other's packet.
        (proto::ICMP | proto::ICMP6, _) => Err(Reason::Normalize),
        _ => Ok(Head::Other),
    }
}

const FIN: u8 = 0x01;
const SYN: u8 = 0x02;
const RST: u8 = 0x04;
const PUSH: u8 = 0x08;
const ACK: u8 = 0x10;
const URG: u8 = 0x20;

/// `pf_normalize_tcp`'s checks: flags no TCP sends together, which are how a
/// scan looks for what a rule about `flags S/SA` lets by, and a header that
/// ends before its own fixed part.
fn legal_tcp(h: &[u8; 20]) -> Result<(), Reason> {
    let f = h[13];
    let legal = if f & SYN != 0 {
        f & (RST | FIN) == 0
    } else {
        f & (ACK | RST) != 0
    };
    if !legal || (f & ACK == 0 && f & (FIN | PUSH | URG) != 0) || h[12] >> 4 < 5 {
        return Err(Reason::Normalize);
    }
    Ok(())
}

/// The rest of `pf_normalize_tcp`: clears the reserved bits, and an urgent
/// pointer that means nothing. The checksum follows, unless the interface is
/// still to make it.
///
/// # Errors
///
/// No memory to change a packet that is shared.
pub(crate) fn clean_tcp(m: &mut Packet, off: usize) -> Result<(), mbuf::NoBufs> {
    let mut h = [0u8; 20];
    m.data.copy_out(off, &mut h);
    let mut n = h;
    // All but the accurate congestion bit.
    n[12] &= 0xf1;
    if h[13] & URG == 0 {
        n[18..20].fill(0);
    }
    if n == h {
        return Ok(());
    }
    if m.hdr.csum_flags & (csum::IP_TCP | csum::IP6_TCP) == 0 {
        // RFC 1624: ~(~sum + ~old + new), over the words that changed.
        let mut sum = u32::from(!u16::from_be_bytes([h[16], h[17]]));
        for i in [12, 18] {
            sum += u32::from(!u16::from_be_bytes([h[i], h[i + 1]]));
            sum += u32::from(u16::from_be_bytes([n[i], n[i + 1]]));
        }
        while sum > 0xffff {
            sum = (sum & 0xffff) + (sum >> 16);
        }
        let sum = !u16::try_from(sum).unwrap_or(0);
        n[16..18].copy_from_slice(&sum.to_be_bytes());
    }
    m.data.copy_in(off, &n)
}

/// `pf_scan_sctp`: whether the chunks from `at` are whole, and those that
/// must be alone are. Their addresses are not looked at.
fn chunks(m: &Packet, mut at: usize, end: usize, no_tag: bool) -> Result<(), Reason> {
    // `SCTP_INITIATION`, its acknowledgement, `SCTP_ABORT_ASSOCIATION`,
    // `SCTP_SHUTDOWN_COMPLETE`, `SCTP_DATA`: which were there.
    let (mut alone, mut count, mut abort, mut data) = (false, 0usize, false, false);
    while at < end {
        let c: [u8; 4] = pull(m, at, end)?;
        let len = usize::from(u16::from_be_bytes([c[2], c[3]]));
        if len < 4 {
            return Err(Reason::Short);
        }
        match c[0] {
            1 | 2 => {
                let i: [u8; 20] = pull(m, at, end)?;
                let window = u32::from_be_bytes([i[8], i[9], i[10], i[11]]);
                // A tag, streams each way, `SCTP_MIN_RWND`; and the first
                // packet can have no tag to answer to.
                if i[4..8] == [0; 4]
                    || i[12..14] == [0; 2]
                    || i[14..16] == [0; 2]
                    || window < 1500
                    || (c[0] == 1 && !no_tag)
                {
                    return Err(Reason::Short);
                }
                alone = true;
            }
            14 => alone = true,
            6 => abort = true,
            0 => data = true,
            _ => {}
        }
        count += 1;
        at += len.next_multiple_of(4);
    }
    if at != end || (alone && count > 1) || (abort && data) {
        return Err(Reason::Short);
    }
    Ok(())
}
