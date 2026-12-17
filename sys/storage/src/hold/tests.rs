// SPDX-License-Identifier: BSD-2-Clause
use alloc::vec;
use alloc::vec::Vec;

use geom::Access;

use super::{Provider, Who, refuses};

/// Disk `"d"`, its partitions `"d1"` and `"d2"`, and `"d1a"` in a table nested in `"d1"`;
/// `"d1:x"` and `"d1:y"` are labels of `"d1"`.
#[derive(Clone, Debug)]
struct Node(&'static str);

impl Provider for Node {
    fn parent(&self) -> Option<(Self, Who)> {
        if let Some((on, label)) = self.0.split_once(':') {
            return Some((Node(on), Who::Label(label.into())));
        }
        (self.0.len() > 1).then(|| (Node(&self.0[..self.0.len() - 1]), Who::Table))
    }

    fn same(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

type Held = (Node, Who, Access);

const fn a(r: u32, w: u32, e: u32) -> Access {
    Access::new(r, w, e)
}

fn refused(holds: &[Held], on: &'static str, who: Who, mode: Access, anyway: bool) -> bool {
    let holds = holds.iter().map(|(n, w, m)| (n, w, *m));
    refuses(holds, &Node(on), &who, mode, anyway)
}

fn held(on: &'static str, who: Who, mode: Access) -> Vec<Held> {
    vec![(Node(on), who, mode)]
}

const ZFS: Who = Who::Claim("zfs");
const OTHER: Who = Who::Claim("other");
const READ: Access = a(1, 0, 0);
const WRITE: Access = a(1, 1, 0);
const MOUNT_RO: Access = a(1, 0, 0);
const MOUNT_RW: Access = a(1, 1, 1);
const POOL_RO: Access = a(1, 0, 1);
const POOL_RW: Access = a(1, 1, 1);

#[test]
fn a_reader_is_never_refused() {
    for holder in [WRITE, MOUNT_RW, POOL_RW] {
        assert!(!refused(
            &held("d", ZFS, holder),
            "d",
            Who::Node,
            READ,
            false
        ));
        assert!(!refused(
            &held("d1", ZFS, holder),
            "d",
            Who::Node,
            READ,
            false
        ));
        assert!(!refused(
            &held("d", ZFS, holder),
            "d1",
            Who::Node,
            READ,
            false
        ));
    }
}

#[test]
fn a_writer_and_an_exclusive_holder_refuse_each_other() {
    let pool = held("d", ZFS, POOL_RW);
    assert!(refused(&pool, "d", Who::Node, WRITE, false));
    assert!(refused(&pool, "d", Who::Mount, MOUNT_RW, false));
    assert!(!refused(&pool, "d", Who::Mount, MOUNT_RO, false));
    assert!(refused(&pool, "d", OTHER, POOL_RO, false));
    let writer = held("d", Who::Node, WRITE);
    assert!(refused(&writer, "d", ZFS, POOL_RO, false));
    assert!(!refused(&writer, "d", Who::Node, WRITE, false));
    assert!(!refused(&writer, "d", Who::Swap, WRITE, false));
}

#[test]
fn readers_and_read_only_holders_share() {
    let pool = held("d", ZFS, POOL_RO);
    assert!(!refused(&pool, "d", Who::Mount, MOUNT_RO, false));
    assert!(!refused(&pool, "d", OTHER, POOL_RO, false));
    assert!(refused(&pool, "d", Who::Node, WRITE, false));
    // A disk's and its partition's, too.
    assert!(!refused(&pool, "d1", OTHER, POOL_RO, false));
    assert!(!refused(
        &held("d1", ZFS, POOL_RO),
        "d",
        ZFS,
        POOL_RO,
        false
    ));
    // A read-only mount lets a pool be made on its disk.
    assert!(!refused(
        &held("d1", Who::Mount, MOUNT_RO),
        "d1",
        ZFS,
        POOL_RW,
        false
    ));
}

#[test]
fn a_disk_and_its_partitions_hold_each_other_off() {
    let part = held("d1", ZFS, POOL_RW);
    assert!(refused(&part, "d", OTHER, POOL_RW, false));
    assert!(refused(&part, "d", ZFS, POOL_RW, false), "one owner's too");
    assert!(refused(&part, "d", Who::Node, WRITE, false));
    let disk = held("d", ZFS, POOL_RW);
    assert!(refused(&disk, "d1", ZFS, POOL_RW, false));
    assert!(refused(&disk, "d1", Who::Node, WRITE, false));
    // Two partitions of a disk do not.
    assert!(!refused(&part, "d2", OTHER, POOL_RW, false));
    assert!(!refused(&part, "d2", Who::Node, WRITE, false));
}

#[test]
fn a_nested_table_is_written_through_every_level() {
    // Under a read-only claim of the whole disk, or of the partition holding the table.
    assert!(refused(
        &held("d", ZFS, POOL_RO),
        "d1a",
        Who::Node,
        WRITE,
        false
    ));
    assert!(refused(
        &held("d1", ZFS, POOL_RO),
        "d1a",
        Who::Node,
        WRITE,
        false
    ));
    assert!(refused(
        &held("d", ZFS, POOL_RO),
        "d1",
        Who::Table,
        MOUNT_RW,
        false
    ));
    assert!(!refused(
        &held("d2", ZFS, POOL_RO),
        "d1a",
        Who::Node,
        WRITE,
        false
    ));
}

#[test]
fn one_consumer_does_not_hold_itself_off() {
    let pool = held("d", ZFS, POOL_RW);
    assert!(!refused(&pool, "d", ZFS, POOL_RW, false));
    // Each mount is a consumer of its own.
    let mount = held("d", Who::Mount, MOUNT_RW);
    assert!(refused(&mount, "d", Who::Mount, MOUNT_RW, false));
    // A table is its disk's one consumer: its edit is not refused for its own partitions.
    assert!(refused(
        &held("d1", Who::Mount, MOUNT_RW),
        "d",
        Who::Node,
        WRITE,
        false
    ));
    assert!(!refused(
        &held("d1", Who::Mount, MOUNT_RW),
        "d",
        Who::Table,
        MOUNT_RW,
        false
    ));
}

#[test]
fn foot_shooting_lets_only_a_whole_disk_be_written() {
    let mount = held("d1", Who::Mount, MOUNT_RW);
    assert!(!refused(&mount, "d", Who::Node, WRITE, true));
    assert!(refused(&mount, "d1", Who::Node, WRITE, true));
    assert!(refused(
        &held("d", ZFS, POOL_RW),
        "d1",
        Who::Node,
        WRITE,
        false
    ));
    // Refused at the partition's own level only.
    assert!(!refused(
        &held("d", ZFS, POOL_RW),
        "d1",
        Who::Node,
        WRITE,
        true
    ));
}

#[test]
fn what_is_mounted_by_a_label_is_read_through_it() {
    let mount = held("d1:x", Who::Mount, MOUNT_RW);
    for name in ["d1:x", "d1", "d"] {
        assert!(!refused(&mount, name, Who::Node, READ, false), "{name}");
        assert!(refused(&mount, name, Who::Node, WRITE, false), "{name}");
    }
    // Another mount is another consumer of the label.
    assert!(refused(&mount, "d1:x", Who::Mount, MOUNT_RW, false));
    // As a pool and a swap device on a label.
    for (who, mode) in [(ZFS, POOL_RW), (Who::Swap, WRITE)] {
        let held = held("d1:x", who, mode);
        assert!(!refused(&held, "d1:x", Who::Node, READ, false));
        assert!(refused(&held, "d1", Who::Node, WRITE, false));
    }
    // Other partitions are as free as ever.
    assert!(!refused(&mount, "d2", Who::Mount, MOUNT_RW, false));
}

#[test]
fn a_held_label_is_an_exclusive_consumer_of_its_partition() {
    // To read, too: a writer of the partition and the label hold each other off.
    let read = held("d1:x", Who::Node, READ);
    assert!(refused(&read, "d1", Who::Node, WRITE, false));
    assert!(refused(&read, "d1", Who::Mount, MOUNT_RW, false));
    assert!(refused(&read, "d1:y", Who::Node, WRITE, false));
    assert!(refused(&read, "d", Who::Node, WRITE, false));
    assert!(!refused(&read, "d1:y", Who::Node, READ, false));
    assert!(!refused(&read, "d1", Who::Node, READ, false));
    // But not a writer of the same label.
    assert!(!refused(&read, "d1:x", Who::Node, WRITE, false));
    assert!(!refused(&read, "d1:x", Who::Mount, MOUNT_RW, false));
    let mount = held("d1", Who::Mount, MOUNT_RW);
    assert!(refused(&mount, "d1:x", Who::Node, READ, false));
    let mount = held("d1:y", Who::Mount, MOUNT_RW);
    assert!(refused(&mount, "d1:x", Who::Node, READ, false));
}
