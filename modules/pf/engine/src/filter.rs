// SPDX-License-Identifier: BSD-2-Clause
//! A packet's way through the filter: described, then known by a state or
//! judged by the rules, then counted.
//!
//! Behavior reference: sys/netpfil/pf/pf.c (`pf_test`, `pf_test_rule`,
//! `pf_test_state`, `pf_test_state_icmp`, `pf_icmp_state_lookup`,
//! `pf_counters_inc`).

use alloc::sync::Arc;

use mbuf::{Packet, csum, flags};
use net::Vnet;
use net::pfil::{Answer as Reply, At, Dir, Point, Verdict};
use net::view::{self, IfView};

use crate::eval::Scene;
use crate::ifaces;
use crate::packet::{self, Described, Ends, Head, Inner, Reason, proto};
use crate::rewrite::{rewrite, rewrite_quoted};
use crate::rule::{self, INET6, Rule, action, flag};
use crate::states::{Acts, Answer, New, Refused, State, States};
use crate::track::{ACK, FIN, RST, SYN, at_or_after};
use crate::{Limited, Pf};

/// What is decided about a packet.
#[derive(Clone, Debug)]
struct Decided {
    pass: bool,
    acts: Acts,
    /// The rule that translates it.
    by: Option<Arc<Rule>>,
}

/// What is to be made of a packet that is translated.
#[derive(Clone, Copy, Debug)]
enum Change {
    /// It is between others.
    Ends(Ends),
    /// The packet that it, an ICMP error, is about is.
    Quoted(Inner, Ends),
}

/// The state a packet is of, and what it becomes by it.
type Known = (Arc<State>, Option<Change>);

/// How many answers wait at most.
const ANSWERS: usize = 1024;

const NOTHING: Acts = Acts {
    options: false,
    table: rule::OWN_TABLE,
    longest: 0,
    tag: 0,
    priority: None,
};

/// `IPTOS_LOWDELAY`.
const LOW_DELAY: u8 = 0x10;

/// Counts `p` for the interface it is on (`pf_counters_inc`'s first part).
fn count(on: &IfView, p: &Described, pass: bool) {
    let i = ifaces::counter(p.family == INET6, p.out, pass);
    on.stats.filtered.add(i, 1);
    on.stats.filtered.add(i + ifaces::BYTES, p.total.into());
}

/// Whether `m`, which was `p`, is to this host's own `lo0` now.
fn is_to_loopback(m: &Packet, p: &Described) -> bool {
    let mut a = [0; 16];
    if p.family == INET6 {
        m.data.copy_out(24, &mut a);
        return a == core::net::Ipv6Addr::LOCALHOST.octets();
    }
    m.data.copy_out(16, &mut a[..1]);
    a[0] == 127
}

/// What to tell the sender of `m`, forwarded by `on`, if that cannot take a
/// packet so long and it may not be sent in pieces: an ICMP type and code,
/// and the most it takes.
fn too_big(m: &Packet, p: &Described, on: &IfView) -> Option<(u8, u8, u32)> {
    let v6 = p.family == INET6;
    // One that the interface is to cut goes whole.
    if !v6 && m.hdr.csum_flags & csum::IP_TSO != 0 {
        return None;
    }
    let mut frag = [0; 1];
    m.data.copy_out(6, &mut frag);
    let most = if v6 { on.linkmtu6 } else { on.mtu };
    if m.len() <= usize::try_from(most).unwrap_or(usize::MAX) || !v6 && frag[0] & 0x40 == 0 {
        return None;
    }
    // `ICMP6_PACKET_TOO_BIG`; `ICMP_UNREACH_NEEDFRAG`.
    Some(if v6 { (2, 0, most) } else { (3, 4, most) })
}

