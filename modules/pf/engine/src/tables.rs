// SPDX-License-Identifier: BSD-2-Clause
//! Tables: named sets of networks that rules refer to, changed by themselves
//! or with the rules in a transaction.
//!
//! What a table holds is a [`Content`], whose copies share all they have.
//! Packets read those of the tables in use beside the rules, in one piece
//! published at once (`eval::World`), so none sees new rules with old tables.
//! The rule sets' lock masks interrupts, so what goes through many addresses
//! does it on a copy without the lock, and what it made is taken only if the
//! table is still as it was ([`Rulesets::swap`]).
//!
//! Behavior reference: sys/netpfil/pf/pf_table.c.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};

use abi::errno::Errno;
use sync::PerCpuStats;

use crate::places::Net;
use crate::prefixes::{Prefix, Prefixes};
use crate::rule::{INET, INET6};
use crate::rulesets::{Element, PATH, Part, Rulesets, normal};

/// `PF_TABLE_NAME_SIZE`.
pub(crate) const NAME: usize = 32;

/// `PF_RESERVED_ANCHOR`: the filter's own tables, which nobody else changes.
pub(crate) const RESERVED: &[u8] = b"_pf";

/// `PFR_TFLAG_*`.
pub(crate) mod tflag {
    pub(crate) const PERSIST: u32 = 0x1;
    pub(crate) const CONST: u32 = 0x2;
    pub(crate) const ACTIVE: u32 = 0x4;
    pub(crate) const INACTIVE: u32 = 0x8;
    pub(crate) const REFERENCED: u32 = 0x10;
    pub(crate) const REFERENCED_BELOW: u32 = 0x20;
    pub(crate) const COUNTERS: u32 = 0x40;
    /// What a user may set.
    pub(crate) const USER: u32 = PERSIST | CONST | COUNTERS;
    /// What keeps a table there.
    pub(crate) const HELD: u32 = ACTIVE | INACTIVE | REFERENCED | REFERENCED_BELOW;
}

/// `PFR_FLAG_*`: how a request is to be done.
pub(crate) mod how {
    pub(crate) const DUMMY: u32 = 0x2;
    pub(crate) const FEEDBACK: u32 = 0x4;
    pub(crate) const ADDRESSES: u32 = 0x10;
    pub(crate) const REPLACE: u32 = 0x20;
    pub(crate) const EVERYWHERE: u32 = 0x40;
    /// Those a request is refused for if it does not know them.
    pub(crate) const ALL: u32 = 0x7f;
}

/// `PFR_FB_*`: what became of an address in a request.
pub(crate) mod fate {
    pub(crate) const NONE: u8 = 0;
    pub(crate) const MATCH: u8 = 1;
    pub(crate) const ADDED: u8 = 2;
    pub(crate) const DELETED: u8 = 3;
    pub(crate) const CHANGED: u8 = 4;
    pub(crate) const CLEARED: u8 = 5;
    pub(crate) const DUPLICATE: u8 = 6;
    pub(crate) const NOT_MATCH: u8 = 7;
    pub(crate) const CONFLICT: u8 = 8;
    pub(crate) const NOT_COUNTED: u8 = 9;
}

/// The bytes of `struct pfr_addr`.
pub(crate) const ADDRESS: usize = 20;

/// An address in a request (`struct pfr_addr`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Address {
    pub(crate) prefix: Prefix,
    pub(crate) family: u8,
    pub(crate) not: bool,
    pub(crate) fate: u8,
}

impl Address {
    /// `pfr_validate_addr`.
    ///
    /// # Errors
    ///
    /// `EINVAL` for a family or a length there is not, an address with bits
    /// past its network's, or marks where none belong.
    pub(crate) fn read(b: &[u8; ADDRESS]) -> Result<Self, Errno> {
        let mut addr = [0; 16];
        addr.copy_from_slice(&b[..16]);
        let most = match b[16] {
            INET => 32,
            INET6 => 128,
            _ => return Err(Errno::EINVAL),
        };
        let prefix = Prefix::new(addr, b[17].min(128));
        if b[17] > most || prefix.addr != addr || b[18] > 1 || b[19] != fate::NONE {
            return Err(Errno::EINVAL);
        }
        Ok(Self {
            prefix,
            family: b[16],
            not: b[18] == 1,
            fate: fate::NONE,
        })
    }

    pub(crate) fn bytes(&self) -> [u8; ADDRESS] {
        let mut b = [0; ADDRESS];
        b[..16].copy_from_slice(&self.prefix.addr);
        b[16..].copy_from_slice(&[self.family, self.prefix.bits, u8::from(self.not), self.fate]);
        b
    }

