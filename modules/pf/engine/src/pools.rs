// SPDX-License-Identifier: BSD-2-Clause
//! The addresses that a rule translates or routes to, and which of them a
//! connection gets.
//!
//! Behavior reference: sys/netpfil/pf/pf_lb.c (`pf_map_addr`, `pf_hash`),
//! pf_table.c (`pfr_pool_get`), pf_if.c (`pfi_dynaddr_update`).

use alloc::sync::Arc;
use alloc::vec::Vec;

use abi::errno::Errno;
use crypto::siphash::siphash24;
use net::addr::is_linklocal6;
use net::netlink::Msg;
use net::view::View;
use sync::SpinLock;

use crate::eval::World;
use crate::places::{self, Net, mask_of};
use crate::rule::{Address, INET, INET6, Pool, Rule, Use, kind, padded};
use crate::sources::{For, Sources, Wants};
use crate::tables::{Content, Table};
use crate::wire::{Name, Value, attributes};

/// How a pool chooses (`PF_POOL_TYPEMASK`).
pub(crate) mod by {
    pub(crate) const NONE: u8 = 0;
    pub(crate) const BITMASK: u8 = 1;
    pub(crate) const RANDOM: u8 = 2;
    pub(crate) const SOURCE_HASH: u8 = 3;
    pub(crate) const ROUND_ROBIN: u8 = 4;
    const MASK: u8 = 0xf;

    pub(crate) fn of(options: u8) -> u8 {
        options & MASK
    }
}

/// `PF_POOL_STICKYADDR`, `PF_POOL_ENDPI`, `PF_POOL_IPV6NH`.
pub(crate) const STICKY: u8 = 0x20;
pub(crate) const ENDPOINT: u8 = 0x40;
const V6_FIRST: u8 = 0x80;

/// One of a pool's (`struct pf_kpooladdr`).
#[derive(Clone, Debug, Default)]
pub(crate) struct Member {
    pub(crate) address: Address,
    /// For a route: by which interface.
    pub(crate) interface: Name<16>,
    /// 0 if it was not said.
    pub(crate) family: u8,
    pub(crate) table: Option<Arc<Table>>,
}

/// Whose turn it is.
#[derive(Clone, Copy, Debug, Default)]
struct Turn {
    /// The member.
    at: usize,
    /// In its table, the entry; none to begin.
    index: Option<usize>,
    counter: [u8; 16],
    /// Which family's a pool of routes that prefers IPv6's looks for.
    next_hop: u8,
}

/// A rule's addresses for one use, and where it is with them (`struct
/// pf_kpool`).
#[derive(Debug)]
pub(crate) struct Choice {
    pub(crate) members: Vec<Member>,
    turn: SpinLock<Turn>,
}

impl Default for Choice {
    fn default() -> Self {
        Self::new(Vec::new(), &Pool::default())
    }
}

/// What choosing looks at.
#[derive(Clone, Copy)]
pub(crate) struct Around<'a> {
    pub(crate) world: &'a World,
    pub(crate) view: &'a View,
    pub(crate) random: fn() -> u32,
    pub(crate) sources: &'a Sources,
}

/// What was chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Chosen {
    pub(crate) addr: [u8; 16],
    pub(crate) family: u8,
    /// The place of the member it is of.
    pub(crate) member: usize,
}

impl Around<'_> {
    /// `pf_map_addr_sn`: [`Choice::pick`] of `r`'s addresses for `pool`, but
    /// with `sticky-address` the one that the same source had before.
    pub(crate) fn pick(
        &self,
        r: &Arc<Rule>,
        pool: Use,
        (from, theirs): (&[u8; 16], u8),
        family: u8,
        first: Option<&mut [u8; 16]>,
    ) -> Option<Chosen> {
        let set = r.set.pool(pool);
        if set.is_sticky() {
            let w = Wants {
                rule: r,
                addr: from,
                family: theirs,
            };
            let use_ = if pool == Use::Route {
                For::Route
            } else {
                For::Nat
            };
            if let Some(c) = self.sources.before(&w, use_) {
                if let Some(f) = first {
                    *f = c.addr;
                }
                return Some(c);
            }
        }
        r.pools[pool as usize].pick(set, self, from, family, first)
    }
}

/// The addresses of a table or of an interface, in order.
enum Nets<'a> {
    Table(&'a Content, &'a Table),
    Own(Vec<Net>),
}

