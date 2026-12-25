// SPDX-License-Identifier: ISC
// Copyright (C) 2015-2021 Jason A. Donenfeld <Jason@zx2c4.com>. All Rights Reserved.
// Copyright (C) 2019-2021 Matt Dunwoodie <ncon@noconroy.net>
// Copyright (c) 2019-2020 Rubicon Communications, LLC (Netgate)
// Copyright (c) 2021 Kyle Evans <kevans@FreeBSD.org>
// Copyright (c) 2022 The FreeBSD Foundation
// Copyright (c) 2026 The AbyssBSD Project
//! The way of a packet through a `wg` interface.
//!
//! Out: [`Device::transmit`] finds the peer that the destination is allowed
//! to, and stages the packet there. If there are keys, each staged packet
//! gets a nonce and goes in two queues: the interface's, from which threads
//! on every CPU seal them, and the peer's, from which they are sent in the
//! order of their nonces. In: a datagram names the pair of keys it is
//! sealed with, and goes the same way, to be opened and handed on in order.
//!
//! Whichever thread finishes a packet sends what is ready of its peer's
//! queue, unless another is at it, which then looks again.
//!
//! Behavior reference: sys/dev/wg/if_wg.c.

use alloc::collections::VecDeque;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::any::Any;
use core::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use abi::errno::Errno;
use abi::net::ifcap;
use crypto::chacha20poly1305::TAG;
use inet::{Cred, Sockaddr, Socket};
use mbuf::{Chain, NoBufs, Packet};
use net::addr::{In6, v4_of};
use net::bpf::Tap;
use net::ifnet::Stats;
use net::link::Link;
use net::netisr::{self, Proto};
use net::view::{self, Published};
use net::{Family, Vnet};
use sync::{PerCpuU64, PreemptLock, SpinLock};

use crate::allowed::Table;
use crate::conf::Conf;
use crate::cookie::{Checker, Limiter, MAC, Macs, Maker, NONCE, SEALED, Source};
use crate::noise::{self, Initiation, Keypair, Local, Response, TIMESTAMP};
use crate::timers::Timer;
use crate::work::{Work, env, hooks, post};
use crate::{Env, SECOND};

/// A peer, with this side's part of it.
pub type Remote = noise::Remote<Peer>;
type Pair = Keypair<Peer>;

/// `MAX_STAGED_PKT`, `MAX_QUEUED_PKT`, `MAX_QUEUED_HANDSHAKES`.
const MAX_STAGED: usize = 128;
const MAX_QUEUED: usize = 1024;
const MAX_HANDSHAKES: usize = 4096;
/// `UNDERLOAD_TIMEOUT`.
const UNDERLOAD_TIMEOUT: u64 = SECOND;
/// `MAX_LOOPS`: how many tunnels a packet may be inside of.
const MAX_LOOPS: u8 = 8;
/// `WG_PKT_PADDING`.
const PADDING: usize = 16;
/// `struct wg_pkt_data`'s header.
const HEADER: usize = 16;
/// Room for the headers before a sealed packet: the above, and those of UDP,
/// IPv6 and Ethernet with a VLAN's tag.
const ROOM: usize = 128;
/// Packets a thread seals or opens before others have their turn.
const TURN: usize = 64;
/// A CPU more is woken for so many packets waiting.
const PER_CPU: usize = 8;

/// The first four bytes of a message (`WG_PKT_*`), little-endian.
const INITIATION: u32 = 1;
const RESPONSE: u32 = 2;
const COOKIE: u32 = 3;
const DATA: u32 = 4;

/// Bytes in the codes that end a handshake's messages.
const MACS: usize = 2 * MAC;
const INITIATION_LEN: usize = 8 + 32 + (32 + TAG) + (TIMESTAMP + TAG) + MACS;
const RESPONSE_LEN: usize = 12 + 32 + TAG + MACS;
const COOKIE_LEN: usize = 8 + NONCE + SEALED;

/// Which way a packet goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Way {
    /// To be opened.
    In,
    /// To be sealed.
    Out,
}

/// Where a peer is (`struct wg_endpoint`), and which address of this host's
/// it was last heard at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Endpoint {
    pub remote: Sockaddr,
    pub local: Option<In6>,
}

impl Endpoint {
    fn source(&self) -> Source {
        let port = self.remote.port.to_be_bytes();
        match self.remote.family {
            Family::Inet => Source::V4(v4_of(&self.remote.addr), port),
            Family::Inet6 => Source::V6(self.remote.addr, port),
        }
    }
}