    fn is_host(&self) -> bool {
        self.prefix.bits == if self.family == INET { 32 } else { 128 }
    }
}

/// One network in a table (`struct pfr_kentry`).
#[derive(Debug)]
pub(crate) struct Entry {
    /// It is an exception: what it holds is not in the table.
    pub(crate) not: bool,
    /// Packets by way and whether they passed, then bytes; counted only if
    /// the table says so.
    counts: [AtomicU64; 8],
    /// Since when, by the time of day.
    since: AtomicU64,
}

impl Entry {
    fn new(not: bool, now: u64) -> Arc<Self> {
        Arc::new(Self {
            not,
            counts: [const { AtomicU64::new(0) }; 8],
            since: AtomicU64::new(now),
        })
    }

    // Relaxed throughout: counts, for display.

    fn zero(&self) {
        for c in &self.counts {
            c.store(0, Ordering::Relaxed);
        }
    }

    /// `pfr_clstats_kentries`.
    fn clear(&self, now: u64) {
        self.zero();
        self.since.store(now, Ordering::Relaxed);
    }
}

/// What a table holds, by family.
#[derive(Clone, Debug, Default)]
pub(crate) struct Content {
    four: Prefixes<Entry>,
    six: Prefixes<Entry>,
}

impl Content {
    fn of(&self, family: u8) -> &Prefixes<Entry> {
        if family == INET {
            &self.four
        } else {
            &self.six
        }
    }

