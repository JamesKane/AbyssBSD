// SPDX-License-Identifier: BSD-2-Clause
//! What a filter needs to know of a packet (`struct pf_pdesc`), read once
//! with every length checked. One that does not parse is dropped, with why.
//!
//! Behavior reference: sys/netpfil/pf/pf.c (`pf_setup_pdesc`,
//! `pf_walk_header`, `pf_walk_header6`, `pf_walk_option`,
//! `pf_walk_option6`, `pf_scan_sctp`), pf_norm.c (`pf_normalize_ip`,
//! `pf_normalize_ip6`, `pf_normalize_tcp`), but for what `scrub` rules may
//! leave out (`scrub.rs`).

use mbuf::{Packet, csum};

use crate::rule::{INET, INET6};
use crate::states::Key;
use crate::track::{ACK, FIN, RST, SCALED, SYN, Segment};

/// Why a packet was dropped: places in `REASONS` (`PFRES_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Reason {
    Match = 0,
    Fragment = 2,
    Short = 3,
    Normalize = 4,
    Memory = 5,
    BadTimestamp = 6,
    IpOption = 8,
    ProtoChecksum = 9,
    BadState = 10,
    StateInsert = 11,
    StateLimit = 12,
    /// Not lost: the filter answers in a host's place.
    SrcLimit = 13,
    SynProxy = 14,
    MapFailed = 15,
    /// More than one rule would translate it.
    Translate = 16,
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
        segment: Segment,
        /// [`legal_tcp`] and [`clean_tcp`] would find nothing.
        tidy: bool,
    },
    /// UDP or SCTP.
    Udp {
        ports: [u16; 2],
    },
    Icmp {
        ty: u8,
        code: u8,
        /// None for an error, which is about another packet.
        query: Option<Query>,
    },
    /// A fragment that is not put together: no transport header is trusted.
    Fragment,
    Other,
}

/// An ICMP message that is a question or its answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Query {
    /// What tells one asker's from another's, where there is such.
    pub(crate) id: u16,
    /// The question's type.
    pub(crate) kind: u16,
    pub(crate) asks: bool,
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
    /// Who asks whom, by the addresses a state has them by: neighbor
    /// discovery's are in the message (`pf_state_key_addr_setup`).
    pub(crate) between: [[u8; 16]; 2],
    /// Of an IPv6 fragment: where its fragment header is, and the last
    /// extension header before that, or 0.
    pub(crate) piece: Option<(usize, usize)>,
}

/// Why a packet is not even shown to the rules, and what FreeBSD logs of it
/// at debug level `misc`, if anything.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bad {
    pub(crate) why: Reason,
    pub(crate) what: Option<&'static str>,
}

impl From<Reason> for Bad {
    fn from(why: Reason) -> Self {
        Self { why, what: None }
    }
}

impl From<Bad> for Reason {
    fn from(bad: Bad) -> Self {
        bad.why
    }
}

impl PartialEq<Reason> for Bad {
    fn eq(&self, why: &Reason) -> bool {
        self.why == *why
    }
}

impl Reason {
    fn of(self, what: &'static str) -> Bad {
        Bad {
            why: self,
            what: Some(what),
        }
    }
}

/// `PF_HDR_LIMIT`.
const HEADERS: usize = 20;

