// SPDX-License-Identifier: BSD-2-Clause
//! The shared memory ("SMEM", version 12): numbered items that two processors both find.
//!
//! Boot firmware divides it into partitions, one per pair of processors, listed in a table in its
//! last page. A partition holds items from both ends: uncached ones from its start upwards,
//! cached ones from its end downwards. Whoever needs an item first allocates it, under a hardware
//! lock that all the processors respect. Items are never freed.
//!
//! Every number in it can be written by another processor, so each is checked before use.

use alloc::sync::Arc;

use regs::Mmio32;
use sync::SpinLock;

/// This system's number among the processors.
const APPS: u16 = 0;
/// What the application processors hold the hardware lock by.
const LOCK_OWNER: u32 = 1;
/// How often the lock is tried, with the caller's pause between.
const LOCK_TRIES: u32 = 1000;

/// The boot loader's entry of the version array.
const VERSION: usize = 0x5c;
const VERSION_PARTITIONS: u32 = 12;

/// The table's size: the last page.
const TABLE: usize = 0x1000;
const TABLE_MAGIC: u32 = u32::from_le_bytes(*b"$TOC");
const TABLE_ENTRIES: usize = 0x20;
const TABLE_ENTRY: usize = 48;

const PARTITION_MAGIC: u32 = u32::from_le_bytes(*b"$PRT");
const PARTITION_HEADER: usize = 0x20;
const FREE_UNCACHED: usize = 0x0c;
const FREE_CACHED: usize = 0x10;

const ITEM_HEADER: usize = 16;
const CANARY: u16 = 0xa5a5;

/// Why an item was not had.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Not a version this knows, or no table.
    Unsupported,
    /// The two processors have no partition.
    NoPartition,
    /// Nobody allocated it yet.
    NoItem,
    /// The partition has no room.
    Full,
    /// A number in the memory makes no sense.
    Corrupt,
    /// Another processor held the lock all along.
    Locked,
}

/// An item: a window of the shared memory. Offsets are the item's own, checked against its
/// length.
#[derive(Debug)]
pub struct Item<M> {
    memory: Arc<M>,
    base: usize,
    len: usize,
}

impl<M> Item<M> {
    /// Its length in bytes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether it has no bytes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn at(&self, offset: usize) -> usize {
        assert!(
            offset.checked_add(4).is_some_and(|end| end <= self.len),
            "shared memory offset out of range"
        );
        self.base + offset
    }
}

impl<M: Mmio32> Mmio32 for Item<M> {
    fn read32(&self, offset: usize) -> u32 {
        self.memory.read32(self.at(offset))
    }
    fn write32(&self, offset: usize, v: u32) {
        self.memory.write32(self.at(offset), v);
    }
}

/// A partition whose header was checked.
#[derive(Clone, Copy, Debug)]
struct Partition {
    base: usize,
    size: usize,
    cacheline: usize,
    free_uncached: usize,
    free_cached: usize,
}

/// The two halves of a word.
fn halves(w: u32) -> (u16, u16) {
    let [a, b, c, d] = w.to_le_bytes();
    (u16::from_le_bytes([a, b]), u16::from_le_bytes([c, d]))
}

/// The shared memory, and the hardware lock's register.
pub struct Smem<M, L> {
    memory: Arc<M>,
    size: usize,
    lock: L,
    /// The hardware lock does not tell this system's CPUs apart.
    ours: SpinLock<()>,
}

impl<M, L> core::fmt::Debug for Smem<M, L> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Smem")
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

impl<M: Mmio32, L: Mmio32> Smem<M, L> {
    /// `size` bytes of shared memory, guarded by the hardware lock at `lock`.
    pub fn new(memory: M, size: usize, lock: L) -> Self {
        Self {
            memory: Arc::new(memory),
            size,
            lock,
            ours: SpinLock::new(()),
        }
    }

    /// Item `item` shared with processor `host`. `pause` is called while another processor
    /// holds the lock; it should sleep about a millisecond.
    pub fn get(&self, host: u16, item: u16, pause: &mut dyn FnMut()) -> Result<Item<M>, Error> {
        self.locked(pause, || {
            let p = self.partition(host)?;
            self.find(p, item)?.ok_or(Error::NoItem)
        })
    }

    /// Item `item` shared with processor `host`, allocated with `len` bytes if it is not there.
    /// With `zero`, a new item is cleared before the other processor can find it.
    pub fn get_or_allocate(
        &self,
        host: u16,
        item: u16,
        len: u32,
        zero: bool,
        pause: &mut dyn FnMut(),
    ) -> Result<Item<M>, Error> {
        self.locked(pause, || {
            let p = self.partition(host)?;
            if let Some(found) = self.find(p, item)? {
                return Ok(found);
            }
            let padded = len.checked_next_multiple_of(8).ok_or(Error::Full)?;
            let room = p.free_cached - p.free_uncached;
            let need = usize::try_from(padded).map_err(|_| Error::Full)?;
            if need.checked_add(ITEM_HEADER).is_none_or(|n| n > room) {
                return Err(Error::Full);
            }
            let at = p.base + p.free_uncached;
            let data = at + ITEM_HEADER;
            self.memory
                .write32(at, u32::from(item) << 16 | u32::from(CANARY));
            self.memory.write32(at + 4, padded);
            self.memory.write32(at + 8, padded - len);
            self.memory.write32(at + 12, 0);
            if zero {
                for offset in (0..need).step_by(4) {
                    self.memory.write32(data + offset, 0);
                }
            }
            hal::dma::write_barrier();
            let free = p.free_uncached + ITEM_HEADER + need;
            let free = u32::try_from(free).map_err(|_| Error::Corrupt)?;
            self.memory.write32(p.base + FREE_UNCACHED, free);
            Ok(self.item(data, need - (padded - len) as usize))
        })
    }

