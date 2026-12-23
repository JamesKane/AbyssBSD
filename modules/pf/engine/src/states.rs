// SPDX-License-Identifier: BSD-2-Clause
//! The states: connections that rules let begin, whose further packets, both
//! ways, pass without asking the rules again.
//!
//! A state has two keys: what its packets are on the wire, and what they are
//! inside this host, which differ if it is translated. A packet that comes in
//! is looked for by the first and one that goes out by the second. Both are in
//! one hash table; a state with two is in two of its rows, or once in one.
//!
//! A row's lock guards what is in it, and of two rows the earlier is locked
//! first; a state has a lock of its own for what changes with each packet,
//! taken after a row's if both are. Who ends a state marks it first: from then
//! on nobody finds it, and whoever found it a moment before can tell. Then it
//! is taken out of its rows, one at a time.
//!
//! Behavior reference: sys/netpfil/pf/pf.c (`pf_state_insert`,
//! `pf_find_state`, `pf_test_state`, `pf_state_expires`,
//! `pf_purge_expired_states`), pf_ioctl.c (`pf_killstates_row`,
//! `pf_clear_states`).

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use crypto::siphash::siphash24;
use sync::{SpinGuard, SpinLock};

use crate::eval::World;
use crate::nat::{Mapping, Mappings};
use crate::packet::Ends;
use crate::rule::{Rule, action};
use crate::track::{self, Fit, Peer, Segment, level};
use crate::{DEFAULT_LIMITS, TIMEOUTS, Timeout};

/// `PF_HASHSIZ`, and the rows for a host test.
const ROWS: usize = if cfg!(test) { 64 } else { 131_072 };

/// What two packets of one connection have in common (`struct
/// pf_state_key_cmp`). A packet's source is first if it comes in and second
/// if it goes out, so that an answer, which goes the other way, has the same.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Key {
    pub(crate) addr: [[u8; 16]; 2],
    /// In the host's order. An ICMP query has its identifier on the asking
    /// side and its type on the other.
    pub(crate) port: [u16; 2],
    pub(crate) family: u8,
    pub(crate) proto: u8,
}

impl Key {
    /// The key of a packet from `src` to `dst`.
    pub(crate) fn new(
        out: bool,
        (family, proto): (u8, u8),
        (src, sport): (&[u8; 16], u16),
        (dst, dport): (&[u8; 16], u16),
    ) -> Self {
        let (addr, port) = if out {
            ([*dst, *src], [dport, sport])
        } else {
            ([*src, *dst], [sport, dport])
        };
        Self {
            addr,
            port,
            family,
            proto,
        }
    }

    /// The same packet on its way through this host in the other direction
    /// (`pf_kill_matching_state`).
    pub(crate) fn through(self) -> Self {
        let ([a, b], [x, y]) = (self.addr, self.port);
        Self {
            addr: [b, a],
            port: [y, x],
            ..self
        }
    }

    /// The ends of a packet that has it.
    pub(crate) fn ends(&self, out: bool) -> Ends {
        let k = if out { self.through() } else { *self };
        Ends {
            addr: k.addr,
            port: k.port,
        }
    }

    /// Its row, by a hash nobody can aim: strangers choose the addresses and
    /// ports, and many states in one row would hold a CPU up.
    fn row(&self, seed: &[u8; 16]) -> usize {
        let mut b = [0; 38];
        b[..16].copy_from_slice(&self.addr[0]);
        b[16..32].copy_from_slice(&self.addr[1]);
        b[32..34].copy_from_slice(&self.port[0].to_le_bytes());
        b[34..36].copy_from_slice(&self.port[1].to_le_bytes());
        (b[36], b[37]) = (self.family, self.proto);
        usize::try_from(siphash24(seed, &b) & 0xffff_ffff).unwrap_or(0) % ROWS
    }
}

/// What changes as packets pass.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Live {
    /// The end whose packet made the state, and the other.
    pub(crate) from: Peer,
    pub(crate) to: Peer,
    pub(crate) timeout: Timeout,
    /// The uptime of the last packet that counted.
    pub(crate) seen: u64,
    /// The way of the first packet, and back.
    pub(crate) packets: [u64; 2],
    pub(crate) bytes: [u64; 2],
}