    fn of_mut(&mut self, family: u8) -> &mut Prefixes<Entry> {
        if family == INET {
            &mut self.four
        } else {
            &mut self.six
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.four.len() + self.six.len()
    }

    /// The narrowest network that holds `a`.
    pub(crate) fn find(&self, a: &[u8; 16], family: u8) -> Option<(&Prefix, &Arc<Entry>)> {
        self.of(family).of(a)
    }

    /// Number `i` of `family`'s networks, exceptions not counted
    /// (`pfr_kentry_byidx`).
    pub(crate) fn nth(&self, i: usize, family: u8) -> Option<Net> {
        let mut left = i;
        self.of(family).first(|p, e| {
            if e.not {
                return None;
            }
            if left != 0 {
                left -= 1;
                return None;
            }
            Some(Net {
                addr: p.addr,
                bits: p.bits,
                family,
            })
        })
    }

    fn get(&self, a: &Address) -> Option<&Arc<Entry>> {
        self.of(a.family).get(&a.prefix)
    }

    fn put(&mut self, a: &Address, e: Arc<Entry>) {
        self.of_mut(a.family).insert(a.prefix, e);
    }

    /// Calls `f` with each, IPv4's first.
    fn each(&self, mut f: impl FnMut(Address, &Arc<Entry>)) {
        for family in [INET, INET6] {
            self.of(family).each(|p, e| {
                let a = Address {
                    prefix: *p,
                    family,
                    not: e.not,
                    fate: fate::NONE,
                };
                f(a, e);
            });
        }
    }

    /// One of `addrs`, the first of those given twice.
    pub(crate) fn of_list(addrs: &[Address], now: u64) -> Self {
        let mut c = Self::default();
        for a in addrs {
            if c.get(a).is_none() {
                c.put(a, Entry::new(a.not, now));
            }
        }
        c
    }

    /// `pfr_add_addrs`: this with `addrs`, each marked with what became of
    /// it, and how many are new.
    pub(crate) fn with(&self, addrs: &mut [Address], now: u64) -> (Self, usize) {
        let mut next = self.clone();
        let mut n = 0;
        for a in addrs {
            a.fate = match (self.get(a), next.get(a)) {
                (Some(e), _) if e.not != a.not => fate::CONFLICT,
                (Some(_), _) => fate::NONE,
                (None, Some(_)) => fate::DUPLICATE,
                (None, None) => {
                    next.put(a, Entry::new(a.not, now));
                    n += 1;
                    fate::ADDED
                }
            };
        }
        (next, n)
    }

    /// `pfr_del_addrs`: this without `addrs`, likewise.
    pub(crate) fn without(&self, addrs: &mut [Address]) -> (Self, usize) {
        let mut next = self.clone();
        let mut n = 0;
        for a in addrs {
            a.fate = match (self.get(a), next.get(a)) {
                (None, _) => fate::NONE,
                (Some(e), _) if e.not != a.not => fate::CONFLICT,
                (Some(_), None) => fate::DUPLICATE,
                (Some(_), Some(_)) => {
                    next.of_mut(a.family).remove(&a.prefix);
                    n += 1;
                    fate::DELETED
                }
            };
        }
        (next, n)
    }

    /// `pfr_set_addrs`: `addrs` in place of this, and what was here and is
    /// not among them.
    pub(crate) fn replaced(
        &self,
        addrs: &mut [Address],
        now: u64,
    ) -> (Self, Changed, Vec<Address>) {
        let mut next = Self::default();
        let mut c = Changed::default();
        for a in addrs {
            a.fate = match (self.get(a), next.get(a)) {
                (_, Some(_)) => fate::DUPLICATE,
                (Some(e), None) if e.not == a.not => {
                    next.put(a, Arc::clone(e));
                    fate::NONE
                }
                (Some(_), None) => {
                    next.put(a, Entry::new(a.not, now));
                    c.changed += 1;
                    fate::CHANGED
                }
                (None, None) => {
                    next.put(a, Entry::new(a.not, now));
                    c.added += 1;
                    fate::ADDED
                }
            };
        }
        let mut gone = Vec::new();
        self.each(|mut a, _| {
            if next.get(&a).is_none() {
                a.fate = fate::DELETED;
                gone.push(a);
            }
        });
        c.deleted = gone.len();
        // As `pfctl` shows them.
        gone.reverse();
        (next, c, gone)
    }

    /// `pfr_tst_addrs`: marks each host with whether it is in: how many are.
    /// With `replace` each becomes the network it is by.
    ///
    /// # Errors
    ///
    /// `EINVAL` for a network.
    pub(crate) fn test(&self, addrs: &mut [Address], replace: bool) -> Result<usize, Errno> {
        let mut n = 0;
        for a in addrs {
            if !a.is_host() {
                return Err(Errno::EINVAL);
            }
            let found = self.find(&a.prefix.addr, a.family);
            let fate = match found {
                None => fate::NONE,
                Some((_, e)) if e.not => fate::NOT_MATCH,
                Some(_) => {
                    n += 1;
                    fate::MATCH
                }
            };
            if replace {
                (a.prefix, a.family, a.not) = match found {
                    Some((p, e)) => (*p, a.family, e.not),
                    None => (Prefix::new([0; 16], 0), 0, false),
                };
            }
            a.fate = fate;
        }
        Ok(n)
    }

    /// `pfr_get_addrs` and `pfr_get_astats`: each with its counts, if they
    /// are `counted`, and since when.
    pub(crate) fn told(&self, counted: bool) -> Vec<(Address, [u64; 9])> {
        let mut all = Vec::with_capacity(self.len());
        self.each(|mut a, e| {
            let mut c = [0; 9];
            if counted {
                for (c, n) in c.iter_mut().zip(&e.counts) {
                    *c = n.load(Ordering::Relaxed);
                }
            } else {
                a.fate = fate::NOT_COUNTED;
            }
            c[8] = e.since.load(Ordering::Relaxed);
            all.push((a, c));
        });
        all
    }

    /// `pfr_clr_astats`: clears the counts of these unless it is a `trial`:
    /// how many there are, one given twice being one.
    pub(crate) fn clear_some(&self, addrs: &mut [Address], trial: bool, now: u64) -> usize {
        let mut seen = BTreeSet::new();
        for a in addrs {
            a.fate = fate::NONE;
            if let Some(e) = self.get(a) {
                a.fate = fate::CLEARED;
                if seen.insert((a.family, a.prefix)) && !trial {
                    e.clear(now);
                }
            }
        }
        seen.len()
    }

    /// Clears every count.
    pub(crate) fn clear(&self, now: u64) {
        self.each(|_, e| e.clear(now));
    }

    /// The same, but not since when.
    pub(crate) fn zero(&self) {
        self.each(|_, e| e.zero());
    }

    /// This, going on with what `old` has of the same (`pfr_commit_ktable`).
    fn continuing(&self, old: &Self) -> Self {
        let mut next = self.clone();
        self.each(|a, e| {
            if let Some(o) = old.get(&a)
                && o.not == e.not
            {
                next.put(&a, Arc::clone(o));
            }
        });
        next
    }
}

/// Places in a table's counts: packets by way (in, out) and what was decided
/// (blocked, passed, passed though the table does not say so), then bytes,
/// then how often an address was in it and was not.
const BYTES: usize = 6;
const FOUND: usize = 12;
const MISSED: usize = 13;

/// A table, as rules hold it.
#[derive(Debug)]
pub(crate) struct Table {
    pub(crate) name: Vec<u8>,
    pub(crate) anchor: Vec<u8>,
    /// The main one's of its name, which stands in for it while it holds
    /// nothing (`pfrkt_root`).
    pub(crate) root: Option<Arc<Table>>,
    counts: PerCpuStats<14>,
    since: AtomicU64,
}

impl Table {
    fn new(id: &Id, root: Option<Arc<Self>>, now: u64) -> Arc<Self> {
        Arc::new(Self {
            name: id.name.clone(),
            anchor: id.anchor.clone(),
            root,
            counts: PerCpuStats::new(),
            since: AtomicU64::new(now),
        })
    }

