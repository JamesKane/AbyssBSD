// SPDX-License-Identifier: ISC
// Copyright (C) 2015-2021 Jason A. Donenfeld <Jason@zx2c4.com>. All Rights Reserved.
// Copyright (C) 2019-2021 Matt Dunwoodie <ncon@noconroy.net>
// Copyright (c) 2019-2020 Rubicon Communications, LLC (Netgate)
// Copyright (c) 2021 Kyle Evans <kevans@FreeBSD.org>
// Copyright (c) 2022 The FreeBSD Foundation
// Copyright (c) 2026 The AbyssBSD Project
//! The timers of each peer: another handshake if one is not answered, or if
//! nothing comes back; something empty to send so that the other side knows
//! that this one is there; and the end of keys that are too old.
//!
//! A timer is the time it is due, or 0. Most of them are set again for each
//! packet, long before they are due: that only writes the new time, and the
//! thread that waits for the earliest finds, once it wakes, that there is
//! nothing to do yet.
//!
//! Behavior reference: sys/dev/wg/if_wg.c (`wg_timers_*`).

use alloc::sync::Arc;
use core::sync::atomic::{AtomicU64, Ordering};

use crate::SECOND;
use crate::device::{self, Device, Peer, Remote};
use crate::noise::{KEEPALIVE_TIMEOUT, REJECT_AFTER_TIME, REKEY_TIMEOUT};
use crate::work::{self, Work, env, hooks};

const MS: u64 = SECOND / 1000;
/// `REKEY_TIMEOUT_JITTER`.
const JITTER: u64 = 334;
/// `MAX_TIMER_HANDSHAKES`.
const MAX_HANDSHAKES: u32 = 90 / 5;

/// Which timer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Timer {
    /// Something was sent, and nothing came back since.
    NewHandshake,
    /// Something was received, and nothing sent since.
    SendKeepalive,
    /// A handshake was begun.
    RetryHandshake,
    /// The last pair of keys was made long ago.
    ZeroKeys,
    /// Something is sent this often in any case.
    Persistent,
}

/// All of them.
const TIMERS: [Timer; 5] = [
    Timer::NewHandshake,
    Timer::SendKeepalive,
    Timer::RetryHandshake,
    Timer::ZeroKeys,
    Timer::Persistent,
];

/// When the earliest is due, or sooner.
static NEXT: AtomicU64 = AtomicU64::new(u64::MAX);

/// When [`run`] is to be called next.
pub fn next() -> u64 {
    NEXT.load(Ordering::Acquire)
}

/// Does what is due.
pub fn run() {
    // Taken before the timers are looked at: one set meanwhile counts anew.
    NEXT.store(u64::MAX, Ordering::SeqCst);
    let now = env().now;
    for d in device::all() {
        for r in d.remotes() {
            for t in TIMERS {
                let at = &r.peer.timers[t as usize];
                let due = at.load(Ordering::SeqCst);
                if due == 0 {
                    continue;
                }
                if due > now {
                    NEXT.fetch_min(due, Ordering::SeqCst);
                } else if at
                    .compare_exchange(due, 0, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
                    && r.peer.is_enabled()
                {
                    d.expired(&r, t);
                }
            }
        }
    }
}

/// Up to [`JITTER`] milliseconds, so that two sides do not begin at once.
fn jitter() -> u64 {
    let mut b = [0; 2];
    (hooks().random)(&mut b);
    u64::from(u16::from_ne_bytes(b)) % JITTER * MS
}

impl Peer {
    // SeqCst, all of these: a timer set while they are being disabled is
    // seen by one or the other.
    pub(crate) fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::SeqCst)
    }

    fn is_set(&self, t: Timer) -> bool {
        self.timers[t as usize].load(Ordering::Relaxed) != 0
    }

    fn set(&self, t: Timer, after: u64) {
        if !self.is_enabled() {
            return;
        }
        let due = env().now + after;
        self.timers[t as usize].store(due, Ordering::SeqCst);
        if !self.is_enabled() {
            self.clear(t);
            return;
        }
        if NEXT.load(Ordering::SeqCst) > due && NEXT.fetch_min(due, Ordering::SeqCst) > due {
            (hooks().timer_kick)();
        }
    }

    fn clear(&self, t: Timer) {
        let t = &self.timers[t as usize];
        // Mostly it is not set, and the line stays shared.
        if t.load(Ordering::Relaxed) != 0 {
            t.store(0, Ordering::SeqCst);
        }
    }

    /// `wg_timers_disable`.
    pub(crate) fn disable(&self) {
        self.enabled.store(false, Ordering::SeqCst);
        self.another_keepalive.store(false, Ordering::Relaxed);
        for t in TIMERS {
            self.clear(t);
        }
    }

    /// `wg_timers_event_data_sent`.
    pub(crate) fn data_sent(&self) {
        if !self.is_set(Timer::NewHandshake) {
            let after = (REKEY_TIMEOUT + KEEPALIVE_TIMEOUT) * SECOND;
            self.set(Timer::NewHandshake, after + jitter());
        }
    }

    /// `wg_timers_event_data_received`.
    pub(crate) fn data_received(&self) {
        if self.is_set(Timer::SendKeepalive) {
            self.another_keepalive.store(true, Ordering::Relaxed);
        } else {
            self.set(Timer::SendKeepalive, KEEPALIVE_TIMEOUT * SECOND);
        }
    }

    /// `wg_timers_event_any_authenticated_packet_sent` and `_traversal`.
    pub(crate) fn sent(&self) {
        self.clear(Timer::SendKeepalive);
        self.passed();
    }

    /// `wg_timers_event_any_authenticated_packet_received` and `_traversal`.
    pub(crate) fn received(&self) {
        self.clear(Timer::NewHandshake);
        self.passed();
    }

    fn passed(&self) {
        let every = self.interval.load(Ordering::Relaxed);
        if every > 0 {
            self.set(Timer::Persistent, u64::from(every) * SECOND);
        }
    }

    /// `wg_timers_event_handshake_initiated`.
    pub(crate) fn initiated(&self) {
        self.set(Timer::RetryHandshake, REKEY_TIMEOUT * SECOND + jitter());
    }

    /// `wg_timers_event_session_derived`.
    pub(crate) fn session_derived(&self) {
        self.set(Timer::ZeroKeys, REJECT_AFTER_TIME * 3 * SECOND);
    }
}

