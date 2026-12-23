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
use sync::{Once, SpinGuard, SpinLock};

use crate::Did;
use crate::edit;
use crate::eval::World;
use crate::nat::{Mapping, Mappings};
use crate::packet::Ends;
use crate::route::Route;
use crate::rule::{INET, OWN_TABLE, Rule, action};
use crate::sources::{self, For, Hold};
use crate::stamps::{Seen, Stamps};
use crate::track::{self, Fit, Peer, Segment, level};
use crate::{DEFAULT_LIMITS, Limited, TIMEOUTS, Timeout};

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
        let row = |b: &[u8]| usize::try_from(siphash24(seed, b) & 0xffff_ffff).unwrap_or(0) % ROWS;
        let [[a, b], [c, d]] = self.port.map(u16::to_le_bytes);
        let rest = [a, b, c, d, self.family, self.proto];
        if self.family == INET {
            // The rest of its addresses is zeros.
            let mut b = [0; 14];
            b[..4].copy_from_slice(&self.addr[0][..4]);
            b[4..8].copy_from_slice(&self.addr[1][..4]);
            b[8..].copy_from_slice(&rest);
            return row(&b);
        }
        let mut b = [0; 38];
        b[..16].copy_from_slice(&self.addr[0]);
        b[16..32].copy_from_slice(&self.addr[1]);
        b[32..].copy_from_slice(&rest);
        row(&b)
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
    /// Counted among the half-open.
    half: bool,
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
    /// The two it is good on (`set state-policy if-bound`), if not on any: the
    /// one its packets are outside by, which `route-to` or another IP version
    /// can make another than that, and where they are seen otherwise. With
    /// `reply-to` that is known only once there is an answer.
    bound: Once<[Vec<u8>; 2]>,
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
    /// Its packets, but TCP's, are only counted: nothing translates or limits
    /// them, and [`Self::acts`] asks for nothing.
    pub(crate) plain: bool,
    pub(crate) created: u64,
    /// `reassemble tcp`. Locked while `live` is.
    pub(crate) stamps: Option<Box<SpinLock<Stamps>>>,
    /// Where it is from, by [`crate::sources::For`].
    pub(crate) sources: Holds,
    pub(crate) live: SpinLock<Live>,
}

/// What rules say to do with a packet that passes.
#[derive(Clone, Debug)]
pub(crate) struct Acts {
    pub(crate) options: bool,
    pub(crate) table: u32,
    pub(crate) longest: u32,
    /// The tag to give it, 0 for none.
    pub(crate) tag: u16,
    /// `set prio`: its 802.1Q priority, and that of one in a hurry.
    pub(crate) priority: Option<[u8; 2]>,
    pub(crate) no_df: bool,
    pub(crate) random_id: bool,
    /// `reassemble tcp`: its timestamps are looked at, and changed.
    pub(crate) timestamps: bool,
    pub(crate) tos: Option<u8>,
    /// These are 0 for none.
    pub(crate) min_ttl: u8,
    pub(crate) max_mss: u16,
    /// What the rules ask to log ([`crate::log::asks`]), a state's only of all
    /// its packets.
    pub(crate) log: u8,
    /// `route-to` and its like, with the router it got.
    pub(crate) route: Option<Arc<Route>>,
}

impl Acts {
    pub(crate) const NOTHING: Self = Self {
        options: false,
        table: OWN_TABLE,
        longest: 0,
        tag: 0,
        priority: None,
        no_df: false,
        random_id: false,
        timestamps: false,
        tos: None,
        min_ttl: 0,
        max_mss: 0,
        log: 0,
        route: None,
    };

    /// Whether a packet that is not TCP's and has no options goes on as it
    /// is, untold of. Each field is named: a new one is to be thought of.
    fn asks_nothing(&self) -> bool {
        let Self {
            options: _,
            table,
            longest,
            tag,
            priority,
            no_df,
            random_id,
            timestamps: _,
            tos,
            min_ttl,
            max_mss: _,
            log,
            route,
        } = self;
        *table == OWN_TABLE
            && (*longest, *tag, *min_ttl, *log) == (0, 0, 0, 0)
            && !*no_df
            && !*random_id
            && (*priority, *tos) == (None, None)
            && route.is_none()
    }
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
    pub(crate) begin: Begin,
    pub(crate) stamps: Option<Box<SpinLock<Stamps>>>,
    pub(crate) sources: Holds,
}