    pub(crate) fn id(&self) -> Id {
        Id {
            name: self.name.clone(),
            anchor: self.anchor.clone(),
        }
    }

    /// An address was looked up in it (`pfr_match_addr`).
    pub(crate) fn asked(&self, found: bool) {
        self.counts.add(if found { FOUND } else { MISSED }, 1);
    }

    /// `pfr_update_stats`: a packet of `len` bytes went by a rule that names
    /// it, `not` or as it is, for an address that has `entry`; the entry
    /// counts too if `counted`.
    pub(crate) fn used(
        &self,
        (entry, counted): (Option<&Arc<Entry>>, bool),
        not: bool,
        (out, pass): (bool, bool),
        len: u32,
    ) {
        let within = entry.is_some_and(|e| !e.not);
        let way = usize::from(out);
        let op = if within == not { 2 } else { usize::from(pass) };
        let len = u64::from(len);
        self.counts.add(way * 3 + op, 1);
        self.counts.add(BYTES + way * 3 + op, len);
        if op != 2
            && counted
            && let Some(e) = entry
        {
            // Relaxed: counts, for display.
            e.counts[way * 2 + op].fetch_add(1, Ordering::Relaxed);
            e.counts[4 + way * 2 + op].fetch_add(len, Ordering::Relaxed);
        }
    }

    fn clear(&self, now: u64) {
        self.counts.clear();
        self.since.store(now, Ordering::Relaxed);
    }
}

/// What a table is found by; in the order they are listed.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Id {
    pub(crate) name: Vec<u8>,
    pub(crate) anchor: Vec<u8>,
}

impl Id {
    /// `pfr_validate_table` and `pfr_fix_anchor`.
    ///
    /// # Errors
    ///
    /// `EINVAL` for no name, or the filter's own anchor if `user`'s.
    pub(crate) fn new(anchor: &[u8], name: &[u8], user: bool) -> Result<Self, Errno> {
        let anchor = normal(anchor);
        if name.is_empty() || name.len() >= NAME || anchor.len() >= PATH {
            return Err(Errno::EINVAL);
        }
        if user && anchor == RESERVED {
            return Err(Errno::EINVAL);
        }
        Ok(Self {
            name: name.to_vec(),
            anchor: anchor.to_vec(),
        })
    }

    /// The main one of its name.
    pub(crate) fn main(&self) -> Self {
        Self {
            name: self.name.clone(),
            anchor: Vec::new(),
        }
    }
}

/// What a transaction is to put in a table's place (`pfrkt_shadow`).
#[derive(Clone, Debug)]
struct Coming {
    flags: u32,
    /// None if it only names the table: what is there stays.
    content: Option<Content>,
}

/// A table and what is kept of it (`struct pfr_ktable`).
#[derive(Debug)]
pub(crate) struct Kept {
    pub(crate) table: Arc<Table>,
    pub(crate) flags: u32,
    pub(crate) content: Content,
    coming: Option<Coming>,
    /// How many rules, and tables of its name in anchors, refer to it.
    rules: usize,
    below: usize,
}

/// Every table.
#[derive(Debug, Default)]
pub(crate) struct Tables {
    all: BTreeMap<Id, Kept>,
    /// What tables no longer hold, to be dropped without the lock.
    pub(crate) gone: Vec<Content>,
    /// What begins to be counted, to be set to 0 without the lock.
    pub(crate) fresh: Vec<Content>,
}

/// A table in use: what stands for the one a rule names.
#[derive(Clone, Debug)]
pub(crate) struct InUse {
    pub(crate) table: Arc<Table>,
    pub(crate) content: Content,
    pub(crate) counted: bool,
}

/// What a commit is to put in a table's place, with what goes on counting.
#[derive(Debug)]
pub(crate) struct Merge {
    old: Content,
    coming: Content,
    merged: Option<Content>,
}