impl Pf {
    /// `pf_test`.
    pub(crate) fn test(&self, vnet: &Arc<Vnet>, at: At, mut m: Packet) -> Verdict {
        let section = view::enter();
        let v = vnet.net.view(&section);
        // `pf_check6_in`: a looped IPv6 packet arrives on the interface whose
        // address it is for, so that its scope is known, but the rules see it
        // on `lo0`, as IPv4's.
        let looped = at.point == Point::Ip6 && at.dir == Dir::In && m.hdr.flags & flags::LOOP != 0;
        let index = if looped { v.loif() } else { at.ifindex };
        let Some(on) = v.by_index(index) else {
            return Verdict::Dropped;
        };
        if self.skips(on) {
            return Verdict::Pass(m);
        }
        let out = at.dir != Dir::In;
        let described = match at.point {
            Point::Ip | Point::IpLocal => packet::describe4(&m, out),
            Point::Ip6 | Point::Ip6Local => packet::describe6(&m, out),
        };
        let p = match described {
            Ok(p) => p,
            Err(why) => return self.dropped(why),
        };
        if matches!(p.head, Head::Tcp { .. }) && packet::clean_tcp(&mut m, p.off).is_err() {
            return self.dropped(Reason::Memory);
        }
        if at.dir == Dir::Forward
            && let Some((ty, code, mtu)) = too_big(&m, &p, on)
        {
            // Told here, as after a translation the stack would tell about
            // another packet than the one that was sent.
            self.answer(Reply::Error {
                m,
                ty,
                code,
                mtu,
                v6: p.family == INET6,
                filtered: true,
            });
            return Verdict::Dropped;
        }
        let now = net::uptime();
        let known = match self.states.get() {
            Some(states) => self.known(states, &m, &p, on, now),
            None => Ok(None),
        };
        let decided = known.and_then(|known| {
            let d = match &known {
                Some((s, _)) => Decided {
                    pass: true,
                    acts: s.acts,
                    by: s.nat.clone(),
                },
                None => {
                    let scene = Scene {
                        vnet,
                        view: v,
                        on,
                        received: v.by_index(m.hdr.rcvif),
                        host: &self.host,
                        states: self.states.get(),
                        fib: m.hdr.fib,
                        tag: m.hdr.tag,
                        priority: m.hdr.pcp_in,
                    };
                    let (d, change) = self.judge(&section, (&m, &p), &scene, now)?;
                    return Ok((None, change.map(Change::Ends), d));
                }
            };
            let (s, change) = known.unzip();
            Ok((s, change.flatten(), d))
        });
        let (known, change, mut d) = match decided {
            Ok(x) => x,
            Err(why) => {
                count(on, &p, false);
                return self.dropped(why);
            }
        };
        if d.pass && p.options && !d.acts.options {
            self.reasons.add(Reason::IpOption as usize);
            d.pass = false;
        }
        if d.acts.longest != 0 && p.total > d.acts.longest {
            self.reasons.add(Reason::Normalize as usize);
            d.pass = false;
        }
        count(on, &p, d.pass);
        if !d.pass {
            return Verdict::Dropped;
        }
        if let Some(s) = known {
            let world = self.world.get(&section);
            s.count(&mut s.live.lock(), world, out, p.total);
        }
        let written = match &change {
            Some(Change::Ends(to)) => rewrite(&mut m, &p, to),
            Some(Change::Quoted(inner, to)) => rewrite_quoted(&mut m, &p, inner, to),
            None => Ok(()),
        };
        if written.is_err() {
            return self.dropped(Reason::Memory);
        }
        // To a service here that only this host may reach: it is let in, as
        // the filter was asked.
        if !out
            && matches!(p.proto, proto::TCP | proto::UDP)
            && d.by
                .is_some_and(|r| matches!(r.set.action, action::RDR | action::BINAT))
            && is_to_loopback(&m, &p)
        {
            m.hdr.flags |= flags::SKIP_FIREWALL;
        }
        if let Ok(t) = u16::try_from(d.acts.table) {
            m.hdr.fib = t;
        }
        if d.acts.tag != 0 {
            m.hdr.tag = d.acts.tag;
        }
        if let Some(prio) = d.acts.priority {
            let hurry = p.tos & LOW_DELAY != 0
                || matches!(p.head, Head::Tcp { segment: s, .. }
                    if s.flags & ACK != 0 && s.len == 0);
            m.hdr.pcp_out = prio[usize::from(hurry)] + 1;
        }
        Verdict::Pass(m)
    }

    fn dropped(&self, why: Reason) -> Verdict {
        self.reasons.add(why as usize);
        Verdict::Dropped
    }

