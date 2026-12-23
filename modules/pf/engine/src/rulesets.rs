// SPDX-License-Identifier: BSD-2-Clause
//! The rule sets and their transactions: a tree of anchors by path, each
//! with a set for every kind of rule. A change begins on an inactive set
//! under a ticket, and the commit of all its parts puts them in force at
//! once or not at all.
//!
//! Behavior reference: sys/netpfil/pf/pf_ruleset.c, pf_ioctl.c
//! (`pf_begin_rules`, `pf_commit_rules`, `pf_begin_eth`, `DIOCXCOMMIT`),
//! pf_table.c (`pfr_ina_begin`, `pfr_ina_commit`).

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use alloc::vec::Vec;

use abi::errno::Errno;
use crypto::md5::Md5;
use net::view::View;

use crate::eval::{Into, Program, World};
use crate::frames;
use crate::places;
use crate::pools::Member;
use crate::rule::{Address, Call, INET, INET6, Rule, Settings, Tally, USES, Use, action, kind};
use crate::tables::{Id, Merge, Table, Tables};
use crate::tags::Tags;

/// `MAXPATHLEN`, `PF_ANCHOR_NAME_SIZE`, `PF_ANCHOR_MAXPATH`: with the
/// string's end.
pub(crate) const PATH: usize = 1024;
const NAME: usize = 64;
const MAX_PARENT: usize = PATH - NAME - 1;

/// The rules of one packet kind (`PF_RULESET_*` below `PF_RULESET_MAX`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Scrub = 0,
    Filter,
    Nat,
    Binat,
    Rdr,
}

pub(crate) const KINDS: usize = Kind::Rdr as usize + 1;

impl Kind {
    /// `pf_get_ruleset_number`: the set a rule of `action` is in.
    pub(crate) fn of_action(action: u8) -> Option<Self> {
        Some(match action {
            action::PASS | action::DROP | action::MATCH => Self::Filter,
            action::SCRUB | action::NO_SCRUB => Self::Scrub,
            action::NAT | action::NO_NAT => Self::Nat,
            action::BINAT | action::NO_BINAT => Self::Binat,
            action::RDR | action::NO_RDR => Self::Rdr,
            _ => return None,
        })
    }
}

/// What one element of a transaction is about (`rs_num`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Rules(Kind),
    Tables,
    Ethernet,
}

impl Part {
    /// # Errors
    ///
    /// `EINVAL` for a number there is not, `PF_RULESET_ALTQ` among them.
    pub(crate) fn of_number(n: i32) -> Result<Self, Errno> {
        Ok(match n {
            0 => Self::Rules(Kind::Scrub),
            1 => Self::Rules(Kind::Filter),
            2 => Self::Rules(Kind::Nat),
            3 => Self::Rules(Kind::Binat),
            4 => Self::Rules(Kind::Rdr),
            6 => Self::Tables,
            7 => Self::Ethernet,
            _ => return Err(Errno::EINVAL),
        })
    }
}

/// An element of a transaction (`struct pfioc_trans_e`).
#[derive(Clone, Debug)]
pub(crate) struct Element {
    pub(crate) part: Part,
    pub(crate) anchor: Vec<u8>,
    pub(crate) ticket: u32,
}

/// One set's tickets.
#[derive(Clone, Copy, Debug, Default)]
struct Set {
    /// The ticket it was committed under.
    active: u32,
    /// The last ticket given out.
    ticket: u32,
    /// Whether that one is still to be committed or dropped.
    open: bool,
}

impl Set {
    fn begin(&mut self) -> u32 {
        self.ticket = self.ticket.wrapping_add(1);
        self.open = true;
        self.ticket
    }

    fn is_open(&self, ticket: u32) -> bool {
        self.open && self.ticket == ticket
    }

    fn commit(&mut self) {
        self.active = self.ticket;
        self.open = false;
    }

    /// Whether nothing would be lost with it.
    fn idle(&self) -> bool {
        !self.open
    }
}

/// The rules of one kind, in force and in the making.
#[derive(Debug, Default)]
struct Pair {
    set: Set,
    active: Vec<Arc<Rule>>,
    coming: Vec<Arc<Rule>>,
}

/// The sets of an anchor (`struct pf_kruleset`).
#[derive(Debug, Default)]
struct Rules {
    sets: [Pair; KINDS],
    tables: Set,
    /// Those that its open transaction defined. (They are also in it, which
    /// keeps the anchor.)
    defined: Vec<Id>,
    /// How many tables are in it.
    holds: usize,
    /// Rules that call it (`refcnt`).
    calls: usize,
}

/// Something every anchor has one of.
trait Node: Default {
    /// Whether the anchor may go when it has no children.
    fn is_empty(&self) -> bool;
}