impl Nets<'_> {
    /// How many, of both families.
    fn len(&self) -> usize {
        match self {
            Self::Table(c, _) => c.len(),
            Self::Own(all) => all.len(),
        }
    }

    /// Number `i` of `family`'s, exceptions not counted.
    fn nth(&self, i: usize, family: u8) -> Option<Net> {
        match self {
            Self::Table(c, _) => c.nth(i, family),
            Self::Own(all) => all.iter().filter(|n| n.family == family).nth(i).copied(),
        }
    }

    /// The narrowest that holds `a`.
    fn narrowest(&self, a: &[u8; 16], family: u8) -> Option<Net> {
        match self {
            Self::Table(c, _) => c.find(a, family).map(|(p, _)| Net {
                addr: p.addr,
                bits: p.bits,
                family,
            }),
            Self::Own(all) => all
                .iter()
                .filter(|n| n.family == family && holds(n, a))
                .max_by_key(|n| n.bits)
                .copied(),
        }
    }

    fn asked(&self, found: bool) {
        if let Self::Table(_, t) = self {
            t.asked(found);
        }
    }

    /// `pfr_pool_get`: the next address of `family`, from entry `index` and
    /// address `counter` on, which move to it; with `once`, none after the
    /// last. Of an interface's, link-local ones are passed over.
    fn next(
        &self,
        index: &mut Option<usize>,
        counter: &mut [u8; 16],
        family: u8,
        once: bool,
    ) -> bool {
        let found = self.search(*index, counter, family, once);
        self.asked(found.is_some());
        if let Some((i, a)) = found {
            (*index, *counter) = (Some(i), a);
        }
        found.is_some()
    }

    fn search(
        &self,
        index: Option<usize>,
        counter: &[u8; 16],
        family: u8,
        once: bool,
    ) -> Option<(usize, [u8; 16])> {
        let unfit =
            |a: &[u8; 16]| matches!(self, Self::Own(_)) && family == INET6 && is_linklocal6(a);
        let index = index.filter(|i| *i < self.len());
        let mut go_on = index.is_some() && *counter != [0; 16];
        let start = index.unwrap_or(0);
        let mut i = start;
        let mut around = false;
        loop {
            if around && i == start {
                return None;
            }
            let block = match self.nth(i, family) {
                Some(n) => n,
                None if around || once => return None,
                None => {
                    (i, around) = (0, true);
                    self.nth(0, family)?
                }
            };
            let mut a = if go_on { *counter } else { block.addr };
            go_on = false;
            // Past the narrower ones within it, which have their own turn.
            while holds(&block, &a) {
                let n = self.narrowest(&a, family).unwrap_or(block);
                if n == block && !unfit(&a) {
                    return Some((i, a));
                }
                if n == block && is_host(&block) {
                    break;
                }
                let end = mix(&a, &[0xff; 16], &mask_of(n.bits));
                let next = after(&end, family);
                if next <= a {
                    // Past the last address there is.
                    break;
                }
                a = next;
            }
            i += 1;
        }
    }
}

fn holds(n: &Net, a: &[u8; 16]) -> bool {
    is_in(a, &n.addr, &mask_of(n.bits))
}

fn is_host(n: &Net) -> bool {
    n.bits == if n.family == INET { 32 } else { 128 }
}

/// `pf_match_addr`.
fn is_in(a: &[u8; 16], net: &[u8; 16], mask: &[u8; 16]) -> bool {
    a.iter()
        .zip(net)
        .zip(mask)
        .all(|((a, n), m)| (a ^ n) & m == 0)
}

/// `pf_poolmask`: `net` where `mask` is set, `rest` elsewhere.
pub(crate) fn mix(net: &[u8; 16], rest: &[u8; 16], mask: &[u8; 16]) -> [u8; 16] {
    core::array::from_fn(|i| net[i] & mask[i] | rest[i] & !mask[i])
}

/// `pf_addr_inc`.
fn after(a: &[u8; 16], family: u8) -> [u8; 16] {
    if family == INET {
        let mut out = [0; 16];
        let n = u32::from_be_bytes([a[0], a[1], a[2], a[3]]).wrapping_add(1);
        out[..4].copy_from_slice(&n.to_be_bytes());
        return out;
    }
    u128::from_be_bytes(*a).wrapping_add(1).to_be_bytes()
}

/// `a` with nothing past what `family` has.
pub(crate) fn only(mut a: [u8; 16], family: u8) -> [u8; 16] {
    if family == INET {
        a[4..].fill(0);
    }
    a
}

/// `pf_hash`: a number and an address made of `from`.
fn hash(key: &[u8; 16], from: &[u8; 16], family: u8) -> (u64, [u8; 16]) {
    let n = if family == INET { 4 } else { 16 };
    let h = siphash24(key, &from[..n]);
    let mut out = [0; 16];
    out[..8].copy_from_slice(&h.to_ne_bytes());
    // The rest is the same, turned about.
    let (a, b) = out.split_at_mut(8);
    let halves = [&a[4..], &a[..4]];
    for (to, from) in b.iter_mut().zip(halves.into_iter().flatten()) {
        *to = !from;
    }
    (h, out)
}

