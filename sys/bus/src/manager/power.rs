// SPDX-License-Identifier: BSD-2-Clause
//! Suspending and resuming devices (docs/drivers/model.md §6.3).
//!
//! A driver may have its devices detached instead ([`SuspendBy::Detaching`]):
//! they wait for their parent to resume, and attach again.
//!
//! A device is suspended after what is below it and what uses it, and
//! resumed before them. If one refuses, those that did suspend are resumed.
//! While a device is suspended nothing attaches below it, and it is resumed
//! before it detaches.
//!
//! Behavior reference: sys/kern/subr_bus.c (`devctl2_ioctl`,
//! `bus_generic_suspend`, `bus_generic_resume`).

use alloc::vec::Vec;

use abi::errno::Errno;
use sched::Sleepable;

use super::{DetachError, Manager, Topology};
use crate::types::{DetachReason, DeviceId, NodeState, SuspendBy};

impl Topology {
    fn detaches_to_suspend(&self, id: DeviceId) -> bool {
        self.node(id)
            .and_then(|n| self.drivers.get(n.driver?))
            .is_some_and(|d| d.suspend == SuspendBy::Detaching)
    }

    /// `top` and the attached devices below it or using one of them, each
    /// after those that depend on it, the newest first. What is below one
    /// that is to be detached is left out.
    fn dependents_first(&self, top: DeviceId) -> Vec<DeviceId> {
        let mut out = Vec::new();
        // The second time a node comes up, what depends on it is out.
        let mut stack = alloc::vec![(top, false)];
        let mut seen = alloc::vec![top];
        while let Some((id, done)) = stack.pop() {
            let Some(n) = self.node(id).filter(|n| n.state == NodeState::Attached) else {
                continue;
            };
            if done {
                out.push(id);
                continue;
            }
            stack.push((id, true));
            if self.detaches_to_suspend(id) {
                continue;
            }
            let children = n.children.iter().filter_map(|&c| self.id(c));
            let users = self.graph.consumers(id.index).filter_map(|e| {
                let c = self.id(e.consumer)?;
                let uses = self.node(c).is_some_and(|n| n.uses.contains(&id));
                e.detaches(uses).then_some(c)
            });
            for c in children.chain(users) {
                if !seen.contains(&c) {
                    seen.push(c);
                    stack.push((c, false));
                }
            }
        }
        out
    }
}

impl Manager {
    /// Whether `id` is suspended.
    #[must_use]
    pub fn is_suspended(&self, id: DeviceId, s: &Sleepable) -> bool {
        self.topo.read(s).node(id).is_some_and(|n| n.suspended)
    }

    /// Marks `id` suspended, unless something that depends on it is not, or
    /// is attaching or detaching. From here a detach below it waits for the
    /// suspend to end, and resumes it ([`Self::wake`]). A lost device is
    /// `ENXIO`.
    fn begin_suspend(&self, id: DeviceId, s: &Sleepable) -> Result<(), Errno> {
        let mut t = self.topo.write(s);
        let n = t.node(id).filter(|n| !n.lost).ok_or(Errno::ENXIO)?;
        let busy = n.children.iter().filter_map(|&c| t.id(c)).any(|c| {
            t.node(c)
                .is_some_and(|n| matches!(n.state, NodeState::Attaching | NodeState::Detaching(_)))
        }) || t
            .dependents_first(id)
            .into_iter()
            .any(|d| d != id && t.node(d).is_some_and(|n| !n.suspended));
        if busy {
            return Err(Errno::EBUSY);
        }
        if let Some(n) = t.node_mut(id) {
            n.suspended = true;
        }
        Ok(())
    }

    fn end_suspend(&self, id: DeviceId, s: &Sleepable) {
        if let Some(n) = self.topo.write(s).node_mut(id) {
            n.suspended = false;
        }
    }

    /// Suspends `id` and what depends on it, and gives those that were not
    /// suspended already, in order. The caller holds `changing`.
    pub(super) fn suspend(&self, id: DeviceId, s: &Sleepable) -> Result<Vec<DeviceId>, Errno> {
        self.wait_settled(id, s);
        let order: Vec<(DeviceId, bool)> = {
            let t = self.topo.read(s);
            let order = t.dependents_first(id).into_iter();
            order.map(|d| (d, t.detaches_to_suspend(d))).collect()
        };
        // It has nothing to wait for with its parent awake.
        if order.last().is_some_and(|&(_, detaches)| detaches) {
            return Err(Errno::EOPNOTSUPP);
        }
        let mut detached = Vec::new();
        let result = self.suspend_all(&order, &mut detached, s);
        // Each now waits for its parent, or attaches at once if that did not
        // suspend.
        for d in detached {
            let _ = self.probe_and_attach(d, s);
        }
        result
    }

