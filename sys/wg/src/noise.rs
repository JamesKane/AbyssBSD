// SPDX-License-Identifier: ISC
// Copyright (C) 2015-2021 Jason A. Donenfeld <Jason@zx2c4.com>. All Rights Reserved.
// Copyright (C) 2019-2021 Matt Dunwoodie <ncon@noconroy.net>
// Copyright (c) 2022 The FreeBSD Foundation
// Copyright (c) 2026 The AbyssBSD Project
//! The handshake `Noise_IKpsk2_25519_ChaChaPoly_BLAKE2s`, and the pairs of
//! keys that it leaves.
//!
//! A [`Local`] is an interface's identity with the peers it knows, a
//! [`Remote`] one of these. A handshake takes a message each way, and gives
//! both a [`Keypair`]. The one that began has it as its current one at once,
//! the other as its next one until something arrives under it. The one
//! before stays for what is still under way.
//!
//! The Diffie-Hellman steps run with no lock held: what they give is taken
//! only if the handshake is still the one they were for. (FreeBSD holds the
//! peer's lock over them.) Locks are taken in the order identity, handshake,
//! pairs, index.
//!
//! Behavior reference: sys/dev/wg/wg_noise.c.

use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use abi::errno::Errno;
use crypto::blake2s::Blake2s;
use crypto::chacha20poly1305::{self as aead, Stream, TAG};
use crypto::{hmac, x25519};
use sync::SpinLock;

use crate::{Env, Key, SECOND, Secret};

const HANDSHAKE_NAME: &[u8] = b"Noise_IKpsk2_25519_ChaChaPoly_BLAKE2s";
const IDENTIFIER_NAME: &[u8] = b"WireGuard v1 zx2c4 Jason@zx2c4.com";

/// Bytes in the time that an initiation carries.
pub const TIMESTAMP: usize = 12;

/// The nonces that a pair remembers, and how far one may be behind.
const COUNTER_BITS: u64 = 8192;
const WINDOW: u64 = COUNTER_BITS - 64;

const REKEY_AFTER_MESSAGES: u64 = 1 << 60;
pub(crate) const REJECT_AFTER_MESSAGES: u64 = u64::MAX - WINDOW - 1;
const REKEY_AFTER_TIME: u64 = 120 * SECOND;
/// Seconds after which a pair is of no use.
pub const REJECT_AFTER_TIME: u64 = 180;
/// Seconds between two initiations.
pub const REKEY_TIMEOUT: u64 = 5;
/// Seconds of silence after which something is sent.
pub const KEEPALIVE_TIMEOUT: u64 = 10;
/// A peer's initiations are taken fifty times in a second.
const REJECT_INTERVAL: u64 = SECOND / 50;
/// The bits of a time's nanoseconds that are told: `floor(log2())` of the
/// above are not.
const TIME_MASK: u32 = !((1 << 24) - 1);

const MAX_REMOTES: usize = 1 << 20;
const SHARDS: usize = 64;

/// An interface's keys.
#[derive(Debug)]
struct Identity {
    private: Secret<32>,
    public: Key,
}

/// What an index in a message names.
#[derive(Debug)]
enum Named<P> {
    Handshake(Arc<Remote<P>>),
    Keypair(Arc<Keypair<P>>),
}

/// The handshakes and pairs with indexes in one part of the table.
type Shard<P> = SpinLock<Vec<(u32, Named<P>)>>;

/// An interface's identity, and its peers, with a `P` for each.
pub struct Local<P> {
    identity: SpinLock<Option<Arc<Identity>>>,
    remotes: SpinLock<BTreeMap<Key, Arc<Remote<P>>>>,
    /// Handshakes and pairs by index, in parts by its low bits so that peers
    /// do not wait for each other.
    index: [Shard<P>; SHARDS],
}

impl<P> core::fmt::Debug for Local<P> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Local").finish_non_exhaustive()
    }
}

/// The state that both sides keep the same, step by step: the chaining key,
/// and the hash of all that was said.
#[derive(Clone, Debug)]
struct Symmetric {
    ck: Secret<32>,
    hash: [u8; 32],
}

