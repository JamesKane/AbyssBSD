// SPDX-License-Identifier: BSD-2-Clause
//! Graphics execution manager buffers: a buffer is a VM object, a handle names it in one Direct Rendering Manager
//! file, and a fake file offset names it for `mmap`.
//!
//! Behavior reference: `docs/graphics/overview.md` §4.1, §4.2.

use alloc::collections::BTreeMap;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering};

use abi::errno::Errno;
use addr::PAGE_SIZE;
use vm::object::{Object, PageIndex, PageOps};

use crate::live::Live;

/// Where a buffer's pages live.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backing {
    /// Ordinary pages from the system's memory, allocated when first
    /// touched: the buffers of a system on a chip whose display and
    /// graphics engines share the processor's memory (unified memory).
    System,
    /// A contiguous run of the system's memory, for hardware that cannot
    /// gather pages and has no address translation of its own.
    Contiguous,
    /// Memory on the device, reached through a window onto it: a discrete
    /// graphics card's own memory. Moves to system memory when shared.
    DeviceLocal,
}

/// How the processor's caches treat a buffer's pages in user and kernel
/// mappings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheMode {
    WriteBack,
    WriteCombine,
    Uncached,
}

/// Where a buffer lives and how it is cached: what a driver decides per
/// buffer, and what the core then does for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub backing: Backing,
    pub cache: CacheMode,
    /// Whether the devices that use the buffer see what the processor
    /// wrote without cache maintenance. Not on a chip whose display or
    /// graphics engine does not snoop the processor's caches: the core
    /// then asks the driver to clean them before the device reads
    /// ([`crate::DrmDriver::sync_for_device`]).
    pub coherent: bool,
}

impl Placement {
    /// System pages, cached, that devices see coherently: the usual case
    /// on a processor whose devices snoop its caches.
    pub const SYSTEM_COHERENT: Self = Self {
        backing: Backing::System,
        cache: CacheMode::WriteBack,
        coherent: true,
    };

    /// System pages, cached, that a device which does not snoop reads
    /// only after the processor's caches are cleaned.
    pub const SYSTEM_NONCOHERENT: Self = Self {
        backing: Backing::System,
        cache: CacheMode::WriteBack,
        coherent: false,
    };
}

/// The first fake offset, in pages (`DRM_FILE_PAGE_OFFSET_START`: 4 GiB,
/// above any offset a driver might give a register window).
pub const OFFSET_START: PageIndex = 0x1_0000_0000 / PAGE_SIZE;

/// The most handles one file may hold.
pub const MAX_HANDLES: usize = 1 << 20;

/// A buffer object: pages in a VM object, at a fake offset of its own.
///
/// The object's pages sit at indices `offset .. offset + pages`, so a
/// `mmap` of the Direct Rendering Manager file at the buffer's fake offset reaches them with
/// no translation.
#[derive(Debug)]
pub struct Gem {
    object: Arc<Object>,
    /// Size in bytes: a whole number of pages.
    size: u64,
    placement: Placement,
    /// The fake file offset of its first page, in pages.
    offset: PageIndex,
    /// The fences of the jobs using it.
    resv: sync::SpinLock<crate::resv::Reservation>,
    /// For a buffer in the device's own memory: what gives that memory back
    /// when the buffer goes.
    #[allow(dead_code, reason = "held for its drop")]
    range: Option<Arc<dyn core::any::Any + Send + Sync>>,
    /// The device's window does not reach it: it is never mapped.
    hidden: bool,
    /// A run of the system's memory ([`Gem::new_run`]), whatever its placement says.
    run: bool,
    /// What its clients say about its contents ([`Gem::metadata`]).
    metadata: sync::SpinLock<Vec<u8>>,
    /// How many handles name it, in all files.
    handles: AtomicU32,
    /// Its number in the card's [`Names`], or 0.
    name: AtomicU32,
    _live: Live,
}

