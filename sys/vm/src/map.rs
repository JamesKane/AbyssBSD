// SPDX-License-Identifier: BSD-2-Clause
//! Address-space maps: which ranges of a process's address space are
//! mapped, to what, with which rights (`vm_map`).
//!
//! A [`VmMap`] is an ordered set of non-overlapping [`Entry`]s, each a
//! page-aligned range backed by an [`Object`] at a page offset. Anonymous
//! entries get their object at the first fault. Operations that cover
//! part of an entry first *clip* it in two at the boundary, so every
//! operation works on whole entries.
//!
//! The map holds no lock and touches no page tables: the kernel wraps it
//! in its address-space lock and applies to the page tables what each
//! operation reports (ranges to unmap, to write-protect, to downgrade).
//!
//! Behavior reference: sys/vm/vm_map.c (entries, clipping, `fork`
//! inheritance, `vm_map_find` first fit).

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt;
use core::ops::Range;

use crate::object::{Held, Object, PageIndex, PageOps};
use crate::{PAGE_SIZE, VirtAddr};
use charge::Anon;
use entries::Entries;

/// Access rights, with FreeBSD's `PROT_*` values.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Prot(u8);

impl Prot {
    pub const NONE: Self = Self(0);
    pub const READ: Self = Self(1);
    pub const WRITE: Self = Self(2);
    pub const EXEC: Self = Self(4);
    pub const RW: Self = Self(3);
    pub const ALL: Self = Self(7);

    /// The rights in `PROT_*` bits, if they are only those.
    #[must_use]
    pub fn from_bits(bits: u32) -> Option<Self> {
        u8::try_from(bits).ok().filter(|b| b & !7 == 0).map(Self)
    }

    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0 as u32
    }

    /// Whether every right in `other` is in `self`.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[must_use]
    pub const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }
}

impl fmt::Debug for Prot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let c = |bit: Self, ch| if self.contains(bit) { ch } else { '-' };
        write!(
            f,
            "{}{}{}",
            c(Self::READ, 'r'),
            c(Self::WRITE, 'w'),
            c(Self::EXEC, 'x')
        )
    }
}

/// What a child gets of an entry at `fork` (`minherit(2)`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Inherit {
    /// The same memory, shared (`MAP_SHARED`).
    Share,
    /// A copy-on-write copy (private mappings, the default).
    Copy,
    /// Nothing: the range is unmapped in the child.
    None,
    /// Fresh zero-filled memory.
    Zero,
}

/// What an entry is, beyond the memory it maps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Memory.
    Normal,
    /// A reserved range nothing may access (`MAP_GUARD`), which
    /// `mprotect` passes over.
    Guard,
    /// Part of a stack that grows down (`MAP_ENTRY_GROWS_DOWN`).
    Stack,
    /// The room below a stack it grows into (`MAP_ENTRY_STACK_GAP`): an
    /// access there grows the stack down to it, never into the bottom
    /// `guard` bytes; the new part gets `prot` and `max_prot`.
    StackGap {
        guard: u64,
        prot: Prot,
        max_prot: Prot,
    },
}

/// What a mapping keeps for as long as it lasts: a file's mapping keeps
/// the file in use, so an unlinked file's data and inode stay until the
/// last mapping goes (FreeBSD's vnode object holds a use of its vnode
/// while it is referenced, `vm_object_reference` and
/// `vm_object_deallocate_vnode`).
pub type Keep = Arc<dyn core::any::Any + Send + Sync>;

/// What a mapping's swap reservation is charged to (`swap_reserve_by_cred`): the user who
/// mapped it, and the system as a whole. `reserve` may refuse; `release` gives back exactly
/// what `reserve` took. An account is never freed, so that a mapping names it without a count.
pub trait Account: Send + Sync {
    /// Reserves `pages` of swap, or says no (`vm.overcommit`, `RLIMIT_SWAP`).
    fn reserve(&self, pages: u64) -> bool;
    /// Gives back `pages` reserved.
    fn release(&self, pages: u64);
    /// Reserves `pages` whatever the limits say (`swap_reserve_force`): for what is in use
    /// already and cannot be refused any more.
    fn force(&self, pages: u64);
}

/// Names the account of the thread that is mapping, if any.
pub trait Charger: Sync {
    fn current(&self) -> Option<&'static dyn Account>;
}

/// One mapped range.
#[derive(Clone)]
pub struct Entry {
    start: VirtAddr,
    end: VirtAddr,
    pub(crate) prot: Prot,
    max_prot: Prot,
    inherit: Inherit,
    /// The backing object; `None` for anonymous memory not yet touched.
    pub(crate) object: Option<Held>,
    /// The object page `start` maps.
    pub(crate) offset: PageIndex,
    /// The object is shared copy-on-write: the first write gives this
    /// entry a shadow of its own.
    pub(crate) needs_copy: bool,
    pub(crate) role: Role,
    /// Counted in its object's write mappings (`MAP_ENTRY_WRITECNT`).
    writecnt: bool,
    /// A private view of an object it copies from when written
    /// (`MAP_ENTRY_COW`): a private file mapping, or an entry `fork`
    /// copied.
    cow: bool,
    /// Kept while mapped; every piece and every `fork`'s copy keeps it.
    keep: Option<Keep>,
    /// Who paid for the swap its private writable memory may need (the pages of the entry),
    /// and gets it back when the entry goes (`entry->cred`): while the memory has no object
    /// of its own, which pays from then on.
    charge: Option<&'static dyn Account>,
    /// What FreeBSD's anonymous object would be here, which holds the reservation once the
    /// entry was touched, clipped or copied ([`charge`]).
    anon: Option<Arc<Anon>>,
    /// The page of `anon` that `start` maps.
    anon_off: u64,
}