/// A handshake under way.
#[derive(Clone, Debug)]
struct Handshake {
    local_index: u32,
    sym: Symmetric,
    side: Side,
}

#[derive(Clone, Debug)]
enum Side {
    /// This side began, with this ephemeral secret.
    Initiator(Secret<32>),
    /// The other did, with this index and this ephemeral public key.
    Responder(u32, Key),
}

#[derive(Debug, Default)]
struct RemoteState {
    handshake: Option<Handshake>,
    last_sent: Option<u64>,
    last_init_recv: Option<u64>,
    timestamp: [u8; TIMESTAMP],
    psk: Option<Secret<32>>,
    /// What this side's key and the peer's share, and with which identity.
    shared: Option<(Arc<Identity>, Option<Secret<32>>)>,
}

#[derive(Debug)]
struct Pairs<P> {
    next: Option<Arc<Keypair<P>>>,
    current: Option<Arc<Keypair<P>>>,
    previous: Option<Arc<Keypair<P>>>,
}

/// A peer.
#[derive(Debug)]
pub struct Remote<P> {
    public: Key,
    /// The interface's side of it.
    pub peer: P,
    state: SpinLock<RemoteState>,
    pairs: SpinLock<Pairs<P>>,
}

/// The nonces that arrived: the highest and one, and which of those before.
struct Received {
    next: u64,
    seen: [u64; (COUNTER_BITS / 64) as usize],
}

/// The keys to one session with a peer.
pub struct Keypair<P> {
    remote: Arc<Remote<P>>,
    local_index: u32,
    /// The peer's index for it, which its messages are to carry.
    pub remote_index: u32,
    can_send: AtomicBool,
    is_initiator: bool,
    born: u64,
    send: Secret<32>,
    recv: Secret<32>,
    nonce: AtomicU64,
    received: SpinLock<Received>,
}

impl<P> core::fmt::Debug for Keypair<P> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Keypair")
            .field("local_index", &self.local_index)
            .field("remote_index", &self.remote_index)
            .finish_non_exhaustive()
    }
}

/// The first message of a handshake, but for its frame.
#[derive(Clone, Debug)]
pub struct Initiation {
    pub sender: u32,
    pub ephemeral: Key,
    /// The sender's public key, sealed.
    pub fixed: [u8; 32 + TAG],
    /// The time, sealed.
    pub timestamp: [u8; TIMESTAMP + TAG],
}

/// The second message of a handshake, but for its frame.
#[derive(Clone, Debug)]
pub struct Response {
    pub sender: u32,
    pub receiver: u32,
    pub ephemeral: Key,
    /// Nothing, sealed.
    pub nothing: [u8; TAG],
}

fn hash(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Blake2s::<32>::new();
    for p in parts {
        h.update(p);
    }
    h.finish()
}

/// `noise_kdf`: `N` keys from the chaining key `ck` and `input`.
fn kdf<const N: usize>(ck: &[u8; 32], input: &[u8]) -> [Secret<32>; N] {
    let mac = |key: &[u8; 32], a: &[u8], b: &[u8]| {
        let mut m = hmac::Key::<Blake2s<32>>::new(key).start();
        m.update(a);
        m.update(b);
        Secret(m.finish())
    };
    let root = mac(ck, input, &[]);
    let mut last: Option<Secret<32>> = None;
    let mut n = 0;
    core::array::from_fn(|_| {
        n += 1;
        let before = last.as_ref().map_or(&[][..], |l| &l.0);
        let k = mac(&root.0, before, &[n]);
        last = Some(k.clone());
        k
    })
}

impl Symmetric {
    /// `noise_param_init`, for the holder of `responder` to answer.
    fn new(responder: &Key) -> Self {
        let ck = hash(&[HANDSHAKE_NAME]);
        let mut s = Self {
            hash: hash(&[&ck, IDENTIFIER_NAME]),
            ck: Secret(ck),
        };
        s.mix_hash(responder);
        s
    }

