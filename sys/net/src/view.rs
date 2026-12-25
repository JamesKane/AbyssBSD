// SPDX-License-Identifier: BSD-2-Clause
//! What the packet paths read of a VNET's interfaces and addresses,
//! without its lock: a copy made when a writer changes them, published
//! for readers inside the network epoch (docs/net/networking.md §6). FreeBSD
//! reads `ifnet`, `in_ifaddr` and its address hash under `NET_EPOCH` the
//! same way; its writers change the objects in place under the lock,
//! where these build a new copy, so a reader never sees half a change.
//!
//! A view goes when a newer one replaces it, after every section that
//! might still read it has ended (`epoch_call`).
//!
//! Behavior reference: sys/net/if.c (`ifnet_byindex`, under the epoch),
//! sys/netinet/in.c (`in_localip`, `INADDR_HASH`).

use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicPtr, Ordering};

use crate::Family;
use crate::addr::In6;
use crate::addr::v4_of;
use crate::ifnet::{Ifaddr, Net, Route, Stats};
use crate::link::LinkRef;

/// The network epoch (`net_epoch_preempt`).
pub static NET_EPOCH: epoch::Epoch = epoch::Epoch::new("net");

/// A read section of the network epoch (`NET_EPOCH_ENTER`): only [`enter`]
/// makes one, so what is read under it is safe from this epoch's frees.
#[derive(Debug)]
#[must_use = "a section ends when dropped"]
pub struct Section {
    _in: epoch::Section<'static>,
}

/// Enters the network epoch.
pub fn enter() -> Section {
    Section {
        _in: NET_EPOCH.enter(),
    }
}

/// An interface as the packet paths see it.
#[derive(Debug)]
pub struct IfView {
    pub index: u16,
    pub flags: u32,
    pub fib: u16,
    pub ty: u8,
    pub mtu: u32,
    pub capenable: u32,
    /// `if_hwassist`.
    pub hwassist: u32,
    pub lladdr: Option<[u8; 6]>,
    /// `ND6_IFF_*`.
    pub nd6_flags: u32,
    /// Neighbor discovery's `CurHopLimit` (`chlim`).
    pub chlim: u8,
    /// `IN6_LINKMTU`.
    pub linkmtu6: u32,
    pub bpf: Option<Arc<crate::bpf::Tap>>,
    pub stats: Arc<Stats>,
    pub addrs: Vec<Ifaddr>,
    /// The driver's side (`if_transmit`).
    pub link: LinkRef,
    /// The bridge it is a member of (`if_bridge`).
    pub bridge: Option<Arc<crate::bridge::Bridge>>,
    /// The VLANs on it (`if_vlantrunk`).
    pub trunk: Option<Arc<crate::vlan::Trunk>>,
    /// The `lagg` it is a port of (`if_lagg`).
    pub lagg: Option<Arc<crate::lagg::Port>>,
    pub link_state: u8,
    /// [`crate::ifnet::Ifnet::is_link_dead`].
    pub link_dead: bool,
    pub names: Names,
}

/// An interface's name and its groups'.
#[derive(Clone, Debug)]
pub struct Names {
    pub name: String,
    /// Without `all`, which every interface is in.
    pub groups: Vec<String>,
}

impl IfView {
    /// Its IPv4 addresses.
    pub fn addrs4(&self) -> impl Iterator<Item = &Ifaddr> {
        self.addrs.iter().filter(|a| a.family == Family::Inet)
    }
}

/// A VNET's interfaces and addresses at one moment.
#[derive(Debug)]
pub struct View {
    /// In the order of [`Net::ifaces`].
    pub ifaces: Vec<IfView>,
    /// The routes, with their next hops (the FIBs' `nhop_object`s).
    pub routes: Vec<Route>,
    /// `net.route.hash_outbound`.
    pub hash_outbound: bool,
}

impl View {
    /// A copy of what `n` has now.
    #[must_use]
    pub fn of(n: &Net) -> Self {
        Self {
            ifaces: n
                .ifaces
                .iter()
                .map(|i| IfView {
                    index: i.index,
                    flags: i.flags,
                    fib: i.fib,
                    ty: i.ty,
                    mtu: i.mtu,
                    capenable: i.capenable,
                    hwassist: i.hwassist,
                    lladdr: i.lladdr,
                    nd6_flags: i.nd6_flags,
                    chlim: i.nd.chlim,
                    linkmtu6: i.linkmtu6(),
                    bpf: i.bpf.clone(),
                    stats: Arc::clone(&i.stats),
                    addrs: i.addrs.clone(),
                    link: LinkRef(i.link.0.clone()),
                    bridge: i.bridge.clone(),
                    trunk: i.trunk.clone(),
                    lagg: i.lagg.clone(),
                    link_state: i.link_state,
                    link_dead: i.is_link_dead(),
                    names: Names {
                        name: i.name.clone(),
                        groups: i.groups.clone(),
                    },
                })
                .collect(),
            routes: n.routes.clone(),
            hash_outbound: n.hash_outbound,
        }
    }