impl Entry {
    /// Anonymous private memory over `range`.
    #[must_use]
    pub fn anonymous(range: Range<VirtAddr>, prot: Prot, max_prot: Prot) -> Self {
        Self {
            start: range.start,
            end: range.end,
            prot,
            max_prot,
            inherit: Inherit::Copy,
            object: None,
            offset: 0,
            needs_copy: false,
            role: Role::Normal,
            writecnt: false,
            cow: false,
            keep: None,
            charge: None,
            anon: None,
            anon_off: 0,
        }
    }

    /// A guard over `range` (`MAP_GUARD`): no access, ever.
    #[must_use]
    pub fn guard(range: Range<VirtAddr>) -> Self {
        Self {
            role: Role::Guard,
            ..Self::anonymous(range, Prot::NONE, Prot::NONE)
        }
    }

    /// A shared mapping of `object` from page `offset` on over `range`
    /// (`MAP_SHARED` of a file): writes go to the object's pages, which
    /// every mapping of it shares, and a `fork` shares it too.
    #[must_use]
    pub fn shared(
        range: Range<VirtAddr>,
        prot: Prot,
        max_prot: Prot,
        object: Arc<Object>,
        offset: PageIndex,
    ) -> Self {
        object.set_shared();
        Self {
            start: range.start,
            end: range.end,
            prot,
            max_prot,
            inherit: Inherit::Share,
            object: Some(Held::new(object)),
            offset,
            needs_copy: false,
            role: Role::Normal,
            writecnt: false,
            cow: false,
            keep: None,
            charge: None,
            anon: None,
            anon_off: 0,
        }
    }

    /// A private mapping of `object` from page `offset` on over `range`
    /// (a file's text or data): shared until written, then copied.
    #[must_use]
    pub fn private(
        range: Range<VirtAddr>,
        prot: Prot,
        max_prot: Prot,
        object: Arc<Object>,
        offset: PageIndex,
    ) -> Self {
        Self {
            start: range.start,
            end: range.end,
            prot,
            max_prot,
            inherit: Inherit::Copy,
            object: Some(Held::new(object)),
            offset,
            needs_copy: true,
            role: Role::Normal,
            writecnt: false,
            cow: true,
            keep: None,
            charge: None,
            anon: None,
            anon_off: 0,
        }
    }

    /// `self`, keeping `keep` while mapped.
    #[must_use]
    pub fn keeping(mut self, keep: Option<Keep>) -> Self {
        self.keep = keep;
        self
    }

    /// `self`, counted in its object's write mappings while mapped (a
    /// shared mapping that is or may become writable).
    #[must_use]
    pub const fn counting_writes(mut self) -> Self {
        self.writecnt = true;
        self
    }

    /// Whether it is counted among its object's write mappings
    /// ([`Self::counting_writes`]).
    #[must_use]
    pub const fn counts_writes(&self) -> bool {
        self.writecnt
    }

    /// `self`, inherited by a child as `inherit` says.
    #[must_use]
    pub const fn with_inherit(mut self, inherit: Inherit) -> Self {
        self.inherit = inherit;
        self
    }

    #[must_use]
    pub const fn start(&self) -> VirtAddr {
        self.start
    }

    #[must_use]
    pub const fn end(&self) -> VirtAddr {
        self.end
    }

    #[must_use]
    pub fn range(&self) -> Range<VirtAddr> {
        self.start..self.end
    }

    #[must_use]
    pub const fn prot(&self) -> Prot {
        self.prot
    }

    #[must_use]
    pub const fn max_prot(&self) -> Prot {
        self.max_prot
    }

    #[must_use]
    pub const fn inherit(&self) -> Inherit {
        self.inherit
    }

    #[must_use]
    pub const fn role(&self) -> Role {
        self.role
    }

    /// A private view that copies on write (`MAP_ENTRY_COW`).
    #[must_use]
    pub const fn is_cow(&self) -> bool {
        self.cow
    }

    /// Its object is still shared: the first write copies
    /// (`MAP_ENTRY_NEEDS_COPY`).
    #[must_use]
    pub const fn needs_copy(&self) -> bool {
        self.needs_copy
    }

    /// The object page its start maps.
    #[must_use]
    pub const fn offset(&self) -> PageIndex {
        self.offset
    }

    #[must_use]
    pub fn object(&self) -> Option<&Arc<Object>> {
        self.object.as_deref()
    }

    /// The object page index `va` (inside the entry) maps.
    #[must_use]
    pub const fn index_of(&self, va: VirtAddr) -> PageIndex {
        self.offset + (va.get() - self.start.get()) / PAGE_SIZE
    }

    const fn pages(&self) -> u64 {
        (self.end.get() - self.start.get()) / PAGE_SIZE
    }

    /// Splits off and returns the part from `at` on.
    fn split_at(&mut self, at: VirtAddr) -> Self {
        let mut right = self.clone();
        right.start = at;
        right.offset = self.index_of(at);
        if right.anon.is_some() {
            right.anon_off += (at.get() - self.start.get()) / PAGE_SIZE;
        }
        self.end = at;
        right
    }