impl Node for Rules {
    fn is_empty(&self) -> bool {
        self.calls == 0
            && self.holds == 0
            && self.tables.idle()
            && self
                .sets
                .iter()
                .all(|p| p.set.idle() && p.active.is_empty() && p.coming.is_empty())
    }
}

/// An anchor's Ethernet rules (`struct pf_keth_ruleset`).
#[derive(Debug, Default)]
struct Ethernet {
    set: Set,
    active: Vec<Arc<frames::Rule>>,
    coming: Vec<Arc<frames::Rule>>,
    /// Rules that call it.
    calls: usize,
}

impl Node for Ethernet {
    fn is_empty(&self) -> bool {
        self.calls == 0 && self.set.idle() && self.active.is_empty() && self.coming.is_empty()
    }
}

/// Anchors by path, `a/b/c`; the main one's, which is always there, is
/// empty. Boxed, as they are large and a map's are moved over the stack.
#[derive(Debug)]
struct Tree<T>(BTreeMap<Vec<u8>, Box<T>>);

/// `path` as the tree has it: without the slashes before it, and without
/// one at its end.
pub(crate) fn normal(path: &[u8]) -> &[u8] {
    let path = relative(path);
    path.strip_suffix(b"/").unwrap_or(path)
}

/// `path` without the slashes before it.
fn relative(path: &[u8]) -> &[u8] {
    let at = path.iter().position(|&c| c != b'/').unwrap_or(path.len());
    &path[at..]
}

impl<T: Node> Tree<T> {
    fn new() -> Self {
        Self(BTreeMap::from([(Vec::new(), Box::default())]))
    }

    /// `pf_find_kruleset`.
    fn find(&mut self, path: &[u8]) -> Option<&mut T> {
        self.0.get_mut(relative(path)).map(|n| &mut **n)
    }

    /// `pf_find_or_create_kruleset`: with the anchors above it, no more than
    /// `limit` in all.
    fn make(&mut self, path: &[u8], limit: u32) -> Option<&mut T> {
        let path = normal(path);
        if !self.0.contains_key(path) {
            let limit = match limit {
                0 => usize::MAX,
                n => usize::try_from(n).unwrap_or(usize::MAX),
            };
            let mut ends: Vec<usize> = (0..path.len()).filter(|&i| path[i] == b'/').collect();
            ends.push(path.len());
            let mut start = 0;
            let mut made = Vec::new();
            for end in ends {
                let named = (1..NAME).contains(&(end - start));
                let missing = !self.0.contains_key(&path[..end]);
                // The main one does not count.
                if !named || start > MAX_PARENT || (missing && self.0.len() > limit) {
                    for p in made {
                        self.0.remove(p);
                    }
                    return None;
                }
                if missing {
                    self.0.insert(path[..end].to_vec(), Box::default());
                    made.push(&path[..end]);
                }
                start = end + 1;
            }
        }
        self.0.get_mut(path).map(|n| &mut **n)
    }

    /// `pf_remove_if_empty_kruleset`: the anchor at `path` goes if there is
    /// nothing in it or below it, and then those above it likewise.
    fn prune(&mut self, path: &[u8]) {
        let mut path = relative(path);
        while !path.is_empty()
            && self.0.get(path).is_some_and(|n| n.is_empty())
            && self.children(path).next().is_none()
        {
            self.0.remove(path);
            let parent = path.iter().rposition(|&c| c == b'/').unwrap_or(0);
            path = &path[..parent];
        }
    }

    /// The names of the anchors in the one at `path`, in order.
    fn children(&self, path: &[u8]) -> impl Iterator<Item = &[u8]> {
        let mut below = path.to_vec();
        if !below.is_empty() {
            below.push(b'/');
        }
        self.0
            .range(below.clone()..)
            .map(|(p, _)| p.as_slice())
            .map_while(move |p| p.starts_with(&below).then(|| &p[below.len()..]))
            .filter(|n| !n.is_empty() && !n.contains(&b'/'))
    }

    /// Where calls of its anchors lead: to their numbers, in the order it has
    /// them. The main one, whose path is empty and so the least, is the first.
    fn leads(&self) -> impl Fn(Option<&Call>) -> Into {
        let place: BTreeMap<&[u8], usize> = self
            .0
            .keys()
            .enumerate()
            .map(|(i, p)| (p.as_slice(), i))
            .collect();
        move |call| match call {
            None => Into::Nowhere,
            Some(c) if c.each => Into::Each(
                self.children(&c.path)
                    .filter_map(|name| {
                        let path = [c.path.as_slice(), b"/", name].concat();
                        place.get(path.as_slice()).copied()
                    })
                    .collect(),
            ),
            Some(c) => Into::One(place.get(c.path.as_slice()).copied().unwrap_or(usize::MAX)),
        }
    }
}

