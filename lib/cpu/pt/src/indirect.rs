// SPDX-License-Identifier: BSD-2-Clause
//! `VMSAv8-64` tables with a 4 KiB granule for a device that walks them itself (a graphics
//! processor's MMU, an SMMU a driver programs), reached by the physical address of each table
//! through [`Tables`] and not through references into memory. A driver can so keep them in
//! device memory with no unsafe code, and a test in a vector.
//!
//! Only 4 KiB pages are mapped. The caller gives the page descriptor's bits; the address is put
//! in here. Tables stay until their address space goes, so a walk cache never needs telling.

/// Table memory: 4 KiB tables of 512 descriptors, by the physical address the device walks.
pub trait Tables {
    /// A new zeroed table, by its physical address, or `None` when out of memory.
    fn alloc(&mut self) -> Option<u64>;
    /// Descriptor `index` of `table`.
    fn read(&self, table: u64, index: usize) -> u64;
    /// Sets descriptor `index` of `table`.
    fn write(&mut self, table: u64, index: usize, desc: u64);
}

/// Why tables were not changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// An address or length is no multiple of 4 KiB.
    Unaligned,
    /// The range leaves the address space, or the space is not of 21 to 48 bits.
    Beyond,
    /// No memory for a table.
    NoMemory,
    /// A block descriptor, which nothing here writes, is in the way.
    Block,
    /// A page of the range is mapped already.
    Mapped,
}

const TABLE: u64 = 0b11;
/// The output address of a table or page descriptor.
pub const ADDRESS: u64 = 0x0000_FFFF_FFFF_F000;
const PAGE: u64 = 0x1000;

/// The number of levels of a space of `va_bits` bits, ending at level 3.
#[must_use]
pub fn levels(va_bits: u8) -> u32 {
    (u32::from(va_bits).saturating_sub(12)).div_ceil(9)
}

fn check(va_bits: u8, va: u64, len: u64) -> Result<u32, Error> {
    if !(21..=48).contains(&va_bits) || va.checked_add(len).is_none_or(|end| end > 1 << va_bits) {
        return Err(Error::Beyond);
    }
    Ok(levels(va_bits))
}

fn index(va: u64, level: u32) -> usize {
    // Nine bits.
    (va >> (39 - 9 * level) & 0x1FF) as usize
}

/// Maps `[va, va + len)` to `[pa, pa + len)` by pages whose descriptors are `page` with the
/// page's address. `page` holds the low two bits of a page descriptor and no address.
///
/// # Errors
///
/// [`Error`]; the pages before the failing one stay mapped.
pub fn map(
    t: &mut dyn Tables,
    root: u64,
    va_bits: u8,
    va: u64,
    pa: u64,
    len: u64,
    page: u64,
) -> Result<(), Error> {
    if (va | pa | len) & (PAGE - 1) != 0 {
        return Err(Error::Unaligned);
    }
    let n = check(va_bits, va, len)?;
    let mut off = 0;
    while off < len {
        let v = va + off;
        let mut table = root;
        for level in (4 - n)..3 {
            let i = index(v, level);
            let d = t.read(table, i);
            table = if d & 0b11 == TABLE {
                d & ADDRESS
            } else if d == 0 {
                let next = t.alloc().ok_or(Error::NoMemory)?;
                t.write(table, i, next | TABLE);
                next
            } else {
                return Err(Error::Block);
            };
        }
        let i = index(v, 3);
        if t.read(table, i) != 0 {
            return Err(Error::Mapped);
        }
        t.write(table, i, page & !ADDRESS | (pa + off) & ADDRESS);
        off += PAGE;
    }
    Ok(())
}

/// Clears the page descriptors of `[va, va + len)`, whatever is mapped there; holes stay as
/// they are.
///
/// # Errors
///
/// [`Error::Unaligned`] or [`Error::Beyond`].
pub fn unmap(t: &mut dyn Tables, root: u64, va_bits: u8, va: u64, len: u64) -> Result<(), Error> {
    if (va | len) & (PAGE - 1) != 0 {
        return Err(Error::Unaligned);
    }
    let n = check(va_bits, va, len)?;
    let mut off = 0;
    while off < len {
        let v = va + off;
        let mut table = Some(root);
        for level in (4 - n)..3 {
            let Some(tb) = table else { break };
            let d = t.read(tb, index(v, level));
            table = (d & 0b11 == TABLE).then_some(d & ADDRESS);
        }
        if let Some(tb) = table {
            t.write(tb, index(v, 3), 0);
        }
        off += PAGE;
    }
    Ok(())
}

