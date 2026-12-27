// SPDX-License-Identifier: BSD-2-Clause
//! Drivers that come and go with a loaded module (docs/drivers/modules.md §7).
//!
//! A module's declarations join the table the matcher reads, and unbound devices are offered to
//! them (FreeBSD's `devclass_driver_added`). Removing them detaches every device one of them has,
//! waiting out attaches and detaches under way (`devclass_delete_driver`), and leaves no node
//! naming them. A module's code is reached through its drivers' bindings, which exist only
//! between those two, so once [`Manager::remove_drivers`] returns, none does.
//!
//! What the kernel keeps of a module past that must be in the kernel's own memory: the names and
//! the other borrowed data of a declaration are copied here ([`intern`]).

use alloc::boxed::Box;
use alloc::collections::BTreeSet;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

use sched::Sleepable;
use sync::SpinLock;

use super::{Manager, StartPhase, Topology};
use crate::driver::{DriverDecl, Hint};
use crate::types::{
    Announce, AttachError, DetachReason, DeviceId, Ids, NodeState, SuspendBy, UnitOrder,
};

/// The strings copied out of modules, each kept once.
static STRINGS: SpinLock<BTreeSet<&'static str>> = SpinLock::new(BTreeSet::new());

/// `s` in the kernel's memory, for the life of the kernel: equal strings share one copy, so
/// loading a module again takes no more.
pub fn intern(s: &str) -> &'static str {
    let mut strings = STRINGS.lock();
    if let Some(kept) = strings.get(s) {
        return kept;
    }
    let kept: &'static str = Box::leak(Box::from(s));
    strings.insert(kept);
    kept
}

/// As [`intern`], for a list of names.
fn intern_names(names: &[&str]) -> &'static [&'static str] {
    static LISTS: SpinLock<Vec<&'static [&'static str]>> = SpinLock::new(Vec::new());
    if names.is_empty() {
        return &[];
    }
    let names: Vec<&'static str> = names.iter().map(|n| intern(n)).collect();
    let mut lists = LISTS.lock();
    if let Some(kept) = lists.iter().find(|l| ***l == *names) {
        return kept;
    }
    let kept: &'static [&'static str] = names.leak();
    lists.push(kept);
    kept
}

/// As [`intern`], for a driver's hinted units.
fn intern_hints(hints: &[Hint]) -> &'static [Hint] {
    static LISTS: SpinLock<Vec<&'static [Hint]>> = SpinLock::new(Vec::new());
    if hints.is_empty() {
        return &[];
    }
    let mut lists = LISTS.lock();
    if let Some(kept) = lists.iter().find(|l| ***l == *hints) {
        return kept;
    }
    let kept: &'static [Hint] = hints.to_vec().leak();
    lists.push(kept);
    kept
}

/// What one module's drivers share.
#[derive(Debug, Default)]
pub(super) struct Owner {
    /// A detach left a grant of one of them outstanding: something may still reach the module.
    pinned: AtomicBool,
}

/// The places of one module's drivers in the manager's table.
#[derive(Debug)]
pub struct ModuleDrivers {
    places: Vec<usize>,
    owner: Arc<Owner>,
}

/// Why a module's drivers could not be removed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoveError {
    /// A driver refused to detach.
    Busy,
    /// A driver did not give back all it was granted (a driver bug), so the module's code may
    /// still be reached: it must stay mapped.
    Pinned,
}

/// What stands in a place whose module is gone.
fn retired(name: &'static str) -> DriverDecl {
    DriverDecl {
        name,
        ids: Ids::None,
        yields: &[],
        hints: &[],
        announce: Announce::Quiet,
        suspend: SuspendBy::Asking,
        unit_order: UnitOrder::Discovery,
        describe: |_, _| String::new(),
        unit: |_, _| None,
        attach: |_| Err(AttachError::Decline),
    }
}

impl Manager {
    /// Adds a loaded module's drivers to the matcher, and offers them every device no driver has.
    pub fn add_drivers(&self, s: &Sleepable, decls: &[DriverDecl]) -> ModuleDrivers {
        let owner = Arc::new(Owner::default());
        let mut places = Vec::with_capacity(decls.len());
        {
            let mut t = self.topo.write(s);
            for decl in decls {
                let decl = DriverDecl {
                    name: intern(decl.name),
                    yields: intern_names(decl.yields),
                    hints: intern_hints(decl.hints),
                    ..*decl
                };
                let place = if let Some(i) = t.free_drivers.pop() {
                    t.drivers[i] = decl;
                    t.owners[i] = Some(Arc::clone(&owner));
                    i
                } else {
                    t.drivers.push(decl);
                    t.owners.push(Some(Arc::clone(&owner)));
                    t.drivers.len() - 1
                };
                places.push(place);
            }
            self.offer_unbound(&mut t, &places);
        }
        self.bump();
        ModuleDrivers { places, owner }
    }

