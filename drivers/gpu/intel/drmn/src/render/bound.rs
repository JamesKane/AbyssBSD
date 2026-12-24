// SPDX-License-Identifier: BSD-2-Clause
//! Programs' buffers in an address space: where each is, and which jobs may
//! still use it. A buffer is at one address of a space at most.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::sync::Arc;
use alloc::vec::Vec;

use abi::errno::Errno;
use drm::Fence;
use drm::gem::Gem;
use i915::checker::Checked;
use i915::context::Words;
use i915::gtt::PAGE;
use i915::space::{Access, END};
use sched::Sleepable;

use crate::engines::{AddressSpace, Gt, JobFence, PAGE_WORDS, Pages};

/// The last job of each context that uses something: earlier ones end before.
#[derive(Debug, Default)]
pub(crate) struct Users(Vec<(u32, Arc<JobFence>)>);

impl Users {
    fn add(&mut self, context: u32, job: &Arc<JobFence>) {
        self.0.retain(|(c, f)| *c != context && !f.signaled());
        self.0.push((context, Arc::clone(job)));
    }

    fn is_empty(&self) -> bool {
        self.0.iter().all(|(_, f)| f.signaled())
    }

    fn wait(&self, s: &Sleepable) -> Result<(), Errno> {
        for (_, f) in &self.0 {
            while !f.signaled() {
                f.wait_interruptible(s, 1_000_000_000)
                    .map_err(|_| Errno::EINTR)?;
            }
        }
        Ok(())
    }
}

/// What can be in a space for a job.
#[derive(Clone, Debug)]
pub(crate) enum Thing {
    Buffer(Arc<Gem>),
    /// The driver's copy of a batch, which the engines can not write.
    Copy(Arc<Pages>),
}

impl Thing {
    fn key(&self) -> usize {
        match self {
            Self::Buffer(gem) => key(gem),
            Self::Copy(pages) => Arc::as_ptr(pages) as usize,
        }
    }

    fn bytes(&self) -> u64 {
        match self {
            Self::Buffer(gem) => gem.size(),
            Self::Copy(pages) => pages.words() as u64 * 4,
        }
    }

    fn frames(&self) -> Result<Vec<u64>, Errno> {
        match self {
            Self::Buffer(gem) => gem.phys_pages(),
            Self::Copy(pages) => Ok(pages.addresses()),
        }
    }
}

#[derive(Debug)]
struct Binding {
    thing: Thing,
    bytes: u64,
    cached: bool,
    users: Users,
}

/// What is where.
#[derive(Debug, Default)]
pub(crate) struct Bound {
    at: BTreeMap<u64, Binding>,
    /// A buffer's address, by the buffer's own.
    of: BTreeMap<usize, u64>,
    /// Of the space.
    users: Users,
    /// Copies of batches, for other batches once their jobs are done.
    copies: Vec<Arc<Pages>>,
}

/// Where a program would have a buffer.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Wish {
    /// There and nowhere else.
    pub(crate) address: Option<u64>,
    /// There if nothing else is.
    pub(crate) hint: Option<u64>,
    /// With the room it is to have after it.
    pub(crate) bytes: u64,
    /// A power of two, or 0.
    pub(crate) alignment: u64,
    /// The first address it may have.
    pub(crate) first: u64,
    /// The end of what it may use.
    pub(crate) end: u64,
    /// Whether the engines use it through the cache.
    pub(crate) cached: bool,
}

/// Programs that do not say so expect addresses of 32 bits; the last page is
/// left out, as some of the engine's prefetching runs over the end.
pub(crate) const LOW_END: u64 = (1 << 32) - PAGE;

fn key(gem: &Arc<Gem>) -> usize {
    Arc::as_ptr(gem) as usize
}

impl Wish {
    fn allows(&self, at: u64) -> bool {
        self.address.is_none_or(|a| a == at)
            && at & self.alignment.saturating_sub(1) == 0
            && at >= self.first
            && at.checked_add(self.bytes).is_some_and(|e| e <= self.end)
    }

    /// The lowest place between what is there, `(address, bytes)` in order.
    fn gap(&self, there: impl Iterator<Item = (u64, u64)>) -> Option<u64> {
        let align = self.alignment.max(PAGE);
        // The first page is only for who asks for it.
        let mut at = self.first.max(PAGE).checked_next_multiple_of(align)?;
        for (start, bytes) in there {
            if at.checked_add(self.bytes)? <= start {
                break;
            }
            at = at.max((start + bytes).checked_next_multiple_of(align)?);
        }
        self.allows(at).then_some(at)
    }
}

impl Bound {
    /// The addresses of what reaches into so many bytes from `start` on.
    fn within(&self, start: u64, bytes: u64) -> Vec<u64> {
        let before = self.at.range(..start).next_back();
        let before = before.filter(|(a, b)| *a + b.bytes > start);
        let inside = self.at.range(start..start + bytes);
        before.into_iter().chain(inside).map(|(a, _)| *a).collect()
    }