/// A network stack's rule sets.
#[derive(Debug)]
pub(crate) struct Rulesets {
    rules: Tree<Rules>,
    ethernet: Tree<Ethernet>,
    pub(crate) tables: Tables,
    tags: Tags,
    /// Rules out of force whose states still count for the tables they name.
    lingering: Vec<Arc<Rule>>,
    /// The rules in force, laid out.
    program: Arc<Program>,
    /// What decides about a connection that no rule does.
    fallback: Arc<Rule>,
    /// `V_ticket_pabuf`: the last given for the addresses of a rule's pools.
    pools: u32,
    /// `V_pf_pabuf`: those given under it, for the next rule.
    members: [Vec<Member>; USES],
}

/// Which rules: an anchor's of one kind, under a ticket.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Which<'a> {
    pub(crate) anchor: &'a [u8],
    /// `PF_PASS` and so on.
    pub(crate) action: u8,
    pub(crate) ticket: u32,
}

/// How many anchors there may be, 0 for any number.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AnchorLimits {
    pub(crate) rules: u32,
    pub(crate) ethernet: u32,
}

impl Rulesets {
    pub(crate) fn new() -> Self {
        Self {
            rules: Tree::new(),
            ethernet: Tree::new(),
            tables: Tables::default(),
            tags: Tags::default(),
            lingering: Vec::new(),
            program: Arc::default(),
            fallback: Rule::fallback(),
            pools: 0,
            members: Default::default(),
        }
    }

    /// Rules that are gone: the anchors they called and the tables they
    /// named may go too.
    fn released(&mut self, rules: Vec<Arc<Rule>>) {
        for r in &rules {
            if let Some(c) = &r.call {
                if let Some(a) = self.rules.find(&c.path) {
                    a.calls = a.calls.saturating_sub(1);
                }
                self.rules.prune(&c.path);
            }
        }
        self.released_tables(rules);
    }

    /// Their tables, but those that states still count for.
    fn released_tables(&mut self, rules: Vec<Arc<Rule>>) {
        for r in rules {
            if r.states() != 0 && r.all_tables().next().is_some() {
                self.lingering.push(r);
                continue;
            }
            for t in r.all_tables() {
                self.detach(t);
            }
        }
    }

    /// Whether rules out of force keep tables for their states.
    pub(crate) fn lingers(&self) -> bool {
        !self.lingering.is_empty()
    }

    /// `pf_purge_unlinked_rules`: lets go of the tables of those whose states
    /// are gone, and says whether there were any.
    pub(crate) fn settle(&mut self) -> bool {
        let all = core::mem::take(&mut self.lingering);
        let before = all.len();
        self.released_tables(all);
        self.lingering.len() != before
    }

    /// A table is in the anchor at `path`, made if it was not there.
    ///
    /// # Errors
    ///
    /// `ENOMEM` if there cannot be one.
    pub(crate) fn hold_anchor(&mut self, path: &[u8], limit: u32) -> Result<(), Errno> {
        self.rules.make(path, limit).ok_or(Errno::ENOMEM)?.holds += 1;
        Ok(())
    }

    /// It is gone.
    pub(crate) fn release_anchor(&mut self, path: &[u8]) {
        if let Some(a) = self.rules.find(path) {
            a.holds = a.holds.saturating_sub(1);
        }
        self.rules.prune(path);
    }

    /// The tables that the open transaction of the anchor at `path` defined.
    pub(crate) fn defined(&self, path: &[u8]) -> &[Id] {
        self.rules.0.get(normal(path)).map_or(&[], |a| &a.defined)
    }

    /// The same, which the transaction, over now, no longer has.
    pub(crate) fn take_defined(&mut self, path: &[u8]) -> Vec<Id> {
        let a = self.rules.0.get_mut(normal(path));
        a.map(|a| core::mem::take(&mut a.defined))
            .unwrap_or_default()
    }

    pub(crate) fn note_defined(&mut self, id: &Id) {
        if let Some(a) = self.rules.0.get_mut(&id.anchor) {
            a.defined.push(id.clone());
        }
    }

    /// Whether the anchor at `path` has a transaction of tables open under
    /// `ticket`.
    pub(crate) fn tables_open(&mut self, path: &[u8], ticket: u32) -> bool {
        self.rules
            .find(path)
            .is_some_and(|a| a.tables.is_open(ticket))
    }

    /// What packets are to go by now.
    pub(crate) fn world(&self) -> World {
        World::new(Arc::clone(&self.program), &self.tables)
    }

    /// `DIOCBEGINADDRS`: a ticket for a rule's pools.
    pub(crate) fn begin_pools(&mut self) -> u32 {
        self.members = Default::default();
        self.pools = self.pools.wrapping_add(1);
        self.pools
    }

