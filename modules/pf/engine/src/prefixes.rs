// SPDX-License-Identifier: BSD-2-Clause
//! Sets of networks, asked for the narrowest that holds an address.
//!
//! A set is a binary tree by prefix, with a node where networks part or one
//! is. Its copy takes no time and shares the tree: a change to one of them
//! makes anew only the way to what changed. So a packet goes on reading the
//! one it has while a table of a hundred thousand gets one more.
//!
//! FreeBSD keeps its tables in `radix.c`'s tree, changed in place under a
//! lock that every packet takes.

use alloc::sync::Arc;
use alloc::vec::Vec;

/// A network: the first `bits` of its address, the rest 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Prefix {
    pub(crate) addr: [u8; 16],
    pub(crate) bits: u8,
}

/// Bit `i` of `a`.
fn bit(a: &[u8; 16], i: u8) -> usize {
    let byte = a.get(usize::from(i / 8)).copied().unwrap_or(0);
    usize::from(byte >> (7 - i % 8) & 1)
}

/// How many bits `a` and `b` begin with alike, no more than `most`.
fn alike(a: &[u8; 16], b: &[u8; 16], most: u8) -> u8 {
    let n = u128::from_be_bytes(*a) ^ u128::from_be_bytes(*b);
    u8::try_from(n.leading_zeros()).unwrap_or(128).min(most)
}

impl Prefix {
    /// The network of `addr`'s first `bits`.
    pub(crate) fn new(addr: [u8; 16], bits: u8) -> Self {
        let keep = u128::MAX
            .checked_shl(128 - u32::from(bits.min(128)))
            .unwrap_or(0);
        let addr = (u128::from_be_bytes(addr) & keep).to_be_bytes();
        Self { addr, bits }
    }

    fn holds(&self, a: &[u8; 16]) -> bool {
        alike(&self.addr, a, self.bits) == self.bits
    }
}

type Link<T> = Option<Arc<Node<T>>>;

#[derive(Debug)]
struct Node<T> {
    at: Prefix,
    /// What is kept for this very network.
    value: Option<Arc<T>>,
    /// Those within it, by their next bit.
    kids: [Link<T>; 2],
}

impl<T> Node<T> {
    /// Whether `p` is, or would be, below it.
    fn is_above(&self, p: &Prefix) -> bool {
        self.at.bits < p.bits && self.at.holds(&p.addr)
    }
}

impl<T> Clone for Node<T> {
    fn clone(&self) -> Self {
        Self {
            at: self.at,
            value: self.value.clone(),
            kids: self.kids.clone(),
        }
    }
}

impl<T> Drop for Node<T> {
    /// Not by recursion: a chain may be 128 long, and a kernel stack is not.
    fn drop(&mut self) {
        let mut left: Vec<Arc<Self>> = Vec::new();
        left.extend(self.kids.iter_mut().filter_map(Option::take));
        while let Some(n) = left.pop() {
            if let Some(mut n) = Arc::into_inner(n) {
                left.extend(n.kids.iter_mut().filter_map(Option::take));
            }
        }
    }
}

/// A set of networks, each with a `T`.
#[derive(Debug)]
pub(crate) struct Prefixes<T> {
    root: Link<T>,
    len: usize,
}

impl<T> Clone for Prefixes<T> {
    fn clone(&self) -> Self {
        Self {
            root: self.root.clone(),
            len: self.len,
        }
    }
}

impl<T> Default for Prefixes<T> {
    fn default() -> Self {
        Self { root: None, len: 0 }
    }
}

impl<T> Prefixes<T> {
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// The narrowest network that holds `a`.
    pub(crate) fn of(&self, a: &[u8; 16]) -> Option<(&Prefix, &Arc<T>)> {
        let mut best = None;
        let mut next = &self.root;
        while let Some(n) = next {
            if !n.at.holds(a) {
                break;
            }
            if let Some(v) = &n.value {
                best = Some((&n.at, v));
            }
            if n.at.bits >= 128 {
                break;
            }
            next = &n.kids[bit(a, n.at.bits)];
        }
        best
    }

    /// What is kept for the very network `p`.
    pub(crate) fn get(&self, p: &Prefix) -> Option<&Arc<T>> {
        let mut next = &self.root;
        while let Some(n) = next {
            if n.at.bits >= p.bits {
                return (n.at == *p).then_some(n.value.as_ref()).flatten();
            }
            if !n.at.holds(&p.addr) {
                return None;
            }
            next = &n.kids[bit(&p.addr, n.at.bits)];
        }
        None
    }