/// A packet in the queues.
#[derive(Debug)]
struct Body {
    m: Packet,
    pair: Arc<Pair>,
    nonce: u64,
    /// Where it came from.
    from: Option<Endpoint>,
    /// What is in it, once it is opened; `None` for nothing.
    family: Option<Family>,
    /// The most that a packet it is padded to may have.
    mtu: usize,
}

/// A packet's place in both queues: whoever seals or opens it takes it out,
/// and puts it back, or nothing if it is to be dropped.
#[derive(Debug)]
struct Slot {
    is_done: AtomicBool,
    body: SpinLock<Option<Body>>,
}

/// The packets of a peer, in order.
#[derive(Debug, Default)]
struct Serial {
    q: PreemptLock<VecDeque<Arc<Slot>>>,
    /// How often it was asked to be looked at since nobody was at it.
    asked: AtomicUsize,
}

impl Serial {
    fn push(&self, s: &Arc<Slot>) -> bool {
        let mut q = self.q.lock();
        let has_room = q.len() < MAX_QUEUED;
        if has_room {
            q.push_back(Arc::clone(s));
        }
        has_room
    }

    fn pop(&self) -> Option<Arc<Slot>> {
        let mut q = self.q.lock();
        // Acquire: with the release as it was done.
        if q.front()?.is_done.load(Ordering::Acquire) {
            q.pop_front()
        } else {
            None
        }
    }

    /// Gives `each` those that are done, or has the thread do so that is at
    /// it.
    fn look(&self, mut each: impl FnMut(Option<Body>)) {
        if self.asked.fetch_add(1, Ordering::AcqRel) != 0 {
            return;
        }
        let mut seen = 1;
        loop {
            while let Some(s) = self.pop() {
                let body = s.body.lock().take();
                each(body);
            }
            match self
                .asked
                .compare_exchange(seen, 0, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => return,
                Err(n) => seen = n,
            }
        }
    }
}

/// The packets that an interface has to seal, or to open.
#[derive(Debug, Default)]
struct Lane(PreemptLock<LaneState>);

#[derive(Debug, Default)]
struct LaneState {
    q: VecDeque<Arc<Slot>>,
    /// The threads that are at it, or about to be.
    threads: usize,
}

/// This side's part of a peer (`struct wg_peer`).
#[derive(Debug)]
pub struct Peer {
    pub(crate) maker: Maker,
    pub(crate) endpoint: SpinLock<Option<Endpoint>>,
    staged: PreemptLock<VecDeque<(Packet, usize)>>,
    out: Serial,
    input: Serial,
    pub(crate) enabled: AtomicBool,
    pub(crate) another_keepalive: AtomicBool,
    /// Seconds between keepalives, 0 for none.
    pub(crate) interval: AtomicU16,
    pub(crate) timers: [AtomicU64; Timer::Persistent as usize + 1],
    /// A handshake is about to be begun.
    pub(crate) initiating: AtomicBool,
    pub(crate) retries: AtomicU32,
    /// When the last handshake was complete, as the time of day.
    pub(crate) completed: SpinLock<(u64, u32)>,
    pub(crate) tx: PerCpuU64,
    pub(crate) rx: PerCpuU64,
}

impl Peer {
    pub(crate) fn new(public: &crate::Key) -> Self {
        Self {
            maker: Maker::new(public),
            endpoint: SpinLock::new(None),
            staged: PreemptLock::new(VecDeque::new()),
            out: Serial::default(),
            input: Serial::default(),
            enabled: AtomicBool::new(false),
            another_keepalive: AtomicBool::new(false),
            interval: AtomicU16::new(0),
            timers: [const { AtomicU64::new(0) }; Timer::Persistent as usize + 1],
            initiating: AtomicBool::new(false),
            retries: AtomicU32::new(0),
            completed: SpinLock::new((0, 0)),
            tx: PerCpuU64::new(),
            rx: PerCpuU64::new(),
        }
    }

    pub(crate) fn endpoint(&self) -> Option<Endpoint> {
        *self.endpoint.lock()
    }

    /// `wg_peer_set_endpoint`.
    fn heard_at(&self, e: &Endpoint) {
        let mut had = self.endpoint.lock();
        if had.as_ref() != Some(e) {
            *had = Some(*e);
        }
    }