    /// The state `p` belongs to, moved on by it; none if the rules are to be
    /// asked.
    ///
    /// # Errors
    ///
    /// It has one, and does not fit it.
    fn known(
        &self,
        states: &States,
        m: &Packet,
        p: &Described,
        on: &IfView,
        now: u64,
    ) -> Result<Option<Known>, Reason> {
        let name = on.names.name.as_bytes();
        let Some(key) = p.key() else {
            return match p.head {
                Head::Icmp { .. } => self.about(states, m, p, name),
                _ => Ok(None),
            };
        };
        let mut found = states.find(&key, p.out, name);
        let change = found.as_ref().and_then(|s| {
            let to = s.beyond(p.out)?.ends(p.out);
            Some(Change::Ends(to))
        });
        // The answer to a question put to all nodes.
        if found.is_none()
            && let Some(key) = p.key_to_all()
        {
            found = states.find(&key, p.out, name);
        }
        let Some(s) = found else {
            return Ok(None);
        };
        let forward = s.out == p.out;
        // One too many of a rule's goes by the rules, where that one is no
        // longer asked.
        if forward && !s.rule.may(self.host.clock) {
            return Ok(None);
        }
        if let Head::Icmp { query: Some(q), .. } = p.head {
            // By a rule about one type, only questions go forth and only
            // answers back.
            if s.rule.set.icmp_type != 0 && !s.sloppy && forward != q.asks {
                return Ok(None);
            }
            if s.is_gone() {
                return Ok(None);
            }
            let mut live = s.live.lock();
            live.seen = now;
            live.timeout = crate::Timeout::IcmpErrorReply;
            drop(live);
            return Ok(Some((s, change)));
        }
        let segment = match &p.head {
            Head::Tcp { segment, .. } => Some(segment),
            _ => None,
        };
        if s.is_gone() {
            return Ok(None);
        }
        let answer = s.live.lock().packet(&s, forward, segment, now);
        match answer {
            Answer::Pass => Ok(Some((s, change))),
            Answer::Bad => Err(Reason::BadState),
            Answer::Clash => {
                if let Head::Tcp { segment, .. } = p.head
                    && segment.flags & RST == 0
                {
                    self.tcp_answer(p, on, &s.rule, s.acts.table, (segment.ack, 0, RST));
                }
                Err(Reason::BadState)
            }
            // Dropped without a reason of its own.
            Answer::Again([seq, ack]) => {
                self.tcp_answer(p, on, &s.rule, s.rule.set.rtable, (seq, ack, ACK));
                Err(Reason::None)
            }
            Answer::Over => {
                states.remove(&s);
                Ok(None)
            }
        }
    }

    /// The state of the packet that `p`, an ICMP error, is about. One that
    /// cannot be read, or is about none, goes by the rules.
    ///
    /// # Errors
    ///
    /// The error is about a place in the connection there cannot have been a
    /// packet at: it is forged.
    fn about(
        &self,
        states: &States,
        m: &Packet,
        p: &Described,
        on: &[u8],
    ) -> Result<Option<Known>, Reason> {
        let inner = match packet::inner(m, p) {
            Ok(i) => i,
            Err(why) => {
                self.reasons.add(why as usize);
                return Ok(None);
            }
        };
        let found = states
            .find(&inner.key, p.out, on)
            .or_else(|| states.find(&inner.key_to_all?, p.out, on));
        let Some(s) = found else {
            return Ok(None);
        };
        // Whether the packet it is about went the way of the first.
        let forward = s.out != p.out;
        if let Some(asks) = inner.asks
            && s.rule.set.icmp_type != 0
            && !s.sloppy
            && forward != asks
        {
            return Ok(None);
        }
        if s.is_gone() {
            return Ok(None);
        }
        let live = *s.live.lock();
        if let Some(seq) = inner.seq
            && !s.sloppy
        {
            let (from, to) = if forward {
                (live.from, live.to)
            } else {
                (live.to, live.from)
            };
            if !at_or_after(from.limit, seq) || !at_or_after(seq, from.oldest(&to)) {
                return Err(Reason::BadState);
            }
        }
        // That one went the other way.
        let to = s.beyond(p.out).map(|k| k.ends(!p.out));
        Ok(Some((s, to.map(|to| Change::Quoted(inner, to)))))
    }

