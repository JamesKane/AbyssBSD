// SPDX-License-Identifier: BSD-2-Clause
//! `lagg`: several Ethernet interfaces, its ports, as one
//! (docs/NET-INTERFACES.md §4). What it sends goes out of a port that its
//! protocol chooses; what its ports receive comes in on it. The ports take
//! its address, its MTU, and the capabilities that all of them have, and go
//! up and down with it.
//!
//! A [`Lagg`] is its interface's device ([`Link`]). Each port's interface
//! has a [`Port`], which the packet paths see in the VNET's view. The packet
//! paths read the `lagg` itself in the network epoch, too ([`Config`]). It
//! and its ports may come to be in different VNETs: what they tell each
//! other are [`crate::jobs`].
//!
//! What the ports and the other end say to each other in LACP is in
//! [`crate::lacp`].
//!
//! Behavior reference: sys/net/if_lagg.c, sys/net/if_lagg.h,
//! sys/kern/uipc_mbufhash.c (`m_ether_tcpip_hash`).

use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::any::Any;
use core::sync::atomic::{AtomicI32, AtomicU32, Ordering};

use abi::errno::Errno;
use abi::lagg::{LacpOpreq, flag, hash as layer, opt, proto};
use abi::net::{
    IFT_ETHER, IFT_IEEE8023ADLAG, IFT_L2VLAN, LINK_STATE_DOWN, LINK_STATE_UNKNOWN, LINK_STATE_UP,
    ifcap, iff, nd6_iff,
};
use mbuf::{Chain, NoBufs, Packet, PktHdr, flags, hash};
use sync::{PreemptLock, SpinLock};

use crate::bpf::{Tap, Way};
use crate::clone::{Ctx, ETHERMTU};
use crate::ether::{self, HDR_LEN, VLAN_ENCAP_LEN};
use crate::ifnet::{Counters, Ifnet, Net, Stats};
use crate::jobs::{Held, Job, Place, stands_on};
use crate::lacp::{self, Lacp, Line, NewPort, Seen};
use crate::link::{Link, LinkRef, Media, ifm};
use crate::view::{Published, Section};
use crate::{Family, Vnet};

/// The cloner's name (`laggname`).
pub const NAME: &str = "lagg";
/// `LAGG_MAX_PORTS`.
pub const MAX_PORTS: usize = 32;
/// The baud rate `ether_ifattach` gives an interface that has none.
const ETHER_BAUD: u64 = 10_000_000;

/// A VNET's `net.link.lagg` settings.
#[derive(Debug)]
pub struct Conf {
    /// A port that is not the one in use is received from, too
    /// (`failover_rx_all`).
    pub failover_rx_all: AtomicI32,
    /// What a new `lagg` starts with.
    pub default_use_flowid: AtomicI32,
    pub default_use_numa: AtomicI32,
    pub default_flowid_shift: AtomicI32,
    /// LACP takes a partner that says nothing for one that has not agreed
    /// (`lacp.default_strict_mode`).
    pub lacp_strict: AtomicI32,
}

impl Default for Conf {
    fn default() -> Self {
        Self {
            failover_rx_all: AtomicI32::new(0),
            default_use_flowid: AtomicI32::new(0),
            default_use_numa: AtomicI32::new(1),
            default_flowid_shift: AtomicI32::new(16),
            lacp_strict: AtomicI32::new(1),
        }
    }
}

/// How a port is chosen (`lagg_proto`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Proto {
    /// None is: nothing is sent or received.
    None,
    /// Each in turn.
    RoundRobin,
    /// The first that was added while its link is up, else the next.
    Failover,
    /// By a hash of the packet's addresses.
    LoadBalance,
    /// By a hash, of those that the other end agrees to.
    Lacp,
    /// All of them.
    Broadcast,
}

impl Proto {
    #[must_use]
    pub const fn number(self) -> u32 {
        match self {
            Self::None => proto::NONE,
            Self::RoundRobin => proto::ROUNDROBIN,
            Self::Failover => proto::FAILOVER,
            Self::LoadBalance => proto::LOADBALANCE,
            Self::Lacp => proto::LACP,
            Self::Broadcast => proto::BROADCAST,
        }
    }

    /// # Errors
    ///
    /// `EPROTONOSUPPORT` for one there is not.
    pub const fn from_number(n: u32) -> Result<Self, Errno> {
        Ok(match n {
            proto::NONE => Self::None,
            proto::ROUNDROBIN => Self::RoundRobin,
            proto::FAILOVER => Self::Failover,
            proto::LOADBALANCE => Self::LoadBalance,
            proto::LACP => Self::Lacp,
            proto::BROADCAST => Self::Broadcast,
            _ => return Err(Errno::EPROTONOSUPPORT),
        })
    }
}

/// An interface that is a `lagg`'s (`struct lagg_port`), and what is to be
/// given back to it.
pub struct Port {
    /// Its number in the protocol, one there is only once.
    id: u32,
    unit: i32,
    lagg: Weak<Lagg>,
    place: Place,
    /// Its type, address and enabled capabilities before.
    ty: u8,
    lladdr: [u8; 6],
    capenable: u32,
    stats: Arc<Stats>,
    /// Its counters as it was added.
    base: Counters,
    /// Changed only under its VNET's lock.
    held: SpinLock<Held>,
}

impl core::fmt::Debug for Port {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Port")
            .field("index", &self.place.1)
            .finish_non_exhaustive()
    }
}

impl Port {
    /// Its interface's type before.
    pub(crate) const fn own_type(&self) -> u8 {
        self.ty
    }

    /// The `lagg` it is of.
    #[must_use]
    pub fn lagg(&self) -> Option<Arc<Lagg>> {
        self.lagg.upgrade()
    }

    /// `f` on its interface, if that is this port still. Holding no lock of
    /// a VNET.
    fn on<R>(&self, f: impl FnOnce(&mut Net, u16) -> R) -> Option<R> {
        let v = self.place.0.upgrade()?;
        let mut n = v.net.lock();
        let p = n.by_index(self.place.1)?.lagg.as_ref()?;
        if !core::ptr::eq(Arc::as_ptr(p), self) {
            return None;
        }
        Some(f(&mut n, self.place.1))
    }