impl Merge {
    /// To be done without the lock.
    pub(crate) fn run(&mut self) {
        self.merged = Some(self.coming.continuing(&self.old));
    }
}

/// What a table is told by (`struct pfr_tstats`).
#[derive(Debug)]
pub(crate) struct Told {
    pub(crate) id: Id,
    pub(crate) flags: u32,
    /// In [`Table`]'s order.
    pub(crate) counts: [u64; 14],
    pub(crate) since: u64,
    pub(crate) len: usize,
    pub(crate) used: [usize; 2],
}

/// How many addresses a request changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Changed {
    pub(crate) added: usize,
    pub(crate) deleted: usize,
    pub(crate) changed: usize,
}

/// `ACCEPT_FLAGS`.
pub(crate) fn accept(flags: u32, known: u32) -> Result<(), Errno> {
    if flags & how::ALL & !known != 0 {
        return Err(Errno::EINVAL);
    }
    Ok(())
}

impl Tables {
    /// What stands for `t` now (`pfr_ktable_select_active`).
    pub(crate) fn active(&self, t: &Table) -> Option<InUse> {
        let of = |t: &Table| {
            let k = self.all.get(&t.id())?;
            (k.flags & tflag::ACTIVE != 0).then(|| InUse {
                table: Arc::clone(&k.table),
                content: k.content.clone(),
                counted: k.flags & tflag::COUNTERS != 0,
            })
        };
        of(t).or_else(|| of(t.root.as_ref()?))
    }

    /// Whether `more` entries still fit under `limit`, 0 for none.
    pub(crate) fn room(&self, more: usize, limit: u32) -> Result<(), Errno> {
        if more == 0 {
            return Ok(());
        }
        let coming = |k: &Kept| Some(k.coming.as_ref()?.content.as_ref()?.len());
        let all = self.all.values();
        let there: usize = all.map(|k| k.content.len() + coming(k).unwrap_or(0)).sum();
        let limit = usize::try_from(limit).unwrap_or(usize::MAX);
        if limit != 0 && there.saturating_add(more) > limit {
            return Err(Errno::ENOMEM);
        }
        Ok(())
    }

    /// The table `id`, to look into.
    ///
    /// # Errors
    ///
    /// `ESRCH` without it.
    pub(crate) fn look(&self, id: &Id) -> Result<InUse, Errno> {
        let k = self.all.get(id).filter(|k| k.flags & tflag::ACTIVE != 0);
        let k = k.ok_or(Errno::ESRCH)?;
        Ok(InUse {
            table: Arc::clone(&k.table),
            content: k.content.clone(),
            counted: k.flags & tflag::COUNTERS != 0,
        })
    }

    /// The table `id`, whose addresses may be changed.
    fn open_mut(&mut self, id: &Id) -> Result<&mut Kept, Errno> {
        let k = self.all.get_mut(id);
        let k = k.filter(|k| k.flags & tflag::ACTIVE != 0);
        let k = k.ok_or(Errno::ESRCH)?;
        if k.flags & tflag::CONST != 0 {
            return Err(Errno::EPERM);
        }
        Ok(k)
    }

    /// What it holds, to change a copy of.
    ///
    /// # Errors
    ///
    /// `ESRCH` without it, `EPERM` if it is `const`.
    pub(crate) fn open(&mut self, id: &Id) -> Result<Content, Errno> {
        self.open_mut(id).map(|k| k.content.clone())
    }
}

impl Rulesets {
    /// `pfr_create_ktable` and `pfr_insert_ktable`: with the main one of its
    /// name, for one in an anchor.
    fn create(&mut self, id: &Id, limit: u32, now: u64) -> Result<(), Errno> {
        self.hold_anchor(&id.anchor, limit)?;
        let root = if id.anchor.is_empty() {
            None
        } else {
            let main = id.main();
            // The main one's anchor is always there: this cannot fail.
            if !self.tables.all.contains_key(&main) {
                self.create(&main, limit, 0)?;
            }
            let k = self.tables.all.get_mut(&main).ok_or(Errno::ENOMEM)?;
            k.below += 1;
            k.flags |= tflag::REFERENCED_BELOW;
            Some(Arc::clone(&k.table))
        };
        let kept = Kept {
            table: Table::new(id, root, now),
            flags: 0,
            content: Content::default(),
            coming: None,
            rules: 0,
            below: 0,
        };
        self.tables.all.insert(id.clone(), kept);
        Ok(())
    }

