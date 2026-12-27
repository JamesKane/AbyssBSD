// SPDX-License-Identifier: BSD-2-Clause
//! A slot at work: the `mmc` bus of the card in it, added when the card
//! arrives and deleted when it leaves (`sdhci_card_task`), and its sysctls.

use abi::sysctl::ctlflag;
use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::sync::{Arc, Weak};
use core::sync::atomic::{AtomicBool, AtomicI32, Ordering};

use bus::{DetachReason, DeviceId};
use mmc::Host;
use sched::{Sleepable, Thread};
use sync::SpinLock;
use sysctl::{Number, Value};

use crate::reg::Regs;
use crate::slot::Slot;

/// How long a card must be in before it is used (`SDHCI_INSERT_DELAY_TICKS`).
const INSERT_MS: u64 = 500;
/// How long a card must be away that no interrupt said had left.
const REMOVE_MS: u64 = 100;
/// Between two looks at a slot that does not interrupt
/// (`SDHCI_CARD_PRESENT_TICKS`).
pub const POLL_NS: u64 = 200_000_000;
/// As good as for ever, between two looks at one that does.
pub const IDLE_NS: u64 = 3600 * 1_000_000_000;

/// The slot and its thread.
pub struct Watched<R> {
    pub slot: Arc<Slot<R>>,
    child: Arc<SpinLock<Option<DeviceId>>>,
    stop: Arc<AtomicBool>,
    thread: SpinLock<Option<Arc<Thread>>>,
}

impl<R> core::fmt::Debug for Watched<R> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Watched")
            .field("slot", &self.slot)
            .finish_non_exhaustive()
    }
}

/// What the thread should do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Nothing,
    /// A card is in: use it if it still is in a while.
    Settle(u64),
    /// The card has gone: no doubt about it.
    Remove,
    /// It seems to have: look again in a while.
    Doubt(u64),
}

/// `sdhci_card_task`'s decision.
pub(crate) fn step(used: bool, here: bool, gone: bool) -> Step {
    match (used, here, gone) {
        (true, _, true) => Step::Remove,
        (true, false, false) => Step::Doubt(REMOVE_MS),
        (false, true, _) => Step::Settle(INSERT_MS),
        _ => Step::Nothing,
    }
}

impl<R: Regs + 'static> Watched<R> {
    /// `slot`, not yet watched.
    pub fn new(slot: Slot<R>) -> Self {
        Self {
            slot: Arc::new(slot),
            child: Arc::new(SpinLock::new(None)),
            stop: Arc::new(AtomicBool::new(false)),
            thread: SpinLock::new(None),
        }
    }

    /// Adds the bus of a card that is in, and watches the slot of `node`,
    /// looking every `period` nanoseconds at least (`sdhci_start_slot`).
    pub fn start(
        &self,
        s: &Sleepable,
        node: DeviceId,
        name: &str,
        period: u64,
    ) -> Result<(), bus::AttachError> {
        self.slot.take_change();
        if self.slot.present(s) {
            add(&self.slot, &self.child, s, node);
        }
        if self.slot.is_fixed() {
            return Ok(());
        }
        let (slot, child, stop) = (
            Arc::clone(&self.slot),
            Arc::clone(&self.child),
            Arc::clone(&self.stop),
        );
        let t = sched::Builder::new(name)
            .priority(sched::Priority::KERNEL)
            .spawn(move |s| watch(&slot, &child, &stop, s, node, period))
            .map_err(|_| bus::AttachError::NoMemory)?;
        *self.thread.lock() = Some(t);
        Ok(())
    }

    /// Stops watching, takes the bus away, and turns the slot off
    /// (`sdhci_cleanup_slot`). Whether the controller confirmed it.
    pub fn stop(&self, s: &Sleepable) -> bool {
        self.stop.store(true, Ordering::Release);
        self.slot.wake();
        // Each taken in its own statement: no spinlock held meanwhile.
        let thread = self.thread.lock().take();
        if let Some(t) = thread {
            t.join(s);
        }
        let child = self.child.lock().take();
        if let Some(c) = child {
            // Detached already, with the controller's other children,
            // unless the thread has added it since.
            bus::manager().delete_child(c, DetachReason::Parent, s);
        }
        self.slot.shut_down(s)
    }
}

