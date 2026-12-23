// SPDX-License-Identifier: BSD-2-Clause
//! The packet filter `pf` (docs/PF.md): one [`Pf`] for each network stack,
//! and what `pfctl` asks of it. `modules/pf` is `pf.ko` around it.
//!
//! So far it filters without states. A rule that asks for anything it does
//! not do yet is refused when it is loaded (`rule::Settings::check`).
//!
//! Behavior reference: sys/netpfil/pf/pf.c, pf_ioctl.c, pf_nl.c and
//! pf_syncookies.c, sys/netpfil/pf/pf.h, all of release/15.2.0.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

mod control;
mod eval;
#[cfg(test)]
mod filter_tests;
mod ifaces;
mod osfp;
mod packet;
mod rule;
mod rulesets;
#[cfg(test)]
mod tests;
mod wire;

pub use control::{User, WRITE};

use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use abi::errno::Errno;
use mbuf::{Packet, flags};
use net::Vnet;
use net::pfil::{At, Dir, Filter, Point, Verdict};
use net::view::{self, Published};
use sync::SpinLock;

/// How long things are remembered, in seconds, and when a filling table
/// shortens that (`PFTM_*`, below `PFTM_MAX`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Timeout {
    TcpFirstPacket = 0,
    TcpOpening,
    TcpEstablished,
    TcpClosing,
    TcpFinWait,
    TcpClosed,
    UdpFirstPacket,
    UdpSingle,
    UdpMultiple,
    IcmpFirstPacket,
    IcmpErrorReply,
    OtherFirstPacket,
    OtherSingle,
    OtherMultiple,
    Frag,
    /// How often expired states are looked for.
    Interval,
    AdaptiveStart,
    AdaptiveEnd,
    SrcNode,
    TsDiff,
    SctpFirstPacket,
    SctpOpening,
    SctpEstablished,
    SctpClosing,
    SctpClosed,
}

const TIMEOUTS: usize = Timeout::SctpClosed as usize + 1;

/// The timeouts a stack starts with (`PFTM_*_VAL`, `PFSTATE_ADAPT_*`), in
/// [`Timeout`]'s order.
const DEFAULT_TIMEOUTS: [u32; TIMEOUTS] = [
    120,
    30,
    24 * 60 * 60,
    15 * 60,
    45,
    90,
    60,
    30,
    60,
    20,
    10,
    60,
    30,
    60,
    60,
    10,
    60_000,
    120_000,
    0,
    30,
    120,
    30,
    24 * 60 * 60,
    15 * 60,
    90,
];

/// What there may be at most of (`PF_LIMIT_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Limit {
    States = 0,
    SrcNodes,
    Frags,
    TableEntries,
    Anchors,
    EthAnchors,
}

const LIMITS: usize = Limit::EthAnchors as usize + 1;

/// `PFSTATE_HIWAT`, `PFSNODE_HIWAT`, `PFFRAG_FRENT_HIWAT`,
/// `PFR_KENTRY_HIWAT`, `PF_ANCHOR_HIWAT` twice.
const DEFAULT_LIMITS: [u32; LIMITS] = [100_000, 10_000, 5_000, 200_000, 512, 512];

/// Why packets were dropped (`PFRES_NAMES`).
const REASONS: [&str; 17] = [
    "match",
    "bad-offset",
    "fragment",
    "short",
    "normalize",
    "memory",
    "bad-timestamp",
    "congestion",
    "ip-option",
    "proto-cksum",
    "state-mismatch",
    "state-insert",
    "state-limit",
    "src-limit",
    "synproxy",
    "map-failed",
    "translate",
];

/// Which limit was met (`KLCNT_NAMES`).
const LIMIT_COUNTERS: [&str; 10] = [
    "max states per rule",
    "max-src-states",
    "max-src-nodes",
    "max-src-conn",
    "max-src-conn-rate",
    "overload table insertion",
    "overload flush states",
    "synfloods detected",
    "syncookies sent",
    "syncookies validated",
];

/// What the state table and the source node table did (`FCNT_NAMES`,
/// which names both).
const TABLE_COUNTERS: [&str; 3] = ["searches", "inserts", "removals"];