    /// `wg_peer_clear_src`: it is sent from whichever address the routes say.
    pub(crate) fn clear_source(&self) {
        if let Some(e) = &mut *self.endpoint.lock() {
            e.local = None;
        }
    }

    /// `wg_queue_push_staged`: the oldest goes if there are too many.
    fn stage(&self, m: Packet, mtu: usize) {
        let old = {
            let mut q = self.staged.lock();
            let old = if q.len() >= MAX_STAGED {
                q.pop_front()
            } else {
                None
            };
            q.push_back((m, mtu));
            old
        };
        drop(old);
    }

    /// `wg_queue_purge`.
    pub(crate) fn unstage(&self) {
        let old = core::mem::take(&mut *self.staged.lock());
        drop(old);
    }
}

/// An interface's sockets, and the port of both.
#[derive(Debug, Default)]
pub(crate) struct Sockets {
    pub v4: Option<Arc<Socket>>,
    pub v6: Option<Arc<Socket>>,
    pub port: u16,
    pub cred: Arc<Cred>,
}

/// A message of a handshake that arrived.
#[derive(Debug)]
struct Message {
    len: usize,
    bytes: [u8; INITIATION_LEN],
    from: Endpoint,
}

/// The messages of handshakes that wait, and whether a thread is at them.
#[derive(Debug, Default)]
struct Waiting {
    q: VecDeque<Message>,
    is_busy: bool,
}

/// How often each address may begin a handshake, with any interface.
static LIMITER: Limiter = Limiter::new();

/// A `wg` interface's device (`struct wg_softc`).
pub struct Device {
    pub(crate) me: Weak<Device>,
    pub(crate) stats: Arc<Stats>,
    pub(crate) tap: Arc<Tap>,
    /// The VNET it was made in, where its sockets are.
    pub(crate) origin: Weak<Vnet>,
    /// Where its interface is.
    pub(crate) home: SpinLock<(Weak<Vnet>, u16)>,
    pub(crate) local: Local<Peer>,
    pub(crate) checker: Checker,
    pub(crate) allowed: Published<Table<Arc<Remote>>>,
    pub(crate) sockets: Published<Sockets>,
    /// Taken before any other lock here.
    pub(crate) conf: PreemptLock<Conf>,
    out: Lane,
    input: Lane,
    waiting: PreemptLock<Waiting>,
    /// When there were too many handshakes last, 0 for long ago.
    underload: AtomicU64,
}

impl core::fmt::Debug for Device {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("wg::Device").finish_non_exhaustive()
    }
}

/// Every interface's.
static ALL: PreemptLock<Vec<Weak<Device>>> = PreemptLock::new(Vec::new());

pub(crate) fn all() -> Vec<Arc<Device>> {
    ALL.lock().iter().filter_map(Weak::upgrade).collect()
}

/// `N` bytes of `b` from `at`; zeros past its end.
fn part<const N: usize>(b: &[u8], at: usize) -> [u8; N] {
    let mut out = [0; N];
    for (to, from) in out.iter_mut().zip(b.get(at..).unwrap_or_default()) {
        *to = *from;
    }
    out
}

fn word(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(part(b, at))
}

/// The bytes of `parts`, one after the other, before room for the codes.
fn message<const N: usize>(parts: &[&[u8]]) -> [u8; N] {
    let mut b = [0; N];
    let all = parts.iter().copied().flatten();
    for (to, from) in b.iter_mut().zip(all) {
        *to = *from;
    }
    b
}

/// The family and the source and destination of the packet that begins with
/// `h`, and its length as it says itself (`determine_af_and_pullup`).
struct Inner {
    family: Family,
    len: usize,
    addrs: [u8; 32],
}

impl Inner {
    fn of(m: &Chain) -> Option<Self> {
        let mut h = [0; 40];
        let n = m.copy_out(0, &mut h);
        let mut addrs = [0; 32];
        match h[0] >> 4 {
            4 if n >= 20 => {
                addrs[..8].copy_from_slice(&h[12..20]);
                Some(Self {
                    family: Family::Inet,
                    len: usize::from(u16::from_be_bytes([h[2], h[3]])).max(20),
                    addrs,
                })
            }
            6 if n >= 40 => {
                addrs.copy_from_slice(&h[8..40]);
                Some(Self {
                    family: Family::Inet6,
                    len: usize::from(u16::from_be_bytes([h[4], h[5]])) + 40,
                    addrs,
                })
            }
            _ => None,
        }
    }