    /// `f` on what the packet paths see of its interface.
    fn seen<R>(
        &self,
        s: &Section,
        f: impl FnOnce(&Arc<Vnet>, &crate::view::IfView) -> R,
    ) -> Option<R> {
        let v = self.place.0.upgrade()?;
        let i = v.net.view(s).by_index(self.place.1)?;
        Some(f(&v, i))
    }

    /// `LAGG_PORTACTIVE`.
    fn is_active(&self, s: &Section) -> bool {
        self.seen(s, |_, i| {
            i.link_state == LINK_STATE_UP && i.flags & iff::UP != 0
        }) == Some(true)
    }

    /// Holds what `now` has of its interface, and no more. In its VNET's
    /// lock, which `n` is of.
    fn hold(&self, n: &mut Net, now: Held) {
        let had = core::mem::take(&mut *self.held.lock());
        let now = had.change(n, self.place.1, now);
        *self.held.lock() = now;
    }

    /// Its interface leaves `n`: nothing is held of it any more.
    pub(crate) fn let_go(&self, n: &mut Net) {
        self.hold(n, Held::default());
    }

    /// `lagg_port_ifdetach`: its interface left.
    pub(crate) fn gone(self: Arc<Self>) {
        if let Some(l) = self.lagg() {
            let _ = l.leave(&self, true);
        }
    }

    /// What it counted since it was added.
    fn since(&self) -> Counters {
        self.stats.read().zip(&self.base, u64::wrapping_sub)
    }

    fn set_address(&self, ll: [u8; 6]) {
        self.on(|n, index| set_address(n, index, ll));
    }
}

fn set_address(n: &mut Net, index: u16, ll: [u8; 6]) {
    let i = n.by_index(index).filter(|i| i.lladdr != Some(ll));
    if let Some(name) = i.map(|i| i.name.clone()) {
        let _ = n.set_lladdr(name.as_bytes(), ll);
    }
}

/// `if_up` and `if_down`.
fn set_up(n: &mut Net, index: u16, up: bool) {
    if let Some((name, f)) = n.by_index(index).map(|i| (i.name.clone(), i.flags)) {
        let f = if up { f | iff::UP } else { f & !iff::UP };
        let _ = n.set_flags(name.as_bytes(), f);
    }
}

/// A `lagg` as the packet paths see it: a change makes another.
#[derive(Clone, Debug)]
struct Config {
    home: Place,
    proto: Proto,
    /// By their interfaces' indexes.
    ports: Vec<Arc<Port>>,
    /// The one that was added first (`sc_primary`).
    primary: Option<Arc<Port>>,
    /// `IFF_DRV_RUNNING`.
    running: bool,
    destroying: bool,
    /// `LAGG_F_HASH*`: what [`flow_hash`] is of.
    layers: u32,
    /// `sc_opts`: `LAGG_OPT_USE_FLOWID` and `LAGG_OPT_USE_NUMA`.
    opts: i32,
    flowid_shift: i32,
    /// How many packets go to a port in turn (`sc_stride`).
    stride: u32,
    lacp: Option<Ways>,
}

/// [`Seen`], with the ports themselves.
#[derive(Clone, Debug)]
struct Ways {
    seen: Seen,
    sends: Vec<Arc<Port>>,
}

impl Config {
    /// The packet paths are to go by what `l` says.
    fn follow(&mut self, l: &Lacp) -> bool {
        let seen = l.seen();
        if self.lacp.as_ref().is_some_and(|w| w.seen == seen) {
            return false;
        }
        let port = |id: &u32| self.ports.iter().find(|p| p.id == *id).cloned();
        let sends = seen.sends.iter().filter_map(port).collect();
        self.lacp = Some(Ways { seen, sends });
        true
    }

    fn is_primary(&self, p: &Port) -> bool {
        let x = self.primary.as_ref();
        x.is_some_and(|x| core::ptr::eq(Arc::as_ptr(x), p))
    }

    /// `lagg_link_active`: `p` if it is active, else the next one after it,
    /// else the first that is.
    fn active<'a>(&'a self, s: &Section, p: Option<&'a Arc<Port>>) -> Option<&'a Arc<Port>> {
        if let Some(p) = p {
            if p.is_active(s) {
                return Some(p);
            }
            let at = self.ports.iter().position(|x| Arc::ptr_eq(x, p));
            let next = at.and_then(|at| self.ports.get(at + 1));
            if let Some(n) = next.filter(|n| n.is_active(s)) {
                return Some(n);
            }
        }
        self.ports.iter().find(|p| p.is_active(s))
    }
}

#[derive(Debug)]
struct State {
    conf: Config,
    /// What ports that left had counted (`detached_counters`).
    detached: Counters,
    /// While that is its protocol.
    lacp: Option<Lacp>,
    /// How often a port stopped being sent out of (`sc_flapping`).
    flapping: u32,
}

/// A `lagg` interface's device (`struct lagg_softc`).
pub struct Lagg {
    me: Weak<Lagg>,
    stats: Arc<Stats>,
    tap: Arc<Tap>,
    /// What [`flow_hash`] starts from (`lb_key`).
    key: u32,
    /// Packets sent in turn (`sc_seq`).
    seq: AtomicU32,
    /// No VNET's lock is taken under it.
    st: PreemptLock<State>,
    /// `st`'s, for the packet paths.
    conf: Published<Config>,
}

impl core::fmt::Debug for Lagg {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Lagg")
            .field("conf", &self.st.lock().conf)
            .finish_non_exhaustive()
    }
}

/// What `SIOCGLAGGOPTS` tells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    pub opts: i32,
    pub active: u32,
    pub flapping: u32,
    pub flowid_shift: i32,
    pub stride: u32,
}

/// What `SIOCGLAGGPORT` tells of a port.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortInfo {
    pub name: String,
    /// `LAGG_PORT_*`.
    pub flags: u32,
    /// What LACP says of it.
    pub lacp: LacpOpreq,
}

/// The `lagg`s that LACP was asked of.
static ALL: SpinLock<Vec<Weak<Lagg>>> = SpinLock::new(Vec::new());