/// Counters with their names.
#[derive(Debug)]
struct Counters<const N: usize> {
    names: [&'static str; N],
    at: [AtomicU64; N],
}

impl<const N: usize> Counters<N> {
    fn new(names: [&'static str; N]) -> Self {
        Self {
            names,
            at: core::array::from_fn(|_| AtomicU64::new(0)),
        }
    }

    fn clear(&self) {
        for c in &self.at {
            // Relaxed: counts, read for display.
            c.store(0, Ordering::Relaxed);
        }
    }

    fn add(&self, i: usize) {
        if let Some(c) = self.at.get(i) {
            c.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn values(&self) -> impl Iterator<Item = (&'static str, u64)> {
        self.names
            .iter()
            .zip(&self.at)
            .map(|(n, c)| (*n, c.load(Ordering::Relaxed)))
    }
}

/// When SYNs are answered with a cookie rather than a state
/// (`PF_SYNCOOKIES_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Syncookies {
    Never,
    Always,
    /// While more than `high` states are half open, until fewer than
    /// `low` are.
    Adaptive,
}

/// What `pfctl` sets, apart from rules (`struct pf_kstatus` and the
/// default rule's timeouts).
#[derive(Clone, Debug)]
struct Settings {
    running: bool,
    /// The uptime at which it last started, stopped or was cleared.
    since: u64,
    debug: u32,
    /// In the network's order, as `pfctl` gives it.
    hostid: u32,
    /// `PF_REASS_*`.
    reassemble: u32,
    keep_counters: bool,
    /// `set loginterface`'s interface.
    interface: Vec<u8>,
    timeouts: [u32; TIMEOUTS],
    limits: [u32; LIMITS],
    syncookies: Syncookies,
    cookies_high: u32,
    cookies_low: u32,
    /// Over the main rules (`pf_chksum`).
    checksum: [u8; 16],
}

/// The packet filter of one network stack.
pub struct Pf {
    settings: SpinLock<Settings>,
    rulesets: SpinLock<rulesets::Rulesets>,
    /// The filter rules in force: replaced under `rulesets`.
    program: Published<eval::Program>,
    /// `arc4random`.
    random: fn() -> u32,
    fingerprints: SpinLock<osfp::Fingerprints>,
    interfaces: SpinLock<ifaces::Interfaces>,
    /// Whether any is marked `set skip`.
    skipping: AtomicBool,
    reasons: Counters<17>,
    limit_counters: Counters<10>,
    state_counters: Counters<3>,
    node_counters: Counters<3>,
}

impl core::fmt::Debug for Pf {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Pf").finish_non_exhaustive()
    }
}

/// Where it looks at packets.
const POINTS: [Point; 2] = [Point::Ip, Point::Ip6];

impl Pf {
    /// `pfattach_vnet`: stopped, with the default settings. `random` is
    /// `arc4random`.
    #[must_use]
    pub fn new(random: fn() -> u32) -> Self {
        Self {
            settings: SpinLock::new(Settings {
                running: false,
                since: 0,
                // `PF_DEBUG_URGENT`.
                debug: 1,
                // What names this host to others.
                hostid: random(),
                reassemble: 0,
                keep_counters: false,
                interface: Vec::new(),
                timeouts: DEFAULT_TIMEOUTS,
                limits: DEFAULT_LIMITS,
                syncookies: Syncookies::Adaptive,
                // `PF_SYNCOOKIES_HIWATPCT` and `_LOWATPCT` of a limit that
                // `pfattach_vnet` sets only after it: FreeBSD's are 0 too,
                // until `set syncookies adaptive` names some.
                cookies_high: 0,
                cookies_low: 0,
                checksum: [0; 16],
            }),
            rulesets: SpinLock::new(rulesets::Rulesets::new()),
            program: Published::new(eval::Program::default()),
            random,
            fingerprints: SpinLock::new(osfp::Fingerprints::new()),
            interfaces: SpinLock::new(ifaces::Interfaces::new()),
            skipping: AtomicBool::new(false),
            reasons: Counters::new(REASONS),
            limit_counters: Counters::new(LIMIT_COUNTERS),
            state_counters: Counters::new(TABLE_COUNTERS),
            node_counters: Counters::new(TABLE_COUNTERS),
        }
    }

    /// `pf_start`: from here on `vnet`'s packets pass through it.
    ///
    /// # Errors
    ///
    /// `EEXIST` if they do already.
    pub fn start(self: &Arc<Self>, vnet: &Vnet) -> Result<(), Errno> {
        let mut s = self.settings.lock();
        if s.running {
            return Err(Errno::EEXIST);
        }
        for p in POINTS {
            vnet.pfil.add(p, Arc::clone(self) as Arc<dyn Filter>);
        }
        s.running = true;
        s.since = net::uptime();
        Ok(())
    }