impl Gem {
    /// A buffer of at least `size` bytes of system memory, populated at
    /// first touch, mapped at page `offset` of the file.
    ///
    /// # Errors
    ///
    /// `EINVAL` for a zero size.
    pub fn new(
        pages: &'static dyn PageOps,
        size: u64,
        offset: PageIndex,
        placement: Placement,
    ) -> Result<Arc<Self>, Errno> {
        // System pages, cached or write-combined, are built; the other
        // placements (uncached, a device's window, contiguous) are not.
        if placement.backing != Backing::System
            || !matches!(
                placement.cache,
                CacheMode::WriteBack | CacheMode::WriteCombine
            )
        {
            return Err(Errno::EOPNOTSUPP);
        }
        if size == 0 {
            return Err(Errno::EINVAL);
        }
        let size = size
            .checked_next_multiple_of(PAGE_SIZE)
            .ok_or(Errno::EINVAL)?;
        let object = Object::anonymous(pages);
        if placement.cache == CacheMode::WriteCombine {
            object.set_write_combining();
        }
        // Several processes will map it, and none of them privately.
        object.set_shared();
        Ok(Arc::new(Self {
            object,
            size,
            placement,
            offset,
            resv: sync::SpinLock::new(crate::resv::Reservation::default()),
            range: None,
            hidden: false,
            run: false,
            metadata: sync::SpinLock::new(Vec::new()),
            handles: AtomicU32::new(0),
            name: AtomicU32::new(0),
            _live: Live::new(),
        }))
    }

    /// A buffer over pages another subsystem made: the `pages` pages of `object` from its
    /// page `offset`, which are system memory, cached, and stay while the object does (a
    /// video device's buffer, shared with a card).
    ///
    /// # Errors
    ///
    /// `EINVAL` for no pages.
    pub fn over(object: Arc<Object>, offset: PageIndex, pages: u64) -> Result<Arc<Self>, Errno> {
        let size = pages.checked_mul(PAGE_SIZE).ok_or(Errno::EINVAL)?;
        if size == 0 {
            return Err(Errno::EINVAL);
        }
        Ok(Arc::new(Self {
            object,
            size,
            placement: Placement::SYSTEM_NONCOHERENT,
            offset,
            resv: sync::SpinLock::new(crate::resv::Reservation::default()),
            range: None,
            hidden: false,
            run: false,
            metadata: sync::SpinLock::new(Vec::new()),
            handles: AtomicU32::new(0),
            name: AtomicU32::new(0),
            _live: Live::new(),
        }))
    }

    /// A buffer of `size` bytes in the device's own memory: the physical
    /// pages from `base` (reached through a window onto the device, mapped
    /// write-combined), at page `offset` of the file. `range` is dropped
    /// with the buffer and gives the memory back.
    ///
    /// # Errors
    ///
    /// `EINVAL` for a zero size.
    pub fn new_device(
        pages: &'static dyn PageOps,
        size: u64,
        offset: PageIndex,
        base: vm::Pfn,
        range: Arc<dyn core::any::Any + Send + Sync>,
    ) -> Result<Arc<Self>, Errno> {
        Self::new_device_with(
            pages,
            size,
            offset,
            base,
            range,
            vm::object::MemAttr::WriteCombining,
        )
    }

