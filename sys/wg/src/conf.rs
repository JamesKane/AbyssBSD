// SPDX-License-Identifier: ISC
// Copyright (C) 2015-2021 Jason A. Donenfeld <Jason@zx2c4.com>. All Rights Reserved.
// Copyright (C) 2019-2021 Matt Dunwoodie <ncon@noconroy.net>
// Copyright (c) 2019-2020 Rubicon Communications, LLC (Netgate)
// Copyright (c) 2021 Kyle Evans <kevans@FreeBSD.org>
// Copyright (c) 2022 The FreeBSD Foundation
// Copyright (c) 2026 The AbyssBSD Project
//! Making a `wg` interface, taking it up and down, and what `wg(8)` sets and
//! asks (`SIOCSWG`, `SIOCGWG`): lists of names and values.
//!
//! Its sockets are in the VNET that it was made in, by whoever made it,
//! wherever the interface is moved.
//!
//! Behavior reference: sys/dev/wg/if_wg.c (`wg_clone_create`, `wg_up`,
//! `wg_down`, `wgc_set`, `wgc_get`, `wg_peer_add`, `wg_socket_init`,
//! `wg_prison_remove`).

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;

use abi::errno::Errno;
use abi::inet::{AF_INET, AF_INET6};
use abi::net::{IFT_WIREGUARD, LINK_STATE_DOWN, LINK_STATE_UNKNOWN, LINK_STATE_UP, iff, nd6_iff};
use abi::socket::{SO_USER_COOKIE, SOL_SOCKET};
use inet::{Cred, Proto, Socket};
use net::addr::{parse_in, parse_in6, sockaddr_in, sockaddr_in6, v4_of};
use net::clone::{Ctx, ETHERMTU, WG};
use net::ifnet::{Ifnet, NdInfo, PCP_NONE};
use net::link::LinkRef;
use net::{Family, Vnet};
use nv::{NvList, Value};

use crate::Key;
use crate::allowed::{Prefix, Table};
use crate::device::{self, CAPS, Device, Endpoint, Input, Peer, Remote, Sockets};

/// `DEFAULT_MTU`.
const MTU: u32 = ETHERMTU - 80;
/// `WGALLOWEDIP_REMOVE_ME`.
const REMOVE_ME: u64 = 1;

/// What is set of an interface.
#[derive(Debug)]
pub(crate) struct Conf {
    /// In the order they were added.
    peers: Vec<Known>,
    allowed: BTreeMap<Prefix, Arc<Remote>>,
    /// The port asked for, or had; 0 for none yet.
    port: u16,
    user_cookie: u32,
    fib: u32,
    is_running: bool,
    /// Who made it; `None` once the VNET that its sockets are in goes, or
    /// the interface does.
    cred: Option<Arc<Cred>>,
}

/// A peer, and the prefixes it is allowed.
#[derive(Debug)]
struct Known {
    remote: Arc<Remote>,
    allowed: Vec<Prefix>,
}

impl Conf {
    pub(crate) fn remotes(&self) -> Vec<Arc<Remote>> {
        self.peers.iter().map(|k| Arc::clone(&k.remote)).collect()
    }

    fn known(&mut self, r: &Arc<Remote>) -> Option<&mut Known> {
        self.peers.iter_mut().find(|k| Arc::ptr_eq(&k.remote, r))
    }

    /// `wg_aip_add`: `p` is `r`'s, and no other's.
    fn allow(&mut self, r: &Arc<Remote>, p: Prefix) {
        if let Some(had) = self.allowed.insert(p, Arc::clone(r)) {
            if Arc::ptr_eq(&had, r) {
                return;
            }
            if let Some(k) = self.known(&had) {
                k.allowed.retain(|x| *x != p);
            }
        }
        if let Some(k) = self.known(r) {
            k.allowed.push(p);
        }
    }

    /// `wg_aip_del`: `p` is not `r`'s; nothing if it was not.
    fn disallow(&mut self, r: &Arc<Remote>, p: Prefix) {
        if self.allowed.get(&p).is_some_and(|x| Arc::ptr_eq(x, r)) {
            self.allowed.remove(&p);
            if let Some(k) = self.known(r) {
                k.allowed.retain(|x| *x != p);
            }
        }
    }