/// A connection remembered (`struct pf_kstate`).
#[derive(Debug)]
pub(crate) struct State {
    /// What its packets are outside, and what they are in this host.
    pub(crate) wire: Key,
    pub(crate) stack: Key,
    /// Those keys' rows.
    rows: [usize; 2],
    /// It is, or will be in a moment, out of the table (`PFTM_UNLINKED`).
    gone: AtomicBool,
    pub(crate) id: u64,
    /// Which way its first packet went.
    pub(crate) out: bool,
    /// The interface that was on.
    pub(crate) interface: Vec<u8>,
    /// The one it is good on, besides that (`set state-policy if-bound`): the
    /// same, but of one between IP versions the one it goes out by. None if
    /// it is good on any.
    pub(crate) bound: Option<Vec<u8>>,
    /// Its place in the sequence is not checked.
    pub(crate) sloppy: bool,
    pub(crate) rule: Arc<Rule>,
    pub(crate) anchor: Option<Arc<Rule>>,
    pub(crate) matched: Vec<Arc<Rule>>,
    /// The one that translates it.
    pub(crate) nat: Option<Arc<Rule>>,
    /// Held while it is there.
    #[allow(dead_code, reason = "its drop is what it is for")]
    mapping: Option<Mapping>,
    /// What those rules said (`struct pf_rule_actions`).
    pub(crate) acts: Acts,
    pub(crate) created: u64,
    pub(crate) live: SpinLock<Live>,
}

/// What rules say to do with a packet that passes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Acts {
    pub(crate) options: bool,
    pub(crate) table: u32,
    pub(crate) longest: u32,
    /// The tag to give it, 0 for none.
    pub(crate) tag: u16,
    /// `set prio`: its 802.1Q priority, and that of one in a hurry.
    pub(crate) priority: Option<[u8; 2]>,
}

/// What a new state is made of.
#[derive(Debug)]
pub(crate) struct New<'a> {
    pub(crate) wire: Key,
    pub(crate) stack: Key,
    pub(crate) out: bool,
    pub(crate) interface: &'a [u8],
    pub(crate) bound: Option<&'a [u8]>,
    pub(crate) rule: &'a Arc<Rule>,
    pub(crate) anchor: Option<&'a Arc<Rule>>,
    pub(crate) matched: &'a [&'a Arc<Rule>],
    pub(crate) nat: Option<&'a Arc<Rule>>,
    pub(crate) mapping: Option<Mapping>,
    pub(crate) acts: Acts,
    /// Of a TCP connection: its first segment.
    pub(crate) segment: Option<Segment>,
}

/// Why there is no new state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// The rule's `max`.
    RuleLimit,
    /// `set limit states`.
    Full,
    /// Another packet of the connection made it a moment ago.
    Exists,
}

/// The settings that say how long a state lasts.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Lives {
    pub(crate) timeouts: [u32; TIMEOUTS],
    /// How many states there are.
    pub(crate) states: u64,
}

impl State {
    /// When it is forgotten (`pf_state_expires`): sooner as a table that has
    /// a limit fills up.
    pub(crate) fn expires(&self, live: &Live, l: &Lives) -> u64 {
        let own = &self.rule.set.timeouts.0;
        let which = |t: Timeout| (own[t as usize], l.timeouts[t as usize]);
        let (mine, all) = which(live.timeout);
        let mut wait = u64::from(if mine != 0 { mine } else { all });
        let (start, all_start) = which(Timeout::AdaptiveStart);
        let (end, all_end) = which(Timeout::AdaptiveEnd);
        let (start, end, states) = if start != 0 {
            (start, end, self.rule.states())
        } else {
            (all_start, all_end, l.states)
        };
        let (start, end) = (u64::from(start), u64::from(end));
        if end != 0 && states > start && start < end {
            if states >= end {
                return 0;
            }
            wait = wait * (end - states) / (end - start);
        }
        live.seen + wait
    }

    /// Whether packets on `interface` are its.
    fn is_on(&self, interface: &[u8]) -> bool {
        let other = |b: &Vec<u8>| b != interface && self.interface != interface;
        !self.bound.as_ref().is_some_and(other)
    }

    /// Whether `family` is that of its far side, which answers come in on
    /// too (`PF_REVERSED_KEY`).
    fn is_turned(&self, family: u8) -> bool {
        self.is_across() && self.wire.family != family && !self.out
    }

    /// Whether it is between IP versions.
    pub(crate) fn is_across(&self) -> bool {
        self.wire.family != self.stack.family
    }

    /// Whether a packet of `family` that goes this way is from the end that
    /// began it.
    pub(crate) fn is_forward(&self, out: bool, family: u8) -> bool {
        (self.out == out) != self.is_turned(family)
    }