    /// As [`Gem::new_device`], with the way the processor caches the pages:
    /// memory that the device and the processor share as ordinary memory
    /// (a virtual GPU's host buffers) is cached, as its atomic operations
    /// need.
    ///
    /// # Errors
    ///
    /// `EINVAL` for a zero size.
    pub fn new_device_with(
        pages: &'static dyn PageOps,
        size: u64,
        offset: PageIndex,
        base: vm::Pfn,
        range: Arc<dyn core::any::Any + Send + Sync>,
        attr: vm::object::MemAttr,
    ) -> Result<Arc<Self>, Errno> {
        if size == 0 {
            return Err(Errno::EINVAL);
        }
        let size = size
            .checked_next_multiple_of(PAGE_SIZE)
            .ok_or(Errno::EINVAL)?;
        let object = Object::device_at(pages, base, offset, size / PAGE_SIZE, attr);
        Ok(Arc::new(Self {
            object,
            size,
            placement: Placement {
                backing: Backing::DeviceLocal,
                cache: match attr {
                    vm::object::MemAttr::WriteBack => CacheMode::WriteBack,
                    vm::object::MemAttr::WriteCombining => CacheMode::WriteCombine,
                    vm::object::MemAttr::Device => CacheMode::Uncached,
                },
                coherent: matches!(attr, vm::object::MemAttr::WriteBack),
            },
            offset,
            resv: sync::SpinLock::new(crate::resv::Reservation::default()),
            range: Some(range),
            hidden: false,
            run: false,
            metadata: sync::SpinLock::new(Vec::new()),
            handles: AtomicU32::new(0),
            name: AtomicU32::new(0),
            _live: Live::new(),
        }))
    }

    /// A buffer of `size` bytes over a run of its own: consecutive frames of system memory,
    /// all below physical address `below`, zeroed, and write-combined in every mapping. It is
    /// what a display scans out of that reads memory by a short address register, with no
    /// translation and without looking in the processor's caches. `tag` makes the buffer's
    /// tag from the run's first frame. To the core the buffer is as one in a device's own
    /// memory: only the driver knows its frames. The run goes back to the kernel after the
    /// buffer has gone and the last mapping of its pages with it.
    ///
    /// # Errors
    ///
    /// `ENXIO` before the kernel's environment is set, `EINVAL` for a zero size, `ENOMEM`
    /// without such memory.
    pub fn new_run(
        s: &sched::Sleepable,
        size: u64,
        offset: PageIndex,
        below: u64,
        tag: &dyn Fn(vm::Pfn) -> Arc<dyn core::any::Any + Send + Sync>,
    ) -> Result<Arc<Self>, Errno> {
        let env = crate::env().ok_or(Errno::ENXIO)?;
        if size == 0 {
            return Err(Errno::EINVAL);
        }
        let size = size
            .checked_next_multiple_of(PAGE_SIZE)
            .ok_or(Errno::EINVAL)?;
        reclaim_runs(s);
        let first = (env.run)(s, size / PAGE_SIZE, below).ok_or(Errno::ENOMEM)?;
        let object = Object::device_at_kept(
            env.pages,
            first,
            offset,
            size / PAGE_SIZE,
            vm::object::MemAttr::WriteCombining,
            Arc::new(RunOwner(first)),
        );
        Ok(Arc::new(Self {
            object,
            size,
            placement: Placement {
                backing: Backing::DeviceLocal,
                cache: CacheMode::WriteCombine,
                coherent: false,
            },
            offset,
            resv: sync::SpinLock::new(crate::resv::Reservation::default()),
            range: Some(tag(first)),
            hidden: false,
            run: true,
            metadata: sync::SpinLock::new(Vec::new()),
            handles: AtomicU32::new(0),
            name: AtomicU32::new(0),
            _live: Live::new(),
        }))
    }

    /// As [`Gem::new_device`], for memory past the device's window. `base` is where it would be if
    /// the window went on, which is another device's or nothing: no program can map the buffer, and
    /// its frames are only for the driver to count from.
    ///
    /// # Errors
    ///
    /// `EINVAL` for a zero size.
    pub fn new_hidden(
        pages: &'static dyn PageOps,
        size: u64,
        offset: PageIndex,
        base: vm::Pfn,
        range: Arc<dyn core::any::Any + Send + Sync>,
    ) -> Result<Arc<Self>, Errno> {
        let g = Self::new_device(pages, size, offset, base, range)?;
        let mut g = Arc::into_inner(g).unwrap_or_else(|| unreachable!("a new buffer"));
        g.hidden = true;
        Ok(Arc::new(g))
    }

