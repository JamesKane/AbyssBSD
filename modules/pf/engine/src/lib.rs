// SPDX-License-Identifier: BSD-2-Clause
//! The packet filter `pf` (docs/PF.md): one [`Pf`] for each network stack,
//! and what `pfctl` asks of it. `modules/pf` is `pf.ko` around it.
//!
//! A rule that asks for anything it does not do yet is refused when it is
//! loaded (`rule::Settings::check`).
//!
//! Behavior reference: sys/netpfil/pf/pf.c, pf_ioctl.c, pf_nl.c and
//! pf_syncookies.c, sys/netpfil/pf/pf.h, all of release/15.2.0.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

mod across;
#[cfg(test)]
mod across_tests;
mod control;
mod eval;
mod filter;
#[cfg(test)]
mod filter_tests;
mod ifaces;
mod nat;
#[cfg(test)]
mod nat_tests;
mod osfp;
mod packet;
mod places;
mod pools;
mod prefixes;
mod rewrite;
mod rule;
mod rulesets;
#[cfg(test)]
mod state_tests;
mod states;
#[cfg(test)]
mod table_tests;
mod tablectl;
mod tables;
mod tags;
#[cfg(test)]
mod tests;
mod track;
mod turn;
mod wire;

pub use control::{MAX_COUNT, User, WRITE};

use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use abi::errno::Errno;
use mbuf::Packet;
use net::Vnet;
use net::pfil::{Answer, At, Filter, Point, Verdict};
use net::view::Published;
use sync::{Once, SpinLock};

/// The time of day, in seconds.
fn now() -> u64 {
    u64::try_from(net::realtime()).unwrap_or(0)
}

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

/// Which of [`LIMIT_COUNTERS`] (`LCNT_*`).
#[derive(Clone, Copy, Debug)]
enum Limited {
    /// A rule's `max`.
    States = 0,
}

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

/// What the filter needs of the kernel around it.
#[derive(Clone, Copy, Debug)]
pub struct Host {
    /// `arc4random`.
    pub random: fn() -> u32,
    /// Tells whoever calls [`Stacks::answer`] that there is something to
    /// send.
    pub kick: fn(),
    /// Sleeps until the condition holds: it is looked at first, and again
    /// after each `wake`.
    pub wait: fn(&mut dyn FnMut() -> bool),
    pub wake: fn(),
    /// The uptime in milliseconds.
    pub clock: fn() -> u64,
}