    const fn size(&self) -> usize {
        match self.family {
            Family::Inet => 4,
            Family::Inet6 => 16,
        }
    }

    fn src(&self) -> &[u8] {
        &self.addrs[..self.size()]
    }

    fn dst(&self) -> &[u8] {
        &self.addrs[self.size()..2 * self.size()]
    }
}

/// `calculate_padding`: how much is added to a packet of `len` bytes, so that
/// its length tells less.
fn padding(len: usize, mtu: usize) -> usize {
    let last = if mtu > 0 && len > mtu { len % mtu } else { len };
    let whole = last.next_multiple_of(PADDING);
    let whole = if mtu > 0 { whole.min(mtu) } else { whole };
    whole - last
}

/// What a socket of `Device`'s gives its datagrams to.
pub(crate) struct Input(pub Weak<Device>);

impl inet::Tunnel for Input {
    fn input(&self, data: Chain, from: &Sockaddr, to: &Sockaddr) {
        if let Some(d) = self.0.upgrade() {
            d.input(
                data,
                Endpoint {
                    remote: *from,
                    local: Some(to.addr),
                },
            );
        }
    }
}

impl Device {
    /// One whose interface is number `index` of `origin`.
    pub(crate) fn with(me: Weak<Self>, origin: Weak<Vnet>, index: u16, conf: Conf) -> Self {
        Self {
            me,
            stats: Arc::new(Stats::default()),
            tap: Tap::null(),
            home: SpinLock::new((origin.clone(), index)),
            origin,
            local: Local::new(),
            checker: Checker::new(),
            allowed: Published::new(Table::new()),
            sockets: Published::new(Sockets::default()),
            conf: PreemptLock::new(conf),
            out: Lane::default(),
            input: Lane::default(),
            waiting: PreemptLock::new(Waiting::default()),
            underload: AtomicU64::new(0),
        }
    }

    /// The messages that wait are not answered any more.
    pub(crate) fn forget_handshakes(&self) {
        let old = core::mem::take(&mut self.waiting.lock().q);
        drop(old);
    }

    /// Joins or leaves [`all`].
    pub(crate) fn list(&self, is_there: bool) {
        let mut all = ALL.lock();
        all.retain(|d| !Weak::ptr_eq(d, &self.me) && d.strong_count() > 0);
        if is_there {
            all.push(self.me.clone());
        }
    }

    /// Its peers.
    pub(crate) fn remotes(&self) -> Vec<Arc<Remote>> {
        self.conf.lock().remotes()
    }

    /// Its interface's VNET, and index there.
    pub(crate) fn home(&self) -> Option<(Arc<Vnet>, u16)> {
        let h = self.home.lock();
        Some((h.0.upgrade()?, h.1))
    }

    /// `wg_send`.
    fn send(&self, to: &Endpoint, m: Packet) -> Result<(), Errno> {
        let len = m.len() as u64;
        let section = view::enter();
        let s = self.sockets.get(&section);
        let so = match to.remote.family {
            Family::Inet => &s.v4,
            Family::Inet6 => &s.v6,
        };
        let so = so.as_ref().ok_or(Errno::ENOTCONN)?;
        so.send_tunnel(m, s.port, to.local.as_ref(), &to.remote, &s.cred)?;
        self.stats.opackets.add(1);
        self.stats.obytes.add(len);
        Ok(())
    }

    /// `wg_send_buf`: from another address if that it was heard at is gone.
    fn send_bytes(&self, to: &Endpoint, b: &[u8]) {
        let mut to = *to;
        for _ in 0..2 {
            let Ok(mut m) = Packet::for_output(ROOM + b.len()) else {
                return;
            };
            if m.data.extend_from_slice(b).is_err() {
                return;
            }
            let r = self.send(&to, m);
            if r != Err(Errno::EADDRNOTAVAIL) || to.local.take().is_none() {
                return;
            }
        }
    }

    /// `wg_peer_send_buf`.
    fn tell(&self, r: &Remote, b: &[u8]) {
        r.peer.tx.add(b.len() as u64);
        r.peer.sent();
        if let Some(e) = r.peer.endpoint() {
            self.send_bytes(&e, b);
        }
    }