    /// `pfr_setflags_ktable`: a table that nothing holds goes.
    fn set_flags(&mut self, id: &Id, mut flags: u32) {
        use tflag::{
            ACTIVE, COUNTERS, HELD, INACTIVE, PERSIST, REFERENCED, REFERENCED_BELOW, USER,
        };
        let Some(k) = self.tables.all.get_mut(id) else {
            return;
        };
        if flags & (REFERENCED | REFERENCED_BELOW | PERSIST) == 0 {
            flags &= !ACTIVE;
        }
        if flags & ACTIVE == 0 {
            flags &= !USER;
        }
        if flags & HELD == 0 {
            if let Some(k) = self.tables.all.remove(id) {
                self.tables.gone.push(k.content);
                self.tables.gone.extend(k.coming.and_then(|c| c.content));
            }
            if !id.anchor.is_empty() {
                let main = id.main();
                if let Some(r) = self.tables.all.get_mut(&main) {
                    r.below = r.below.saturating_sub(1);
                    if r.below == 0 {
                        let flags = r.flags & !REFERENCED_BELOW;
                        self.set_flags(&main, flags);
                    }
                }
            }
            self.release_anchor(&id.anchor);
            return;
        }
        if flags & ACTIVE == 0 {
            self.tables.gone.push(core::mem::take(&mut k.content));
        } else if flags & !k.flags & COUNTERS != 0 {
            self.tables.fresh.push(k.content.clone());
        }
        if flags & INACTIVE == 0 {
            let coming = k.coming.take().and_then(|c| c.content);
            self.tables.gone.extend(coming);
        }
        k.flags = flags;
    }

    /// `pfr_attach_table`: the table a rule of `anchor` names.
    ///
    /// # Errors
    ///
    /// `ENOMEM` if there can be none.
    pub(crate) fn attach(
        &mut self,
        anchor: &[u8],
        name: &[u8],
        limit: u32,
        now: u64,
    ) -> Result<Arc<Table>, Errno> {
        let id = Id::new(anchor, name, false).map_err(|_| Errno::ENOMEM)?;
        if !self.tables.all.contains_key(&id) {
            self.create(&id, limit, now).map_err(|_| Errno::ENOMEM)?;
        }
        let k = self.tables.all.get_mut(&id).ok_or(Errno::ENOMEM)?;
        k.rules += 1;
        k.flags |= tflag::REFERENCED;
        Ok(Arc::clone(&k.table))
    }

    /// A table that a rule puts addresses in is there though nobody made it.
    pub(crate) fn activate(&mut self, t: &Table) {
        if let Some(k) = self.tables.all.get_mut(&t.id()) {
            k.flags |= tflag::ACTIVE;
        }
    }

    /// `pfr_detach_table`.
    pub(crate) fn detach(&mut self, t: &Table) {
        let id = t.id();
        if let Some(k) = self.tables.all.get_mut(&id) {
            k.rules = k.rules.saturating_sub(1);
            if k.rules == 0 {
                let flags = k.flags & !tflag::REFERENCED;
                self.set_flags(&id, flags);
            }
        }
    }

    /// Those of `anchor`, or with [`how::EVERYWHERE`] all.
    fn ids(&self, anchor: &[u8], flags: u32) -> Vec<Id> {
        let anchor = normal(anchor);
        self.tables
            .all
            .keys()
            .filter(|id| flags & how::EVERYWHERE != 0 || id.anchor == anchor)
            .cloned()
            .collect()
    }

    /// `pfr_ina_begin` and `pfr_ina_rollback`: what was coming does not.
    pub(crate) fn tables_dropped(&mut self, anchor: &[u8]) {
        for id in self.take_defined(anchor) {
            let flags = self.tables.all.get(&id).map_or(0, |k| k.flags);
            self.set_flags(&id, flags & !tflag::INACTIVE);
        }
    }

    /// `pfr_ina_define`: what a table is to be when the transaction under
    /// `ticket` is committed; `content` is `None` for one that is only named,
    /// and is taken if it is to be. Whether it is newly in it.
    ///
    /// # Errors
    ///
    /// `EBUSY` for a ticket not the open one's, `EINVAL` for flags nobody may
    /// set, `ENOMEM` past `set limit table-entries` or `anchors`, `limits`.
    pub(crate) fn define(
        &mut self,
        id: &Id,
        flags: u32,
        content: &mut Option<Content>,
        ticket: u32,
        trial: bool,
        limits: (u32, u32),
    ) -> Result<bool, Errno> {
        if flags & !tflag::USER != 0 {
            return Err(Errno::EINVAL);
        }
        if !self.tables_open(&id.anchor, ticket) {
            return Err(Errno::EBUSY);
        }
        let more = content.as_ref().map_or(0, Content::len);
        self.tables.room(more, limits.0)?;
        let there = self.tables.all.get(id).map_or(0, |k| k.flags);
        if !trial {
            if !self.tables.all.contains_key(id) {
                self.create(id, limits.1, 0)?;
            }
            let k = self.tables.all.get_mut(id).ok_or(Errno::ENOMEM)?;
            k.flags |= tflag::INACTIVE;
            let content = content.take();
            let old = k.coming.replace(Coming { flags, content });
            if there & tflag::INACTIVE == 0 {
                self.note_defined(id);
            }
            self.tables.gone.extend(old.and_then(|c| c.content));
        }
        Ok(there & tflag::INACTIVE == 0)
    }

