// SPDX-License-Identifier: BSD-2-Clause
//! The addresses that each peer may have: which one a packet is for, and
//! whether it may be from the one that sent it. The longest prefix decides.
//!
//! A [`Table`] is not changed but replaced, so that packets need no lock to
//! look in it. It has a map for each length of prefix that there is, few in
//! practice, and a search looks in one after the other.
//!
//! Behavior reference: sys/dev/wg/if_wg.c (`wg_aip_lookup`).

use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use net::Family;

/// A prefix. The bits after its length are zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Prefix {
    is_v6: bool,
    len: u8,
    /// The address, at the top.
    bits: u128,
}

fn mask(len: u8) -> u128 {
    u128::MAX
        .checked_shl(128 - u32::from(len.min(128)))
        .unwrap_or(0)
}

/// The address in `a`, 4 bytes or 16, at the top.
fn bits(a: &[u8]) -> u128 {
    let mut b = [0; 16];
    for (to, from) in b.iter_mut().zip(a) {
        *to = *from;
    }
    u128::from_be_bytes(b)
}

impl Prefix {
    /// The first `len` bits of `a`; `None` if `a` is no address of `family`,
    /// or has not so many.
    pub(crate) fn new(family: Family, a: &[u8], len: u64) -> Option<Self> {
        let size = match family {
            Family::Inet => 4,
            Family::Inet6 => 16,
        };
        let len = u8::try_from(len).ok()?;
        (a.len() == size && usize::from(len) <= size * 8).then(|| Self {
            is_v6: family == Family::Inet6,
            len,
            bits: bits(a) & mask(len),
        })
    }

    pub(crate) const fn is_v6(&self) -> bool {
        self.is_v6
    }

    pub(crate) const fn len(&self) -> u8 {
        self.len
    }

    /// Its address: 4 bytes or 16.
    pub(crate) fn addr(&self) -> Vec<u8> {
        let size = if self.is_v6 { 16 } else { 4 };
        self.bits.to_be_bytes()[..size].to_vec()
    }
}

type Lengths<V> = Vec<(u8, BTreeMap<u128, V>)>;

/// What is at each prefix.
#[derive(Debug)]
pub(crate) struct Table<V> {
    /// The longest first.
    v4: Lengths<V>,
    v6: Lengths<V>,
}

impl<V: Clone> Table<V> {
    pub(crate) const fn new() -> Self {
        Self {
            v4: Vec::new(),
            v6: Vec::new(),
        }
    }

    pub(crate) fn of(all: &BTreeMap<Prefix, V>) -> Self {
        let mut t = Self::new();
        // In the order of their family, then their length.
        for (p, v) in all.iter().rev() {
            let l = if p.is_v6 { &mut t.v6 } else { &mut t.v4 };
            if l.last().is_none_or(|x| x.0 != p.len) {
                l.push((p.len, BTreeMap::new()));
            }
            if let Some(x) = l.last_mut() {
                x.1.insert(p.bits, v.clone());
            }
        }
        t
    }

    /// What the longest prefix of address `a` (4 bytes or 16) has.
    pub(crate) fn get(&self, a: &[u8]) -> Option<&V> {
        let l = if a.len() == 4 { &self.v4 } else { &self.v6 };
        let a = bits(a);
        l.iter().find_map(|(len, m)| m.get(&(a & mask(*len))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_longest_prefix_decides() {
        let p = |a: [u8; 4], len| Prefix::new(Family::Inet, &a, len).unwrap();
        let mut all = BTreeMap::new();
        for (p, v) in [
            (p([0; 4], 0), "all"),
            (p([10, 0, 0, 0], 8), "ten"),
            (p([10, 1, 2, 3], 16), "one"),
            (p([10, 1, 2, 3], 32), "host"),
        ] {
            all.insert(p, v);
        }
        let six = |a: &[u8; 16], len| Prefix::new(Family::Inet6, a, len).unwrap();
        let mut a6 = [0; 16];
        (a6[0], a6[15]) = (0xfd, 1);
        all.insert(six(&a6, 128), "six");
        let t = Table::of(&all);
        assert_eq!(t.get(&[10, 1, 2, 3]), Some(&"host"));
        assert_eq!(t.get(&[10, 1, 2, 4]), Some(&"one"));
        assert_eq!(t.get(&[10, 2, 2, 3]), Some(&"ten"));
        assert_eq!(t.get(&[11, 2, 2, 3]), Some(&"all"));
        assert_eq!(t.get(&a6), Some(&"six"));
        a6[15] = 2;
        assert_eq!(t.get(&a6), None);
        assert_eq!(p([10, 1, 2, 3], 16).addr(), [10, 1, 0, 0]);
        assert!(Prefix::new(Family::Inet, &[1, 2, 3, 4], 33).is_none());
        assert!(Prefix::new(Family::Inet, &[1, 2, 3], 8).is_none());
        assert!(Prefix::new(Family::Inet6, &[1, 2, 3, 4], 8).is_none());
    }
}