    /// A buffer of system memory that a driver tags with something of its
    /// own, dropped with the buffer (what a driver finds the buffer's
    /// resource by).
    ///
    /// # Errors
    ///
    /// As [`Gem::new`].
    pub fn new_tagged(
        pages: &'static dyn PageOps,
        size: u64,
        offset: PageIndex,
        placement: Placement,
        tag: Arc<dyn core::any::Any + Send + Sync>,
    ) -> Result<Arc<Self>, Errno> {
        let g = Self::new(pages, size, offset, placement)?;
        let mut g = Arc::into_inner(g).unwrap_or_else(|| unreachable!("a new buffer"));
        g.range = Some(tag);
        Ok(Arc::new(g))
    }

    /// What a client said about the buffer's contents (their tiling, for one),
    /// in the driver's own form; empty if nobody said anything. It is the
    /// buffer's, not a handle's: a program the buffer is shared with reads
    /// what the program that made it wrote.
    #[must_use]
    pub fn metadata(&self) -> Vec<u8> {
        self.metadata.lock().clone()
    }

    /// Says it, in place of what was said before.
    pub fn set_metadata(&self, m: Vec<u8>) {
        let old = core::mem::replace(&mut *self.metadata.lock(), m);
        drop(old);
    }

    /// Whether a program has its pages in its address space.
    #[must_use]
    pub fn is_mapped(&self) -> bool {
        self.object.is_mapped()
    }

    /// Whether another may know it by more than the one handle: it has two,
    /// or a name.
    #[must_use]
    pub fn is_known_elsewhere(&self) -> bool {
        self.handles.load(Ordering::Relaxed) > 1 || self.name.load(Ordering::Relaxed) != 0
    }

    /// Whether any file has a handle of it.
    #[must_use]
    pub fn has_handle(&self) -> bool {
        self.handles.load(Ordering::Relaxed) != 0
    }

    /// What the driver tagged it with (the memory range a device buffer
    /// holds, or the tag of [`Gem::new_tagged`]).
    #[must_use]
    #[inline]
    pub fn tag(&self) -> Option<&Arc<dyn core::any::Any + Send + Sync>> {
        self.range.as_ref()
    }

    /// Whether it is in the device's own memory (its pages are not in the
    /// processor's direct map, and the device addresses them as video
    /// memory).
    #[must_use]
    pub fn is_device(&self) -> bool {
        self.placement.backing == Backing::DeviceLocal
    }

    /// Its reservation: the fences of the jobs that use it.
    #[must_use]
    pub fn reservation(&self) -> &sync::SpinLock<crate::resv::Reservation> {
        &self.resv
    }

    /// Where it lives and how it is cached.
    #[must_use]
    pub fn placement(&self) -> Placement {
        self.placement
    }

    /// Its size in bytes.
    #[must_use]
    pub fn size(&self) -> u64 {
        self.size
    }

    /// Its fake file offset in bytes.
    #[must_use]
    #[inline]
    pub fn mmap_offset(&self) -> u64 {
        self.offset * PAGE_SIZE
    }

    /// Its pages.
    #[must_use]
    pub fn pages(&self) -> u64 {
        self.size / PAGE_SIZE
    }

    /// The object, for a mapping of `pages` pages from file page `page`:
    /// `EINVAL` unless they lie inside the buffer.
    ///
    /// # Errors
    ///
    /// `EINVAL` when the range leaves the buffer, `EPERM` if the processor
    /// cannot reach it.
    pub fn map_range(&self, page: PageIndex, pages: u64) -> Result<Arc<Object>, Errno> {
        let end = page.checked_add(pages).ok_or(Errno::EINVAL)?;
        if page < self.offset || end > self.offset + self.pages() {
            return Err(Errno::EINVAL);
        }
        if self.hidden {
            return Err(Errno::EPERM);
        }
        Ok(Arc::clone(&self.object))
    }

