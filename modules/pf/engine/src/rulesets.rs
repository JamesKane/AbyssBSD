// SPDX-License-Identifier: BSD-2-Clause
//! The rule sets and their transactions: a tree of anchors by path, each
//! with a set for every kind of rule. A change begins on an inactive set
//! under a ticket, and the commit of all its parts puts them in force at
//! once or not at all.
//!
//! The sets hold no rules yet (docs/PF.md, stage F2).
//!
//! Behavior reference: sys/netpfil/pf/pf_ruleset.c, pf_ioctl.c
//! (`pf_begin_rules`, `pf_commit_rules`, `pf_begin_eth`, `DIOCXCOMMIT`),
//! pf_table.c (`pfr_ina_begin`).

use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use abi::errno::Errno;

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

const KINDS: usize = Kind::Rdr as usize + 1;

impl Kind {
    /// `pf_get_ruleset_number`: the set a rule of `action` is in.
    pub(crate) fn of_action(action: u8) -> Option<Self> {
        Some(match action {
            // `PF_PASS`, `PF_DROP`, `PF_MATCH`.
            0 | 1 | 12 => Self::Filter,
            2 | 3 => Self::Scrub,
            4 | 5 => Self::Nat,
            6 | 7 => Self::Binat,
            8 | 9 => Self::Rdr,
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

/// One set, active and in the making.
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

/// The sets of an anchor (`struct pf_kruleset`).
#[derive(Clone, Copy, Debug, Default)]
struct Rules {
    sets: [Set; KINDS],
    tables: Set,
}

/// Something every anchor has one of.
trait Node: Default {
    /// Whether the anchor may go when it has no children.
    fn is_empty(&self) -> bool;
}

impl Node for Rules {
    fn is_empty(&self) -> bool {
        self.sets.iter().all(Set::idle) && self.tables.idle()
    }
}

/// An anchor's Ethernet rules (`struct pf_keth_ruleset`).
impl Node for Set {
    fn is_empty(&self) -> bool {
        self.idle()
    }
}

/// Anchors by path, `a/b/c`; the main one's, which is always there, is
/// empty.
#[derive(Debug)]
struct Tree<T>(BTreeMap<Vec<u8>, T>);

/// `path` without the slashes before it.
fn relative(path: &[u8]) -> &[u8] {
    let at = path.iter().position(|&c| c != b'/').unwrap_or(path.len());
    &path[at..]
}

impl<T: Node> Tree<T> {
    fn new() -> Self {
        Self(BTreeMap::from([(Vec::new(), T::default())]))
    }

    /// `pf_find_kruleset`.
    fn find(&mut self, path: &[u8]) -> Option<&mut T> {
        self.0.get_mut(relative(path))
    }

    /// `pf_find_or_create_kruleset`: with the anchors above it, no more than
    /// `limit` in all.
    fn make(&mut self, path: &[u8], limit: u32) -> Option<&mut T> {
        let path = relative(path);
        // One slash at the end is let go.
        let path = path.strip_suffix(b"/").unwrap_or(path);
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
                    self.0.insert(path[..end].to_vec(), T::default());
                    made.push(&path[..end]);
                }
                start = end + 1;
            }
        }
        self.0.get_mut(path)
    }

    /// `pf_remove_if_empty_kruleset`: the anchor at `path` goes if there is
    /// nothing in it or below it, and then those above it likewise.
    fn prune(&mut self, path: &[u8]) {
        let mut path = relative(path);
        while !path.is_empty()
            && self.0.get(path).is_some_and(Node::is_empty)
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
}

/// A network stack's rule sets.
#[derive(Debug)]
pub(crate) struct Rulesets {
    rules: Tree<Rules>,
    ethernet: Tree<Set>,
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
        }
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
                Part::Rules(k) => self
                    .rules
                    .make(&e.anchor, limits.rules)
                    .ok_or(Errno::EINVAL)?
                    .sets[k as usize]
                    .begin(),
                Part::Tables => self
                    .rules
                    .make(&e.anchor, limits.rules)
                    .ok_or(Errno::ENOMEM)?
                    .tables
                    .begin(),
                Part::Ethernet => self
                    .ethernet
                    .make(&e.anchor, limits.ethernet)
                    .ok_or(Errno::EINVAL)?
                    .begin(),
            };
        }
        Ok(())
    }

    /// The set `e` is about, if its ticket is the open one's.
    fn open(&mut self, e: &Element) -> Option<&mut Set> {
        let set = match e.part {
            Part::Rules(k) => &mut self.rules.find(&e.anchor)?.sets[k as usize],
            Part::Tables => &mut self.rules.find(&e.anchor)?.tables,
            Part::Ethernet => self.ethernet.find(&e.anchor)?,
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
                self.prune(e);
            } else if e.part == Part::Ethernet && self.ethernet.find(&e.anchor).is_none() {
                return Err(Errno::EINVAL);
            }
        }
        Ok(())
    }

    /// `DIOCXCOMMIT`: every part is in force, or, if one's ticket is not the
    /// open one's, none.
    ///
    /// # Errors
    ///
    /// `EBUSY` for such a ticket, `EINVAL` for an Ethernet one.
    pub(crate) fn commit(&mut self, all: &[Element]) -> Result<(), Errno> {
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
            if let Some(set) = self.open(e) {
                set.commit();
                self.prune(e);
            }
        }
        Ok(())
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
        Ok((0, rules.sets[kind as usize].active))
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

    /// The ticket of an anchor's active Ethernet rules.
    ///
    /// # Errors
    ///
    /// `ENOENT` if there is no such anchor.
    pub(crate) fn ethernet_ticket(&mut self, path: &[u8]) -> Result<u32, Errno> {
        Ok(self.ethernet.find(path).ok_or(Errno::ENOENT)?.active)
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
