// SPDX-License-Identifier: BSD-2-Clause
//! What a bus does for one of its children when the device tree changes or
//! is asked to change it (docs/drivers/model.md §13.3).
//!
//! A bus records these on a node with [`crate::StartCx::set_child_ops`].

use abi::errno::Errno;
use sched::Sleepable;

/// A bus's operations on one child.
pub trait ChildOps: Send + Sync {
    /// Whether the device is still there (`BUS_CHILD_PRESENT`). A device
    /// that only fails to answer is.
    fn present(&self) -> bool {
        true
    }

    /// The child's node has left the tree (`BUS_CHILD_DELETED`). Its driver
    /// had stopped.
    fn deleted(&self) {}

    /// The device's driver is about to suspend: what the bus must have to put
    /// back later is as it is now.
    fn suspending(&self) {}

    /// The device's driver has suspended: its power may go.
    fn power_off(&self, s: &Sleepable) {
        let _ = s;
    }

    /// Undoes [`Self::power_off`], and has the device's registers as at
    /// [`Self::suspending`], but for its driver's. Also before a driver
    /// attaches, when there is usually nothing to undo.
    ///
    /// # Errors
    ///
    /// The device does not answer.
    fn power_on(&self, s: &Sleepable) -> Result<(), Errno> {
        let _ = s;
        Ok(())
    }

    /// Resets the device and all below it (`BUS_RESET_CHILD`), and has it as
    /// before but for what its driver set. `quiet` detaches or suspends the
    /// drivers of the device and of all below it; an implementation calls it once it knows
    /// that it can reset the device, and touches the device only if it
    /// succeeds. Nothing below the device is attached or resumed before this
    /// returns, with an error or not.
    ///
    /// # Errors
    ///
    /// `ENXIO` if the bus does not reset its children, `EOPNOTSUPP` if this
    /// one cannot be, `quiet`'s error, `ETIMEDOUT` if the device did not come
    /// back.
    fn reset(
        &self,
        s: &Sleepable,
        quiet: &mut dyn FnMut() -> Result<(), Errno>,
    ) -> Result<(), Errno> {
        let _ = (s, quiet);
        Err(Errno::ENXIO)
    }
}
