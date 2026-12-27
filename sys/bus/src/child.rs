// SPDX-License-Identifier: BSD-2-Clause
//! What a bus does for one of its children when the device tree changes or
//! is asked to change it (docs/drivers/model.md §13.3).
//!
//! A bus records these on a node with [`crate::StartCx::set_child_ops`].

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
}
