// SPDX-License-Identifier: BSD-2-Clause
//! What packets are cleaned of: fragments are put together, headers that no
//! host would send are dropped, and the rules' `no-df`, `random-id`, `min-ttl`,
//! `set-tos` and `max-mss` are applied.
//!
//! Without `scrub` rules every packet is normalized, and IPv4 fragments are put
//! together if `set reassemble` says so. With any, only those are that one of
//! them matches, and that not a `no scrub`.
//!
//! Behavior reference: sys/netpfil/pf/pf_norm.c (`pf_normalize_ip`,
//! `pf_normalize_ip6`, `pf_normalize_tcp`, `pf_normalize_mss`, `pf_scrub`),
//! pf.c (`pf_rule_to_actions`).

use core::sync::atomic::Ordering;

use mbuf::{NoBufs, Packet, PktHdr, csum};

use crate::eval::{Scene, World};
use crate::fragments::{self, Of, Piece};
use crate::packet::{self, Bad, Described, Head, Reason, proto};
use crate::rewrite::Shift;
use crate::rule::{INET, INET6, OWN_TABLE, SET_PRIORITY, Settings, flag};
use crate::states::Acts;
use crate::{Limit, Pf};

/// `PFSTATE_*` in a rule's `scrub_flags`.
pub(crate) const NO_DF: u16 = 0x20;
pub(crate) const SET_TOS: u16 = 0x40;
pub(crate) const RANDOM_ID: u16 = 0x80;
pub(crate) const SCRUB_TCP: u16 = 0x100;

/// `PF_REASS_ENABLED`, `PF_REASS_NODF`.
pub(crate) const REASSEMBLE: u32 = 1;
pub(crate) const REASSEMBLE_NO_DF: u32 = 2;

/// The reserved bit of an IPv4 header, `IP_DF`, `IP_MF` and `IP_OFFMASK`.
const RESERVED: u16 = 0x8000;
const DF: u16 = 0x4000;
const MF: u16 = 0x2000;
const OFFSET: u16 = 0x1fff;

impl Acts {
    /// `pf_rule_to_actions`: what rule `s` adds.
    pub(crate) fn add(&mut self, s: &Settings) {
        self.options |= s.allow_options != 0;
        if s.rtable != OWN_TABLE {
            self.table = s.rtable;
        }
        if s.max_packet_size != 0 {
            self.longest = u32::from(s.max_packet_size);
        }
        if s.scrub_flags & SET_PRIORITY != 0 {
            self.priority = Some([s.set_priority, s.set_priority_reply]);
        }
        self.no_df |= s.scrub_flags & NO_DF != 0;
        // A `scrub` rule has flags of its own for these.
        self.random_id |= s.scrub_flags & RANDOM_ID != 0 || s.flags & flag::RANDOM_ID != 0;
        self.timestamps |= s.scrub_flags & SCRUB_TCP != 0;
        if s.scrub_flags & SET_TOS != 0 || s.flags & flag::SET_TOS != 0 {
            self.tos = Some(s.set_tos);
        }
        if s.min_ttl != 0 {
            self.min_ttl = s.min_ttl;
        }
        self.log |= s.log;
        if s.max_mss != 0 {
            self.max_mss = s.max_mss;
        }
    }
}

/// How a packet is to be cleaned: what the `scrub` rules say, or the settings
/// without any.
#[derive(Clone, Copy, Debug)]
struct How {
    reassemble: bool,
    no_df: bool,
}

/// Puts `now`, of the same length as what is there, at `at` of `m`, whose IPv4
/// header `sum` is then right for.
fn put4(m: &mut Packet, old: &[u8; 20], new: &mut [u8; 20]) -> Result<(), NoBufs> {
    if old == new {
        return Ok(());
    }
    let mut by = Shift::default();
    by.change(old, new);
    let sum = by.sum(u16::from_be_bytes([old[10], old[11]]));
    new[10..12].copy_from_slice(&sum.to_be_bytes());
    m.data.copy_in(0, new)
}

/// Makes what the rules can ask about besides the packet, from its header:
/// only for rules that are there.
pub(crate) type Before<'a, 's> = &'a dyn Fn(&PktHdr) -> Scene<'s>;