/// What the walk over a packet's headers found.
#[derive(Debug, Default)]
struct Walk {
    off: usize,
    proto: u8,
    fragment: bool,
    /// [`Described::piece`]'s.
    piece: usize,
    last: usize,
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

/// What the IPv4 header `h` says by itself, for the `scrub` rules, which are
/// asked before anything is known to be sound.
pub(crate) fn before4(h: &[u8; 20], out: bool) -> Described {
    let four = |at: usize| {
        let mut a = [0; 16];
        a[..4].copy_from_slice(&h[at..at + 4]);
        a
    };
    let (src, dst) = (four(12), four(16));
    Described {
        out,
        family: INET,
        src,
        dst,
        proto: h[9],
        tos: h[1] & !3,
        total: u16::from_be_bytes([h[2], h[3]]).into(),
        off: usize::from(h[0] & 0xf) * 4,
        head: Head::Other,
        options: false,
        between: [src, dst],
        piece: None,
    }
}

/// Describes `m`, which begins with an IPv4 header.
///
/// # Errors
///
/// Why it is to be dropped.
pub(crate) fn describe4(m: &Packet, out: bool) -> Result<Described, Bad> {
    described4(m, &pull(m, 0, m.len())?, out)
}

/// The ends of `m` and its length, if it is a UDP datagram in an IPv4 packet
/// without options, whole, and with nothing wrong: what [`describe4`] would
/// say of it, in short.
pub(crate) fn datagram4(m: &Packet, no_df: bool) -> Option<(Ends, u32)> {
    let mut h = [0u8; 28];
    if m.data.copy_out(0, &mut h) != h.len() || h[0] != 0x45 || h[9] != proto::UDP {
        return None;
    }
    let two = |at: usize| u16::from_be_bytes([h[at], h[at + 1]]);
    let (total, len) = (usize::from(two(2)), usize::from(two(24)));
    // More fragments, an offset, or the bit that is to be 0; and "do not
    // fragment", if that is to go.
    let cut = two(6) & if no_df { 0xffff } else { 0xbfff } != 0;
    let whole = total >= h.len() && total <= m.len();
    if cut || !whole || len < 8 || len > m.len() - 20 || two(22) == 0 {
        return None;
    }
    let mut addr = [[0; 16]; 2];
    addr[0][..4].copy_from_slice(&h[12..16]);
    addr[1][..4].copy_from_slice(&h[16..20]);
    let port = [two(20), two(22)];
    Some((Ends { addr, port }, u32::try_from(total).unwrap_or(0)))
}

/// [`describe4`] of one whose header is `h`.
pub(crate) fn described4(m: &Packet, h: &[u8; 20], out: bool) -> Result<Described, Bad> {
    let total = usize::from(u16::from_be_bytes([h[2], h[3]]));
    let hlen = usize::from(h[0] & 0xf) * 4;
    if m.len() < total {
        return Err(Reason::Short.into());
    }
    if hlen < h.len() || hlen > total {
        return Err(Reason::Normalize.into());
    }
    let frag = u16::from_be_bytes([h[6], h[7]]);
    let (more, at) = (frag & 0x2000 != 0, usize::from(frag & 0x1fff) * 8);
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
            return Err(Reason::IpOption.of("Invalid IGMP"));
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
        between: [src, dst],
        piece: None,
    })
}

/// `pf_walk_option`, over the options in `o`.
fn options4(w: &mut Walk, o: &[u8]) -> Result<(), Bad> {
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
        let len = usize::from(*o.get(at + 1).ok_or(Reason::IpOption.of("IP length opt"))?);
        if len < 2 || at + len > o.len() {
            let what = if len < 2 {
                "IP short opt"
            } else {
                "IP long opt"
            };
            return Err(Reason::IpOption.of(what));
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
fn authentication4(w: &mut Walk, m: &Packet, end: usize) -> Result<(), Bad> {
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
                Err(Reason::Short.of("IP long exthdr"))
            };
        }
        w.off += len;
        w.proto = ah[0];
    }
    Err(Reason::IpOption.of("IPv4 nested authentication header limit"))
}

/// Describes `m`, which begins with an IPv6 header.
///
/// # Errors
///
/// Why it is to be dropped.
pub(crate) fn describe6(m: &Packet, out: bool) -> Result<Described, Bad> {
    let h: [u8; 40] = pull(m, 0, m.len())?;
    let plen = usize::from(u16::from_be_bytes([h[4], h[5]]));
    let end = h.len() + plen;
    if m.len() < end {
        return Err(Reason::Short.into());
    }
    // Jumbograms are not looked into; FreeBSD drops them without a reason.
    if plen == 0 {
        return Err(Reason::None.into());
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
        between: neighbors(m, w.off, &head, src, dst),
        piece: w.fragment.then_some((w.piece, w.last)),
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
) -> Result<(), Bad> {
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
                    return Err(Reason::Fragment.of("IPv6 multiple fragment"));
                }
                let f: [u8; 8] = pull(m, w.off, end)?;
                let field = u16::from_be_bytes([f[2], f[3]]);
                w.piece = w.off;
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
                    return Err(Reason::IpOption.of("IPv6 multiple rthdr"));
                }
                4
            }
            proto::HOP_BY_HOP if n > 0 => {
                return Err(Reason::IpOption.of("IPv6 hopopts not first"));
            }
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
                        return Err(Reason::IpOption.of("Invalid MLD"));
                    }
                    w.router_alert = false;
                }
                return Ok(());
            }
            proto::ROUTING => {
                let r: [u8; 4] = pull(m, w.off, end)?;
                // Type 0 lets a sender bounce a packet about (RFC 5095).
                if r[2] == 0 {
                    return Err(Reason::IpOption.of("IPv6 rthdr0"));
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
                None => Err(Reason::Short.of("IPv6 long exthdr")),
            };
        }
        if fragment_at.is_none() {
            w.last = w.off;
        }
        w.off += len;
        w.proto = e[0];
    }
    Err(Reason::IpOption.of("IPv6 nested extension header limit"))
}

