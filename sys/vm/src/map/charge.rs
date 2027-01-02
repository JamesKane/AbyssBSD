// SPDX-License-Identifier: BSD-2-Clause
//! Where a mapping's swap reservation is kept once it has left the entry: what FreeBSD's
//! anonymous object is to `swap_reserve`.
//!
//! FreeBSD charges an entry while it has no object of its own (`entry->cred`), and the object
//! from then on (`object->cred`, for `object->size` pages): when the entry is first touched,
//! when it is clipped, when a write copies it. The object's charge goes back when the object
//! goes, or as far as its last pages are unmapped while one mapping is all it has; so a hole
//! punched in a mapping gives nothing back, and shared memory stays paid for until its last
//! mapper is gone. An [`Anon`] stands for such an object: its size, who paid, what holds it
//! (entries, and the objects that shadow it) and whether one mapping is all it ever had. It
//! follows FreeBSD's rules for when objects are made, shadowed, split and folded together,
//! whatever the objects that hold the pages here do.
//!
//! Behavior reference: sys/vm/vm_map.c (`vm_map_entry_charge_object`, `vm_map_entry_delete`,
//! `vm_map_copy_swap_object`, `vmspace_fork`), sys/vm/vm_object.c (`vm_object_coalesce`,
//! `vm_object_shadow`, `vm_object_split`), sys/vm/swap_pager.c (`swap_pager_dealloc`).

use alloc::sync::Arc;
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use sync::SpinLock;

use super::Account;

/// FreeBSD's anonymous object, as far as the reservation goes.
pub(super) struct Anon {
    /// Who paid for `size` pages (`object->cred`), if anyone.
    account: SpinLock<Option<&'static dyn Account>>,
    /// `object->size`, in pages.
    size: AtomicU64,
    /// `OBJ_ONEMAPPING`.
    one_mapping: AtomicBool,
    /// How many of its holders are objects that shadow it (`shadow_count`).
    shadows: AtomicUsize,
    /// Its one holder is an object that shadows it, which has taken it in (`vm_object_collapse`):
    /// its charge is given back, and it only waits to be stepped over.
    folded: AtomicBool,
    /// The chain below it ends in a file's object, which is never taken in.
    over_file: AtomicBool,
    /// The anonymous object it shadows; none under a file's copy.
    backing: SpinLock<Option<Arc<Anon>>>,
}

fn same(a: Option<&'static dyn Account>, b: Option<&'static dyn Account>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => core::ptr::addr_eq(a, b),
        _ => false,
    }
}

impl Anon {
    /// An object of `size` pages that `account` has paid for (`vm_object_allocate_anon`).
    pub(super) fn new(size: u64, account: Option<&'static dyn Account>) -> Arc<Self> {
        Arc::new(Self {
            account: SpinLock::new(account),
            size: AtomicU64::new(size),
            one_mapping: AtomicBool::new(true),
            shadows: AtomicUsize::new(0),
            folded: AtomicBool::new(false),
            over_file: AtomicBool::new(false),
            backing: SpinLock::new(None),
        })
    }

    /// An object of `size` pages over `backing` (none: a file's object), which `account` has
    /// paid for (`vm_object_shadow`).
    pub(super) fn over(
        backing: Option<Arc<Self>>,
        size: u64,
        account: Option<&'static dyn Account>,
    ) -> Arc<Self> {
        let over_file = backing.is_none();
        if let Some(b) = &backing {
            b.shadows.fetch_add(1, Ordering::Relaxed);
            // What is copied from has more than one mapping (`vm_object_shadow`).
            b.set_shared();
        }
        Arc::new(Self {
            account: SpinLock::new(account),
            size: AtomicU64::new(size),
            one_mapping: AtomicBool::new(true),
            shadows: AtomicUsize::new(0),
            folded: AtomicBool::new(false),
            over_file: AtomicBool::new(over_file),
            backing: SpinLock::new(backing),
        })
    }

    /// The part of `this` an entry of `size` pages maps, as an object of its own that
    /// `account` has paid for, over what `this` is over (`vm_object_split`).
    pub(super) fn split(
        this: &Arc<Self>,
        size: u64,
        account: Option<&'static dyn Account>,
    ) -> Arc<Self> {
        Self::skip_folded(this);
        let backing = this.backing.lock().clone();
        if let Some(b) = &backing {
            b.shadows.fetch_add(1, Ordering::Relaxed);
        }
        Arc::new(Self {
            account: SpinLock::new(account),
            size: AtomicU64::new(size),
            one_mapping: AtomicBool::new(true),
            shadows: AtomicUsize::new(0),
            folded: AtomicBool::new(false),
            over_file: AtomicBool::new(this.over_file.load(Ordering::Relaxed)),
            backing: SpinLock::new(backing),
        })
    }

    pub(super) fn size(&self) -> u64 {
        self.size.load(Ordering::Relaxed)
    }