    /// Whether some packet could be of this one or of `o`
    /// (`pf_state_key_attach`).
    fn is_like(&self, o: &Self) -> bool {
        let there = self.bound == o.bound;
        there
            && [false, true].into_iter().any(|out| {
                let k = self.key(out);
                let turned = o.is_across() && k.family == o.stack.family;
                k == o.key(out)
                    && (o.wire.family == k.family && o.out == self.out
                        || turned && o.out != self.out)
            })
    }

    /// The key a packet that goes this way is found by.
    fn key(&self, out: bool) -> &Key {
        if out { &self.stack } else { &self.wire }
    }

    /// What a packet of `family` that goes this way becomes, if it is to be
    /// another.
    pub(crate) fn beyond(&self, out: bool, family: u8) -> Option<&Key> {
        (self.wire != self.stack).then(|| self.key(out == self.is_turned(family)))
    }

    /// Whether it has ended.
    pub(crate) fn is_gone(&self) -> bool {
        // Acquire: with `end`, whatever its end was for has happened.
        self.gone.load(Ordering::Acquire)
    }

    /// Ends it, and whether this did, not another.
    fn end(&self) -> bool {
        !self.gone.swap(true, Ordering::AcqRel)
    }

    /// The rules that count it as theirs.
    fn rules(&self) -> impl Iterator<Item = &Arc<Rule>> {
        let own = |r: &&Arc<Rule>| {
            !Arc::ptr_eq(r, &self.rule) && !self.matched.iter().any(|m| Arc::ptr_eq(m, r))
        };
        let nat = self.nat.as_ref().filter(own);
        let others = self.matched.iter().chain(&self.anchor);
        others.chain(nat).chain([&self.rule])
    }

    /// A packet of its passed (`pf_counters_inc`), of `family`.
    pub(crate) fn count(
        &self,
        live: &mut Live,
        world: &World,
        (mut out, family): (bool, u8),
        len: u32,
    ) {
        let forward = self.is_forward(out, family);
        // Both sides of this kind come in; it counts as one that goes out.
        if self.is_across() && !self.out {
            out = forward;
        }
        let way = usize::from(!forward);
        live.packets[way] += 1;
        live.bytes[way] += u64::from(len);
        // From who began it, whichever way this one goes.
        let (before, after) = (self.key(self.out), self.key(!self.out));
        let pass = self.rule.set.action == action::PASS;
        let count = |r: &Rule, k: &Key| {
            let [a, b] = &k.addr;
            let ends = if self.out { [b, a] } else { [a, b] };
            world.count(r, ends, k.family, (out, pass), len);
        };
        // As it was up to the rule that translated it, and then as it became.
        let mut key = before;
        let mut counted = false;
        if let Some(n) = self.nat.as_ref().filter(|n| n.is_translation()) {
            count(n, key);
            key = after;
            counted = Arc::ptr_eq(n, &self.rule);
        }
        for r in &self.matched {
            count(r, key);
            if self.nat.as_ref().is_some_and(|n| Arc::ptr_eq(n, r)) {
                key = after;
            }
        }
        if let Some(a) = &self.anchor {
            count(a, key);
        }
        if !counted {
            count(&self.rule, key);
        }
    }
}

/// One row, locked.
type Held<'a> = SpinGuard<'a, Vec<Arc<State>>>;

/// What a state says of a packet of its connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    Pass,
    /// Out of place (`PFRES_BADSTATE`).
    Bad,
    /// As that, while the two ends meet: its sender is told.
    Clash,
    /// A new connection where one has ended: the state is to go, and the
    /// rules to be asked.
    Over,
    /// A SYN in an open connection, as from an end that was restarted. It is
    /// answered with where the connection is, the next of the other end and
    /// of its own, for the two to find out.
    Again([u32; 2]),
}

