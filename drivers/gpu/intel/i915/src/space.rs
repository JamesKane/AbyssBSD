// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! A context's own address space (`gen8_ppgtt.c`): 48 bits, four levels of
//! tables of 512 entries. What nobody mapped leads to a page of zeroes that
//! cannot be written, so a stray read is harmless and a stray write is lost.

use alloc::collections::BTreeMap;

use crate::gtt::PAGE;

/// Entries in a table.
pub const ENTRIES: usize = 512;
/// The bytes of the whole space.
pub const END: u64 = 1 << 48;

const PRESENT: u64 = 1 << 0;
const WRITABLE: u64 = 1 << 1;
/// Not in the processor's cache, which the display does not look into.
const UNCACHED: u64 = 1 << 3 | 1 << 4;
const CACHED: u64 = 1 << 7;
/// Tables are cached with this field zero.
const TABLE: u64 = PRESENT | WRITABLE;

/// A page that holds a table.
pub trait Table {
    /// Its physical address.
    fn address(&self) -> u64;
    fn set(&self, n: usize, entry: u64);
}

/// How a page is mapped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Access {
    pub writable: bool,
    pub cached: bool,
}

/// No memory for a table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoTable;

const fn page(address: u64, access: Access) -> u64 {
    let caching = if access.cached { CACHED } else { UNCACHED };
    let writable = if access.writable { WRITABLE } else { 0 };
    address | PRESENT | writable | caching
}

/// What an entry that leads nowhere holds, by level: the lowest first. One set
/// serves every space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nowhere([u64; 4]);

impl Nowhere {
    /// Fills three tables so that they lead to `zeroes`, a page's address.
    pub fn new<T: Table>(zeroes: u64, tables: &[T; 3]) -> Self {
        let last = Access {
            writable: false,
            cached: true,
        };
        let mut out = [page(zeroes, last); 4];
        for (level, t) in tables.iter().enumerate() {
            fill(t, out[level]);
            out[level + 1] = t.address() | TABLE;
        }
        Self(out)
    }
}

fn fill(t: &impl Table, entry: u64) {
    (0..ENTRIES).for_each(|n| t.set(n, entry));
}

#[derive(Debug)]
struct Node<T> {
    table: T,
    below: BTreeMap<usize, Self>,
}

/// An address space, its tables in pages `T`.
#[derive(Debug)]
pub struct Space<T> {
    root: Node<T>,
    nowhere: Nowhere,
}

/// The entry for `address` in a table `level` above the lowest.
fn index(address: u64, level: usize) -> usize {
    ((address >> (12 + 9 * level)) & 0x1ff) as usize
}

impl<T: Table> Node<T> {
    /// A table `level` above the lowest that leads nowhere yet.
    fn new(
        level: usize,
        nowhere: &Nowhere,
        make: &mut impl FnMut() -> Option<T>,
    ) -> Result<Self, NoTable> {
        let table = make().ok_or(NoTable)?;
        fill(&table, nowhere.0[level]);
        Ok(Self {
            table,
            below: BTreeMap::new(),
        })
    }

    /// The lowest table for `address`, made if it is not there.
    fn lowest(
        &mut self,
        address: u64,
        nowhere: &Nowhere,
        make: &mut impl FnMut() -> Option<T>,
    ) -> Result<&Self, NoTable> {
        let mut node = self;
        for level in (1..4).rev() {
            let n = index(address, level);
            if !node.below.contains_key(&n) {
                let new = Self::new(level - 1, nowhere, make)?;
                node.table.set(n, new.table.address() | TABLE);
                node.below.insert(n, new);
            }
            node = node.below.get_mut(&n).ok_or(NoTable)?;
        }
        Ok(node)
    }

    fn find(&self, address: u64) -> Option<&Self> {
        (1..4)
            .rev()
            .try_fold(self, |node, level| node.below.get(&index(address, level)))
    }
}

impl<T: Table> Space<T> {
    /// An empty one; `make` gives a page for a table.
    ///
    /// # Errors
    ///
    /// [`NoTable`].
    pub fn new(nowhere: Nowhere, mut make: impl FnMut() -> Option<T>) -> Result<Self, NoTable> {
        Ok(Self {
            root: Node::new(3, &nowhere, &mut make)?,
            nowhere,
        })
    }

    /// The physical address of the uppermost table.
    pub fn root(&self) -> u64 {
        self.root.table.address()
    }

