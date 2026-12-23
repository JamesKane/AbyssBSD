// SPDX-License-Identifier: BSD-2-Clause
//! Fragments, held until the packet they are of is whole: the rules see that,
//! with its ports, and not a piece without any.
//!
//! Strangers send them, so what may be held is bounded: the number of pieces
//! in all, and of those that begin in any 4 KiB of a packet, or a packet of
//! very many small ones would take long to put in order. Pieces that overlap
//! are how a packet is slipped past a filter that puts it together otherwise
//! than its receiver does: IPv4's are cut so that they do not, and an IPv6
//! packet that has any is dropped whole (RFC 5722).
//!
//! Behavior reference: sys/netpfil/pf/pf_norm.c (`pf_fillup_fragment`,
//! `pf_join_fragment`, `pf_reassemble`, `pf_reassemble6`,
//! `pf_flush_fragments`, `pf_purge_fragments`).

use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use core::num::NonZeroU16;

use mbuf::{Packet, Pieces};
use sync::SpinLock;

use crate::packet::Reason;
use crate::rewrite::Shift;
use crate::rule::{INET, INET6};

/// `IP_MAXPACKET`, `IPV6_MAXPACKET`.
const LONGEST: usize = 65535;
/// `PF_FRAG_ENTRY_POINTS`, and what each is about.
const SECTIONS: usize = 16;
const SECTION: usize = 0x1_0000 / SECTIONS;
/// `PF_FRAG_ENTRY_LIMIT`.
const PER_SECTION: u8 = 64;

/// What the pieces of one packet have in common (`struct pf_frnode`, and the
/// identification).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Of {
    pub(crate) family: u8,
    /// IPv4's; IPv6 pieces may say different ones, and the first is right.
    pub(crate) proto: u8,
    /// The interface, if an address is good on one link only.
    pub(crate) zone: u16,
    pub(crate) id: u32,
    pub(crate) src: [u8; 16],
    pub(crate) dst: [u8; 16],
}

/// One fragment (`struct pf_frent`).
#[derive(Debug)]
pub(crate) struct Piece {
    pub(crate) m: Packet,
    /// Where its data begins.
    pub(crate) data: usize,
    /// Of IPv6, where the last extension header before the fragment header
    /// is, or 0.
    pub(crate) last: usize,
    pub(crate) len: usize,
    /// Whether it is not the last of the packet.
    pub(crate) more: bool,
}

/// A packet in pieces (`struct pf_fragment`).
#[derive(Debug, Default)]
struct Queue {
    /// By where in the packet's data they are; none overlaps another.
    pieces: BTreeMap<usize, Piece>,
    /// How many there are, by the section they begin in.
    sections: [u8; SECTIONS],
    /// Their lengths together.
    held: usize,
    /// The longest that came.
    most: usize,
    /// When the first came.
    since: u64,
    /// Its place in [`All::order`].
    turn: u64,
}

impl Queue {
    /// The end of the last piece, and whether there is more after it.
    fn end(&self) -> (usize, bool) {
        let last = self.pieces.last_key_value();
        last.map_or((0, true), |(at, p)| (at + p.len, p.more))
    }

    fn is_whole(&self) -> bool {
        let (end, more) = self.end();
        !more && self.held == end
    }

    /// `pf_frent_insert`: gives `p` back if its section is full.
    fn put(&mut self, at: usize, p: Piece) -> Option<Piece> {
        let n = &mut self.sections[at / SECTION];
        if *n >= PER_SECTION {
            return Some(p);
        }
        *n += 1;
        self.held += p.len;
        self.pieces.insert(at, p);
        None
    }

    /// `pf_frent_remove`.
    fn take(&mut self, at: usize) -> Option<Piece> {
        let p = self.pieces.remove(&at)?;
        self.sections[at / SECTION] -= 1;
        self.held -= p.len;
        Some(p)
    }
}