    /// `pf_test_rule`: what the rules say, with a state made if they say so,
    /// and what the packet becomes.
    ///
    /// # Errors
    ///
    /// The rules cannot be followed, or there can be no state.
    fn judge(
        &self,
        section: &view::Section,
        (m, p): (&Packet, &Described),
        at: &Scene<'_>,
        now: u64,
    ) -> Result<(Decided, Option<Ends>), Reason> {
        let (vnet, on) = (at.vnet, at.on);
        let world = self.world.get(section);
        let mut acts = NOTHING;
        if world.is_empty() {
            self.reasons.add(Reason::Match as usize);
            let d = Decided {
                pass: true,
                acts,
                by: None,
            };
            return Ok((d, None));
        }
        let mut found = world.ask(p, at)?;
        acts.table = found.fib.map_or(rule::OWN_TABLE, u32::from);
        acts.tag = found.tag.unwrap_or(0);
        for r in found.matched.iter().copied().chain(found.rule) {
            let s = &r.set;
            acts.options |= s.allow_options != 0;
            if s.rtable != rule::OWN_TABLE {
                acts.table = s.rtable;
            }
            if s.max_packet_size != 0 {
                acts.longest = u32::from(s.max_packet_size);
            }
            if s.scrub_flags & rule::SET_PRIORITY != 0 {
                acts.priority = Some([s.set_priority, s.set_priority_reply]);
            }
        }
        self.reasons.add(Reason::Match as usize);
        let pass = found.rule.is_none_or(|r| r.set.action != action::DROP);
        let fragment = p.head == Head::Fragment;
        if !pass && fragment {
            self.reasons.add(Reason::Fragment as usize);
        }
        if !pass
            && !fragment
            && let Some(r) = found.rule
            && r.set.flags & (flag::RETURN | flag::RETURN_RST | flag::RETURN_ICMP) != 0
        {
            self.refuse(vnet, (m, p), on, r, r.set.rtable);
        }
        let to = found.to.as_ref().unwrap_or(p);
        let change = found.to.as_ref().map(Described::ends);
        let decided = Decided {
            pass,
            acts,
            by: found.nat.cloned(),
        };
        let r = found.rule.unwrap_or(world.fallback());
        // An ICMP error has no key: it is about another packet's state. What
        // is translated has a state whatever the rule says, as its answers
        // could not be told otherwise.
        if pass
            && (r.set.keep_state != 0 || found.nat.is_some())
            && let (Some(before), Some(after)) = (p.key(), to.key())
        {
            let (wire, stack) = if p.out {
                (after, before)
            } else {
                (before, after)
            };
            let new = New {
                wire,
                stack,
                out: p.out,
                interface: on.names.name.as_bytes(),
                rule: r,
                anchor: found.anchor,
                matched: &found.matched,
                nat: found.nat,
                mapping: found.mapping.take(),
                acts,
                segment: match p.head {
                    Head::Tcp { segment, .. } => Some(segment),
                    _ => None,
                },
            };
            let s = self.begin(new, now).inspect_err(|_| {
                // `set fail-policy return`.
                if r.set.flags & flag::RETURN != 0 {
                    self.refuse(vnet, (m, p), on, r, acts.table);
                }
            })?;
            if self.fits(p, acts) {
                s.count(&mut s.live.lock(), world, p.out, p.total);
            }
            return Ok((decided, change));
        }
        // `pf_counters_inc`: a rule that passes does not count what was
        // dropped after all.
        if !pass || self.fits(p, acts) {
            // What a rule before them all translated they saw so. That rule
            // counts only what has a state.
            let before = found.nat.is_some_and(|n| n.is_translation());
            let mut now = if before { to } else { p };
            let rules = found.matched.iter().copied();
            for r in rules.chain(found.anchor).chain(found.rule) {
                let ends = [&now.src, &now.dst];
                world.count(r, ends, now.family, (p.out, pass), p.total);
                if found.nat.is_some_and(|n| Arc::ptr_eq(n, r)) {
                    now = to;
                }
            }
        }
        Ok((decided, change))
    }

    /// Whether a packet that passes the rules is not dropped after all.
    #[allow(clippy::unused_self, reason = "read as a question to the filter")]
    fn fits(&self, p: &Described, acts: Acts) -> bool {
        (acts.options || !p.options) && (acts.longest == 0 || p.total <= acts.longest)
    }