    fn mix_hash(&mut self, data: &[u8]) {
        self.hash = hash(&[&self.hash, data]);
    }

    /// `noise_msg_ephemeral`.
    fn mix_ephemeral(&mut self, public: &Key) {
        self.mix_hash(public);
        let [ck] = kdf(&self.ck.0, public);
        self.ck = ck;
    }

    /// `noise_mix_dh` and `noise_mix_ss`: with what a Diffie-Hellman step
    /// gave. The key is for the next piece sealed.
    fn mix_key(&mut self, shared: Option<Secret<32>>) -> Result<Secret<32>, Errno> {
        let shared = shared.ok_or(Errno::EINVAL)?;
        let [ck, key] = kdf(&self.ck.0, &shared.0);
        self.ck = ck;
        Ok(key)
    }

    /// `noise_mix_psk`; no key is one of zeros.
    fn mix_psk(&mut self, psk: Option<&Secret<32>>) -> Secret<32> {
        let [ck, mixed, key] = kdf(&self.ck.0, psk.map_or(&[0; 32], |k| &k.0));
        self.ck = ck;
        self.mix_hash(&mixed.0);
        key
    }

    /// `noise_msg_encrypt`: `N` bytes, then their tag, make `M`.
    fn seal<const N: usize, const M: usize>(
        &mut self,
        key: &Secret<32>,
        data: &[u8; N],
    ) -> [u8; M] {
        const { assert!(M == N + TAG) };
        let mut out = [0; M];
        let (text, tag) = out.split_at_mut(N);
        text.copy_from_slice(data);
        // Each key seals one piece, so the nonce is always 0.
        tag.copy_from_slice(&aead::seal(&key.0, &nonce(0), &self.hash, text));
        self.mix_hash(&out);
        out
    }

    /// `noise_msg_decrypt`.
    fn open<const N: usize, const M: usize>(
        &mut self,
        key: &Secret<32>,
        sealed: &[u8; M],
    ) -> Result<[u8; N], Errno> {
        const { assert!(M == N + TAG) };
        let (mut text, mut tag) = ([0; N], [0; TAG]);
        text.copy_from_slice(&sealed[..N]);
        tag.copy_from_slice(&sealed[N..]);
        if !aead::open(&key.0, &nonce(0), &self.hash, &mut text, &tag) {
            return Err(Errno::EINVAL);
        }
        self.mix_hash(sealed);
        Ok(text)
    }
}

/// Counter `n` as ChaCha20-Poly1305 takes it.
fn nonce(n: u64) -> [u8; aead::NONCE] {
    let mut b = [0; aead::NONCE];
    b[4..].copy_from_slice(&n.to_le_bytes());
    b
}

fn dh(secret: &Secret<32>, public: &Key) -> Option<Secret<32>> {
    x25519::shared(&secret.0, public).map(Secret)
}

/// `noise_tai64n_now`: the time in seconds and nanoseconds, big-endian, too
/// coarse to tell how long something took.
fn tai64n((sec, nsec): (u64, u32)) -> [u8; TIMESTAMP] {
    let mut b = [0; TIMESTAMP];
    b[..8].copy_from_slice(&(0x4000_0000_0000_000a_u64.wrapping_add(sec)).to_be_bytes());
    b[8..].copy_from_slice(&(nsec & TIME_MASK).to_be_bytes());
    b
}

impl<P> Default for Local<P> {
    fn default() -> Self {
        Self::new()
    }
}

impl<P> Local<P> {
    /// One without a key, and without peers.
    #[must_use]
    pub fn new() -> Self {
        Self {
            identity: SpinLock::new(None),
            remotes: SpinLock::new(BTreeMap::new()),
            index: [const { SpinLock::new(Vec::new()) }; SHARDS],
        }
    }

    /// `noise_local_private`: `private` is its key from now on. Handshakes
    /// under way end, and what is sent next needs a new one. One of zeros is
    /// none.
    pub fn set_private(&self, private: &Key) {
        let id = (!crypto::ct_eq(private, &[0; 32])).then(|| {
            let private = Secret(x25519::clamp(*private));
            let public = x25519::public(&private.0);
            Arc::new(Identity { private, public })
        });
        let old = core::mem::replace(&mut *self.identity.lock(), id);
        drop(old);
        let all: Vec<_> = self.remotes.lock().values().cloned().collect();
        for r in all {
            r.expire_current(self);
        }
    }

