// SPDX-License-Identifier: BSD-2-Clause
//! The rules in force, laid out for packets, and what they say of one.
//!
//! A commit makes a whole new [`Program`]: every filter set the main one
//! reaches, with the anchors it calls found already and the skip steps
//! worked out. Packets read it, with what the tables hold, in one [`World`],
//! inside the network epoch and with no lock.
//!
//! Behavior reference: sys/netpfil/pf/pf.c (`pf_match_rule`,
//! `pf_step_into_anchor`, `pf_calc_skip_steps`, `pf_match_addr`,
//! `pf_rule_apply_nat`), pf_lb.c (`pf_match_translation_rule`,
//! `pf_get_translation`).

use alloc::sync::Arc;
use alloc::vec::Vec;

use net::Vnet;
use net::pfil::{Ends, Owner};
use net::view::{IfView, View};

use crate::across::Far;
use crate::nat::{Mapping, Translated, Way, across, translate};
use crate::packet::{Described, Head, Reason, proto};
use crate::pools::Around;
use crate::rule::{Address, End, INET, Ids, Rule, Use, action, flag, kind, op};
use crate::rulesets::{KINDS, Kind};
use crate::states::States;
use crate::tables::{Content, InUse, Table, Tables};
use crate::{Host, places};

/// `PF_ANCHOR_STACK_MAX`.
const DEPTH: usize = 64;

/// What several rules in a row may have in common, in the order it is
/// looked at (`PF_SKIP_*`): one that fails to match by it skips the others.
#[derive(Clone, Copy, Debug)]
enum Same {
    Interface = 0,
    Direction,
    Family,
    Proto,
    Src,
    Dst,
    SrcPort,
    DstPort,
}

const SAMES: usize = Same::DstPort as usize + 1;

/// Where a rule that calls an anchor goes.
#[derive(Debug)]
pub(crate) enum Into {
    /// It is a rule by itself.
    Nowhere,
    One(usize),
    /// Each of these in turn (`anchor "a/*"`).
    Each(Vec<usize>),
}

/// A rule in its place.
#[derive(Debug)]
pub(crate) struct Step {
    pub(crate) rule: Arc<Rule>,
    pub(crate) into: Into,
    /// Where to go on if this one fails by [`Same`]'s.
    skip: [usize; SAMES],
    /// Which of the program's tables its source and destination are.
    tables: [usize; 2],
}

/// The rules of each anchor, the main one's first, with where they lead.
pub(crate) type Sets = Vec<Vec<(Arc<Rule>, Into)>>;

/// The sets of each [`Kind`].
#[derive(Debug)]
pub(crate) struct Program {
    sets: [Vec<Vec<Step>>; KINDS],
    /// Every table a rule names, by its place in memory.
    tables: Vec<Arc<Table>>,
    /// What decides if none of them does.
    pub(crate) fallback: Arc<Rule>,
}

impl Default for Program {
    fn default() -> Self {
        Self::new(Default::default(), &[], Rule::fallback())
    }
}

/// What packets go by: the rules, and what stands for each of their tables,
/// if anything does.
#[derive(Debug, Default)]
pub(crate) struct World {
    program: Arc<Program>,
    tables: Vec<Option<InUse>>,
}

/// Where `t` is in `all`.
fn place(all: &[Arc<Table>], t: &Arc<Table>) -> Option<usize> {
    all.binary_search_by_key(&Arc::as_ptr(t), Arc::as_ptr).ok()
}

impl World {
    pub(crate) fn new(program: Arc<Program>, tables: &Tables) -> Self {
        Self {
            tables: program.tables.iter().map(|t| tables.active(t)).collect(),
            program,
        }
    }

    /// Whether every packet passes unseen.
    pub(crate) fn is_empty(&self) -> bool {
        self.program.is_empty()
    }

    pub(crate) fn fallback(&self) -> &Arc<Rule> {
        &self.program.fallback
    }

    /// What `t` holds, or what stands for it.
    pub(crate) fn content(&self, t: &Arc<Table>) -> Option<&Content> {
        let i = place(&self.program.tables, t)?;
        self.tables.get(i)?.as_ref().map(|t| &t.content)
    }

    /// Whether `a` is in table number `i` (`pfr_match_addr`).
    fn has(&self, i: usize, a: &[u8; 16], family: u8) -> bool {
        let there = self.tables.get(i).and_then(Option::as_ref);
        let entry = there.and_then(|t| t.content.find(a, family));
        let found = entry.is_some_and(|(_, e)| !e.not);
        // By the one that is named, whichever stands for it.
        if let Some(t) = self.program.tables.get(i) {
            t.asked(found);
        }
        found
    }