impl Member {
    /// `struct pf_pooladdr`: `PF_PA_ADDR` and `PF_PA_IFNAME`.
    ///
    /// # Errors
    ///
    /// `EINVAL` for a value of the wrong size.
    pub(crate) fn read(b: &[u8]) -> Result<Self, Errno> {
        let mut m = Self::default();
        for (ty, d) in attributes(b) {
            match ty {
                1 => m.address = Address::read(d)?,
                2 => m.interface = Value::read(d)?,
                _ => {}
            }
        }
        Ok(m)
    }

    pub(crate) fn write(&self, m: &mut Msg, ty: u16) {
        let at = m.nest(ty);
        self.address.write(m, 1);
        self.interface.write(m, 2);
        m.end_nest(at);
    }

    /// `struct pf_addr_wrap` as FreeBSD has it in memory, but for the pointer
    /// in it: names lie over the address and mask.
    pub(crate) fn raw(&self) -> [u8; 48] {
        let a = &self.address;
        let mut b = [0; 48];
        b[..16].copy_from_slice(&a.addr);
        b[16..32].copy_from_slice(&a.mask);
        match a.kind {
            kind::DYNAMIC => b[..16].copy_from_slice(&padded::<16>(a.interface.bytes())),
            kind::TABLE => b[..32].copy_from_slice(&padded::<32>(a.table.bytes())),
            _ => {}
        }
        (b[40], b[41]) = (a.kind, a.flags);
        b
    }

    /// The nets of its table or interface.
    fn nets<'a>(&'a self, a: &Around<'a>, family: u8) -> Option<Nets<'a>> {
        match self.address.kind {
            kind::TABLE => {
                let t = self.table.as_ref()?;
                a.world.content(t).map(|c| Nets::Table(c, t))
            }
            kind::DYNAMIC => {
                let family = if self.family == 0 {
                    family
                } else {
                    self.family
                };
                Some(Nets::Own(places::sorted(&self.address, family, a.view)))
            }
            _ => None,
        }
    }

    /// Its address and mask, for `family`.
    fn net(&self, a: &Around<'_>, family: u8) -> Option<([u8; 16], [u8; 16])> {
        fixed(&self.address, a.view, family)
    }
}

/// The address and mask that `w`, not a table, stands for in `family`: an
/// interface's first.
pub(crate) fn fixed(w: &Address, v: &View, family: u8) -> Option<([u8; 16], [u8; 16])> {
    match w.kind {
        kind::MASK => Some((w.addr, w.mask)),
        kind::DYNAMIC => {
            let all = places::sorted(w, family, v);
            let n = all.iter().find(|n| n.family == family)?;
            Some((n.addr, mask_of(n.bits)))
        }
        _ => None,
    }
}

