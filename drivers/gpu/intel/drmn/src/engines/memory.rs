// SPDX-License-Identifier: BSD-2-Clause
//! Memory the engines share with the driver: in the processor's cache, which
//! they look into.

use alloc::sync::Arc;
use alloc::vec::Vec;

use abi::errno::Errno;
use i915::context::Words;
use i915::space::{Access, Nowhere, Space, Table};
use sched::Sleepable;
use sched::lock::{LockClass, Mutex};
use vm::dma::{DmaCoherent, DmaTag};

use crate::global::{Global, Place};

/// A page in 32-bit words.
pub(crate) const PAGE_WORDS: usize = 1024;

fn page(tag: &DmaTag) -> Result<DmaCoherent<u32>, Errno> {
    tag.coherent(PAGE_WORDS).map_err(|_| Errno::ENOMEM)
}

/// Single pages, zero at first.
#[derive(Debug)]
pub(crate) struct Pages(Vec<DmaCoherent<u32>>);

impl Pages {
    pub(crate) fn new(tag: &DmaTag, count: usize) -> Result<Self, Errno> {
        (0..count)
            .map(|_| page(tag))
            .collect::<Result<_, _>>()
            .map(Self)
    }

    pub(crate) fn addresses(&self) -> Vec<u64> {
        self.0.iter().map(DmaCoherent::bus_addr).collect()
    }

    pub(crate) fn words(&self) -> usize {
        self.0.len() * PAGE_WORDS
    }
}

impl Words for Pages {
    fn get(&self, n: usize) -> u32 {
        self.0[n / PAGE_WORDS].read(n % PAGE_WORDS)
    }

    fn put(&self, n: usize, value: u32) {
        self.0[n / PAGE_WORDS].write(n % PAGE_WORDS, value);
    }
}

/// Pages in the global address space.
#[derive(Debug)]
pub(crate) struct Shared {
    place: Place,
    pages: Pages,
}

impl Shared {
    pub(crate) fn new(tag: &DmaTag, global: &Arc<Global>, count: usize) -> Result<Self, Errno> {
        let pages = Pages::new(tag, count)?;
        let place = global.place(&pages.addresses(), 1)?;
        Ok(Self { place, pages })
    }

    /// Of its first byte, for the engines.
    pub(crate) fn address(&self) -> u32 {
        self.place.address
    }

    pub(crate) fn words(&self) -> usize {
        self.pages.words()
    }

    pub(crate) fn put_all(&self, at: usize, words: &[u32]) {
        for (n, w) in (at..).zip(words) {
            self.pages.put(n, *w);
        }
    }
}

impl Words for Shared {
    fn get(&self, n: usize) -> u32 {
        self.pages.get(n)
    }

    fn put(&self, n: usize, value: u32) {
        self.pages.put(n, value);
    }
}

/// A page that holds a page table.
#[derive(Debug)]
pub(crate) struct TablePage(DmaCoherent<u64>);

impl TablePage {
    fn new(tag: &DmaTag) -> Option<Self> {
        tag.coherent(i915::space::ENTRIES).ok().map(Self)
    }
}

impl Table for TablePage {
    fn address(&self) -> u64 {
        self.0.bus_addr()
    }

    fn set(&self, n: usize, entry: u64) {
        self.0.write(n, entry);
    }
}

/// What every address that nobody mapped leads to.
#[derive(Debug)]
pub(crate) struct Void {
    nowhere: Nowhere,
    zeroes: Pages,
    #[allow(dead_code, reason = "held for the hardware")]
    tables: [TablePage; 3],
}

impl Void {
    pub(crate) fn new(tag: &DmaTag) -> Option<Self> {
        let zeroes = Pages::new(tag, 1).ok()?;
        let tables = [
            TablePage::new(tag)?,
            TablePage::new(tag)?,
            TablePage::new(tag)?,
        ];
        Some(Self {
            nowhere: Nowhere::new(*zeroes.addresses().first()?, &tables),
            zeroes,
            tables,
        })
    }

    /// Whether nothing was ever written there.
    pub(crate) fn is_clean(&self) -> bool {
        (0..self.zeroes.words()).all(|n| self.zeroes.get(n) == 0)
    }
}

/// Taken by itself, or before a ring's lock.
static SPACE_LOCK: LockClass = LockClass::new("i915 address space", 411);

static KEPT_LOCK: LockClass = LockClass::new("i915 mapped pages", 413);

/// A context's address space; several contexts may share one.
#[derive(Debug)]
pub(crate) struct AddressSpace {
    tag: DmaTag,
    root: u64,
    tables: Mutex<Space<TablePage>>,
    /// What is mapped, for as long as a context may use it.
    kept: Mutex<Vec<Arc<Pages>>>,
    #[allow(dead_code, reason = "held for the hardware")]
    void: Arc<Void>,
}

impl AddressSpace {
    pub(crate) fn new(tag: &DmaTag, void: &Arc<Void>) -> Result<Arc<Self>, Errno> {
        let space = Space::new(void.nowhere, || TablePage::new(tag)).map_err(|_| Errno::ENOMEM)?;
        Ok(Arc::new(Self {
            tag: tag.clone(),
            root: space.root(),
            tables: Mutex::new(&SPACE_LOCK, space),
            kept: Mutex::new(&KEPT_LOCK, Vec::new()),
            void: Arc::clone(void),
        }))
    }

    pub(crate) fn root(&self) -> u64 {
        self.root
    }

    /// Maps `pages` from `address` on, for as long as the space is.
    pub(crate) fn map(
        &self,
        s: &Sleepable,
        address: u64,
        pages: &Arc<Pages>,
        access: Access,
    ) -> Result<(), Errno> {
        let frames = pages.addresses();
        let end = address.checked_add(frames.len() as u64 * i915::gtt::PAGE);
        if end.is_none_or(|e| e > i915::space::END) {
            return Err(Errno::EINVAL);
        }
        let make = || TablePage::new(&self.tag);
        self.kept.lock(s).push(Arc::clone(pages));
        let mut tables = self.tables.lock(s);
        tables
            .map(address, &frames, access, make)
            .map_err(|_| Errno::ENOMEM)
    }
}