    /// `wg_send_initiation`.
    pub(crate) fn initiate(self: &Arc<Self>, r: &Arc<Remote>) {
        r.peer.initiating.store(false, Ordering::Release);
        if !r.peer.is_enabled() {
            return;
        }
        let env = env();
        let Ok(i) = r.create_initiation(&self.local, &env) else {
            return;
        };
        let mut b: [u8; INITIATION_LEN] = message(&[
            &INITIATION.to_le_bytes(),
            &i.sender.to_le_bytes(),
            &i.ephemeral,
            &i.fixed,
            &i.timestamp,
        ]);
        sign(&mut b, &r.peer.maker, &env);
        self.tell(r, &b);
        r.peer.initiated();
    }

    /// `wg_send_response`.
    fn respond(&self, r: &Arc<Remote>, env: &Env<'_>) {
        let Ok(a) = r.create_response(&self.local, env) else {
            return;
        };
        r.peer.session_derived();
        let mut b: [u8; RESPONSE_LEN] = message(&[
            &RESPONSE.to_le_bytes(),
            &a.sender.to_le_bytes(),
            &a.receiver.to_le_bytes(),
            &a.ephemeral,
            &a.nothing,
        ]);
        sign(&mut b, &r.peer.maker, env);
        self.tell(r, &b);
    }

    /// Whether there are so many handshakes that their senders must show
    /// that they are where they say.
    fn is_underload(&self, waiting: usize, now: u64) -> bool {
        // Relaxed: one more or less decided so does not matter.
        if waiting >= MAX_HANDSHAKES / 8 {
            self.underload.store(now, Ordering::Relaxed);
            return true;
        }
        let last = self.underload.load(Ordering::Relaxed);
        last != 0 && last + UNDERLOAD_TIMEOUT > now
    }

    /// `wg_softc_handshake_receive`.
    pub(crate) fn handshakes(self: &Arc<Self>) {
        for _ in 0..TURN {
            let (m, left) = {
                let mut w = self.waiting.lock();
                let m = w.q.pop_front();
                w.is_busy = m.is_some();
                (m, w.q.len())
            };
            let Some(m) = m else {
                return;
            };
            let env = env();
            let limited = self.is_underload(left, env.now);
            if let Some(r) = self.handshake(&m, limited, &env) {
                r.peer.rx.add(m.len as u64);
                self.stats.ipackets.add(1);
                self.stats.ibytes.add(m.len as u64);
            }
        }
        post(Work::Handshakes(Arc::clone(self)));
    }

    /// `wg_handshake`: whom `m` was from, if it was good.
    fn handshake(
        self: &Arc<Self>,
        m: &Message,
        limited: bool,
        env: &Env<'_>,
    ) -> Option<Arc<Remote>> {
        let b = &m.bytes[..m.len];
        let sender = word(b, 4);
        if word(b, 0) == COOKIE {
            let r = self.local.by_index(sender)?;
            r.peer
                .maker
                .consume(&part(b, 8), &part(b, 8 + NONCE), env)
                .ok()?;
            return Some(r);
        }
        let (signed, codes) = b.split_at(m.len - MACS);
        let macs = Macs {
            mac1: part(codes, 0),
            mac2: part(codes, MAC),
        };
        let from = m.from.source();
        let vnet = self.home().map_or(0, |h| h.0.id);
        let limit = limited.then_some((&LIMITER, vnet));
        match self.checker.check(&macs, signed, &from, limit, env) {
            Ok(()) => {}
            Err(Errno::EAGAIN) => {
                // `wg_send_cookie`.
                let (nonce, sealed) = self.checker.give(&macs.mac1, &from, env)?;
                let b: [u8; COOKIE_LEN] = message(&[
                    &COOKIE.to_le_bytes(),
                    &sender.to_le_bytes(),
                    &nonce,
                    &sealed,
                ]);
                self.send_bytes(&m.from, &b);
                return None;
            }
            Err(_) => return None,
        }
        let r = if word(b, 0) == INITIATION {
            let i = Initiation {
                sender,
                ephemeral: part(b, 8),
                fixed: part(b, 40),
                timestamp: part(b, 40 + 32 + TAG),
            };
            let r = self.local.consume_initiation(&i, env).ok()?;
            r.peer.heard_at(&m.from);
            self.respond(&r, env);
            r
        } else {
            let a = Response {
                sender,
                receiver: word(b, 8),
                ephemeral: part(b, 12),
                nothing: part(b, 44),
            };
            let r = self.local.consume_response(&a, env).ok()?;
            r.peer.heard_at(&m.from);
            r.peer.session_derived();
            self.completed(&r);
            r
        };
        r.peer.received();
        Some(r)
    }