    /// Its public and its private key (`noise_local_keys`).
    #[must_use]
    pub fn keys(&self) -> Option<(Key, Key)> {
        let id = self.identity.lock().clone()?;
        Some((id.public, id.private.0))
    }

    fn identity(&self) -> Result<Arc<Identity>, Errno> {
        self.identity.lock().clone().ok_or(Errno::EINVAL)
    }

    fn is_identity(&self, id: &Arc<Identity>) -> bool {
        self.identity
            .lock()
            .as_ref()
            .is_some_and(|i| Arc::ptr_eq(i, id))
    }

    /// A peer with public key `public` (`noise_remote_alloc` and `_enable`).
    ///
    /// # Errors
    ///
    /// `EEXIST` if there is one, `ENOSPC` if there are too many.
    pub fn add(&self, public: Key, peer: P) -> Result<Arc<Remote<P>>, Errno> {
        let r = Arc::new(Remote {
            public,
            peer,
            state: SpinLock::new(RemoteState::default()),
            pairs: SpinLock::new(Pairs {
                next: None,
                current: None,
                previous: None,
            }),
        });
        let mut all = self.remotes.lock();
        if all.contains_key(&public) {
            return Err(Errno::EEXIST);
        }
        if all.len() >= MAX_REMOTES {
            return Err(Errno::ENOSPC);
        }
        all.insert(public, Arc::clone(&r));
        Ok(r)
    }

    /// The peer with public key `public` (`noise_remote_lookup`).
    #[must_use]
    pub fn by_key(&self, public: &Key) -> Option<Arc<Remote<P>>> {
        self.remotes.lock().get(public).cloned()
    }

    /// `noise_remote_free`: `r` is no peer any more, and its keys are gone.
    pub fn remove(&self, r: &Arc<Remote<P>>) {
        let gone = {
            let mut all = self.remotes.lock();
            let is = all.get(&r.public).is_some_and(|x| Arc::ptr_eq(x, r));
            if is { all.remove(&r.public) } else { None }
        };
        drop(gone);
        r.clear_handshake(self);
        r.clear_pairs(self);
    }

    fn shard(&self, index: u32) -> &Shard<P> {
        &self.index[index as usize % SHARDS]
    }

    /// The peer whose handshake or pair `index` is (`noise_remote_index`).
    #[must_use]
    pub fn by_index(&self, index: u32) -> Option<Arc<Remote<P>>> {
        let s = self.shard(index).lock();
        s.iter().find(|n| n.0 == index).map(|n| match &n.1 {
            Named::Handshake(r) => Arc::clone(r),
            Named::Keypair(k) => Arc::clone(&k.remote),
        })
    }

    /// The pair that `index` is (`noise_keypair_lookup`).
    #[must_use]
    pub fn keypair(&self, index: u32) -> Option<Arc<Keypair<P>>> {
        let s = self.shard(index).lock();
        s.iter().find(|n| n.0 == index).and_then(|n| match &n.1 {
            Named::Keypair(k) => Some(Arc::clone(k)),
            Named::Handshake(_) => None,
        })
    }

    /// A new index, of a handshake with `r`.
    fn new_index(&self, r: &Arc<Remote<P>>, env: &Env<'_>) -> u32 {
        loop {
            let index = u32::from_ne_bytes(env.bytes());
            let mut s = self.shard(index).lock();
            if s.iter().all(|n| n.0 != index) {
                s.push((index, Named::Handshake(Arc::clone(r))));
                return index;
            }
        }
    }

    fn forget(&self, index: u32) {
        let gone = {
            let mut s = self.shard(index).lock();
            let at = s.iter().position(|n| n.0 == index);
            at.map(|at| s.swap_remove(at))
        };
        drop(gone);
    }