    /// Puts `v` for `p`, in place of what was for it.
    pub(crate) fn insert(&mut self, p: Prefix, v: Arc<T>) {
        let mut link = &mut self.root;
        while link.as_ref().is_some_and(|n| n.is_above(&p)) {
            let Some(n) = link else { return };
            let side = bit(&p.addr, n.at.bits);
            link = &mut Arc::make_mut(n).kids[side];
        }
        let mut new = Node {
            at: p,
            value: Some(v),
            kids: [None, None],
        };
        let old = link.take();
        if let Some(n) = old {
            let same = alike(&n.at.addr, &p.addr, n.at.bits.min(p.bits));
            if n.at == p {
                new.kids.clone_from(&n.kids);
                self.len -= usize::from(n.value.is_some());
            } else if same == p.bits {
                // It is within the new one.
                let side = bit(&n.at.addr, same);
                new.kids[side] = Some(n);
            } else {
                // They part above both.
                let mut fork = Node {
                    at: Prefix::new(p.addr, same),
                    value: None,
                    kids: [None, None],
                };
                let side = bit(&p.addr, same);
                fork.kids[side] = Some(Arc::new(new));
                fork.kids[1 - side] = Some(n);
                new = fork;
            }
        }
        *link = Some(Arc::new(new));
        self.len += 1;
    }

    /// Takes away what is for `p`, if anything is.
    pub(crate) fn remove(&mut self, p: &Prefix) {
        if self.get(p).is_none() {
            return;
        }
        // Down to the node above it, which may have been there only to part
        // it from another.
        let mut above = 0;
        let mut next = &self.root;
        while let Some(n) = next.as_ref().filter(|n| n.is_above(p)) {
            above += 1;
            next = &n.kids[bit(&p.addr, n.at.bits)];
        }
        let mut link = &mut self.root;
        for _ in 1..above {
            let Some(n) = link else { return };
            let side = bit(&p.addr, n.at.bits);
            link = &mut Arc::make_mut(n).kids[side];
        }
        self.len -= 1;
        if above == 0 {
            Self::empty(link);
            return;
        }
        let Some(n) = link else { return };
        let n = Arc::make_mut(n);
        Self::empty(&mut n.kids[bit(&p.addr, n.at.bits)]);
        if n.value.is_none() && n.kids.iter().any(Option::is_none) {
            let left = n.kids.iter_mut().find_map(Option::take);
            *link = left;
        }
    }

    /// Takes the value of the node at `link`, and the node if it parts
    /// nothing.
    fn empty(link: &mut Link<T>) {
        let Some(n) = link else { return };
        let left = match &n.kids {
            [Some(_), Some(_)] => {
                Arc::make_mut(n).value = None;
                return;
            }
            [low, high] => low.clone().or_else(|| high.clone()),
        };
        *link = left;
    }

    /// Calls `f` with each, by address, and those of one address the
    /// narrowest first (as `rn_walktree`).
    pub(crate) fn each(&self, mut f: impl FnMut(&Prefix, &Arc<T>)) {
        self.first(|p, v| -> Option<()> {
            f(p, v);
            None
        });
    }

    /// The first thing `f` makes of one, in the same order.
    pub(crate) fn first<R>(&self, mut f: impl FnMut(&Prefix, &Arc<T>) -> Option<R>) -> Option<R> {
        // Nodes to go into, and nodes whose own value's turn has come: a
        // network's comes after those within it with the same address.
        let mut left: Vec<(&Arc<Node<T>>, bool)> = Vec::new();
        left.extend(self.root.iter().map(|n| (n, false)));
        while let Some((n, own)) = left.pop() {
            if own {
                if let Some(r) = n.value.as_ref().and_then(|v| f(&n.at, v)) {
                    return Some(r);
                }
                continue;
            }
            // Last in, first out.
            let [low, high] = &n.kids;
            left.extend(high.iter().map(|k| (k, false)));
            match low {
                Some(k) if k.at.addr == n.at.addr => {
                    // The chain of those at the same address goes first.
                    Self::same_address(k, n, &mut left);
                }
                _ => {
                    left.extend(low.iter().map(|k| (k, false)));
                    left.push((n, true));
                }
            }
        }
        None
    }