    /// Matches every node that has no driver, and again every node whose attach failed that one
    /// of the drivers at `added` could drive (FreeBSD leaves such a device to be probed again).
    fn offer_unbound(&self, t: &mut Topology, added: &[usize]) {
        let unbound: Vec<DeviceId> = (0..u32::try_from(t.nodes.len()).unwrap_or(0))
            .filter_map(|i| t.id(i))
            .filter(|&id| {
                t.node(id).is_some_and(|n| {
                    let retry = matches!(n.state, NodeState::Failed(_))
                        && added
                            .iter()
                            .any(|&d| t.drivers[d].ids.rank_for(&n.ident).is_some());
                    (n.state == NodeState::NotPresent || retry)
                        && n.driver.is_none()
                        && n.disabled.is_none()
                        && n.adopted.is_none()
                })
            })
            .collect();
        for id in unbound {
            if let Some(n) = t.node_mut(id) {
                n.state = NodeState::NotPresent;
            }
            self.match_node(t, id);
        }
    }

    /// Detaches every device the module's drivers have and takes the drivers out of the matcher.
    /// `force` detaches even where a driver would refuse (`kldunload -f`). When this returns
    /// `Ok`, no binding of the module's exists and nothing will make one.
    ///
    /// # Errors
    ///
    /// [`RemoveError::Busy`], with the drivers still there; [`RemoveError::Pinned`], with them
    /// gone from the matcher and the module's memory still to be kept.
    pub fn remove_drivers(
        &self,
        s: &Sleepable,
        module: &mut ModuleDrivers,
        force: bool,
    ) -> Result<(), RemoveError> {
        let places = &module.places.clone();
        let ours = |d: Option<usize>| d.is_some_and(|d| places.contains(&d));
        // No new match from here on.
        let ids: Vec<Ids> = {
            let mut t = self.topo.write(s);
            places
                .iter()
                .map(|&i| core::mem::replace(&mut t.drivers[i].ids, Ids::None))
                .collect()
        };
        let restore = || {
            let mut t = self.topo.write(s);
            for (&i, &ids) in places.iter().zip(&ids) {
                t.drivers[i].ids = ids;
            }
            self.offer_unbound(&mut t, places);
            drop(t);
            self.bump();
            Err(RemoveError::Busy)
        };
        loop {
            // Read before looking, so a job that ends after the look still wakes this.
            let done = self.jobs_done.load(Ordering::Acquire);
            let mut t = self.topo.write(s);
            let mut attached = Vec::new();
            let mut changing = false;
            let mut refused = false;
            for i in 0..u32::try_from(t.nodes.len()).unwrap_or(0) {
                let Some(id) = t.id(i) else {
                    continue;
                };
                let Some(n) = t.node(id).filter(|n| ours(n.driver)) else {
                    continue;
                };
                match n.state {
                    NodeState::Attaching | NodeState::Detaching(_) => changing = true,
                    NodeState::Attached if n.in_use => changing = true,
                    NodeState::Attached => {
                        refused |= n.binding.as_ref().is_some_and(|b| b.may_detach().is_err());
                        attached.push(id);
                    }
                    _ => {}
                }
            }
            if changing {
                drop(t);
                self.idle_q
                    .wait_until(s, || self.jobs_done.load(Ordering::Acquire) != done);
                continue;
            }
            if refused && !force {
                drop(t);
                return restore();
            }
            if attached.is_empty() {
                // Under the same lock as the look: nothing can begin in between.
                self.forget(&mut t, places);
                break;
            }
            drop(t);
            let why = if force {
                DetachReason::Forced
            } else {
                DetachReason::Requested
            };
            for id in attached {
                // Gone or going meanwhile: the next look sees it.
                if self.detach(id, why, s) == Err(super::DetachError::Busy) {
                    return restore();
                }
            }
        }
        // The places are another's to take now.
        module.places.clear();
        self.bump();
        if module.owner.pinned.load(Ordering::Acquire) {
            return Err(RemoveError::Pinned);
        }
        Ok(())
    }

    /// Takes `places` out of every node that names them, and frees them. No node is attached,
    /// attaching, or detaching with one.
    fn forget(&self, t: &mut Topology, places: &[usize]) {
        for i in 0..t.nodes.len() {
            let Some(n) = t.nodes[i].as_mut() else {
                continue;
            };
            n.declined.retain(|d| !places.contains(d));
            if n.fixed.is_some_and(|d| places.contains(&d)) {
                n.fixed = None;
            }
            // Waiting for a supplier with one of them chosen.
            if let Some(d) = n.driver.filter(|d| places.contains(d)) {
                n.driver = None;
                n.state = NodeState::NotPresent;
                n.start = StartPhase::Attach;
                if let Some(u) = n.unit.take() {
                    let name = t.drivers[d].name;
                    t.units.release(name, u);
                }
            }
        }
        for &i in places {
            t.drivers[i] = retired(t.drivers[i].name);
            t.owners[i] = None;
            t.free_drivers.push(i);
        }
        self.release_starts(t);
    }

    /// Records that the detach of a device of driver `place` left grants
    /// outstanding, or its instance.
    pub(super) fn pin_if_leaked(&self, place: usize, report: &crate::DetachReport, s: &Sleepable) {
        if report.leaked_grants == 0 && !report.kept {
            return;
        }
        if let Some(Some(owner)) = self.topo.read(s).owners.get(place) {
            owner.pinned.store(true, Ordering::Release);
        }
    }
}