/// `pf_walk_option6`, over the hop-by-hop options from `at` to `to`.
fn options6(w: &mut Walk, m: &Packet, (mut at, to): (usize, usize), end: usize) -> Result<(), Bad> {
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
            return Err(Reason::IpOption.of("IPv6 long opt"));
        }
        match ty {
            // `IP6OPT_PADN`.
            1 => {}
            5 => w.router_alert = true,
            // A jumbogram's, in a packet that has a length.
            0xc2 => return Err(Reason::IpOption.of("IPv6 bad jumbo plen")),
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
    let id = |b: &[u8; 8]| u16::from_be_bytes([b[4], b[5]]);
    match (w.proto, family) {
        (proto::TCP, _) => {
            let h: [u8; 20] = pull(m, w.off, end)?;
            Ok(Head::Tcp {
                ports: ports(&h),
                segment: segment(m, w.off, end, &h)?,
                tidy: is_legal(&h) && cleaned(&h) == h,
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
                query: query4(h[0], id(&h)),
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
                query: query6(h[0], id(&h)),
            })
        }
        // One family's control messages in the other's packet.
        (proto::ICMP | proto::ICMP6, _) => Err(Reason::Normalize),
        _ => Ok(Head::Other),
    }
}

const PUSH: u8 = 0x08;
const URG: u8 = 0x20;

/// `pf_normalize_tcp`'s checks of the segment at `off`: flags no TCP sends
/// together, which are how a scan looks for what a rule about `flags S/SA` lets
/// by, and a header that ends before its own fixed part.
///
/// # Errors
///
/// It is one of those.
pub(crate) fn legal_tcp(m: &Packet, off: usize) -> Result<(), Reason> {
    let mut h = [0; 20];
    m.data.copy_out(off, &mut h);
    if is_legal(&h) {
        Ok(())
    } else {
        Err(Reason::Normalize)
    }
}

/// Whether the flags and the length of the TCP header `h` can be.
fn is_legal(h: &[u8; 20]) -> bool {
    let f = h[13];
    let legal = if f & SYN != 0 {
        f & (RST | FIN) == 0
    } else {
        f & (ACK | RST) != 0
    };
    legal && (f & ACK != 0 || f & (FIN | PUSH | URG) == 0) && h[12] >> 4 >= 5
}