    /// `wg_aip_remove_all`.
    fn disallow_all(&mut self, r: &Arc<Remote>) {
        let had = self.known(r).map(|k| core::mem::take(&mut k.allowed));
        for p in had.unwrap_or_default() {
            self.allowed.remove(&p);
        }
    }
}

/// `wg_clone_create`: interface number `unit` in `vnet`, made by `cred`.
///
/// # Errors
///
/// None yet.
pub fn create(vnet: &Arc<Vnet>, unit: i32, ctx: &Ctx, cred: Cred) -> Result<String, Errno> {
    let name = format!("{WG}{unit}");
    let mut n = vnet.net.lock();
    let index = n.next_index();
    let d = Arc::new_cyclic(|me| Device::new(me.clone(), vnet, index, cred));
    d.list(true);
    n.attach(Ifnet {
        index,
        name: name.clone(),
        dname: WG,
        dunit: unit,
        home: vnet.id,
        fib: 0,
        flags: iff::NOARP | iff::MULTICAST,
        mtu: MTU,
        metric: 0,
        ty: IFT_WIREGUARD,
        link_state: LINK_STATE_UNKNOWN,
        capabilities: CAPS,
        capenable: CAPS,
        hwassist: 0,
        nd6_flags: nd6_iff::PERFORMNUD | nd6_iff::IFDISABLED | nd6_iff::NO_DAD,
        nd: NdInfo::DEFAULT,
        description: None,
        groups: alloc::vec![String::from(WG)],
        addrs: Vec::new(),
        epoch: ctx.now,
        lastchange: (ctx.now, 0),
        stats: Arc::clone(&d.stats),
        lladdr: None,
        baudrate: 0,
        bpf: Some(Arc::clone(&d.tap)),
        pcount: 0,
        amcount: 0,
        trunk: None,
        lagg: None,
        maddrs: Vec::new(),
        pcp: PCP_NONE,
        bridge: None,
        hwaddr: None,
        link: LinkRef(Some(d)),
    });
    Ok(name)
}

/// The device of interface `i`, if it is a `wg`.
#[must_use]
pub fn of(i: &Ifnet) -> Option<Arc<Device>> {
    let d = i.link.0.as_ref()?.as_any().downcast_ref::<Device>()?;
    d.me.upgrade()
}

/// `wg_prison_remove`: `vnet` is about to go, with the sockets in it.
pub fn leaving(vnet: &Arc<Vnet>) {
    let it = Arc::downgrade(vnet);
    for d in device::all() {
        if Weak::ptr_eq(&d.origin, &it) {
            d.conf.lock().cred = None;
            d.close();
            if let Some((v, index)) = d.home() {
                v.net.lock().link_state_change(index, LINK_STATE_DOWN);
            }
        }
    }
}

/// The key in `v`.
fn key(v: &[u8]) -> Result<&Key, Errno> {
    v.try_into().map_err(|_| Errno::EINVAL)
}

fn binary(b: &[u8]) -> Value {
    Value::Binary(b.to_vec())
}

impl Device {
    fn new(me: Weak<Self>, vnet: &Arc<Vnet>, index: u16, cred: Cred) -> Self {
        Self::with(
            me,
            Arc::downgrade(vnet),
            index,
            Conf {
                peers: Vec::new(),
                allowed: BTreeMap::new(),
                port: 0,
                user_cookie: 0,
                fib: 0,
                is_running: false,
                cred: Some(Arc::new(cred)),
            },
        )
    }

    /// Its interface is up, or it is not: it does as that says (`wg_up`,
    /// `wg_down`).
    pub(crate) fn up_or_down(self: &Arc<Self>) {
        let Some((vnet, index)) = self.home() else {
            return;
        };
        let is_up = {
            let n = vnet.net.lock();
            let i = n.by_index(index);
            i.is_some_and(|i| i.flags & iff::UP != 0)
        };
        let peers = {
            let mut c = self.conf.lock();
            if c.is_running == is_up {
                return;
            }
            if is_up {
                let port = c.port;
                // Down it stays: `SIOCSIFFLAGS` tells nobody why.
                if self.bind(&mut c, port).is_err() {
                    return;
                }
            }
            c.is_running = is_up;
            c.remotes()
        };
        for r in &peers {
            if is_up {
                self.enable(r);
            } else {
                r.peer.disable();
                r.peer.unstage();
                r.clear_handshake(&self.local);
                r.clear_pairs(&self.local);
            }
        }
        if !is_up {
            self.close();
            self.forget_handshakes();
        }
        let mut n = vnet.net.lock();
        n.with_index(index, |i| {
            if is_up {
                i.flags |= iff::RUNNING;
            } else {
                i.flags &= !iff::RUNNING;
            }
        });
        let state = if is_up {
            LINK_STATE_UP
        } else {
            LINK_STATE_DOWN
        };
        n.link_state_change(index, state);
    }