/// The page descriptor of `va`, 0 if it is not mapped.
#[must_use]
pub fn walk(t: &dyn Tables, root: u64, va_bits: u8, va: u64) -> u64 {
    if !(21..=48).contains(&va_bits) || va >> va_bits != 0 {
        return 0;
    }
    let mut table = root;
    for level in (4 - levels(va_bits))..3 {
        let d = t.read(table, index(va, level));
        if d & 0b11 != TABLE {
            return 0;
        }
        table = d & ADDRESS;
    }
    t.read(table, index(va, 3))
}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::collections::BTreeMap;
    use std::vec::Vec;

    use super::*;

    #[derive(Default)]
    struct Mem {
        tables: BTreeMap<u64, Vec<u64>>,
        left: usize,
    }

    impl Tables for Mem {
        fn alloc(&mut self) -> Option<u64> {
            self.left = self.left.checked_sub(1)?;
            let pa = 0x8000_0000 + 0x1000 * self.tables.len() as u64;
            self.tables.insert(pa, std::vec![0; 512]);
            Some(pa)
        }
        fn read(&self, table: u64, index: usize) -> u64 {
            self.tables[&table][index]
        }
        fn write(&mut self, table: u64, index: usize, desc: u64) {
            self.tables.get_mut(&table).unwrap()[index] = desc;
        }
    }

    const LEAF: u64 = 0x0060_0000_0000_0F4B;

    #[test]
    fn pages_map_walk_and_unmap_at_every_depth() {
        for (bits, tables) in [(48, 4), (39, 3), (30, 2), (21, 1)] {
            let mut m = Mem {
                left: 8,
                ..Mem::default()
            };
            let root = m.alloc().unwrap();
            let va = (1u64 << bits) - 0x3000;
            map(&mut m, root, bits, va, 0x12_3456_7000, 0x2000, LEAF).unwrap();
            assert_eq!(m.tables.len(), tables, "{bits} bits");
            assert_eq!(walk(&m, root, bits, va), LEAF | 0x12_3456_7000);
            assert_eq!(walk(&m, root, bits, va + 0x1000), LEAF | 0x12_3456_8000);
            assert_eq!(walk(&m, root, bits, va + 0x2000), 0);
            assert_eq!(walk(&m, root, bits, 1 << bits), 0);
            unmap(&mut m, root, bits, va, 0x3000).unwrap();
            assert_eq!(walk(&m, root, bits, va), 0);
            // Tables stay.
            assert_eq!(m.tables.len(), tables);
        }
    }

    #[test]
    fn what_cannot_be_mapped_is_refused() {
        let mut m = Mem {
            left: 4,
            ..Mem::default()
        };
        let root = m.alloc().unwrap();
        assert_eq!(
            map(&mut m, root, 48, 0x800, 0, 0x1000, LEAF),
            Err(Error::Unaligned)
        );
        assert_eq!(
            map(&mut m, root, 39, 1 << 39, 0, 0x1000, LEAF),
            Err(Error::Beyond)
        );
        assert_eq!(
            map(&mut m, root, 49, 0, 0, 0x1000, LEAF),
            Err(Error::Beyond)
        );
        assert_eq!(
            map(&mut m, root, 48, !0xFFF, 0, 0x2000, LEAF),
            Err(Error::Beyond)
        );
        map(&mut m, root, 48, 0x1000, 0x5000, 0x1000, LEAF).unwrap();
        assert_eq!(
            map(&mut m, root, 48, 0, 0x4000, 0x2000, LEAF),
            Err(Error::Mapped)
        );
        // The page before the one in the way stays.
        assert_eq!(walk(&m, root, 48, 0), LEAF | 0x4000);
        // No table left for another gigabyte.
        assert_eq!(
            map(&mut m, root, 48, 1 << 30, 0, 0x1000, LEAF),
            Err(Error::NoMemory)
        );
        // A block is not descended into.
        m.write(root, 1, 0x4000_0000 | 0b01);
        assert_eq!(
            map(&mut m, root, 48, 1 << 39, 0, 0x1000, LEAF),
            Err(Error::Block)
        );
        assert_eq!(walk(&m, root, 48, 1 << 39), 0);
        // An address the descriptor's bits carry is not kept.
        map(&mut m, root, 48, 0x2000, 0x7000, 0x1000, LEAF | 0xF000).unwrap();
        assert_eq!(walk(&m, root, 48, 0x2000), LEAF | 0x7000);
    }
}