    /// `noise_consume_initiation`: `m` arrived; the peer that it is from,
    /// which is to be answered.
    ///
    /// # Errors
    ///
    /// `EINVAL` if it is not from a peer, is not newer than its last, or came
    /// too soon after it.
    pub fn consume_initiation(
        &self,
        m: &Initiation,
        env: &Env<'_>,
    ) -> Result<Arc<Remote<P>>, Errno> {
        let id = self.identity()?;
        let mut sym = Symmetric::new(&id.public);
        sym.mix_ephemeral(&m.ephemeral);
        let key = sym.mix_key(dh(&id.private, &m.ephemeral))?;
        let from: Key = sym.open(&key, &m.fixed)?;
        let r = self.by_key(&from).ok_or(Errno::EINVAL)?;
        let key = sym.mix_key(r.shared(&id))?;
        let timestamp: [u8; TIMESTAMP] = sym.open(&key, &m.timestamp)?;

        let mut st = r.state.lock();
        // Not one that was there before, nor one of a flood.
        if timestamp <= st.timestamp {
            return Err(Errno::EINVAL);
        }
        st.timestamp = timestamp;
        if !env.is_past(st.last_init_recv, REJECT_INTERVAL) {
            return Err(Errno::EINVAL);
        }
        st.last_init_recv = Some(env.now);
        self.begin(&r, &mut st, env, |local_index| Handshake {
            local_index,
            sym,
            side: Side::Responder(m.sender, m.ephemeral),
        });
        drop(st);
        // Removed, or this side's key replaced, while that was found out.
        if !self.is_identity(&id) || !self.has(&r) {
            r.clear_handshake(self);
            return Err(Errno::EINVAL);
        }
        Ok(r)
    }

    fn has(&self, r: &Arc<Remote<P>>) -> bool {
        self.by_key(&r.public).is_some_and(|x| Arc::ptr_eq(&x, r))
    }

    /// Handshake `make(index)` with `r`, in place of any before it.
    fn begin(
        &self,
        r: &Arc<Remote<P>>,
        st: &mut RemoteState,
        env: &Env<'_>,
        make: impl FnOnce(u32) -> Handshake,
    ) -> u32 {
        if let Some(old) = st.handshake.take() {
            self.forget(old.local_index);
        }
        let index = self.new_index(r, env);
        st.handshake = Some(make(index));
        index
    }

    /// `noise_consume_response`: `m` arrived; the peer that it is from, with
    /// which there is a pair now.
    ///
    /// # Errors
    ///
    /// `EINVAL` if it answers no initiation of this side's.
    pub fn consume_response(&self, m: &Response, env: &Env<'_>) -> Result<Arc<Remote<P>>, Errno> {
        let r = {
            let s = self.shard(m.receiver).lock();
            s.iter().find_map(|n| match &n.1 {
                Named::Handshake(r) if n.0 == m.receiver => Some(Arc::clone(r)),
                _ => None,
            })
        };
        let r = r.ok_or(Errno::EINVAL)?;
        let id = self.identity()?;
        let (hs, psk) = {
            let st = r.state.lock();
            (st.handshake.clone(), st.psk.clone())
        };
        let hs = hs.filter(|h| h.local_index == m.receiver);
        let Some(Handshake {
            mut sym,
            side: Side::Initiator(e),
            ..
        }) = hs
        else {
            return Err(Errno::EINVAL);
        };
        sym.mix_ephemeral(&m.ephemeral);
        sym.mix_key(dh(&e, &m.ephemeral))?;
        sym.mix_key(dh(&id.private, &m.ephemeral))?;
        let key = sym.mix_psk(psk.as_ref());
        let []: [u8; 0] = sym.open(&key, &m.nothing)?;
        r.begin_session(self, m.receiver, m.sender, &sym, true, env)?;
        Ok(r)
    }
}

impl<P> Remote<P> {
    /// Its public key.
    #[must_use]
    pub const fn public(&self) -> &Key {
        &self.public
    }