    /// Queues `top` and all below it at its address, from `first` down, the
    /// narrowest to come first, and what else is below them after.
    fn same_address<'a>(
        first: &'a Arc<Node<T>>,
        top: &'a Arc<Node<T>>,
        left: &mut Vec<(&'a Arc<Node<T>>, bool)>,
    ) {
        let mut chain = alloc::vec![top];
        let mut next = Some(first);
        while let Some(n) = next {
            chain.push(n);
            next = n.kids[0].as_ref().filter(|k| k.at.addr == n.at.addr);
        }
        // After them, narrow to wide, what is off the chain: addresses above.
        for n in &chain[1..] {
            left.extend(n.kids[1].iter().map(|k| (k, false)));
            left.extend(
                n.kids[0]
                    .iter()
                    .filter(|k| k.at.addr != n.at.addr)
                    .map(|k| (k, false)),
            );
        }
        left.extend(chain.iter().map(|n| (*n, true)));
    }
}

#[cfg(test)]
mod tests {
    use alloc::collections::BTreeMap;

    use super::*;

    fn p(a: u32, bits: u8) -> Prefix {
        let mut b = [0; 16];
        b[..4].copy_from_slice(&a.to_be_bytes());
        Prefix::new(b, bits)
    }

    #[test]
    fn the_narrowest_network_answers() {
        let ten = 0x0a00_0000;
        let mut s = Prefixes::default();
        s.insert(p(ten, 8), Arc::new("ten"));
        s.insert(p(ten | 0x0100, 24), Arc::new("part"));
        s.insert(p(ten | 0x0105, 32), Arc::new("host"));
        let ask = |a| s.of(&p(a, 32).addr).map(|(_, v)| **v);
        assert_eq!(ask(ten | 0x0105), Some("host"));
        assert_eq!(ask(ten | 0x0106), Some("part"));
        assert_eq!(ask(ten | 0x0206), Some("ten"));
        assert_eq!(ask(0x0b00_0000), None);
        // All there is, and nothing.
        let mut all = s.clone();
        all.insert(p(0, 0), Arc::new("all"));
        assert_eq!(all.of(&[0xff; 16]).map(|(_, v)| **v), Some("all"));
        assert_eq!((s.len(), all.len()), (3, 4));
    }

    #[test]
    fn changes_agree_with_a_plain_list() {
        let mut r = 9u32;
        let mut pick = |n: u32| {
            r = r.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (r >> 16) % n
        };
        for round in 0..40 {
            let mut s = Prefixes::default();
            let mut plain: BTreeMap<Prefix, u32> = BTreeMap::new();
            let mut old = Vec::new();
            for i in 0..300u32 {
                // Close together, so that they nest and part in every way.
                let a = pick(4) << 30 | pick(16) << 24 | pick(4) << 8 | pick(8);
                let n = p(a, u8::try_from(pick(33)).unwrap());
                if pick(3) == 0 {
                    s.remove(&n);
                    plain.remove(&n);
                } else {
                    s.insert(n, Arc::new(i));
                    plain.insert(n, i);
                }
                assert_eq!(s.len(), plain.len());
                assert_eq!(s.get(&n).map(|v| **v), plain.get(&n).copied());
                let a = p(pick(4) << 30 | pick(16) << 24 | pick(4) << 8 | pick(8), 32).addr;
                let slow = plain
                    .iter()
                    .filter(|(k, _)| k.holds(&a))
                    .max_by_key(|(k, _)| k.bits)
                    .map(|(_, v)| *v);
                assert_eq!(s.of(&a).map(|(_, v)| **v), slow, "round {round}");
                if i == 150 {
                    old.push((s.clone(), plain.clone()));
                }
            }
            // In order, and an older one is as it was.
            for (s, plain) in old.iter().chain([&(s, plain)]) {
                let mut all = Vec::new();
                s.each(|k, v| all.push((*k, **v)));
                let mut want: Vec<_> = plain.iter().map(|(k, v)| (*k, *v)).collect();
                want.sort_by_key(|(k, _)| (k.addr, 128 - k.bits));
                assert_eq!(all, want);
            }
        }
    }

    #[test]
    fn a_long_chain_goes_without_a_deep_stack() {
        let mut s = Prefixes::default();
        for bits in 0..=128 {
            s.insert(Prefix::new([0xff; 16], bits), Arc::new(bits));
        }
        assert_eq!(s.of(&[0xff; 16]).map(|(k, _)| k.bits), Some(128));
        std::thread::Builder::new()
            .stack_size(16 * 1024)
            .spawn(move || drop(s))
            .unwrap()
            .join()
            .unwrap();
    }
}