    fn item(&self, base: usize, len: usize) -> Item<M> {
        Item {
            memory: Arc::clone(&self.memory),
            base,
            len,
        }
    }

    /// Runs `f` with the hardware lock held.
    fn locked<T>(
        &self,
        pause: &mut dyn FnMut(),
        f: impl Fn() -> Result<T, Error>,
    ) -> Result<T, Error> {
        for _ in 0..LOCK_TRIES {
            {
                let _ours = self.ours.lock();
                // Ignored while another holds it.
                self.lock.write32(0, LOCK_OWNER);
                if self.lock.read32(0) == LOCK_OWNER {
                    hal::dma::read_barrier();
                    let done = f();
                    // What was written is there for the next holder.
                    hal::dma::doorbell_barrier();
                    self.lock.write32(0, 0);
                    return done;
                }
            }
            pause();
        }
        Err(Error::Locked)
    }

    fn word(&self, at: usize) -> usize {
        self.memory.read32(at) as usize
    }

    /// The partition shared with `host`.
    fn partition(&self, host: u16) -> Result<Partition, Error> {
        let table = self.size.checked_sub(TABLE).ok_or(Error::Unsupported)?;
        if table < TABLE
            || self.memory.read32(VERSION) >> 16 != VERSION_PARTITIONS
            || self.memory.read32(table) != TABLE_MAGIC
            || self.memory.read32(table + 4) != 1
        {
            return Err(Error::Unsupported);
        }
        let entries = self.word(table + 8);
        if entries > (TABLE - TABLE_ENTRIES) / TABLE_ENTRY {
            return Err(Error::Corrupt);
        }
        let of_the_two = |w: u32| halves(w) == (APPS, host) || halves(w) == (host, APPS);
        let entry = (0..entries)
            .map(|n| table + TABLE_ENTRIES + n * TABLE_ENTRY)
            .find(|&e| {
                self.word(e) != 0
                    && self.word(e + 4) != 0
                    && of_the_two(self.memory.read32(e + 0xc))
            })
            .ok_or(Error::NoPartition)?;
        let (base, room) = (self.word(entry), self.word(entry + 4));
        let cacheline = self.word(entry + 0x10);
        if !base.is_multiple_of(8)
            || room < PARTITION_HEADER
            || base.checked_add(room).is_none_or(|end| end > table)
            || self.memory.read32(base) != PARTITION_MAGIC
            || self.memory.read32(base + 4) != self.memory.read32(entry + 0xc)
        {
            return Err(Error::Corrupt);
        }
        let p = Partition {
            base,
            size: self.word(base + 8),
            cacheline,
            free_uncached: self.word(base + FREE_UNCACHED),
            free_cached: self.word(base + FREE_CACHED),
        };
        let ordered = PARTITION_HEADER <= p.free_uncached
            && p.free_uncached <= p.free_cached
            && p.free_cached <= p.size
            && p.size <= room;
        if ordered && p.free_uncached.is_multiple_of(4) {
            Ok(p)
        } else {
            Err(Error::Corrupt)
        }
    }

    /// The item whose header is at `at` of partition `p`: its number, its size with the padding
    /// at its end, that padding, and the padding before it.
    fn header(&self, p: Partition, at: usize) -> Result<(u16, usize, usize, usize), Error> {
        let (canary, item) = halves(self.memory.read32(p.base + at));
        let size = self.word(p.base + at + 4);
        let (padding, before) = halves(self.memory.read32(p.base + at + 8));
        let (padding, before) = (usize::from(padding), usize::from(before));
        let sane = canary == CANARY
            && size <= p.size
            && padding <= size
            && size.is_multiple_of(4)
            && before.is_multiple_of(4);
        if sane {
            Ok((item, size, padding, before))
        } else {
            Err(Error::Corrupt)
        }
    }

    fn find(&self, p: Partition, wanted: u16) -> Result<Option<Item<M>>, Error> {
        let mut at = PARTITION_HEADER;
        while at < p.free_uncached {
            if at + ITEM_HEADER > p.free_uncached {
                return Err(Error::Corrupt);
            }
            let (item, size, padding, before) = self.header(p, at)?;
            let data = at + ITEM_HEADER + before;
            // At least a header further each time.
            at = data + size;
            if at > p.free_uncached {
                return Err(Error::Corrupt);
            }
            if item == wanted {
                return Ok(Some(self.item(p.base + data, size - padding)));
            }
        }
        if p.free_cached == p.size {
            return Ok(None);
        }
        if !p.cacheline.is_power_of_two() || p.cacheline > TABLE || !p.size.is_multiple_of(4) {
            return Err(Error::Corrupt);
        }
        let header = ITEM_HEADER.next_multiple_of(p.cacheline);
        // The items lie below their headers, down to the free space.
        let mut end = p.size;
        while end > p.free_cached {
            let below = |n: usize, by: usize| {
                n.checked_sub(by)
                    .filter(|&n| n >= p.free_cached)
                    .ok_or(Error::Corrupt)
            };
            let at = below(end, header)?;
            let (item, size, padding, _) = self.header(p, at)?;
            let data = below(at, size)?;
            if item == wanted {
                return Ok(Some(self.item(p.base + data, size - padding)));
            }
            end = data;
        }
        Ok(None)
    }
}
