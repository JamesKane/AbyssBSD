// SPDX-License-Identifier: BSD-2-Clause
//! RISC-V Hart Capabilities Table (ACPI 6.6 §5.2.37): what a hart can do that
//! S-mode has no register to ask for.
//!
//! The table is a list of nodes. A hart's node names, by their offsets in the
//! table, the nodes that describe it; harts share them.

use crate::{Error, HEADER_LEN, Sdt, u16_at, u32_at, u64_at};

const TIME_BASE: usize = HEADER_LEN + 4;
const NODE_COUNT: usize = HEADER_LEN + 12;
const NODE_OFFSET: usize = HEADER_LEN + 16;
/// Type, length and revision.
const NODE_HEADER: usize = 6;

const BAD_NODE: Error = Error::Malformed("RHCT node");

/// A parsed RHCT.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rhct<'a> {
    bytes: &'a [u8],
    time_base: u64,
    count: u32,
    first: usize,
}

/// Parses an RHCT.
///
/// # Errors
///
/// [`Error::BadSignature`] for another table, [`Error::BadLength`] if the
/// fixed fields are missing.
pub fn parse<'a>(t: &Sdt<'a>) -> Result<Rhct<'a>, Error> {
    if t.signature() != *b"RHCT" {
        return Err(Error::BadSignature);
    }
    let bad = Error::BadLength(*b"RHCT");
    Ok(Rhct {
        bytes: t.bytes,
        time_base: u64_at(t.bytes, TIME_BASE).ok_or(bad)?,
        count: u32_at(t.bytes, NODE_COUNT).ok_or(bad)?,
        first: u32_at(t.bytes, NODE_OFFSET)
            .and_then(|o| usize::try_from(o).ok())
            .ok_or(bad)?,
    })
}

/// The largest address space user and supervisor mode can translate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MmuType {
    /// 39 bits.
    Sv39,
    /// 48 bits, and Sv39.
    Sv48,
    /// 57 bits, and the others.
    Sv57,
    /// A number this parser does not know.
    Other(u8),
}

/// The block sizes of the cache-block operations, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CacheBlocks {
    /// For management (Zicbom), `None` if the hart has none.
    pub management: Option<u32>,
    /// For prefetches (Zicbop).
    pub prefetch: Option<u32>,
    /// For zeroing (Zicboz).
    pub zero: Option<u32>,
}

/// What the table says of one hart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hart<'a> {
    /// The instruction set in the unprivileged specification's notation, such
    /// as `rv64imafdc_zicbom_sstc`.
    pub isa: Option<&'a str>,
    /// The cache-block operations.
    pub cache_blocks: Option<CacheBlocks>,
    /// The address translation.
    pub mmu: Option<MmuType>,
}

/// One node: its type and its bytes, header included.
#[derive(Clone, Copy)]
struct Node<'a> {
    kind: u16,
    bytes: &'a [u8],
}

impl<'a> Rhct<'a> {
    /// The frequency of the `time` counter in Hz.
    #[must_use]
    pub fn time_base_frequency(&self) -> u64 {
        self.time_base
    }

    fn node(&self, off: usize) -> Result<Node<'a>, Error> {
        let kind = u16_at(self.bytes, off).ok_or(BAD_NODE)?;
        let len = usize::from(u16_at(self.bytes, off + 2).ok_or(BAD_NODE)?);
        let bytes = off
            .checked_add(len)
            .filter(|_| len >= NODE_HEADER)
            .and_then(|end| self.bytes.get(off..end))
            .ok_or(BAD_NODE)?;
        Ok(Node { kind, bytes })
    }

    /// The hart whose ACPI processor UID is `uid`: `Ok(None)` if the table has
    /// no node for it.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] for a node on the way there, or one that
    /// describes the hart, that runs past the table or is too short.
    pub fn hart(&self, uid: u32) -> Result<Option<Hart<'a>>, Error> {
        let mut off = self.first;
        for _ in 0..self.count {
            let n = self.node(off)?;
            if n.kind == 0xffff && u32_at(n.bytes, 8) == Some(uid) {
                return self.describe(&n).map(Some);
            }
            off += n.bytes.len();
        }
        Ok(None)
    }

    fn describe(&self, hart: &Node<'a>) -> Result<Hart<'a>, Error> {
        let mut h = Hart::default();
        let count = usize::from(u16_at(hart.bytes, 6).ok_or(BAD_NODE)?);
        for i in 0..count {
            let off = u32_at(hart.bytes, 12 + 4 * i)
                .and_then(|o| usize::try_from(o).ok())
                .ok_or(BAD_NODE)?;
            let n = self.node(off)?;
            match n.kind {
                0 => {
                    let len = usize::from(u16_at(n.bytes, 6).ok_or(BAD_NODE)?);
                    let s = n.bytes.get(8..8 + len).ok_or(BAD_NODE)?;
                    // The length counts the NUL.
                    let s = s.split(|&b| b == 0).next().unwrap_or(s);
                    h.isa = Some(core::str::from_utf8(s).map_err(|_| BAD_NODE)?);
                }
                1 => {
                    let size = |at: usize| {
                        let log2 = *n.bytes.get(at).ok_or(BAD_NODE)?;
                        Ok(1u32.checked_shl(u32::from(log2)).filter(|_| log2 != 0))
                    };
                    h.cache_blocks = Some(CacheBlocks {
                        management: size(7)?,
                        prefetch: size(8)?,
                        zero: size(9)?,
                    });
                }
                2 => {
                    h.mmu = Some(match *n.bytes.get(7).ok_or(BAD_NODE)? {
                        0 => MmuType::Sv39,
                        1 => MmuType::Sv48,
                        2 => MmuType::Sv57,
                        other => MmuType::Other(other),
                    });
                }
                _ => {}
            }
        }
        Ok(h)
    }
}

impl Hart<'_> {
    /// Whether the instruction set has the extension `name`: a letter of the
    /// first part, or a name of several letters. Case does not matter.
    #[must_use]
    pub fn has(&self, name: &str) -> bool {
        let Some(isa) = self.isa else {
            return false;
        };
        let mut parts = isa.split('_');
        let first = parts.next().unwrap_or("");
        let letters = first
            .get(..4)
            .filter(|p| p.eq_ignore_ascii_case("rv64"))
            .and_then(|_| first.get(4..))
            .unwrap_or("");
        if let [letter] = name.as_bytes() {
            // `g` stands for `imafd`. A name of several letters may follow
            // the single ones without an underscore: they end at its first.
            return letters
                .bytes()
                .take_while(|b| !b"zsx".contains(&b.to_ascii_lowercase()))
                .any(|b| {
                    b.eq_ignore_ascii_case(letter)
                        || b.eq_ignore_ascii_case(&b'g')
                            && b"imafd".contains(&letter.to_ascii_lowercase())
                });
        }
        let joined = letters
            .find(|c: char| "zsxZSX".contains(c))
            .and_then(|at| letters.get(at..));
        joined
            .into_iter()
            .chain(parts)
            .any(|p| p.eq_ignore_ascii_case(name))
    }
}
