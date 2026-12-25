// SPDX-License-Identifier: ISC
// Copyright (C) 2015-2021 Jason A. Donenfeld <Jason@zx2c4.com>. All Rights Reserved.
// Copyright (C) 2019-2021 Matt Dunwoodie <ncon@noconroy.net>
// Copyright (c) 2019-2020 Rubicon Communications, LLC (Netgate)
// Copyright (c) 2021 Kyle Evans <kevans@FreeBSD.org>
// Copyright (c) 2022 The FreeBSD Foundation
// Copyright (c) 2026 The AbyssBSD Project
//! What is done apart from the thread that finds it to do: packets are
//! sealed and opened on every CPU, and handshakes, whose arithmetic takes
//! its time and its stack, are never worked out in the middle of a send.
//!
//! The kernel's threads call [`work`] while there [`is_work`], and
//! [`crate::timers::run`] when a timer is due.
//!
//! Behavior reference: sys/dev/wg/if_wg.c (`wg_tqg` and its tasks).

use alloc::collections::VecDeque;
use alloc::sync::Arc;

use sync::PreemptLock;

use crate::Env;
use crate::device::{Device, Remote, Way};

/// What the kernel does for this crate.
#[derive(Debug)]
pub struct Hooks {
    /// Nanoseconds since boot.
    pub now: fn() -> u64,
    /// Nanoseconds since the epoch.
    pub realtime: fn() -> u64,
    /// Fills a buffer with random bytes.
    pub random: fn(&mut [u8]),
    /// There is work: wakes a thread for it.
    pub kick: fn(),
    /// A timer is due sooner than the one waited for.
    pub timer_kick: fn(),
    /// How many threads there are for [`work`].
    pub threads: fn() -> usize,
}

static HOOKS: sync::Once<Hooks> = sync::Once::new();

/// Sets them, before the first interface is made.
pub fn set_hooks(h: Hooks) {
    let _ = HOOKS.set(h);
}

pub(crate) fn hooks() -> &'static Hooks {
    HOOKS
        .get()
        .unwrap_or_else(|| unreachable!("set before there is an interface"))
}

pub(crate) fn env() -> Env<'static> {
    let h = hooks();
    let real = (h.realtime)();
    Env {
        now: (h.now)(),
        real: (
            real / crate::SECOND,
            u32::try_from(real % crate::SECOND).unwrap_or(0),
        ),
        random: &h.random,
    }
}

/// Something to do.
#[derive(Debug)]
pub(crate) enum Work {
    /// Packets to seal, or to open.
    Crypt(Arc<Device>, Way),
    /// Messages of handshakes that arrived.
    Handshakes(Arc<Device>),
    /// A handshake to begin.
    Initiate(Arc<Device>, Arc<Remote>),
}

static QUEUE: PreemptLock<VecDeque<Work>> = PreemptLock::new(VecDeque::new());

pub(crate) fn post(w: Work) {
    QUEUE.lock().push_back(w);
    (hooks().kick)();
}

/// Whether there is something to do.
pub fn is_work() -> bool {
    !QUEUE.lock().is_empty()
}

/// Does one thing, and says whether there was one. Holding no lock.
pub fn work() -> bool {
    let w = QUEUE.lock().pop_front();
    match w {
        Some(Work::Crypt(d, way)) => d.crypt(way),
        Some(Work::Handshakes(d)) => d.handshakes(),
        Some(Work::Initiate(d, r)) => d.initiate(&r),
        None => return false,
    }
    true
}