impl Live {
    /// Moves it on by a packet at time `now`, `forward` if it goes the first
    /// one's way (`pf_test_state`).
    pub(crate) fn packet(
        &mut self,
        s: &State,
        forward: bool,
        t: Option<&Segment>,
        now: u64,
    ) -> Answer {
        let (from, to) = if forward {
            (&mut self.from, &mut self.to)
        } else {
            (&mut self.to, &mut self.from)
        };
        let Some(t) = t else {
            from.level = from.level.max(level::SINGLE);
            if to.level == level::SINGLE {
                to.level = level::MULTIPLE;
            }
            let both = from.level == level::MULTIPLE && to.level == level::MULTIPLE;
            self.timeout = match (s.wire.proto, both) {
                (crate::packet::proto::UDP, false) => Timeout::UdpSingle,
                (crate::packet::proto::UDP, true) => Timeout::UdpMultiple,
                (_, false) => Timeout::OtherSingle,
                (_, true) => Timeout::OtherMultiple,
            };
            self.seen = now;
            return Answer::Pass;
        };
        if t.flags & (track::SYN | track::ACK) == track::SYN {
            let least = from.level.min(to.level);
            if least >= level::FIN_WAIT_2 {
                return Answer::Over;
            }
            if least >= level::ESTABLISHED {
                return Answer::Again([to.next, from.next]);
            }
        }
        if s.sloppy {
            track::sloppy(from, to, t);
        } else {
            match track::full(from, to, t) {
                Fit::In => {}
                Fit::Near => return Answer::Pass,
                Fit::Out => return Answer::Bad,
                Fit::Clash => return Answer::Clash,
            }
        }
        self.timeout = track::timeout(&self.from, &self.to);
        self.seen = now;
        Answer::Pass
    }
}

/// One row, alone enough on its cache line that neighbors seldom meet.
type Row = SpinLock<Vec<Arc<State>>>;

/// A network stack's states.
pub(crate) struct States {
    rows: Box<[Row]>,
    seed: [u8; 16],
    count: AtomicUsize,
    /// The last id given; they start with the time, so that none is given
    /// twice over a restart.
    id: AtomicU64,
    /// Where the purge goes on.
    next: AtomicUsize,
    limit: AtomicU32,
    pub(crate) mappings: Arc<Mappings>,
    pub(crate) searches: AtomicU64,
    pub(crate) inserts: AtomicU64,
    pub(crate) removals: AtomicU64,
}

impl core::fmt::Debug for States {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("States").finish_non_exhaustive()
    }
}

impl States {
    pub(crate) fn new(random: fn() -> u32) -> Self {
        let mut seed = [0; 16];
        for w in seed.as_chunks_mut::<4>().0 {
            *w = random().to_ne_bytes();
        }
        let start = u64::try_from(net::realtime()).unwrap_or(0) << 32;
        Self {
            rows: (0..ROWS).map(|_| SpinLock::new(Vec::new())).collect(),
            seed,
            count: AtomicUsize::new(0),
            id: AtomicU64::new(start),
            next: AtomicUsize::new(0),
            limit: AtomicU32::new(DEFAULT_LIMITS[crate::Limit::States as usize]),
            mappings: Arc::default(),
            searches: AtomicU64::new(0),
            inserts: AtomicU64::new(0),
            removals: AtomicU64::new(0),
        }
    }

    // Relaxed below: counts and a limit, none of which guards anything.