    /// The interface with index `index` (`ifnet_byindex`).
    #[must_use]
    pub fn by_index(&self, index: u16) -> Option<&IfView> {
        self.ifaces.iter().find(|i| i.index == index)
    }

    /// `lo0`'s index (`V_loif`), 0 before there is one.
    #[must_use]
    pub fn loif(&self) -> u16 {
        self.ifaces
            .iter()
            .find(|i| i.ty == abi::net::IFT_LOOP)
            .map_or(0, |i| i.index)
    }

    /// The route to `dst` in table `fib` (`fib4_lookup`), as
    /// [`Net::route_in`].
    #[must_use]
    pub fn route_in(&self, fib: u16, family: Family, dst: &In6) -> Option<&Route> {
        crate::ifnet::route_in(&self.routes, fib, family, dst)
    }

    /// Whether `a` is an IPv4 address of some interface (`in_localip`).
    #[must_use]
    pub fn is_local4(&self, a: &[u8; 4]) -> bool {
        self.ifaces
            .iter()
            .any(|i| i.addrs4().any(|x| v4_of(&x.addr) == *a))
    }
}

/// Where the current one of something read inside the network epoch is
/// published: a VNET's view, a hook's filters.
/// `Sync`, as readers on every CPU share it.
#[derive(Debug)]
pub struct Published<T: Send + Sync + 'static>(AtomicPtr<T>);

impl<T: Send + Sync + 'static> Published<T> {
    #[must_use]
    pub fn new(v: T) -> Self {
        Self(AtomicPtr::new(Box::into_raw(Box::new(v))))
    }

    /// The current one, for as long as the section `_s` lasts.
    pub fn get<'s>(&self, _s: &'s Section) -> &'s T {
        // Acquire: pairs with the release in `replace`; it was
        // built before it was published.
        let p = self.0.load(Ordering::Acquire);
        // SAFETY: never null (set at `new` and by `replace`); one is
        // freed only by `retire`, after every section that began before
        // it was unpublished has ended, and `_s` began before any
        // unpublishing of the one loaded here can have been waited out.
        unsafe { &*p }
    }

    /// Publishes `v` in place of the current one, which goes once no
    /// section can still see it.
    pub fn replace(&self, v: T) {
        // Release: its contents before the pointer.
        let old = self.0.swap(Box::into_raw(Box::new(v)), Ordering::AcqRel);
        retire(old);
    }
}

impl<T: Send + Sync + 'static> Drop for Published<T> {
    fn drop(&mut self) {
        retire(*self.0.get_mut());
    }
}

/// Drops `x` after a grace period (`epoch_call`): for what a reader in a
/// section may still be looking at when its writer unlinked it.
pub fn defer_drop<T: Send + 'static>(x: T) {
    defer(Box::new(move || drop(x)));
}

/// Runs `f` after a grace period (`epoch_call`).
pub fn defer(f: Box<dyn FnOnce() + Send>) {
    if NET_EPOCH.call(f) {
        kick_reclaim();
    }
}

/// Wakes the epoch's callback task (set once at start-up).
static RECLAIM_KICK: sync::Once<fn()> = sync::Once::new();

/// Sets what wakes the network epoch's callback task when a deferred call
/// is queued with none waiting.
pub fn set_reclaim_kick(f: fn()) {
    let _ = RECLAIM_KICK.set(f);
}

fn kick_reclaim() {
    if let Some(k) = RECLAIM_KICK.get() {
        k();
    }
}

/// Deferred calls waiting for a grace period.
#[must_use]
pub fn pending() -> usize {
    NET_EPOCH.pending()
}

/// Frees `old` after a grace period (`epoch_call`).
fn retire<T: Send + 'static>(old: *mut T) {
    let old = SendPtr(old);
    defer(Box::new(move || {
        let p = old;
        // SAFETY: unpublished before this call was queued, so after the
        // grace period no section can still read it; made by
        // `Box::into_raw`, freed once.
        drop(unsafe { Box::from_raw(p.0) });
    }));
}

/// A retired one's pointer, carried to the deferred free.
struct SendPtr<T>(*mut T);

// SAFETY: `T` is `Send`, and the pointer is only used
// to free it once, on whichever CPU runs the call.
unsafe impl<T: Send> Send for SendPtr<T> {}

/// Waits until no section can still see an interface just taken out,
/// and frees the views that held it (`if_detach_internal`'s
/// `epoch_drain_callbacks(net_epoch_preempt)`): its device goes only
/// after this. Thread context, holding no lock, outside any section and
/// any deferred call: inside one it would wait for itself.
pub fn drain() {
    NET_EPOCH.drain(&mut core::hint::spin_loop);
}

/// Frees the views whose grace period has passed (the epoch's callback
/// task): call from a thread that may wait, holding no lock; `pause`
/// yields while it waits.
pub fn reclaim(pause: &mut dyn FnMut()) {
    NET_EPOCH.reclaim(pause);
}