    pub(super) fn account(&self) -> Option<&'static dyn Account> {
        *self.account.lock()
    }

    /// Whether `who` paid, or nobody did and `who` is nobody.
    pub(super) fn paid_by(&self, who: Option<&'static dyn Account>) -> bool {
        same(self.account(), who)
    }

    /// Names who paid for the object's pages; the caller has reserved them.
    pub(super) fn set_account(&self, account: Option<&'static dyn Account>) {
        *self.account.lock() = account;
    }

    pub(super) fn one_mapping(&self) -> bool {
        self.one_mapping.load(Ordering::Relaxed)
    }

    pub(super) fn set_shared(&self) {
        self.one_mapping.store(false, Ordering::Relaxed);
    }

    /// Entries and shadows holding `this` (`ref_count`).
    pub(super) fn holders(this: &Arc<Self>) -> usize {
        Arc::strong_count(this)
    }

    /// Steps over what `this` has taken in, so that no chain of such grows.
    pub(super) fn skip_folded(this: &Arc<Self>) {
        loop {
            let below = {
                let mut backing = this.backing.lock();
                match &*backing {
                    Some(b) if b.folded.load(Ordering::Relaxed) => {
                        let next = b.backing.lock().clone();
                        if b.over_file.load(Ordering::Relaxed) {
                            this.over_file.store(true, Ordering::Relaxed);
                        }
                        if let Some(n) = &next {
                            n.shadows.fetch_add(1, Ordering::Relaxed);
                        }
                        core::mem::replace(&mut *backing, next)
                    }
                    _ => return,
                }
            };
            // Its count of `this` as a shadow goes with it.
            if let Some(b) = below {
                Self::put(b);
            }
        }
    }

    /// Whether it still shadows anything (`backing_object != NULL` after a collapse).
    fn shadows_something(this: &Arc<Self>) -> bool {
        Self::skip_folded(this);
        this.over_file.load(Ordering::Relaxed) || this.backing.lock().is_some()
    }

    /// An entry of `prev_pages` pages at page `prev_off` of `this` is followed by a new
    /// mapping of `next_pages`: whether the object takes that in too
    /// (`vm_object_coalesce`). `charged` says the caller has reserved the new pages
    /// (`OBJCO_CHARGED`).
    pub(super) fn coalesce(
        this: &Arc<Self>,
        prev_off: u64,
        prev_pages: u64,
        next_pages: u64,
        charged: bool,
    ) -> bool {
        if Self::shadows_something(this) {
            return false;
        }
        let next_index = prev_off + prev_pages;
        let size = this.size();
        if Self::holders(this) > 1 && size != next_index && !this.one_mapping() {
            return false;
        }
        let next_end = next_index + next_pages;
        if let Some(a) = this.account() {
            if next_end > size {
                if !charged {
                    if !a.reserve(next_end - size) {
                        return false;
                    }
                } else if size > next_index {
                    // The object had paid for the first of them already.
                    a.release(size - next_index);
                }
            } else if charged {
                a.release(next_pages);
            }
        }
        if next_end > size {
            this.size.store(next_end, Ordering::Relaxed);
        }
        true
    }

    /// An entry over pages `[start, end)` of the object is unmapped, and other holders stay:
    /// if one mapping is all the object has and these are its last pages, it ends where they
    /// began and gives back what it paid for them (`vm_map_entry_delete`).
    pub(super) fn unmapped(&self, start: u64, end: u64) {
        if !self.one_mapping() {
            return;
        }
        let size = self.size();
        if end >= size && start < size {
            self.size.store(start, Ordering::Relaxed);
            if let Some(a) = self.account() {
                a.release(size - start);
            }
        }
    }

    /// Lets go of `this`. The last holder's going ends the object, which gives back what it
    /// paid (`swap_pager_dealloc`); when the one holder left is an object that shadows it,
    /// that one takes it in, which does the same (`vm_object_deallocate`'s collapse).
    pub(super) fn put(mut this: Arc<Self>) {
        loop {
            match Arc::try_unwrap(this) {
                Ok(dead) => {
                    let below = dead.backing.lock().take();
                    drop(dead);
                    let Some(b) = below else {
                        return;
                    };
                    b.shadows.fetch_sub(1, Ordering::Relaxed);
                    this = b;
                }
                Err(held) => {
                    // Ours is one of two: the other is a shadow, which nothing else can
                    // reach the object through once ours is gone.
                    if Arc::strong_count(&held) == 2 {
                        match held.shadows.load(Ordering::Relaxed) {
                            // One mapping is all it has again.
                            0 => held.one_mapping.store(true, Ordering::Relaxed),
                            1 => held.fold(),
                            _ => {}
                        }
                    }
                    return;
                }
            }
        }
    }

    fn fold(&self) {
        if !self.folded.swap(true, Ordering::Relaxed) {
            self.pay_back();
        }
    }

    fn pay_back(&self) {
        if let Some(a) = self.account.lock().take() {
            a.release(self.size());
        }
    }
}

impl Drop for Anon {
    fn drop(&mut self) {
        self.pay_back();
        // What it shadows, if `put` has not taken it, loses a shadow.
        if let Some(b) = self.backing.get_mut().take() {
            b.shadows.fetch_sub(1, Ordering::Relaxed);
        }
    }
}
