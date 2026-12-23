// SPDX-License-Identifier: BSD-2-Clause
//! Where connections come from: how many a rule lets each address have, and
//! which address of a pool it got, for its next connection to get the same
//! (`max-src-*`, `sticky-address`).
//!
//! A source is remembered while it has states, and for `set timeout src.track`
//! after that. A state holds its sources; one that is killed is no longer
//! found, and what still holds it takes no notice of it.
//!
//! Behavior reference: sys/netpfil/pf/pf.c (`pf_insert_src_node`,
//! `pf_find_src_node`, `pf_src_connlimit`, `pf_src_tree_remove_state`,
//! `pf_purge_expired_src_nodes`), pf_ioctl.c (`pf_kill_srcnodes`).

use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use net::netlink::Msg;
use sync::SpinLock;

use crate::packet::Reason;
use crate::pools::Chosen;
use crate::rule::{Rate, Rated, Rule, flag};
use crate::{Limit, Limited, Pf, Timeout};

/// What a source is remembered for (`pf_sn_types_t`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum For {
    /// A rule's `max-src-*`.
    Limit = 0,
    /// The address it is translated to, or from.
    Nat = 1,
    /// The router it goes by.
    Route = 2,
}

pub(crate) const USES: usize = For::Route as usize + 1;

const ROWS: usize = 64;

/// What tells one from another. The rule is by its address, which stays its
/// own as the source holds it, or 0 for what is counted over all rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    addr: u128,
    family: u8,
    use_: For,
    rule: usize,
}

/// What changes with its connections.
#[derive(Clone, Copy, Debug, Default)]
struct Has {
    states: u32,
    /// Those that are open.
    connections: u32,
    /// The uptime at which it lost the last, and how long that rule keeps it
    /// then, 0 for the setting.
    idle: Option<(u64, u32)>,
}

/// An address that began connections (`struct pf_ksrc_node`).
#[derive(Debug)]
pub(crate) struct Source {
    key: Key,
    addr: [u8; 16],
    /// None for all.
    rule: Option<Arc<Rule>>,
    /// What it got.
    to: Option<Chosen>,
    /// The kind of rule that it is by.
    action: u8,
    created: u64,
    gone: AtomicBool,
    has: SpinLock<Has>,
    rate: Rate,
    rated: Rated,
    /// In, and out.
    packets: [AtomicU64; 2],
    bytes: [AtomicU64; 2],
}

// Relaxed throughout: counts, and a mark that says only to take no notice.

/// All of a filter's.
pub(crate) struct Sources {
    rows: [SpinLock<BTreeMap<Key, Arc<Source>>>; ROWS],
    count: AtomicUsize,
    /// `set limit src-nodes`, 0 for none.
    limit: AtomicU32,
    /// How many there are over all rules.
    over_all: AtomicU64,
    pub(crate) searches: AtomicU64,
    pub(crate) inserts: AtomicU64,
    pub(crate) removals: AtomicU64,
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            rows: core::array::from_fn(|_| SpinLock::new(BTreeMap::new())),
            count: AtomicUsize::new(0),
            limit: AtomicU32::new(crate::DEFAULT_LIMITS[Limit::SrcNodes as usize]),
            over_all: AtomicU64::new(0),
            searches: AtomicU64::new(0),
            inserts: AtomicU64::new(0),
            removals: AtomicU64::new(0),
        }
    }
}

impl core::fmt::Debug for Sources {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Sources").finish_non_exhaustive()
    }
}

/// A state's hold on a source.
#[derive(Debug)]
pub(crate) struct Hold {
    all: Arc<Sources>,
    source: Arc<Source>,
    /// How long the state's rule keeps it (`src.track`), 0 for the setting.
    wait: u32,
    /// It is a state's, not only of one that was to be.
    kept: AtomicBool,
    /// Its connection is counted (`tcp_est`).
    open: AtomicBool,
}

/// A connection that wants one.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Wants<'a> {
    pub(crate) rule: &'a Arc<Rule>,
    pub(crate) addr: &'a [u8; 16],
    pub(crate) family: u8,
}

/// Which limit there was no more room under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Full {
    /// `max-src-nodes`, `max-src-states`.
    Rule(Limited),
    /// `set limit src-nodes`.
    All,
}