impl Choice {
    /// `members`, to begin where `set` says.
    pub(crate) fn new(members: Vec<Member>, set: &Pool) -> Self {
        // -1 for none yet.
        let index = i32::try_from(set.index).ok();
        Self {
            members,
            turn: SpinLock::new(Turn {
                at: 0,
                index: index.and_then(|i| usize::try_from(i).ok()),
                counter: set.counter,
                next_hop: INET6,
            }),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.members.is_empty()
    }

    /// `pf_map_addr`: an address of `family` for a connection from `from`;
    /// none if there is none. `first` is zero at the first of several
    /// questions about one connection, and is set to the first answer.
    pub(crate) fn pick(
        &self,
        set: &Pool,
        a: &Around<'_>,
        from: &[u8; 16],
        family: u8,
        first: Option<&mut [u8; 16]>,
    ) -> Option<Chosen> {
        let how = by::of(set.options);
        let v6_first = set.options & V6_FIRST != 0;
        let mut turn = self.turn.lock();
        if how == by::ROUND_ROBIN {
            let c = self.in_turn(&mut turn, a, family, v6_first)?;
            if let Some(f) = first.filter(|f| **f == [0; 16]) {
                *f = c.addr;
            }
            return Some(c);
        }
        let (at, m) = (turn.at, self.members.get(turn.at)?);
        let chosen = |addr, family| {
            let addr = only(addr, family);
            Some(Chosen {
                addr,
                family,
                member: at,
            })
        };
        let listed = matches!(m.address.kind, kind::TABLE | kind::DYNAMIC);
        if listed && matches!(how, by::RANDOM | by::SOURCE_HASH) {
            let nets = m.nets(a, family)?;
            let count = u64::try_from(nets.len()).unwrap_or(0).max(1);
            let wanted: &[u8] = match (v6_first, family) {
                // IPv4 goes by an IPv6 router if there is one.
                (true, INET) => &[INET6, INET],
                (true, _) => &[INET6],
                (false, INET) => &[INET],
                (false, _) => &[INET6],
            };
            let n = if how == by::RANDOM {
                u64::from((a.random)())
            } else {
                hash(&set.key, from, family).0
            };
            turn.index = usize::try_from(n % count).ok();
            for f in wanted {
                let Turn { index, counter, .. } = &mut *turn;
                *counter = [0; 16];
                if nets.next(index, counter, *f, false) {
                    return chosen(turn.counter, *f);
                }
            }
            return None;
        }
        let family = if v6_first && !listed {
            if m.family == INET && family == INET6 {
                return None;
            }
            m.family
        } else {
            if m.family != 0 && m.family != family {
                return None;
            }
            family
        };
        let (net, mask) = m.net(a, family)?;
        match how {
            by::NONE => chosen(net, family),
            by::BITMASK => chosen(mix(&net, from, &mask), family),
            by::SOURCE_HASH => {
                let (_, h) = hash(&set.key, from, family);
                chosen(mix(&net, &h, &mask), family)
            }
            by::RANDOM => {
                let begin = first.filter(|f| **f == [0; 16]);
                if begin.is_some() {
                    for w in turn.counter.as_chunks_mut::<4>().0 {
                        *w = (a.random)().to_ne_bytes();
                    }
                } else {
                    turn.counter = after(&turn.counter, family);
                }
                let addr = only(mix(&net, &turn.counter, &mask), family);
                if let Some(f) = begin {
                    *f = addr;
                }
                chosen(addr, family)
            }
            _ => None,
        }
    }

    /// The next one, of any member.
    fn in_turn(
        &self,
        turn: &mut Turn,
        a: &Around<'_>,
        family: u8,
        v6_first: bool,
    ) -> Option<Chosen> {
        let start = turn.at;
        // Where it is, then the next ones, and this from its beginning.
        for n in 0..=self.members.len() {
            let at = (start + n) % self.members.len();
            if n > 0 {
                (turn.at, turn.next_hop) = (at, INET6);
            }
            let m = &self.members[at];
            loop {
                if n > 0 {
                    turn.index = None;
                }
                let f = if v6_first { turn.next_hop } else { family };
                if let Some(addr) = Self::here(turn, m, a, f, n > 0) {
                    turn.counter = after(&addr, f);
                    return Some(Chosen {
                        addr,
                        family: f,
                        member: at,
                    });
                }
                if !v6_first || family != INET || f != INET6 {
                    break;
                }
                (turn.index, turn.next_hop) = (None, INET);
            }
        }
        None
    }

    /// The next of `m`, or, `anew`, its first.
    fn here(turn: &mut Turn, m: &Member, a: &Around<'_>, f: u8, anew: bool) -> Option<[u8; 16]> {
        if m.address.kind == kind::MASK {
            let (net, mask) = (&m.address.addr, &m.address.mask);
            if m.family != f {
                return None;
            }
            return if anew {
                Some(only(*net, f))
            } else {
                let c = only(turn.counter, f);
                is_in(&c, &only(*net, f), &only(*mask, f)).then_some(c)
            };
        }
        let nets = m.nets(a, f)?;
        let Turn { index, counter, .. } = turn;
        nets.next(index, counter, f, true).then_some(turn.counter)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn four(a: [u8; 4]) -> [u8; 16] {
        let mut out = [0; 16];
        out[..4].copy_from_slice(&a);
        out
    }

    #[test]
    fn a_list_is_gone_through_net_by_net() {
        let net = |a, bits| Net {
            addr: four(a),
            bits,
            family: INET,
        };
        let nets = Nets::Own(alloc::vec![
            net([10, 0, 0, 0], 30),
            net([10, 0, 0, 1], 32),
            net([10, 0, 1, 1], 32)
        ]);
        let (mut index, mut c) = (None, [0; 16]);
        let mut got = Vec::new();
        while nets.next(&mut index, &mut c, INET, true) {
            got.push(c[2] * 10 + c[3]);
            c = after(&c, INET);
        }
        // The narrow one within the first has a turn of its own.
        assert_eq!(got, [0, 2, 3, 1, 11]);
        assert!(!nets.next(&mut None, &mut [0; 16], INET6, false));
        // The last address there is does not lead around to the first.
        let nets = Nets::Own(alloc::vec![net([255, 255, 255, 254], 31)]);
        let mut c = four([255; 4]);
        assert!(nets.next(&mut Some(0), &mut c, INET, true));
        c = after(&c, INET);
        assert_eq!(c, [0; 16]);
    }

    #[test]
    fn a_source_has_one_hash() {
        let key = core::array::from_fn(|i| u8::try_from(i).unwrap());
        let (n, h) = hash(&key, &four([1, 2, 3, 4]), INET);
        assert_eq!(h[..8], n.to_ne_bytes());
        assert_eq!(h[8..12], [!h[4], !h[5], !h[6], !h[7]]);
        assert_ne!(n, hash(&key, &four([1, 2, 3, 5]), INET).0);
    }
}