    /// `pf_ioctl_add_addr`: an address for the next rule's use `u`.
    ///
    /// # Errors
    ///
    /// `EAFNOSUPPORT` for a family and `EINVAL` for a kind of address there
    /// is not, `EBUSY` for a ticket not the last.
    pub(crate) fn add_member(&mut self, ticket: u32, u: Use, m: Member) -> Result<(), Errno> {
        if !matches!(m.family, 0 | INET | INET6) {
            return Err(Errno::EAFNOSUPPORT);
        }
        if !matches!(m.address.kind, kind::MASK | kind::DYNAMIC | kind::TABLE) {
            return Err(Errno::EINVAL);
        }
        if ticket != self.pools {
            return Err(Errno::EBUSY);
        }
        self.members[u as usize].push(m);
        Ok(())
    }

    /// `pf_ioctl_addrule`: adds a rule to a set in the making.
    ///
    /// # Errors
    ///
    /// `EBUSY` for a ticket not the last, `EINVAL` for an anchor there is
    /// not or that cannot be called.
    pub(crate) fn add(
        &mut self,
        which: Which<'_>,
        pools: u32,
        call: &[u8],
        rule: Settings,
        by: (u32, u32),
        limits: AnchorLimits,
    ) -> Result<(), Errno> {
        let kind = Kind::of_action(which.action).ok_or(Errno::EINVAL)?;
        let sets = &self.rules.find(which.anchor).ok_or(Errno::EINVAL)?.sets;
        let set = &sets[kind as usize].set;
        if set.ticket != which.ticket || pools != self.pools {
            return Err(Errno::EBUSY);
        }
        if !set.open {
            return Err(Errno::EINVAL);
        }
        let call = Call::of(call, relative(which.anchor))?;
        if let Some(c) = &call {
            let called = self.rules.make(&c.path, limits.rules);
            called.ok_or(Errno::EINVAL)?.calls += 1;
        }
        // They are this rule's, or, if it is refused, no one's.
        let members = core::mem::take(&mut self.members);
        let mut rule = Rule::pooled(rule, 0, call, by, members);
        let set = &rule.set;
        // One that translates has to say to what; and `sticky-address` is
        // of states.
        let sticky = [&set.nat, &set.rdr, &set.route_pool]
            .iter()
            .any(|p| p.is_sticky());
        if rule.is_translation() && rule.call.is_none() && rule.pools[Use::Rdr as usize].is_empty()
            || set.action == action::PASS && sticky && set.keep_state == 0
        {
            self.released(alloc::vec![Arc::new(rule)]);
            return Err(Errno::EINVAL);
        }
        for i in 0..rule.tables.len() {
            let a = &[&rule.set.src, &rule.set.dst][i].address;
            if a.kind != kind::TABLE {
                continue;
            }
            match self.attach(which.anchor, a.table.bytes(), limits.rules, crate::now()) {
                Ok(t) => rule.tables[i] = Some(t),
                Err(e) => {
                    self.released(alloc::vec![Arc::new(rule)]);
                    return Err(e);
                }
            }
        }
        if !rule.set.overload.is_empty() {
            let name = rule.set.overload.bytes();
            match self.attach(which.anchor, name, limits.rules, crate::now()) {
                Ok(t) => {
                    self.activate(&t);
                    rule.overload = Some(t);
                }
                Err(e) => {
                    self.released(alloc::vec![Arc::new(rule)]);
                    return Err(e);
                }
            }
        }
        let of_pools = |r: &Rule| -> Vec<(usize, usize, Vec<u8>)> {
            let all = r.pools.iter().enumerate();
            all.flat_map(|(u, c)| c.members.iter().enumerate().map(move |(i, m)| (u, i, m)))
                .filter(|(_, _, m)| m.address.kind == kind::TABLE)
                .map(|(u, i, m)| (u, i, m.address.table.bytes().to_vec()))
                .collect()
        };
        for (u, i, name) in of_pools(&rule) {
            match self.attach(which.anchor, &name, limits.rules, crate::now()) {
                Ok(t) => rule.pools[u].members[i].table = Some(t),
                Err(e) => {
                    self.released(alloc::vec![Arc::new(rule)]);
                    return Err(e);
                }
            }
        }
        let tag = |t: &mut Tags, name: &[u8]| match name {
            b"" => Ok(None),
            n => t.get(n).map(Some),
        };
        let tags = tag(&mut self.tags, rule.set.tag.bytes())
            .and_then(|a| Ok((a, tag(&mut self.tags, rule.set.tagged.bytes())?)));
        match tags {
            Ok((a, b)) => (rule.tag, rule.tagged) = (a, b),
            Err(e) => {
                self.released(alloc::vec![Arc::new(rule)]);
                return Err(e);
            }
        }
        let rules = self.rules.find(which.anchor).ok_or(Errno::EINVAL)?;
        let coming = &mut rules.sets[kind as usize].coming;
        rule.number = u32::try_from(coming.len()).map_err(|_| Errno::ENOMEM)?;
        coming.push(Arc::new(rule));
        Ok(())
    }