    /// `wg_socket_init` and `wg_socket_bind`: a socket of each family on
    /// `port`, or on one that is free, in place of those there are.
    fn bind(self: &Arc<Self>, c: &mut Conf, port: u16) -> Result<(), Errno> {
        let cred = c.cred.clone().ok_or(Errno::EBUSY)?;
        let origin = self.origin.upgrade().ok_or(Errno::EBUSY)?;
        let mut new = Sockets {
            v4: None,
            v6: None,
            port,
            cred: Arc::clone(&cred),
        };
        let one = |family, port| {
            let so = Socket::new_in(&origin, family, Proto::Udp, &cred);
            so.set_tunnel(Box::new(Input(self.me.clone())));
            let name = match family {
                Family::Inet => sockaddr_in([0; 4], port),
                Family::Inet6 => sockaddr_in6(&[0; 16], port, 0),
            };
            let r = so
                .setopt(
                    SOL_SOCKET,
                    SO_USER_COOKIE,
                    &c.user_cookie.to_ne_bytes(),
                    &cred,
                )
                .and_then(|()| so.bind(&name, &cred));
            r.map(|()| Arc::clone(&so)).inspect_err(|_| so.close())
        };
        let mut why = Errno::EADDRNOTAVAIL;
        for family in [Family::Inet, Family::Inet6] {
            match one(family, new.port) {
                Ok(so) => {
                    if new.port == 0 {
                        new.port = so.sockname().port;
                    }
                    match family {
                        Family::Inet => new.v4 = Some(so),
                        Family::Inet6 => new.v6 = Some(so),
                    }
                }
                // One family is enough, if the other has no address at all.
                Err(Errno::EADDRNOTAVAIL) => {}
                Err(e) => {
                    why = e;
                    if let Some(so) = &new.v4 {
                        so.close();
                    }
                    new.v4 = None;
                    break;
                }
            }
        }
        if new.v4.is_none() && new.v6.is_none() {
            return Err(why);
        }
        c.port = new.port;
        self.replace_sockets(new);
        Ok(())
    }

    /// `wg_socket_set`.
    fn replace_sockets(&self, new: Sockets) {
        let old = {
            let section = net::view::enter();
            let s = self.sockets.get(&section);
            [s.v4.clone(), s.v6.clone()]
        };
        self.sockets.replace(new);
        for so in old.into_iter().flatten() {
            so.close();
        }
    }

    /// `wg_socket_uninit`.
    fn close(&self) {
        self.replace_sockets(Sockets::default());
    }

    /// `wg_clone_destroy`, its interface gone already.
    pub(crate) fn destroy(&self) {
        self.list(false);
        let mut c = self.conf.lock();
        c.cred = None;
        c.is_running = false;
        self.remove_all(&mut c);
        self.publish(&c);
        drop(c);
        self.close();
        self.forget_handshakes();
    }

    fn publish(&self, c: &Conf) {
        self.allowed.replace(Table::of(&c.allowed));
    }

    /// `wg_peer_destroy`.
    fn remove(&self, c: &mut Conf, r: &Arc<Remote>) {
        r.peer.disable();
        c.disallow_all(r);
        c.peers.retain(|k| !Arc::ptr_eq(&k.remote, r));
        self.local.remove(r);
        r.peer.unstage();
    }

    /// `wg_peer_destroy_all`.
    fn remove_all(&self, c: &mut Conf) {
        for r in c.remotes() {
            self.remove(c, &r);
        }
    }