/// `lacp_tick` of all that run: call once a second.
pub fn tick() {
    let all: Vec<Arc<Lagg>> = {
        let mut all = ALL.lock();
        all.retain(|l| l.strong_count() > 0);
        all.iter().filter_map(Weak::upgrade).collect()
    };
    for l in all {
        if l.st.lock().conf.running {
            l.lacp(Lacp::tick);
        }
    }
}

impl Lagg {
    pub(crate) fn arc(&self) -> Option<Arc<Self>> {
        self.me.upgrade()
    }

    fn change<R>(&self, f: impl FnOnce(&mut Config) -> R) -> R {
        let mut st = self.st.lock();
        let r = f(&mut st.conf);
        self.conf.replace(st.conf.clone());
        r
    }

    fn ports(&self) -> Vec<Arc<Port>> {
        self.st.lock().conf.ports.clone()
    }

    /// Its interface's name.
    #[must_use]
    pub fn name(&self) -> Option<String> {
        self.look(|i| i.name.clone())
    }

    /// Its ports' interfaces' indexes.
    pub(crate) fn port_indexes(&self) -> Vec<u16> {
        let st = self.st.lock();
        st.conf.ports.iter().map(|p| p.place.1).collect()
    }

    /// `f` on its interface, wherever that is. Holding no lock of a VNET.
    fn at_home<R>(&self, f: impl FnOnce(&mut Net, u16) -> R) -> Option<R> {
        let (v, index) = {
            let st = self.st.lock();
            (st.conf.home.0.upgrade()?, st.conf.home.1)
        };
        let mut n = v.net.lock();
        let l = n.by_index(index).and_then(of)?;
        if !core::ptr::eq(l, self) {
            return None;
        }
        Some(f(&mut n, index))
    }

    /// `f` of its interface as it is now.
    fn look<R>(&self, f: impl FnOnce(&Ifnet) -> R) -> Option<R> {
        self.at_home(|n, index| n.by_index(index).map(f)).flatten()
    }

    /// `f` on its LACP, if that is its protocol, with the time; and what
    /// comes of it. Holding no lock of a VNET.
    fn lacp(&self, f: impl FnOnce(&mut Lacp, u64)) {
        let (out, ports) = {
            let mut st = self.st.lock();
            let State { conf, lacp, .. } = &mut *st;
            let Some(l) = lacp else {
                return;
            };
            f(l, crate::clock());
            let out = l.take();
            if conf.follow(l) {
                self.conf.replace(conf.clone());
            }
            let flaps = u32::try_from(out.flapped.len()).unwrap_or(0);
            st.flapping = st.flapping.wrapping_add(flaps);
            (out, st.conf.ports.clone())
        };
        let port = |id: u32| ports.iter().find(|p| p.id == id);
        for p in out.flapped.iter().filter_map(|id| port(*id)) {
            let name = p.on(|n, index| n.by_index(index).map(|i| i.name.clone()));
            let name = name.flatten().unwrap_or_default();
            let text = "Interface stopped DISTRIBUTING, possible flapping";
            crate::log(6, &alloc::format!("{name}: {text}\n"));
        }
        for m in out.send {
            let sent = port(m.port).is_some_and(|p| {
                let Ok(data) = Chain::from_slice(&m.data) else {
                    return false;
                };
                let mut hdr = PktHdr::default();
                hdr.flags |= flags::MCAST;
                let s = crate::view::enter();
                Self::send(&s, p, Packet { hdr, data }).is_ok()
            });
            if !sent && let Some(l) = &mut self.st.lock().lacp {
                l.failed(m.port, m.kind);
            }
        }
        if out.link {
            self.at_home(|n, index| {
                // As it is by now.
                let Some((active, baud)) = self.st.lock().lacp.as_ref().map(Lacp::link) else {
                    return;
                };
                n.with_index(index, |i| i.baudrate = baud);
                let up = if active > 0 {
                    LINK_STATE_UP
                } else {
                    LINK_STATE_DOWN
                };
                n.link_state_change(index, up);
            });
        }
    }

    /// `lacp_port_create` for the ports LACP has not yet, and
    /// `lacp_linkstate` for all.
    fn lacp_lines(&self) {
        let Some((home, ll)) = self.look(|i| (i.index, i.lladdr.unwrap_or_default())) else {
            return;
        };
        let line = |p: &Arc<Port>| {
            let l = p.on(|n, index| {
                let i = n.by_index(index)?;
                let media = i.link.0.as_ref()?.media()?;
                Some(Line {
                    is_usable: media.is_full_duplex_ether() && i.link_state == LINK_STATE_UP,
                    media: media.baudrate(),
                    baudrate: i.baudrate,
                })
            });
            (Arc::clone(p), l.flatten())
        };
        let lines: Vec<_> = self.ports().iter().map(line).collect();
        for (p, line) in lines {
            self.lacp(|l, now| {
                if !l.has(p.id) {
                    let new = NewPort {
                        id: p.id,
                        index: p.place.1,
                        unit: p.unit,
                        lladdr: p.lladdr,
                    };
                    l.add(new, ll);
                }
                if let Some(line) = line {
                    l.line(p.id, line, home, now);
                }
            });
        }
        // One that left meanwhile.
        self.lacp(|_, _| ());
    }

    /// `lagg_setflags` and `lagg_setmulti`: the ports receive what this
    /// interface is to.
    pub(crate) fn filter(&self) {
        let Some(mut want) = self.look(Held::wanted) else {
            return;
        };
        if self.proto() == Proto::Lacp {
            want.add_group(lacp::GROUP);
        }
        for p in self.ports() {
            p.on(|n, _| p.hold(n, want.clone()));
        }
    }

    /// `lagg_init` and `lagg_stop`, if its interface went up or down.
    pub(crate) fn flags(&self) {
        let Some((up, ll)) = self.look(|i| (i.flags & iff::UP != 0, i.lladdr)) else {
            return;
        };
        let was = self.change(|c| core::mem::replace(&mut c.running, up));
        if was == up {
            return;
        }
        for p in self.ports() {
            if let Some(ll) = ll.filter(|_| up) {
                p.set_address(ll);
            }
            p.on(|n, index| set_up(n, index, up));
        }
        if up {
            self.capabilities();
        }
    }