/// The packets in pieces.
#[derive(Debug, Default)]
struct All {
    queues: BTreeMap<Of, Queue>,
    /// The one that a piece came for longest ago first (`pf_fragqueue`).
    order: BTreeMap<u64, Of>,
    turn: u64,
    /// The pieces in all.
    count: usize,
}

/// What goes is dropped only once the lock is let go.
type Trash = (Vec<Queue>, Vec<Piece>);

impl All {
    fn remove(&mut self, of: &Of) -> Option<Queue> {
        let q = self.queues.remove(of)?;
        self.order.remove(&q.turn);
        self.count -= q.pieces.len();
        Some(q)
    }

    /// `pf_flush_fragments`: makes room for a tenth.
    fn flush(&mut self, trash: &mut Trash) {
        let goal = self.count * 9 / 10;
        while self.count > goal {
            let Some((_, of)) = self.order.first_key_value() else {
                return;
            };
            let of = *of;
            trash.0.extend(self.remove(&of));
        }
    }

    /// `pf_fillup_fragment`: the queue `p` completes, if it does.
    fn add(
        &mut self,
        of: Of,
        (at, mut p): (usize, Piece),
        limit: usize,
        now: u64,
        trash: &mut Trash,
    ) -> Result<Option<Queue>, Reason> {
        if limit != 0 && self.count >= limit {
            self.flush(trash);
            if self.count >= limit {
                return Err(Reason::Memory);
            }
        }
        self.turn += 1;
        let turn = self.turn;
        let (mut at, new) = (at, !self.queues.contains_key(&of));
        let q = self.queues.entry(of).or_insert_with(|| Queue {
            since: now,
            ..Queue::default()
        });
        self.order.remove(&q.turn);
        self.order.insert(turn, of);
        q.turn = turn;
        q.most = q.most.max(p.len);
        if new {
            self.count += 1;
            // The first of a section always has a place.
            let _ = q.put(at, p);
            return Ok(None);
        }
        let (end, more) = q.end();
        let to = at + p.len;
        // Only the last may say it is, and there is only one last.
        let odd = if to < end {
            !p.more
        } else if more {
            to == end && !p.more
        } else {
            to > end || p.more
        };
        let v6 = of.family == INET6;
        if odd {
            if v6 {
                trash.0.extend(self.remove(&of));
            }
            return Err(Reason::Fragment);
        }
        let before = q.pieces.range(..=at).next_back();
        if let Some(cut) = before.and_then(|(b, o)| (b + o.len).checked_sub(at))
            && cut > 0
        {
            if v6 {
                trash.0.extend(self.remove(&of));
                return Err(Reason::Fragment);
            }
            if cut >= p.len {
                // All of it is there.
                return Err(Reason::None);
            }
            at += cut;
            p.data += cut;
            p.len -= cut;
        }
        while let Some((&next, o)) = q.pieces.range(at..to).next() {
            if v6 {
                trash.0.extend(self.remove(&of));
                return Err(Reason::Fragment);
            }
            let (cut, len) = (to - next, o.len);
            let Some(mut o) = q.take(next) else {
                break;
            };
            self.count -= 1;
            if cut >= len {
                trash.1.push(o);
                continue;
            }
            o.data += cut;
            o.len -= cut;
            if let Some(o) = q.put(to, o) {
                // It cannot become whole any more.
                trash.1.push(o);
                trash.0.extend(self.remove(&of));
                return Err(Reason::Fragment);
            }
            self.count += 1;
            break;
        }
        if q.put(at, p).is_some() {
            return Err(Reason::Fragment);
        }
        self.count += 1;
        if !q.is_whole() {
            return Ok(None);
        }
        Ok(self.remove(&of))
    }
}

/// A network stack's fragments.
#[derive(Debug)]
pub(crate) struct Fragments(SpinLock<All>);

impl Default for Fragments {
    fn default() -> Self {
        Self(SpinLock::new(All::default()))
    }
}