    /// `pf_stop`: its rules and states stay.
    ///
    /// # Errors
    ///
    /// `ENOENT` if it is not running.
    pub fn stop(self: &Arc<Self>, vnet: &Vnet) -> Result<(), Errno> {
        let mut s = self.settings.lock();
        if !s.running {
            return Err(Errno::ENOENT);
        }
        let me = Arc::clone(self) as Arc<dyn Filter>;
        for p in POINTS {
            vnet.pfil.remove(p, &me);
        }
        s.running = false;
        s.since = net::uptime();
        Ok(())
    }
}

impl Pf {
    /// Whether `set skip` is on `i` or a group of its.
    fn skips(&self, i: &view::IfView) -> bool {
        // Relaxed: in force for packets that start after it.
        self.skipping.load(Ordering::Relaxed)
            && self.interfaces.lock().is_skipped(i.names.name.as_bytes())
    }
}

impl Filter for Pf {
    /// `pf_test`.
    fn check(&self, vnet: &Arc<Vnet>, at: At, mut m: Packet) -> Verdict {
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
            Err(why) => {
                self.reasons.add(why as usize);
                return Verdict::Dropped;
            }
        };
        if matches!(p.head, packet::Head::Tcp { .. }) && packet::clean_tcp(&mut m, p.off).is_err() {
            self.reasons.add(packet::Reason::Memory as usize);
            return Verdict::Dropped;
        }
        let program = self.program.get(&section);
        let mut pass = true;
        let mut options = false;
        let mut too_long = false;
        if !program.is_empty() {
            let received = v.by_index(m.hdr.rcvif);
            // Anchors without end (`PF_TEST_FAIL`).
            let Some(found) = program.ask(&p, on, received, self.random) else {
                return Verdict::Dropped;
            };
            let rules = found.matched.iter().copied().chain(found.rule);
            let mut table = rule::OWN_TABLE;
            let mut most = 0;
            for r in rules {
                let s = &r.set;
                options |= s.allow_options != 0;
                if s.rtable != rule::OWN_TABLE {
                    table = s.rtable;
                }
                if s.max_packet_size != 0 {
                    most = u32::from(s.max_packet_size);
                }
            }
            pass = found
                .rule
                .is_none_or(|r| r.set.action != rule::action::DROP);
            if pass && let Ok(t) = u16::try_from(table) {
                m.hdr.fib = t;
            }
            too_long = pass && most != 0 && p.total > most;
            // `pf_counters_inc`: a rule that passes does not count what was
            // dropped after all.
            let dropping = found
                .rule
                .is_some_and(|r| r.set.action == rule::action::DROP);
            if dropping || !(too_long || (p.options && !options)) {
                let rules = found.matched.iter().copied();
                for r in rules.chain(found.anchor).chain(found.rule) {
                    r.did.matched(out, p.total);
                }
            }
        }
        self.reasons.add(packet::Reason::Match as usize);
        if !pass && p.head == packet::Head::Fragment {
            self.reasons.add(packet::Reason::Fragment as usize);
        }
        if pass && p.options && !options {
            self.reasons.add(packet::Reason::IpOption as usize);
            pass = false;
        }
        if too_long {
            self.reasons.add(packet::Reason::Normalize as usize);
            pass = false;
        }
        if pass {
            Verdict::Pass(m)
        } else {
            Verdict::Dropped
        }
    }
}

/// The filters of all network stacks (`VNET_DEFINE`'s part), each made
/// when something first asks for it.
pub struct Stacks {
    all: SpinLock<Vec<(Weak<Vnet>, Arc<Pf>)>>,
    /// `arc4random`.
    random: fn() -> u32,
}

impl core::fmt::Debug for Stacks {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Stacks").finish_non_exhaustive()
    }
}

impl Stacks {
    #[must_use]
    pub const fn new(random: fn() -> u32) -> Self {
        Self {
            all: SpinLock::new(Vec::new()),
            random,
        }
    }

    /// `vnet`'s.
    pub fn of(&self, vnet: &Arc<Vnet>) -> Arc<Pf> {
        // Made before the lock: at worst for nothing.
        let fresh = Arc::new(Pf::new(self.random));
        let mut all = self.all.lock();
        // A stack that is gone takes its filter with it, once its hooks
        // have let go.
        all.retain(|(v, pf)| Vnet::is_alive(v) || Arc::strong_count(pf) > 1);
        let me = vnet.weak();
        if let Some((_, pf)) = all.iter().find(|(v, _)| v.ptr_eq(&me)) {
            return Arc::clone(pf);
        }
        all.push((me, Arc::clone(&fresh)));
        fresh
    }

    /// `pf_unload`'s and `pf_unload_vnet`'s part: stops every filter and
    /// waits, calling `pause`, until nothing uses one. Nothing may ask for
    /// one meanwhile.
    pub fn shut(&self, pause: &mut dyn FnMut()) {
        let all = core::mem::take(&mut *self.all.lock());
        for (vnet, pf) in &all {
            if let Some(v) = vnet.upgrade() {
                let _ = pf.stop(&v);
            }
        }
        for (_, pf) in all {
            // The hooks' lists go after a grace period; a stack that is
            // going drops its own.
            // Not until nothing is deferred at all, which on a busy
            // machine may be never.
            while Arc::strong_count(&pf) > 1 {
                net::view::reclaim(pause);
                pause();
            }
        }
    }
}