    /// The FIB that its sockets are said to use (`SIOCGTUNFIB`). Sockets
    /// have none of their own here: only FIB 0 is ever used.
    #[must_use]
    pub fn tunnel_fib(&self) -> u32 {
        self.conf.lock().fib
    }

    /// `SIOCSTUNFIB`.
    ///
    /// # Errors
    ///
    /// `EINVAL` if there is no such FIB.
    pub fn set_tunnel_fib(&self, fib: u32) -> Result<(), Errno> {
        if fib >= net::numfibs() {
            return Err(Errno::EINVAL);
        }
        self.conf.lock().fib = fib;
        Ok(())
    }

    /// `wgc_set`: does as `l` says. What was done before something in it is
    /// refused stays done.
    ///
    /// # Errors
    ///
    /// `EINVAL` for a value that cannot be, `EOPNOTSUPP` for a flag that is
    /// not known, or those of binding a socket.
    pub fn set(&self, l: &NvList) -> Result<(), Errno> {
        let me = self.me.upgrade().ok_or(Errno::ENXIO)?;
        let mut c = self.conf.lock();
        let r = me.apply(&mut c, l);
        self.publish(&c);
        r
    }

    fn apply(self: &Arc<Self>, c: &mut Conf, l: &NvList) -> Result<(), Errno> {
        if l.get_bool("replace-peers") == Some(true) {
            self.remove_all(c);
        }
        if let Some(port) = l.get_number("listen-port") {
            let port = u16::try_from(port).map_err(|_| Errno::EINVAL)?;
            if port != c.port {
                if c.is_running {
                    self.bind(c, port)?;
                } else {
                    c.port = port;
                }
            }
        }
        if let Some(k) = l.get_binary("private-key") {
            let private = key(k)?;
            let had = self.local.keys();
            if had.is_none_or(|(_, had)| !crypto::ct_eq(&had, private)) {
                self.local.set_private(private);
                let public = self.local.keys().map(|k| k.0);
                // Nobody is a peer of itself.
                if let Some(r) = public.and_then(|p| self.local.by_key(&p)) {
                    self.remove(c, &r);
                }
                self.checker.set_public(public.as_ref());
            }
        }
        if let Some(cookie) = l.get_number("user-cookie") {
            let cookie = u32::try_from(cookie).map_err(|_| Errno::EINVAL)?;
            self.set_user_cookie(c, cookie)?;
        }
        for p in l.get_lists("peers").unwrap_or_default() {
            self.apply_peer(c, p)?;
        }
        Ok(())
    }

    /// `wg_socket_set_cookie`.
    fn set_user_cookie(&self, c: &mut Conf, cookie: u32) -> Result<(), Errno> {
        let section = net::view::enter();
        let s = self.sockets.get(&section);
        for so in [&s.v4, &s.v6].into_iter().flatten() {
            so.setopt(SOL_SOCKET, SO_USER_COOKIE, &cookie.to_ne_bytes(), &s.cred)?;
        }
        c.user_cookie = cookie;
        Ok(())
    }

    /// `wg_peer_add`.
    fn apply_peer(self: &Arc<Self>, c: &mut Conf, l: &NvList) -> Result<(), Errno> {
        let public = key(l.get_binary("public-key").ok_or(Errno::EINVAL)?)?;
        if self.local.keys().is_some_and(|k| k.0 == *public) {
            return Ok(());
        }
        let had = self.local.by_key(public);
        if l.get_bool("remove") == Some(true) {
            if let Some(r) = had {
                self.remove(c, &r);
            }
            return Ok(());
        }
        let r = match &had {
            Some(r) => {
                if l.get_bool("replace-allowedips") == Some(true) {
                    c.disallow_all(r);
                }
                Arc::clone(r)
            }
            None => {
                let r = self.local.add(*public, Peer::new(public))?;
                c.peers.push(Known {
                    remote: Arc::clone(&r),
                    allowed: Vec::new(),
                });
                if c.is_running {
                    self.enable(&r);
                }
                r
            }
        };
        let done = self.apply_to(c, &r, l);
        if done.is_err() && had.is_none() {
            self.remove(c, &r);
        }
        done
    }

