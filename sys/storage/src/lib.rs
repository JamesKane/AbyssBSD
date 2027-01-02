// SPDX-License-Identifier: BSD-2-Clause
//! The storage class (docs/drivers/model.md §9.1): block requests, the
//! queue-shaped trait disk drivers implement, and the disks they publish.
//!
//! - [`Bio`]: an owned request, completed exactly once. Completing
//!   consumes it; one dropped uncompleted is completed with an error and
//!   counted, so a driver bug cannot strand a waiter.
//! - [`DiskQueues`]: what a driver implements: start a batch of requests
//!   on one hardware queue, keeping what does not fit.
//! - [`Disk`]: a published disk or partition (GEOM-lite), with FreeBSD's
//!   names (`vtbd0`, `nda0`, `ada0`, and `p1`… for GPT partitions). Calls
//!   into the driver go through the disk's [`bus::Gate`]; requests that
//!   do not fit wait on a per-queue list until the driver reports room,
//!   or, where memory was short, until a thread here tries them again.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod bio;
pub mod bioq;
pub mod devstat;
pub mod disk;
pub mod dump;
pub mod fault;
pub mod hold;

pub use bio::{Bio, BioError, BioOp, Completion};
pub use bioq::Bioq;
pub use disk::{
    CHECK_INTEGRITY, Description, Disk, DiskInfo, DiskQueues, PartitionEntry, Rest, Rotation,
    Table, Use, alloc_bus, alloc_unit, bio_errno, disks, find, find_named, free_bus, partitions,
    publish, publish_announced, relabel, reserve_unit, resize, retaste, set_table, withdraw,
};
pub use hold::{Hold, Named, Watcher, Who, set_foot_shooting};

/// What modules import from this crate (docs/drivers/modules.md §5.3): the disk vdev of zfs.ko.
pub fn exports() {
    export::keep!(
        Bio::shared,
        Bio::complete,
        Bioq::pop_front,
        disk::publish_provider,
        disk::withdraw,
        disk::resize,
        Disk::in_use,
        Disk::sectors,
        Disk::describe,
        BioError::errno,
        Named::claim,
        Disk::delete_max,
        Disk::reserve_room,
        Disk::unreserve_room,
        Disk::read,
        Disk::strategy,
        Disk::is_gone,
        Disk::is_read_only,
        Disk::table,
        Disk::partition_index,
        disk::retaste,
        disk::relabel,
        Disk::description,
        Disk::partition,
        Disk::bytes,
        Hold::release,
        Hold::leave,
        disk::all,
        disk::find_named,
    );
}
