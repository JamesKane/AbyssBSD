// SPDX-License-Identifier: ISC
// Copyright (C) 2015-2021 Jason A. Donenfeld <Jason@zx2c4.com>. All Rights Reserved.
// Copyright (C) 2019-2021 Matt Dunwoodie <ncon@noconroy.net>
// Copyright (c) 2026 The AbyssBSD Project
//! What keeps a flood of handshake messages from costing much. Each has a
//! first code, which takes the receiver's public key to make. Under load the
//! receiver wants a second one, made with a cookie that it sends to the
//! address that the message seemed to come from; and one address is heard so
//! many times a second only.
//!
//! Behavior reference: sys/dev/wg/wg_cookie.c.

use alloc::collections::BTreeMap;

use abi::errno::Errno;
use crypto::blake2s::Blake2s;
use crypto::chacha20poly1305::{TAG, x};
use sync::{PreemptLock, SpinLock};

use crate::{Env, Key, SECOND, Secret};

/// Bytes in a code, and in a cookie.
pub const MAC: usize = 16;
/// Bytes in a cookie's nonce.
pub const NONCE: usize = x::NONCE;
/// Bytes in a sealed cookie.
pub const SEALED: usize = MAC + TAG;

const SECRET_MAX_AGE: u64 = 120 * SECOND;
/// A cookie is not used for the last moments of its life.
const SECRET_LATENCY: u64 = 5 * SECOND;

/// What an initiation costs, of what an address gathers in time: twenty in a
/// second, and five at once.
const COST: u64 = SECOND / 20;
const MOST: u64 = COST * 5;
const ENTRIES: usize = (1 << 13) * 8;
/// An address not heard for so long is forgotten; it has gathered [`MOST`].
const ENTRY_TIMEOUT: u64 = SECOND;

/// The two codes at the end of a handshake message.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Macs {
    pub mac1: [u8; MAC],
    pub mac2: [u8; MAC],
}

/// Where a message seems to come from: address and port, as in the packet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    V4([u8; 4], [u8; 2]),
    V6([u8; 16], [u8; 2]),
}

/// The keys that a public key gives.
#[derive(Clone, Debug)]
struct Keys {
    mac1: Secret<32>,
    cookie: Secret<32>,
}

impl Keys {
    fn of(public: &Key) -> Self {
        let one = |label: &[u8]| {
            let mut h = Blake2s::<32>::new();
            h.update(label);
            h.update(public);
            Secret(h.finish())
        };
        Self {
            mac1: one(b"mac1----"),
            cookie: one(b"cookie--"),
        }
    }

    fn mac1(&self, message: &[u8]) -> [u8; MAC] {
        let mut h = Blake2s::keyed(&self.mac1.0);
        h.update(message);
        h.finish()
    }
}

fn mac2(cookie: &[u8; MAC], message: &[u8], mac1: &[u8; MAC]) -> [u8; MAC] {
    let mut h = Blake2s::keyed(cookie);
    h.update(message);
    h.update(mac1);
    h.finish()
}

#[derive(Debug, Default)]
struct Given {
    /// The peer's cookie, and since when it is here.
    cookie: Option<(Secret<MAC>, u64)>,
    /// The first code last sent, until a cookie came for it.
    sent: Option<[u8; MAC]>,
}

/// Makes the codes for one peer (`struct cookie_maker`).
#[derive(Debug)]
pub struct Maker {
    keys: Keys,
    given: SpinLock<Given>,
}

impl Maker {
    /// For the peer with public key `public`.
    #[must_use]
    pub fn new(public: &Key) -> Self {
        Self {
            keys: Keys::of(public),
            given: SpinLock::new(Given::default()),
        }
    }

    /// The codes for `message` (`cookie_maker_mac`).
    #[must_use]
    pub fn macs(&self, message: &[u8], env: &Env<'_>) -> Macs {
        let mac1 = self.keys.mac1(message);
        let cookie = {
            let mut g = self.given.lock();
            g.sent = Some(mac1);
            if g.cookie
                .as_ref()
                .is_some_and(|c| env.is_past(Some(c.1), SECRET_MAX_AGE - SECRET_LATENCY))
            {
                g.cookie = None;
            }
            g.cookie.as_ref().map(|c| c.0.clone())
        };
        let mac2 = cookie.map_or([0; MAC], |c| mac2(&c.0, message, &mac1));
        Macs { mac1, mac2 }
    }

    /// The peer sent a cookie (`cookie_maker_consume_payload`).
    ///
    /// # Errors
    ///
    /// `ETIMEDOUT` if nothing was sent that it could be for, `EINVAL` if it
    /// is not genuine.
    pub fn consume(
        &self,
        nonce: &[u8; NONCE],
        sealed: &[u8; SEALED],
        env: &Env<'_>,
    ) -> Result<(), Errno> {
        let sent = self.given.lock().sent.ok_or(Errno::ETIMEDOUT)?;
        let (mut cookie, mut tag) = (Secret([0; MAC]), [0; TAG]);
        cookie.0.copy_from_slice(&sealed[..MAC]);
        tag.copy_from_slice(&sealed[MAC..]);
        if !x::open(&self.keys.cookie.0, nonce, &sent, &mut cookie.0, &tag) {
            return Err(Errno::EINVAL);
        }
        let mut g = self.given.lock();
        g.cookie = Some((cookie, env.now));
        g.sent = None;
        Ok(())
    }
}

/// Checks the codes of what arrives (`struct cookie_checker`).
#[derive(Debug)]
pub struct Checker {
    keys: SpinLock<Option<Keys>>,
    /// What cookies are made with, and since when.
    secret: SpinLock<Option<(Secret<32>, u64)>>,
}

impl Default for Checker {
    fn default() -> Self {
        Self::new()
    }
}

