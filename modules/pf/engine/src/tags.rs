// SPDX-License-Identifier: BSD-2-Clause
//! Tags: names that rules give packets and ask of them. A packet carries a
//! number, which stands for its name as long as a rule has it.
//!
//! Behavior reference: sys/netpfil/pf/pf_ioctl.c (`tagname2tag`,
//! `tag_unref`).

use alloc::collections::BTreeMap;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;

use abi::errno::Errno;

/// `TAGID_MAX`.
const MOST: u16 = 50_000;

/// A tag that something has.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Tag(pub(crate) u16);

/// By name.
#[derive(Debug, Default)]
pub(crate) struct Tags(BTreeMap<Vec<u8>, Weak<Tag>>);

impl Tags {
    /// The one named `name`.
    ///
    /// # Errors
    ///
    /// `EBUSY` if there are too many.
    pub(crate) fn get(&mut self, name: &[u8]) -> Result<Arc<Tag>, Errno> {
        if let Some(t) = self.0.get(name).and_then(Weak::upgrade) {
            return Ok(t);
        }
        self.0.retain(|_, t| t.strong_count() != 0);
        // The least there is not.
        let mut used = alloc::vec![false; self.0.len() + 2];
        for t in self.0.values().filter_map(Weak::upgrade) {
            if let Some(u) = used.get_mut(usize::from(t.0)) {
                *u = true;
            }
        }
        let n = used.iter().skip(1).take_while(|u| **u).count() + 1;
        let n = u16::try_from(n).ok().filter(|n| *n <= MOST);
        let t = Arc::new(Tag(n.ok_or(Errno::EBUSY)?));
        self.0.insert(name.to_vec(), Arc::downgrade(&t));
        Ok(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_keeps_its_number_while_it_is_used() {
        let mut t = Tags::default();
        let a = t.get(b"a").unwrap();
        let b = t.get(b"b").unwrap();
        assert_eq!((a.0, b.0, t.get(b"a").unwrap().0), (1, 2, 1));
        drop(a);
        assert_eq!(t.get(b"c").unwrap().0, 1);
        assert_eq!(t.get(b"b").unwrap().0, 2);
        assert_eq!(t.get(b"a").unwrap().0, 1);
    }
}