    /// Whether the entry is to be paid for when it is mapped: writable memory with no object
    /// yet, or a private view of one (`vm_map_insert`). Memory that cannot be written yet
    /// costs nothing until `mprotect` lets it be.
    fn wants_charge(&self) -> bool {
        matches!(self.role, Role::Normal | Role::Stack)
            && self.prot.contains(Prot::WRITE)
            && (self.object.is_none() || self.needs_copy)
    }

    /// Whether FreeBSD would have no object here yet: memory nothing has touched or clipped.
    fn unbacked(&self) -> bool {
        self.object.is_none() && self.anon.is_none()
    }

    /// Whether the memory is paid for, by the entry or by its object (`ENTRY_CHARGED`).
    fn charged(&self) -> bool {
        self.charge.is_some()
            || (!self.needs_copy && self.anon.as_ref().is_some_and(|a| a.account().is_some()))
    }

    /// The memory gets its object, which takes over what the entry paid
    /// (`vm_map_entry_back`, and `vm_map_lookup`'s for a first fault).
    pub(crate) fn back(&mut self) {
        if self.unbacked() {
            self.anon = Some(Anon::new(self.pages(), self.charge.take()));
            self.anon_off = 0;
        }
    }

    /// Before the entry is clipped: its object is made, or takes over what the entry paid,
    /// and then pays for all of itself (`vm_map_entry_charge_object`).
    fn charge_object(&mut self) {
        if !matches!(self.role, Role::Normal | Role::Stack) {
            return;
        }
        if self.unbacked() {
            self.back();
        } else if !self.needs_copy
            && let Some(anon) = &self.anon
            && let Some(who) = self.charge.take()
        {
            if self.pages() < anon.size() {
                who.force(anon.size() - self.pages());
            }
            anon.set_account(Some(who));
        }
    }

    /// A write has given the copy-on-write entry memory of its own (`vm_map_lookup`): an
    /// object over the one it copied from, which takes over what the entry paid. If nothing
    /// else holds the one it copied from, that one is its own already, and what the entry
    /// paid for a copy goes back. An entry nobody paid for yet (a file's private mapping in a
    /// `fork`'s child) is paid for by `who` now.
    pub(crate) fn copied(&mut self, who: Option<&'static dyn Charger>) {
        let size = self.pages();
        if self.charge.is_none()
            && matches!(self.role, Role::Normal | Role::Stack)
            && let Some(w) = who.and_then(Charger::current)
        {
            w.force(size);
            self.charge = Some(w);
        }
        match self.anon.take() {
            Some(a)
                if {
                    Anon::skip_folded(&a);
                    Anon::holders(&a) == 1
                } =>
            {
                if let Some(w) = self.charge.take() {
                    w.release(size);
                }
                self.anon = Some(a);
            }
            below => {
                self.anon = Some(Anon::over(below, size, self.charge.take()));
                self.anon_off = 0;
            }
        }
    }

    /// Releases the pages of a removed entry that nothing else can reach, and what it paid;
    /// its object gives back its own as far as this was its end, or all if this was its last
    /// holder (`vm_map_entry_delete`).
    /// What it kept is returned, to let go of with the map unlocked.
    fn release(mut self) -> Option<Keep> {
        if let Some(a) = self.charge.take() {
            a.release(self.pages());
        }
        if let Some(anon) = self.anon.take() {
            if Anon::holders(&anon) != 1 {
                anon.unmapped(self.anon_off, self.anon_off + self.pages());
            }
            Anon::put(anon);
        }
        if self.writecnt
            && let Some(object) = &self.object
        {
            object.sub_writemappings(self.pages() * PAGE_SIZE);
        }
        if let Some(object) = &self.object
            && object.one_mapping()
        {
            let end = self.offset + self.pages();
            if Arc::strong_count(object) == 1 {
                object.free_last_range(self.offset, end);
            } else {
                object.free_range(self.offset, end);
            }
        }
        self.keep
    }
}

impl fmt::Debug for Entry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:#x}-{:#x} {:?}/{:?} {:?}{}",
            self.start.get(),
            self.end.get(),
            self.prot,
            self.max_prot,
            self.inherit,
            if self.needs_copy { " cow" } else { "" }
        )
    }
}

/// Why a map operation failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapError {
    /// An address or length is not page aligned, or the range is empty.
    Misaligned,
    /// The range is outside the map's bounds.
    OutOfRange,
    /// The range overlaps an existing entry.
    Overlap,
    /// No free range is large enough.
    NoSpace,
    /// Part of the range is not mapped.
    NotMapped,
    /// The rights asked exceed an entry's maximum.
    Protection,
    /// Swap cannot be reserved for the memory (`vm.overcommit`, `RLIMIT_SWAP`).
    NoReserve,
}

/// A process address space's map.
pub struct VmMap {
    entries: Entries,
    bounds: Range<VirtAddr>,
    pub(crate) pages: &'static dyn PageOps,
    /// The process's own stack, which `RLIMIT_STACK` bounds.
    stack: Option<ProcStack>,
    /// `RLIMIT_STACK`'s current value.
    stack_limit: u64,
    /// Bumped by each change to the entries (`vm_map`'s `timestamp`).
    stamp: u32,
    /// What removed entries kept. Letting go of a file may sleep and
    /// takes the file's lock, which comes before the map's, so whoever
    /// holds the map takes these ([`VmMap::take_dead`]) and drops them
    /// once it is unlocked (FreeBSD's `vm_map_entry_deallocate` and
    /// `vm_map_process_deferred`).
    dead: Vec<Keep>,
    /// Where swap reservations are charged.
    charger: Option<&'static dyn Charger>,
}