    /// `pf_rule_counters_inc`: rule `r` decided, with others or alone, that a
    /// packet of `len` bytes from and to `ends` passes or does not.
    pub(crate) fn count(
        &self,
        r: &Rule,
        ends: [&[u8; 16]; 2],
        family: u8,
        (out, pass): (bool, bool),
        len: u32,
    ) {
        r.did.matched(out, len);
        for ((t, a), e) in r.tables.iter().zip(ends).zip([&r.set.src, &r.set.dst]) {
            if let Some(t) = t
                && let Some(i) = place(&self.program.tables, t)
                && let Some(Some(t)) = self.tables.get(i)
            {
                let found = t.content.find(a, family).map(|(_, e)| e);
                t.table
                    .used((found, t.counted), e.not != 0, (out, pass), len);
            }
        }
    }

    /// What the rules say of `p`.
    ///
    /// # Errors
    ///
    /// `None` if they cannot be followed, or why it cannot be translated as
    /// they say.
    pub(crate) fn ask(&self, p: &Described, at: &Scene<'_>) -> Result<Verdict<'_>, Reason> {
        let mut w = Walk {
            world: self,
            p: p.clone(),
            at,
            fib: at.fib,
            anchor: None,
            status: Status::Ok,
            why: Reason::None,
            owner: None,
            hit: None,
            found: Verdict {
                rule: None,
                anchor: None,
                matched: Vec::new(),
                tag: None,
                fib: None,
                nat: None,
                mapping: None,
                to: None,
                far: None,
            },
        };
        w.before()?;
        if let Some(n) = w.found.nat.filter(|n| n.set.nat_pass != 0) {
            w.found.rule = Some(n);
        } else {
            if w.set(0, 0) == Status::Fail {
                return Err(w.why);
            }
            if let Some(r) = w.found.rule {
                w.apply(r)?;
            }
        }
        if w.found.nat.is_some() && w.found.far.is_none() {
            w.found.to = Some(w.p);
        }
        Ok(w.found)
    }
}

/// Where a packet is, and what is known of it besides its headers.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Scene<'a> {
    pub(crate) vnet: &'a Arc<Vnet>,
    pub(crate) view: &'a View,
    /// The interface it is on, and the one it came in by.
    pub(crate) on: &'a IfView,
    pub(crate) received: Option<&'a IfView>,
    pub(crate) host: &'a Host,
    pub(crate) states: Option<&'a States>,
    pub(crate) fib: u16,
    pub(crate) tag: u16,
    /// Its 802.1Q priority, one higher; 0 for none.
    pub(crate) priority: u8,
}

/// What the rules said.
#[derive(Debug)]
pub(crate) struct Verdict<'p> {
    /// The last rule that matched, and the one that called its anchor; none
    /// for the default rule, which passes.
    pub(crate) rule: Option<&'p Arc<Rule>>,
    pub(crate) anchor: Option<&'p Arc<Rule>>,
    /// The `match` rules on the way.
    pub(crate) matched: Vec<&'p Arc<Rule>>,
    /// The packet's tag after them, if one of them asked for it or gave one.
    pub(crate) tag: Option<u16>,
    /// The routing table that a rule which translates put it in.
    pub(crate) fib: Option<u16>,
    /// The rule that translates it, what of that is to be held, and the
    /// packet as it is then, or as it was if that changed nothing.
    pub(crate) nat: Option<&'p Arc<Rule>>,
    pub(crate) mapping: Option<Mapping>,
    pub(crate) to: Option<Described>,
    /// What it is in the other IP version, if it goes there.
    pub(crate) far: Option<Far>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Ok,
    Quick,
    /// Anchors in anchors without end.
    Fail,
}

/// A packet on its way through a program.
struct Walk<'p, 'a> {
    world: &'p World,
    /// As the rules so far made it.
    p: Described,
    at: &'a Scene<'a>,
    fib: u16,
    /// Why, if it fails.
    why: Reason,
    /// The rule that translates, of the kind looked at.
    hit: Option<&'p Arc<Rule>>,
    /// Whose socket it is of, if that was asked: nobody's is all ones.
    owner: Option<Owner>,
    anchor: Option<&'p Arc<Rule>>,
    status: Status,
    found: Verdict<'p>,
}