impl From<Full> for Reason {
    fn from(f: Full) -> Self {
        match f {
            Full::Rule(_) => Self::SrcLimit,
            Full::All => Self::Memory,
        }
    }
}

/// Whether what `r` limits is counted for it alone.
fn is_own(r: &Rule) -> bool {
    r.set.flags & flag::BY_RULE != 0
}

impl Wants<'_> {
    fn key(&self, use_: For) -> Key {
        let own = use_ != For::Limit || is_own(self.rule);
        Key {
            addr: u128::from_be_bytes(*self.addr),
            family: self.family,
            use_,
            rule: if own {
                Arc::as_ptr(self.rule).addr()
            } else {
                0
            },
        }
    }
}

impl Sources {
    fn row(&self, k: &Key) -> &SpinLock<BTreeMap<Key, Arc<Source>>> {
        let n = k.addr.to_ne_bytes().iter().fold(0u8, |n, b| {
            // Neighbors, and IPv4's, which end in zeros, apart.
            n.rotate_left(3) ^ b
        });
        &self.rows[usize::from(n) % ROWS]
    }

    pub(crate) fn len(&self) -> usize {
        self.count.load(Ordering::Relaxed)
    }

    pub(crate) fn set_limit(&self, n: u32) {
        self.limit.store(n, Ordering::Relaxed);
    }

    /// `pf_map_addr_sn`'s first part: what the same address got before.
    pub(crate) fn before(&self, w: &Wants<'_>, use_: For) -> Option<Chosen> {
        self.searches.fetch_add(1, Ordering::Relaxed);
        let k = w.key(use_);
        self.row(&k).lock().get(&k)?.to
    }

    /// `pf_insert_src_node`: one more connection of `w`, that got `to`, at
    /// time `now`.
    ///
    /// # Errors
    ///
    /// Which limit it is over.
    pub(crate) fn begin(
        self: &Arc<Self>,
        w: &Wants<'_>,
        use_: For,
        to: Option<Chosen>,
        now: u64,
    ) -> Result<Hold, Full> {
        self.searches.fetch_add(1, Ordering::Relaxed);
        let (k, set) = (w.key(use_), &w.rule.set);
        let hold = |source: &Arc<Source>| Hold {
            all: Arc::clone(self),
            source: Arc::clone(source),
            wait: set.timeouts.0[Timeout::SrcNode as usize],
            kept: AtomicBool::new(false),
            open: AtomicBool::new(false),
        };
        let mut row = self.row(&k).lock();
        if let Some(s) = row.get(&k) {
            let mut has = s.has.lock();
            let most = set.max_src_states;
            if use_ == For::Limit && most != 0 && has.states >= most {
                return Err(Full::Rule(Limited::SrcStates));
            }
            has.states += 1;
            drop(has);
            return Ok(hold(s));
        }
        let own = (k.rule != 0).then_some(w.rule);
        let there = own.map_or_else(
            || self.over_all.load(Ordering::Relaxed),
            |r| r.did.sources(use_),
        );
        let most = set.max_src_nodes;
        if use_ == For::Limit && most != 0 && there >= most.into() {
            return Err(Full::Rule(Limited::SrcNodes));
        }
        let limit = self.limit.load(Ordering::Relaxed);
        // Counted first, so that no two CPUs take the last place.
        let before = self.count.fetch_add(1, Ordering::Relaxed);
        if limit != 0 && before >= usize::try_from(limit).unwrap_or(usize::MAX) {
            self.count.fetch_sub(1, Ordering::Relaxed);
            return Err(Full::All);
        }
        let s = Arc::new(Source {
            key: k,
            addr: *w.addr,
            rule: own.cloned(),
            to,
            action: set.action,
            created: now,
            gone: AtomicBool::new(false),
            has: SpinLock::new(Has {
                states: 1,
                ..Has::default()
            }),
            rate: if use_ == For::Limit {
                Rate {
                    limit: set.max_src_rate_limit,
                    seconds: set.max_src_rate_seconds,
                }
            } else {
                Rate::default()
            },
            rated: Rated::default(),
            packets: Default::default(),
            bytes: Default::default(),
        });
        match own {
            Some(r) => r.did.source_made(use_),
            None => {
                self.over_all.fetch_add(1, Ordering::Relaxed);
            }
        }
        self.inserts.fetch_add(1, Ordering::Relaxed);
        let h = hold(&s);
        row.insert(k, s);
        Ok(h)
    }