    /// `pf_handle_getrule`: number `nr` of the active rules.
    ///
    /// # Errors
    ///
    /// `ENOENT` for an anchor there is not, `EINVAL` for a kind, `EBUSY`
    /// for a ticket not the active one's or a number past the last.
    pub(crate) fn rule(&mut self, which: Which<'_>, nr: u32) -> Result<Arc<Rule>, Errno> {
        let rules = self.rules.find(which.anchor).ok_or(Errno::ENOENT)?;
        let kind = Kind::of_action(which.action).ok_or(Errno::EINVAL)?;
        let p = &rules.sets[kind as usize];
        if p.set.active != which.ticket {
            return Err(Errno::EBUSY);
        }
        usize::try_from(nr)
            .ok()
            .and_then(|n| p.active.get(n))
            .cloned()
            .ok_or(Errno::EBUSY)
    }

    /// How many addresses the tables that `r` names hold, all ones for one
    /// that is not there (`pf_tbladdr_copyout`), and the interfaces it names
    /// have.
    pub(crate) fn held(&self, r: &Rule, v: &View) -> [u32; 2] {
        let [src, dst] = &r.tables;
        [(&r.set.src, src), (&r.set.dst, dst)]
            .map(|(e, t)| self.held_by(&e.address, t.as_ref(), r.set.family, v))
    }

    /// The same of one address, `a`, with its table.
    fn held_by(&self, a: &Address, t: Option<&Arc<Table>>, family: u8, v: &View) -> u32 {
        if a.kind == kind::DYNAMIC {
            return places::count(a, family, v);
        }
        let t = t.and_then(|t| self.tables.active(t));
        t.and_then(|t| u32::try_from(t.content.len()).ok())
            .unwrap_or(u32::MAX)
    }

    /// `pf_ioctl_get_addrs`: how many addresses rule `nr` has for `u`; its
    /// set's ticket is not looked at.
    ///
    /// # Errors
    ///
    /// `EBUSY` if there is no such rule.
    pub(crate) fn members(&mut self, which: Which<'_>, nr: u32, u: Use) -> Result<u32, Errno> {
        let (_, ticket) = self
            .info(which.anchor, which.action)
            .map_err(|_| Errno::EBUSY)?;
        let rule = self.rule(Which { ticket, ..which }, nr);
        let rule = rule.map_err(|_| Errno::EBUSY)?;
        let n = rule.pools[u as usize].members.len();
        Ok(u32::try_from(n).unwrap_or(u32::MAX))
    }

    /// `pf_ioctl_get_addr`: number `i` of them, with how many addresses it
    /// stands for.
    ///
    /// # Errors
    ///
    /// `EBUSY` if there is no such rule or address.
    pub(crate) fn member(
        &mut self,
        which: Which<'_>,
        nr: u32,
        (u, i): (Use, u32),
        v: &View,
    ) -> Result<Member, Errno> {
        let rule = self.rule(which, nr).map_err(|_| Errno::EBUSY)?;
        let i = usize::try_from(i).map_err(|_| Errno::EBUSY)?;
        let m = rule.pools[u as usize].members.get(i);
        let mut m = m.ok_or(Errno::EBUSY)?.clone();
        m.address.count = self.held_by(&m.address, m.table.as_ref(), m.family, v);
        Ok(m)
    }

    /// How many times rules in force or coming name each interface or group
    /// (`pfik_rulerefs`).
    pub(crate) fn interfaces(&self) -> BTreeMap<Vec<u8>, u32> {
        let mut all: BTreeMap<Vec<u8>, u32> = BTreeMap::new();
        let mut one = |n: &[u8]| {
            if !n.is_empty() {
                *all.entry(n.to_vec()).or_default() += 1;
            }
        };
        let ethernet = self.ethernet.0.values();
        for r in ethernet.flat_map(|a| a.active.iter().chain(&a.coming)) {
            one(r.set.interface.bytes());
            one(r.set.bridge_to.bytes());
        }
        let sets = self.rules.0.values().flat_map(|a| &a.sets);
        for r in sets.flat_map(|p| p.active.iter().chain(&p.coming)) {
            one(r.set.interface.bytes());
            one(r.set.received_on.bytes());
            let members = r.pools.iter().flat_map(|p| &p.members);
            members.clone().for_each(|m| one(m.interface.bytes()));
            let ends = [&r.set.src.address, &r.set.dst.address];
            for a in ends.into_iter().chain(members.map(|m| &m.address)) {
                if a.kind == kind::DYNAMIC {
                    one(match a.interface.bytes() {
                        b"self" => b"all",
                        n => n,
                    });
                }
            }
        }
        all
    }