impl Program {
    /// Lays out `sets`: the rules of each with where they lead. The tables
    /// of `old` rules, which only have states left, count for those.
    pub(crate) fn new(sets: [Sets; KINDS], old: &[Arc<Rule>], fallback: Arc<Rule>) -> Self {
        let rules = sets.iter().flatten().flatten().map(|(r, _)| r);
        let mut tables: Vec<Arc<Table>> = rules
            .chain(old)
            .flat_map(|r| r.all_tables())
            .cloned()
            .collect();
        tables.sort_unstable_by_key(Arc::as_ptr);
        tables.dedup_by(|a, b| Arc::ptr_eq(a, b));
        Self {
            sets: sets.map(|k| k.into_iter().map(|s| steps(s, &tables)).collect()),
            tables,
            fallback,
        }
    }

    /// The same with no skip steps, to compare with.
    #[cfg(test)]
    pub(crate) fn plain(mut self) -> Self {
        for s in self.sets.iter_mut().flatten() {
            for (i, s) in s.iter_mut().enumerate() {
                s.skip = [i + 1; SAMES];
            }
        }
        self
    }

    /// Whether every packet passes unseen.
    pub(crate) fn is_empty(&self) -> bool {
        let mut mains = self.sets.iter().map(|k| k.first());
        mains.all(|s| s.is_none_or(Vec::is_empty))
    }
}

/// `pf_calc_skip_steps`.
fn steps(rules: Vec<(Arc<Rule>, Into)>, tables: &[Arc<Table>]) -> Vec<Step> {
    let end = rules.len();
    let mut out: Vec<Step> = rules
        .into_iter()
        .map(|(rule, into)| Step {
            tables: [0, 1].map(|i| {
                let t = rule.tables[i].as_ref();
                t.and_then(|t| place(tables, t)).unwrap_or(usize::MAX)
            }),
            rule,
            into,
            skip: [end; SAMES],
        })
        .collect();
    for i in (0..end.saturating_sub(1)).rev() {
        let (a, b) = (&out[i].rule.set, &out[i + 1].rule.set);
        let ports = |a: &End, b: &End| a.ports == b.ports && a.op == b.op;
        let address = |a: &End, b: &End| a.not == b.not && a.address == b.address;
        let same = [
            a.interface == b.interface && a.not_interface == b.not_interface,
            a.direction == b.direction,
            a.family == b.family,
            a.proto == b.proto,
            address(&a.src, &b.src),
            address(&a.dst, &b.dst),
            ports(&a.src, &b.src),
            ports(&a.dst, &b.dst),
        ];
        let next = out[i + 1].skip;
        for (s, same) in same.into_iter().enumerate() {
            out[i].skip[s] = if same { next[s] } else { i + 1 };
        }
    }
    out
}