impl Fragments {
    /// Holds `p`, the data of packet `of` from `at` on: the packet, once it is
    /// whole. There are to be no more than `limit` pieces, or any number if
    /// that is 0.
    ///
    /// # Errors
    ///
    /// Why it is dropped, or the whole packet.
    pub(crate) fn add(
        &self,
        of: Of,
        at: usize,
        p: Piece,
        limit: u32,
        now: u64,
    ) -> Result<Option<Packet>, Reason> {
        // Of whole units but the last, not empty, and within a packet.
        if p.len == 0 || p.more && !p.len.is_multiple_of(8) || at + p.len > LONGEST {
            return Err(Reason::Fragment);
        }
        let limit = usize::try_from(limit).unwrap_or(0);
        let mut trash = Trash::default();
        let whole = self.0.lock().add(of, (at, p), limit, now, &mut trash);
        drop(trash);
        match whole? {
            Some(q) => join(&of, q).map(Some),
            None => Ok(None),
        }
    }

    /// `pf_purge_expired_fragments`: drops the packets that began to come at
    /// `before` or earlier, those first that nothing came for longest.
    pub(crate) fn purge(&self, before: u64) {
        loop {
            let old = {
                let mut all = self.0.lock();
                let first = all.order.first_key_value().map(|(_, of)| *of);
                let is_old = |of: &Of| all.queues.get(of).is_some_and(|q| q.since <= before);
                first.filter(is_old).and_then(|of| all.remove(&of))
            };
            if old.is_none() {
                return;
            }
        }
    }

    /// How many pieces there are.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        let all = self.0.lock();
        assert_eq!(all.order.len(), all.queues.len());
        let n = all.queues.values().map(|q| q.pieces.len()).sum::<usize>();
        assert_eq!(n, all.count);
        n
    }
}

/// `pf_join_fragment` and the ends of `pf_reassemble` and `pf_reassemble6`:
/// the packet, with the headers of its first piece.
fn join(of: &Of, q: Queue) -> Result<Packet, Reason> {
    let (total, _) = q.end();
    let (most, mut pieces) = (q.most, q.pieces.into_values());
    let first = pieces.next().ok_or(Reason::Fragment)?;
    let (mut m, mut head) = (first.m, first.data);
    let cut = |m: &mut Packet, n: usize| -> Result<(), Reason> {
        if m.len() > n {
            m.data.split_off(n).map_err(|_| Reason::Memory)?;
        }
        Ok(())
    };
    cut(&mut m, head + first.len)?;
    for p in pieces {
        let mut b = p.m;
        b.data.trim_front(p.data);
        cut(&mut b, p.len)?;
        m.data.append(b.data);
    }
    // What a device found out about the pieces is not true of the whole.
    (m.hdr.csum_flags, m.hdr.csum_data) = (0, 0);
    if of.family == INET {
        let mut h = [0; 20];
        m.data.copy_out(0, &mut h);
        let old = h;
        let len = u16::try_from(head + total).map_err(|_| Reason::Short)?;
        h[2..4].copy_from_slice(&len.to_be_bytes());
        // Whole, and with nothing said of whether it may be cut.
        h[6] &= 0x40;
        h[7] = 0;
        let mut by = Shift::default();
        by.change(&old, &h);
        let sum = by.sum(u16::from_be_bytes([h[10], h[11]]));
        h[10..12].copy_from_slice(&sum.to_be_bytes());
        m.data.copy_in(0, &h).map_err(|_| Reason::Memory)?;
    } else {
        // Without the fragment header, of which the one before it says what
        // that said.
        let mut b = alloc::vec![0; head];
        m.data.copy_out(0, &mut b);
        head -= 8;
        let next = if first.last == 0 { 6 } else { first.last };
        *b.get_mut(next).ok_or(Reason::Fragment)? = b[head];
        let len = u16::try_from(head - 40 + total).map_err(|_| Reason::Short)?;
        b[4..6].copy_from_slice(&len.to_be_bytes());
        m.data.trim_front(head + 8);
        let to = m.prepend(head).map_err(|_| Reason::Memory)?;
        to.copy_from_slice(&b[..head]);
    }
    let most = u16::try_from(most).ok().and_then(NonZeroU16::new);
    m.hdr.pieces = most.map(|most| Pieces {
        most,
        unfragmentable: u16::try_from(head).unwrap_or(0),
        id: of.id,
    });
    Ok(m)
}