/// The TCP header `h` without the reserved bits, all but that of accurate
/// congestion notification, and without an urgent pointer that means nothing.
fn cleaned(h: &[u8; 20]) -> [u8; 20] {
    let mut n = *h;
    n[12] &= 0xf1;
    if h[13] & URG == 0 {
        n[18..20].fill(0);
    }
    n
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
    let mut n = cleaned(&h);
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

/// The segment whose header `h` is at `off`.
fn segment(m: &Packet, off: usize, end: usize, h: &[u8; 20]) -> Result<Segment, Reason> {
    let word = |i: usize| u32::from_be_bytes([h[i], h[i + 1], h[i + 2], h[i + 3]]);
    let hlen = usize::from(h[12] >> 4) * 4;
    // One whose options go on past the packet's end has no length.
    let len = end.checked_sub(off + hlen).ok_or(Reason::Short)?;
    let mut s = Segment {
        seq: word(4),
        ack: word(8),
        window: u16::from_be_bytes([h[14], h[15]]),
        flags: h[13],
        len: u32::try_from(len).unwrap_or(0),
        scale: 0,
    };
    if h[13] & SYN != 0 && hlen > h.len() {
        let mut o = [0u8; 40];
        let o = &mut o[..hlen - h.len()];
        m.data.copy_out(off + h.len(), o);
        s.scale = scale(o);
    }
    Ok(s)
}

/// `pf_get_wscale`: the window scale among a SYN's options, marked as there,
/// or 0: the last, if there are several.
fn scale(o: &[u8]) -> u8 {
    let (mut at, mut found) = (0, 0);
    while let Some(&kind) = o.get(at) {
        // The end of the options is stepped over like padding, as there.
        if kind < 2 {
            at += 1;
            continue;
        }
        let Some(len) = o.get(at + 1).map(|l| usize::from(*l)) else {
            break;
        };
        if len < 2 || at + len > o.len() {
            break;
        }
        if kind == 3 && len >= 3 {
            // `TCP_MAX_WINSHIFT`.
            found = o[at + 2].min(14) | SCALED;
        }
        at += len;
    }
    found
}

/// `pf_icmp_mapping`, IPv4's: none for the errors.
fn query4(ty: u8, id: u16) -> Option<Query> {
    let (id, kind, asks) = match ty {
        3 | 4 | 5 | 11 | 12 => return None,
        8 | 13 | 15 | 17 => (id, ty, true),
        0 => (id, 8, false),
        14 | 16 | 18 => (id, ty - 1, false),
        34 | 36 => (0, ty - 1, false),
        9 => (0, 10, false),
        _ => (0, ty, true),
    };
    Some(Query {
        id,
        kind: u16::from(kind),
        asks,
    })
}

/// And IPv6's.
fn query6(ty: u8, id: u16) -> Option<Query> {
    let (id, kind, asks) = match ty {
        1..=4 => return None,
        128 => (id, 128, true),
        129 => (id, 128, false),
        // A listener may report without being asked.
        130 | 131 => (0, 130, true),
        200 => (0, 201, false),
        136 => (0, 135, false),
        _ => (0, ty, true),
    };
    Some(Query {
        id,
        kind: u16::from(kind),
        asks,
    })
}

/// `pf_state_key_addr_setup`: a neighbor's question goes to a group, and its
/// answer comes from the neighbor: both name it inside.
fn neighbors(m: &Packet, off: usize, head: &Head, src: [u8; 16], dst: [u8; 16]) -> [[u8; 16]; 2] {
    let mut target = [0; 16];
    match head {
        Head::Icmp { ty: 135, .. } => {
            m.data.copy_out(off + 8, &mut target);
            [src, target]
        }
        Head::Icmp { ty: 136, .. } => {
            m.data.copy_out(off + 8, &mut target);
            // To all, if who asked had no address yet.
            let to = if dst[0] == 0xff { [0; 16] } else { dst };
            [target, to]
        }
        _ => [src, dst],
    }
}

/// The two ports of a key: a query's identifier is the asker's.
fn query_ports(q: Query) -> [u16; 2] {
    if q.asks {
        [q.id, q.kind]
    } else {
        [q.kind, q.id]
    }
}

/// Where a packet comes from and where it goes. Ports are as a [`Key`] has
/// them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Ends {
    pub(crate) addr: [[u8; 16]; 2],
    pub(crate) port: [u16; 2],
}

impl Ends {
    /// The key of a packet between them.
    pub(crate) fn key(&self, out: bool, what: (u8, u8)) -> Key {
        let ([a, b], [x, y]) = (&self.addr, self.port);
        Key::new(out, what, (a, x), (b, y))
    }
}

impl Described {
    /// What its state is found by; none for what has no state of its own.
    pub(crate) fn key(&self) -> Option<Key> {
        let of_its_own = !matches!(self.head, Head::Fragment | Head::Icmp { query: None, .. });
        of_its_own.then(|| self.ends().key(self.out, (self.family, self.proto)))
    }

    pub(crate) fn ends(&self) -> Ends {
        Ends {
            addr: self.between,
            port: match self.head {
                Head::Tcp { ports, .. } | Head::Udp { ports } => ports,
                Head::Icmp { query: Some(q), .. } => query_ports(q),
                Head::Icmp { ty, .. } => [0, u16::from(ty)],
                Head::Fragment | Head::Other => [0; 2],
            },
        }
    }

    /// The same packet between `to`.
    pub(crate) fn with(&self, to: &Ends) -> Self {
        let mut p = self.clone();
        if to.addr[0] != p.between[0] {
            p.src = to.addr[0];
        }
        if to.addr[1] != p.between[1] {
            p.dst = to.addr[1];
        }
        p.between = to.addr;
        match &mut p.head {
            Head::Tcp { ports, .. } | Head::Udp { ports } => *ports = to.port,
            Head::Icmp { query: Some(q), .. } => q.id = to.port[usize::from(!q.asks)],
            _ => {}
        }
        p
    }

    /// For the answer to a question that may have gone to all nodes on the
    /// link, by whose address its state then is.
    pub(crate) fn key_to_all(&self) -> Option<Key> {
        let Head::Icmp {
            ty, query: Some(q), ..
        } = self.head
        else {
            return None;
        };
        (self.family == INET6 && !q.asks && ty != 136)
            .then(|| answer_of_all(self.out, q, &self.dst))
    }
}

/// The key of the answer to `q`, which `dst` put to all nodes (`ff02::1`).
fn answer_of_all(out: bool, q: Query, dst: &[u8; 16]) -> Key {
    let mut all = [0; 16];
    (all[0], all[1], all[15]) = (0xff, 0x02, 1);
    let ports = query_ports(q);
    let what = (INET6, proto::ICMP6);
    Key::new(out, what, (&all, ports[0]), (dst, ports[1]))
}