/// A state's sources.
pub(crate) type Holds = [Option<Hold>; sources::USES];

/// How a TCP connection begins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Begin {
    Plain,
    /// `modulate state`: by how much the numbers of who began it are moved.
    Moved(u32),
    /// `synproxy state`: the filter answers with this number, and asks for
    /// segments no larger than this.
    Proxied(u32, u16),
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
        let bound = self.bound.get();
        bound.is_none_or(|b| b.iter().any(|b| b == interface))
    }

    /// The one interface it is good on, if there is one.
    pub(crate) fn bound(&self) -> Option<&[u8]> {
        self.bound.get().map(|[b, _]| b.as_slice())
    }

    /// The interface it began on, or, bound since, the other it is good on
    /// (`orig_kif`).
    pub(crate) fn first_on(&self) -> &[u8] {
        self.bound.get().map_or(&self.interface, |[_, b]| b)
    }

    /// Makes it good on `to` only, unless it is bound already.
    pub(crate) fn bind(&self, to: [&[u8]; 2]) {
        if self.bound.get().is_none() {
            // Another packet's may be the first.
            let _ = self.bound.set(to.map(<[u8]>::to_vec));
        }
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
        let there = self.bound() == o.bound();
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

    /// `pf_src_connlimit`: it is open: which limits of its source's that is
    /// over, if any.
    pub(crate) fn opened(&self, uptime: fn() -> u64) -> Option<[Option<Limited>; 2]> {
        let h = self.sources[For::Limit as usize].as_ref()?;
        let over = h.opened(&self.rule, uptime);
        (over != [None; 2]).then_some(over)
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

    /// A packet of its passed (`pf_counters_inc`), of `family`: for its rules
    /// and sources. [`Live::count`] is for itself.
    pub(crate) fn count(
        &self,
        world: &World,
        (mut out, family): (bool, u8),
        (len, now): (u32, u64),
    ) {
        let forward = self.is_forward(out, family);
        for h in self.sources.iter().flatten() {
            h.count(out, len);
        }
        // Both sides of this kind come in; it counts as one that goes out.
        if self.is_across() && !self.out {
            out = forward;
        }
        // From who began it, whichever way this one goes.
        let (before, after) = (self.key(self.out), self.key(!self.out));
        let pass = self.rule.set.action == action::PASS;
        let count = |r: &Rule, k: &Key| {
            let [a, b] = &k.addr;
            let ends = if self.out { [b, a] } else { [a, b] };
            world.count(r, ends, k.family, (out, pass), (len, now));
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
    /// The timestamps are not those of the connection.
    BadTimestamp,
    /// It is open now, and one too many of its source's: which limits it is
    /// over.
    Limited([Option<Limited>; 2]),
    /// The filter opens the connection itself: the packet goes no further,
    /// and this is to be sent.
    Proxied([Option<Say>; 2]),
}

/// A segment that the filter sends in the place of an end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Say {
    /// Whether it goes to who sent the one here, or on to the other.
    pub(crate) back: bool,
    pub(crate) seq: u32,
    pub(crate) ack: u32,
    pub(crate) flags: u8,
    pub(crate) window: u16,
    /// The largest segment it asks for, 0 for nothing said.
    pub(crate) size: u16,
    /// It is not filtered.
    pub(crate) free: bool,
}

/// What a segment is besides its numbers.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Around {
    /// It goes the way the first packet went, not only from that end.
    pub(crate) same_way: bool,
    /// It answers a cookie.
    pub(crate) cookie: bool,
    pub(crate) hops: u8,
    /// `set timeout tcp.tsdiff`.
    pub(crate) slack: u32,
    /// The uptime in milliseconds.
    pub(crate) clock: u64,
    pub(crate) random: fn() -> u32,
    pub(crate) uptime: fn() -> u64,
}

impl Live {
    /// Counts a packet of `len` bytes, `forward` if it goes the first one's
    /// way.
    pub(crate) fn count(&mut self, forward: bool, len: u32) {
        let way = usize::from(!forward);
        self.packets[way] += 1;
        self.bytes[way] += u64::from(len);
    }

    /// Moves it on by a packet at time `now`, `forward` if it goes the first
    /// one's way (`pf_test_state`).
    pub(crate) fn packet(
        &mut self,
        s: &State,
        forward: bool,
        t: Option<(&Segment, &Around, &mut edit::Segment)>,
        now: u64,
    ) -> Answer {
        if let Some((t, a, _)) = &t {
            let before = self.from.level;
            if let Some(say) = self.proxy(t, a) {
                // Its end is there, whatever becomes of the other.
                let there = before == level::PROXY_FROM && self.from.level != before;
                return match there.then(|| s.opened(a.uptime)).flatten() {
                    Some(over) => Answer::Limited(over),
                    None => Answer::Proxied(say),
                };
            }
        }
        let (from, to) = if forward {
            (&mut self.from, &mut self.to)
        } else {
            (&mut self.to, &mut self.from)
        };
        let Some((t, a, edit)) = t else {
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
        let syn = t.flags & (track::SYN | track::ACK) == track::SYN;
        if syn || a.cookie {
            let least = from.level.min(to.level);
            if least >= level::FIN_WAIT_2 {
                return Answer::Over;
            }
            if syn && least >= level::ESTABLISHED {
                return Answer::Again([to.next.wrapping_add(to.moved), from.next]);
            }
        }
        if !from.heard && to.moved != 0 && from.moved == 0 && !s.sloppy {
            // The other's are, so this one's are from its first on.
            from.moved = (a.random)().max(1);
        }
        let mut own = *t;
        if from.moved != 0 {
            edit.seq = Some([t.seq, t.seq.wrapping_add(from.moved)]);
        }
        if to.moved != 0 && t.flags & track::ACK != 0 {
            own.ack = t.ack.wrapping_sub(to.moved);
            edit.ack = Some([t.ack, own.ack]);
            edit.options.sack(to.moved);
        }
        if s.sloppy {
            track::sloppy(from, to, &own);
        } else {
            let before = (*from, *to);
            let fit = track::full(from, to, &own);
            match fit {
                Fit::In | Fit::Near => {}
                Fit::Out => return Answer::Bad,
                Fit::Clash => return Answer::Clash,
            }
            if let Some(stamps) = &s.stamps {
                let seen = Seen {
                    segment: t,
                    hops: a.hops,
                    levels: [before.0.level, before.1.level],
                    now: a.clock,
                    created: s.created * 1000,
                    slack: a.slack,
                    random: a.random,
                };
                let (o, by) = edit.options.parts();
                edit.hops = stamps.lock().pass(forward, &seen, o, by);
                if edit.hops.is_none() {
                    (*from, *to) = before;
                    return Answer::BadTimestamp;
                }
            }
            if fit == Fit::Near {
                return Answer::Pass;
            }
        }
        if [&self.from, &self.to].map(|p| p.level) == [level::ESTABLISHED; 2]
            && let Some(over) = s.opened(a.uptime)
        {
            return Answer::Limited(over);
        }
        self.timeout = track::timeout(&self.from, &self.to);
        self.seen = now;
        Answer::Pass
    }

    /// `pf_synproxy`: goes on opening a connection in the ends' places: what
    /// to send, or nothing if it is open. A host that cannot be reached at the
    /// address it gave never gets as far as the other end.
    fn proxy(&mut self, t: &Segment, a: &Around) -> Option<[Option<Say>; 2]> {
        use track::{ACK, FIN, RST, SYN};
        const NOTHING: [Option<Say>; 2] = [None; 2];
        let (from, to) = (&mut self.from, &mut self.to);
        // While it lasts `from.limit` is the number that was sent to `from`,
        // and `to.limit` that to `to`.
        let answers = t.ack == from.limit.wrapping_add(1) && t.seq == from.next.wrapping_add(1);
        let say = Say {
            back: true,
            seq: 0,
            ack: 0,
            flags: ACK,
            window: 0,
            size: 0,
            free: false,
        };
        if from.level == level::PROXY_FROM {
            if !a.same_way {
                return Some(NOTHING);
            }
            if t.flags & SYN != 0 {
                let again = Say {
                    seq: from.limit,
                    ack: t.seq.wrapping_add(1),
                    flags: SYN | ACK,
                    size: from.size,
                    free: true,
                    ..say
                };
                return Some([(t.seq == from.next).then_some(again), None]);
            }
            if t.flags & (ACK | RST | FIN) != ACK || !answers {
                return Some(NOTHING);
            }
            from.level = level::PROXY_TO;
        }
        if from.level != level::PROXY_TO {
            return None;
        }
        if a.same_way {
            if t.flags & (SYN | ACK) != ACK || !answers {
                return Some(NOTHING);
            }
            from.window = t.window.max(1);
            if to.limit == 1 {
                to.limit = (a.random)();
            }
            let syn = Say {
                back: false,
                seq: to.limit,
                flags: SYN,
                size: from.size,
                ..say
            };
            return Some([Some(syn), None]);
        }
        if t.flags & (SYN | ACK) != SYN | ACK || t.ack != to.limit.wrapping_add(1) {
            return Some(NOTHING);
        }
        to.window = t.window.max(1);
        to.next = t.seq;
        let done = [
            Some(Say {
                seq: t.ack,
                ack: t.seq.wrapping_add(1),
                window: from.window,
                ..say
            }),
            // Only now may it send: its window was none.
            Some(Say {
                back: false,
                seq: from.limit.wrapping_add(1),
                ack: from.next.wrapping_add(1),
                window: to.window,
                free: true,
                ..say
            }),
        ];
        from.moved = to.limit.wrapping_sub(from.next);
        to.moved = from.limit.wrapping_sub(to.next);
        from.limit = from.next.wrapping_add(to.window.into());
        to.limit = to.next.wrapping_add(from.window.into());
        for e in [from, to] {
            (e.scale, e.heard, e.level) = (0, true, level::ESTABLISHED);
        }
        Some(done)
    }

    /// A cookie came back from the end that began it, with a segment `t` that
    /// the filter has let make this state: the other end is to be asked, for
    /// segments of `size`.
    pub(crate) fn answered(&mut self, t: &Segment, size: u16) {
        let f = &mut self.from;
        f.limit = t.ack.wrapping_sub(1);
        f.next = t.seq.wrapping_sub(1);
        f.size = size;
        f.level = level::PROXY_TO;
        self.to.limit = 1;
    }

    /// Whether an end's numbers are others on their way.
    pub(crate) fn is_moved(&self) -> bool {
        self.from.moved != 0 || self.to.moved != 0
    }

    /// Whether the first one's connection is no longer half open, for the
    /// first time asked.
    fn opened(&mut self) -> bool {
        let open = (level::ESTABLISHED..=level::TIME_WAIT).contains(&self.from.level);
        open && core::mem::take(&mut self.half)
    }
}

/// One row, alone enough on its cache line that neighbors seldom meet.
type Row = SpinLock<Vec<Arc<State>>>;

/// A network stack's states.
pub(crate) struct States {
    rows: Box<[Row]>,
    seed: [u8; 16],
    count: AtomicUsize,
    /// TCP connections that did not open yet (`states_halfopen`).
    half: AtomicU64,
    /// Moved on with each sequence number chosen (`V_pf_tcp_iss_off`).
    moved: AtomicU32,
    /// The last id given; they start with the time, so that none is given
    /// twice over a restart.
    id: AtomicU64,
    /// Where the purge goes on.
    next: AtomicUsize,
    limit: AtomicU32,
    pub(crate) mappings: Arc<Mappings>,
    pub(crate) did: Did,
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
            half: AtomicU64::new(0),
            moved: AtomicU32::new(0),
            id: AtomicU64::new(start),
            next: AtomicUsize::new(0),
            limit: AtomicU32::new(DEFAULT_LIMITS[crate::Limit::States as usize]),
            mappings: Arc::default(),
            did: Did::default(),
        }
    }

    // Relaxed below: counts and a limit, none of which guards anything.

    pub(crate) fn len(&self) -> usize {
        self.count.load(Ordering::Relaxed)
    }

    pub(crate) fn half_open(&self) -> u64 {
        self.half.load(Ordering::Relaxed)
    }

    /// After a packet moved `l` on.
    pub(crate) fn note(&self, l: &mut Live) {
        if l.opened() {
            self.half.fetch_sub(1, Ordering::Relaxed);
        }
    }

    /// `pf_tcp_iss`: a first sequence number for a connection with `key`, for
    /// no other to guess, and past those it had before (RFC 6528).
    pub(crate) fn number(&self, key: &Key, random: fn() -> u32) -> u32 {
        let mut b = [0; 37];
        b[..16].copy_from_slice(&key.addr[0]);
        b[16..32].copy_from_slice(&key.addr[1]);
        b[32..34].copy_from_slice(&key.port[0].to_le_bytes());
        b[34..36].copy_from_slice(&key.port[1].to_le_bytes());
        // Unlike a row's.
        b[36] = 1;
        let h = u32::try_from(siphash24(&self.seed, &b) >> 32).unwrap_or(0);
        let on = self.moved.fetch_add(4096, Ordering::Relaxed);
        h.wrapping_add(on).wrapping_add(random() & 4095)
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
        self.did.add(Did::SEARCHES);
        let row = self.rows[key.row(&self.seed)].lock();
        // One of this interface alone comes before one of any, and last one
        // between families, both of whose sides are on one side of the host.
        let mut found: Option<(u8, &Arc<State>)> = None;
        for s in row.iter().filter(|s| s.is_on(interface) && !s.is_gone()) {
            let rank = if s.key(out) == key {
                if s.bound().is_some() {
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
        self.did.add(Did::SEARCHES);
        let row = self.rows[key.row(&self.seed)].lock();
        let mut all = ways
            .iter()
            .flat_map(|out| row.iter().filter(|s| s.key(*out) == key && !s.is_gone()));
        let first = Arc::clone(all.next()?);
        Some((first, all.next().is_some()))
    }

    /// `pf_find_state_all_exists`.
    pub(crate) fn exists(&self, key: &Key, out: bool) -> bool {
        self.did.add(Did::SEARCHES);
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
        let (mut from, to, timeout) = match (&n.segment, n.wire.proto) {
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
        match n.begin {
            Begin::Plain => {}
            Begin::Moved(by) => from.moved = by,
            Begin::Proxied(seq, size) => {
                (from.level, from.limit, from.size) = (level::PROXY_FROM, seq, size);
            }
        }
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
            bound: Once::new(),
            sloppy: n.rule.set.flags & flag::SLOPPY != 0,
            rule: Arc::clone(n.rule),
            anchor: n.anchor.cloned(),
            matched: n.matched.iter().map(|r| Arc::clone(r)).collect(),
            plain: n.wire == n.stack
                && n.nat.is_none()
                && n.rule.set.rate.limit == 0
                && n.acts.asks_nothing(),
            acts: n.acts,
            created: now,
            stamps: n.stamps,
            sources: n.sources,
            live: SpinLock::new(Live {
                half: n.segment.is_some(),
                from,
                to,
                timeout,
                seen: now,
                packets: [0; 2],
                bytes: [0; 2],
            }),
        });
        if let Some(b) = n.bound {
            s.bind([b, n.interface]);
        }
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
        if n.segment.is_some() {
            self.half.fetch_add(1, Ordering::Relaxed);
        }
        self.did.add(Did::INSERTS);
        s.rules().for_each(|r| r.did.state_made());
        s.sources.iter().flatten().for_each(Hold::keep);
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
        if core::mem::take(&mut old.live.lock().half) {
            self.half.fetch_sub(1, Ordering::Relaxed);
        }
        self.count.fetch_sub(1, Ordering::Relaxed);
        self.did.add(Did::REMOVALS);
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
