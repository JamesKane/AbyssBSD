// SPDX-License-Identifier: BSD-2-Clause
//! Whether a device has stopped (docs/drivers/model.md §8.4).
//!
//! Memory a device was given may be used again only once the device cannot
//! reach it, and a driver's having asked it to stop is not that. The bus a
//! device is on can usually make sure: a PCI function that may not master
//! the bus cannot write, whatever state its driver left it in. A bus records
//! such a hook on a node with
//! [`crate::StartCx::set_quiesce_hook`]; the framework runs it after the
//! driver's `stop`, and after an attach that failed, for a device whose
//! driver had a DMA tag.

/// The device may still read and write memory: why that is thought.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StillRunning(pub &'static str);

/// A bus's way to stop a device's DMA.
///
/// Trusted: memory the device was given is used again on the strength of an
/// `Ok`. The trait is not `unsafe` because the buses that implement it are
/// crates that forbid unsafe code; docs/dev/unsafe-review.md lists them.
pub trait Quiesce: Send + Sync {
    /// Stops the device's reads and writes of memory for good (until a
    /// driver attaches again), and confirms it. Called with the driver
    /// stopped, or never attached.
    ///
    /// # Errors
    ///
    /// The device did not confirm it.
    fn quiesce(&self) -> Result<(), StillRunning>;
}