/// The process's main stack (FreeBSD's `vm_maxsaddr`, `vm_stacktop`, and
/// `vm_ssize`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcStack {
    /// The whole area, gap included.
    pub area: Range<VirtAddr>,
    /// How much of it is stack.
    pub size: u64,
}

/// How much a stack grows at a time (`sgrowsiz`).
pub const SGROWSIZ: u64 = 128 << 10;

/// What [`VmMap::fork`] produced.
#[derive(Debug)]
pub struct Forked {
    /// The child's map.
    pub child: VmMap,
    /// Ranges of the parent that just became copy-on-write and may be
    /// mapped writable: the parent's page tables must stop allowing writes
    /// there.
    pub write_protect: Vec<Range<VirtAddr>>,
}

/// [`VmMap::fork`] found no swap to reserve for the child. The parent's entries are
/// copy-on-write all the same, as `vmspace_fork` leaves them.
#[derive(Debug)]
pub struct ForkRefused {
    /// As [`Forked::write_protect`]: still to be done.
    pub write_protect: Vec<Range<VirtAddr>>,
}

impl VmMap {
    /// An empty map over `bounds` (page aligned).
    #[must_use]
    pub fn new(bounds: Range<VirtAddr>, pages: &'static dyn PageOps) -> Self {
        Self {
            entries: Entries::default(),
            bounds,
            pages,
            stack: None,
            stack_limit: u64::MAX,
            stamp: 0,
            dead: Vec::new(),
            charger: None,
        }
    }

    /// Charges the swap that private writable memory may need to `charger`'s account.
    pub const fn set_charger(&mut self, charger: &'static dyn Charger) {
        self.charger = Some(charger);
    }