    /// `noise_remote_set_psk`: the key that both sides were given besides.
    pub fn set_psk(&self, psk: Option<&Key>) {
        // One of zeros is none (`noise_remote_keys`).
        let psk = psk.filter(|k| !crypto::ct_eq(*k, &[0; 32]));
        let old = core::mem::replace(&mut self.state.lock().psk, psk.map(|k| Secret(*k)));
        drop(old);
    }

    /// That key, if there is one.
    #[must_use]
    pub fn psk(&self) -> Option<Key> {
        self.state.lock().psk.as_ref().map(|k| k.0)
    }

    /// What identity `id` shares with this peer, worked out once for each
    /// identity.
    fn shared(&self, id: &Arc<Identity>) -> Option<Secret<32>> {
        if let Some((with, s)) = &self.state.lock().shared
            && Arc::ptr_eq(with, id)
        {
            return s.clone();
        }
        let s = dh(&id.private, &self.public);
        self.state.lock().shared = Some((Arc::clone(id), s.clone()));
        s
    }

    /// Whether another initiation may be sent
    /// (`noise_remote_initiation_expired`).
    #[must_use]
    pub fn may_initiate(&self, env: &Env<'_>) -> bool {
        env.is_past(self.state.lock().last_sent, REKEY_TIMEOUT * SECOND)
    }

    /// `noise_remote_handshake_clear`: ends a handshake under way; another
    /// may begin at once.
    pub fn clear_handshake(&self, l: &Local<P>) {
        let mut st = self.state.lock();
        st.last_sent = None;
        if let Some(h) = st.handshake.take() {
            l.forget(h.local_index);
        }
    }

    /// `noise_remote_keypairs_clear`.
    pub fn clear_pairs(&self, l: &Local<P>) {
        let gone = {
            let mut p = self.pairs.lock();
            [p.next.take(), p.current.take(), p.previous.take()]
        };
        for k in gone.into_iter().flatten() {
            l.forget(k.local_index);
        }
    }

    /// `noise_remote_expire_current`: what arrives under its pairs is still
    /// taken, but nothing is sent under them.
    fn expire_current(&self, l: &Local<P>) {
        self.clear_handshake(l);
        let p = self.pairs.lock();
        for k in [&p.next, &p.current].into_iter().flatten() {
            k.can_send.store(false, Ordering::Relaxed);
        }
    }

    /// `noise_create_initiation`: the message that begins a handshake.
    ///
    /// # Errors
    ///
    /// `EINVAL` if `l` has no key, or the last one was less than
    /// [`REKEY_TIMEOUT`] ago.
    pub fn create_initiation(
        self: &Arc<Self>,
        l: &Local<P>,
        env: &Env<'_>,
    ) -> Result<Initiation, Errno> {
        let id = l.identity()?;
        if !self.may_initiate(env) {
            return Err(Errno::EINVAL);
        }
        let mut sym = Symmetric::new(&self.public);
        let e = Secret(x25519::clamp(env.bytes()));
        let ephemeral = x25519::public(&e.0);
        sym.mix_ephemeral(&ephemeral);
        let key = sym.mix_key(dh(&e, &self.public))?;
        let fixed = sym.seal(&key, &id.public);
        let key = sym.mix_key(self.shared(&id))?;
        let timestamp = sym.seal(&key, &tai64n(env.real));

        let mut st = self.state.lock();
        // Another may have begun one meanwhile.
        if !env.is_past(st.last_sent, REKEY_TIMEOUT * SECOND) {
            return Err(Errno::EINVAL);
        }
        st.last_sent = Some(env.now);
        let sender = l.begin(self, &mut st, env, |local_index| Handshake {
            local_index,
            sym,
            side: Side::Initiator(e),
        });
        drop(st);
        if !l.is_identity(&id) || !l.has(self) {
            self.clear_handshake(l);
            return Err(Errno::EINVAL);
        }
        Ok(Initiation {
            sender,
            ephemeral,
            fixed,
            timestamp,
        })
    }