    /// Queues `a`, for the filter's thread to send. When more come than it
    /// can, the rest go unanswered, the errors sooner: each holds the packet
    /// it is about.
    fn answer(&self, a: Reply) {
        let most = match a {
            Reply::Tcp(_) => ANSWERS,
            Reply::Error { .. } => ANSWERS / 4,
        };
        let mut q = self.answers.lock();
        if q.len() < most && q.try_reserve(1).is_ok() {
            q.push(a);
            drop(q);
            (self.host.kick)();
        }
    }

    /// `pf_send_tcp`: a segment back to `p`'s sender, by routing table
    /// `table`, with the numbers and flags `says`. One that answers for the
    /// filter itself, a reset, is not filtered.
    fn tcp_answer(&self, p: &Described, on: &IfView, r: &Rule, table: u32, says: (u32, u32, u8)) {
        let Head::Tcp {
            ports: [from, to], ..
        } = p.head
        else {
            return;
        };
        let (seq, ack, flags) = says;
        self.answer(Reply::Tcp(net::pfil::Segment {
            v6: p.family == INET6,
            src: p.dst,
            dst: p.src,
            ports: [to, from],
            seq,
            ack,
            flags,
            ttl: r.set.return_ttl,
            fib: u16::try_from(table).unwrap_or(0),
            zone: on.index,
            unfiltered: flags & RST != 0,
        }));
    }

    /// `pf_return`: tells the sender of `p` that rule `r` does not let it by,
    /// by routing table `table`.
    fn refuse(
        &self,
        vnet: &Arc<Vnet>,
        (m, p): (&Packet, &Described),
        on: &IfView,
        r: &Rule,
        table: u32,
    ) {
        let set = &r.set;
        let v6 = p.family == INET6;
        if let Head::Tcp { segment: s, .. } = p.head
            && set.flags & (flag::RETURN | flag::RETURN_RST) != 0
            && s.flags & RST == 0
        {
            let len = usize::try_from(p.total).unwrap_or(0).saturating_sub(p.off);
            if !net::pfil::is_whole(m, v6, p.off, len) {
                self.reasons.add(Reason::ProtoChecksum as usize);
                return;
            }
            let more = u32::from(s.flags & SYN != 0) + u32::from(s.flags & FIN != 0);
            let ack = s.seq.wrapping_add(s.len).wrapping_add(more);
            self.tcp_answer(p, on, r, table, (s.ack, ack, RST | ACK));
            return;
        }
        // An abort, which SCTP would want, is not made (docs/PF.md §9).
        if p.proto == proto::SCTP && set.flags & flag::RETURN != 0 {
            return;
        }
        let (own, what) = if v6 {
            (proto::ICMP6, set.return_icmp6)
        } else {
            (proto::ICMP, set.return_icmp)
        };
        if p.proto == own || what == 0 || !net::pfil::may_tell(vnet, v6) {
            return;
        }
        let Ok(mut m) = m.copy() else {
            return;
        };
        if let Ok(t) = u16::try_from(table) {
            m.hdr.fib = t;
        }
        let [ty, code] = what.to_be_bytes();
        self.answer(Reply::Error {
            m,
            ty,
            code,
            v6,
            mtu: 0,
            filtered: false,
        });
    }

    /// A state for a connection a rule lets begin.
    ///
    /// # Errors
    ///
    /// Why there can be none; the packet is dropped, as without its state the
    /// answers to it would be.
    fn begin(&self, new: New<'_>, now: u64) -> Result<Arc<State>, Reason> {
        // Its associations are not followed (docs/PF.md §9): a state made of
        // the ports alone would let through what FreeBSD's does not.
        if new.wire.proto == proto::SCTP {
            return Err(Reason::StateInsert);
        }
        let states = self.states.get().ok_or(Reason::Memory)?;
        states.insert(new, now).map_err(|why| match why {
            Refused::RuleLimit => {
                self.limit_counters.add(Limited::States as usize);
                Reason::StateLimit
            }
            Refused::Full => Reason::Memory,
            Refused::Exists => Reason::StateInsert,
        })
    }
}