    /// The rules in force, laid out for packets.
    fn laid_out(&self) -> Program {
        let into = self.rules.leads();
        let sets = core::array::from_fn(|k| {
            let of = |r: &Rules| {
                let rules = r.sets[k].active.iter();
                rules
                    .map(|r| (Arc::clone(r), into(r.call.as_ref())))
                    .collect()
            };
            self.rules.0.values().map(|r| of(r)).collect()
        });
        let last = |p: &Vec<u8>| p.rsplit(|b| *b == b'/').next().unwrap_or(&[]).into();
        let names = self.rules.0.keys().map(last).collect();
        let into = self.ethernet.leads();
        let of = |e: &Ethernet| {
            let rules = e.active.iter();
            rules
                .map(|r| (Arc::clone(r), into(r.call.as_ref())))
                .collect()
        };
        let ethernet = self.ethernet.0.values().map(|e| of(e)).collect();
        Program::new(sets, ethernet, &self.lingering, Arc::clone(&self.fallback)).named(names)
    }

    /// `DIOCXBEGIN`: opens each part and fills in its ticket. As there, one
    /// that fails leaves those before it open, for a later one to replace.
    ///
    /// # Errors
    ///
    /// `EINVAL` for an anchor that cannot be, `ENOMEM` for one of tables.
    pub(crate) fn begin(&mut self, all: &mut [Element], limits: AnchorLimits) -> Result<(), Errno> {
        for e in all {
            e.ticket = match e.part {
                Part::Rules(k) => {
                    let rules = self.rules.make(&e.anchor, limits.rules);
                    let p = &mut rules.ok_or(Errno::EINVAL)?.sets[k as usize];
                    let ticket = p.set.begin();
                    let old = core::mem::take(&mut p.coming);
                    self.released(old);
                    ticket
                }
                Part::Tables => {
                    self.tables_dropped(&e.anchor);
                    let rules = self.rules.make(&e.anchor, limits.rules);
                    rules.ok_or(Errno::ENOMEM)?.tables.begin()
                }
                Part::Ethernet => {
                    let made = self.ethernet.make(&e.anchor, limits.ethernet);
                    let made = made.ok_or(Errno::EINVAL)?;
                    let ticket = made.set.begin();
                    let old = core::mem::take(&mut made.coming);
                    self.frames_released(old);
                    ticket
                }
            };
        }
        Ok(())
    }

    /// The set `e` is about, if its ticket is the open one's.
    fn open(&mut self, e: &Element) -> Option<&mut Set> {
        let set = match e.part {
            Part::Rules(k) => &mut self.rules.find(&e.anchor)?.sets[k as usize].set,
            Part::Tables => &mut self.rules.find(&e.anchor)?.tables,
            Part::Ethernet => &mut self.ethernet.find(&e.anchor)?.set,
        };
        set.is_open(e.ticket).then_some(set)
    }

    fn prune(&mut self, e: &Element) {
        match e.part {
            Part::Ethernet => self.ethernet.prune(&e.anchor),
            _ => self.rules.prune(&e.anchor),
        }
    }

    /// `DIOCXROLLBACK`: what was begun is dropped. A ticket that is not the
    /// open one's has nothing to drop.
    ///
    /// # Errors
    ///
    /// `EINVAL` for Ethernet rules of an anchor there is not.
    pub(crate) fn roll_back(&mut self, all: &[Element]) -> Result<(), Errno> {
        for e in all {
            if let Some(set) = self.open(e) {
                set.open = false;
                if let Part::Rules(k) = e.part
                    && let Some(r) = self.rules.find(&e.anchor)
                {
                    let old = core::mem::take(&mut r.sets[k as usize].coming);
                    self.released(old);
                }
                if e.part == Part::Tables {
                    self.tables_dropped(&e.anchor);
                }
                if e.part == Part::Ethernet
                    && let Some(f) = self.ethernet.find(&e.anchor)
                {
                    let old = core::mem::take(&mut f.coming);
                    self.frames_released(old);
                }
                self.prune(e);
            } else if e.part == Part::Ethernet && self.ethernet.find(&e.anchor).is_none() {
                return Err(Errno::EINVAL);
            }
        }
        Ok(())
    }

