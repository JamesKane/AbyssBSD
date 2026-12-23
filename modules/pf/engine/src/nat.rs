// SPDX-License-Identifier: BSD-2-Clause
//! What a rule that translates makes of a connection's ends, and the UDP
//! ports that stay the same whoever is asked (`endpoint-independent`).
//!
//! Behavior reference: sys/netpfil/pf/pf_lb.c (`pf_get_transaddr`,
//! `pf_get_transaddr_af`, `pf_get_sport`, `pf_get_mape_sport`), pf.c (`pf_udp_mapping_*`).

use alloc::collections::BTreeMap;
use alloc::sync::Arc;

use sync::SpinLock;

use crate::across::{Far, embed, extract, onto, proto_of};
use crate::packet::{Described, Ends, Head, Reason, proto};
use crate::places::bits_of;
use crate::pools::{Around, Choice, Chosen, ENDPOINT, by, fixed, mix, only};
use crate::rule::{Address, INET, INET6, Pool, Rule, Use, kind};
use crate::states::States;

/// `PF_NAT_PROXY_PORT_LOW`, `_HIGH`.
const PORTS: [u16; 2] = [50001, 65535];
/// `net.pf.rdr_srcport_rewrite_tries`.
const TRIES: usize = 16;

/// Which kind of translation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Way {
    /// Of the source, with a port that is free.
    Nat,
    /// One for one, both ways.
    Binat,
    /// Of the destination.
    Rdr,
}

/// One end of a UDP connection: family, address and port, in one.
type End = [u8; 19];

fn end(family: u8, addr: &[u8; 16], port: u16) -> End {
    let mut e = [family; 19];
    e[1..17].copy_from_slice(addr);
    e[17..].copy_from_slice(&port.to_be_bytes());
    e
}

/// What an end is in the table.
#[derive(Clone, Copy, Debug)]
enum Is {
    /// Someone inside, whom the outside knows by this address and port, and
    /// how many states there are by it.
    Inside([u8; 16], u16, usize),
    Outside,
}

/// The ends that endpoint-independent rules gave out
/// (`V_pf_udpendpointhash`).
#[derive(Debug)]
pub(crate) struct Mappings(SpinLock<BTreeMap<End, Is>>);

impl Default for Mappings {
    fn default() -> Self {
        Self(SpinLock::new(BTreeMap::new()))
    }
}

/// A hold on one, which goes with the last.
#[derive(Debug)]
pub(crate) struct Mapping {
    all: Arc<Mappings>,
    inside: End,
}

impl Mappings {
    /// `pf_udp_mapping_find`: what the outside knows `inside` by.
    fn find(self: &Arc<Self>, inside: End) -> Option<([u8; 16], u16, Mapping)> {
        let mut all = self.0.lock();
        let Some(Is::Inside(a, p, n)) = all.get_mut(&inside) else {
            return None;
        };
        *n += 1;
        let hold = Mapping {
            all: Arc::clone(self),
            inside,
        };
        Some((*a, *p, hold))
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.0.lock().len()
    }

    /// `pf_udp_mapping_insert`: none if another has one of the ends.
    fn insert(self: &Arc<Self>, inside: End, to: ([u8; 16], u16)) -> Option<Mapping> {
        let outside = end(inside[0], &to.0, to.1);
        let mut all = self.0.lock();
        if all.contains_key(&inside) || all.contains_key(&outside) {
            return None;
        }
        all.insert(outside, Is::Outside);
        // Last: one whose ends are the same is from the inside.
        all.insert(inside, Is::Inside(to.0, to.1, 1));
        Some(Mapping {
            all: Arc::clone(self),
            inside,
        })
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        let mut all = self.all.0.lock();
        if let Some(Is::Inside(a, p, n)) = all.get_mut(&self.inside) {
            *n -= 1;
            if *n == 0 {
                let outside = end(self.inside[0], a, *p);
                all.remove(&self.inside);
                all.remove(&outside);
            }
        }
    }
}

/// What a connection becomes.
#[derive(Debug)]
pub(crate) struct Translated {
    pub(crate) ends: Ends,
    pub(crate) mapping: Option<Mapping>,
    /// What it got of the rule's addresses, but for `binat`.
    pub(crate) by: Option<Chosen>,
}

