// SPDX-License-Identifier: BSD-2-Clause
//! The rules in force, laid out for packets, and what they say of one.
//!
//! A commit makes a whole new [`Program`]: every filter set the main one
//! reaches, with the anchors it calls found already and the skip steps
//! worked out. Packets read it, with what the tables hold, in one [`World`],
//! inside the network epoch and with no lock.
//!
//! Behavior reference: sys/netpfil/pf/pf.c (`pf_match_rule`,
//! `pf_step_into_anchor`, `pf_calc_skip_steps`, `pf_match_addr`).

use alloc::sync::Arc;
use alloc::vec::Vec;

use net::view::IfView;

use crate::packet::{Described, Head, proto};
use crate::rule::{Address, End, INET, Rule, action, flag, kind, op};
use crate::tables::{InUse, Table, Tables};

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

/// The filter sets, the main one first.
#[derive(Debug, Default)]
pub(crate) struct Program {
    sets: Vec<Vec<Step>>,
    /// Every table a rule names, by its place in memory.
    tables: Vec<Arc<Table>>,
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

    /// What the rules say of `p`; `None` if they cannot be followed.
    pub(crate) fn ask(
        &self,
        p: &Described,
        on: &IfView,
        received: Option<&IfView>,
        random: fn() -> u32,
    ) -> Option<Verdict<'_>> {
        let mut w = Walk {
            world: self,
            p,
            on,
            received,
            random,
            anchor: None,
            status: Status::Ok,
            found: Verdict {
                rule: None,
                anchor: None,
                matched: Vec::new(),
            },
        };
        (w.set(0, 0) != Status::Fail).then_some(w.found)
    }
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
    p: &'a Described,
    /// Where it is, and where it came in.
    on: &'a IfView,
    received: Option<&'a IfView>,
    random: fn() -> u32,
    anchor: Option<&'p Arc<Rule>>,
    status: Status,
    found: Verdict<'p>,
}

impl Program {
    /// Lays out `sets`: the rules of each with where they lead. The tables
    /// of `old` rules, which only have states left, count for those.
    pub(crate) fn new(sets: Vec<Vec<(Arc<Rule>, Into)>>, old: &[Arc<Rule>]) -> Self {
        let rules = sets.iter().flatten().map(|(r, _)| r);
        let mut tables: Vec<Arc<Table>> = rules
            .chain(old)
            .flat_map(|r| r.tables.iter().flatten())
            .cloned()
            .collect();
        tables.sort_unstable_by_key(Arc::as_ptr);
        tables.dedup_by(|a, b| Arc::ptr_eq(a, b));
        Self {
            sets: sets.into_iter().map(|s| steps(s, &tables)).collect(),
            tables,
        }
    }

    /// The same with no skip steps, to compare with.
    #[cfg(test)]
    pub(crate) fn plain(mut self) -> Self {
        for s in &mut self.sets {
            for (i, s) in s.iter_mut().enumerate() {
                s.skip = [i + 1; SAMES];
            }
        }
        self
    }

    /// Whether every packet passes unseen.
    pub(crate) fn is_empty(&self) -> bool {
        self.sets.first().is_none_or(Vec::is_empty)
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
    /// `pf_match_rule`: goes through set number `set`.
    fn set(&mut self, set: usize, depth: usize) -> Status {
        let world = self.world;
        let Some(steps) = world.program.sets.get(set) else {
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
            if matches!(s.into, Into::Nowhere) {
                if r.set.action == action::MATCH {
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

    /// Whether the packet is one rule `s`, number `i`, is about; if not,
    /// which rule to look at next.
    fn matches(&self, s: &Step, i: usize) -> Result<(), usize> {
        let (r, p) = (&s.rule.set, self.p);
        let to = |same: Same| s.skip[same as usize];
        let need = |ok: bool, next: usize| if ok { Ok(()) } else { Err(next) };
        need(
            is_interface(r.interface.bytes(), self.on) == (r.not_interface == 0),
            to(Same::Interface),
        )?;
        // `PF_IN` 1, `PF_OUT` 2, either 0.
        need(
            r.direction == 0 || (r.direction == 2) == p.out,
            to(Same::Direction),
        )?;
        need(r.family == 0 || r.family == p.family, to(Same::Family))?;
        need(r.proto == 0 || r.proto == p.proto, to(Same::Proto))?;
        let end = |i: usize, e: &End, a: &[u8; 16]| {
            let there = match e.address.kind {
                kind::TABLE => self.world.has(s.tables[i], a, p.family),
                _ => has(&e.address, a, p.family),
            };
            there == (e.not == 0)
        };
        need(end(0, &r.src, &p.src), to(Same::Src))?;
        need(end(1, &r.dst, &p.dst), to(Same::Dst))?;
        let next = i + 1;
        match p.head {
            Head::Fragment => need(
                r.src.op == 0
                    && r.dst.op == 0
                    && (r.tcp_flag_set == 0 || p.proto != proto::TCP)
                    && r.icmp_type == 0
                    && r.icmp_code == 0,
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
        need(r.tos == 0 || r.tos == p.tos, next)?;
        need(r.probability == 0 || r.probability > (self.random)(), next)?;
        need(
            r.received_on.is_empty()
                || self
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

/// `pfi_kkif_match`: whether `name`, of an interface, a group or `any`, or
/// none at all, means `i`.
fn is_interface(name: &[u8], i: &IfView) -> bool {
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

/// `pf_match_port`.
pub(crate) fn has_port(e: &End, port: u16) -> bool {
    let [a, b] = e.ports.map(u16::from_be);
    match e.op {
        0 => true,
        op::IRG => port > a && port < b,
        op::XRG => port < a || port > b,
        op::RRG => port >= a && port <= b,
        op::EQ => port == a,
        op::NE => port != a,
        op::LT => port < a,
        op::LE => port <= a,
        op::GT => port > a,
        op::GE => port >= a,
        _ => false,
    }
}