    fn apply_to(self: &Arc<Self>, c: &mut Conf, r: &Arc<Remote>, l: &NvList) -> Result<(), Errno> {
        if let Some(e) = l.get_binary("endpoint") {
            let remote = match e.get(1).copied() {
                Some(AF_INET) => parse_in(e, false),
                Some(AF_INET6) => parse_in6(e),
                _ => Err(Errno::EINVAL),
            }
            .map_err(|_| Errno::EINVAL)?;
            let mut had = r.peer.endpoint.lock();
            // The address it was heard at is of one family.
            let local = had
                .filter(|h| h.remote.family == remote.family)
                .and_then(|h| h.local);
            *had = Some(Endpoint { remote, local });
        }
        if let Some(k) = l.get_binary("preshared-key") {
            r.set_psk(Some(key(k)?));
        }
        if let Some(n) = l.get_number("persistent-keepalive-interval") {
            let every = u16::try_from(n).map_err(|_| Errno::EINVAL)?;
            self.set_interval(r, every);
        }
        for a in l.get_lists("allowed-ips").unwrap_or_default() {
            let Some(len) = a.get_number("cidr") else {
                continue;
            };
            let flags = a.get_number("flags").unwrap_or(0);
            if flags & !REMOVE_ME != 0 {
                return Err(Errno::EOPNOTSUPP);
            }
            let p = if let Some(b) = a.get_binary("ipv4") {
                Prefix::new(Family::Inet, b, len)
            } else if let Some(b) = a.get_binary("ipv6") {
                Prefix::new(Family::Inet6, b, len)
            } else {
                continue;
            };
            let p = p.ok_or(Errno::EINVAL)?;
            if flags & REMOVE_ME != 0 {
                c.disallow(r, p);
            } else {
                c.allow(r, p);
            }
        }
        Ok(())
    }

    /// `wgc_get`: all there is to say of it, the secret keys only
    /// `with_secrets`.
    #[must_use]
    pub fn get(&self, with_secrets: bool) -> NvList {
        let mut l = NvList::new();
        let c = self.conf.lock();
        if c.port != 0 {
            l.add("listen-port", Value::Number(u64::from(c.port)));
        }
        if c.user_cookie != 0 {
            l.add("user-cookie", Value::Number(u64::from(c.user_cookie)));
        }
        if let Some((public, private)) = self.local.keys() {
            l.add("public-key", binary(&public));
            if with_secrets {
                l.add("private-key", binary(&private));
            }
        }
        if !c.peers.is_empty() {
            let peers = c.peers.iter().map(|k| k.get(with_secrets));
            l.add("peers", Value::Lists(peers.collect()));
        }
        l
    }
}

impl Known {
    fn get(&self, with_secrets: bool) -> NvList {
        let (r, p) = (&self.remote, &self.remote.peer);
        let mut l = NvList::new();
        l.add("public-key", binary(r.public()));
        if with_secrets {
            l.add("preshared-key", binary(&r.psk().unwrap_or_default()));
        }
        if let Some(e) = p.endpoint() {
            let a = &e.remote;
            let name = match a.family {
                Family::Inet => sockaddr_in(v4_of(&a.addr), a.port),
                Family::Inet6 => sockaddr_in6(&a.addr, a.port, a.scope),
            };
            l.add("endpoint", Value::Binary(name));
        }
        // `struct wg_timespec64`.
        let (sec, nsec) = *p.completed.lock();
        let mut time = sec.to_ne_bytes().to_vec();
        time.extend_from_slice(&u64::from(nsec).to_ne_bytes());
        l.add("last-handshake-time", Value::Binary(time));
        // Relaxed: a setting.
        let every = p.interval.load(core::sync::atomic::Ordering::Relaxed);
        l.add(
            "persistent-keepalive-interval",
            Value::Number(u64::from(every)),
        );
        l.add("rx-bytes", Value::Number(p.rx.get()));
        l.add("tx-bytes", Value::Number(p.tx.get()));
        if !self.allowed.is_empty() {
            // The last one first, as FreeBSD has them.
            let all = self.allowed.iter().rev().map(|a| {
                let mut l = NvList::new();
                let name = if a.is_v6() { "ipv6" } else { "ipv4" };
                l.add(name, Value::Binary(a.addr()));
                l.add("cidr", Value::Number(u64::from(a.len())));
                l
            });
            l.add("allowed-ips", Value::Lists(all.collect()));
        }
        l
    }
}
