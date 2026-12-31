// SPDX-License-Identifier: BSD-2-Clause
//! Qualcomm's Command DB, without hardware: the table boot firmware leaves in reserved memory
//! that gives each resource of the power manager (RPMh) its address by name, and for a power
//! rail the levels it has.
//!
//! The table is firmware's, and still untrusted: every offset and count is checked against the
//! bytes there are, and a table that cannot be right is an error, never a panic.
//!
//! Written from the clean-room specification in `~/Projects/OS/chinese-wall/specs/qcom-sc8280xp`
//! (chapter 03 §3). The tests build a table of the same layout with the addresses and levels
//! read on the Radxa Dragon Q8B (§3.2).

#![no_std]
#![forbid(unsafe_code)]

#[cfg(test)]
extern crate std;

#[cfg(test)]
mod tests;

/// The table's magic, bytes 4 to 7.
const MAGIC: [u8; 4] = [0xDB, 0x30, 0x03, 0x0C];
/// The groups of resources a table has room for.
const GROUPS: usize = 8;
const GROUP_AT: usize = 0x08;
const GROUP_LEN: usize = 16;
/// Where the offsets in a group count from.
const DATA: usize = 0x90;
const ENTRY_LEN: usize = 24;

/// The levels a power rail can have.
pub const RAIL_LEVELS: usize = 16;

/// The accelerator a resource belongs to: bits 19 to 16 of its address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A power rail.
    Arc,
    /// A voltage regulator.
    Vrm,
    /// A bus or clock manager.
    Bcm,
    Other(u8),
}

/// Why a table is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Short,
    Magic,
    /// A group's entries or a resource's data lie outside the table.
    Bounds,
}

/// A resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Resource<'a> {
    /// Its 20-bit address at the power manager.
    pub addr: u32,
    /// Its auxiliary data.
    pub data: &'a [u8],
}

impl Resource<'_> {
    /// The accelerator it belongs to.
    #[must_use]
    pub fn kind(&self) -> Kind {
        match self.addr.to_le_bytes()[2] & 0xF {
            3 => Kind::Arc,
            4 => Kind::Vrm,
            5 => Kind::Bcm,
            k => Kind::Other(k),
        }
    }

    /// A power rail's levels, by the index the hardware takes. Zeros after the first are
    /// padding, and are left out.
    #[must_use]
    pub fn levels(&self) -> Levels {
        let mut l = Levels {
            level: [0; RAIL_LEVELS],
            count: 0,
        };
        let pairs = self.data.as_chunks::<2>().0;
        for (i, pair) in pairs.iter().take(RAIL_LEVELS).enumerate() {
            let v = u16::from_le_bytes(*pair);
            if i > 0 && v == 0 {
                break;
            }
            l.level[i] = v;
            l.count = i + 1;
        }
        l
    }

    /// A bus manager's unit and width (auxiliary bytes 0 to 3 and 4 to 5).
    #[must_use]
    pub fn bcm(&self) -> Option<(u32, u16)> {
        let d = self.data.get(..6)?;
        Some((
            u32::from_le_bytes([d[0], d[1], d[2], d[3]]),
            u16::from_le_bytes([d[4], d[5]]),
        ))
    }
}

/// A power rail's levels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Levels {
    level: [u16; RAIL_LEVELS],
    count: usize,
}

impl Levels {
    /// The levels, lowest first.
    #[must_use]
    pub fn as_slice(&self) -> &[u16] {
        &self.level[..self.count]
    }

    /// The index of the first level that is at least `want`.
    #[must_use]
    pub fn at_least(&self, want: u16) -> Option<usize> {
        self.as_slice().iter().position(|&l| l >= want)
    }
}

/// A table, checked.
#[derive(Clone, Copy, Debug)]
pub struct Table<'a> {
    bytes: &'a [u8],
}

fn le16(b: &[u8], at: usize) -> Option<usize> {
    let s = b.get(at..at.checked_add(2)?)?;
    Some(usize::from(u16::from_le_bytes([s[0], s[1]])))
}

impl<'a> Table<'a> {
    /// The table in `bytes`: the reserved memory, or as much of it as firmware says is used.
    pub fn new(bytes: &'a [u8]) -> Result<Self, Error> {
        if bytes.len() < DATA {
            return Err(Error::Short);
        }
        if bytes[4..8] != MAGIC {
            return Err(Error::Magic);
        }
        let t = Self { bytes };
        // Every group's entries are there, so that a lookup need not fail half way.
        for g in t.groups() {
            let end = g
                .entries
                .checked_add(g.count.checked_mul(ENTRY_LEN).ok_or(Error::Bounds)?)
                .ok_or(Error::Bounds)?;
            if end > bytes.len() {
                return Err(Error::Bounds);
            }
        }
        Ok(t)
    }

    fn groups(&self) -> impl Iterator<Item = Group> + '_ {
        (0..GROUPS)
            .map_while(move |i| {
                let at = GROUP_AT + i * GROUP_LEN;
                let id = le16(self.bytes, at)?;
                // The first group without a number ends the list.
                (id != 0).then_some(at)
            })
            .filter_map(move |at| {
                Some(Group {
                    entries: DATA + le16(self.bytes, at + 2)?,
                    data: DATA + le16(self.bytes, at + 4)?,
                    count: le16(self.bytes, at + 6)?,
                })
            })
    }

    /// How many resources the table lists.
    #[must_use]
    pub fn len(&self) -> usize {
        self.groups().map(|g| g.count).sum()
    }

    /// Whether it lists none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The resource called `name` (at most eight characters).
    #[must_use]
    pub fn find(&self, name: &str) -> Option<Resource<'a>> {
        let name = name.as_bytes();
        if name.is_empty() || name.len() > 8 {
            return None;
        }
        let mut id = [0u8; 8];
        id[..name.len()].copy_from_slice(name);
        for g in self.groups() {
            for j in 0..g.count {
                let at = g.entries + j * ENTRY_LEN;
                let e = self.bytes.get(at..at + ENTRY_LEN)?;
                if e[..8] != id {
                    continue;
                }
                let addr = u32::from_le_bytes([e[16], e[17], e[18], e[19]]) & 0xF_FFFF;
                let len = usize::from(u16::from_le_bytes([e[20], e[21]]));
                let off = usize::from(u16::from_le_bytes([e[22], e[23]]));
                let start = g.data.checked_add(off)?;
                // A resource whose data is not there has none.
                let data = self.bytes.get(start..start.checked_add(len)?)?;
                return Some(Resource { addr, data });
            }
        }
        None
    }
}

struct Group {
    entries: usize,
    data: usize,
    count: usize,
}
