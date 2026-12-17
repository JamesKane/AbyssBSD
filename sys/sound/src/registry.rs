// SPDX-License-Identifier: BSD-2-Clause
//! The sound devices that exist (`devclass_find("pcm")`), for `sndstat`, `SNDCTL_SYSINFO`, and the
//! default unit (`hw.snd.default_unit`).

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicI32, Ordering};

use sync::SpinLock;

use sched::Sleepable;
use sync::Once;

use crate::aggregate::Link;
use crate::pcm::Pcm;

/// What the kernel does when a device appears or goes: its nodes, sysctls, and events.
pub trait Observer: Send + Sync {
    fn added(&self, s: &Sleepable, p: &Arc<Pcm>);
    /// `was_default`: it was the default unit, which has moved on.
    fn removed(&self, s: &Sleepable, p: &Arc<Pcm>, was_default: bool);
}

static OBSERVER: Once<&'static dyn Observer> = Once::new();

/// Installs the kernel's observer, once.
pub fn set_observer(o: &'static dyn Observer) {
    let _ = OBSERVER.set(o);
}

static DEVICES: SpinLock<Vec<Arc<Pcm>>> = SpinLock::new(Vec::new());
/// `snd_unit`: the default unit, -1 until a device attaches.
static DEFAULT_UNIT: AtomicI32 = AtomicI32::new(-1);
/// `snd_unit_auto`: -1 until the first device attaches, then 1 while the best unit is the
/// default and 0 once somebody chose one.
static DEFAULT_AUTO: AtomicI32 = AtomicI32::new(-1);

/// Adds a device, in unit order.
pub fn add(s: &Sleepable, p: Arc<Pcm>) {
    // A member of an aggregate plugged in again takes its place back.
    for d in all() {
        if let Some(Link::Virtual(g)) = d.link()
            && g.rejoin(&p)
        {
            break;
        }
    }
    insert(&p);
    attach_default(&p);
    if let Some(o) = OBSERVER.get() {
        o.added(s, &p);
    }
    crate::native::device_added(&p);
}

/// Takes a device away.
pub fn remove(s: &Sleepable, p: &Arc<Pcm>) {
    let link = p.link();
    p.set_link(None);
    take(p);
    match link {
        // The aggregate's own device: its members are free again.
        Some(Link::Virtual(g)) => {
            for m in &g.members() {
                m.set_link(None);
            }
        }
        // Without its clock an aggregate cannot go on.
        Some(Link::Member(g, 0)) => {
            if let Some(d) = g.device() {
                remove(s, &d);
            }
        }
        Some(Link::Member(g, i)) => g.drop_follower(i),
        None => {}
    }
    // No cycle runs for it again: whoever waits for one must look again.
    p.wake_all_channels();
    let was_default = detach_default(p);
    crate::native::device_removed(p);
    if let Some(o) = OBSERVER.get() {
        o.removed(s, p, was_default);
    }
}

/// The list's half of [`add`].
pub(crate) fn insert(p: &Arc<Pcm>) {
    let mut d = DEVICES.lock();
    d.push(Arc::clone(p));
    d.sort_by_key(|p| p.config().unit);
}

/// The list's half of [`remove`].
pub(crate) fn take(p: &Arc<Pcm>) {
    DEVICES.lock().retain(|x| !Arc::ptr_eq(x, p));
}

/// Every device, by unit.
#[must_use]
pub fn all() -> Vec<Arc<Pcm>> {
    DEVICES.lock().clone()
}

/// The device with unit `unit`.
#[must_use]
pub fn unit(unit: u32) -> Option<Arc<Pcm>> {
    DEVICES
        .lock()
        .iter()
        .find(|p| p.config().unit == unit)
        .cloned()
}

/// `pcm_best_unit`: the unit that can play and record, else one that can play, else the rest;
/// `old` wins a tie.
fn best_unit(old: i32) -> i32 {
    let mut best = -1;
    let mut best_prio = -100;
    for p in DEVICES.lock().iter() {
        let c = p.config();
        let mut prio = 0;
        if c.play == 0 {
            prio -= 10;
        }
        if c.rec == 0 {
            prio -= 2;
        }
        let unit = i32::try_from(c.unit).unwrap_or(i32::MAX);
        if prio > best_prio || (prio == best_prio && unit == old) {
            best = unit;
            best_prio = prio;
        }
    }
    best
}

/// What `pcm_register` does about the default unit when `p` attaches.
pub(crate) fn attach_default(p: &Arc<Pcm>) {
    let unit = i32::try_from(p.config().unit).unwrap_or(i32::MAX);
    let old = DEFAULT_UNIT.load(Ordering::Relaxed);
    if DEFAULT_AUTO.load(Ordering::Relaxed) < 0 {
        DEFAULT_AUTO.store(i32::from(old < 0), Ordering::Relaxed);
    }
    let auto = DEFAULT_AUTO.load(Ordering::Relaxed);
    let now = if old < 0 || auto > 1 {
        unit
    } else if auto == 1 {
        best_unit(old)
    } else {
        old
    };
    if now != old {
        DEFAULT_UNIT.store(now, Ordering::Relaxed);
        crate::native::default_changed();
    }
}

/// What `pcm_unregister` does when `p` goes away; true if it was the default.
pub(crate) fn detach_default(p: &Arc<Pcm>) -> bool {
    let unit = i32::try_from(p.config().unit).unwrap_or(i32::MAX);
    let was = DEFAULT_UNIT.load(Ordering::Relaxed) == unit;
    if was {
        DEFAULT_UNIT.store(best_unit(-1), Ordering::Relaxed);
        if DEFAULT_AUTO.load(Ordering::Relaxed) == 0 {
            DEFAULT_AUTO.store(1, Ordering::Relaxed);
        }
        crate::native::default_changed();
    }
    was
}

/// `hw.snd.default_auto`.
#[must_use]
pub fn default_auto() -> i32 {
    DEFAULT_AUTO.load(Ordering::Relaxed)
}

/// Sets `hw.snd.default_auto`.
pub fn set_default_auto(v: i32) {
    DEFAULT_AUTO.store(v, Ordering::Relaxed);
}

/// `hw.snd.default_unit`.
#[must_use]
pub fn default_unit() -> i32 {
    DEFAULT_UNIT.load(Ordering::Relaxed)
}

/// Sets `hw.snd.default_unit`: `EINVAL` for a unit that does not exist.
///
/// # Errors
///
/// `EINVAL` if no device has that unit.
pub fn set_default_unit(u: i32) -> Result<(), abi::errno::Errno> {
    if u32::try_from(u).ok().and_then(unit).is_none() {
        return Err(abi::errno::Errno::EINVAL);
    }
    DEFAULT_UNIT.store(u, Ordering::Relaxed);
    DEFAULT_AUTO.store(0, Ordering::Relaxed);
    crate::native::default_changed();
    Ok(())
}