    /// Whether a job may still use it.
    fn is_used(&self, thing: &Thing) -> bool {
        let there = self.of.get(&thing.key()).and_then(|at| self.at.get(at));
        there.is_some_and(|b| !b.users.is_empty())
    }

    /// A job uses the buffers at `places`.
    pub(crate) fn used(&mut self, places: &[u64], context: u32, job: &Arc<JobFence>) {
        for a in places {
            if let Some(b) = self.at.get_mut(a) {
                b.users.add(context, job);
            }
        }
        self.users.add(context, job);
    }
}

impl AddressSpace {
    /// Takes out what is at `address`, which no job uses any more. The caller
    /// drops it once the engines have forgotten the address.
    fn take_out(&self, s: &Sleepable, b: &mut Bound, address: u64) -> Option<Thing> {
        let old = b.at.remove(&address)?;
        b.of.remove(&old.thing.key());
        self.unmap(s, address, old.thing.bytes());
        Some(old.thing)
    }

    /// Takes out all of `addresses`, once their jobs are done.
    ///
    /// # Errors
    ///
    /// `EINTR` for a signal; some may still be there.
    fn evict(&self, s: &Sleepable, gt: &Gt, b: &mut Bound, addresses: &[u64]) -> Result<(), Errno> {
        let mut gone = Vec::new();
        let mut done = Ok(());
        for a in addresses {
            if let Some(b) = b.at.get(a) {
                done = b.users.wait(s);
            }
            if done.is_err() {
                break;
            }
            gone.extend(self.take_out(s, b, *a));
        }
        if !gone.is_empty() && !b.users.is_empty() {
            gt.forget_translations();
        }
        done
    }

    /// Has `thing` in the space as `wish` says; `taken` is what the same job has
    /// placed already, which stays. Its address.
    ///
    /// # Errors
    ///
    /// `EINVAL` for what no space can do, `ENOSPC` when it is full of the
    /// job's own buffers, `ENOMEM`.
    pub(crate) fn place(
        &self,
        s: &Sleepable,
        gt: &Gt,
        b: &mut Bound,
        thing: &Thing,
        wish: &Wish,
        taken: &mut BTreeSet<u64>,
    ) -> Result<u64, Errno> {
        let cached = wish.cached;
        let now = b.of.get(&thing.key()).copied();
        if let Some(at) = now {
            if let Some(there) = b.at.get_mut(&at)
                && wish.allows(at)
                && there.bytes >= wish.bytes
            {
                if there.cached != cached {
                    self.map_thing(s, at, thing, cached)?;
                    there.cached = cached;
                }
                taken.insert(at);
                return Ok(at);
            }
            if taken.contains(&at) {
                return Err(Errno::EINVAL);
            }
            self.evict(s, gt, b, &[at])?;
        }
        let at = if let Some(at) = wish.address {
            if !wish.allows(at) {
                return Err(Errno::EINVAL);
            }
            at
        } else if let Some(at) = wish
            .hint
            .filter(|at| wish.allows(*at) && b.within(*at, wish.bytes).is_empty())
        {
            at
        } else {
            let there = |b: &Bound| wish.gap(b.at.iter().map(|(a, b)| (*a, b.bytes)));
            match there(b) {
                Some(at) => at,
                None => {
                    let others = b.at.keys().filter(|a| !taken.contains(a));
                    let others: Vec<u64> = others.copied().collect();
                    self.evict(s, gt, b, &others)?;
                    there(b).ok_or(Errno::ENOSPC)?
                }
            }
        };
        let others = b.within(at, wish.bytes);
        if others.iter().any(|a| taken.contains(a)) {
            return Err(Errno::ENOSPC);
        }
        self.evict(s, gt, b, &others)?;
        self.map_thing(s, at, thing, cached)?;
        let binding = Binding {
            thing: thing.clone(),
            bytes: wish.bytes,
            cached,
            users: Users::default(),
        };
        b.at.insert(at, binding);
        b.of.insert(thing.key(), at);
        taken.insert(at);
        Ok(at)
    }

    fn map_thing(&self, s: &Sleepable, at: u64, t: &Thing, cached: bool) -> Result<(), Errno> {
        let access = Access {
            writable: matches!(t, Thing::Buffer(_)),
            cached,
        };
        self.map_frames(s, at, &t.frames()?, access)
    }