    /// Its memory for a mapping of `pages` pages from page `page` of
    /// the buffer (page 0 is its first, as a dma-buf descriptor counts):
    /// the object, and the object page the mapping starts at.
    ///
    /// # Errors
    ///
    /// `EINVAL` when the range leaves the buffer, `EPERM` if the processor
    /// cannot reach it.
    pub fn mapping(&self, page: u64, pages: u64) -> Result<(Arc<Object>, PageIndex), Errno> {
        let end = page.checked_add(pages).ok_or(Errno::EINVAL)?;
        if end > self.pages() {
            return Err(Errno::EINVAL);
        }
        if self.hidden {
            return Err(Errno::EPERM);
        }
        Ok((Arc::clone(&self.object), self.offset + page))
    }

    /// What keeps its pages from any other use, without the buffer itself: a buffer may carry the
    /// thing that holds this. Made here for modules, which cannot name how an object goes
    /// (docs/drivers/modules.md §5.3).
    #[must_use]
    #[inline(never)]
    pub fn held_pages(&self) -> Arc<dyn core::any::Any + Send + Sync> {
        Arc::clone(&self.object) as _
    }

    /// Makes the pages of `first_page .. first_page + pages` of the buffer
    /// now, as aligned runs of consecutive frames up to 2 MiB, so a device
    /// that takes large pages can map them as such (see
    /// [`Object::populate_runs`]). Frames already made stay.
    pub fn populate_runs(&self, first_page: u64, pages: u64) {
        if self.is_device() || first_page >= self.pages() {
            return;
        }
        let pages = pages.min(self.pages() - first_page);
        // The object's pages sit at the buffer's fake offset.
        self.object
            .populate_runs(self.offset + first_page, pages, 9, self.offset);
    }

    /// The physical frames of every page, populating those not yet
    /// touched: what a device that reads the buffer by itself needs
    /// (scanout). The pages stay as long as the buffer does, so no pin is
    /// needed: a buffer's object is not among those the page daemon swaps
    /// ([`Object::anonymous`], not [`Object::process_anonymous`]).
    ///
    /// # Errors
    ///
    /// `ENOMEM` when a page cannot be had.
    pub fn frames(&self) -> Result<alloc::vec::Vec<vm::Pfn>, Errno> {
        (0..self.pages())
            .map(|i| {
                self.object
                    .page_for_write(self.offset + i)
                    .map_err(|_| Errno::ENOMEM)
            })
            .collect()
    }

    /// Whether its pages are the system's memory, which the kernel reaches by their
    /// addresses and another device can be given: all but a card's own memory.
    #[must_use]
    pub fn in_system_memory(&self) -> bool {
        self.run || !self.is_device()
    }

    /// The physical address of each of its pages, populating them if
    /// nothing touched them yet.
    ///
    /// # Errors
    ///
    /// `ENOMEM` when a page cannot be had.
    pub fn phys_pages(&self) -> Result<alloc::vec::Vec<u64>, Errno> {
        // The display reads system memory only through the GART.
        if self.is_device() {
            return Err(Errno::EOPNOTSUPP);
        }
        Ok(self.frames()?.into_iter().map(|p| p.addr().get()).collect())
    }