    /// Suspends each device of `order`, or detaches it if it says so, which
    /// goes in `detached`. After a failure those that did suspend are resumed.
    fn suspend_all(
        &self,
        order: &[(DeviceId, bool)],
        detached: &mut Vec<DeviceId>,
        s: &Sleepable,
    ) -> Result<Vec<DeviceId>, Errno> {
        let mut done = Vec::new();
        for &(d, detaches) in order {
            let r = if detaches {
                match self.detach(d, DetachReason::Requested, s) {
                    Ok(()) => {
                        detached.push(d);
                        Ok(false)
                    }
                    Err(DetachError::Busy) => Err(Errno::EBUSY),
                    // It went meanwhile.
                    Err(_) => Ok(false),
                }
            } else {
                self.suspend_one(d, s)
            };
            match r {
                Ok(true) => done.push(d),
                Ok(false) => {}
                Err(e) => {
                    let name = self.nameunit(d, s).unwrap_or_default();
                    self.platform
                        .log(format_args!("{name}: did not suspend: error {}", e as i32));
                    for d in done.into_iter().rev() {
                        let _ = self.resume_one(d, s);
                    }
                    return Err(e);
                }
            }
        }
        Ok(done)
    }

    /// Resumes `id` and what depends on it, and reports the first that did
    /// not come back. The caller holds `changing`.
    pub(super) fn resume(&self, id: DeviceId, s: &Sleepable) -> Result<(), Errno> {
        let order = self.topo.read(s).dependents_first(id);
        self.resume_all(&order, s)
    }

    /// Resumes each device of `order`, the last first.
    pub(super) fn resume_all(&self, order: &[DeviceId], s: &Sleepable) -> Result<(), Errno> {
        let mut result = Ok(());
        for &d in order.iter().rev() {
            result = result.and(self.resume_one(d, s));
        }
        result
    }

    /// Suspends one device; false if it was suspended.
    fn suspend_one(&self, id: DeviceId, s: &Sleepable) -> Result<bool, Errno> {
        let ops = self.child_ops(id, s);
        self.with_binding(id, s, |b| {
            if self.is_suspended(id, s) {
                return Ok(false);
            }
            self.begin_suspend(id, s)?;
            if let Some(o) = &ops {
                o.suspending();
            }
            if let Err(e) = b.suspend(s) {
                self.end_suspend(id, s);
                return Err(e);
            }
            b.quiet_handlers(true);
            if let Some(o) = &ops {
                o.power_off(s);
            }
            Ok(true)
        })
        .unwrap_or_else(|| match self.state(id, s) {
            // The kernel's own.
            Some(NodeState::Attached) => Err(Errno::ENXIO),
            // Detached meanwhile.
            _ => Ok(false),
        })
    }

    /// Resumes one device, if it is suspended. If it, or what it is below,
    /// does not come back, its driver is told so, and it is lost.
    fn resume_one(&self, id: DeviceId, s: &Sleepable) -> Result<(), Errno> {
        let ops = self.child_ops(id, s);
        self.with_binding(id, s, |b| {
            if !self.is_suspended(id, s) {
                return Ok(());
            }
            let power = if self.parent_lost(id, s) {
                Err(Errno::ENXIO)
            } else {
                ops.as_ref().map_or(Ok(()), |o| o.power_on(s))
            };
            let r = match power {
                Ok(()) => {
                    b.quiet_handlers(false);
                    let r = b.resume(s);
                    if r.is_err() {
                        b.quiet_handlers(true);
                    }
                    r
                }
                e => {
                    b.lost(s);
                    e
                }
            };
            if let Some(n) = self.topo.write(s).node_mut(id) {
                n.suspended = false;
                n.lost = r.is_err();
            }
            if let Err(e) = r {
                let name = self.nameunit(id, s).unwrap_or_default();
                self.platform
                    .log(format_args!("{name}: did not resume: error {}", e as i32));
            }
            r
        })
        .unwrap_or(Ok(()))
    }

    fn parent_lost(&self, id: DeviceId, s: &Sleepable) -> bool {
        let t = self.topo.read(s);
        let parent = t.node(id).and_then(|n| n.parent).and_then(|p| t.id(p));
        parent.and_then(|p| t.node(p)).is_some_and(|n| n.lost)
    }

    /// `id` and what it is below, from the top down, that are suspended.
    fn suspended_above(&self, id: DeviceId, s: &Sleepable) -> Vec<DeviceId> {
        let t = self.topo.read(s);
        let mut up = Vec::new();
        let mut at = Some(id);
        while let Some(i) = at {
            let Some(n) = t.node(i) else { break };
            if n.suspended {
                up.push(i);
            }
            at = n.parent.and_then(|p| t.id(p));
        }
        up.reverse();
        up
    }

    /// Whether something `id` is below is suspended.
    pub(super) fn below_suspended(&self, id: DeviceId, s: &Sleepable) -> bool {
        self.suspended_above(id, s).into_iter().any(|d| d != id)
    }

    /// Resumes `id`, and before it what it is below, for its detach.
    pub(super) fn wake(&self, id: DeviceId, s: &Sleepable) {
        if self.suspended_above(id, s).is_empty() {
            return;
        }
        // Not in the middle of a reset.
        let _reset = self.resetting.lock(s);
        for d in self.suspended_above(id, s) {
            let _ = self.resume_one(d, s);
        }
    }
}