/// What a source becomes: the address, the port, and which member of the pool
/// it is by.
type Source = ([u8; 16], u16, Option<Mapping>, usize);

/// The question for a source port.
struct Ask<'a> {
    around: &'a Around<'a>,
    states: Option<&'a States>,
    p: &'a Described,
    from: Ends,
    pool: (&'a Choice, &'a Pool),
    rule: &'a Arc<Rule>,
    which: Use,
}

/// `pf_get_transaddr`: what rule `r` makes of `p`, by its addresses for
/// `pool`; none if it is the same as before.
///
/// # Errors
///
/// `MapFailed` if there is no address, or no port that is free.
pub(crate) fn translate(
    a: &Around<'_>,
    states: Option<&States>,
    r: &Arc<Rule>,
    (way, pool): (Way, Use),
    p: &Described,
) -> Result<Option<Translated>, Reason> {
    let ask = Ask {
        around: a,
        states,
        p,
        from: p.ends(),
        pool: (&r.pools[pool as usize], r.set.pool(pool)),
        rule: r,
        which: pool,
    };
    let mut ends = ask.from;
    let mut mapping = None;
    let mut by = None;
    match way {
        Way::Nat => {
            let ports = if p.proto == proto::ICMP {
                [1, u16::MAX]
            } else {
                ask.pool.1.ports
            };
            let found = if ask.pool.1.mape.0 > 0 {
                ask.mape()
            } else {
                ask.source(ports)
            };
            let found = found.ok_or(Reason::MapFailed)?;
            let member;
            (ends.addr[0], ends.port[0], mapping, member) = found;
            by = Some(Chosen {
                addr: ends.addr[0],
                family: p.family,
                member,
            });
        }
        Way::Binat => {
            let (end, to) = if p.out {
                let m = ask.pool.0.members.first();
                (0, m.map(|m| &m.address))
            } else {
                (1, Some(&r.set.src.address))
            };
            let net = to.and_then(|to| fixed(to, a.view, p.family));
            let (net, mask) = net.ok_or(Reason::MapFailed)?;
            ends.addr[end] = only(mix(&net, &ends.addr[end], &mask), p.family);
        }
        Way::Rdr => {
            let c = ask.redirect(r, &mut ends);
            by = Some(c.ok_or(Reason::MapFailed)?);
        }
    }
    Ok((ends != ask.from).then_some(Translated { ends, mapping, by }))
}

