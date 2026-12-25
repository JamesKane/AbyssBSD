// SPDX-License-Identifier: BSD-2-Clause
//! The names of a mount and what each leads to, for as long as the daemon said
//! (`cache_enter_time` and `cache_purge` as fuse_vnops.c uses them, release/15.2.0).

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;

/// The most names kept; past it all are let go, and asked for again. The daemon decides how
/// many there are.
const MOST: usize = 1 << 16;

/// A directory's node and a name in it.
type Key = (u64, Box<[u8]>);

/// What a name is known to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Named {
    Node(u64),
    /// Known not to be there.
    Absent,
}

#[derive(Debug, Default)]
pub struct Names {
    names: BTreeMap<Key, (Named, u64)>,
    /// The names of each node, to let go with it.
    of: BTreeSet<(u64, Key)>,
}

impl Names {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            names: BTreeMap::new(),
            of: BTreeSet::new(),
        }
    }

    /// What `name` in directory `dir` is, if that holds at `now`.
    pub fn get(&mut self, dir: u64, name: &[u8], now: u64) -> Option<Named> {
        let key = (dir, name.into());
        let &(what, until) = self.names.get(&key)?;
        if until > now {
            return Some(what);
        }
        // A node's names all go once one ran out (`cache_purge` of the vnode).
        match what {
            Named::Node(n) => self.forget(n),
            Named::Absent => self.remove(&key),
        }
        None
    }

    pub fn put(&mut self, dir: u64, name: &[u8], what: Named, until: u64) {
        let key: Key = (dir, name.into());
        self.remove(&key);
        if self.names.len() >= MOST {
            self.names.clear();
            self.of.clear();
        }
        if let Named::Node(n) = what {
            self.of.insert((n, key.clone()));
        }
        self.names.insert(key, (what, until));
    }

    fn remove(&mut self, key: &Key) {
        if let Some((Named::Node(n), _)) = self.names.remove(key) {
            self.of.remove(&(n, key.clone()));
        }
    }

    /// Lets go of one name.
    pub fn remove_name(&mut self, dir: u64, name: &[u8]) {
        self.remove(&(dir, name.into()));
    }

    /// Lets go of the names of `node`, and of those in it (`cache_purge`).
    pub fn forget(&mut self, node: u64) {
        let first = |n: u64| (n, (0, Box::from(&[][..])));
        let end = node.checked_add(1);
        let of: Vec<Key> = match end {
            Some(e) => self.of.range(first(node)..first(e)),
            None => self.of.range(first(node)..),
        }
        .map(|(_, k)| k.clone())
        .collect();
        let start: Key = (node, Box::from(&[][..]));
        let within: Vec<Key> = match end {
            Some(e) => self.names.range(start..(e, Box::from(&[][..]))),
            None => self.names.range(start..),
        }
        .map(|(k, _)| k.clone())
        .collect();
        for k in of.iter().chain(&within) {
            self.remove(k);
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.names.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }
}