    /// `if_setlladdr`, which stops a `lagg` that is up and starts it again.
    pub(crate) fn address(&self) {
        if !self.st.lock().conf.running {
            return;
        }
        let Some(ll) = self.look(|i| i.lladdr).flatten() else {
            return;
        };
        for p in self.ports() {
            p.set_address(ll);
            p.on(|n, index| set_up(n, index, true));
        }
    }

    /// `lagg_linkstate`: its link is up while a port's is.
    pub(crate) fn link_state(&self) {
        if self.proto() == Proto::Lacp {
            return self.lacp_lines();
        }
        let (mut up, mut sum, mut first) = (false, 0u64, 0);
        for p in self.ports() {
            let seen = p.on(|n, index| n.by_index(index).map(|i| (i.link_state, i.baudrate)));
            let Some((state, baud)) = seen.flatten() else {
                continue;
            };
            up |= state == LINK_STATE_UP;
            sum = sum.saturating_add(baud);
            if self.st.lock().conf.is_primary(&p) {
                first = baud;
            }
        }
        let proto = self.st.lock().conf.proto;
        self.at_home(|n, index| {
            let state = if up { LINK_STATE_UP } else { LINK_STATE_DOWN };
            n.link_state_change(index, state);
            n.with_index(index, |i| match proto {
                Proto::Failover => i.baudrate = first,
                Proto::RoundRobin | Proto::LoadBalance | Proto::Broadcast => i.baudrate = sum,
                Proto::None | Proto::Lacp => {}
            });
        });
    }

    /// `lagg_capabilities`: what all ports have, this interface has; what
    /// not all have on, none has.
    pub(crate) fn capabilities(&self) {
        let ports = self.ports();
        let all = || {
            let mut a = [!0u32; 3];
            for p in &ports {
                let one = p.on(|n, index| {
                    n.by_index(index)
                        .map(|i| [i.capabilities, i.capenable, i.hwassist])
                });
                for (a, one) in a.iter_mut().zip(one.flatten().unwrap_or([!0; 3])) {
                    *a &= one;
                }
            }
            if ports.is_empty() { [0; 3] } else { a }
        };
        let ena = all()[1];
        for p in &ports {
            // One that then has less on says so, and this is done again.
            p.on(|n, index| {
                if n.by_index(index).is_some_and(|i| i.capenable != ena) {
                    n.set_caps(index, ena);
                }
            });
        }
        let [cap, ena, assist] = all();
        self.at_home(|n, index| {
            let same = n
                .by_index(index)
                .is_some_and(|i| (i.capabilities, i.capenable, i.hwassist) == (cap, ena, assist));
            if !same {
                n.with_index(index, |i| {
                    (i.capabilities, i.capenable, i.hwassist) = (cap, ena, assist);
                });
                n.tell_caps(index);
            }
        });
    }

    /// `SIOCSIFCAP`: the ports are to have `want` on.
    pub(crate) fn want(&self, want: u32) {
        for p in self.ports() {
            p.on(|n, index| {
                let has = n.by_index(index).map_or(0, |i| i.capabilities);
                n.set_caps(index, want & has);
            });
        }
        self.capabilities();
    }

    /// `SIOCSIFMTU`: its MTU and its ports', or none's. Holding no lock of a
    /// VNET.
    ///
    /// # Errors
    ///
    /// `EINVAL` for one that a port cannot have.
    pub fn set_mtu(&self, mtu: u32) -> Result<(), Errno> {
        let old = self.look(|i| i.mtu).ok_or(Errno::ENXIO)?;
        self.set_ports_mtu(old, mtu)?;
        self.at_home(|n, index| n.force_mtu(index, mtu));
        Ok(())
    }

    /// Its interface was given another MTU than `old`, which is its again if
    /// a port cannot have it.
    pub(crate) fn new_mtu(&self, old: u32) {
        let now = self.look(|i| i.mtu);
        if now.is_some_and(|now| self.set_ports_mtu(old, now).is_err()) {
            self.at_home(|n, index| n.force_mtu(index, old));
        }
    }

    fn set_ports_mtu(&self, old: u32, mtu: u32) -> Result<(), Errno> {
        let name = self.name().unwrap_or_default();
        let ports = self.ports();
        for p in &ports {
            let r = p.on(|n, index| {
                let port = n.by_index(index).map_or(String::new(), |i| i.name.clone());
                n.port_mtu(index, mtu).map_err(|e| (e, port))
            });
            let Some(Err((e, port))) = r else {
                continue;
            };
            crate::log(
                6,
                &alloc::format!(
                    "{name}: failed to change MTU to {mtu} on port {port}, reverting all ports \
                     to original MTU ({old})\n"
                ),
            );
            for p in &ports {
                p.on(|n, index| {
                    let _ = n.port_mtu(index, old);
                });
            }
            return Err(e);
        }
        Ok(())
    }

    /// `lagg_port_destroy`: `p` is its port no more, and is given back what
    /// it had unless its interface is `gone`. Holding no lock of a VNET.
    fn leave(&self, p: &Arc<Port>, gone: bool) -> Result<(), Errno> {
        let ll = {
            let mut st = self.st.lock();
            let at = st.conf.ports.iter().position(|x| Arc::ptr_eq(x, p));
            st.conf.ports.remove(at.ok_or(Errno::ENOENT)?);
            st.detached = st.detached.zip(&p.since(), u64::wrapping_add);
            let mut ll = None;
            if st.conf.is_primary(p) {
                st.conf.primary = st.conf.ports.first().cloned();
                if !st.conf.destroying {
                    ll = Some(st.conf.primary.as_ref().map_or([0; 6], |p| p.lladdr));
                }
            }
            self.conf.replace(st.conf.clone());
            ll
        };
        // Under another address it is another system (`lagg_lacp_lladdr`).
        self.lacp(|l, now| match ll {
            Some(_) => l.clear(now),
            None => l.remove(p.id, now),
        });
        if let Some(ll) = ll {
            self.at_home(|n, index| set_address(n, index, ll));
            for p in self.ports() {
                p.set_address(ll);
            }
        }
        if !gone {
            p.on(|n, index| {
                p.let_go(n);
                n.with_index(index, |i| {
                    i.lagg = None;
                    i.ty = p.ty;
                });
                n.set_caps(index, p.capenable);
                set_address(n, index, p.lladdr);
            });
        }
        self.capabilities();
        self.link_state();
        Ok(())
    }