    /// Maps `pages`, physical addresses, from `address` on. The caller has
    /// seen that they end below [`END`].
    ///
    /// # Errors
    ///
    /// [`NoTable`]; none of them is mapped then.
    pub fn map(
        &mut self,
        address: u64,
        pages: &[u64],
        access: Access,
        mut make: impl FnMut() -> Option<T>,
    ) -> Result<(), NoTable> {
        let mut at = address;
        let mut left = pages;
        while !left.is_empty() {
            let first = index(at, 0);
            let (now, rest) = left.split_at(left.len().min(ENTRIES - first));
            match self.root.lowest(at, &self.nowhere, &mut make) {
                Ok(node) => {
                    for (n, pa) in (first..).zip(now) {
                        node.table.set(n, page(*pa, access));
                    }
                }
                Err(e) => {
                    self.unmap(address, (at - address) / PAGE);
                    return Err(e);
                }
            }
            at += now.len() as u64 * PAGE;
            left = rest;
        }
        Ok(())
    }

    /// Has `pages` pages from `address` on lead nowhere. Its tables stay for
    /// what comes next.
    pub fn unmap(&mut self, address: u64, pages: u64) {
        let end = address + pages * PAGE;
        let mut at = address;
        while at < end {
            let stop = end.min((at | (ENTRIES as u64 * PAGE - 1)) + 1);
            if let Some(node) = self.root.find(at) {
                let first = index(at, 0);
                let count = ((stop - at) / PAGE) as usize;
                for n in first..first + count {
                    node.table.set(n, self.nowhere.0[0]);
                }
            }
            at = stop;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::rc::Rc;
    use alloc::vec::Vec;
    use core::cell::RefCell;

    #[derive(Clone, Default)]
    struct Memory(Rc<RefCell<Vec<[u64; ENTRIES]>>>);

    #[derive(Debug)]
    struct Page(usize, Rc<RefCell<Vec<[u64; ENTRIES]>>>);

    impl Table for Page {
        fn address(&self) -> u64 {
            (self.0 as u64 + 1) * PAGE
        }
        fn set(&self, n: usize, entry: u64) {
            self.1.borrow_mut()[self.0][n] = entry;
        }
    }

    impl Memory {
        fn page(&self) -> Page {
            let mut m = self.0.borrow_mut();
            m.push([0; ENTRIES]);
            Page(m.len() - 1, Rc::clone(&self.0))
        }

        /// As the hardware walks: the last entry.
        fn walk(&self, root: u64, address: u64) -> u64 {
            let mut entry = root;
            for level in (0..4).rev() {
                let table = (entry & 0xffff_f000) / PAGE - 1;
                entry = self.0.borrow()[usize::try_from(table).unwrap()][index(address, level)];
                assert!(entry & PRESENT != 0);
            }
            entry
        }
    }

    const ZEROES: u64 = 0x7777_7000;
    const DATA: Access = Access {
        writable: true,
        cached: true,
    };

    #[test]
    fn maps_and_unmaps() {
        let m = Memory::default();
        let nowhere = Nowhere::new(ZEROES, &[m.page(), m.page(), m.page()]);
        let mut s = Space::new(nowhere, || Some(m.page())).unwrap();
        let nothing = ZEROES | PRESENT | CACHED;
        assert_eq!(m.walk(s.root(), 0), nothing);
        // Across two tables, at the far end of a high range.
        let at = 0x7f12_3fff_e000;
        let pages: Vec<u64> = (0..5).map(|n| 0x1_0000_0000 + n * 0x3000).collect();
        s.map(at, &pages, DATA, || Some(m.page())).unwrap();
        for (n, pa) in (0..).zip(&pages) {
            assert_eq!(m.walk(s.root(), at + n * PAGE), pa | 0x83);
        }
        assert_eq!(m.walk(s.root(), at - PAGE), nothing);
        assert_eq!(m.walk(s.root(), at + 5 * PAGE), nothing);
        s.unmap(at + PAGE, 3);
        assert_eq!(m.walk(s.root(), at), pages[0] | 0x83);
        assert_eq!(m.walk(s.root(), at + PAGE), nothing);
        assert_eq!(m.walk(s.root(), at + 3 * PAGE), nothing);
        assert_eq!(m.walk(s.root(), at + 4 * PAGE), pages[4] | 0x83);
        // Where there never was a table.
        s.unmap(0, 100_000);
        let display = Access {
            writable: false,
            cached: false,
        };
        s.map(0, &[0x5000], display, || Some(m.page())).unwrap();
        assert_eq!(m.walk(s.root(), 0), 0x5019);
    }

    #[test]
    fn all_or_nothing() {
        let m = Memory::default();
        let nowhere = Nowhere::new(ZEROES, &[m.page(), m.page(), m.page()]);
        let mut s = Space::new(nowhere, || Some(m.page())).unwrap();
        // Enough for the first table of two.
        let mut left = 3;
        let make = || {
            left -= 1;
            (left >= 0).then(|| m.page())
        };
        let at = 511 * PAGE;
        assert_eq!(s.map(at, &[0x1000, 0x2000], DATA, make), Err(NoTable));
        assert_eq!(m.walk(s.root(), at), ZEROES | PRESENT | CACHED);
    }
}