/// The packet an ICMP error is about, as far as the error has it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Inner {
    pub(crate) key: Key,
    pub(crate) ends: Ends,
    pub(crate) proto: u8,
    /// Where its header is, and its transport's.
    pub(crate) at: usize,
    pub(crate) off: usize,
    /// As [`Described::key_to_all`].
    pub(crate) key_to_all: Option<Key>,
    /// Of a TCP segment: only its first eight bytes are sure to be there.
    pub(crate) seq: Option<u32>,
    /// Of a query: whether it asked.
    pub(crate) asks: Option<bool>,
}

/// The packet that the ICMP error `p` is about.
///
/// # Errors
///
/// It is not all there, or not one this error can be about.
pub(crate) fn inner(m: &Packet, p: &Described) -> Result<Inner, Reason> {
    let at = p.off + 8;
    let end = m.len();
    let (mut src, mut dst) = ([0; 16], [0; 16]);
    let mut w = Walk::default();
    if p.family == INET {
        let h: [u8; 20] = pull(m, at, end)?;
        let hlen = usize::from(h[0] & 0xf) * 4;
        let total = usize::from(u16::from_be_bytes([h[2], h[3]]));
        // No error is about any piece but the first.
        if u16::from_be_bytes([h[6], h[7]]) & 0x1fff != 0 {
            return Err(Reason::Fragment);
        }
        if hlen < h.len() || hlen > total {
            return Err(Reason::Short);
        }
        if hlen > h.len() {
            let mut o = [0u8; 40];
            let o = &mut o[..hlen - h.len()];
            if m.data.copy_out(at + h.len(), o) != o.len() {
                return Err(Reason::Short);
            }
            options4(&mut w, o)?;
        }
        w.off = at + hlen;
        w.proto = h[9];
        authentication4(&mut w, m, at + total)?;
        src[..4].copy_from_slice(&h[12..16]);
        dst[..4].copy_from_slice(&h[16..20]);
    } else {
        let h: [u8; 40] = pull(m, at, end)?;
        w.off = at + h.len();
        w.proto = h[6];
        src.copy_from_slice(&h[8..24]);
        dst.copy_from_slice(&h[24..40]);
        let to = w.off + usize::from(u16::from_be_bytes([h[4], h[5]]));
        headers6(&mut w, m, to, h[7], &src)?;
        if w.fragment && w.proto == proto::FRAGMENT {
            return Err(Reason::Fragment);
        }
    }
    // An error goes to who sent the packet.
    if src != p.dst {
        return Err(Reason::BadState);
    }
    let first = || pull::<8>(m, w.off, end);
    let two = |b: &[u8; 8]| {
        [
            u16::from_be_bytes([b[0], b[1]]),
            u16::from_be_bytes([b[2], b[3]]),
        ]
    };
    let (mut seq, mut asks, mut key_to_all) = (None, None, None);
    let mut between = [src, dst];
    let ports = match (w.proto, p.family) {
        (proto::TCP, _) => {
            let b = first()?;
            seq = Some(u32::from_be_bytes([b[4], b[5], b[6], b[7]]));
            two(&b)
        }
        (proto::UDP | proto::SCTP, _) => two(&first()?),
        (proto::ICMP, INET) | (proto::ICMP6, INET6) => {
            let b = first()?;
            let id = u16::from_be_bytes([b[4], b[5]]);
            let q = if p.family == INET {
                query4(b[0], id)
            } else {
                query6(b[0], id)
            };
            // An error about an error is about nothing.
            let q = q.ok_or(Reason::None)?;
            asks = Some(q.asks);
            if p.family == INET6 {
                if matches!(b[0], 135 | 136) {
                    let _: [u8; 24] = pull(m, w.off, end)?;
                    let head = Head::Icmp {
                        ty: b[0],
                        code: b[1],
                        query: Some(q),
                    };
                    between = neighbors(m, w.off, &head, src, dst);
                } else if !q.asks {
                    key_to_all = Some(answer_of_all(!p.out, q, &dst));
                }
            }
            query_ports(q)
        }
        (proto::ICMP | proto::ICMP6, _) => return Err(Reason::Normalize),
        _ => [0; 2],
    };
    let ends = Ends {
        addr: between,
        port: ports,
    };
    Ok(Inner {
        // It went the other way.
        key: ends.key(!p.out, (p.family, w.proto)),
        ends,
        proto: w.proto,
        at,
        off: w.off,
        key_to_all,
        seq,
        asks,
    })
}
