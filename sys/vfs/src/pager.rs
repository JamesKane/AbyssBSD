// SPDX-License-Identifier: BSD-2-Clause
//! A pager a file system in a module can take back (docs/storage/vfs.md §16, K5).
//!
//! A mapping keeps its object, and the object its pager, past the file's vnode, its mount, and
//! the module whose code the pager is. FreeBSD's `vgone` ends the vnode's object at reclaim
//! (`vnode_destroy_vobject`) after writing its pages back (`vinvalbuf(V_SAVE)`); what still maps
//! it finds plain memory: what was resident has gone, everything reads zero, stores stay, no
//! signal (`tests/corpus/zfs/z2/doomed/`). [`Detachable`], kernel code, stands between the
//! object and the module's pager: the file system makes its object through it, and at
//! reclaim writes the pages back, calls [`Detachable::detach`], which waits out the calls
//! under way and hands the pager back, so its drop runs while the module is still loaded, and
//! gives up the clean pages (`OBJPR_CLEANONLY`). From then on it fills zeros and fails every
//! write-back, as FreeBSD's dead pager answers `VM_PAGER_AGAIN`: a page dirty then stays dirty,
//! resident and mapped.

use alloc::sync::Arc;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use sched::{Sleepable, WaitQueue};
use sync::PreemptLock;
use vm::object::{Object, PageIndex, Pager, PagerError};

/// A module's pager, until it is detached.
pub struct Detachable {
    inner: PreemptLock<Option<Arc<dyn Pager>>>,
    /// The size in pages when detached: the object keeps its length.
    size: AtomicU64,
    /// Asked once: the object tracks dirty pages by it for good.
    writes_back: bool,
    detached: AtomicBool,
    drained: WaitQueue,
}

impl core::fmt::Debug for Detachable {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Detachable")
            .field("detached", &self.detached.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

/// A call's hold on the pager; the last one after a detach wakes it.
struct Lent<'a> {
    pager: Option<Arc<dyn Pager>>,
    of: &'a Detachable,
}

impl Drop for Lent<'_> {
    fn drop(&mut self) {
        drop(self.pager.take());
        if self.of.detached.load(Ordering::SeqCst) {
            self.of.drained.wake_all();
        }
    }
}

impl Detachable {
    /// An object of `pager`'s pages, through a `Detachable` to take it back by. Made here, in
    /// the kernel, so the object's view of its pager (the trait's table) is the kernel's, not
    /// the module's.
    #[must_use]
    pub fn with_object(
        ops: &'static dyn vm::object::PageOps,
        pager: Arc<dyn Pager>,
    ) -> (Arc<Object>, Arc<Self>) {
        let d = Self::new(pager);
        (Object::with_pager(ops, Arc::clone(&d) as Arc<dyn Pager>), d)
    }

    fn new(pager: Arc<dyn Pager>) -> Arc<Self> {
        let writes_back = pager.writes_back();
        Arc::new(Self {
            inner: PreemptLock::new(Some(pager)),
            size: AtomicU64::new(0),
            writes_back,
            detached: AtomicBool::new(false),
            drained: WaitQueue::new(),
        })
    }

    fn lend(&self) -> Option<Lent<'_>> {
        let pager = self.inner.lock().clone()?;
        Some(Lent {
            pager: Some(pager),
            of: self,
        })
    }

    /// Takes the pager back once no call is inside it; `None` if it was already. The caller
    /// writes the object's pages back first, and drops what it gets.
    pub fn detach(&self, s: &Sleepable) -> Option<Arc<dyn Pager>> {
        let p = {
            let mut inner = self.inner.lock();
            let p = inner.take()?;
            self.size.store(p.size(), Ordering::SeqCst);
            p
        };
        self.detached.store(true, Ordering::SeqCst);
        self.drained.wait_until(s, || Arc::strong_count(&p) == 1);
        Some(p)
    }
}

impl Pager for Detachable {
    fn gone(&self) -> bool {
        self.detached.load(Ordering::SeqCst)
    }

    fn size(&self) -> PageIndex {
        // Under the object's spin lock: the pager's own `size` takes no lock either.
        match &*self.inner.lock() {
            Some(p) => p.size(),
            None => self.size.load(Ordering::SeqCst),
        }
    }

    /// Moved for good by the detach, so a fill that began before it is read again: zeros.
    fn stamp(&self) -> u64 {
        self.inner.lock().as_ref().map_or(u64::MAX, |p| p.stamp())
    }

    fn fill(&self, index: PageIndex, page: &mut [u8]) -> Result<(), PagerError> {
        match self.lend() {
            Some(l) => l.pager.as_ref().map_or(Ok(()), |p| p.fill(index, page)),
            None => {
                page.fill(0);
                Ok(())
            }
        }
    }

    fn max_run(&self) -> PageIndex {
        self.lend()
            .and_then(|l| l.pager.as_ref().map(|p| p.max_run()))
            .unwrap_or(1)
    }

    fn fill_run(&self, index: PageIndex, buf: &mut [u8]) -> Result<(), PagerError> {
        match self.lend() {
            Some(l) => l.pager.as_ref().map_or(Ok(()), |p| p.fill_run(index, buf)),
            None => {
                buf.fill(0);
                Ok(())
            }
        }
    }

    fn block_pages(&self) -> PageIndex {
        self.lend()
            .and_then(|l| l.pager.as_ref().map(|p| p.block_pages()))
            .unwrap_or(1)
    }

    fn writes_back(&self) -> bool {
        self.writes_back
    }

    fn is_behind(&self) -> bool {
        self.lend()
            .is_some_and(|l| l.pager.as_ref().is_some_and(|p| p.is_behind()))
    }

    fn write_back(&self, index: PageIndex, page: &[u8]) -> Result<(), PagerError> {
        match self.lend() {
            Some(l) => l
                .pager
                .as_ref()
                .map_or(Err(PagerError), |p| p.write_back(index, page)),
            None => Err(PagerError),
        }
    }

    fn write_back_run(&self, index: PageIndex, buf: &[u8]) -> Result<(), PagerError> {
        match self.lend() {
            Some(l) => l
                .pager
                .as_ref()
                .map_or(Err(PagerError), |p| p.write_back_run(index, buf)),
            None => Err(PagerError),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pager that answers with numbers of its own.
    struct Numbered;

    impl Pager for Numbered {
        fn size(&self) -> PageIndex {
            3
        }
        fn stamp(&self) -> u64 {
            7
        }
        fn fill(&self, _index: PageIndex, page: &mut [u8]) -> Result<(), PagerError> {
            page.fill(1);
            Ok(())
        }
    }

    /// Without it a fill cannot tell that the file changed while it read (`Pager::stamp`).
    #[test]
    fn the_stamp_is_the_pagers_until_it_is_detached() {
        let d = Detachable::new(Arc::new(Numbered));
        assert_eq!((d.stamp(), d.size()), (7, 3));
        *d.inner.lock() = None;
        assert_ne!(d.stamp(), 7);
    }
}