    /// Puts a copy of a checked batch into the space, for one job. Its address.
    ///
    /// # Errors
    ///
    /// As [`AddressSpace::place`].
    pub(crate) fn place_copy(
        &self,
        s: &Sleepable,
        gt: &Gt,
        b: &mut Bound,
        batch: Checked,
        taken: &mut BTreeSet<u64>,
    ) -> Result<u64, Errno> {
        /// More are not kept than the jobs under way need.
        const KEPT: usize = 8;
        let count = batch.bytes().div_ceil(4 * PAGE_WORDS);
        let idle = |c: &Arc<Pages>| !b.is_used(&Thing::Copy(Arc::clone(c)));
        let fits = |c: &Arc<Pages>| c.words() >= count * PAGE_WORDS;
        let found = b.copies.iter().position(|c| fits(c) && idle(c));
        let pages = if let Some(n) = found {
            b.copies.swap_remove(n)
        } else {
            // Not waited for: a job may wait for the very one that is being made.
            while b.copies.len() >= KEPT
                && let Some(n) = b
                    .copies
                    .iter()
                    .position(|c| !b.is_used(&Thing::Copy(Arc::clone(c))))
            {
                let old = Thing::Copy(b.copies.swap_remove(n));
                if let Some(at) = b.of.get(&old.key()).copied() {
                    self.evict(s, gt, b, &[at])?;
                }
            }
            Arc::new(self.pages(count)?)
        };
        b.copies.push(Arc::clone(&pages));
        let wish = Wish {
            address: None,
            hint: None,
            bytes: pages.words() as u64 * 4,
            alignment: 0,
            first: PAGE,
            end: END,
            cached: true,
        };
        let at = self.place(s, gt, b, &Thing::Copy(Arc::clone(&pages)), &wish, taken)?;
        for (n, w) in batch.settle(canonical(at)).into_iter().enumerate() {
            pages.put(n, w);
        }
        Ok(at)
    }

    /// `gem` is not wanted in the space any more.
    pub(crate) fn throw_away(&self, gem: &Arc<Gem>) {
        self.trash.lock().push(Arc::clone(gem));
    }

    /// Takes out what was thrown away and no job uses. Whether that was all.
    /// It never waits: a job that has the space may wait for the caller.
    pub(crate) fn reap(&self, s: &Sleepable, gt: &Gt) -> bool {
        let Some(mut b) = self.bound.try_lock() else {
            return false;
        };
        let b = &mut *b;
        let trash = core::mem::take(&mut *self.trash.lock());
        let mut gone = Vec::new();
        let mut all = true;
        for gem in trash {
            let Some(at) = b.of.get(&key(&gem)).copied() else {
                continue;
            };
            if b.at.get(&at).is_some_and(|b| b.users.is_empty()) {
                gone.extend(self.take_out(s, b, at));
            } else {
                self.trash.lock().push(gem);
                all = false;
            }
        }
        if !gone.is_empty() && !b.users.is_empty() {
            gt.forget_translations();
        }
        all
    }
}

/// `address` as the hardware writes it: its highest bit goes on to the top.
pub(crate) const fn canonical(address: u64) -> u64 {
    ((address << 16).cast_signed() >> 16).cast_unsigned()
}

/// The address below [`END`] that `address` names, if it is written as the
/// hardware does and is a page's.
pub(crate) fn plain(address: u64) -> Option<u64> {
    let at = address & (END - 1);
    (canonical(at) == address && at.is_multiple_of(PAGE)).then_some(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WISH: Wish = Wish {
        address: None,
        hint: None,
        bytes: 2 * PAGE,
        alignment: 0,
        first: 0x1_0000,
        end: LOW_END,
        cached: true,
    };

    #[test]
    fn finds_gaps() {
        let there = [
            (0x1000, 0x1000),
            (0x1_0000, 0x1000),
            (0x1_2000, 0x1000),
            (0x2_0000, 0x1000),
        ];
        let gap = |w: Wish| w.gap(there.into_iter());
        assert_eq!(gap(WISH), Some(0x1_3000));
        assert_eq!(
            gap(Wish {
                bytes: PAGE,
                ..WISH
            }),
            Some(0x1_1000)
        );
        let aligned = Wish {
            alignment: 0x1_0000,
            ..WISH
        };
        assert_eq!(gap(aligned), Some(0x3_0000));
        let short = Wish {
            end: 0x2_0000,
            bytes: 0x1_0000,
            ..WISH
        };
        assert_eq!(gap(short), None);
        assert_eq!(WISH.gap([].into_iter()), Some(0x1_0000));
    }

    #[test]
    fn a_place_that_will_do() {
        assert!(WISH.allows(0x1_0000));
        assert!(!WISH.allows(0xf000));
        assert!(!WISH.allows(LOW_END - PAGE));
        assert!(!WISH.allows(u64::MAX - PAGE + 1));
        let there = Wish {
            address: Some(0x5_0000),
            ..WISH
        };
        assert!(there.allows(0x5_0000) && !there.allows(0x1_0000));
    }

    #[test]
    fn addresses_of_48_bits() {
        assert_eq!(plain(0x7fff_ffff_f000), Some(0x7fff_ffff_f000));
        assert_eq!(plain(0xffff_8000_0000_0000), Some(0x8000_0000_0000));
        assert_eq!(plain(0x8000_0000_0000), None);
        assert_eq!(plain(0x1008), None);
        assert_eq!(canonical(0x8000_0000_1000), 0xffff_8000_0000_1000);
    }
}