    /// What names who pays for what a thread maps here.
    pub(crate) const fn charger(&self) -> Option<&'static dyn Charger> {
        self.charger
    }

    /// Reserves swap for `e` if it needs it and has none yet.
    fn charge(&self, e: &mut Entry) -> Result<(), MapError> {
        if e.charge.is_some() || !e.wants_charge() {
            return Ok(());
        }
        let Some(a) = self.charger.and_then(Charger::current) else {
            return Ok(());
        };
        if !a.reserve(e.pages()) {
            return Err(MapError::NoReserve);
        }
        e.charge = Some(a);
        Ok(())
    }

    /// How many times the entries have changed (`vm_map`'s `timestamp`,
    /// which `PT_VM_TIMESTAMP` and `PT_VM_ENTRY` use).
    #[must_use]
    pub const fn timestamp(&self) -> u32 {
        self.stamp
    }

    #[must_use]
    pub fn bounds(&self) -> Range<VirtAddr> {
        self.bounds.clone()
    }

    /// The entries, in address order.
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter()
    }

    /// The entry containing `va`.
    #[must_use]
    pub fn entry(&self, va: VirtAddr) -> Option<&Entry> {
        self.entries.at_or_before(va.get()).filter(|e| va < e.end)
    }

    pub(crate) fn entry_mut(&mut self, va: VirtAddr) -> Option<&mut Entry> {
        self.entries
            .at_or_before_mut(va.get())
            .filter(|e| va < e.end)
    }

    fn check(&self, range: &Range<VirtAddr>) -> Result<(), MapError> {
        if !range.start.is_aligned(PAGE_SIZE)
            || !range.end.is_aligned(PAGE_SIZE)
            || range.start >= range.end
        {
            return Err(MapError::Misaligned);
        }
        if range.start < self.bounds.start || range.end > self.bounds.end {
            return Err(MapError::OutOfRange);
        }
        Ok(())
    }

    /// Whether any entry overlaps `range`.
    fn overlaps(&self, range: &Range<VirtAddr>) -> bool {
        self.entries
            .before(range.end.get())
            .is_some_and(|e| e.end > range.start)
    }

    /// Whether any entry overlapping `range` has an object: only then can
    /// a page of it be in the page tables (a fault makes the object
    /// before it maps anything), so `munmap` of memory never touched need
    /// not look.
    #[must_use]
    pub fn populated(&self, range: &Range<VirtAddr>) -> bool {
        self.entries
            .overlapping(range.start.get(), range.end.get())
            .any(|e| e.object.is_some())
    }

    /// Whether nothing is mapped in `range`.
    #[must_use]
    pub fn is_free(&self, range: &Range<VirtAddr>) -> bool {
        !self.overlaps(range)
    }

    /// Adds `entry`, which must not overlap any other.
    pub fn insert(&mut self, mut entry: Entry) -> Result<(), MapError> {
        self.stamp = self.stamp.wrapping_add(1);
        let range = entry.range();
        self.check(&range)?;
        let at = self
            .entries
            .room_for(range.start.get(), range.end.get())
            .ok_or(MapError::Overlap)?;
        self.charge(&mut entry)?;
        if entry.writecnt
            && let Some(object) = &entry.object
        {
            object.add_writemappings(entry.pages() * PAGE_SIZE);
        }
        if !self.coalesce(&mut entry) {
            self.entries.insert_at(at, entry);
        }
        Ok(())
    }

    /// New anonymous memory right after an entry of the same kind joins that entry's object,
    /// if the object can take it (`vm_map_insert`'s `vm_object_coalesce`). Returns whether
    /// the entry before was made longer instead, which is what happens when the two have
    /// the same rights and inheritance and no page yet.
    fn coalesce(&mut self, entry: &mut Entry) -> bool {
        if entry.role != Role::Normal
            || !entry.unbacked()
            || entry.needs_copy
            || entry.cow
            || entry.writecnt
            || entry.keep.is_some()
        {
            return false;
        }
        let start = entry.start;
        let Some(prev) = start
            .get()
            .checked_sub(1)
            .and_then(|k| self.entries.at_or_before_mut(k))
            .filter(|p| p.end == start)
        else {
            return false;
        };
        // Another kind of entry, or one over a file's or a device's object.
        if prev.role != Role::Normal
            || prev.needs_copy
            || prev.cow
            || prev.writecnt
            || prev.keep.is_some()
            || (prev.object.is_some() && prev.anon.is_none())
        {
            return false;
        }
        let who = entry.charge;
        let same_payer = match (prev.charge, who) {
            (None, None) => true,
            (Some(a), Some(b)) => core::ptr::addr_eq(a, b),
            _ => false,
        };
        if !same_payer && !prev.anon.as_ref().is_some_and(|a| a.paid_by(who)) {
            return false;
        }
        if let Some(a) = &prev.anon
            && !Anon::coalesce(a, prev.anon_off, prev.pages(), entry.pages(), who.is_some())
        {
            return false;
        }
        let object_pays = prev.anon.as_ref().is_some_and(|a| a.account().is_some());
        // The entry's pages are in an object only it reaches: none can be left where the
        // new memory goes, and any that were are freed.
        let alone = prev
            .object
            .as_ref()
            .is_none_or(|o| o.one_mapping() && Arc::strong_count(o) == 1);
        if prev.inherit == entry.inherit
            && prev.prot == entry.prot
            && prev.max_prot == entry.max_prot
            && alone
        {
            // One entry: what the new one paid is the longer entry's, or its object's.
            if let Some(o) = &prev.object {
                let from = prev.offset + prev.pages();
                o.free_range(from, from + entry.pages());
            }
            prev.end = entry.end;
            return true;
        }
        if let Some(a) = &prev.anon {
            entry.anon = Some(Arc::clone(a));
            entry.anon_off = prev.anon_off + prev.pages();
            if object_pays {
                entry.charge = None;
            }
        }
        false
    }

    /// The lowest free range of `len` bytes aligned to `align` at or above
    /// `hint` (wrapping around to the bottom of the map), as `mmap` without
    /// `MAP_FIXED` places a mapping.
    #[must_use]
    pub fn find_space(&self, len: u64, align: u64, hint: VirtAddr) -> Option<VirtAddr> {
        self.find_space_below(len, align, hint, self.bounds.end)
    }

    /// [`find_space`](Self::find_space) for a range that ends at or below
    /// `limit` (`MAP_32BIT`).
    #[must_use]
    pub fn find_space_below(
        &self,
        len: u64,
        align: u64,
        hint: VirtAddr,
        limit: VirtAddr,
    ) -> Option<VirtAddr> {
        let align = align.max(PAGE_SIZE);
        if len == 0 || !len.is_multiple_of(PAGE_SIZE) || !align.is_power_of_two() {
            return None;
        }
        let limit = limit.min(self.bounds.end);
        let hint = hint.max(self.bounds.start);
        self.first_fit(len, align, hint, limit)
            .or_else(|| self.first_fit(len, align, self.bounds.start, limit))
    }

    fn first_fit(&self, len: u64, align: u64, from: VirtAddr, limit: VirtAddr) -> Option<VirtAddr> {
        // Start in the gap holding `from`: after the entry before it, if
        // that entry reaches past it.
        let mut cursor = from;
        if let Some(e) = self.entries.before(from.get())
            && e.end > cursor
        {
            cursor = e.end;
        }
        for (run, widest_hole) in self.entries.runs_from(from.get()) {
            for (n, e) in run.iter().enumerate() {
                let start = cursor.align_up(align)?;
                let end = start.get().checked_add(len)?;
                if end > limit.get() {
                    return None;
                }
                if end <= e.start.get() {
                    return Some(start);
                }
                cursor = cursor.max(e.end);
                // The hole before the run's first entry is looked at; if
                // no hole between its entries is big enough, the rest of
                // the run (which ends where its last entry does) is
                // stepped over.
                if n == 0 && widest_hole < len {
                    if let Some(last) = run.last() {
                        cursor = cursor.max(last.end);
                    }
                    break;
                }
            }
        }
        let start = cursor.align_up(align)?;
        (start.get().checked_add(len)? <= limit.get()).then_some(start)
    }

    /// Splits the entry containing `at`, if `at` falls inside one.
    fn clip(&mut self, at: VirtAddr) {
        if let Some(e) = self.entry_mut(at)
            && e.start < at
        {
            e.charge_object();
            let right = e.split_at(at);
            self.entries.insert(right);
        }
    }

    /// Unmaps `range`, freeing the pages only it reached. Unmapped holes
    /// inside the range are fine (`munmap` semantics). The caller removes
    /// the range from the page tables first.
    pub fn remove(&mut self, range: Range<VirtAddr>) -> Result<(), MapError> {
        self.stamp = self.stamp.wrapping_add(1);
        self.check(&range)?;
        if let Some(e) = self.entries.take_exact(range.start.get(), range.end.get()) {
            self.dead.extend(e.release());
            return Ok(());
        }
        self.clip(range.start);
        self.clip(range.end);
        let dead = &mut self.dead;
        self.entries
            .remove_range(range.start.get(), range.end.get(), |e| {
                dead.extend(e.release());
            });
        Ok(())
    }

    /// What the entries removed since the last call kept: the caller
    /// drops it after unlocking the map.
    #[must_use]
    pub fn take_dead(&mut self) -> Vec<Keep> {
        core::mem::take(&mut self.dead)
    }

    /// The entries starting in `range` (after clipping at its ends, those
    /// it covers), to change in place.
    fn range_mut(&mut self, range: &Range<VirtAddr>) -> impl Iterator<Item = &mut Entry> {
        let end = range.end;
        self.entries
            .starting_at_mut(range.start.get())
            .take_while(move |e| e.start < end)
    }

    /// The objects behind `range` and the page ranges of each it covers,
    /// for writing their dirty pages back (`msync`); `NotMapped` if some
    /// of `range` is not mapped.
    pub fn objects_in(
        &self,
        range: &Range<VirtAddr>,
    ) -> Result<Vec<(Arc<Object>, PageIndex, PageIndex)>, MapError> {
        self.check(range)?;
        if !self.covered(range) {
            return Err(MapError::NotMapped);
        }
        let mut out = Vec::new();
        let first = self.entries.at_or_before(range.start.get());
        for e in first
            .into_iter()
            .chain(self.entries.starting_at(range.start.get()))
        {
            if e.start >= range.end {
                break;
            }
            if e.end <= range.start {
                continue;
            }
            if let Some(o) = &e.object {
                let start = e.index_of(e.start.max(range.start));
                let end = e.index_of(e.end.min(range.end));
                out.push((Arc::clone(o), start, end));
            }
        }
        Ok(out)
    }

    /// Whether every page of `range` is mapped.
    fn covered(&self, range: &Range<VirtAddr>) -> bool {
        let mut cursor = range.start;
        while cursor < range.end {
            match self.entry(cursor) {
                Some(e) => cursor = e.end,
                None => return false,
            }
        }
        true
    }

    /// Sets the rights of what is mapped in `range`, which must allow
    /// them (`mprotect`), and with `max` its most rights too, which
    /// `prot` must be within and which can only shrink (`PROT_MAX`;
    /// FreeBSD's `vm_map_protect`). Unmapped holes in the range are passed
    /// over, as FreeBSD's loop over the entries passes over them: libc
    /// relies on it when a library asks for an executable stack
    /// (`__libc_map_stacks_exec` protects `RLIMIT_STACK` bytes below
    /// `AT_USRSTACKBASE`, which starts a page under a randomized stack).
    /// Guards are passed over; a stack gap
    /// keeps the rights for the stack it becomes. The caller then removes
    /// from the page tables whatever rights were dropped; added rights
    /// arrive by fault.
    pub fn protect(
        &mut self,
        range: Range<VirtAddr>,
        prot: Prot,
        max: Option<Prot>,
    ) -> Result<(), MapError> {
        self.stamp = self.stamp.wrapping_add(1);
        self.check(&range)?;
        if max.is_some_and(|m| !m.contains(prot)) {
            return Err(MapError::Protection);
        }
        let wanted = prot.union(max.unwrap_or(Prot::NONE));
        if self
            .entries
            .at_or_before(range.start.get())
            .into_iter()
            .chain(self.entries.starting_at(range.start.get()))
            .take_while(|e| e.start < range.end)
            .filter(|e| e.end > range.start)
            .any(|e| match e.role {
                Role::Guard => false,
                Role::StackGap { max_prot, .. } => !max_prot.contains(wanted),
                Role::Normal | Role::Stack => !e.max_prot.contains(wanted),
            })
        {
            return Err(MapError::Protection);
        }
        self.clip(range.start);
        self.clip(range.end);
        // Memory made writable now needs its swap (`vm_map_protect`'s `swap_reserve`): the
        // entry's pages while it has no object of its own, else all of its object, clipped
        // or not. Nothing changes if any of it is refused.
        if prot.contains(Prot::WRITE)
            && let Some(a) = self.charger.and_then(Charger::current)
        {
            let mut entries: Vec<VirtAddr> = Vec::new();
            let mut objects: Vec<Arc<Anon>> = Vec::new();
            let mut refused = false;
            for e in self.range_mut(&range) {
                if !matches!(e.role, Role::Normal | Role::Stack)
                    || e.prot.contains(Prot::WRITE)
                    || e.charged()
                {
                    continue;
                }
                if e.unbacked() || e.needs_copy {
                    if !a.reserve(e.pages()) {
                        refused = true;
                        break;
                    }
                    e.charge = Some(a);
                    entries.push(e.start);
                } else if let Some(anon) = &e.anon {
                    if !a.reserve(anon.size()) {
                        refused = true;
                        break;
                    }
                    anon.set_account(Some(a));
                    objects.push(Arc::clone(anon));
                }
            }
            if refused {
                for e in self.range_mut(&range) {
                    if entries.contains(&e.start) {
                        e.charge = None;
                        a.release(e.pages());
                    }
                }
                for anon in &objects {
                    anon.set_account(None);
                    a.release(anon.size());
                }
                return Err(MapError::NoReserve);
            }
        }
        for e in self.range_mut(&range) {
            match &mut e.role {
                Role::Guard => {}
                Role::StackGap {
                    prot: gap,
                    max_prot,
                    ..
                } => {
                    *gap = prot;
                    if let Some(m) = max {
                        *max_prot = m;
                    }
                }
                Role::Normal | Role::Stack => {
                    e.prot = prot;
                    if let Some(m) = max {
                        e.max_prot = m;
                    }
                }
            }
        }
        Ok(())
    }

    /// Maps a stack over `range` that grows down (`MAP_STACK`, and exec's
    /// stack): its top `grow` bytes are stack, the rest a gap it grows
    /// into, whose bottom `guard` bytes it never reaches (FreeBSD's
    /// `vm_map_stack_locked`).
    pub fn insert_stack(
        &mut self,
        range: Range<VirtAddr>,
        guard: u64,
        prot: Prot,
        max_prot: Prot,
    ) -> Result<(), MapError> {
        self.check(&range)?;
        let len = range.end.get() - range.start.get();
        if guard >= len || !guard.is_multiple_of(PAGE_SIZE) {
            return Err(MapError::Misaligned);
        }
        if self.overlaps(&range) {
            return Err(MapError::Overlap);
        }
        let bottom = VirtAddr::new(range.end.get() - SGROWSIZ.min(len - guard));
        let mut stack = Entry {
            role: Role::Stack,
            ..Entry::anonymous(bottom..range.end, prot, max_prot)
        };
        self.charge(&mut stack)?;
        self.entries.insert(stack);
        if bottom > range.start {
            self.entries.insert(Entry {
                role: Role::StackGap {
                    guard,
                    prot,
                    max_prot,
                },
                ..Entry::anonymous(range.start..bottom, Prot::NONE, Prot::NONE)
            });
        }
        Ok(())
    }

    /// Makes `stack` the process's main stack, `size` bytes of it already
    /// stack, which `RLIMIT_STACK` then bounds.
    pub fn set_proc_stack(&mut self, stack: ProcStack) {
        self.stack = Some(stack);
    }

    /// The process's main stack.
    #[must_use]
    pub const fn proc_stack(&self) -> Option<&ProcStack> {
        self.stack.as_ref()
    }

    /// Sets `RLIMIT_STACK` (its current value).
    pub const fn set_stack_limit(&mut self, limit: u64) {
        self.stack_limit = limit;
    }

    /// Grows the stack above the gap holding `va` down to `va`'s page, by
    /// at least [`SGROWSIZ`], within the gap's guard and, for the main
    /// stack, `RLIMIT_STACK` (FreeBSD's `vm_map_growstack`). `NoSpace` if
    /// it cannot reach `va`.
    pub fn grow_stack(&mut self, va: VirtAddr) -> Result<(), MapError> {
        self.stamp = self.stamp.wrapping_add(1);
        let page = va.align_down(PAGE_SIZE);
        let gap = self.entry(page).ok_or(MapError::NotMapped)?;
        let Role::StackGap {
            guard,
            prot,
            max_prot,
        } = gap.role
        else {
            return Err(MapError::NotMapped);
        };
        let (gap_start, gap_end) = (gap.start, gap.end);
        if !self
            .entries
            .starting_at(gap_end.get())
            .next()
            .is_some_and(|s| s.start == gap_end && s.role == Role::Stack)
        {
            return Err(MapError::NotMapped);
        }
        let mut amount = gap_end.get() - page.get();
        let max_grow = (gap_end.get() - gap_start.get())
            .checked_sub(guard)
            .ok_or(MapError::NoSpace)?;
        if amount > max_grow {
            return Err(MapError::NoSpace);
        }
        // The main stack's room under RLIMIT_STACK.
        let room = self
            .stack
            .as_ref()
            .filter(|st| st.area.contains(&page))
            .map(|st| self.stack_limit.saturating_sub(st.size));
        if room.is_some_and(|r| amount > r) {
            return Err(MapError::NoSpace);
        }
        amount = amount.next_multiple_of(SGROWSIZ).min(max_grow);
        if let Some(r) = room {
            amount = amount.min(r & !(PAGE_SIZE - 1));
        }
        let grow_start = VirtAddr::new(gap_end.get() - amount);
        let mut grown = Entry {
            role: Role::Stack,
            ..Entry::anonymous(grow_start..gap_end, prot, max_prot)
        };
        self.charge(&mut grown)?;
        if grow_start == gap_start {
            let _ = self.entries.take_exact(gap_start.get(), gap_end.get());
        } else if let Some(g) = self.entry_mut(gap_start) {
            g.end = grow_start;
        }
        self.entries.insert(grown);
        if let (Some(st), Some(_)) = (&mut self.stack, room) {
            st.size += amount;
        }
        Ok(())
    }

    /// Sets what a child inherits of the mapped parts of `range`
    /// (`minherit`; holes are skipped, as FreeBSD does).
    pub fn set_inherit(
        &mut self,
        range: Range<VirtAddr>,
        inherit: Inherit,
    ) -> Result<(), MapError> {
        self.check(&range)?;
        self.clip(range.start);
        self.clip(range.end);
        for e in self.range_mut(&range) {
            e.inherit = inherit;
        }
        Ok(())
    }

    /// The child's map for `fork`, by each entry's inheritance.
    ///
    /// The swap the child's memory may need is reserved at the end, as `vmspace_fork`'s
    /// `fork_charge` is: a child's copy of what the parent paid for, and once more for the
    /// parent where a written object becomes copy-on-write (`vm_map_copy_swap_object`), which
    /// the parent gets back when it next writes there with no child left.
    ///
    /// # Errors
    ///
    /// [`ForkRefused`] if that swap cannot be reserved.
    pub fn fork(&mut self) -> Result<Forked, ForkRefused> {
        let mut child = Self::new(self.bounds.clone(), self.pages);
        child.charger = self.charger;
        let payer = self.charger.and_then(Charger::current);
        let mut fork_charge = 0;
        child.stack.clone_from(&self.stack);
        child.stack_limit = self.stack_limit;
        let mut write_protect = Vec::new();
        let ops = self.pages;
        for e in self.entries.iter_mut() {
            // Fold away what only this entry still reaches: the last fork's
            // child has usually exited, and without this every fork whose
            // parent writes after it stacks one more shadow (FreeBSD
            // collapses as references go).
            if let Some(object) = &e.object
                && !e.needs_copy
            {
                object.collapse();
            }
            let size = e.pages();
            let memory = matches!(e.role, Role::Normal | Role::Stack);
            match e.inherit {
                Inherit::None => {}
                Inherit::Zero => {
                    let charge = payer.filter(|_| memory);
                    if charge.is_some() {
                        fork_charge += size;
                    }
                    let fresh = Entry {
                        object: None,
                        offset: 0,
                        needs_copy: false,
                        writecnt: false,
                        keep: None,
                        charge,
                        anon: None,
                        anon_off: 0,
                        ..e.clone()
                    };
                    child.entries.insert(fresh);
                }
                Inherit::Share => {
                    // Both must reach the same object: make it now, and if
                    // this entry was still to copy, take that copy first,
                    // so the sharing is of memory nobody else sees.
                    if memory {
                        e.back();
                    }
                    let object = e
                        .object
                        .get_or_insert_with(|| Held::new(Object::process_anonymous(ops)));
                    if e.needs_copy {
                        *object = Held::new(Object::shadow(Arc::clone(object), e.offset));
                        e.offset = 0;
                        e.needs_copy = false;
                        let below = e.anon.take();
                        if let Some(b) = &below {
                            Anon::skip_folded(b);
                        }
                        let over = Anon::over(below, size, e.charge.take());
                        over.set_shared();
                        e.anon = Some(over);
                        e.anon_off = 0;
                    } else if let Some(a) = &e.anon {
                        a.set_shared();
                        if let Some(who) = e.charge.take() {
                            a.set_account(Some(who));
                            fork_charge += size;
                        }
                    }
                    object.set_shared();
                    let shared = Entry {
                        charge: None,
                        ..e.clone()
                    };
                    if let (true, Some(object)) = (shared.writecnt, &shared.object) {
                        object.add_writemappings(shared.pages() * PAGE_SIZE);
                    }
                    child.entries.insert(shared);
                }
                // A device's memory has no copy (FreeBSD forces its
                // mappings shared): the child shares it.
                Inherit::Copy if e.object.as_ref().is_some_and(|o| o.is_device()) => {
                    child.entries.insert(Entry {
                        writecnt: false,
                        charge: None,
                        ..e.clone()
                    });
                }
                Inherit::Copy => {
                    // Clipped memory nothing has touched has its object in FreeBSD, which
                    // parent and child then copy from: it gets one here too.
                    if e.object.is_none() && e.anon.is_some() {
                        e.object = Some(Held::new(Object::process_anonymous(ops)));
                    }
                    let mut child_charge = None;
                    if let Some(mut anon) = e.anon.take() {
                        let charged =
                            e.charge.is_some() || (!e.needs_copy && anon.account().is_some());
                        Anon::skip_folded(&anon);
                        // One piece of a clipped mapping gets its part of the object as
                        // one of its own, paid for again (`vm_object_split`); the last
                        // piece keeps the whole.
                        if anon.one_mapping() && Anon::holders(&anon) > 1 {
                            let who = anon.account().and(payer);
                            if let Some(w) = who {
                                w.force(size);
                            }
                            let part = Anon::split(&anon, size, who);
                            Anon::put(core::mem::replace(&mut anon, part));
                            e.anon_off = 0;
                        }
                        anon.set_shared();
                        if !e.needs_copy
                            && let Some(who) = e.charge.take()
                        {
                            anon.set_account(Some(who));
                            fork_charge += anon.size().saturating_sub(size);
                        }
                        e.anon = Some(anon);
                        if charged && let Some(p) = payer {
                            child_charge = Some(p);
                            fork_charge += size;
                            if !e.needs_copy {
                                e.charge = Some(p);
                                fork_charge += size;
                            }
                        }
                    } else if e.object.is_none() && e.charge.is_some() && payer.is_some() {
                        child_charge = payer;
                        fork_charge += size;
                    }
                    // (A private view of a file is paid for in the child when it first
                    // writes there.)
                    if let Some(object) = &e.object {
                        object.set_shared();
                        // One still to copy can write no page: whatever
                        // maps it writable takes the copy first
                        // (`vm_map_copy_entry` protects only entries
                        // without `MAP_ENTRY_NEEDS_COPY`).
                        if !e.needs_copy && e.prot.contains(Prot::WRITE) {
                            write_protect.push(e.range());
                        }
                        e.needs_copy = true;
                        e.cow = true;
                    }
                    // A private copy writes nobody's object.
                    let copy = Entry {
                        writecnt: false,
                        charge: child_charge,
                        ..e.clone()
                    };
                    child.entries.insert(copy);
                }
            }
        }
        if fork_charge > 0
            && let Some(p) = payer
            && !p.reserve(fork_charge)
        {
            // The child's entries give back their part as they go (`vm_forkproc`).
            p.force(fork_charge);
            drop(child);
            return Err(ForkRefused { write_protect });
        }
        Ok(Forked {
            child,
            write_protect,
        })
    }
}

impl Drop for VmMap {
    fn drop(&mut self) {
        // Nobody holds a map that is being dropped: what its entries
        // kept goes here.
        self.entries.clear(|e| drop(e.release()));
    }
}

impl fmt::Debug for VmMap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.entries.iter()).finish()
    }
}

mod charge;
mod entries;

#[cfg(test)]
mod tests;