    /// `noise_create_response`: the answer to the initiation last consumed.
    /// There is a pair then.
    ///
    /// # Errors
    ///
    /// `EINVAL` if there is none to answer.
    pub fn create_response(
        self: &Arc<Self>,
        l: &Local<P>,
        env: &Env<'_>,
    ) -> Result<Response, Errno> {
        let (hs, psk) = {
            let st = self.state.lock();
            (st.handshake.clone(), st.psk.clone())
        };
        let Some(Handshake {
            local_index,
            mut sym,
            side: Side::Responder(receiver, theirs),
        }) = hs
        else {
            return Err(Errno::EINVAL);
        };
        let e = Secret(x25519::clamp(env.bytes()));
        let ephemeral = x25519::public(&e.0);
        sym.mix_ephemeral(&ephemeral);
        sym.mix_key(dh(&e, &theirs))?;
        sym.mix_key(dh(&e, &self.public))?;
        let key = sym.mix_psk(psk.as_ref());
        let nothing = sym.seal(&key, &[]);
        self.begin_session(l, local_index, receiver, &sym, false, env)?;
        self.state.lock().last_sent = Some(env.now);
        Ok(Response {
            sender: local_index,
            receiver,
            ephemeral,
            nothing,
        })
    }

    /// `noise_begin_session` and `noise_add_new_keypair`: handshake
    /// `local_index` ends, and the pair that `sym` gives has its index.
    fn begin_session(
        self: &Arc<Self>,
        l: &Local<P>,
        local_index: u32,
        remote_index: u32,
        sym: &Symmetric,
        is_initiator: bool,
        env: &Env<'_>,
    ) -> Result<(), Errno> {
        let [first, second] = kdf(&sym.ck.0, &[]);
        let (send, recv) = if is_initiator {
            (first, second)
        } else {
            (second, first)
        };
        let k = Arc::new(Keypair {
            remote: Arc::clone(self),
            local_index,
            remote_index,
            can_send: AtomicBool::new(true),
            is_initiator,
            born: env.now,
            send,
            recv,
            nonce: AtomicU64::new(0),
            received: SpinLock::new(Received {
                next: 0,
                seen: [0; (COUNTER_BITS / 64) as usize],
            }),
        });
        let mut st = self.state.lock();
        // It was replaced or ended while the answer was worked out.
        if st
            .handshake
            .as_ref()
            .is_none_or(|h| h.local_index != local_index)
        {
            return Err(Errno::EINVAL);
        }
        st.handshake = None;
        let gone = {
            let mut p = self.pairs.lock();
            let p = &mut *p;
            if is_initiator {
                // One that the peer never used is the one before, rather
                // than the one it was to replace.
                let before = p.next.take();
                let current = p.current.replace(Arc::clone(&k));
                if before.is_some() {
                    [core::mem::replace(&mut p.previous, before), current]
                } else {
                    [core::mem::replace(&mut p.previous, current), None]
                }
            } else {
                [p.next.replace(Arc::clone(&k)), p.previous.take()]
            }
        };
        let was = {
            let mut s = l.shard(local_index).lock();
            s.iter_mut()
                .find(|n| n.0 == local_index)
                .map(|n| core::mem::replace(&mut n.1, Named::Keypair(k)))
        };
        drop(was);
        drop(st);
        for k in gone.into_iter().flatten() {
            l.forget(k.local_index);
        }
        Ok(())
    }

    /// The pair to send under (`noise_keypair_current`).
    #[must_use]
    pub fn current(&self, env: &Env<'_>) -> Option<Arc<Keypair<P>>> {
        let k = self.pairs.lock().current.clone()?;
        if !k.can_send.load(Ordering::Relaxed) {
            return None;
        }
        if env.is_past(Some(k.born), REJECT_AFTER_TIME * SECOND) {
            k.can_send.store(false, Ordering::Relaxed);
            return None;
        }
        Some(k)
    }

    /// Whether it is time for a new pair after something was sent
    /// (`noise_keep_key_fresh_send`).
    #[must_use]
    pub fn is_stale_to_send(&self, env: &Env<'_>) -> bool {
        self.is_stale(env, REKEY_AFTER_TIME, REKEY_AFTER_MESSAGES)
    }

