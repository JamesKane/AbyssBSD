// SPDX-License-Identifier: BSD-2-Clause
//! Who needs the engines' registers awake. The parts nobody needs sleep, and
//! when nobody needs any, so do the engines.

use i915::rest;
use i915::wake::{self, Parts};
use sync::SpinLock;

use crate::machine::Io;

/// How long nobody must have needed a part before it may sleep: to wake it
/// takes some 50 us.
const IDLE_NS: u64 = 2_000_000;

#[derive(Debug, Default)]
struct Held {
    users: [u32; 3],
    /// Since when a part has no user.
    since_ns: [u64; 3],
    /// Kept awake.
    parts: Parts,
    /// The engines may sleep as a whole.
    may_rest: bool,
    rests: bool,
    /// The hardware's count at the last look, and all until then.
    count: u32,
    slept_us: u64,
    /// How often they were put to sleep.
    times: u64,
}

impl Held {
    fn count(&mut self, io: &Io) {
        if let Some(now) = rest::slept(io) {
            self.slept_us += rest::micros(self.count, now);
            self.count = now;
        }
    }
}

/// The last lock of any.
pub(super) struct Awake {
    io: Io,
    held: SpinLock<Held>,
}

/// Parts are awake while it lives.
pub(super) struct Up<'a>(&'a Awake, Parts);

impl Drop for Up<'_> {
    fn drop(&mut self) {
        self.0.put(self.1);
    }
}

impl Awake {
    /// All parts must be awake; they stay so until [`Awake::look`].
    pub(super) fn new(io: &Io) -> Self {
        let held = Held {
            parts: Parts::ALL,
            count: rest::slept(io).unwrap_or(0),
            ..Held::default()
        };
        Self {
            io: io.clone(),
            held: SpinLock::new(held),
        }
    }

    fn pause(&self) -> impl Fn(u32) + '_ {
        |us| self.io.0.delay_us(us)
    }

    /// Keeps `parts` awake until as many [`Awake::put`].
    pub(super) fn take(&self, parts: Parts) {
        let mut h = self.held.lock();
        for n in (0..3).filter(|n| parts.has(*n)) {
            h.users[n] += 1;
        }
        let more = parts.without(h.parts);
        if more.is_none() {
            return;
        }
        // An engine that does not wake up looks like one that hangs, and is
        // reset as such.
        if wake::hold_more(&self.io, more, &self.pause()).is_err() {
            self.io.0.log(format_args!("the engines do not wake up"));
            return;
        }
        h.parts = h.parts.and(more);
        if h.rests {
            rest::end(&self.io);
            h.rests = false;
            h.count(&self.io);
        }
    }

    pub(super) fn put(&self, parts: Parts) {
        let mut h = self.held.lock();
        for n in (0..3).filter(|n| parts.has(*n)) {
            h.users[n] = h.users[n].saturating_sub(1);
            if h.users[n] == 0 {
                h.since_ns[n] = self.io.0.now_ns();
            }
        }
    }

    /// Awake while the result lives.
    pub(super) fn up(&self, parts: Parts) -> Up<'_> {
        self.take(parts);
        Up(self, parts)
    }

    /// After a reset of everything, which took the requests with it. The
    /// caller has all parts.
    pub(super) fn again(&self) -> Result<(), wake::Asleep> {
        let mut h = self.held.lock();
        wake::hold(&self.io, &self.pause())?;
        h.parts = Parts::ALL;
        if h.may_rest {
            rest::enable(&self.io);
        }
        Ok(())
    }

    /// Lets the engines sleep from now on when nobody needs them; whether
    /// they can. The caller has all parts.
    pub(super) fn allow_rest(&self) -> bool {
        let mut h = self.held.lock();
        h.may_rest = !rest::is_spoilt(&self.io);
        if h.may_rest {
            rest::enable(&self.io);
        }
        h.may_rest
    }

    /// Lets go of the parts that had no user for a while, but not of the last
    /// if `not_all`. When to look again, if there is a reason to.
    pub(super) fn look(&self, not_all: bool) -> Option<u64> {
        let mut h = self.held.lock();
        let now = self.io.0.now_ns();
        let mut next: Option<u64> = None;
        let mut over = Parts::NONE;
        for n in (0..3).filter(|n| h.parts.has(*n) && h.users[*n] == 0) {
            let idle = now.saturating_sub(h.since_ns[n]);
            if idle >= IDLE_NS {
                over = over.and(Parts::one(n));
            } else {
                let wait = IDLE_NS - idle;
                next = Some(next.map_or(wait, |w| w.min(wait)));
            }
        }
        if over.is_none() {
            // Somebody has them for a moment, and tells nobody when it ends.
            return next.or((!not_all && !h.parts.is_none()).then_some(IDLE_NS));
        }
        if h.parts.without(over).is_none() {
            if not_all {
                return Some(IDLE_NS);
            }
            if h.may_rest && rest::is_spoilt(&self.io) {
                h.may_rest = false;
                rest::disable(&self.io);
                self.io.0.log(format_args!(
                    "what the engines keep asleep is spoilt: they stay awake"
                ));
            }
            if h.may_rest {
                h.count(&self.io);
                rest::begin(&self.io);
                h.rests = true;
                h.times += 1;
            }
        }
        wake::release(&self.io, over);
        h.parts = h.parts.without(over);
        next.or((!not_all && !h.parts.is_none()).then_some(IDLE_NS))
    }

    /// The driver goes: as firmware had it.
    pub(super) fn end(&self) {
        self.take(Parts::ALL);
        let mut h = self.held.lock();
        rest::disable(&self.io);
        h.may_rest = false;
        wake::release(&self.io, Parts::ALL);
        h.parts = Parts::NONE;
    }

    /// For how long they slept in all, in milliseconds, and how often.
    pub(super) fn slept(&self) -> Option<(u64, u64)> {
        let mut h = self.held.lock();
        h.count(&self.io);
        h.may_rest.then_some((h.slept_us / 1000, h.times))
    }
}