impl Checker {
    /// One that nothing passes: this side has no key yet.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            keys: SpinLock::new(None),
            secret: SpinLock::new(None),
        }
    }

    /// This side's public key (`cookie_checker_update`).
    pub fn set_public(&self, public: Option<&Key>) {
        let keys = public.map(Keys::of);
        let old = core::mem::replace(&mut *self.keys.lock(), keys);
        drop(old);
    }

    fn cookie(&self, from: &Source, env: &Env<'_>) -> Secret<MAC> {
        let secret = {
            let mut s = self.secret.lock();
            match &*s {
                Some((k, since)) if !env.is_past(Some(*since), SECRET_MAX_AGE) => k.clone(),
                _ => {
                    let k = Secret(env.bytes());
                    *s = Some((k.clone(), env.now));
                    k
                }
            }
        };
        let mut h = Blake2s::keyed(&secret.0);
        match from {
            Source::V4(a, port) => {
                h.update(a);
                h.update(port);
            }
            Source::V6(a, port) => {
                h.update(a);
                h.update(port);
            }
        }
        Secret(h.finish())
    }

    /// The cookie for `from`, sealed for the sender of the message with the
    /// first code `mac1` (`cookie_checker_create_payload`); `None` without
    /// a key.
    #[must_use]
    pub fn give(
        &self,
        mac1: &[u8; MAC],
        from: &Source,
        env: &Env<'_>,
    ) -> Option<([u8; NONCE], [u8; SEALED])> {
        let keys = self.keys.lock().clone()?;
        let mut cookie = self.cookie(from, env);
        let nonce = env.bytes();
        let tag = x::seal(&keys.cookie.0, &nonce, mac1, &mut cookie.0);
        let mut sealed = [0; SEALED];
        sealed[..MAC].copy_from_slice(&cookie.0);
        sealed[MAC..].copy_from_slice(&tag);
        Some((nonce, sealed))
    }

    /// Whether `message` has the codes it should
    /// (`cookie_checker_validate_macs`); the second one, and how often its
    /// sender may be heard by `limit`, only if there is a limit.
    ///
    /// # Errors
    ///
    /// `EINVAL` if the first one is wrong. `EAGAIN` if the second one is:
    /// the sender is to be given a cookie. `ECONNREFUSED` if it is heard too
    /// often.
    pub fn check(
        &self,
        macs: &Macs,
        message: &[u8],
        from: &Source,
        limit: Option<(&Limiter, u32)>,
        env: &Env<'_>,
    ) -> Result<(), Errno> {
        let keys = self.keys.lock().clone().ok_or(Errno::EINVAL)?;
        if !crypto::ct_eq(&keys.mac1(message), &macs.mac1) {
            return Err(Errno::EINVAL);
        }
        let Some((limiter, vnet)) = limit else {
            return Ok(());
        };
        let cookie = self.cookie(from, env);
        if !crypto::ct_eq(&mac2(&cookie.0, message, &macs.mac1), &macs.mac2) {
            return Err(Errno::EAGAIN);
        }
        if limiter.is_allowed(vnet, from, env) {
            Ok(())
        } else {
            Err(Errno::ECONNREFUSED)
        }
    }
}

/// An address that is heard: its VNET's number, and an IPv4 address or the
/// first half of an IPv6 one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Heard {
    V4(u32, [u8; 4]),
    V6(u32, [u8; 8]),
}

#[derive(Debug)]
struct Entry {
    last: u64,
    tokens: u64,
}

#[derive(Debug)]
struct Table {
    entries: BTreeMap<Heard, Entry>,
    swept: u64,
}

/// How often addresses are heard (`struct ratelimit`), for all interfaces.
#[derive(Debug)]
pub struct Limiter(PreemptLock<Table>);

impl Default for Limiter {
    fn default() -> Self {
        Self::new()
    }
}

impl Limiter {
    /// One that has heard nothing.
    #[must_use]
    pub const fn new() -> Self {
        Self(PreemptLock::new(Table {
            entries: BTreeMap::new(),
            swept: 0,
        }))
    }

    /// `ratelimit_allow`: whether a message from `from`, in VNET `vnet`, is
    /// heard now.
    #[must_use]
    pub fn is_allowed(&self, vnet: u32, from: &Source, env: &Env<'_>) -> bool {
        let who = match from {
            Source::V4(a, _) => Heard::V4(vnet, *a),
            Source::V6(a, _) => {
                let mut half = [0; 8];
                half.copy_from_slice(&a[..8]);
                Heard::V6(vnet, half)
            }
        };
        let mut t = self.0.lock();
        if env.is_past(Some(t.swept), ENTRY_TIMEOUT) {
            t.sweep(env);
        }
        if let Some(e) = t.entries.get_mut(&who) {
            let gathered = env.now.saturating_sub(e.last);
            e.last = env.now;
            e.tokens = e.tokens.saturating_add(gathered).min(MOST);
            let enough = e.tokens >= COST;
            if enough {
                e.tokens -= COST;
            }
            return enough;
        }
        if t.entries.len() >= ENTRIES {
            return false;
        }
        t.entries.insert(
            who,
            Entry {
                last: env.now,
                tokens: MOST - COST,
            },
        );
        true
    }

    /// Forgets the addresses not heard lately (`ratelimit_gc`), and says
    /// whether any are left.
    pub fn sweep(&self, env: &Env<'_>) -> bool {
        let mut t = self.0.lock();
        t.sweep(env);
        !t.entries.is_empty()
    }
}

impl Table {
    fn sweep(&mut self, env: &Env<'_>) {
        self.swept = env.now;
        self.entries
            .retain(|_, e| !env.is_past(Some(e.last), ENTRY_TIMEOUT));
    }
}