impl Pf {
    /// What `scrub` rules say of `p`; none if it is to be left alone.
    fn how(
        &self,
        world: &World,
        (p, hdr): (&Described, &PktHdr),
        scene: Before<'_, '_>,
        acts: &mut Acts,
        ports: bool,
    ) -> Option<How> {
        let rules = world.has_scrubs();
        let scene = rules.then(|| scene(hdr));
        let found = scene.as_ref().and_then(|at| world.scrub(p, at, ports));
        let Some(found) = found else {
            // Relaxed: in force for packets that start after it.
            let set = self.reassemble.load(Ordering::Relaxed);
            return Some(How {
                reassemble: set & REASSEMBLE != 0 || p.family == INET6,
                no_df: set & REASSEMBLE_NO_DF != 0,
            });
        };
        let r = found?;
        r.did.matched(p.out, p.total, net::uptime());
        acts.add(&r.set);
        // Of IPv6 it is always done.
        let reassemble = r.set.flags & flag::NOT_REASSEMBLED == 0 || p.family == INET6;
        acts.timestamps |= ports && r.set.flags & flag::REASSEMBLE_TCP != 0;
        Some(How {
            reassemble,
            no_df: r.set.flags & flag::NO_DF != 0,
        })
    }

    /// Cleans `m` and describes it; nothing if it is a fragment of a packet
    /// that is not whole yet. What the `scrub` rules say goes to `acts`.
    ///
    /// # Errors
    ///
    /// Why it is dropped.
    #[inline(never)]
    pub(crate) fn normalize(
        &self,
        m: &mut Packet,
        (family, out): (u8, bool),
        world: &World,
        scene: Before<'_, '_>,
        acts: &mut Acts,
    ) -> Result<Option<Described>, Bad> {
        let whole = if family == INET6 {
            self.normalize6(m, out, world, scene, acts)?
        } else {
            self.normalize4(m, out, world, scene, acts)?
        };
        let Some(p) = whole else {
            return Ok(None);
        };
        // The rules are asked in any case: they count, and add to `acts`.
        if let Head::Tcp { tidy, .. } = p.head
            && self.how(world, (&p, &m.hdr), scene, acts, true).is_some()
            && !tidy
        {
            packet::legal_tcp(m, p.off)?;
            packet::clean_tcp(m, p.off).map_err(|_| Reason::Memory)?;
        }
        Ok(Some(p))
    }

    fn normalize4(
        &self,
        m: &mut Packet,
        out: bool,
        world: &World,
        scene: Before<'_, '_>,
        acts: &mut Acts,
    ) -> Result<Option<Described>, Bad> {
        let mut h = [0; 20];
        let total = |h: &[u8; 20]| usize::from(u16::from_be_bytes([h[2], h[3]]));
        if m.data.copy_out(0, &mut h) != h.len() || m.len() < total(&h) {
            return Err(Reason::Short.into());
        }
        // Most are whole, with no rule to ask about them.
        let field = u16::from_be_bytes([h[6], h[7]]);
        // Relaxed: in force for packets that start after it.
        let no_df = self.reassemble.load(Ordering::Relaxed) & REASSEMBLE_NO_DF != 0;
        let clean = field & (MF | OFFSET | RESERVED) == 0 && !(no_df && field & DF != 0);
        if clean && !world.has_scrubs() {
            return packet::described4(m, &h, out).map(Some);
        }
        let before = packet::before4(&h, out);
        let Some(how) = self.how(world, (&before, &m.hdr), scene, acts, false) else {
            return packet::describe4(m, out).map(Some);
        };
        let (hlen, total) = (usize::from(h[0] & 0xf) * 4, total(&h));
        if hlen < h.len() || hlen > total {
            return Err(Reason::Normalize.into());
        }
        let old = h;
        let mut field = u16::from_be_bytes([h[6], h[7]]);
        if how.no_df {
            field &= !DF;
        }
        let fragment = field & (MF | OFFSET) != 0;
        if !fragment {
            field &= !RESERVED;
        }
        if field.to_be_bytes() != old[6..8] {
            h[6..8].copy_from_slice(&field.to_be_bytes());
            put4(m, &old, &mut h).map_err(|_| Reason::Memory)?;
        }
        if !fragment {
            return packet::describe4(m, out).map(Some);
        }
        // One that may not be one, that is not of whole units, or that ends
        // past what a packet can be.
        let (more, at) = (field & MF != 0, usize::from(field & OFFSET) * 8);
        let len = total - hlen;
        if field & DF != 0 || more && !len.is_multiple_of(8) || at + len > 65535 {
            return Err(Reason::Fragment.into());
        }
        if how.reassemble {
            let of = Of {
                family: INET,
                proto: h[9],
                zone: 0,
                id: u16::from_be_bytes([h[4], h[5]]).into(),
                src: before.src,
                dst: before.dst,
            };
            let piece = Piece {
                m: core::mem::take(m),
                data: hlen,
                last: 0,
                len,
                more,
            };
            let Some(whole) = self.gather(of, at, piece)? else {
                return Ok(None);
            };
            *m = whole;
        }
        packet::describe4(m, out).map(Some)
    }