    /// `wg_input`: datagram `m` arrived.
    fn input(self: &Arc<Self>, m: Chain, from: Endpoint) {
        let len = m.len();
        let mut head = [0; HEADER];
        m.copy_out(0, &mut head);
        match (word(&head, 0), len) {
            (INITIATION, INITIATION_LEN) | (RESPONSE, RESPONSE_LEN) | (COOKIE, COOKIE_LEN) => {
                let mut bytes = [0; INITIATION_LEN];
                m.copy_out(0, &mut bytes[..len]);
                let wake = {
                    let mut w = self.waiting.lock();
                    if w.q.len() >= MAX_HANDSHAKES {
                        drop(w);
                        self.stats.iqdrops.add(1);
                        return;
                    }
                    w.q.push_back(Message { len, bytes, from });
                    !core::mem::replace(&mut w.is_busy, true)
                };
                if wake {
                    post(Work::Handshakes(Arc::clone(self)));
                }
            }
            (DATA, HEADER..) if len >= HEADER + TAG => {
                let Some(pair) = self.local.keypair(word(&head, 4)) else {
                    self.stats.ierrors.add(1);
                    return;
                };
                let r = Arc::clone(pair.remote());
                let body = Body {
                    m: Packet {
                        data: m,
                        ..Packet::default()
                    },
                    pair,
                    nonce: u64::from_le_bytes(part(&head, 8)),
                    from: Some(from),
                    family: None,
                    mtu: 0,
                };
                if !self.queue(Way::In, &r.peer.input, body) {
                    self.stats.iqdrops.add(1);
                }
            }
            _ => self.stats.ierrors.add(1),
        }
    }

    const fn lane(&self, way: Way) -> &Lane {
        match way {
            Way::In => &self.input,
            Way::Out => &self.out,
        }
    }

    /// `wg_queue_both`: false if there was no room.
    fn queue(self: &Arc<Self>, way: Way, serial: &Serial, body: Body) -> bool {
        let s = Arc::new(Slot {
            is_done: AtomicBool::new(false),
            body: SpinLock::new(Some(body)),
        });
        if !serial.push(&s) {
            return false;
        }
        let wake = {
            let mut l = self.lane(way).0.lock();
            if l.q.len() >= MAX_QUEUED {
                drop(l);
                // It is in the other queue, where it is passed over.
                let body = s.body.lock().take();
                s.is_done.store(true, Ordering::Release);
                drop(body);
                return false;
            }
            l.q.push_back(s);
            let wake = l.threads == 0
                || l.q.len() > l.threads * PER_CPU && l.threads < (hooks().threads)();
            l.threads += usize::from(wake);
            wake
        };
        if wake {
            post(Work::Crypt(Arc::clone(self), way));
        }
        true
    }

    /// `wg_softc_encrypt` and `wg_softc_decrypt`.
    pub(crate) fn crypt(self: &Arc<Self>, way: Way) {
        for _ in 0..TURN {
            let s = {
                let mut l = self.lane(way).0.lock();
                let s = l.q.pop_front();
                l.threads -= usize::from(s.is_none());
                s
            };
            let Some(s) = s else {
                return;
            };
            let body = s.body.lock().take();
            let Some(mut b) = body else {
                continue;
            };
            let r = Arc::clone(b.pair.remote());
            let is_good = match way {
                Way::In => self.open(&mut b).is_some(),
                Way::Out => seal(&mut b).is_ok(),
            };
            if is_good {
                *s.body.lock() = Some(b);
            }
            // Release: the packet before that it is there.
            s.is_done.store(true, Ordering::Release);
            drop(s);
            match way {
                Way::In => r.peer.input.look(|b| self.deliver(&r, b)),
                Way::Out => r.peer.out.look(|b| self.send_sealed(&r, b)),
            }
        }
        post(Work::Crypt(Arc::clone(self), way));
    }