    /// The tables that a commit of `all` would change, for [`Merge::run`].
    pub(crate) fn merges(&self, all: &[Element]) -> BTreeMap<Id, Merge> {
        let parts = all.iter().filter(|e| e.part == Part::Tables);
        let ids = parts.flat_map(|e| self.defined(&e.anchor).to_vec());
        ids.filter_map(|id| {
            let k = self.tables.all.get(&id)?;
            let coming = k.coming.as_ref()?.content.clone()?;
            let active = k.flags & tflag::ACTIVE != 0;
            (active && k.content.len() != 0 && coming.len() != 0).then(|| {
                let merge = Merge {
                    old: k.content.clone(),
                    coming,
                    merged: None,
                };
                (id, merge)
            })
        })
        .collect()
    }

    /// `pfr_ina_commit`: the tables of `anchor` that a transaction defined,
    /// with `merges` run in the same turn.
    pub(crate) fn tables_committed(
        &mut self,
        anchor: &[u8],
        merges: &BTreeMap<Id, Merge>,
        now: u64,
    ) {
        for id in self.take_defined(anchor) {
            let Some(k) = self.tables.all.get_mut(&id) else {
                continue;
            };
            // `pfr_commit_ktable`.
            let coming = k.coming.take().unwrap_or(Coming {
                flags: 0,
                content: None,
            });
            let was_active = k.flags & tflag::ACTIVE != 0;
            if !was_active {
                k.table.clear(now);
            }
            if let Some(new) = coming.content {
                // One whose rules went just now holds nothing any more.
                let ready = merges.get(&id).filter(|_| was_active);
                let merged = ready.and_then(|m| m.merged.clone());
                let next = merged.unwrap_or_else(|| new.clone());
                let old = core::mem::replace(&mut k.content, next);
                self.tables.gone.extend([old, new]);
            }
            let flags = coming.flags & tflag::USER
                | k.flags & tflag::HELD & !tflag::INACTIVE
                | tflag::ACTIVE;
            self.set_flags(&id, flags);
        }
    }

    /// `pfr_clr_tables`: those that are to go.
    ///
    /// # Errors
    ///
    /// `EINVAL` for flags there are not, `ENOENT` for an anchor.
    pub(crate) fn clearable(&mut self, anchor: &[u8], flags: u32) -> Result<Vec<Id>, Errno> {
        accept(flags, how::DUMMY | how::EVERYWHERE)?;
        if flags & how::EVERYWHERE == 0 && !self.has(anchor) {
            return Err(Errno::ENOENT);
        }
        let mut all = self.ids(anchor, flags);
        all.retain(|id| {
            let there = self.tables.all.get(id).map_or(0, |k| k.flags);
            id.anchor != RESERVED && there & tflag::ACTIVE != 0
        });
        Ok(all)
    }

    /// `pfr_add_tables`, of one: if it is new, the flags it had, for
    /// [`Rulesets::undo_table`].
    ///
    /// # Errors
    ///
    /// `EINVAL` for flags there are not, `ENOMEM` if it cannot be.
    pub(crate) fn add_table(
        &mut self,
        id: &Id,
        table_flags: u32,
        flags: u32,
        limit: u32,
        now: u64,
    ) -> Result<Option<u32>, Errno> {
        accept(flags, how::DUMMY)?;
        if table_flags & !tflag::USER != 0 {
            return Err(Errno::EINVAL);
        }
        let there = self.tables.all.get(id).map(|k| k.flags);
        if there.is_some_and(|f| f & tflag::ACTIVE != 0) {
            return Ok(None);
        }
        if flags & how::DUMMY == 0 {
            if there.is_none() {
                self.create(id, limit, now)?;
            }
            let new = there.unwrap_or(0) & !tflag::USER | table_flags | tflag::ACTIVE;
            // As there: one made without `persist` stays while it is used.
            if there.is_none() {
                if let Some(k) = self.tables.all.get_mut(id) {
                    k.flags = new;
                }
            } else {
                self.set_flags(id, new);
            }
        }
        Ok(Some(there.unwrap_or(0)))
    }