    /// `DIOCXCOMMIT`: every part is in force, or, if one's ticket is not the
    /// open one's, none. With `keep`, a rule that was there before goes on
    /// counting; `merges` are [`Rulesets::merges`], run in
    /// the same turn. The sum over the main
    /// one's new rules, if it has any new set (`pf_setup_pfsync_matching`).
    ///
    /// # Errors
    ///
    /// `EBUSY` for such a ticket, `EINVAL` for an Ethernet one.
    pub(crate) fn commit(
        &mut self,
        all: &[Element],
        keep: bool,
        merges: &BTreeMap<Id, Merge>,
        now: u64,
    ) -> Result<Option<[u8; 16]>, Errno> {
        let mut sum = None;
        for e in all {
            if self.open(e).is_none() {
                return Err(match e.part {
                    Part::Ethernet => Errno::EINVAL,
                    _ => Errno::EBUSY,
                });
            }
        }
        for e in all {
            // Named twice in one transaction, it was committed the first
            // time.
            if self.open(e).is_none() {
                continue;
            }
            if let Part::Rules(k) = e.part
                && let Some(r) = self.rules.find(&e.anchor)
            {
                if relative(&e.anchor).is_empty() {
                    let mut h = Md5::new();
                    // All but `scrub`'s.
                    for r in r.sets[1..].iter().flat_map(|p| &p.coming) {
                        r.hash(&mut h);
                    }
                    sum = Some(h.finish());
                }
                let p = &mut r.sets[k as usize];
                let coming = core::mem::take(&mut p.coming);
                let old = core::mem::replace(&mut p.active, coming);
                if keep {
                    let by: BTreeMap<[u8; 16], &Arc<Rule>> =
                        old.iter().rev().map(|o| (o.digest, o)).collect();
                    for r in &p.active {
                        if let Some(o) = by.get(&r.digest) {
                            r.continue_from(o);
                        }
                    }
                }
                self.released(old);
            }
            if e.part == Part::Ethernet
                && let Some(f) = self.ethernet.find(&e.anchor)
            {
                let coming = core::mem::take(&mut f.coming);
                let old = core::mem::replace(&mut f.active, coming);
                self.frames_released(old);
            }
            if e.part == Part::Tables {
                self.tables_committed(&e.anchor, merges, now);
            }
            if let Some(set) = self.open(e) {
                set.commit();
            }
            self.prune(e);
        }
        self.program = Arc::new(self.laid_out());
        Ok(sum)
    }

    /// `pf_ioctl_getrules`: how many rules the active set has, and its
    /// ticket.
    ///
    /// # Errors
    ///
    /// `EINVAL` for an anchor or a kind there is not.
    pub(crate) fn info(&mut self, anchor: &[u8], action: u8) -> Result<(u32, u32), Errno> {
        let rules = self.rules.find(anchor).ok_or(Errno::EINVAL)?;
        let kind = Kind::of_action(action).ok_or(Errno::EINVAL)?;
        let p = &rules.sets[kind as usize];
        let nr = u32::try_from(p.active.len()).unwrap_or(u32::MAX);
        Ok((nr, p.set.active))
    }

    /// `pf_ioctl_get_rulesets`: how many anchors are in the one at `path`.
    ///
    /// # Errors
    ///
    /// `ENOENT` if there is no such one.
    pub(crate) fn count(&mut self, path: &[u8]) -> Result<u32, Errno> {
        self.rules.find(path).ok_or(Errno::ENOENT)?;
        let n = self.rules.children(relative(path)).count();
        Ok(u32::try_from(n).unwrap_or(u32::MAX))
    }

    /// `pf_ioctl_get_ruleset`: the name of number `nr` of them.
    ///
    /// # Errors
    ///
    /// `ENOENT` if there is no such one, `EBUSY` past the last.
    pub(crate) fn name(&mut self, path: &[u8], nr: u32) -> Result<Vec<u8>, Errno> {
        self.rules.find(path).ok_or(Errno::ENOENT)?;
        self.rules
            .children(relative(path))
            .nth(usize::try_from(nr).unwrap_or(usize::MAX))
            .map(<[u8]>::to_vec)
            .ok_or(Errno::EBUSY)
    }

    /// Ethernet rules that are gone, as [`Rulesets::released`].
    fn frames_released(&mut self, rules: Vec<Arc<frames::Rule>>) {
        for r in rules {
            if let Some(c) = &r.call {
                if let Some(a) = self.ethernet.find(&c.path) {
                    a.calls = a.calls.saturating_sub(1);
                }
                self.ethernet.prune(&c.path);
            }
            r.tables.iter().flatten().for_each(|t| self.detach(t));
        }
    }

    /// Whether `ticket` is that of the set in the making of the anchor at
    /// `path`, or of one around it: `pfctl` uses that of the outermost for
    /// all it loads. (FreeBSD's never count, so that all of them are 1.)
    fn frames_open(&mut self, path: &[u8], ticket: u64) -> bool {
        let path = normal(path);
        let ends = (0..path.len()).filter(|&i| i == 0 || path[i] == b'/');
        let mut around = ends.chain([path.len()]).map(|end| &path[..end]);
        around.any(|p| {
            let set = self.ethernet.find(p).map(|a| &a.set);
            set.is_some_and(|s| s.open && u64::from(s.ticket) == ticket)
        })
    }