/// What an error is about that says that at most `mtu` bytes of `m` can go: it,
/// or if it came in pieces and is of IPv6 each of them that is too long, as it
/// is to be cut again, for its sender knows of no other. If not even what is in
/// a piece can go, it is about the whole (`pf_max_frag_size`).
#[inline(never)]
pub(crate) fn told_of(mut m: Packet, mtu: u32, mut tell: impl FnMut(Packet)) {
    let Some(c) = m.hdr.pieces.take() else {
        return tell(m);
    };
    let head = usize::from(c.unfragmentable);
    let len = usize::from(c.most.get() & !7);
    let mut b = alloc::vec![0; head + 8];
    let got = m.data.copy_out(0, &mut b[..head]);
    let whole = u32::from(c.most.get()) > mtu || len == 0;
    if whole || got < 40 || got < head || b[0] >> 4 != 6 || m.len() <= head {
        return tell(m);
    }
    // Where the protocol of what is cut is said.
    let (mut says, mut at) = (6, 40);
    while at + 2 <= head {
        says = at;
        at += (usize::from(b[at + 1]) + 1) * 8;
    }
    if at != head {
        return tell(m);
    }
    b[head] = core::mem::replace(&mut b[says], 44);
    b[head + 4..].copy_from_slice(&c.id.to_be_bytes());
    let all = m.len() - head;
    let most = usize::try_from(mtu).unwrap_or(usize::MAX);
    for at in (0..all).step_by(len) {
        let here = len.min(all - at);
        if b.len() + here <= most {
            continue;
        }
        let more = u16::from(at + here < all);
        let long = u16::try_from(b.len() - 40 + here).unwrap_or(0);
        let field = u16::try_from(at).unwrap_or(0) | more;
        b[4..6].copy_from_slice(&long.to_be_bytes());
        b[head + 2..head + 4].copy_from_slice(&field.to_be_bytes());
        let Ok(mut piece) = m.copy() else {
            return;
        };
        piece.data.trim_front(head + at);
        if here < piece.len() && piece.data.split_off(here).is_err() {
            return;
        }
        let Ok(to) = piece.prepend(b.len()) else {
            return;
        };
        to.copy_from_slice(&b);
        tell(piece);
    }
}

/// `pf_translate_af`: what is said of the fragments of an IPv4 packet, once it
/// is one of IPv6, whose header is longer and is followed by another.
pub(crate) fn pieces_across(c: Pieces) -> Option<Pieces> {
    const MORE: u16 = 40 - 20 + 8;
    let most = c.most.get().checked_sub(MORE).filter(|n| *n >= 8)?;
    Some(Pieces {
        most: NonZeroU16::new(most)?,
        unfragmentable: 40,
        id: c.id,
    })
}

/// What the fragment header at `at` of `m` says: where in the packet the data
/// is, whether there is more, and the identification.
pub(crate) fn header6(m: &Packet, at: usize) -> Option<(usize, bool, u32)> {
    let mut b = [0; 8];
    if m.data.copy_out(at, &mut b) != b.len() {
        return None;
    }
    let field = u16::from_be_bytes([b[2], b[3]]);
    let id = u32::from_be_bytes([b[4], b[5], b[6], b[7]]);
    Some((usize::from(field & !7), field & 1 != 0, id))
}