impl<'p> Walk<'p, '_> {
    /// `pf_get_translation`: what the `nat`, `binat` and `rdr` rules make of
    /// the packet before the filter rules see it.
    fn before(&mut self) -> Result<(), Reason> {
        let kinds = if self.p.out {
            [Kind::Binat, Kind::Nat]
        } else {
            [Kind::Rdr, Kind::Binat]
        };
        for k in kinds {
            self.hit = None;
            let followed = self.translation(k, 0, 0);
            self.anchor = None;
            let Some(r) = self.hit.filter(|_| followed) else {
                continue;
            };
            // `no nat` and its like: no rule of another kind either.
            if action::NO.contains(&r.set.action) {
                self.found.anchor = None;
                break;
            }
            let way = match k {
                Kind::Binat => Way::Binat,
                Kind::Rdr => Way::Rdr,
                _ => Way::Nat,
            };
            // One that changes nothing is as if it were not there.
            if self.change(r, (way, Use::Rdr))? {
                self.found.nat = Some(r);
            } else {
                self.found.anchor = None;
            }
            break;
        }
        Ok(())
    }

    fn around(&self) -> Around<'_> {
        Around {
            world: self.world,
            view: self.at.view,
            random: self.at.host.random,
        }
    }

    /// Makes the packet what `r` says; whether it is another then.
    fn change(&mut self, r: &Rule, by: (Way, Use)) -> Result<bool, Reason> {
        let around = self.around();
        let t = translate(&around, self.at.states, r, by, &self.p)?;
        let changed = t.is_some();
        if let Some(Translated { ends, mapping }) = t {
            self.p = self.p.with(&ends);
            self.found.mapping = mapping;
        }
        Ok(changed)
    }

    /// `pf_rule_apply_nat`: filter rule `r`'s `nat-to`, `rdr-to` or `af-to`.
    fn apply(&mut self, r: &'p Arc<Rule>) -> Result<(), Reason> {
        if r.set.flags & flag::AF_TO != 0 {
            if self.found.nat.is_some() {
                return Err(Reason::Translate);
            }
            self.found.far = across(&self.around(), self.at.states, r, &self.p)?;
            self.found.nat = self.found.far.map(|_| r);
            return Ok(());
        }
        let by = if !r.pools[Use::Nat as usize].is_empty() {
            (Way::Nat, Use::Nat)
        } else if !r.pools[Use::Rdr as usize].is_empty() {
            (Way::Rdr, Use::Rdr)
        } else {
            return Ok(());
        };
        if self.found.nat.replace(r).is_some() {
            return Err(Reason::Translate);
        }
        self.change(r, by).map(|_| ())
    }

    /// `pf_match_translation_rule`: goes through set number `set` of kind
    /// `k`; the first rule that matches decides. False for anchors without
    /// end.
    fn translation(&mut self, k: Kind, set: usize, depth: usize) -> bool {
        if depth > DEPTH {
            return false;
        }
        let world = self.world;
        let steps = world.program.sets[k as usize].get(set);
        let steps = steps.map_or(&[][..], Vec::as_slice);
        let mut i = 0;
        while let Some(s) = steps.get(i) {
            s.rule.did.evaluated();
            let r = &s.rule;
            let matched = if r.set.action == action::BINAT && !self.p.out {
                self.matches_back(s, i)
            } else {
                self.matches(s, i)
            };
            if let Err(next) = matched {
                i = next;
                continue;
            }
            if let Some(t) = &r.tag {
                self.found.tag = Some(t.0);
            }
            if let Ok(t) = u16::try_from(r.set.rtable) {
                self.fib = t;
                self.found.fib = Some(t);
            }
            let sets = match &s.into {
                Into::Nowhere => {
                    self.hit = Some(r);
                    self.found.anchor = self.anchor;
                    return true;
                }
                Into::One(set) => core::slice::from_ref(set),
                Into::Each(sets) => sets,
            };
            let before = self.anchor.replace(r);
            for set in sets {
                if !self.translation(k, *set, depth + 1) {
                    return false;
                }
            }
            self.anchor = before;
            if self.hit.is_some() {
                return true;
            }
            i += 1;
        }
        true
    }

    /// Whether the packet, which comes in, is the answer to one that `binat`
    /// rule `s` translates on its way out: it is from where that goes, and to
    /// what that becomes.
    fn matches_back(&self, s: &Step, i: usize) -> Result<(), usize> {
        let (r, p) = (&s.rule.set, &self.p);
        let to = |same: Same| s.skip[same as usize];
        self.is_about(s)?;
        need(self.is_end(s, 1, &p.src), to(Same::Dst))?;
        let ports = p.ends().port;
        need(has_port(&r.dst, ports[0]), to(Same::DstPort))?;
        let Some(m) = s.rule.pools[Use::Rdr as usize].members.first() else {
            return Ok(());
        };
        let there = match (m.address.kind, &m.table) {
            (kind::DYNAMIC, _) => places::has(&m.address, &p.dst, p.family, self.at.view),
            (kind::TABLE, Some(t)) => {
                let c = self.world.content(t);
                c.and_then(|c| c.find(&p.dst, p.family))
                    .is_some_and(|(_, e)| !e.not)
            }
            _ => has(&m.address, &p.dst, p.family),
        };
        need(there, i + 1)
    }

    /// What rules of every kind ask first.
    fn is_about(&self, s: &Step) -> Result<(), usize> {
        let (r, p) = (&s.rule.set, &self.p);
        let to = |same: Same| s.skip[same as usize];
        need(
            is_interface(r.interface.bytes(), self.at.on) == (r.not_interface == 0),
            to(Same::Interface),
        )?;
        // `PF_IN` 1, `PF_OUT` 2, either 0.
        need(
            r.direction == 0 || (r.direction == 2) == p.out,
            to(Same::Direction),
        )?;
        need(r.family == 0 || r.family == p.family, to(Same::Family))?;
        need(r.proto == 0 || r.proto == p.proto, to(Same::Proto))
    }

    /// Whether `a` is what `s` asks of its source, 0, or its destination, 1.
    fn is_end(&self, s: &Step, i: usize, a: &[u8; 16]) -> bool {
        let e = [&s.rule.set.src, &s.rule.set.dst][i];
        let (family, view) = (self.p.family, self.at.view);
        let there = match e.address.kind {
            kind::TABLE => self.world.has(s.tables[i], a, family),
            kind::DYNAMIC => places::has(&e.address, a, family, view),
            kind::NO_ROUTE => !places::is_routable(a, family, view, self.fib, None),
            // Of a destination it is not asked.
            kind::URPF_FAILED => {
                let on = Some(self.at.on);
                i != 0 || !places::is_routable(a, family, view, self.fib, on)
            }
            _ => has(&e.address, a, family),
        };
        there == (e.not == 0)
    }

    /// `pf_match_rule`: goes through set number `set`.
    fn set(&mut self, set: usize, depth: usize) -> Status {
        let world = self.world;
        let Some(steps) = world.program.sets[Kind::Filter as usize].get(set) else {
            return self.status;
        };
        let mut i = 0;
        while let Some(s) = steps.get(i) {
            s.rule.did.evaluated();
            if let Err(next) = self.matches(s, i) {
                i = next;
                continue;
            }
            let r = &s.rule;
            // Last, as it counts.
            if !r.may(self.at.host.clock) {
                i += 1;
                continue;
            }
            if let Some(t) = &r.tag {
                self.found.tag = Some(t.0);
            }
            if matches!(s.into, Into::Nowhere) {
                if r.set.action == action::MATCH {
                    if let Err(why) = self.apply(r) {
                        self.why = why;
                        self.status = Status::Fail;
                        break;
                    }
                    self.found.matched.push(r);
                } else {
                    self.found.rule = Some(r);
                    self.found.anchor = self.anchor;
                }
                if r.set.quick != 0 {
                    self.status = Status::Quick;
                    break;
                }
            } else {
                let before = self.anchor.replace(r);
                // As there: a quick anchor ends it whether or not a rule in
                // it matched.
                if r.set.quick != 0 {
                    self.status = Status::Quick;
                }
                if self.anchor(&s.into, depth + 1) != Status::Ok {
                    break;
                }
                self.anchor = before;
            }
            i += 1;
        }
        self.status
    }

    /// `pf_step_into_anchor`.
    fn anchor(&mut self, into: &Into, depth: usize) -> Status {
        if depth > DEPTH {
            self.status = Status::Fail;
            return Status::Fail;
        }
        match into {
            Into::Nowhere => Status::Ok,
            Into::One(set) => self.set(*set, depth),
            Into::Each(sets) => {
                for set in sets {
                    let s = self.set(*set, depth);
                    if s != Status::Ok {
                        return s;
                    }
                }
                Status::Ok
            }
        }
    }

    /// `pf_socket_lookup`, once for a packet.
    fn owner(&mut self) -> Owner {
        if let Some(o) = self.owner {
            return o;
        }
        let p = &self.p;
        let (tcp, ports) = match p.head {
            Head::Tcp { ports, .. } => (true, ports),
            Head::Udp { ports } => (false, ports),
            _ => return NOBODY,
        };
        let ([a, b], [x, y]) = ([p.src, p.dst], ports);
        let (addr, port) = if p.out {
            ([b, a], [y, x])
        } else {
            ([a, b], [x, y])
        };
        let e = Ends {
            tcp,
            v6: p.family != INET,
            addr,
            port,
        };
        let o = net::pfil::owner(self.at.vnet, &e).unwrap_or(NOBODY);
        self.owner = Some(o);
        o
    }

    /// Whether the packet is one rule `s`, number `i`, is about; if not,
    /// which rule to look at next.
    fn matches(&mut self, s: &Step, i: usize) -> Result<(), usize> {
        self.is_about(s)?;
        let (r, p) = (&s.rule.set, &self.p);
        let to = |same: Same| s.skip[same as usize];
        need(self.is_end(s, 0, &p.src), to(Same::Src))?;
        need(self.is_end(s, 1, &p.dst), to(Same::Dst))?;
        let next = i + 1;
        match p.head {
            Head::Fragment => need(
                r.src.op == 0
                    && r.dst.op == 0
                    && (r.tcp_flag_set == 0 || p.proto != proto::TCP)
                    && r.icmp_type == 0
                    && r.icmp_code == 0
                    && r.users.op == 0
                    && r.groups.op == 0,
                next,
            )?,
            Head::Tcp { ports, segment } => {
                need(r.tcp_flag_set & segment.flags == r.tcp_flags, next)?;
                need(has_port(&r.src, ports[0]), to(Same::SrcPort))?;
                need(has_port(&r.dst, ports[1]), to(Same::DstPort))?;
            }
            Head::Udp { ports } => {
                need(has_port(&r.src, ports[0]), to(Same::SrcPort))?;
                need(has_port(&r.dst, ports[1]), to(Same::DstPort))?;
            }
            Head::Icmp { ty, code, .. } => need(
                // A rule has them one higher, 0 being any.
                (r.icmp_type == 0 || r.icmp_type == u16::from(ty) + 1)
                    && (r.icmp_code == 0 || r.icmp_code == u16::from(code) + 1),
                next,
            )?,
            Head::Other => {}
        }
        // Only of TCP and UDP: a rule about another protocol has none.
        if r.users.op | r.groups.op != 0 && matches!(p.head, Head::Tcp { .. } | Head::Udp { .. }) {
            let Owner { uid, gid } = self.owner();
            let r = &s.rule.set;
            need(is_one_of(&r.users, uid) && is_one_of(&r.groups, gid), next)?;
        }
        let (r, p) = (&s.rule.set, &self.p);
        need(r.tos == 0 || r.tos == p.tos, next)?;
        // `prio 0` is 255, and one without a priority has none.
        need(
            r.priority == 0
                || self.at.priority != 0
                    && self.at.priority - 1 == if r.priority == 0xff { 0 } else { r.priority },
            next,
        )?;
        need(
            r.probability == 0 || r.probability > (self.at.host.random)(),
            next,
        )?;
        if let Some(t) = &s.rule.tagged {
            let has = *self.found.tag.get_or_insert(self.at.tag);
            need((t.0 == has) == (r.not_tagged == 0), next)?;
        }
        need(
            r.received_on.is_empty()
                || self
                    .at
                    .received
                    .is_some_and(|i| is_interface(r.received_on.bytes(), i))
                    == (r.not_received_on == 0),
            next,
        )?;
        need(
            r.flags & flag::FRAGMENT == 0 || p.head == Head::Fragment,
            next,
        )
    }
}