    /// Takes back that a table was added, which had the flags `was`. The last
    /// added goes first.
    pub(crate) fn undo_table(&mut self, id: &Id, was: u32) {
        self.set_flags(id, was);
    }

    /// `pfr_del_tables`, of one: whether it was there.
    ///
    /// # Errors
    ///
    /// `EINVAL` for flags there are not.
    pub(crate) fn delete_table(&mut self, id: &Id, flags: u32) -> Result<bool, Errno> {
        accept(flags, how::DUMMY)?;
        let Some(there) = self.tables.all.get(id).map(|k| k.flags) else {
            return Ok(false);
        };
        if there & tflag::ACTIVE == 0 {
            return Ok(false);
        }
        if flags & how::DUMMY == 0 {
            self.set_flags(id, there & !tflag::ACTIVE);
        }
        Ok(true)
    }

    /// `pfr_set_tflags`, of one: whether it changed, and whether it went.
    ///
    /// # Errors
    ///
    /// `EINVAL` for flags that nobody may set, or both ways at once.
    pub(crate) fn change_table(
        &mut self,
        id: &Id,
        (set, clear): (u32, u32),
        flags: u32,
    ) -> Result<(bool, bool), Errno> {
        accept(flags, how::DUMMY)?;
        if (set | clear) & !tflag::USER != 0 || set & clear != 0 {
            return Err(Errno::EINVAL);
        }
        let there = self.tables.all.get(id).map_or(0, |k| k.flags);
        let new = (there | set) & !clear;
        if there & tflag::ACTIVE == 0 || new == there {
            return Ok((false, false));
        }
        let goes = there & clear & tflag::PERSIST != 0 && there & tflag::REFERENCED == 0;
        if flags & how::DUMMY == 0 {
            self.set_flags(id, new);
        }
        Ok((!goes, goes))
    }

    /// `pfr_table_count`.
    ///
    /// # Errors
    ///
    /// `EINVAL` for an anchor there is not.
    pub(crate) fn count_tables(&mut self, anchor: &[u8], flags: u32) -> Result<usize, Errno> {
        if flags & how::EVERYWHERE != 0 {
            return Ok(self.tables.all.len());
        }
        if !self.has(anchor) {
            return Err(Errno::EINVAL);
        }
        let anchor = normal(anchor);
        Ok(self
            .tables
            .all
            .keys()
            .filter(|id| id.anchor == anchor)
            .count())
    }

    /// Those a request is about, for listing them.
    ///
    /// # Errors
    ///
    /// `EINVAL` for an anchor there is not.
    pub(crate) fn told_tables(&mut self, anchor: &[u8], flags: u32) -> Result<Vec<Told>, Errno> {
        accept(flags, how::EVERYWHERE)?;
        if flags & how::EVERYWHERE == 0 && !self.has(anchor) {
            return Err(Errno::EINVAL);
        }
        let all = self.ids(anchor, flags);
        Ok(all
            .into_iter()
            .filter_map(|id| {
                let k = self.tables.all.get(&id)?;
                Some(Told {
                    flags: k.flags,
                    counts: core::array::from_fn(|i| k.table.counts.get(i)),
                    // Relaxed: for display.
                    since: k.table.since.load(Ordering::Relaxed),
                    len: k.content.len(),
                    used: [k.rules, k.below],
                    id,
                })
            })
            .collect())
    }

    /// `pfr_clr_tstats`, of one: what it holds, for clearing that too; none
    /// if it is not there.
    pub(crate) fn clear_counts(&self, id: &Id, trial: bool, now: u64) -> Option<Content> {
        let k = self.tables.all.get(id)?;
        if !trial {
            k.table.clear(now);
        }
        Some(k.content.clone())
    }

    /// Puts `new`, made in this turn of what the table `id` holds and with
    /// `more` entries than that, in its place; `new` is then the old one.
    ///
    /// # Errors
    ///
    /// As [`Tables::open`], and `ENOMEM` past the limit.
    pub(crate) fn swap(
        &mut self,
        id: &Id,
        new: &mut Content,
        (more, limit): (usize, u32),
    ) -> Result<(), Errno> {
        self.tables.room(more, limit)?;
        core::mem::swap(&mut self.tables.open_mut(id)?.content, new);
        Ok(())
    }
}