    /// `SIOCSLAGGDELPORT`: `p` is its port no more. Holding no lock of a
    /// VNET.
    ///
    /// # Errors
    ///
    /// `ENOENT` if it was not.
    pub fn remove(&self, p: &Arc<Port>) -> Result<(), Errno> {
        self.leave(p, false)
    }

    /// `lagg_clone_destroy`: it stops, and has no ports any more. Holding no
    /// lock of a VNET.
    pub(crate) fn dissolve(&self) {
        let was = self.change(|c| {
            c.destroying = true;
            core::mem::replace(&mut c.running, false)
        });
        let ports = self.ports();
        if was {
            for p in &ports {
                p.on(|n, index| set_up(n, index, false));
            }
        }
        for p in &ports {
            let _ = self.leave(p, false);
        }
    }

    #[must_use]
    pub fn proto(&self) -> Proto {
        self.st.lock().conf.proto
    }

    /// `SIOCSLAGG`.
    pub fn set_proto(&self, p: Proto) {
        let was = self.proto();
        if p == Proto::Lacp {
            let mut all = ALL.lock();
            if !all.iter().any(|l| l.ptr_eq(&self.me)) {
                all.push(self.me.clone());
            }
        }
        let strict = {
            let home = self.st.lock().conf.home.0.upgrade();
            // Relaxed: a setting.
            home.is_none_or(|v| v.lagg.lacp_strict.load(Ordering::Relaxed) != 0)
        };
        self.st.lock().lacp = (p == Proto::Lacp).then(|| Lacp::new(strict));
        self.change(|c| {
            c.lacp = None;
            if p == Proto::RoundRobin {
                // Relaxed: any packet may be the first.
                self.seq.store(0, Ordering::Relaxed);
                c.stride = 1;
            }
            c.proto = p;
        });
        // FreeBSD leaves the link down after LACP until a port's changes.
        if p == Proto::Lacp || was == Proto::Lacp {
            self.filter();
            self.link_state();
        }
    }

    /// `LAGG_F_HASH*`: what tells one flow from another.
    #[must_use]
    pub fn layers(&self) -> u32 {
        self.st.lock().conf.layers
    }

    /// `SIOCSLAGGHASH`.
    ///
    /// # Errors
    ///
    /// `EINVAL` for none.
    pub fn set_layers(&self, layers: u32) -> Result<(), Errno> {
        if layers & layer::MASK == 0 {
            return Err(Errno::EINVAL);
        }
        self.change(|c| c.layers = layers & layer::MASK);
        Ok(())
    }

    #[must_use]
    pub fn options(&self) -> Options {
        let s = crate::view::enter();
        let c = self.conf.get(&s);
        let mut active = c.ports.iter().filter(|p| p.is_active(&s)).count();
        let (mut opts, st) = (c.opts, self.st.lock());
        if let Some(l) = &st.lacp {
            active = l.link().0;
            for (on, o) in [
                (l.tx_test, opt::LACP_TXTEST),
                (l.rx_test, opt::LACP_RXTEST),
                (l.strict, opt::LACP_STRICT),
                (l.fast, opt::LACP_FAST_TIMO),
            ] {
                opts |= if on { o } else { 0 };
            }
        }
        Options {
            opts,
            active: u32::try_from(active).unwrap_or(0),
            flapping: st.flapping,
            flowid_shift: c.flowid_shift,
            stride: c.stride,
        }
    }

    /// `SIOCSLAGGOPTS`: option `o`, on, or off if negative; or the shift or
    /// the stride.
    ///
    /// # Errors
    ///
    /// `EINVAL` for one there is not, or that its protocol has not.
    pub fn set_option(&self, o: i32, shift: i32, stride: u32) -> Result<(), Errno> {
        if let opt::LACP_STRICT | opt::LACP_TXTEST | opt::LACP_RXTEST | opt::LACP_FAST_TIMO =
            o.saturating_abs()
        {
            let mut st = self.st.lock();
            let l = st.lacp.as_mut().ok_or(Errno::EINVAL)?;
            match o.saturating_abs() {
                opt::LACP_STRICT => l.strict = o > 0,
                opt::LACP_TXTEST => l.tx_test = o > 0,
                opt::LACP_RXTEST => l.rx_test = o > 0,
                _ => l.set_fast(o > 0),
            }
            return Ok(());
        }
        self.change(|c| {
            match o {
                // From before the stride had an option of its own.
                0 if stride == 0 => {}
                0 | opt::RR_LIMIT => {
                    if c.proto != Proto::RoundRobin || stride == 0 {
                        return Err(Errno::EINVAL);
                    }
                    c.stride = stride;
                }
                opt::FLOWIDSHIFT => c.flowid_shift = shift,
                opt::USE_FLOWID | opt::USE_NUMA => c.opts |= o,
                // As FreeBSD has it, which turns off more than it is asked
                // to: the option, negative, has other bits.
                _ if o == -opt::USE_FLOWID || o == -opt::USE_NUMA => c.opts &= !o,
                _ => return Err(Errno::EINVAL),
            }
            Ok(())
        })
    }

    /// `lagg_port2req`: port `p`, if it is one of its.
    #[must_use]
    pub fn port_info(&self, p: &Port) -> Option<PortInfo> {
        let s = crate::view::enter();
        let c = self.conf.get(&s);
        c.ports
            .iter()
            .find(|x| core::ptr::eq(Arc::as_ptr(x), p))
            .and_then(|p| self.info(c, &s, p))
    }

    /// Its ports, in order (`SIOCGLAGG`).
    #[must_use]
    pub fn port_infos(&self) -> Vec<PortInfo> {
        let s = crate::view::enter();
        let c = self.conf.get(&s);
        c.ports.iter().filter_map(|p| self.info(c, &s, p)).collect()
    }

    /// `lacp_req`: what LACP says of all.
    #[must_use]
    pub fn lacp_info(&self) -> LacpOpreq {
        let st = self.st.lock();
        st.lacp.as_ref().map_or(LacpOpreq::default(), Lacp::about)
    }

