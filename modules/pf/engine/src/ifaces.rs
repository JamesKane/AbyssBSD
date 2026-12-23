// SPDX-License-Identifier: BSD-2-Clause
//! What `pf` keeps of interfaces and interface groups, by name: so far
//! `set skip`'s flag. A name may be marked before there is an interface
//! of it.
//!
//! Behavior reference: sys/netpfil/pf/pf_if.c.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use net::Vnet;

/// `struct pfi_kif`.
pub(crate) const RECORD: usize = 216;
/// `IFNAMSIZ`.
pub(crate) const NAME: usize = 16;
/// `IFG_ALL`: the group every interface is in.
const ALL: &[u8] = b"all";

/// `PFI_IFLAG_SKIP`.
const SKIP: u32 = 0x100;

/// What is kept of one (`struct pfi_kkif`).
#[derive(Clone, Copy, Debug, Default)]
struct Kept {
    /// `PFI_IFLAG_*`.
    flags: u32,
    /// The time of day it was first asked about, or last cleared.
    since: u32,
}

#[derive(Debug, Default)]
pub(crate) struct Interfaces(BTreeMap<Vec<u8>, Kept>);

/// The name of an interface or a group.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Name(Vec<u8>);

/// An interface there is, with its groups.
#[derive(Clone, Debug)]
struct Named {
    name: Name,
    groups: Vec<Name>,
}

/// The interfaces there are.
#[derive(Debug)]
pub(crate) struct Names(Vec<Named>);

impl Names {
    pub(crate) fn of(vnet: &Vnet) -> Self {
        let mut all = Vec::new();
        vnet.each_interface(&mut |name, groups| {
            all.push(Named {
                name: Name(name.as_bytes().to_vec()),
                groups: groups.iter().map(|g| Name(g.as_bytes().to_vec())).collect(),
            });
        });
        Self(all)
    }
}

/// What a name stands for now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Is {
    Interface,
    Group,
}

/// The names there are: the interfaces' of `n` and their groups'.
fn present(n: &Names) -> BTreeMap<Vec<u8>, Is> {
    let mut names = BTreeMap::from([(ALL.to_vec(), Is::Group)]);
    for i in &n.0 {
        for g in &i.groups {
            names.insert(g.0.clone(), Is::Group);
        }
    }
    for i in &n.0 {
        names.insert(i.name.0.clone(), Is::Interface);
    }
    names
}

/// `pfi_skip_if`, the other way round: whether `filter` means `name`, being
/// empty, that name, or a group the interface is in.
fn means(n: &Names, filter: &[u8], name: &[u8]) -> bool {
    if filter.is_empty() || filter == name {
        return true;
    }
    // A group's name does not end in a digit.
    if filter.last().is_some_and(u8::is_ascii_digit) {
        return false;
    }
    n.0.iter()
        .find(|i| i.name.0 == name)
        .is_some_and(|i| filter == ALL || i.groups.iter().any(|g| g.0 == filter))
}

impl Interfaces {
    pub(crate) const fn new() -> Self {
        Self(BTreeMap::new())
    }

    /// Whether packets of `name` pass unseen.
    pub(crate) fn is_skipped(&self, name: &[u8]) -> bool {
        self.0.get(name).is_some_and(|k| k.flags & SKIP != 0)
    }

    /// Whether any's do.
    pub(crate) fn any_skipped(&self) -> bool {
        self.0.values().any(|k| k.flags & SKIP != 0)
    }

    /// `pfi_set_flags`.
    pub(crate) fn set(&mut self, n: &Names, filter: &[u8], flags: u32) {
        self.0.entry(filter.to_vec()).or_default().flags |= flags;
        for name in present(n).into_keys() {
            if means(n, filter, &name) {
                self.0.entry(name).or_default().flags |= flags;
            }
        }
    }

    /// `pfi_clear_flags`.
    pub(crate) fn clear(&mut self, n: &Names, filter: &[u8], flags: u32) {
        let present = present(n);
        self.0.retain(|name, k| {
            if means(n, filter, name) {
                k.flags &= !flags;
            }
            k.flags != 0 || present.contains_key(name)
        });
    }

    /// `pfi_get_ifaces`: the records of the first `room` that `filter`
    /// means, by name, and how many there are, or one more than `room`.
    pub(crate) fn list(
        &mut self,
        n: &Names,
        filter: &[u8],
        room: usize,
        now: u32,
    ) -> (Vec<[u8; RECORD]>, usize) {
        let present = present(n);
        for name in present.keys() {
            self.0.entry(name.clone()).or_default();
        }
        // One that is gone and marked with nothing is forgotten.
        self.0
            .retain(|name, k| k.flags != 0 || present.contains_key(name));
        let mut records = Vec::new();
        let mut found = 0;
        for (name, k) in &mut self.0 {
            if !means(n, filter, name) {
                continue;
            }
            found += 1;
            if found > room {
                break;
            }
            if k.since == 0 {
                k.since = now;
            }
            let mut b = [0; RECORD];
            let len = name.len().min(NAME - 1);
            b[..len].copy_from_slice(&name[..len]);
            b[168..172].copy_from_slice(&k.since.to_ne_bytes());
            b[172..176].copy_from_slice(&k.flags.to_ne_bytes());
            if present.get(name) == Some(&Is::Group) {
                // Where FreeBSD's structure has a pointer, any but null.
                b[184..192].copy_from_slice(&0xfeed_c0de_u64.to_ne_bytes());
            }
            records.push(b);
        }
        (records, found)
    }
}