    /// `DIOCADDETHRULE`: adds an Ethernet rule to the set in the making of
    /// the anchor at `path`.
    ///
    /// # Errors
    ///
    /// `EINVAL` for an anchor there is not or that cannot be called, `EBUSY`
    /// for a ticket of no open set or too many tags, `ENOMEM` for a table
    /// there cannot be.
    pub(crate) fn add_frames(
        &mut self,
        (path, ticket): (&[u8], u64),
        call: &[u8],
        set: frames::Settings,
        limits: AnchorLimits,
    ) -> Result<(), Errno> {
        if !self.ethernet.find(path).ok_or(Errno::EINVAL)?.set.open
            || !self.frames_open(path, ticket)
        {
            return Err(Errno::EBUSY);
        }
        let call = Call::of(call, relative(path))?;
        let mut tag = |name: &[u8]| match name {
            b"" => Ok(None),
            n => self.tags.get(n).map(Some),
        };
        let (gives, asks) = (tag(set.tag.bytes())?, tag(set.tagged.bytes())?);
        if let Some(c) = &call {
            let called = self.ethernet.make(&c.path, limits.ethernet);
            called.ok_or(Errno::EINVAL)?.calls += 1;
        }
        let mut rule = frames::Rule {
            set,
            call,
            tag: gives,
            tagged: asks,
            number: 0,
            tables: [None, None],
            did: Tally::default(),
        };
        for i in 0..rule.tables.len() {
            let a = &rule.set.hosts[i].address;
            if a.kind != kind::TABLE {
                continue;
            }
            match self.attach(path, a.table.bytes(), limits.rules, crate::now()) {
                Ok(t) => rule.tables[i] = Some(t),
                Err(e) => {
                    self.frames_released(alloc::vec![Arc::new(rule)]);
                    return Err(e);
                }
            }
        }
        let coming = &mut self.ethernet.find(path).ok_or(Errno::EINVAL)?.coming;
        rule.number = u32::try_from(coming.len()).map_err(|_| Errno::ENOMEM)?;
        coming.push(Arc::new(rule));
        Ok(())
    }

    /// `DIOCGETETHRULE`: number `nr` of the Ethernet rules in force in the
    /// anchor at `path`, and how many addresses its tables hold, if they are
    /// there.
    ///
    /// # Errors
    ///
    /// `ENOENT` for an anchor or a rule there is not, `EBUSY` for a ticket
    /// not the active one's.
    pub(crate) fn frames(
        &mut self,
        (path, ticket): (&[u8], u64),
        nr: u64,
    ) -> Result<(Arc<frames::Rule>, [Option<usize>; 2]), Errno> {
        let anchor = self.ethernet.find(path).ok_or(Errno::ENOENT)?;
        if u64::from(anchor.set.active) != ticket {
            return Err(Errno::EBUSY);
        }
        let nr = usize::try_from(nr).map_err(|_| Errno::ENOENT)?;
        let r = Arc::clone(anchor.active.get(nr).ok_or(Errno::ENOENT)?);
        let held = [0, 1].map(|i| {
            let t = self.tables.active(r.tables[i].as_ref()?)?;
            Some(t.content.len())
        });
        Ok((r, held))
    }

    /// The ticket of an anchor's active Ethernet rules, and how many there
    /// are.
    ///
    /// # Errors
    ///
    /// `ENOENT` if there is no such anchor.
    pub(crate) fn ethernet_info(&mut self, path: &[u8]) -> Result<(u32, usize), Errno> {
        let a = self.ethernet.find(path).ok_or(Errno::ENOENT)?;
        Ok((a.set.active, a.active.len()))
    }

    /// As [`Rulesets::count`], of anchors with Ethernet rules.
    ///
    /// # Errors
    ///
    /// `ENOENT` if there is no such one.
    pub(crate) fn ethernet_count(&mut self, path: &[u8]) -> Result<usize, Errno> {
        self.ethernet.find(path).ok_or(Errno::ENOENT)?;
        Ok(self.ethernet.children(relative(path)).count())
    }

    /// As [`Rulesets::name`], of anchors with Ethernet rules.
    ///
    /// # Errors
    ///
    /// `ENOENT` if there is no such one, `EBUSY` past the last.
    pub(crate) fn ethernet_name(&mut self, path: &[u8], nr: u64) -> Result<Vec<u8>, Errno> {
        self.ethernet.find(path).ok_or(Errno::ENOENT)?;
        self.ethernet
            .children(relative(path))
            .nth(usize::try_from(nr).unwrap_or(usize::MAX))
            .map(<[u8]>::to_vec)
            .ok_or(Errno::EBUSY)
    }

    /// Whether there is an anchor at `path`.
    pub(crate) fn has(&mut self, path: &[u8]) -> bool {
        self.rules.find(path).is_some()
    }
}