    fn info(&self, c: &Config, s: &Section, p: &Arc<Port>) -> Option<PortInfo> {
        let name = p.seen(s, |_, i| i.names.name.clone())?;
        let (mut flags, mut lacp) = (0, LacpOpreq::default());
        match c.proto {
            Proto::None => {}
            Proto::Lacp => {
                let st = self.st.lock();
                let of = st.lacp.as_ref().and_then(|l| l.about_port(p.id));
                (flags, lacp) = of.unwrap_or_default();
            }
            Proto::Failover => {
                if c.is_primary(p) {
                    flags |= flag::MASTER;
                }
                let on = c.active(s, c.primary.as_ref());
                if on.is_some_and(|on| Arc::ptr_eq(on, p)) {
                    flags |= flag::ACTIVE;
                }
            }
            Proto::RoundRobin | Proto::LoadBalance | Proto::Broadcast => {
                if p.is_active(s) {
                    flags |= flag::ACTIVE;
                }
            }
        }
        Some(PortInfo { name, flags, lacp })
    }

    /// The port that `m` goes out of, for a protocol that has one.
    fn choose<'a>(&self, c: &'a Config, s: &Section, m: &Packet) -> Option<&'a Arc<Port>> {
        let count = u32::try_from(c.ports.len()).ok().filter(|&n| n != 0)?;
        let at = match c.proto {
            Proto::None | Proto::Broadcast => return None,
            Proto::Failover => return c.active(s, c.primary.as_ref()),
            Proto::RoundRobin => {
                // Relaxed: only that each packet has its number.
                let seq = self.seq.fetch_add(1, Ordering::Relaxed);
                seq.checked_div(c.stride).unwrap_or(seq)
            }
            Proto::LoadBalance => self.flow(c, m),
            Proto::Lacp => {
                let w = c.lacp.as_ref()?;
                if w.seen.quiet_until != 0 && crate::clock() < w.seen.quiet_until {
                    return None;
                }
                let count = u32::try_from(w.sends.len()).ok().filter(|&n| n != 0)?;
                return w.sends.get((self.flow(c, m) % count) as usize);
            }
        };
        c.active(s, c.ports.get((at % count) as usize))
    }

    /// The number of the flow that `m` is of.
    fn flow(&self, c: &Config, m: &Packet) -> u32 {
        if c.opts & opt::USE_FLOWID != 0 && m.hdr.hash_type != hash::NONE {
            let shift = u32::try_from(c.flowid_shift).unwrap_or(u32::MAX);
            m.hdr.flowid.checked_shr(shift).unwrap_or(0)
        } else {
            flow_hash(c.layers, m, self.key)
        }
    }

    /// `lagg_enqueue`: `m` out of port `p`, straight to its device.
    fn send(s: &Section, p: &Port, m: Packet) -> Result<(), NoBufs> {
        p.seen(s, |v, i| match &i.link.0 {
            Some(l) => l.transmit(v, i.index, None, m),
            None => Err(NoBufs),
        })
        .unwrap_or(Err(NoBufs))
    }

    /// Whether `m`, which `port` received, was LACP's (`lagg_lacp_input`).
    fn is_slow(&self, port: &Port, m: &Packet) -> bool {
        let mut b = [0; lacp::FRAME_LEN + 1];
        let n = m.data.copy_out(0, &mut b);
        if b[12..14] != lacp::ETHERTYPE.to_be_bytes() {
            return false;
        }
        let mut was = false;
        self.lacp(|l, now| was = l.input(port.id, &b[..n], now));
        was
    }

    /// `lagg_bcast_start`: out of every port that is active.
    fn send_all(&self, c: &Config, s: &Section, m: Packet) -> Result<(), NoBufs> {
        let mut last: Option<&Arc<Port>> = None;
        for p in c.ports.iter().filter(|p| p.is_active(s)) {
            if let Some(l) = last.replace(p) {
                let Ok(copy) = m.copy() else {
                    self.stats.oerrors.add(1);
                    last = Some(l);
                    break;
                };
                let _ = Self::send(s, l, copy);
            }
        }
        Self::send(s, last.ok_or(NoBufs)?, m)
    }
}

impl Link for Lagg {
    /// `lagg_transmit_ethernet`.
    fn transmit(
        &self,
        _vnet: &Arc<Vnet>,
        _index: u16,
        _family: Option<Family>,
        m: Packet,
    ) -> Result<(), NoBufs> {
        self.tap.mtap(&m, Way::Out);
        let failed = || {
            self.stats.oerrors.add(1);
            NoBufs
        };
        // On a `vlan` on a `lagg`, and so on: not to the stack's end.
        if crate::is_stack_ending() {
            return Err(failed());
        }
        let s = crate::view::enter();
        let c = self.conf.get(&s);
        if c.proto == Proto::Broadcast {
            if !c.ports.iter().any(|p| p.is_active(&s)) {
                return Err(failed());
            }
            return self.send_all(c, &s, m);
        }
        let p = self.choose(c, &s, &m).ok_or_else(failed)?;
        Self::send(&s, p, m)
    }

    /// `lagg_media_status`.
    fn media(&self) -> Option<Media> {
        let s = crate::view::enter();
        let up = self.conf.get(&s).ports.iter().any(|p| p.is_active(&s));
        Some(Media {
            current: ifm::ETHER | ifm::AUTO,
            active: ifm::ETHER | ifm::AUTO,
            status: ifm::AVALID | if up { ifm::ACTIVE } else { 0 },
            supported: ifm::ETHER | ifm::AUTO,
        })
    }

    fn moved(&self, vnet: &Arc<Vnet>, index: u16) {
        self.change(|c| c.home = (Arc::downgrade(vnet), index));
    }

    fn runs_while_up(&self) -> bool {
        true
    }

    /// `ENETDOWN` with no port to send out of.
    fn ready(&self) -> Result<(), Errno> {
        let s = crate::view::enter();
        let c = self.conf.get(&s);
        let can = match c.proto {
            Proto::None => false,
            Proto::Lacp => c.lacp.as_ref().is_some_and(|w| !w.sends.is_empty()),
            _ => c.ports.iter().any(|p| p.is_active(&s)),
        };
        if can {
            return Ok(());
        }
        self.stats.oerrors.add(1);
        Err(Errno::ENETDOWN)
    }