    /// Calls `f` with page `index` (0 is the first) of the buffer,
    /// populating it if nothing touched it yet.
    ///
    /// # Errors
    ///
    /// `EINVAL` past the end; `ENOMEM` when no page is free.
    pub fn with_page(
        &self,
        index: u64,
        f: &mut dyn FnMut(vm::object::PageBytes<'_>),
    ) -> Result<(), Errno> {
        if index >= self.pages() {
            return Err(Errno::EINVAL);
        }
        // A device's memory is not in the direct map.
        if self.is_device() {
            return Err(Errno::EOPNOTSUPP);
        }
        // The frame stays the page's while it is used.
        let _io = self.object.io();
        let pfn = self
            .object
            .page_for_write(self.offset + index)
            .map_err(|_| Errno::ENOMEM)?;
        self.object.access(pfn, f);
        if self.placement.cache == CacheMode::WriteCombine {
            // What `f` wrote leaves the processor's combining buffers.
            core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        }
        Ok(())
    }
}

/// The first frames of the runs ([`Gem::new_run`]) whose buffers have gone and that no program
/// maps any more. Giving one back changes how its frames are cached, which waits for the
/// other CPUs, so it is done from a thread: when the next run is made, or by
/// [`reclaim_runs`].
static GONE: sync::SpinLock<Vec<vm::Pfn>> = sync::SpinLock::new(Vec::new());

/// Owns a run: held by the buffer's object, which lives as long as the buffer or any mapping
/// of its pages.
struct RunOwner(vm::Pfn);

impl Drop for RunOwner {
    fn drop(&mut self) {
        GONE.lock().push(self.0);
    }
}

/// Gives the kernel back the runs of buffers that have gone.
pub fn reclaim_runs(s: &sched::Sleepable) {
    let Some(env) = crate::env() else {
        return;
    };
    let gone = core::mem::take(&mut *GONE.lock());
    for first in gone {
        // One the kernel cannot take now is offered again.
        if !(env.run_free)(s, first) {
            GONE.lock().push(first);
        }
    }
}

/// A file's handles: small integers from 1 up, lowest free first
/// (`idr_alloc`), each naming a buffer.
#[derive(Debug, Default)]
pub struct HandleTable {
    slots: Vec<Option<Arc<Gem>>>,
}

impl HandleTable {
    /// An empty table.
    #[must_use]
    pub const fn new() -> Self {
        Self { slots: Vec::new() }
    }

    /// Names `gem`; the handle is 1 or more.
    ///
    /// # Errors
    ///
    /// `ENOSPC` when the file holds [`MAX_HANDLES`]; `ENOMEM`.
    pub fn insert(&mut self, gem: Arc<Gem>) -> Result<u32, Errno> {
        let i = match self.slots.iter().position(Option::is_none) {
            Some(i) => i,
            None => {
                if self.slots.len() >= MAX_HANDLES {
                    return Err(Errno::ENOSPC);
                }
                self.slots.try_reserve(1).map_err(|_| Errno::ENOMEM)?;
                self.slots.push(None);
                self.slots.len() - 1
            }
        };
        // Relaxed, here and below: only a count.
        gem.handles.fetch_add(1, Ordering::Relaxed);
        self.slots[i] = Some(gem);
        u32::try_from(i + 1).map_err(|_| Errno::ENOSPC)
    }

    /// The buffer `handle` names.
    #[must_use]
    pub fn get(&self, handle: u32) -> Option<&Arc<Gem>> {
        let i = usize::try_from(handle).ok()?.checked_sub(1)?;
        self.slots.get(i)?.as_ref()
    }

    /// Drops `handle` (`GEM_CLOSE`); `None` if it names nothing.
    pub fn remove(&mut self, handle: u32) -> Option<Arc<Gem>> {
        let i = usize::try_from(handle).ok()?.checked_sub(1)?;
        let g = self.slots.get_mut(i)?.take();
        if let Some(g) = &g {
            g.handles.fetch_sub(1, Ordering::Relaxed);
        }
        while self.slots.last().is_some_and(Option::is_none) {
            self.slots.pop();
        }
        g
    }

    /// Has `handle` name `new` if it still names `old`. What it no longer
    /// names, to be dropped without a lock.
    ///
    /// # Errors
    ///
    /// `new` back, if it names something else by now.
    pub fn replace(
        &mut self,
        handle: u32,
        old: &Arc<Gem>,
        new: Arc<Gem>,
    ) -> Result<Arc<Gem>, Arc<Gem>> {
        let slot = usize::try_from(handle)
            .ok()
            .and_then(|h| self.slots.get_mut(h.checked_sub(1)?)?.as_mut())
            .filter(|g| Arc::ptr_eq(g, old));
        let Some(slot) = slot else {
            return Err(new);
        };
        old.handles.fetch_sub(1, Ordering::Relaxed);
        new.handles.fetch_add(1, Ordering::Relaxed);
        Ok(core::mem::replace(slot, new))
    }

