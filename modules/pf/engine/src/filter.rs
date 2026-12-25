// SPDX-License-Identifier: BSD-2-Clause
//! A packet's way through the filter: described, then known by a state or
//! judged by the rules, then counted.
//!
//! Behavior reference: sys/netpfil/pf/pf.c (`pf_test`, `pf_test_rule`,
//! `pf_test_state`, `pf_test_state_icmp`, `pf_icmp_state_lookup`,
//! `pf_counters_inc`, `pf_route`, `pf_route6`).

use alloc::boxed::Box;
use alloc::sync::Arc;

use mbuf::{NoBufs, Packet, PktHdr, csum, flags};
use net::Vnet;
use net::pfil::{Answer as Reply, At, Dir, Onward, Point, Verdict};
use net::view::{self, IfView, Section, View};
use sync::SpinLock;

use crate::across::{self, Far};
use crate::cookies::Asked;
use crate::edit::{self, Edit, Options};
use crate::eval::{self, Scene, World};
use crate::fragments::{pieces_across, told_of};
use crate::ifaces;
use crate::log::{NOBODY, Note, asks, user_of};
use crate::packet::{self, Bad, Described, Ends, Head, Inner, Reason, proto};
use crate::places;
use crate::pools::{self, Chosen};
use crate::rewrite::{Shift, rewrite, rewrite_quoted};
use crate::route::{Across, Going, Left, Route, how};
use crate::rule::{INET, INET6, Rule, Use, action, flag, keep};
use crate::scrub;
use crate::sources::{For, Full, Overload, Wants};
use crate::stamps::{Seen, Stamps};
use crate::states::{
    Acts, Answer, Around, Begin, Holds, Key, Live, New, Refused, Say, State, States,
};
use crate::track::{ACK, FIN, RST, SCALED, SYN, Segment, at_or_after, level};
use crate::{Limited, Pf, Timeout};

/// The rule that decided about a packet, the one that called its anchor, and
/// what that is called.
#[derive(Clone, Copy, Debug)]
struct By<'a> {
    rule: &'a Arc<Rule>,
    anchor: Option<&'a Arc<Rule>>,
    name: &'a [u8],
}

impl<'a> By<'a> {
    fn of(s: &'a State) -> Self {
        Self {
            rule: &s.rule,
            anchor: s.anchor.as_ref(),
            name: &[],
        }
    }
}

/// A packet is dropped: why, and by which state, if one does not take it.
struct No(Reason, Option<Arc<State>>);

impl From<Reason> for No {
    fn from(why: Reason) -> Self {
        Self(why, None)
    }
}

/// What comes of a packet that the filter has decided about.
enum Next<'a> {
    Done(Verdict),
    /// It, or a copy of it, is sent on from here, which can bring it to the
    /// filter again.
    On(Box<Going<'a>>, Packet),
}

/// What [`Pf::in_short`] made of a packet.
enum Short {
    Pass,
    /// It is of this one, which asks for more, or of none that is there yet.
    Found(Option<Arc<State>>),
    No,
}

/// What is decided about a packet.
#[derive(Clone, Debug)]
struct Decided<'a> {
    /// By the rules, not by a state, and the state that made.
    judged: Option<By<'a>>,
    begun: Option<Arc<State>>,
    pass: bool,
    /// It goes the way that its connection's first packet, or the rule, does.
    same_way: bool,
    acts: Acts,
    /// The rule that translates it.
    by: Option<Arc<Rule>>,
    /// What its connection's state changes besides its ends.
    edit: Option<Edit>,
}

/// What is to be made of a packet that is translated. What few are is boxed:
/// this is on the stack more than once.
#[derive(Clone, Debug)]
pub(crate) enum Change {
    /// It is between others.
    Ends(Ends),
    /// The packet that it, an ICMP error, is about is.
    Quoted(Box<Inner>, Ends),
    /// It, or the packet it is about, is of the other IP version.
    Far(Option<Box<Inner>>, Far),
}

/// The state a packet is of, what it becomes by it, and whether the state has
/// counted it.
type Known = (Arc<State>, Option<Change>, Option<Edit>, bool);

/// What is known of a packet before the filter sees it.
pub(crate) struct Given {
    /// What was to be done with it on its way in (`default_actions`).
    pub(crate) acts: Acts,
    /// It did not come, but is the SYN that a cookie stands for.
    pub(crate) remade: bool,
}

impl Default for Given {
    fn default() -> Self {
        Self {
            acts: Acts::NOTHING,
            remade: false,
        }
    }
}

/// How many answers wait at most.
const ANSWERS: usize = 1024;

/// `PF_DEBUG_MISC`: `set debug loud` and above.
const MISC: u32 = 2;
/// `PF_DEBUG_URGENT`, the default.
const WARNING: u32 = 1;
/// `V_tcp_mssdflt`: the largest segment of an end that says none.
const SEGMENT: u16 = 536;
/// `IPTOS_LOWDELAY`.
const LOW_DELAY: u8 = 0x10;

/// Counts a packet of `len` bytes for interface `on` (`pf_counters_inc`'s
/// first part).
pub(crate) fn count(on: &IfView, (family, out, pass): (u8, bool, bool), len: u32) {
    let i = ifaces::counter(family == INET6, out, pass);
    on.stats
        .filtered
        .add_all([(i, 1), (i + ifaces::BYTES, len.into())]);
}

/// How long `p` counts as: an ICMP error that goes to the other IP version is
/// as long as its new contents by then.
fn counted(p: &Described, change: Option<&Change>) -> u32 {
    let Some(Change::Far(Some(i), _)) = change else {
        return p.total;
    };
    let grown = |len: usize| u32::try_from(len).unwrap_or(0);
    let (with, without) = (across::len(p, Some(i)), across::len(p, None));
    (p.total + grown(with)).saturating_sub(grown(without))
}