    fn normalize6(
        &self,
        m: &mut Packet,
        out: bool,
        world: &World,
        scene: Before<'_, '_>,
        acts: &mut Acts,
    ) -> Result<Option<Described>, Bad> {
        let p = packet::describe6(m, out)?;
        if self.how(world, (&p, &m.hdr), scene, acts, false).is_none() {
            return Ok(Some(p));
        }
        let Some((piece, last)) = p.piece else {
            return Ok(Some(p));
        };
        let (at, more, id) = fragments::header6(m, piece).ok_or(Reason::Short)?;
        let local = [&p.src, &p.dst]
            .iter()
            .any(|a| a[0] == 0xfe && a[1] & 0xc0 == 0x80 || a[0] == 0xff);
        let of = Of {
            family: INET6,
            proto: 0,
            zone: if local { scene(&m.hdr).on.index } else { 0 },
            id,
            src: p.src,
            dst: p.dst,
        };
        let data = piece + 8;
        let end = usize::try_from(p.total).unwrap_or(0);
        let len = end.checked_sub(data).ok_or(Reason::Short)?;
        let piece = Piece {
            m: core::mem::take(m),
            data,
            last,
            len,
            more,
        };
        let Some(whole) = self.gather(of, at, piece)? else {
            return Ok(None);
        };
        *m = whole;
        packet::describe6(m, out).map(Some)
    }

    fn gather(&self, of: Of, at: usize, piece: Piece) -> Result<Option<Packet>, Reason> {
        let limit = self.settings.lock().limits[Limit::Frags as usize];
        self.fragments.add(of, at, piece, limit, net::uptime())
    }

    /// `pf_scrub` and `pf_normalize_mss`: does to `m`, which is `p` and
    /// passes, what `acts` says.
    ///
    /// # Errors
    ///
    /// No memory to change a packet that is shared.
    pub(crate) fn scrub(&self, m: &mut Packet, p: &Described, acts: &Acts) -> Result<(), NoBufs> {
        let header = acts.min_ttl != 0 || acts.tos.is_some();
        if p.family == INET && (header || acts.no_df || acts.random_id) {
            let mut h = [0; 20];
            m.data.copy_out(0, &mut h);
            let old = h;
            let field = u16::from_be_bytes([h[6], h[7]]);
            if acts.no_df {
                h[6] &= !0x40;
            }
            h[8] = h[8].max(acts.min_ttl);
            if let Some(tos) = acts.tos {
                h[1] = tos | h[1] & 3;
            }
            // Not a fragment's. One that is never cut needs none (RFC 6864).
            if acts.random_id && field & !DF == 0 {
                let [a, b, c, d] = (self.host.random)().to_ne_bytes();
                let id = if h[6] & 0x40 == 0 {
                    [a ^ c, b ^ d]
                } else {
                    [0; 2]
                };
                h[4..6].copy_from_slice(&id);
            }
            put4(m, &old, &mut h)?;
        } else if p.family == INET6 && header {
            let mut h = [0; 8];
            m.data.copy_out(0, &mut h);
            h[7] = h[7].max(acts.min_ttl);
            if let Some(tos) = acts.tos {
                // The version, the class, and the flow label's 20 bits.
                let class = tos | h[1] >> 4 & 3;
                h[0] = h[0] & 0xf0 | class >> 4;
                h[1] = class << 4 | h[1] & 0xf;
            }
            m.data.copy_in(0, &h)?;
        }
        if p.proto == proto::TCP && acts.max_mss != 0 && p.head != Head::Fragment {
            limit_mss(m, p.off, acts.max_mss)?;
        }
        Ok(())
    }
}