/// `pf_get_transaddr_af`: what `af-to` rule `r` makes of `p` in the other IP
/// version; none if there is nothing like `p` there, or it can have no state,
/// without which nothing goes across.
///
/// FreeBSD looks for a free port among keys that no state across has, and
/// gives an IPv4 echo's state a type that its answers do not find.
///
/// # Errors
///
/// `Translate` if there is no address, or no port that is free.
pub(crate) fn across(
    a: &Around<'_>,
    states: Option<&States>,
    r: &Arc<Rule>,
    p: &Described,
) -> Result<Option<(Far, Chosen)>, Reason> {
    if p.key().is_none() {
        return Ok(None);
    }
    let mut from = p.ends();
    if let Head::Icmp { query: Some(q), .. } = p.head {
        from.port[usize::from(q.asks)] = match (p.family, q.kind) {
            (INET, 8) => 128,
            (INET6, 128) => 8,
            // Neighbor discovery, for one, goes on as it is.
            (INET6, _) => return Ok(None),
            _ => return Err(Reason::Translate),
        };
    }
    let (family, proto) = (r.set.new_family, proto_of(p.proto));
    let nat = &r.pools[Use::Nat as usize];
    let own = r.set.pool(Use::Nat);
    let by = a.pick(r, Use::Nat, (&from.addr[0], p.family), family, None);
    let by = by.ok_or(Reason::Translate)?;
    let (src, member) = (by.addr, by.member);
    let mut ends = Ends {
        addr: [src, [0; 16]],
        port: from.port,
    };
    let there = &from.addr[1];
    let rdr = &r.pools[Use::Rdr as usize];
    let dst = if rdr.is_empty() {
        if family == INET {
            // The prefix is the rule's destination.
            let bits = match bits(&r.set.dst.address) {
                n @ 32.. => n,
                _ => 96,
            };
            extract(there, there, bits)
        } else {
            // It is the source's.
            let own = nat.members.get(member).map_or(96, |m| bits(&m.address));
            embed(there, &src, own.min(96))
        }
    } else {
        let set = r.set.pool(Use::Rdr);
        let c = rdr.pick(set, a, &src, family, None);
        let c = c.ok_or(Reason::Translate)?;
        if set.ports[0] != 0 && matches!(proto, proto::TCP | proto::UDP) {
            ends.port[1] = set.ports[0];
        }
        let bits = rdr.members.get(c.member).map_or(128, |m| bits(&m.address));
        if family == INET {
            Some(onto(there, &c.addr, bits))
        } else {
            embed(there, &c.addr, bits)
        }
    };
    ends.addr[1] = dst.ok_or(Reason::Translate)?;
    // It keeps its port unless that is another host's between the same two.
    // (FreeBSD finds a free one and forgets to use it, so there the second
    // host's connection is dropped.)
    let taken = |e: &Ends| {
        // Its answers come in, whichever way it went, and are looked for on
        // either side.
        let key = e.key(true, (family, proto));
        states.is_some_and(|s| s.exists(&key, false) || s.exists(&key, true))
    };
    let ports = match proto {
        proto::TCP | proto::UDP => own.ports,
        proto::ICMP | proto::ICMP6 if matches!(from.port[1], 8 | 128) => [1, u16::MAX],
        _ => [0; 2],
    };
    if ports != [0; 2] && taken(&ends) {
        let mut free = around(ports, a).map(|port| {
            let port = [port, ends.port[1]];
            Ends { port, ..ends }
        });
        ends = free.find(|e| !taken(e)).ok_or(Reason::Translate)?;
    }
    let far = Far {
        family,
        proto,
        ends,
    };
    Ok(Some((far, by)))
}

/// The ports of `low` to `high`, from one at random up, and then down.
fn around([low, high]: [u16; 2], a: &Around<'_>) -> impl Iterator<Item = u16> {
    let (low, high) = (low.min(high), low.max(high));
    let span = u32::from(high - low) + 1;
    let cut = low + u16::try_from((a.random)() % span).unwrap_or(0);
    (cut..=high).chain((low..cut).rev())
}

/// How long the prefix that `a` stands for is; of one that has no mask of its
/// own, all there is.
fn bits(a: &Address) -> usize {
    if a.kind == kind::MASK {
        bits_of(&a.mask).into()
    } else {
        128
    }
}