    /// Whether it is after something was received
    /// (`noise_keep_key_fresh_recv`): soon there will be no time for it.
    #[must_use]
    pub fn is_stale_to_receive(&self, env: &Env<'_>) -> bool {
        let left = REJECT_AFTER_TIME - KEEPALIVE_TIMEOUT - REKEY_TIMEOUT;
        self.is_stale(env, left * SECOND, u64::MAX)
    }

    fn is_stale(&self, env: &Env<'_>, age: u64, messages: u64) -> bool {
        let p = self.pairs.lock();
        p.current.as_ref().is_some_and(|k| {
            k.can_send.load(Ordering::Relaxed)
                && (k.nonce.load(Ordering::Relaxed) > messages
                    || k.is_initiator && env.is_past(Some(k.born), age))
        })
    }
}

impl<P> Keypair<P> {
    /// The peer that it is with.
    #[must_use]
    pub const fn remote(&self) -> &Arc<Remote<P>> {
        &self.remote
    }

    /// `noise_keypair_received_with`: something arrived under it, so that
    /// the peer has it too. `true` if this side may send under it from now
    /// on, and did not before.
    pub fn received_with(self: &Arc<Self>, l: &Local<P>) -> bool {
        let old = {
            let mut p = self.remote.pairs.lock();
            let p = &mut *p;
            if p.next.as_ref().is_none_or(|n| !Arc::ptr_eq(n, self)) {
                return false;
            }
            let current = core::mem::replace(&mut p.current, p.next.take());
            core::mem::replace(&mut p.previous, current)
        };
        if let Some(k) = old {
            l.forget(k.local_index);
        }
        true
    }

    /// The nonce for the next message (`noise_keypair_nonce_next`); `None`
    /// if none may be sent under it any more.
    #[must_use]
    pub fn next_nonce(&self) -> Option<u64> {
        if !self.can_send.load(Ordering::Relaxed) {
            return None;
        }
        let n = self.nonce.fetch_add(1, Ordering::Relaxed);
        if n < REJECT_AFTER_MESSAGES {
            return Some(n);
        }
        self.can_send.store(false, Ordering::Relaxed);
        None
    }

    /// Whether a message with nonce `n`, which was found genuine, is there
    /// for the first time (`noise_keypair_nonce_check`).
    #[must_use]
    pub fn is_new(&self, n: u64) -> bool {
        let mut r = self.received.lock();
        let r = &mut *r;
        if r.next > REJECT_AFTER_MESSAGES || n >= REJECT_AFTER_MESSAGES {
            return false;
        }
        let n = n + 1;
        if n + WINDOW < r.next {
            return false;
        }
        let words = COUNTER_BITS / 64;
        #[allow(clippy::cast_possible_truncation, reason = "it is under 128")]
        let at = |word: u64| (word % words) as usize;
        if n > r.next {
            // The words between the highest so far and this one start anew.
            let (from, to) = (r.next / 64, n / 64);
            for w in 1..=(to - from).min(words) {
                r.seen[at(from + w)] = 0;
            }
            r.next = n;
        }
        let bit = 1 << (n % 64);
        let word = &mut r.seen[at(n / 64)];
        let is_new = *word & bit == 0;
        *word |= bit;
        is_new
    }

    /// Starts to seal the message with nonce `n`
    /// (`noise_keypair_encrypt`).
    #[must_use]
    pub fn seal(&self, n: u64) -> Stream {
        Stream::new(&self.send.0, &nonce(n), &[])
    }

    /// Starts to open the message with nonce `n`
    /// (`noise_keypair_decrypt`); `None` if the pair is too old.
    #[must_use]
    pub fn open(&self, n: u64, env: &Env<'_>) -> Option<Stream> {
        if self.received.lock().next >= REJECT_AFTER_MESSAGES
            || env.is_past(Some(self.born), REJECT_AFTER_TIME * SECOND)
        {
            return None;
        }
        Some(Stream::new(&self.recv.0, &nonce(n), &[]))
    }
}