/// Gives the IPv4 packet `m` its header's checksum.
pub(crate) fn sum4(m: &mut Packet) -> Result<(), NoBufs> {
    let mut h = [0; 60];
    let n = m.data.copy_out(0, &mut h);
    let len = (usize::from(h[0] & 0xf) * 4).min(n);
    h[10..12].fill(0);
    let (words, _) = h[..len].as_chunks::<2>();
    let sum: u32 = words
        .iter()
        .map(|w| u32::from(u16::from_be_bytes(*w)))
        .sum();
    // At most thirty words: once more is enough.
    let sum = (sum & 0xffff) + (sum >> 16);
    let sum = !((sum & 0xffff) + (sum >> 16));
    let [.., a, b] = sum.to_be_bytes();
    m.data.copy_in(10, &[a, b])
}

/// Gives the IPv4 packet `m` another time to live.
pub(crate) fn set_hops4(m: &mut Packet, hops: u8) -> Result<(), NoBufs> {
    let mut h = [0; 20];
    m.data.copy_out(0, &mut h);
    let old = h;
    h[8] = hops;
    put4(m, &old, &mut h)
}

/// The options of the TCP segment at `off` of `m`, in `b`.
pub(crate) fn tcp_options<'b>(m: &Packet, off: usize, b: &'b mut [u8; 40]) -> &'b mut [u8] {
    let mut h = [0; 1];
    m.data.copy_out(off + 12, &mut h);
    let n = (usize::from(h[0] >> 4) * 4).saturating_sub(20);
    let n = if n > 0 {
        m.data.copy_out(off + 20, &mut b[..n])
    } else {
        0
    };
    &mut b[..n]
}

/// `pf_find_tcpopt`: where in the options `o`, from `at` on, the next of `kind`
/// is, if it is `len` long at least.
pub(crate) fn option(o: &[u8], mut at: usize, kind: u8, len: usize) -> Option<usize> {
    while let Some(&k) = o.get(at) {
        // The end of the options is stepped over like padding, as there.
        if k < 2 {
            at += 1;
            continue;
        }
        let n = usize::from(*o.get(at + 1)?);
        if n < 2 || at + n > o.len() {
            return None;
        }
        if k == kind && n >= len {
            return Some(at);
        }
        at += n;
    }
    None
}

/// Changes the 16 or 32 bits at `at` of the TCP options at `off` to `new`, with
/// what that does to the checksum in `by`.
pub(crate) fn patch<const N: usize>(o: &mut [u8], at: usize, new: [u8; N], by: &mut Shift) {
    let mut old = [0; N];
    old.copy_from_slice(&o[at..at + N]);
    // Not at an even place its bytes are in the other halves of the sum's.
    if at.is_multiple_of(2) {
        by.change(&old, &new);
    } else {
        by.change_odd(&old, &new);
    }
    o[at..at + N].copy_from_slice(&new);
}

/// Changes the checksum of the TCP segment at `off` of `m` as `by` says, unless
/// an interface is still to make it.
pub(crate) fn mend_tcp(m: &mut Packet, off: usize, by: Shift) -> Result<(), NoBufs> {
    if m.hdr.csum_flags & (csum::IP_TCP | csum::IP6_TCP) != 0 {
        return Ok(());
    }
    by.put(m, off + 16).map(|_| ())
}

/// `pf_normalize_mss`.
fn limit_mss(m: &mut Packet, off: usize, most: u16) -> Result<(), NoBufs> {
    let mut b = [0; 40];
    let o = tcp_options(m, off, &mut b);
    let (mut by, mut from) = (Shift::default(), 0);
    let mut changed = false;
    while let Some(at) = option(o, from, 2, 4) {
        if u16::from_be_bytes([o[at + 2], o[at + 3]]) > most {
            patch(o, at + 2, most.to_be_bytes(), &mut by);
            changed = true;
        }
        from = at + usize::from(o[at + 1]);
    }
    if changed {
        m.data.copy_in(off + 20, o)?;
        mend_tcp(m, off, by)?;
    }
    Ok(())
}