    /// `lagg_get_counter`: what its ports counted while they were its, too.
    fn counters(&self, own: Counters) -> Counters {
        let st = self.st.lock();
        let ports = st.conf.ports.iter();
        ports.fold(own.zip(&st.detached, u64::wrapping_add), |sum, p| {
            sum.zip(&p.since(), u64::wrapping_add)
        })
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// The device of interface `i`, if it is a `lagg`.
#[must_use]
pub fn of(i: &Ifnet) -> Option<&Lagg> {
    let l = i.link.0.as_ref()?;
    l.as_any().downcast_ref::<Lagg>()
}

/// The `lagg` that interface `name` of `n` is, if it is one.
#[must_use]
pub fn named(n: &Net, name: &[u8]) -> Option<Arc<Lagg>> {
    n.by_name(name).and_then(of).and_then(Lagg::arc)
}

/// `lagg_input_ethernet`: frame `m` arrived on `port`, an interface of
/// `vnet`. Comes back, on the `lagg` and with its VNET, if the `lagg`
/// receives from that port.
pub(crate) fn input(vnet: &Vnet, port: &Port, mut m: Packet) -> Option<(Arc<Vnet>, Packet)> {
    let l = port.lagg.upgrade()?;
    let s = crate::view::enter();
    let c = l.conf.get(&s);
    if !c.running {
        return None;
    }
    if c.proto == Proto::Lacp && m.hdr.flags & flags::VLANTAG == 0 && l.is_slow(port, &m) {
        return None;
    }
    let is_from_here = match c.proto {
        Proto::None => false,
        Proto::Lacp => c
            .lacp
            .as_ref()
            .is_some_and(|w| w.seen.receives.contains(&port.id)),
        Proto::RoundRobin | Proto::LoadBalance | Proto::Broadcast => true,
        // Relaxed: a setting.
        Proto::Failover => {
            c.is_primary(port)
                || vnet.lagg.failover_rx_all.load(Ordering::Relaxed) != 0
                || c.primary.as_ref().is_none_or(|p| !p.is_active(&s))
                    && c.active(&s, c.primary.as_ref())
                        .is_none_or(|p| core::ptr::eq(Arc::as_ptr(p), port))
        }
    };
    if !is_from_here {
        return None;
    }
    let home = c.home.0.upgrade()?;
    m.hdr.rcvif = c.home.1;
    m.hdr.vnet = home.id;
    l.tap.ether_mtap(&m, Way::In);
    Some((home, m))
}

/// `FNV1_32_INIT` and `fnv_32_buf`.
const FNV_INIT: u32 = 33_554_467;

fn fnv(b: &[u8], h: u32) -> u32 {
    b.iter()
        .fold(h, |h, b| h.wrapping_mul(0x0100_0193) ^ u32::from(*b))
}

/// `m_ether_tcpip_hash`: a number for the flow that frame `m` is of, from
/// `h` and the addresses in the headers of `layers`.
fn flow_hash(layers: u32, m: &Packet, mut h: u32) -> u32 {
    fn take<const N: usize>(m: &Packet, off: usize) -> Option<[u8; N]> {
        let mut b = [0u8; N];
        (m.data.copy_out(off, &mut b) == N).then_some(b)
    }
    const IPV4: usize = 20;
    let on = |l: u32| layers & l != 0;
    let mut off = HDR_LEN;
    let Some(eh) = take::<HDR_LEN>(m, 0) else {
        return h;
    };
    let mut ty = u16::from_be_bytes([eh[12], eh[13]]);
    if on(layer::L2) {
        h = fnv(&eh[..6], fnv(&eh[6..12], h));
    }
    if m.hdr.flags & flags::VLANTAG != 0 && on(layer::L2) {
        h = fnv(&m.hdr.vlan_tag.to_ne_bytes(), h);
    } else if ty == ether::ty::VLAN {
        let Some(v) = take::<VLAN_ENCAP_LEN>(m, off) else {
            return h;
        };
        if on(layer::L2) {
            h = fnv(&v[..2], h);
        }
        ty = u16::from_be_bytes([v[2], v[3]]);
        off += VLAN_ENCAP_LEN;
    }
    match ty {
        ether::ty::IP => {
            let Some(ip) = take::<IPV4>(m, off) else {
                return h;
            };
            if on(layer::L3) {
                h = fnv(&ip[12..20], h);
            }
            let len = usize::from(ip[0] & 0xf) * 4;
            // `IPPROTO_TCP`, `IPPROTO_UDP`, `IPPROTO_SCTP`.
            if on(layer::L4)
                && matches!(ip[9], 6 | 17 | 132)
                && len >= IPV4
                && let Some(ports) = take::<4>(m, off + len)
            {
                h = fnv(&ports, h);
            }
        }
        ether::ty::IPV6 => {
            let Some(ip6) = take::<40>(m, off) else {
                return h;
            };
            if on(layer::L3) {
                h = fnv(&ip6[8..40], h);
            }
            if on(layer::L4) {
                h = fnv(&[0, ip6[1] & 0xf, ip6[2], ip6[3]], h);
            }
        }
        _ => {}
    }
    h
}

/// Whether the cloner makes interfaces of name `name`.
#[must_use]
pub fn is_name(name: &[u8]) -> bool {
    crate::clone::matches(NAME, name)
}

/// `lagg_clone_create`: `lagg` `unit`, a unit that is taken for it.
pub(crate) fn create(vnet: &Arc<Vnet>, unit: i32, ctx: &Ctx) -> String {
    let name = alloc::format!("{NAME}{unit}");
    let mut n = vnet.net.lock();
    let index = n.next_index();
    // Relaxed, all: settings.
    let set = |x: &AtomicI32| x.load(Ordering::Relaxed);
    let mut opts = 0;
    if set(&vnet.lagg.default_use_flowid) != 0 {
        opts |= opt::USE_FLOWID;
    }
    if set(&vnet.lagg.default_use_numa) != 0 {
        opts |= opt::USE_NUMA;
    }
    let conf = Config {
        home: (Arc::downgrade(vnet), index),
        proto: Proto::Failover,
        ports: Vec::new(),
        primary: None,
        running: false,
        destroying: false,
        layers: layer::MASK,
        opts,
        flowid_shift: set(&vnet.lagg.default_flowid_shift),
        stride: 0,
        lacp: None,
    };
    let l = Arc::new_cyclic(|me| Lagg {
        me: me.clone(),
        stats: Arc::new(Stats::default()),
        tap: Tap::ether(),
        key: fnv(&ctx.random[..4], FNV_INIT),
        seq: AtomicU32::new(0),
        conf: Published::new(conf.clone()),
        st: PreemptLock::new(State {
            conf,
            detached: Counters::default(),
            lacp: None,
            flapping: 0,
        }),
    });
    n.attach(Ifnet {
        index,
        name: name.clone(),
        dname: NAME,
        dunit: unit,
        home: vnet.id,
        fib: 0,
        flags: iff::BROADCAST | iff::SIMPLEX | iff::MULTICAST,
        mtu: ETHERMTU,
        metric: 0,
        ty: IFT_ETHER,
        link_state: LINK_STATE_UNKNOWN,
        capabilities: ifcap::HWSTATS,
        capenable: ifcap::HWSTATS,
        hwassist: 0,
        nd6_flags: nd6_iff::PERFORMNUD | nd6_iff::IFDISABLED | nd6_iff::AUTO_LINKLOCAL,
        nd: crate::ifnet::NdInfo::DEFAULT,
        description: None,
        groups: alloc::vec![String::from(NAME)],
        addrs: Vec::new(),
        epoch: ctx.now,
        lastchange: (ctx.now, 0),
        stats: Arc::clone(&l.stats),
        lladdr: Some([0; 6]),
        baudrate: ETHER_BAUD,
        bpf: Some(Arc::clone(&l.tap)),
        pcount: 0,
        amcount: 0,
        maddrs: Vec::new(),
        pcp: crate::ifnet::PCP_NONE,
        bridge: None,
        trunk: None,
        lagg: None,
        // What it has of its own (`ether_ifattach`), whatever its ports'.
        hwaddr: Some([0; 6]),
        link: LinkRef(Some(l)),
    });
    name
}

/// `lagg_port_create`: interface `port` is a port of `lagg` `index`, both in
/// `n`. It loses its IPv6 addresses, whether or not it then becomes one.
///
/// # Errors
///
/// `EINVAL` for a `lagg`, or what stands on this one, `ENXIO` as it is
/// destroyed, `ENOSPC` with [`MAX_PORTS`], `EEXIST` if it is one already,
/// `EBUSY` if it is another's, `EPROTONOSUPPORT` for no Ethernet; and its
/// device's, if it cannot have the `lagg`'s MTU.
pub fn add(n: &mut Net, index: u16, port: u16) -> Result<(), Errno> {
    let i = n.by_index(index).ok_or(Errno::ENXIO)?;
    let l = of(i).and_then(Lagg::arc).ok_or(Errno::EINVAL)?;
    let name = i.name.clone();
    let say = |what: core::fmt::Arguments<'_>| crate::log(6, &alloc::format!("{name}: {what}\n"));
    if n.detach6(port) {
        let p = n.by_index(port).map_or("", |i| i.name.as_str());
        say(format_args!(
            "IPv6 addresses on {p} have been removed before adding it as a member to prevent \
             IPv6 address scope violation."
        ));
    }
    let (i, p) = (
        n.by_index(index).ok_or(Errno::ENXIO)?,
        n.by_index(port).ok_or(Errno::EINVAL)?,
    );
    if port == index {
        say(format_args!("cannot add a lagg to itself as a port"));
        return Err(Errno::EINVAL);
    }
    let count = {
        let st = l.st.lock();
        if st.conf.destroying {
            return Err(Errno::ENXIO);
        }
        st.conf.ports.len()
    };
    if count >= MAX_PORTS {
        return Err(Errno::ENOSPC);
    }
    if let Some(on) = &p.lagg {
        return Err(if on.lagg.ptr_eq(&l.me) {
            Errno::EEXIST
        } else {
            Errno::EBUSY
        });
    }
    if !matches!(p.ty, IFT_ETHER | IFT_L2VLAN) {
        return Err(Errno::EPROTONOSUPPORT);
    }
    let lladdr = p.lladdr.ok_or(Errno::EPROTONOSUPPORT)?;
    if of(p).is_some() || stands_on(n, port, index) {
        return Err(Errno::EINVAL);
    }
    let (mtu, port_mtu, port_name) = (i.mtu, p.mtu, p.name.clone());
    let address = i.lladdr.unwrap_or_default();
    static IDS: AtomicU32 = AtomicU32::new(0);
    let it = Arc::new(Port {
        // Relaxed: only that each has its own.
        id: IDS.fetch_add(1, Ordering::Relaxed),
        unit: p.dunit,
        lagg: l.me.clone(),
        place: (n.owner.clone(), port),
        ty: p.ty,
        lladdr,
        capenable: p.capenable,
        stats: Arc::clone(&p.stats),
        base: p.stats.read(),
        held: SpinLock::new(Held::default()),
    });
    if count == 0 {
        n.force_mtu(index, port_mtu);
        set_address(n, index, lladdr);
    } else {
        if mtu != port_mtu {
            n.port_mtu(port, mtu)
                .inspect_err(|_| say(format_args!("invalid MTU for {port_name}")))?;
        }
        set_address(n, port, address);
    }
    n.with_index(port, |i| {
        i.lagg = Some(Arc::clone(&it));
        i.ty = IFT_IEEE8023ADLAG;
    });
    l.change(|c| {
        let at = c.ports.partition_point(|x| x.place.1 < port);
        c.ports.insert(at, Arc::clone(&it));
        c.primary.get_or_insert(it);
    });
    n.jobs.push(Job::LaggFilter(Arc::clone(&l)));
    n.jobs.push(Job::LaggCaps(Arc::clone(&l)));
    n.jobs.push(Job::LaggLink(l));
    Ok(())
}