    /// `wg_decrypt`: `None` if it is not genuine, or not from an address
    /// that its peer may have.
    fn open(&self, b: &mut Body) -> Option<()> {
        let sealed = core::mem::take(&mut b.m.data);
        let n = sealed.len().checked_sub(HEADER + TAG)?;
        let mut s = b.pair.open(b.nonce, &env())?;
        let mut m = Chain::fill(n, |to, at| {
            sealed.copy_out(HEADER + at, to);
            s.decrypt(to);
            Ok::<_, NoBufs>(to.len())
        })
        .ok()?;
        let mut tag = [0; TAG];
        sealed.copy_out(HEADER + n, &mut tag);
        if !crypto::ct_eq(&s.finish(), &tag) {
            return None;
        }
        // Nothing in it: it only shows that the peer is there.
        if n == 0 {
            return Some(());
        }
        let i = Inner::of(&m)?;
        {
            let section = view::enter();
            let whose = self.allowed.get(&section).get(i.src())?;
            if !Arc::ptr_eq(whose, b.pair.remote()) {
                return None;
            }
        }
        // Without what it was padded with.
        if i.len < n {
            drop(m.split_off(i.len).ok()?);
        }
        b.family = Some(i.family);
        b.m.data = m;
        Some(())
    }

    /// `wg_deliver_out`: sends `b`, the next of `r`'s.
    fn send_sealed(self: &Arc<Self>, r: &Arc<Remote>, b: Option<Body>) {
        let sent = b.map_or(Err(Errno::EINVAL), |b| {
            let e = r.peer.endpoint().ok_or(Errno::EHOSTUNREACH)?;
            let len = b.m.len();
            r.peer.sent();
            self.send(&e, b.m)?;
            Ok(len)
        });
        match sent {
            Ok(len) => {
                if len > HEADER + TAG {
                    r.peer.data_sent();
                }
                r.peer.tx.add(len as u64);
                if r.is_stale_to_send(&env()) {
                    self.want_handshake(r);
                }
            }
            Err(e) => {
                if e == Errno::EADDRNOTAVAIL {
                    r.peer.clear_source();
                }
                self.stats.oerrors.add(1);
            }
        }
    }

    /// `wg_deliver_in`: hands on `b`, the next from `r`.
    fn deliver(self: &Arc<Self>, r: &Arc<Remote>, b: Option<Body>) {
        let Some(b) = b.filter(|b| b.pair.is_new(b.nonce)) else {
            self.stats.ierrors.add(1);
            return;
        };
        if b.pair.received_with(&self.local) {
            self.completed(r);
        }
        r.peer.received();
        if let Some(e) = &b.from {
            r.peer.heard_at(e);
        }
        let mut m = b.m;
        let len = (m.len() + HEADER + TAG) as u64;
        r.peer.rx.add(len);
        self.stats.ipackets.add(1);
        self.stats.ibytes.add(len);
        if let Some(family) = b.family
            && let Some((vnet, index)) = self.home()
        {
            m.hdr.rcvif = index;
            m.hdr.vnet = vnet.id;
            {
                let section = view::enter();
                let i = vnet.net.view(&section).by_index(index);
                m.hdr.fib = i.map_or(0, |i| i.fib);
            }
            let af = u32::from(family.af()).to_ne_bytes();
            self.tap.mtap2(&af, &m, net::bpf::Way::In);
            let proto = match family {
                Family::Inet => Proto::Ip,
                Family::Inet6 => Proto::Ipv6,
            };
            netisr::dispatch(&vnet, proto, m);
            r.peer.data_received();
        }
        if r.is_stale_to_receive(&env()) {
            self.want_handshake(r);
        }
    }

    /// `wg_send_keepalive`: something, if nothing waits to be sent.
    pub(crate) fn send_keepalive(self: &Arc<Self>, r: &Arc<Remote>) {
        if r.peer.staged.lock().is_empty() {
            r.peer.stage(Packet::default(), 0);
        }
        self.send_staged(r);
    }

    /// `wg_peer_send_staged`: seals what waits, or begins the handshake it
    /// has to wait for.
    fn send_staged(self: &Arc<Self>, r: &Arc<Remote>) {
        let staged = core::mem::take(&mut *r.peer.staged.lock());
        if staged.is_empty() {
            return;
        }
        let pair = r.current(&env());
        let nonces = pair.as_ref().and_then(|p| {
            let n = staged.iter().map(|_| p.next_nonce());
            n.collect::<Option<Vec<_>>>()
        });
        let (Some(pair), Some(nonces)) = (pair, nonces) else {
            for (m, mtu) in staged {
                r.peer.stage(m, mtu);
            }
            self.want_handshake(r);
            return;
        };
        for ((m, mtu), nonce) in staged.into_iter().zip(nonces) {
            let body = Body {
                m,
                pair: Arc::clone(&pair),
                nonce,
                from: None,
                family: None,
                mtu,
            };
            if !self.queue(Way::Out, &r.peer.out, body) {
                self.stats.oqdrops.add(1);
            }
        }
    }