    /// `pf_unlink_src_node`, once it is out of its row.
    fn forgotten(&self, s: &Source) {
        s.gone.store(true, Ordering::Relaxed);
        match &s.rule {
            Some(r) => r.did.source_gone(s.key.use_),
            None => {
                self.over_all.fetch_sub(1, Ordering::Relaxed);
            }
        }
        self.count.fetch_sub(1, Ordering::Relaxed);
        self.removals.fetch_add(1, Ordering::Relaxed);
    }

    /// Takes out all that `which` picks: how many.
    fn take(&self, mut which: impl FnMut(&Source) -> bool) -> usize {
        let mut n = 0;
        for row in &self.rows {
            loop {
                let mut r = row.lock();
                let Some(k) = r.values().find(|s| which(s)).map(|s| s.key) else {
                    break;
                };
                let old = r.remove(&k);
                drop(r);
                // What is freed is, once the lock is not held.
                if let Some(s) = old {
                    self.forgotten(&s);
                    n += 1;
                }
            }
        }
        n
    }

    /// `pf_purge_expired_src_nodes`; `wait` is `set timeout src.track`.
    pub(crate) fn purge(&self, now: u64, wait: u32) {
        if self.len() != 0 {
            self.take(|s| {
                let has = s.has.lock();
                has.states == 0 && s.expires(&has, wait) <= now
            });
        }
    }

    /// `pf_kill_srcnodes`: ends what is known of the addresses that `which`
    /// picks with what they got. Their states stay.
    pub(crate) fn kill(&self, mut which: impl FnMut(&[u8; 16], &[u8; 16], u8) -> bool) -> usize {
        self.take(|s| {
            let to = s.to.map_or([0; 16], |t| t.addr);
            which(&s.addr, &to, s.key.family)
        })
    }

    /// Calls `f` with each.
    pub(crate) fn each(&self, mut f: impl FnMut(&Source)) {
        for row in &self.rows {
            let row: Vec<Arc<Source>> = row.lock().values().cloned().collect();
            row.iter().for_each(|s| f(s));
        }
    }
}

impl Source {
    fn expires(&self, has: &Has, wait: u32) -> u64 {
        let own = |w| if w == 0 { wait } else { w };
        has.idle.map_or(0, |(since, w)| since + u64::from(own(w)))
    }

    /// `pf_handle_get_srcnodes`: `PF_SN_*`.
    pub(crate) fn tell(&self, m: &mut Msg, now: u64, wait: u32, clock: u64) {
        let has = *self.has.lock();
        let to = self.to.unwrap_or(Chosen {
            addr: [0; 16],
            family: if self.key.use_ == For::Limit {
                self.key.family
            } else {
                0
            },
            member: 0,
        });
        m.attr(1, &self.addr);
        m.attr(2, &to.addr);
        m.u32(3, self.rule.as_ref().map_or(u32::MAX, |r| r.number));
        for (ty, c) in (4..).zip(self.bytes.iter().chain(&self.packets)) {
            m.attr(ty, &c.load(Ordering::Relaxed).to_ne_bytes());
        }
        m.u32(8, has.states);
        m.u32(9, has.connections);
        m.u8(10, self.key.family);
        m.u8(15, to.family);
        m.u8(11, self.action);
        m.attr(12, &now.saturating_sub(self.created).to_ne_bytes());
        let left = self.expires(&has, wait).saturating_sub(now);
        m.attr(13, &left.to_ne_bytes());
        let at = m.nest(14);
        m.u32(1, self.rate.limit);
        m.u32(2, self.rate.seconds);
        m.u32(3, self.rated.lately(self.rate, clock));
        m.end_nest(at);
        m.u8(16, self.key.use_ as u8);
    }
}

impl Hold {
    /// What it holds, unless that was killed.
    fn source(&self) -> Option<&Source> {
        (!self.source.gone.load(Ordering::Relaxed)).then_some(&self.source)
    }