fn add<R: Regs + 'static>(
    slot: &Arc<Slot<R>>,
    child: &SpinLock<Option<DeviceId>>,
    s: &Sleepable,
    node: DeviceId,
) {
    slot.arrived();
    let c = mmc::add_bus(s, node, Arc::clone(slot) as Arc<dyn Host>);
    *child.lock() = Some(c);
}

fn watch<R: Regs + 'static>(
    slot: &Arc<Slot<R>>,
    child: &SpinLock<Option<DeviceId>>,
    stop: &AtomicBool,
    s: &Sleepable,
    node: DeviceId,
    period: u64,
) {
    loop {
        slot.wait_change(s, stop, period);
        if stop.load(Ordering::Acquire) {
            return;
        }
        slot.take_change();
        let used = *child.lock();
        match step(used.is_some(), slot.present(s), slot.is_gone()) {
            Step::Nothing => {}
            Step::Settle(ms) => {
                slot.sleep_ms(s, ms);
                // One that left meanwhile left word.
                if !stop.load(Ordering::Acquire) && slot.present(s) {
                    add(slot, child, s, node);
                }
            }
            Step::Doubt(ms) => {
                slot.sleep_ms(s, ms);
                if !slot.present(s) {
                    // Comes back here to remove it.
                    slot.changed(Some(false));
                }
            }
            Step::Remove => {
                let c = child.lock().take();
                if let Some(c) = c {
                    bus::manager().delete_child(c, DetachReason::Gone, s);
                }
                // Another may be in already.
                slot.changed(None);
            }
        }
    }
}

/// What one of a slot's debugging nodes reads.
type Dump<R> = fn(&Slot<R>) -> String;

/// The device's `timeout`, and each slot's nodes.
pub fn sysctls<R: Regs + 'static>(
    s: &Sleepable,
    class: &str,
    unit: u32,
    timeout: &Arc<AtomicI32>,
    slots: &[Watched<R>],
) {
    bus::manager().sysctl(s, &mut |t| {
        let Some(dev) = bus::device_node(t, class, unit) else {
            return;
        };
        let (r, w) = (Arc::clone(timeout), Arc::clone(timeout));
        let _ = t.add_writable(
            dev,
            Number::Auto,
            "timeout",
            "Maximum timeout for SDHCI transfers (in secs)",
            ctlflag::MPSAFE,
            // Relaxed: a setting, read by the next request.
            Value::Int(Box::new(move || r.load(Ordering::Relaxed))),
            sysctl::int_writer(move |v| {
                w.store(v, Ordering::Relaxed);
                Ok(())
            }),
        );
        for (i, slot) in slots.iter().enumerate() {
            let Ok(node) = t.add_node(dev, Number::Auto, &format!("slot{i}"), "slot specific node")
            else {
                continue;
            };
            let quirks = slot.slot.quirks();
            let _ = t.add_value(
                node,
                Number::Auto,
                "quirks",
                "Slot quirks",
                Value::Uint(Box::new(move || quirks)),
            );
            let Ok(debug) = t.add_node(node, Number::Auto, "debug", "Debugging node") else {
                continue;
            };
            let dumps: [(_, _, Dump<R>); 2] = [
                ("dumpregs", "Dump SDHCI registers", Slot::registers),
                ("dumpcaps", "Dump SDHCI capabilites", Slot::capabilities),
            ];
            for (name, descr, text) in dumps {
                // The nodes may outlive the slot by a moment.
                let slot = Arc::downgrade(&slot.slot);
                let _ = t.add_value(
                    debug,
                    Number::Auto,
                    name,
                    descr,
                    Value::Str(Box::new(move |out| {
                        if let Some(slot) = Weak::upgrade(&slot) {
                            out.push('\n');
                            out.push_str(&text(&slot));
                        }
                    })),
                );
            }
        }
    });
}