    /// The peer that packet `m`, sent on interface `index`, is for, and its
    /// `Nest`.
    fn route(&self, index: u16, m: &Packet) -> Result<(Arc<Remote>, mbuf::Nest), Errno> {
        let i = Inner::of(&m.data).ok_or(Errno::EAFNOSUPPORT)?;
        let r = {
            let section = view::enter();
            let r = self.allowed.get(&section).get(i.dst());
            Arc::clone(r.ok_or(Errno::ENETUNREACH)?)
        };
        let nest = m.hdr.nest.within(index, MAX_LOOPS).ok_or(Errno::ELOOP)?;
        if r.peer.endpoint().is_none() {
            return Err(Errno::EHOSTUNREACH);
        }
        Ok((r, nest))
    }
}

/// The codes at the end of message `b` (`cookie_maker_mac`).
fn sign(b: &mut [u8], maker: &Maker, env: &Env<'_>) {
    let (signed, codes) = b.split_at_mut(b.len() - MACS);
    let macs = maker.macs(signed, env);
    codes[..MAC].copy_from_slice(&macs.mac1);
    codes[MAC..].copy_from_slice(&macs.mac2);
}

/// `wg_encrypt`.
fn seal(b: &mut Body) -> Result<(), NoBufs> {
    let plain = &b.m.data;
    let n = plain.len();
    let mut s = b.pair.seal(b.nonce);
    let mut m = Chain::fill_leading(n + padding(n, b.mtu), ROOM, |to, at| {
        let got = plain.copy_out(at, to);
        to[got..].fill(0);
        s.encrypt(to);
        Ok::<_, NoBufs>(to.len())
    })?;
    m.extend_from_slice(&s.finish())?;
    m.prepend(HEADER)?.copy_from_slice(&message::<HEADER>(&[
        &DATA.to_le_bytes(),
        &b.pair.remote_index.to_le_bytes(),
        &b.nonce.to_le_bytes(),
    ]));
    // `wg_mbuf_reset`: nothing else that is said of it goes along.
    b.m = Packet {
        hdr: mbuf::PktHdr {
            nest: b.m.hdr.nest,
            ..mbuf::PktHdr::default()
        },
        data: m,
    };
    Ok(())
}

impl Link for Device {
    /// `wg_xmit`.
    fn transmit(
        &self,
        vnet: &Arc<Vnet>,
        index: u16,
        family: Option<Family>,
        mut m: Packet,
    ) -> Result<(), NoBufs> {
        let me = self.me.upgrade().ok_or(NoBufs)?;
        let family = family.or_else(|| Inner::of(&m.data).map(|i| i.family));
        if let Some(f) = family {
            let af = u32::from(f.af()).to_ne_bytes();
            self.tap.mtap2(&af, &m, net::bpf::Way::Out);
        }
        match self.route(index, &m) {
            Ok((r, nest)) => {
                m.hdr.nest = nest;
                let mtu = {
                    let section = view::enter();
                    let i = vnet.net.view(&section).by_index(index);
                    i.map_or(0, |i| i.mtu as usize)
                };
                r.peer.stage(m, mtu);
                me.send_staged(&r);
                Ok(())
            }
            Err(_) => {
                // `xmit_err`.
                self.stats.oerrors.add(1);
                if let Some(f) = family {
                    inet::unreachable(vnet, f, m);
                }
                Err(NoBufs)
            }
        }
    }

    fn admit(
        &self,
        _n: &net::ifnet::Net,
        index: u16,
        _family: Family,
        m: &Packet,
    ) -> Result<(), Errno> {
        self.route(index, m).map(|_| ())
    }

    fn moved(&self, vnet: &Arc<Vnet>, index: u16) {
        *self.home.lock() = (Arc::downgrade(vnet), index);
    }

    fn settles(&self) -> bool {
        true
    }

    fn settle(&self) {
        if let Some(d) = self.me.upgrade() {
            d.up_or_down();
        }
    }

    fn gone(&self) {
        self.destroy();
    }

    fn max_mtu(&self) -> u32 {
        // `MAX_MTU`.
        65535 - 80
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// `WG_CAPS`.
pub(crate) const CAPS: u32 = ifcap::LINKSTATE;
