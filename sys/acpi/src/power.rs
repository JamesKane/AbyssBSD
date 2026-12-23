// SPDX-License-Identifier: BSD-2-Clause
//! Device power: a device's `_PR0` power resources are on and its `_PS0`
//! has run (D0) before its driver attaches, as FreeBSD's
//! `acpi_pwr_switch_consumer` brings a device to D0.
//!
//! Power resources are shared: one is switched on (`_ON`, unless its
//! `_STA` says it already is) for its first consumer and counted after
//! that.
//!
//! A device that has nothing but power resources, which another device's
//! driver switches as one of its supplies, offers them as a power domain
//! ([`resources`]).
//!
//! Behavior reference: sys/dev/acpica/acpi_powerres.c.

use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use alloc::vec::Vec;

use aml::{Host, Interpreter, NodeId, ObjectType, Value};
use bus::provider::{PerfLevel, PowerDomain, ProviderError};
use sched::Sleepable;
use sync::SpinLock;

/// Consumers of each power resource that is on. Only the AML thread
/// touches it.
static REFS: SpinLock<BTreeMap<NodeId, u32>> = SpinLock::new(BTreeMap::new());

/// What [`to_d0`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PoweredUp {
    /// Power resources it switched on.
    pub switched_on: u32,
    /// Whether `_PS0` ran.
    pub ps0: bool,
}

/// The power resources of `node`'s `_PR0`.
fn pr0(interp: &mut Interpreter, node: NodeId, host: &mut dyn Host) -> Vec<NodeId> {
    match interp.evaluate_child(node, "_PR0", Vec::new(), host) {
        Ok(Some(Value::Package(refs))) => refs
            .iter()
            .filter_map(|r| interp.resolve_value_name(r))
            .filter(|&r| interp.object_type(r) == Some(ObjectType::PowerResource))
            .collect(),
        _ => Vec::new(),
    }
}

/// Brings `node` to D0: its `_PR0` power resources on, then `_PS0`.
pub fn to_d0(interp: &mut Interpreter, node: NodeId, host: &mut dyn Host) -> PoweredUp {
    let mut out = PoweredUp::default();
    let resources = pr0(interp, node, host);
    for r in resources {
        let first = {
            let mut refs = REFS.lock();
            let n = refs.entry(r).or_insert(0);
            *n += 1;
            *n == 1
        };
        if !first {
            continue;
        }
        let on = matches!(
            interp.evaluate_child(r, "_STA", Vec::new(), host),
            Ok(Some(Value::Integer(s))) if s & 1 != 0
        );
        if !on && interp.evaluate_child(r, "_ON", Vec::new(), host).is_ok() {
            out.switched_on += 1;
        }
    }
    if interp.child(node, "_PS0").is_some() {
        out.ps0 = interp
            .evaluate_child(node, "_PS0", Vec::new(), host)
            .is_ok();
    }
    out
}

/// Takes `node` to D3: `_PS3`, then its `_PR0` power resources released,
/// each switched off (`_OFF`) when its last consumer lets it go (FreeBSD's
/// `acpi_pwr_switch_consumer` to D3, as `acpi_tz` turns coolers off).
pub fn to_d3(interp: &mut Interpreter, node: NodeId, host: &mut dyn Host) {
    if interp.child(node, "_PS3").is_some() {
        let _ = interp.evaluate_child(node, "_PS3", Vec::new(), host);
    }
    let resources = pr0(interp, node, host);
    for r in resources {
        let last = {
            let mut refs = REFS.lock();
            match refs.get_mut(&r) {
                Some(n) if *n > 0 => {
                    *n -= 1;
                    *n == 0
                }
                _ => false,
            }
        };
        if last {
            let _ = interp.evaluate_child(r, "_OFF", Vec::new(), host);
        }
    }
}

/// Consumers counted for power resource `r` (tests and diagnostics).
#[must_use]
pub fn consumers(r: NodeId) -> u32 {
    REFS.lock().get(&r).copied().unwrap_or(0)
}

/// Switches `resources` on in their order, or off backwards, whatever their
/// `_STA` says first: firmware may have left one half on (the Sky1's `GPUP`
/// reads on with its memory repair not run). Whether each then reads as asked.
pub(crate) fn switch(
    interp: &mut Interpreter,
    resources: &[NodeId],
    on: bool,
    host: &mut dyn Host,
) -> bool {
    let mut one = |r: NodeId| {
        let method = if on { "_ON" } else { "_OFF" };
        interp.evaluate_child(r, method, Vec::new(), host).is_ok()
            && matches!(
                interp.evaluate_child(r, "_STA", Vec::new(), host),
                Ok(Some(Value::Integer(s))) if (s & 1 != 0) == on
            )
    };
    if on {
        resources.iter().all(|&r| one(r))
    } else {
        // Every one is asked, though one before it did not go off.
        let mut all = true;
        for &r in resources.iter().rev() {
            all &= one(r);
        }
        all
    }
}

/// A device's `_PR0` as the one power domain, 0, of a provider.
struct Resources {
    svc: &'static crate::service::Service,
    list: Arc<Vec<NodeId>>,
}

impl PowerDomain for Resources {
    fn levels(&self, id: u32) -> Result<u32, ProviderError> {
        if id == 0 {
            Ok(2)
        } else {
            Err(ProviderError::NoSuchLine)
        }
    }

    fn set_level(&self, s: &Sleepable, id: u32, level: PerfLevel) -> Result<(), ProviderError> {
        if id != 0 {
            return Err(ProviderError::NoSuchLine);
        }
        let on = match level {
            PerfLevel::ON => true,
            PerfLevel::OFF => false,
            _ => return Err(ProviderError::OutOfRange),
        };
        let list = Arc::clone(&self.list);
        if self.svc.run(s, move |i, h| switch(i, &list, on, h)) {
            Ok(())
        } else {
            Err(ProviderError::Firmware(-1))
        }
    }
}

/// The power resources of the device being attached, for its driver to
/// publish ([`bus::StartCx::provide_power_domains`]). Nothing changes until a
/// consumer votes; its first vote for on runs `_ON`, whatever `_STA` says.
/// `None` if it is not a namespace device or has none.
pub fn resources(cx: &bus::AttachCx<'_>) -> Option<Arc<dyn PowerDomain>> {
    let path = aml::AmlPath::parse(cx.ident().acpi_path()?).ok()?;
    let svc = crate::service()?;
    let list = svc.run(cx.sleepable(), move |i, h| {
        i.lookup(&path).map(|n| pr0(i, n, h)).unwrap_or_default()
    });
    (!list.is_empty()).then(|| {
        Arc::new(Resources {
            svc,
            list: Arc::new(list),
        }) as Arc<dyn PowerDomain>
    })
}