    /// The handle that names `gem` in this file, if any: importing a
    /// buffer the file already has gives back the same handle.
    #[must_use]
    pub fn find(&self, gem: &Arc<Gem>) -> Option<u32> {
        let i = self
            .slots
            .iter()
            .position(|s| s.as_ref().is_some_and(|g| Arc::ptr_eq(g, gem)))?;
        u32::try_from(i + 1).ok()
    }

    /// The buffer whose fake offset range holds file page `page`.
    #[must_use]
    pub fn by_offset(&self, page: PageIndex) -> Option<&Arc<Gem>> {
        self.slots
            .iter()
            .flatten()
            .find(|g| page >= g.offset && page < g.offset + g.pages())
    }

    /// How many handles are in use.
    #[must_use]
    pub fn len(&self) -> usize {
        self.slots.iter().flatten().count()
    }

    /// The pages of all its buffers, a shared one's divided among its handles.
    #[must_use]
    pub fn held_pages(&self) -> u64 {
        let part = |g: &Arc<Gem>| {
            if g.is_device() {
                return 0;
            }
            let handles = g.handles.load(Ordering::Relaxed).max(1);
            g.object.resident() as u64 / u64::from(handles)
        };
        self.slots.iter().flatten().map(part).sum()
    }

    /// Whether no handle is in use.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Drop for HandleTable {
    fn drop(&mut self) {
        for g in self.slots.iter().flatten() {
            g.handles.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

/// Numbers by which clients of a card share buffers (`GEM_FLINK`, `GEM_OPEN`): the way of older
/// X clients, before descriptors. A name lasts as long as any file has a handle.
#[derive(Debug, Default)]
pub struct Names(BTreeMap<u32, Weak<Gem>>);

impl Names {
    /// None.
    #[must_use]
    pub const fn new() -> Self {
        Self(BTreeMap::new())
    }

    /// The name of `gem`, which gets one if it has none.
    ///
    /// # Errors
    ///
    /// `ENOSPC` when all are taken.
    pub fn name(&mut self, gem: &Arc<Gem>) -> Result<u32, Errno> {
        let now = gem.name.load(Ordering::Relaxed);
        if now != 0 {
            return Ok(now);
        }
        self.0.retain(|_, g| g.strong_count() != 0);
        let taken = self.0.keys().zip(1..).take_while(|(k, n)| *k == n).count();
        let free = u32::try_from(taken + 1).map_err(|_| Errno::ENOSPC)?;
        self.0.insert(free, Arc::downgrade(gem));
        gem.name.store(free, Ordering::Relaxed);
        Ok(free)
    }

    /// The buffer called `name`; one without a handle ([`Gem::has_handle`]) is not to be had.
    #[must_use]
    pub fn find(&self, name: u32) -> Option<Arc<Gem>> {
        self.0.get(&name)?.upgrade()
    }
}

/// Hands out fake file offsets: a bump allocator over page indices,
/// which are never reused (a stale mapping can never reach a new buffer).
#[derive(Debug)]
pub struct OffsetSpace {
    next: PageIndex,
}

impl OffsetSpace {
    #[must_use]
    pub const fn new() -> Self {
        Self { next: OFFSET_START }
    }

    /// `pages` pages of offset space, from the returned page index.
    ///
    /// # Errors
    ///
    /// `ENOSPC` when the space past the largest file offset runs out.
    pub fn alloc(&mut self, pages: u64) -> Result<PageIndex, Errno> {
        let start = self.next;
        let end = start.checked_add(pages).ok_or(Errno::ENOSPC)?;
        if end > (i64::MAX.cast_unsigned() / PAGE_SIZE) {
            return Err(Errno::ENOSPC);
        }
        self.next = end;
        Ok(start)
    }
}

impl Default for OffsetSpace {
    fn default() -> Self {
        Self::new()
    }
}