/// Makes `m`, which is `p`, what `c` says, unless that is of the other IP
/// version.
///
/// # Errors
///
/// No memory to change a packet that is shared.
pub(crate) fn change(m: &mut Packet, p: &Described, c: &Change) -> Result<(), NoBufs> {
    match c {
        Change::Ends(to) => rewrite(m, p, to),
        Change::Quoted(inner, to) => rewrite_quoted(m, p, inner, to),
        Change::Far(..) => Ok(()),
    }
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
pub(crate) fn too_big(m: &Packet, p: &Described, on: &IfView) -> Option<(u8, u8, u32)> {
    let v6 = p.family == INET6;
    // One that the interface is to cut goes whole.
    if !v6 && m.hdr.csum_flags & csum::IP_TSO != 0 {
        return None;
    }
    let mut frag = [0; 1];
    m.data.copy_out(6, &mut frag);
    let most = if v6 { on.linkmtu6 } else { on.mtu };
    // One that is to be cut again as it was: the longest of those.
    let len = m.hdr.pieces.filter(|_| v6).map_or(m.len(), |c| {
        usize::from(c.unfragmentable) + 8 + usize::from(c.most.get() & !7)
    });
    if len <= usize::try_from(most).unwrap_or(usize::MAX) || !v6 && frag[0] & 0x40 == 0 {
        return None;
    }
    // `ICMP6_PACKET_TOO_BIG`; `ICMP_UNREACH_NEEDFRAG`.
    Some(if v6 { (2, 0, most) } else { (3, 4, most) })
}

impl Pf {
    /// `pf_test`.
    pub(crate) fn test(&self, vnet: &Arc<Vnet>, at: At, m: Packet) -> Verdict {
        self.test_as(vnet, at, m, Given::default())
    }

    /// [`Self::test`], of a packet of which more is known.
    pub(crate) fn test_as(&self, vnet: &Arc<Vnet>, at: At, m: Packet, given: Given) -> Verdict {
        self.test_in((vnet, &view::enter()), at, m, given)
    }

    /// [`Self::test_as`], in a section of the network epoch.
    pub(crate) fn test_in(
        &self,
        (vnet, section): (&Arc<Vnet>, &Section),
        at: At,
        m: Packet,
        given: Given,
    ) -> Verdict {
        let v = vnet.net.view(section);
        let found = match self.in_short(v, section, at, &m) {
            Short::Pass => return Verdict::Pass(m),
            Short::Found(s) => Some(s),
            Short::No => None,
        };
        self.test_with((vnet, v, section), at, m, (given, found))
    }

    /// [`Self::test_in`], with the state that was found, if one was looked
    /// for.
    pub(crate) fn test_with(
        &self,
        (vnet, v, section): (&Arc<Vnet>, &View, &Section),
        at: At,
        m: Packet,
        (given, found): (Given, Option<Option<Arc<State>>>),
    ) -> Verdict {
        // What deciding takes of the stack is given back before the packet is
        // sent on, and comes here again.
        match self.decide((vnet, v, section), at, m, (given, found)) {
            Next::Done(v) => v,
            Next::On(going, m) if going.far.is_some() => self.cross(vnet, v, m, &going),
            Next::On(going, m) => self.go(vnet, v, &going, m),
        }
    }

    /// [`Self::decide`] about what most packets are, a datagram of a connection
    /// whose rules ask nothing of it: it is counted. Any other is left to
    /// that, with the state found.
    fn in_short(&self, v: &View, section: &Section, at: At, m: &Packet) -> Short {
        let out = match (at.point, at.dir) {
            (Point::Ip, Dir::In) => false,
            (Point::Ip, Dir::Out) => true,
            _ => return Short::No,
        };
        let world = self.world.get(section);
        // Relaxed: in force for packets that start after it.
        let no_df = self.reassemble.load(core::sync::atomic::Ordering::Relaxed)
            & scrub::REASSEMBLE_NO_DF
            != 0;
        let (Some((ends, len)), Some(states), Some(on)) = (
            packet::datagram4(m, no_df),
            self.states.get(),
            v.by_index(at.ifindex),
        ) else {
            return Short::No;
        };
        if world.has_scrubs() || self.skips(on) {
            return Short::No;
        }
        let key = ends.key(out, (INET, proto::UDP));
        let Some(s) = states.find(&key, out, on.names.name.as_bytes()) else {
            return Short::Found(None);
        };
        if !s.plain || s.is_gone() {
            return Short::Found(Some(s));
        }
        let (now, forward) = (net::uptime(), s.is_forward(out, INET));
        {
            let mut live = s.live.lock();
            // Nothing is wrong with one that is not TCP's.
            live.packet(&s, forward, None, now);
            live.count(forward, len);
        }
        count(on, (INET, out, true), len);
        s.count(world, (out, INET), (len, now));
        Short::Pass
    }

    #[inline(never)]
    fn decide<'v>(
        &self,
        (vnet, v, section): (&Arc<Vnet>, &'v View, &Section),
        at: At,
        mut m: Packet,
        (given, found): (Given, Option<Option<Arc<State>>>),
    ) -> Next<'v> {
        let Given { mut acts, remade } = given;
        // `pf_check6_in`: a looped IPv6 packet arrives on the interface whose
        // address it is for, so that its scope is known, but the rules see it
        // on `lo0`, as IPv4's.
        let looped = at.point == Point::Ip6 && at.dir == Dir::In && m.hdr.flags & flags::LOOP != 0;
        let index = if looped { v.loif() } else { at.ifindex };
        let Some(on) = v.by_index(index) else {
            return Next::Done(Verdict::Dropped);
        };
        if self.skips(on) {
            return Next::Done(Verdict::Pass(m));
        }
        let out = at.dir != Dir::In;
        let scene = |hdr: &PktHdr| Scene {
            vnet,
            view: v,
            packet: None,
            on,
            received: v.by_index(hdr.rcvif),
            host: &self.host,
            states: self.states.get(),
            sources: &self.sources,
            systems: None,
            fib: hdr.fib,
            tag: hdr.tag,
            priority: hdr.pcp_in,
        };
        let family = match at.point {
            Point::Ip | Point::IpLocal => INET,
            Point::Ip6 | Point::Ip6Local => INET6,
            Point::Link => return Next::Done(Verdict::Pass(m)),
        };
        let world = self.world.get(section);
        let p = match self.normalize(&mut m, (family, out), world, &scene, &mut acts) {
            Ok(Some(x)) => x,
            // Held until the rest of the packet comes.
            Ok(None) => return Next::Done(Verdict::Consumed),
            Err(bad) => {
                self.malformed(&m, scene(&m.hdr), (family, out), world, &bad);
                return Next::Done(self.dropped(bad.why));
            }
        };
        if at.dir == Dir::Forward
            && let Some((ty, code, mtu)) = too_big(&m, &p, on)
        {
            // Told here, as after a translation the stack would tell about
            // another packet than the one that was sent.
            told_of(m, mtu, |m| {
                self.answer(Reply::Error {
                    m,
                    ty,
                    code,
                    mtu,
                    v6: p.family == INET6,
                    filtered: true,
                });
            });
            return Next::Done(Verdict::Dropped);
        }
        let now = net::uptime();
        let tcp = match p.head {
            Head::Tcp { segment, .. } if !out && !remade => segment.flags & (SYN | ACK | RST),
            _ => 0,
        };
        if tcp == SYN && self.is_flooded(now) {
            count(on, (p.family, out, false), p.total);
            self.send_cookie(&m, &p, on);
            return Next::Done(Verdict::Dropped);
        }
        let mut known = match self.states.get() {
            Some(states) => self.known((states, found), &m, &p, on, now),
            None => Ok(None),
        };
        if tcp == ACK
            && matches!(known, Ok(None))
            && let Some(size) = self.take_cookie(&p)
        {
            known = self.remake(vnet, at, (&m, &p), on, size);
        }
        let mut counted_it = false;
        let decided = known.and_then(|known| match known {
            Some((s, change, edit, counted)) => {
                counted_it = counted;
                let d = Decided {
                    judged: None,
                    begun: None,
                    pass: true,
                    same_way: s.out == p.out,
                    acts: s.acts.clone(),
                    by: s.nat.clone(),
                    edit,
                };
                Ok((Some(s), change, d))
            }
            None => {
                let at = scene(&m.hdr);
                let by_rule = self.unknown(world, (&m, &p), &at, acts, (now, remade));
                let (d, change) = by_rule?;
                Ok((None, change, d))
            }
        });
        let (known, change, mut d) = match decided {
            Ok(x) => x,
            Err(No(why, s)) => {
                if let Some(s) = s.filter(|s| s.acts.log != 0) {
                    let end = (s.acts.log, Some(why), false);
                    let by = (By::of(&s), Some(&*s));
                    ended_of(&m, (scene(&m.hdr), &p), None, by, end);
                }
                count(on, (p.family, p.out, false), p.total);
                let v = self.dropped(why);
                // Its sender has nothing to learn of that.
                let taken = why == Reason::SynProxy;
                return Next::Done(if taken { Verdict::Consumed } else { v });
            }
        };
        let mut wrong = None;
        if d.pass && p.options && !d.acts.options {
            wrong = Some(Reason::IpOption);
        }
        if d.acts.longest != 0 && p.total > d.acts.longest {
            wrong = Some(Reason::Normalize);
        }
        let refused = (!d.pass).then_some(Reason::Match);
        if let Some(why) = wrong {
            self.reasons.add(why as usize);
            d.pass = false;
        }
        if d.acts.log != 0 || wrong.is_some() {
            let s = known.as_deref().or(d.begun.as_deref());
            if let Some(by) = d.judged.or(s.map(By::of)) {
                let end = (d.acts.log, wrong.or(refused), wrong.is_some());
                ended_of(&m, (scene(&m.hdr), &p), change.as_ref(), (by, s), end);
            }
        }
        // Going out, one for the other IP version is of that.
        let family = match (&change, out) {
            (Some(Change::Far(_, to)), true) => to.family,
            _ => p.family,
        };
        let len = counted(&p, change.as_ref());
        count(on, (family, out, d.pass), len);
        if !d.pass {
            return Next::Done(Verdict::Dropped);
        }
        if let Some(s) = &known {
            if !counted_it {
                let forward = s.is_forward(out, p.family);
                s.live.lock().count(forward, len);
            }
            s.count(world, (out, p.family), (len, now));
        }
        let (far, change) = match change {
            // Of one that comes in by a rule about those, both sides do.
            Some(Change::Far(inner, to)) => {
                let both = known.as_ref().is_none_or(|s| !s.out);
                (Some((inner, to, both)), None)
            }
            near => (None, near),
        };
        let going =
            (far.is_some() || d.acts.route.is_some()).then(|| going(&p, on, &d, (known, far)));
        if let Some(going) = going.as_ref().filter(|g| g.far.is_none()) {
            // While it can still be told about the packet that was sent.
            m = match self.may_go(v, going, m) {
                Left::Whole(m) => m,
                Left::Gone(v) => return Next::Done(v),
            };
        }
        let edited = d.edit.is_none_or(|e| e.make(&mut m, &p).is_ok());
        if !edited || self.scrub(&mut m, &p, &d.acts).is_err() {
            return Next::Done(self.dropped(Reason::Memory));
        }
        let going = match going {
            Some(going) if going.far.is_some() => return Next::On(going, m),
            other => other,
        };
        let changed = change.is_none_or(|c| self::change(&mut m, &p, &c).is_ok());
        if !changed {
            return Next::Done(self.dropped(Reason::Memory));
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
            let tos = d.acts.tos.unwrap_or(p.tos);
            let hurry = tos & LOW_DELAY != 0
                || matches!(p.head, Head::Tcp { segment: s, .. }
                    if s.flags & ACK != 0 && s.len == 0);
            m.hdr.pcp_out = prio[usize::from(hurry)] + 1;
        }
        match going {
            Some(going) => Next::On(going, m),
            None => Next::Done(Verdict::Pass(m)),
        }
    }

    /// Tells of `m`, which is not even shown to the rules.
    #[inline(never)]
    fn malformed(&self, m: &Packet, at: Scene<'_>, way: (u8, bool), world: &World, bad: &Bad) {
        // A piece that is wrong with the others is gone by now.
        if !m.is_empty() {
            let at = Scene {
                packet: Some(m),
                ..at
            };
            let r = world.fallback();
            Note::of(r).end(Some(bad.why)).tell(&at, way, r);
        }
        if let Some(what) = bad.what
            && self.settings.lock().debug >= MISC
        {
            net::log(7, what);
        }
    }

    /// [`Self::judge`], with what is known of the look of the packet.
    #[inline(never)]
    fn unknown<'w>(
        &self,
        world: &'w World,
        (m, p): (&Packet, &Described),
        at: &Scene<'_>,
        acts: Acts,
        when: (u64, bool),
    ) -> Result<(Decided<'w>, Option<Change>), Reason> {
        let systems = world.asks_systems().then(|| {
            let known = self.fingerprints.lock();
            known.of(m, p)
        });
        let systems = systems.flatten();
        let at = Scene {
            systems: systems.as_deref(),
            packet: Some(m),
            ..*at
        };
        self.judge(world, (m, p), &at, acts, when)
    }

    /// `pf_translate_af` and `pf_route`: sends `m`, which is `p`, on as packet
    /// [`Going::far`].
    #[inline(never)]
    fn cross(&self, vnet: &Arc<Vnet>, v: &View, mut m: Packet, going: &Going<'_>) -> Verdict {
        let (p, acts) = (&going.p, &going.acts);
        let Some((inner, to, seen)) = &going.far else {
            return Verdict::Dropped;
        };
        let inner = inner.as_ref();
        let v6 = p.family == INET6;
        if let Ok(t) = u16::try_from(acts.table) {
            m.hdr.fib = t;
        }
        // An error, while it can still be told about the packet as it came.
        let tell = |m: Packet, ty, code, mtu| {
            self.answer(Reply::Error {
                m,
                ty,
                code,
                v6,
                mtu,
                filtered: false,
            });
        };
        let hops = across::hops(&m, p.family);
        if hops == 1 {
            // `ICMP6_TIME_EXCEEDED`, `ICMP_TIMXCEED`.
            tell(m, if v6 { 3 } else { 11 }, 0, 0);
            return Verdict::Dropped;
        }
        if hops == 0 && v6 && !p.out {
            return Verdict::Dropped;
        }
        let target = if inner.is_some() { 0 } else { 1 };
        let dst = &to.ends.addr[target];
        // The way a rule says is for its packets, once they are across, or
        // for the answers.
        let answers = going.state.as_ref().is_some_and(|s| {
            let by = s.nat.as_ref().unwrap_or(&s.rule);
            by.set.new_family != to.family
        });
        let route = acts.route.as_deref();
        // An IPv4 router takes no other packets.
        let route = route.filter(|r| (r.how == how::REPLY) == answers && (v6 || r.family == INET6));
        let way = match route {
            Some(r) => r.by(v).map(|by| (by, Some(r.router()))),
            None => places::way_to(dst, to.family, v, m.hdr.fib),
        };
        let Some((by, router)) = way else {
            return Verdict::Dropped;
        };
        let pieces = m.hdr.pieces.take().filter(|_| !v6);
        let pieces = pieces.and_then(pieces_across);
        let len = pieces.map_or_else(
            || across::len(p, inner.map(|i| &**i)),
            |c| usize::from(c.unfragmentable) + 8 + usize::from(c.most.get() & !7),
        );
        // IPv4 can cut it.
        if !v6 && len > usize::try_from(by.linkmtu6).unwrap_or(usize::MAX) {
            tell(m, 3, 4, by.linkmtu6.saturating_sub(20));
            return Verdict::Consumed;
        }
        let less = u8::from(!p.out);
        let id = (self.host.random)();
        match across::rewrite(&mut m, p, inner.map(|i| &**i), to, (less, id)) {
            Ok(true) => {}
            Ok(false) => return Verdict::Dropped,
            Err(_) => return self.dropped(Reason::Memory),
        }
        m.hdr.pieces = pieces;
        if acts.tag != 0 {
            m.hdr.tag = acts.tag;
        }
        m.hdr.flags &= !(flags::BCAST | flags::MCAST);
        if !p.out {
            if *seen {
                count(by, (to.family, true, true), p.total);
            } else {
                let at = At {
                    point: if v6 { Point::Ip } else { Point::Ip6 },
                    dir: Dir::Forward,
                    ifindex: by.index,
                };
                m = match self.test(vnet, at, m) {
                    Verdict::Pass(m) => m,
                    other => return other,
                };
            }
        }
        let onward = Onward {
            m,
            v6: !v6,
            ifindex: by.index,
            router,
        };
        net::pfil::carry(vnet, onward);
        Verdict::Consumed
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
        (states, found): (&States, Option<Option<Arc<State>>>),
        m: &Packet,
        p: &Described,
        on: &IfView,
        now: u64,
    ) -> Result<Option<Known>, No> {
        let name = on.names.name.as_bytes();
        let Some(key) = p.key() else {
            return match p.head {
                Head::Icmp { .. } => self.about(states, m, p, name),
                _ => Ok(None),
            };
        };
        let mut found = found.unwrap_or_else(|| states.find(&key, p.out, name));
        let change = found.as_ref().and_then(|s| {
            let k = s.beyond(p.out, p.family)?;
            if k.family == p.family {
                return Some(Change::Ends(k.ends(p.out)));
            }
            // Of one that came in, the far side has it as going out.
            let to = Far {
                family: k.family,
                proto: k.proto,
                ends: k.ends(p.out || !s.out),
            };
            Some(Change::Far(None, to))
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
        let forward = s.is_forward(p.out, p.family);
        // One too many of a rule's goes by the rules, where that one is no
        // longer asked.
        if s.out == p.out && !s.rule.may(self.host.clock) {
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
            return Ok(Some((s, change, None, false)));
        }
        if s.is_gone() {
            return Ok(None);
        }
        let mut edit = edit::Segment::default();
        // Counted while the state is locked, if nothing can stop it after.
        // It is no ICMP error here, so it is as long as it says.
        let fits = self.fits(p, &s.acts);
        let count = |live: &mut Live, answer: &Answer| {
            if fits && *answer == Answer::Pass {
                live.count(forward, p.total);
            }
        };
        let answer = if let Head::Tcp { segment, .. } = &p.head {
            let plain = segment.flags & (SYN | ACK | RST) == ACK;
            let around = Around {
                same_way: s.out == p.out,
                cookie: !p.out && plain && self.cookie(p, false).is_some(),
                ..self.around(m, p, s.stamps.is_some().then_some(&*s.rule))
            };
            let mut live = s.live.lock();
            if s.stamps.is_some() || live.is_moved() {
                edit.options = Options::of(m, p.off);
            }
            let answer = live.packet(&s, forward, Some((segment, &around, &mut edit)), now);
            states.note(&mut live);
            count(&mut live, &answer);
            answer
        } else {
            let mut live = s.live.lock();
            let answer = live.packet(&s, forward, None, now);
            count(&mut live, &answer);
            answer
        };
        match answer {
            Answer::Pass => Ok(Some((
                s,
                change,
                edit.is_any().then(|| Edit::Segment(Box::new(edit))),
                fits,
            ))),
            Answer::Bad => Err(No(Reason::BadState, Some(s))),
            Answer::BadTimestamp => Err(No(Reason::BadTimestamp, Some(s))),
            Answer::Proxied(says) => {
                let to = s.beyond(p.out, p.family).map(|k| k.ends(p.out));
                for say in says.into_iter().flatten() {
                    self.say(p, on, to.as_ref(), &say, &s.acts);
                }
                Err(No(Reason::SynProxy, Some(s)))
            }
            Answer::Clash => {
                if let Head::Tcp { segment, .. } = p.head
                    && segment.flags & RST == 0
                {
                    self.tcp_answer(p, on, &s.rule, s.acts.table, (segment.ack, 0, RST));
                }
                Err(No(Reason::BadState, Some(s)))
            }
            Answer::Limited(over) => {
                let why = self.limited(states, &s, over);
                Err(No(why, Some(s)))
            }
            // Dropped without a reason of its own.
            Answer::Again([seq, ack]) => {
                self.tcp_answer(p, on, &s.rule, s.rule.set.rtable, (seq, ack, ACK));
                Err(No(Reason::None, Some(s)))
            }
            Answer::Over => {
                states.remove(&s);
                Ok(None)
            }
        }
    }

    /// Connection `s` is over limits of where it is from: it ends.
    fn limited(&self, states: &States, s: &Arc<State>, over: [Option<Limited>; 2]) -> Reason {
        for l in over.into_iter().flatten() {
            self.limit_counters.add(l as usize);
        }
        if states.remove(s) && s.rule.overload.is_some() {
            let mut q = self.overloads.lock();
            if q.len() < ANSWERS && q.try_reserve(1).is_ok() {
                q.push(Overload {
                    rule: Arc::clone(&s.rule),
                    addr: s.wire.addr[usize::from(s.out)],
                    family: s.wire.family,
                    out: s.out,
                });
                drop(q);
                (self.host.kick)();
            }
        }
        Reason::SrcLimit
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
    ) -> Result<Option<Known>, No> {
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
        let forward = !s.is_forward(p.out, p.family);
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
        let mut edit = None;
        if let Some(seen) = inner.seq {
            let (from, to) = if forward {
                (live.from, live.to)
            } else {
                (live.to, live.from)
            };
            // Its sender knows it by its own number.
            let seq = seen.wrapping_sub(from.moved);
            if from.moved != 0 {
                edit = Some(Edit::quoted(&inner, [seen, seq]));
            }
            let fits = at_or_after(from.limit, seq) && at_or_after(seq, from.oldest(&to));
            if !fits && !s.sloppy {
                return Err(No(Reason::BadState, Some(s)));
            }
        }
        // That one went the other way.
        let change = match s.beyond(p.out, p.family) {
            Some(k) if k.family != p.family => {
                if !across::has_like(m, p) {
                    return Err(No(Reason::None, Some(s)));
                }
                let to = Far {
                    family: k.family,
                    proto: k.proto,
                    ends: k.ends(!p.out && s.out),
                };
                Some(Change::Far(Some(Box::new(inner)), to))
            }
            k => k.map(|k| Change::Quoted(Box::new(inner), k.ends(!p.out))),
        };
        Ok(Some((s, change, edit, false)))
    }

    /// `pf_test_rule`: what the rules say, with a state made if they say so,
    /// and what the packet becomes.
    ///
    /// # Errors
    ///
    /// The rules cannot be followed, or there can be no state.
    #[inline(never)]
    fn judge<'w>(
        &self,
        world: &'w World,
        (m, p): (&Packet, &Described),
        at: &Scene<'_>,
        acts: Acts,
        (now, remade): (u64, bool),
    ) -> Result<(Decided<'w>, Option<Change>), Reason> {
        if world.is_empty() {
            self.reasons.add(Reason::Match as usize);
            let d = Decided {
                judged: None,
                begun: None,
                pass: true,
                same_way: true,
                acts,
                by: None,
                edit: None,
            };
            return Ok((d, None));
        }
        // Out of line, each: what follows takes much of the stack, and so does
        // going through the rules.
        let mut found = world.ask(p, at)?;
        self.carry_out(world, (m, p), at, (&mut found, acts), (now, remade))
    }

    /// Does what the rules said.
    #[inline(never)]
    fn carry_out<'w>(
        &self,
        world: &'w World,
        (m, p): (&Packet, &Described),
        at: &Scene<'_>,
        (found, mut acts): (&mut eval::Verdict<'w>, Acts),
        (now, remade): (u64, bool),
    ) -> Result<(Decided<'w>, Option<Change>), Reason> {
        let (vnet, on) = (at.vnet, at.on);
        // A `scrub` rule that says so makes a state of any connection.
        let normal = acts.timestamps;
        if let Some(t) = found.fib {
            acts.table = t.into();
        }
        acts.tag = found.tag.unwrap_or(0);
        for r in found.matched.iter().copied().chain(found.rule) {
            acts.add(&r.set);
        }
        self.reasons.add(Reason::Match as usize);
        let pass = found.rule.is_none_or(|r| r.set.action != action::DROP);
        let fragment = p.head == Head::Fragment;
        if !pass && fragment {
            self.reasons.add(Reason::Fragment as usize);
        }
        let to = found.to.as_ref().unwrap_or(p);
        let change = match found.far {
            Some(far) => Some(Change::Far(None, far)),
            None => found.to.as_ref().map(|to| Change::Ends(to.ends())),
        };
        let r = found.rule.unwrap_or(world.fallback());
        let by = By {
            rule: r,
            anchor: found.anchor,
            name: found.name,
        };
        if acts.log != 0 {
            let note = Note {
                anchor: by.anchor,
                name: by.name,
                user: user_of(at, to, r),
                ..Note::of(r)
            };
            let way = (p.family, p.out);
            if r.set.log != 0 {
                note.tell_as(at, way, r, change.as_ref().map(|c| (p, c)));
            }
            note.matches(at, way, &found.matched);
        }
        if !pass
            && !fragment
            && let Some(r) = found.rule
            && r.set.flags & (flag::RETURN | flag::RETURN_RST | flag::RETURN_ICMP) != 0
        {
            self.refuse(vnet, (m, p), on, r, r.set.rtable);
        }
        let mut decided = Decided {
            judged: Some(by),
            begun: None,
            pass,
            same_way: true,
            acts: acts.clone(),
            by: found.nat.cloned(),
            edit: None,
        };
        // Of what fails from here on.
        let logs = acts.log;
        let failed = |why: &Reason, force| {
            ended(
                (at, p),
                change.as_ref(),
                (by, None),
                (logs, Some(*why), force),
            );
        };
        let mut routed = None;
        if pass && r.set.route != 0 {
            let family = match &found.far {
                Some(far) if r.set.route != how::REPLY => far.family,
                _ => p.family,
            };
            let around = pools::Around {
                world,
                view: at.view,
                random: self.host.random,
                sources: &self.sources,
            };
            let pool = &r.pools[Use::Route as usize];
            let from = (&to.src, p.family);
            let c = around.pick(r, Use::Route, from, family, None);
            let c = c.ok_or(Reason::MapFailed);
            let c = c.inspect_err(|why| failed(why, false))?;
            routed = Some(c);
            decided.acts.route = Some(Arc::new(Route {
                how: r.set.route,
                addr: c.addr,
                family: c.family,
                interface: pool.members[c.member].interface.clone(),
            }));
        }
        let acts = &decided.acts;
        // An ICMP error has no key: it is about another packet's state. What
        // is translated has a state whatever the rule says, as its answers
        // could not be told otherwise.
        if pass
            && (r.set.keep_state != 0 || found.nat.is_some() || normal)
            && let (Some(before), Some(after)) = (p.key(), to.key())
        {
            let to = (change.as_ref(), [before, after], routed);
            let begun = self.follow(at, (m, p), (found, by, acts), to, (now, remade));
            let (s, edit) = begun?;
            decided.edit = edit;
            if self.fits(p, &decided.acts) {
                let forward = s.is_forward(p.out, p.family);
                s.live.lock().count(forward, p.total);
                s.count(world, (p.out, p.family), (p.total, now));
            }
            decided.begun = Some(s);
            return Ok((decided, change));
        }
        // `pf_counters_inc`: a rule that passes does not count what was
        // dropped after all.
        if !pass || self.fits(p, acts) {
            // What a rule before them all translated they saw so. That rule
            // counts only what has a state.
            let before = found.nat.is_some_and(|n| n.is_translation());
            let mut seen = if before { to } else { p };
            let rules = found.matched.iter().copied();
            for r in rules.chain(found.anchor).chain(found.rule) {
                let ends = [&seen.src, &seen.dst];
                world.count(r, ends, seen.family, (p.out, pass), (p.total, now));
                if found.nat.is_some_and(|n| Arc::ptr_eq(n, r)) {
                    seen = to;
                }
            }
        }
        Ok((decided, change))
    }

    /// The state of the connection that `m` begins by the rules, and what that
    /// changes in it. `keys`: as it is, and as it is to be.
    ///
    /// # Errors
    ///
    /// Why it has none.
    #[inline(never)]
    fn follow(
        &self,
        at: &Scene<'_>,
        (m, p): (&Packet, &Described),
        (found, by, acts): (&mut eval::Verdict<'_>, By<'_>, &Acts),
        (change, [before, mut after], routed): (Option<&Change>, [Key; 2], Option<Chosen>),
        (now, remade): (u64, bool),
    ) -> Result<(Arc<State>, Option<Edit>), Reason> {
        let (vnet, on, r) = (at.vnet, at.on, by.rule);
        let src = found.to.as_ref().unwrap_or(p).src;
        let mut bound = Some(on.names.name.as_bytes());
        let route = acts.route.as_deref();
        match route.map(|r| r.how) {
            Some(how::TO) if p.out => bound = route.map(|r| r.interface.bytes()),
            // By its first answer.
            Some(how::REPLY) => bound = None,
            _ => {}
        }
        if let Some(far) = &found.far {
            // Its answers come in there.
            after = far.ends.key(true, (far.family, far.proto));
            if let Some(r) = route.filter(|r| r.how == how::TO) {
                bound = Some(r.interface.bytes());
            } else if !p.out {
                let fib = u16::try_from(acts.table).unwrap_or(m.hdr.fib);
                let by = places::way_to(&far.ends.addr[1], far.family, at.view, fib);
                bound = by.map(|(i, _)| i.names.name.as_bytes());
            }
        }
        let (wire, stack) = if p.out {
            (after, before)
        } else {
            (before, after)
        };
        let segment = match p.head {
            Head::Tcp { segment, .. } => Some(segment),
            _ => None,
        };
        // One that is to have a state and cannot is told of if its rules
        // tell of anything.
        let asks = r.set.log != 0 || found.nat.is_some_and(|n| n.set.log != 0);
        let failed = |why: &Reason| {
            let force = asks || *why == Reason::Memory;
            let end = (acts.log, Some(*why), force);
            ended((at, p), change, (by, None), end);
        };
        let mut start = Start {
            begin: Begin::Plain,
            stamps: None,
            edit: edit::Segment::default(),
        };
        if let Some(s) = &segment {
            let first = self.first((m, p, s), at, r, (acts, remade));
            start = first.inspect_err(failed)?;
        }
        let begin = start.begin;
        // `set fail-policy return`.
        let refuse = |why: &Reason| {
            failed(why);
            if r.set.flags & flag::RETURN != 0 {
                self.refuse(vnet, (m, p), on, r, acts.table);
            }
        };
        let from = |rule, addr| Wants {
            rule,
            addr,
            family: p.family,
        };
        // It is remembered as it was before it was translated.
        let nat = found.nat.zip(found.by);
        let nat = nat.map(|(n, by)| (from(n, &p.src), by));
        let sources = self.hold(&from(r, &src), routed, nat, now);
        let new = New {
            sources: sources.inspect_err(refuse)?,
            begin,
            stamps: start.stamps,
            wire,
            stack,
            out: p.out,
            interface: on.names.name.as_bytes(),
            bound: bound.filter(|_| r.set.flags & flag::IF_BOUND != 0),
            rule: r,
            anchor: found.anchor,
            matched: &found.matched,
            nat: found.nat,
            mapping: found.mapping.take(),
            acts: Acts {
                log: (acts.log | found.nat.map_or(0, |n| n.set.log)) & asks::ALL,
                ..acts.clone()
            },
            segment,
        };
        let s = self.begin(new, now).inspect_err(refuse)?;
        if let (Begin::Proxied(seq, size), Some(t)) = (begin, segment) {
            let say = Say {
                back: true,
                seq,
                ack: t.seq.wrapping_add(1),
                flags: SYN | ACK,
                window: 0,
                size,
                free: true,
            };
            self.say(p, on, None, &say, acts);
            let why = Some(Reason::SynProxy);
            let end = (s.acts.log, why, false);
            ended((at, p), change, (by, Some(&s)), end);
            return Err(Reason::SynProxy);
        }
        let edit = start.edit;
        let edit = edit.is_any().then(|| Edit::Segment(Box::new(edit)));
        Ok((s, edit))
    }

    /// Whether a packet that passes the rules is not dropped after all.
    #[allow(clippy::unused_self, reason = "read as a question to the filter")]
    fn fits(&self, p: &Described, acts: &Acts) -> bool {
        (acts.options || !p.options) && (acts.longest == 0 || p.total <= acts.longest)
    }

    /// Queues `a`, for the filter's thread to send. When more come than it
    /// can, the rest go unanswered, the errors sooner: each holds the packet
    /// it is about.
    pub(crate) fn answer(&self, a: Reply) {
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

    /// What of `m`, which is `p`, a connection's state looks at besides its
    /// numbers. Only with `reassemble tcp`, by `rule`, is it all there.
    fn around(&self, m: &Packet, p: &Described, rule: Option<&Rule>) -> Around {
        let mut a = Around {
            same_way: true,
            cookie: false,
            hops: 0,
            slack: 0,
            clock: 0,
            random: self.host.random,
            uptime: self.host.clock,
        };
        if let Some(r) = rule {
            let which = Timeout::TsDiff as usize;
            a.slack = r.set.timeouts.0[which];
            if a.slack == 0 {
                a.slack = self.settings.lock().timeouts[which];
            }
            a.hops = across::hops(m, p.family);
            a.clock = (self.host.clock)();
        }
        a
    }

    /// How the connection that `m` begins by rule `r` does.
    ///
    /// # Errors
    ///
    /// Its options are not of any TCP.
    fn first(
        &self,
        (m, p, t): (&Packet, &Described, &Segment),
        at: &Scene<'_>,
        r: &Rule,
        (acts, remade): (&Acts, bool),
    ) -> Result<Start, Reason> {
        let sloppy = r.set.flags & flag::SLOPPY != 0;
        let mut edit = edit::Segment::default();
        let begin = match r.set.keep_state {
            _ if t.flags & (SYN | ACK) != SYN || remade => Begin::Plain,
            keep::MODULATE if !sloppy => {
                let key = p.ends().key(p.out, (p.family, p.proto));
                let states = self.states.get().ok_or(Reason::Memory)?;
                let seq = states.number(&key, self.host.random);
                let by = seq.wrapping_sub(t.seq).max(1);
                edit.seq = Some([t.seq, t.seq.wrapping_add(by)]);
                Begin::Moved(by)
            }
            keep::SYNPROXY if !p.out => {
                let size = self.size(m, p, at.view, asked_size(m, p));
                Begin::Proxied((self.host.random)(), size)
            }
            _ => Begin::Plain,
        };
        let mut stamps = None;
        if acts.timestamps && !sloppy && !matches!(begin, Begin::Proxied(..)) {
            let a = self.around(m, p, Some(r));
            let seen = Seen {
                segment: t,
                hops: a.hops,
                levels: [level::SYN_SENT, 0],
                now: a.clock,
                created: a.clock,
                slack: a.slack,
                random: a.random,
            };
            let mut s = Stamps::default();
            edit.options = Options::of(m, p.off);
            let (o, by) = edit.options.parts();
            let hops = s.pass(true, &seen, o, by);
            edit.hops = Some(hops.ok_or(Reason::BadTimestamp)?);
            stamps = Some(Box::new(SpinLock::new(s)));
        }
        Ok(Start {
            begin,
            stamps,
            edit,
        })
    }

    /// `pf_calc_mss`, for both ends: the largest segment, no larger than
    /// `asked`, that both the ways to `p`'s ends take.
    fn size(&self, m: &Packet, p: &Described, v: &View, asked: u16) -> u16 {
        let headers = if p.family == INET { 40 } else { 60 };
        [&p.src, &p.dst].into_iter().fold(asked, |size, a| {
            let way = places::way_to(a, p.family, v, m.hdr.fib);
            let most = way.map_or(0, |(i, _)| {
                let mtu = if p.family == INET { i.mtu } else { i.linkmtu6 };
                u16::try_from(mtu.saturating_sub(headers)).unwrap_or(u16::MAX)
            });
            // It must leave some room besides the options.
            size.min(most.max(SEGMENT)).max(64)
        })
    }

    /// `pf_synflood_check`.
    fn is_flooded(&self, now: u64) -> bool {
        let (is, begins) = self.cookies.wanted(&self.when(), self.host.random, now);
        if begins {
            self.limit_counters.add(Limited::Floods as usize);
            if self.settings.lock().debug >= WARNING {
                net::log(4, "pf: synflood detected, enabling syncookies");
            }
        }
        is
    }

    /// `pf_syncookie_send`: answers the SYN `m`, which is `p`.
    fn send_cookie(&self, m: &Packet, p: &Described, on: &IfView) {
        let Head::Tcp { segment, .. } = &p.head else {
            return;
        };
        let size = asked_size(m, p).max(SEGMENT);
        let scale = segment.scale & !SCALED;
        let say = Say {
            back: true,
            seq: self
                .cookies
                .bake(&p.ends(), segment.seq, Asked { size, scale }),
            ack: segment.seq.wrapping_add(1),
            flags: SYN | ACK,
            window: 0,
            size,
            free: true,
        };
        self.say(p, on, None, &say, &Acts::NOTHING);
        self.limit_counters.add(Limited::CookiesSent as usize);
    }

    /// What was asked for, if `p` answers a cookie.
    fn cookie(&self, p: &Described, take: bool) -> Option<Asked> {
        let Head::Tcp { segment: s, .. } = &p.head else {
            return None;
        };
        self.cookies.check(&p.ends(), s.seq, s.ack, take)
    }

    fn take_cookie(&self, p: &Described) -> Option<Asked> {
        let a = self.cookie(p, true)?;
        self.limit_counters.add(Limited::CookiesValid as usize);
        Some(a)
    }

    /// `pf_syncookie_recreate_syn`: the end that `m` is from answered a
    /// cookie. The rules are asked about the SYN that it was for, and if they
    /// make a state the connection is opened with the other end.
    fn remake(
        &self,
        vnet: &Arc<Vnet>,
        at: At,
        (m, p): (&Packet, &Described),
        on: &IfView,
        asked: Asked,
    ) -> Result<Option<Known>, No> {
        let (Head::Tcp { segment, .. }, Some(key)) = (&p.head, p.key()) else {
            return Ok(None);
        };
        let syn = syn_again(m, p, segment, asked).map_err(|_| Reason::Memory)?;
        if matches!(
            self.test_as(
                vnet,
                at,
                syn,
                Given {
                    acts: Acts::NOTHING,
                    remade: true
                }
            ),
            Verdict::Dropped
        ) {
            return Err(Reason::None.into());
        }
        let states = self.states.get().ok_or(Reason::Memory)?;
        let name = on.names.name.as_bytes();
        let s = states.find(&key, p.out, name).ok_or(Reason::None)?;
        s.live.lock().answered(segment, asked.size);
        if let Some(over) = s.opened(self.host.clock) {
            let why = self.limited(states, &s, over);
            return Err(No(why, Some(s)));
        }
        self.known((states, None), m, p, on, net::uptime())
    }

    /// Sends `say` about `p`, whose ends beyond this host are `to`, if they
    /// are others there.
    fn say(&self, p: &Described, on: &IfView, to: Option<&Ends>, say: &Say, acts: &Acts) {
        let mut e = to.copied().unwrap_or(p.ends());
        if say.back {
            let there = p.ends();
            let ([a, b], [x, y]) = (there.addr, there.port);
            (e.addr, e.port) = ([b, a], [y, x]);
        }
        let [src, dst] = e.addr;
        self.answer(Reply::Tcp(net::pfil::Segment {
            v6: p.family == INET6,
            src,
            dst,
            ports: e.port,
            seq: say.seq,
            ack: say.ack,
            flags: say.flags,
            window: say.window,
            size: say.size,
            tag: if say.free { 0 } else { acts.tag },
            ttl: 0,
            fib: u16::try_from(acts.table).unwrap_or(0),
            zone: on.index,
            unfiltered: say.free,
        }));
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
            window: 0,
            size: 0,
            tag: 0,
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
        // An abort, which SCTP would want, is not made (docs/net/pf.md §8).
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

    /// The sources of connection `c`, which got `routed` of the ways its rule
    /// has, and as `nat` the address that says.
    ///
    /// # Errors
    ///
    /// It is one too many.
    fn hold(
        &self,
        c: &Wants<'_>,
        routed: Option<Chosen>,
        nat: Option<(Wants<'_>, Chosen)>,
        now: u64,
    ) -> Result<Holds, Reason> {
        let begin = |w: &Wants<'_>, use_, to| {
            let h = self.sources.begin(w, use_, to, now);
            h.map(Some).map_err(|full| {
                if let Full::Rule(l) = full {
                    self.limit_counters.add(l as usize);
                }
                Reason::from(full)
            })
        };
        let set = &c.rule.set;
        let mut all = Holds::default();
        if set.flags & flag::SOURCES != 0 {
            all[For::Limit as usize] = begin(c, For::Limit, None)?;
        }
        if routed.is_some() && set.pool(Use::Route).is_sticky() {
            all[For::Route as usize] = begin(c, For::Route, routed)?;
        }
        if let Some((w, to)) = nat {
            all[For::Nat as usize] = begin(&w, For::Nat, Some(to))?;
        }
        Ok(all)
    }

    /// A state for a connection a rule lets begin.
    ///
    /// # Errors
    ///
    /// Why there can be none; the packet is dropped, as without its state the
    /// answers to it would be.
    fn begin(&self, new: New<'_>, now: u64) -> Result<Arc<State>, Reason> {
        // Its associations are not followed (docs/net/pf.md §8): a state made of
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

#[inline(never)]
fn going<'a>(
    p: &Described,
    on: &'a IfView,
    d: &Decided<'_>,
    (state, far): (Option<Arc<State>>, Option<Across>),
) -> Box<Going<'a>> {
    Box::new(Going {
        p: p.clone(),
        on,
        same_way: d.same_way,
        acts: d.acts.clone(),
        state,
        far,
    })
}

/// [`ended`], of `m`.
#[inline(never)]
fn ended_of(
    m: &Packet,
    (at, p): (Scene<'_>, &Described),
    to: Option<&Change>,
    by: (By<'_>, Option<&State>),
    end: (u8, Option<Reason>, bool),
) {
    let at = Scene {
        packet: Some(m),
        ..at
    };
    ended((&at, p), to, by, end);
}

/// Tells what became of a packet, if the rule that decided asks to hear of
/// `all`, or by `force`: it passed, or why not. With a state, the rules on the
/// way to that are asked too.
fn ended(
    (at, p): (&Scene<'_>, &Described),
    to: Option<&Change>,
    (by, state): (By<'_>, Option<&State>),
    (logs, why, force): (u8, Option<Reason>, bool),
) {
    let all = |r: &&Arc<Rule>| r.set.log & asks::ALL != 0;
    if logs & asks::ALL == 0 && !force {
        return;
    }
    let nat = state.and_then(|s| s.nat.as_ref()).filter(all);
    let first = nat.unwrap_or(by.rule);
    let more = state.map_or(&[][..], |s| &s.matched);
    let mut first = Some(first).filter(|r| force || all(r));
    for r in first.take().into_iter().chain(more.iter().filter(all)) {
        let note = Note {
            anchor: by.anchor,
            name: by.name,
            user: if state.is_none() {
                user_of(at, p, r)
            } else {
                NOBODY
            },
            ..Note::of(r)
        };
        let to = to.map(|c| (p, c));
        note.end(why).tell_as(at, (p.family, p.out), r, to);
    }
}

/// How a TCP connection begins, and what that makes of its first segment.
struct Start {
    begin: Begin,
    stamps: Option<Box<SpinLock<Stamps>>>,
    edit: edit::Segment,
}

/// `pf_get_mss`: the largest segment that the sender of `m` takes.
fn asked_size(m: &Packet, p: &Described) -> u16 {
    let mut b = [0; 40];
    let o = scrub::tcp_options(m, p.off, &mut b);
    let (mut size, mut from) = (SEGMENT, 0);
    while let Some(i) = scrub::option(o, from, 2, 4) {
        size = u16::from_be_bytes([o[i + 2], o[i + 3]]);
        from = i + usize::from(o[i + 1]);
    }
    size
}

/// The SYN before the segment `m`, which is `p` and answers a cookie.
fn syn_again(m: &Packet, p: &Described, t: &Segment, a: Asked) -> Result<Packet, NoBufs> {
    let v4 = p.family == INET;
    let hlen = if v4 { 20 } else { 40 };
    let mut b = [0; 64];
    m.data.copy_out(0, &mut b[..hlen]);
    if v4 {
        b[0] = 0x45;
        b[2..4].copy_from_slice(&44u16.to_be_bytes());
        // Not cut, and with a sum of its own.
        (b[6], b[7]) = (0x40, 0);
        b[10..12].fill(0);
        let mut by = Shift::default();
        by.change(&[0; 20], &b[..20]);
        let sum = by.sum(0xffff);
        b[10..12].copy_from_slice(&sum.to_be_bytes());
    } else {
        b[4..6].copy_from_slice(&24u16.to_be_bytes());
        b[6] = proto::TCP;
    }
    let tcp = &mut b[hlen..hlen + 24];
    let [from, to] = p.ends().port;
    tcp[..2].copy_from_slice(&from.to_be_bytes());
    tcp[2..4].copy_from_slice(&to.to_be_bytes());
    tcp[4..8].copy_from_slice(&t.seq.wrapping_sub(1).to_be_bytes());
    (tcp[12], tcp[13]) = (6 << 4, SYN);
    tcp[14..16].copy_from_slice(&u16::from(a.scale).to_be_bytes());
    tcp[20..22].copy_from_slice(&[2, 4]);
    tcp[22..].copy_from_slice(&a.size.to_be_bytes());
    let mut syn = Packet::for_output(hlen + 24)?;
    syn.data.extend_from_slice(&b[..hlen + 24])?;
    syn.hdr = m.hdr;
    (syn.hdr.csum_flags, syn.hdr.csum_data) = (0, 0);
    Ok(syn)
}