    /// Its connection has a state now.
    pub(crate) fn keep(&self) {
        self.kept.store(true, Ordering::Relaxed);
    }

    /// Its part of `PF_ST_SRC_NODE_FLAGS` (`PFSTATE_SRC_NODE_*`).
    pub(crate) fn flags(&self) -> u8 {
        self.source().map_or(0, |s| match s.key.use_ {
            For::Limit if s.rule.is_none() => 0x11,
            For::Limit => 1,
            For::Nat => 2,
            For::Route => 4,
        })
    }

    pub(crate) fn count(&self, out: bool, len: u32) {
        if let Some(s) = self.source() {
            let way = usize::from(out);
            s.packets[way].fetch_add(1, Ordering::Relaxed);
            s.bytes[way].fetch_add(len.into(), Ordering::Relaxed);
        }
    }

    /// `pf_src_connlimit`: its connection, by `rule`, is open now: which of
    /// that rule's limits that is over (`max-src-conn`, `max-src-conn-rate`).
    pub(crate) fn opened(&self, rule: &Rule, clock: fn() -> u64) -> [Option<Limited>; 2] {
        let Some(s) = self.source() else {
            return [None; 2];
        };
        if self.open.load(Ordering::Relaxed) || self.open.swap(true, Ordering::Relaxed) {
            return [None; 2];
        }
        let n = {
            let mut has = s.has.lock();
            has.connections += 1;
            has.connections
        };
        let set = &rule.set;
        let many = set.max_src_connections != 0 && n > set.max_src_connections;
        let fast = set.max_src_rate_limit != 0 && !s.rated.may(s.rate, clock());
        [
            many.then_some(Limited::SrcConnections),
            fast.then_some(Limited::SrcRate),
        ]
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        let s = &self.source;
        let mut has = s.has.lock();
        if self.open.load(Ordering::Relaxed) {
            has.connections -= 1;
        }
        has.states -= 1;
        if has.states != 0 {
            return;
        }
        let new = has.idle.is_none() && !self.kept.load(Ordering::Relaxed);
        if !new {
            has.idle = Some((net::uptime(), self.wait));
            return;
        }
        drop(has);
        // It never had one: as if it had not been asked for.
        let mut row = self.all.row(&s.key).lock();
        let is_it = row.get(&s.key).is_some_and(|x| Arc::ptr_eq(x, s));
        if is_it && s.has.lock().states == 0 {
            let old = row.remove(&s.key);
            drop(row);
            self.all.forgotten(s);
            drop(old);
        }
    }
}

/// An address that is to go into its rule's `overload` table (`struct
/// pf_overload_entry`).
#[derive(Debug)]
pub(crate) struct Overload {
    pub(crate) rule: Arc<Rule>,
    pub(crate) addr: [u8; 16],
    pub(crate) family: u8,
    pub(crate) out: bool,
}

impl Pf {
    /// `pf_overload_task`: puts those that were over a limit into their
    /// tables, and, if their rules say so, ends their connections.
    pub(crate) fn overload(&self) {
        const FLUSH: u8 = 1;
        const EVERYWHERE: u8 = 2;
        let all = core::mem::take(&mut *self.overloads.lock());
        for o in &all {
            self.limit_counters.add(Limited::Overloads as usize);
            if let Some(t) = &o.rule.overload {
                // Without the table there is nowhere to put it.
                let _ = self.insert_into(t, o.addr, o.family);
            }
        }
        let flushed = |o: &&Overload| o.rule.set.flush & FLUSH != 0;
        let all: Vec<&Overload> = all.iter().filter(flushed).collect();
        for _ in &all {
            self.limit_counters.add(Limited::Flushes as usize);
        }
        if let Some(states) = self.states.get().filter(|_| !all.is_empty()) {
            states.kill((false, false), |s, _| {
                all.iter().any(|o| {
                    (o.rule.set.flush & EVERYWHERE != 0 || Arc::ptr_eq(&o.rule, &s.rule))
                        && s.wire.family == o.family
                        && s.wire.addr[usize::from(o.out)] == o.addr
                })
            });
        }
    }
}