/// The packet filter of one network stack.
pub struct Pf {
    settings: SpinLock<Settings>,
    rulesets: SpinLock<rulesets::Rulesets>,
    /// The filter rules in force and what their tables hold: replaced under
    /// `rulesets`.
    world: Published<eval::World>,
    /// Made when it is first started: they take some megabytes.
    states: Once<states::States>,
    host: Host,
    /// Whose turn it is to change rules and tables.
    turns: turn::Turns,
    /// What is to be sent (`V_pf_sendqueue`).
    answers: SpinLock<Vec<Answer>>,
    fingerprints: SpinLock<osfp::Fingerprints>,
    interfaces: SpinLock<ifaces::Interfaces>,
    /// Whether any is marked `set skip`.
    skipping: AtomicBool,
    reasons: Counters<17>,
    limit_counters: Counters<10>,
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
    /// `pfattach_vnet`: stopped, with the default settings.
    #[must_use]
    pub fn new(host: Host) -> Self {
        Self {
            answers: SpinLock::new(Vec::new()),
            turns: turn::Turns::default(),
            settings: SpinLock::new(Settings {
                running: false,
                since: 0,
                // `PF_DEBUG_URGENT`.
                debug: 1,
                // What names this host to others.
                hostid: (host.random)(),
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
            world: Published::new(eval::World::default()),
            states: Once::new(),
            host,
            fingerprints: SpinLock::new(osfp::Fingerprints::new()),
            interfaces: SpinLock::new(ifaces::Interfaces::new()),
            skipping: AtomicBool::new(false),
            reasons: Counters::new(REASONS),
            limit_counters: Counters::new(LIMIT_COUNTERS),
            node_counters: Counters::new(TABLE_COUNTERS),
        }
    }

    /// `pf_start`: from here on `vnet`'s packets pass through it.
    ///
    /// # Errors
    ///
    /// `EEXIST` if they do already.
    pub fn start(self: &Arc<Self>, vnet: &Vnet) -> Result<(), Errno> {
        if self.states.get().is_none() {
            // Before the lock; another's, made meanwhile, is as good.
            let _ = self.states.set(states::States::new(self.host.random));
        }
        let mut s = self.settings.lock();
        if s.running {
            return Err(Errno::EEXIST);
        }
        if let Some(t) = self.states.get() {
            t.set_limit(s.limits[Limit::States as usize]);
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
    fn skips(&self, i: &net::view::IfView) -> bool {
        // Relaxed: in force for packets that start after it.
        self.skipping.load(Ordering::Relaxed) && self.interfaces.lock().is_skipped(&i.names)
    }
}

impl Filter for Pf {
    fn check(&self, vnet: &Arc<Vnet>, at: At, m: Packet) -> Verdict {
        self.test(vnet, at, m)
    }
}

/// The filters of all network stacks (`VNET_DEFINE`'s part), each made
/// when something first asks for it.
pub struct Stacks {
    all: SpinLock<Vec<(Weak<Vnet>, Arc<Pf>)>>,
    host: Host,
}

impl core::fmt::Debug for Stacks {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Stacks").finish_non_exhaustive()
    }
}

impl Stacks {
    #[must_use]
    pub const fn new(host: Host) -> Self {
        Self {
            all: SpinLock::new(Vec::new()),
            host,
        }
    }

    /// Forgets the filters of stacks that are gone, once their hooks have
    /// let go. A filter has much to free, so not under the lock.
    fn tidy(&self) {
        loop {
            let dead = {
                let mut all = self.all.lock();
                let gone = |(v, pf): &(Weak<Vnet>, Arc<Pf>)| {
                    !Vnet::is_alive(v) && Arc::strong_count(pf) == 1
                };
                all.iter().position(gone).map(|i| all.swap_remove(i))
            };
            if dead.is_none() {
                return;
            }
        }
    }

    /// `vnet`'s.
    pub fn of(&self, vnet: &Arc<Vnet>) -> Arc<Pf> {
        self.tidy();
        // Made before the lock: at worst for nothing.
        let fresh = Arc::new(Pf::new(self.host));
        let mut all = self.all.lock();
        let me = vnet.weak();
        if let Some((_, pf)) = all.iter().find(|(v, _)| v.ptr_eq(&me)) {
            return Arc::clone(pf);
        }
        all.push((me, Arc::clone(&fresh)));
        drop(all);
        // What another one counted, before the module was unloaded.
        ifaces::forget_counts(vnet);
        fresh
    }

    /// `pf_intr`: sends what the filters answer.
    pub fn answer(&self) {
        let mut all = Vec::new();
        for (v, pf) in self.all.lock().iter() {
            all.push((v.clone(), Arc::clone(pf)));
        }
        for (v, pf) in all {
            let answers = core::mem::take(&mut *pf.answers.lock());
            if let Some(v) = v.upgrade() {
                for a in answers {
                    net::pfil::answer(&v, a);
                }
            }
        }
    }

    /// `pf_purge_thread`'s work: to be called every tenth of a second.
    pub fn purge(&self) {
        self.tidy();
        let mut all = Vec::new();
        for (_, pf) in self.all.lock().iter() {
            all.push(Arc::clone(pf));
        }
        let now = net::uptime();
        for pf in all {
            if let Some(states) = pf.states.get() {
                let timeouts = pf.settings.lock().timeouts;
                states.purge(now, timeouts);
            }
            // If another is changing them, the next time will do.
            if pf.rulesets.lock().lingers()
                && let Some(turn) = pf.try_turn()
                && turn.prepare(rulesets::Rulesets::settle)
            {
                turn.publish();
            }
        }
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