impl Device {
    /// `wg_timers_enable`.
    pub(crate) fn enable(self: &Arc<Self>, r: &Arc<Remote>) {
        r.peer.enabled.store(true, Ordering::SeqCst);
        self.persist(r);
    }

    /// `wg_timers_set_persistent_keepalive`.
    pub(crate) fn set_interval(self: &Arc<Self>, r: &Arc<Remote>, every: u16) {
        if r.peer.interval.swap(every, Ordering::Relaxed) != every && r.peer.is_enabled() {
            self.persist(r);
        }
    }

    /// `wg_timers_run_persistent_keepalive`.
    fn persist(self: &Arc<Self>, r: &Arc<Remote>) {
        if r.peer.interval.load(Ordering::Relaxed) > 0 {
            self.send_keepalive(r);
        }
    }

    /// `wg_timers_event_handshake_complete`.
    pub(crate) fn completed(self: &Arc<Self>, r: &Arc<Remote>) {
        if !r.peer.is_enabled() {
            return;
        }
        r.peer.clear(Timer::RetryHandshake);
        r.peer.retries.store(0, Ordering::Relaxed);
        *r.peer.completed.lock() = env().real;
        self.keep_alive(r);
    }

    /// `wg_timers_event_want_initiation`.
    pub(crate) fn want_handshake(self: &Arc<Self>, r: &Arc<Remote>) {
        if r.peer.is_enabled() {
            r.peer.retries.store(0, Ordering::Relaxed);
            self.begin(r);
        }
    }

    /// `wg_timers_run_send_initiation`: a thread of its own begins one,
    /// unless there was one just now.
    fn begin(self: &Arc<Self>, r: &Arc<Remote>) {
        if r.may_initiate(&env()) && !r.peer.initiating.swap(true, Ordering::AcqRel) {
            work::post(Work::Initiate(Arc::clone(self), Arc::clone(r)));
        }
    }

    /// `wg_timers_run_send_keepalive`.
    fn keep_alive(self: &Arc<Self>, r: &Arc<Remote>) {
        self.send_keepalive(r);
        if r.peer.is_enabled() && r.peer.another_keepalive.swap(false, Ordering::Relaxed) {
            r.peer.set(Timer::SendKeepalive, KEEPALIVE_TIMEOUT * SECOND);
        }
    }

    fn expired(self: &Arc<Self>, r: &Arc<Remote>, t: Timer) {
        match t {
            Timer::NewHandshake => {
                r.peer.clear_source();
                self.want_handshake(r);
            }
            Timer::SendKeepalive => self.keep_alive(r),
            Timer::RetryHandshake => {
                if r.peer.retries.load(Ordering::Relaxed) <= MAX_HANDSHAKES {
                    r.peer.retries.fetch_add(1, Ordering::Relaxed);
                    r.peer.clear_source();
                    self.begin(r);
                    return;
                }
                // It is given up, with what waited for it.
                r.peer.clear(Timer::SendKeepalive);
                r.peer.unstage();
                if !r.peer.is_set(Timer::ZeroKeys) {
                    r.peer.session_derived();
                }
            }
            Timer::ZeroKeys => r.clear_pairs(&self.local),
            Timer::Persistent => self.persist(r),
        }
    }
}