impl Ask<'_> {
    /// Whether a state already has the key this packet would have between
    /// `ends` once it is through.
    fn is_taken(&self, ends: &Ends) -> bool {
        let key = ends.key(self.p.out, (self.p.family, self.p.proto));
        self.states.is_some_and(|s| s.exists(&key, !self.p.out))
    }

    /// `pf_get_sport`: an address for the source, and a port, one of `low`
    /// to `high` unless both are 0, that together are free.
    fn source(&self, [low, high]: [u16; 2]) -> Option<Source> {
        let (_, set) = self.pool;
        let p = self.p;
        let mappings = self
            .states
            .filter(|_| p.proto == proto::UDP && set.options & ENDPOINT != 0)
            .map(|s| &s.mappings);
        let inside = end(p.family, &self.from.addr[0], self.from.port[0]);
        if let Some(m) = mappings
            && let Some((a, port, hold)) = m.find(inside)
        {
            return Some((a, port, Some(hold), 0));
        }
        let mut first = [0; 16];
        let mut pick = || {
            let from = (&self.from.addr[0], p.family);
            let pick = (self.rule, self.which);
            let c = self
                .around
                .pick(pick.0, pick.1, from, p.family, Some(&mut first));
            c.map(|c| (c.addr, first, c.member))
        };
        let (mut addr, _, mut member) = pick()?;
        let echo = if p.family == INET { 8 } else { 128 };
        let icmp = matches!(p.proto, proto::ICMP | proto::ICMP6);
        if icmp && self.from.port[1] != echo {
            // Only an echo has something to tell it by.
            return Some((addr, self.from.port[0], None, member));
        }
        let [low, high] = if icmp { [1, u16::MAX] } else { [low, high] };
        let has_port = matches!(p.proto, proto::TCP | proto::UDP | proto::ICMP);
        loop {
            let to = |port| {
                let mut e = self.from;
                (e.addr[0], e.port[0]) = (addr, port);
                e
            };
            let with = |port| -> Option<Source> {
                match mappings {
                    None => Some((addr, port, None, member)),
                    Some(m) => {
                        let hold = m.insert(inside, (addr, port))?;
                        Some((addr, port, Some(hold), member))
                    }
                }
            };
            let free = |port| (!self.is_taken(&to(port))).then_some(port);
            let own = || free(self.from.port[0]).and_then(with);
            let found = if !has_port || (low == 0 && high == 0) {
                own()
            } else if low == high {
                free(low).and_then(with)
            } else {
                around([low, high], self.around).find_map(|port| {
                    if mappings.is_none() {
                        free(port)?;
                    }
                    with(port)
                })
            };
            if found.is_some() {
                return found;
            }
            if !matches!(by::of(set.options), by::RANDOM | by::ROUND_ROBIN) {
                return None;
            }
            // All of that one's are taken: another, until it comes round.
            let first;
            (addr, first, member) = pick()?;
            if addr == first {
                return None;
            }
        }
    }

    /// `pf_get_mape_sport`: a port of the sets that a provider gave this
    /// host (MAP-E, RFC 7597).
    fn mape(&self) -> Option<Source> {
        let (offset, len, id) = self.pool.1.mape;
        // The bits of a port: which set, whose, and which in it.
        let (offset, len) = (u32::from(offset), u32::from(len));
        let rest = 16u32.checked_sub(offset + len)?;
        let id = u32::from(id) & ((1 << len) - 1);
        let sets = (1u32 << offset) - 1;
        let cut = ((self.around.random)() & sets).max(1);
        (cut..=sets).chain((1..cut).rev()).find_map(|set| {
            let low = set << (16 - offset) | id << rest;
            let high = low | ((1 << rest) - 1);
            self.source([u16::try_from(low).ok()?, u16::try_from(high).ok()?])
        })
    }

    /// The destination's other address and port, and, if the connection
    /// would then be another's, another source port.
    fn redirect(&self, r: &Rule, ends: &mut Ends) -> Option<Chosen> {
        let (choice, set) = self.pool;
        let p = self.p;
        let from = (&self.from.addr[0], p.family);
        let c = self
            .around
            .pick(self.rule, self.which, from, p.family, None)?;
        ends.addr[1] = c.addr;
        if by::of(set.options) == by::BITMASK {
            // By what it was sent to, not who sent it.
            let m = &choice.members[c.member].address;
            ends.addr[1] = only(mix(&c.addr, &self.from.addr[1], &m.mask), p.family);
        }
        if p.proto == proto::SCTP {
            return Some(c);
        }
        let [low, high] = set.ports;
        if high != 0 {
            // The first of the rule's ports is the first of the pool's.
            let span = u32::from(high.wrapping_sub(low).wrapping_add(1).max(1));
            let first = u16::from_be(r.set.dst.ports[0]);
            let past = i64::from(ends.port[1]) - i64::from(first);
            let past = past % i64::from(span);
            let port = (i64::from(low) + past).rem_euclid(1 << 32);
            let port = if port > 65535 { port - 65535 } else { port };
            ends.port[1] = u16::try_from(port & 0xffff).unwrap_or(0);
        } else if low != 0 {
            ends.port[1] = low;
        }
        if !self.is_taken(ends) {
            return Some(c);
        }
        let ports = around(PORTS, self.around).take(TRIES);
        // Without one, the state's making decides.
        let before = ends.port[0];
        for port in ports {
            ends.port[0] = port;
            if !self.is_taken(ends) {
                return Some(c);
            }
        }
        ends.port[0] = before;
        Some(c)
    }
}