    pub(crate) fn len(&self) -> usize {
        self.count.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    pub(crate) fn row_of(&self, k: &Key) -> usize {
        k.row(&self.seed)
    }

    /// `set limit states`, 0 for none.
    pub(crate) fn set_limit(&self, n: u32) {
        self.limit.store(n, Ordering::Relaxed);
    }

    /// `pf_find_state`: the state of a packet with `key` on `interface`.
    pub(crate) fn find(&self, key: &Key, out: bool, interface: &[u8]) -> Option<Arc<State>> {
        self.searches.fetch_add(1, Ordering::Relaxed);
        let row = self.rows[key.row(&self.seed)].lock();
        // One of this interface alone comes before one of any, and last one
        // between families, both of whose sides are on one side of the host.
        let mut found: Option<(u8, &Arc<State>)> = None;
        for s in row.iter().filter(|s| s.is_on(interface) && !s.is_gone()) {
            let rank = if s.key(out) == key {
                if s.bound.is_some() {
                    return Some(Arc::clone(s));
                }
                1
            } else if s.is_across() && s.key(!out) == key {
                2
            } else {
                continue;
            };
            if found.is_none_or(|(r, _)| rank < r) {
                found = Some((rank, s));
            }
        }
        found.map(|(_, s)| Arc::clone(s))
    }

    /// `pf_find_state_all`: the first state that packets with `key` have if
    /// they go `ways`, and whether there are others.
    pub(crate) fn find_all(&self, key: &Key, ways: &[bool]) -> Option<(Arc<State>, bool)> {
        self.searches.fetch_add(1, Ordering::Relaxed);
        let row = self.rows[key.row(&self.seed)].lock();
        let mut all = ways
            .iter()
            .flat_map(|out| row.iter().filter(|s| s.key(*out) == key && !s.is_gone()));
        let first = Arc::clone(all.next()?);
        Some((first, all.next().is_some()))
    }

    /// `pf_find_state_all_exists`.
    pub(crate) fn exists(&self, key: &Key, out: bool) -> bool {
        self.searches.fetch_add(1, Ordering::Relaxed);
        let row = self.rows[key.row(&self.seed)].lock();
        row.iter().any(|s| s.key(out) == key && !s.is_gone())
    }

    /// The rows `at`, locked, the second only if it is another.
    fn both(&self, at: [usize; 2]) -> (Held<'_>, Option<Held<'_>>) {
        let [a, b] = at;
        let first = self.rows[a.min(b)].lock();
        (first, (a != b).then(|| self.rows[a.max(b)].lock()))
    }

    /// `pf_create_state` and `pf_state_insert`: remembers a connection by its
    /// first packet, at time `now`.
    ///
    /// # Errors
    ///
    /// Why not.
    pub(crate) fn insert(&self, n: New<'_>, now: u64) -> Result<Arc<State>, Refused> {
        let set = &n.rule.set;
        if set.max_states != 0 && n.rule.states() >= u64::from(set.max_states) {
            return Err(Refused::RuleLimit);
        }
        let limit = self.limit.load(Ordering::Relaxed);
        // Counted first, so that no two CPUs take the last place.
        let before = self.count.fetch_add(1, Ordering::Relaxed);
        let full = limit != 0 && before >= usize::try_from(limit).unwrap_or(usize::MAX);
        let made = if full {
            Err(Refused::Full)
        } else {
            self.put(n, now)
        };
        if made.is_err() {
            self.count.fetch_sub(1, Ordering::Relaxed);
        }
        made
    }

    fn put(&self, n: New<'_>, now: u64) -> Result<Arc<State>, Refused> {
        use crate::packet::proto;
        use crate::rule::flag;
        let single = Peer {
            level: level::SINGLE,
            ..Peer::default()
        };
        let (from, to, timeout) = match (&n.segment, n.wire.proto) {
            (Some(s), _) => {
                let (a, b) = track::first(s);
                (a, b, Timeout::TcpFirstPacket)
            }
            (None, proto::UDP) => (single, Peer::default(), Timeout::UdpFirstPacket),
            (None, proto::ICMP | proto::ICMP6) => {
                (Peer::default(), Peer::default(), Timeout::IcmpFirstPacket)
            }
            (None, _) => (single, Peer::default(), Timeout::OtherFirstPacket),
        };
        // What it takes is asked for first where that may fail: a flood that
        // uses up memory ends in dropped packets.
        let room = size_of::<State>() + n.interface.len() + 256;
        if Vec::<u8>::new().try_reserve_exact(room).is_err() {
            return Err(Refused::Full);
        }
        let s = Arc::new(State {
            wire: n.wire,
            stack: n.stack,
            rows: [n.wire.row(&self.seed), n.stack.row(&self.seed)],
            gone: AtomicBool::new(false),
            nat: n.nat.cloned(),
            mapping: n.mapping,
            id: self.id.fetch_add(1, Ordering::Relaxed),
            out: n.out,
            interface: n.interface.to_vec(),
            bound: n.bound.map(<[u8]>::to_vec),
            sloppy: n.rule.set.flags & flag::SLOPPY != 0,
            rule: Arc::clone(n.rule),
            anchor: n.anchor.cloned(),
            matched: n.matched.iter().map(|r| Arc::clone(r)).collect(),
            acts: n.acts,
            created: now,
            live: SpinLock::new(Live {
                from,
                to,
                timeout,
                seen: now,
                packets: [0; 2],
                bytes: [0; 2],
            }),
        });
        let (mut low, mut high) = self.both(s.rows);
        // `pf_state_key_attach`: it cannot be told from one on the same
        // interfaces with one of its keys, but a TCP connection that is over
        // makes way.
        let mut over = Vec::new();
        for o in low.iter().chain(high.iter().flat_map(|r| r.iter())) {
            if o.is_gone() || !s.is_like(o) {
                continue;
            }
            let ended = {
                let l = o.live.lock();
                n.segment.is_some() && l.from.level.min(l.to.level) >= level::FIN_WAIT_2
            };
            if !ended {
                return Err(Refused::Exists);
            }
            over.push(Arc::clone(o));
        }
        if low.try_reserve(1).is_err() || high.as_mut().is_some_and(|r| r.try_reserve(1).is_err()) {
            return Err(Refused::Full);
        }
        over.retain(|o| o.end());
        // Before anyone can find it, and so end it.
        self.inserts.fetch_add(1, Ordering::Relaxed);
        s.rules().for_each(|r| r.did.state_made());
        low.push(Arc::clone(&s));
        if let Some(high) = &mut high {
            high.push(Arc::clone(&s));
        }
        drop((low, high));
        over.iter().for_each(|o| self.unlink(o));
        Ok(s)
    }

    /// Takes `old`, which the caller ended, out of its rows.
    fn unlink(&self, old: &Arc<State>) {
        let [a, b] = old.rows;
        for i in [Some(a), (a != b).then_some(b)].into_iter().flatten() {
            let mut row = self.rows[i].lock();
            let at = row.iter().position(|o| Arc::ptr_eq(o, old));
            // What is freed is, once the lock is not held.
            let gone = at.map(|at| row.swap_remove(at));
            let left = if row.is_empty() {
                core::mem::take(&mut *row)
            } else {
                Vec::new()
            };
            drop(row);
            drop((gone, left));
        }
        self.count.fetch_sub(1, Ordering::Relaxed);
        self.removals.fetch_add(1, Ordering::Relaxed);
        old.rules().for_each(|r| r.did.state_gone());
    }

    /// `pf_remove_state`: whether it was there.
    pub(crate) fn remove(&self, s: &Arc<State>) -> bool {
        let mine = s.end();
        if mine {
            self.unlink(s);
        }
        mine
    }

    /// Takes out what `which` picks of the rows `rows`, and gives each to
    /// `gone`, with no lock held. A state is looked at in its wire key's row.
    fn take(
        &self,
        rows: core::ops::Range<usize>,
        mut which: impl FnMut(&State, &Live) -> bool,
        mut gone: impl FnMut(Arc<State>),
    ) {
        for i in rows {
            loop {
                let picked = {
                    let row = self.rows[i].lock();
                    let mut mine = row.iter().filter(|s| s.rows[0] == i && !s.is_gone());
                    mine.find(|s| {
                        let live = *s.live.lock();
                        which(s, &live)
                    })
                    .cloned()
                };
                let Some(old) = picked else {
                    break;
                };
                if self.remove(&old) {
                    gone(old);
                }
            }
        }
    }

    /// `pf_purge_expired_states`: one tenth of a second's part of going over
    /// all of them every `Interval` seconds.
    pub(crate) fn purge(&self, now: u64, timeouts: [u32; TIMEOUTS]) {
        let turns = usize::try_from(timeouts[Timeout::Interval as usize].max(1))
            .unwrap_or(usize::MAX)
            .saturating_mul(10);
        let start = self.next.load(Ordering::Relaxed);
        let end = (start + ROWS / turns + 1).min(ROWS);
        self.next
            .store(if end == ROWS { 0 } else { end }, Ordering::Relaxed);
        let l = Lives {
            timeouts,
            states: self.len() as u64,
        };
        self.take(start..end, |s, live| s.expires(live, &l) <= now, drop);
    }

    /// Takes out all that `which` picks, and with `pair` those of the same
    /// connections on the other side of this host, found by their keys there,
    /// or, `translated`, by those here: how many.
    pub(crate) fn kill(
        &self,
        (pair, translated): (bool, bool),
        which: impl FnMut(&State, &Live) -> bool,
    ) -> usize {
        let mut n = 0;
        self.take(0..ROWS, which, |s| {
            n += 1;
            if pair && self.remove_through(&s, translated) {
                n += 1;
            }
        });
        n
    }

    /// `pf_kill_matching_state`: takes out the state `s`'s connection has on
    /// this host's other side, if it is plain which one that is.
    fn remove_through(&self, s: &State, translated: bool) -> bool {
        let key = if s.out != translated {
            &s.stack
        } else {
            &s.wire
        };
        match self.find_all(&key.through(), &[!s.out]) {
            Some((o, false)) => self.remove(&o),
            _ => false,
        }
    }

    /// Calls `f` with each.
    pub(crate) fn each(&self, mut f: impl FnMut(&State, &Live)) {
        for (i, r) in self.rows.iter().enumerate() {
            // The states of a row, held so, not its lock.
            let row: Vec<Arc<State>> = r.lock().iter().map(Arc::clone).collect();
            for s in row.iter().filter(|s| s.rows[0] == i && !s.is_gone()) {
                let live = *s.live.lock();
                f(s, &live);
            }
        }
    }
}
