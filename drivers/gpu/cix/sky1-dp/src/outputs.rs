// SPDX-License-Identifier: BSD-2-Clause
//! Handing a transmitter's encoder and connector to the display card.
//!
//! The device graph orders the display processor after the transmitter it
//! names (the display driver waits for it by path); the objects pass
//! through here, by unit number, until the M-G aggregate node takes over
//! the job (docs/graphics/overview.md §7.2).

use alloc::sync::Arc;
use alloc::vec::Vec;

use drm::kms::{ConnectorHw, EncoderHw};
use sync::SpinLock;

/// What the card needs of an output.
#[derive(Clone)]
pub struct Output {
    pub encoder: Arc<dyn EncoderHw>,
    pub connector: Arc<dyn ConnectorHw>,
}

impl core::fmt::Debug for Output {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Output").finish_non_exhaustive()
    }
}

static OUTPUTS: SpinLock<Vec<(u32, Output)>> = SpinLock::new(Vec::new());

/// Transmitters whose link stays up when their driver goes.
static LIT: SpinLock<Vec<u32>> = SpinLock::new(Vec::new());

/// The card of transmitter `unit` is going and leaves the console on the screen: the link and
/// what drives it are not shut down.
pub fn leave_lit(unit: u32) {
    LIT.lock().push(unit);
}

/// Whether transmitter `unit` was to be left driving; asked once, by its driver stopping.
#[must_use]
pub fn take_lit(unit: u32) -> bool {
    let mut l = LIT.lock();
    let n = l.len();
    l.retain(|&u| u != unit);
    l.len() != n
}

/// What the display card runs when its transmitter sees a monitor come or go.
pub type Hotplug = Arc<dyn Fn() + Send + Sync>;

static LISTENERS: SpinLock<Vec<(u32, Hotplug)>> = SpinLock::new(Vec::new());

/// The display card of transmitter `unit` asks to be told of plugs and unplugs
/// (it sends the notification userland compositors wait for, which a
/// transmitter has no way to address: the card owns the node and connector).
pub fn on_hotplug(unit: u32, f: Hotplug) {
    let mut v = LISTENERS.lock();
    v.retain(|e| e.0 != unit);
    v.push((unit, f));
}

/// The card of transmitter `unit` is going: nothing is told any more.
pub fn off_hotplug(unit: u32) {
    LISTENERS.lock().retain(|e| e.0 != unit);
}

/// Tells the card of transmitter `unit` that a monitor came or went. Called
/// with none of the transmitter's locks held.
pub fn hotplug(unit: u32) {
    let f = LISTENERS
        .lock()
        .iter()
        .find(|e| e.0 == unit)
        .map(|e| e.1.clone());
    if let Some(f) = f {
        f();
    }
}

/// Publishes the output of transmitter `unit`.
pub fn publish(unit: u32, o: Output) {
    let _ = take_lit(unit);
    let mut v = OUTPUTS.lock();
    v.retain(|e| e.0 != unit);
    v.push((unit, o));
}

/// Withdraws it.
pub fn withdraw(unit: u32) {
    OUTPUTS.lock().retain(|e| e.0 != unit);
    LISTENERS.lock().retain(|e| e.0 != unit);
}

/// The output of transmitter `unit`, if its driver has published it.
#[must_use]
pub fn lookup(unit: u32) -> Option<Output> {
    OUTPUTS
        .lock()
        .iter()
        .find(|e| e.0 == unit)
        .map(|e| e.1.clone())
}
