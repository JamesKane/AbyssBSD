// SPDX-License-Identifier: BSD-2-Clause
//! What interfaces on interfaces share (docs/NET-INTERFACES.md §1): where
//! the other end is, what one has of the one under it, and what they tell
//! each other. The two ends may be in different VNETs, whose locks are never
//! held together: what one end tells the other is a [`Job`], done as the
//! lock it was noticed under is let go.

use alloc::collections::VecDeque;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;

use abi::net::iff;
use sync::SpinLock;

use crate::Vnet;
use crate::bridge::Bridge;
use crate::ifnet::{Ifnet, Net};
use crate::lagg::{self, Lagg, Port};
use crate::link::LinkRef;
use crate::vlan::{self, Vlan};

/// Where an interface is: its VNET, and its index there.
pub(crate) type Place = (Weak<Vnet>, u16);

pub(crate) fn same(a: &Place, b: &Place) -> bool {
    a.1 == b.1 && Weak::ptr_eq(&a.0, &b.0)
}

/// What an interface has of one under it, on its own interface's behalf
/// (`ifv_pflags` and `vlan_mc_listhead`, `lp_ifflags` and `lp_mc_head`):
/// each is let go once.
#[derive(Clone, Debug, Default)]
pub(crate) struct Held {
    promisc: bool,
    allmulti: bool,
    groups: Vec<[u8; 6]>,
}

impl Held {
    /// What interface `i` is to receive.
    pub(crate) fn wanted(i: &Ifnet) -> Self {
        Self {
            promisc: i.flags & iff::PROMISC != 0,
            allmulti: i.flags & iff::ALLMULTI != 0,
            groups: i.maddrs.iter().map(|m| m.0).collect(),
        }
    }

    pub(crate) fn add_group(&mut self, g: [u8; 6]) {
        if !self.groups.contains(&g) {
            self.groups.push(g);
        }
    }

    /// Takes what `now` has and this has not of interface `index` of `n`, and
    /// lets go of the rest. Returns what is held then.
    pub(crate) fn change(self, n: &mut Net, index: u16, mut now: Self) -> Self {
        if now.promisc != self.promisc && n.promisc(index, now.promisc).is_err() {
            now.promisc = self.promisc;
        }
        if now.allmulti != self.allmulti && n.allmulti(index, now.allmulti).is_err() {
            now.allmulti = self.allmulti;
        }
        for g in self.groups.iter().filter(|g| !now.groups.contains(g)) {
            let _ = n.del_multi(index, *g);
        }
        now.groups
            .retain(|g| self.groups.contains(g) || n.add_multi(index, *g, false).is_ok());
        now
    }
}

/// Whether interface `top` is `index`, or stands on it by way of `vlan`s and
/// `lagg`s in `n`.
pub(crate) fn stands_on(n: &Net, top: u16, index: u16) -> bool {
    let mut seen = alloc::vec![top];
    let mut at = 0;
    while let Some(&i) = seen.get(at) {
        if i == index {
            return true;
        }
        at += 1;
        let Some(i) = n.by_index(i) else {
            continue;
        };
        let mut under = lagg::of(i).map_or(Vec::new(), Lagg::port_indexes);
        under.extend(vlan::of(i).map(|v| v.info().0));
        for u in under {
            if !seen.contains(&u) {
                seen.push(u);
            }
        }
    }
    false
}

/// What an interface is told of another, or a device of its interface, once
/// the lock is let go that the change was made under.
#[derive(Clone, Debug)]
pub(crate) enum Job {
    /// A `vlan`'s interface is to receive more, or less, than it did.
    Parent(Arc<Vlan>),
    /// Its parent's link state and speed (`vlan_link_state`).
    Link(Arc<Vlan>, u8, u64),
    /// Its parent's address (`vlan_iflladdr`).
    Address(Arc<Vlan>, [u8; 6]),
    /// Its parent's capabilities, or those its user wants, changed
    /// (`vlan_trunk_capabilities`).
    Caps(Arc<Vlan>),
    /// Its parent left (`vlan_ifdetach`), which was there.
    Gone(Arc<Vlan>, Weak<Vnet>, u16),
    /// A `lagg`'s interface is to receive more, or less, than it did.
    LaggFilter(Arc<Lagg>),
    /// It goes up or down, and its ports with it (`lagg_init`, `lagg_stop`).
    LaggFlags(Arc<Lagg>),
    /// It was given another address, which its ports take.
    LaggAddress(Arc<Lagg>),
    /// A port's link state changed (`lagg_port_state`).
    LaggLink(Arc<Lagg>),
    /// A port's capabilities changed (`lagg_capabilities`).
    LaggCaps(Arc<Lagg>),
    /// Its user wants these capabilities on (`SIOCSIFCAP`).
    LaggWant(Arc<Lagg>, u32),
    /// It was given another MTU than this one.
    LaggMtu(Arc<Lagg>, u32),
    /// A port left (`lagg_port_ifdetach`).
    LaggGone(Arc<Port>),
    /// A bridge's spanning tree has something to do.
    Bridge(Arc<Bridge>),
    /// Its interface goes up or down, or moved
    /// ([`Link::settle`](crate::link::Link::settle)).
    Settle(LinkRef),
}

impl Job {
    fn run(self) {
        match self {
            Self::Parent(v) => v.tell_parent(),
            Self::Link(v, state, baudrate) => v.at_home(|n, index| {
                n.with_index(index, |i| i.baudrate = baudrate);
                n.link_state_change(index, state);
            }),
            Self::Address(v, ll) => v.at_home(|n, index| {
                let name = n.by_index(index).map(|i| i.name.clone());
                let _ = n.set_lladdr(name.unwrap_or_default().as_bytes(), ll);
            }),
            Self::Caps(v) => v.capabilities(),
            Self::Gone(v, vnet, index) => v.leave(&(vnet, index)),
            Self::LaggFilter(l) => l.filter(),
            Self::LaggFlags(l) => l.flags(),
            Self::LaggAddress(l) => l.address(),
            Self::LaggLink(l) => l.link_state(),
            Self::LaggCaps(l) => l.capabilities(),
            Self::LaggWant(l, want) => l.want(want),
            Self::LaggMtu(l, old) => l.new_mtu(old),
            Self::LaggGone(p) => p.gone(),
            Self::Bridge(b) => b.stp_work(),
            Self::Settle(l) => {
                if let Some(l) = l.0 {
                    l.settle();
                }
            }
        }
    }
}

/// Jobs to do, and whether someone is at them.
static JOBS: SpinLock<(VecDeque<Job>, bool)> = SpinLock::new((VecDeque::new(), false));

/// Does `jobs`, holding no lock. One at a time in the system: those that a
/// job leads to, and other CPUs' meanwhile, are done by whoever is at it, so
/// that interfaces on interfaces take no more stack than one does.
pub(crate) fn run(jobs: Vec<Job>) {
    {
        let mut q = JOBS.lock();
        q.0.extend(jobs);
        if core::mem::replace(&mut q.1, true) {
            return;
        }
    }
    loop {
        let job = {
            let mut q = JOBS.lock();
            let job = q.0.pop_front();
            q.1 = job.is_some();
            job
        };
        match job {
            Some(j) => j.run(),
            None => return,
        }
    }
}