/// Goes on if `ok`, or else with rule `next`.
fn need(ok: bool, next: usize) -> Result<(), usize> {
    if ok { Ok(()) } else { Err(next) }
}

/// `pfi_kkif_match`: whether `name`, of an interface, a group or `any`, or
/// none at all, means `i`.
pub(crate) fn is_interface(name: &[u8], i: &IfView) -> bool {
    match name {
        b"" | b"all" => true,
        b"any" => i.flags & abi::net::iff::LOOPBACK == 0,
        _ => i.names.name.as_bytes() == name || i.names.groups.iter().any(|g| g.as_bytes() == name),
    }
}

/// `PF_MISMATCHAW`, the other way round: whether `a` is among the addresses
/// of `w`, which is not a table.
pub(crate) fn has(w: &Address, a: &[u8; 16], family: u8) -> bool {
    // The bytes the family has.
    let n = if family == INET { 4 } else { 16 };
    match w.kind {
        kind::MASK => {
            // A mask of nothing is any address, of either family.
            w.mask[..n].iter().all(|b| *b == 0)
                || a[..n]
                    .iter()
                    .zip(&w.addr)
                    .zip(&w.mask)
                    .all(|((a, w), m)| (a ^ w) & m == 0)
        }
        kind::RANGE => w.addr[..n] <= a[..n] && a[..n] <= w.mask[..n],
        _ => false,
    }
}

/// Nobody's: a packet that no socket is for.
const NOBODY: Owner = Owner {
    uid: u32::MAX,
    gid: u32::MAX,
};

/// `pf_match_uid`, `pf_match_gid`; anyone, if `i` asks for none.
fn is_one_of(i: &Ids, id: u32) -> bool {
    if i.op == 0 {
        return true;
    }
    (id != u32::MAX || matches!(i.op, op::EQ | op::NE)) && compare(i.op, i.low, i.high, id)
}

/// `pf_match`.
fn compare(o: u8, a: u32, b: u32, n: u32) -> bool {
    match o {
        op::IRG => n > a && n < b,
        op::XRG => n < a || n > b,
        op::RRG => n >= a && n <= b,
        op::EQ => n == a,
        op::NE => n != a,
        op::LT => n < a,
        op::LE => n <= a,
        op::GT => n > a,
        op::GE => n >= a,
        _ => false,
    }
}

/// `pf_match_port`.
pub(crate) fn has_port(e: &End, port: u16) -> bool {
    let [a, b] = e.ports.map(|p| u32::from(u16::from_be(p)));
    e.op == 0 || compare(e.op, a, b, port.into())
}
