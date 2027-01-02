// SPDX-License-Identifier: BSD-2-Clause
//! DMA: memory devices read and write (docs/drivers/model.md §8.4).
//!
//! FreeBSD's busdma model, with ownership in the types:
//!
//! - A [`DmaTag`] holds a device's constraints (address bits, alignment,
//!   boundary, segment size and count, coherency) and chooses a backend:
//!   **direct** when the device reaches every byte of RAM, **bounce** when
//!   it cannot (buffers out of its reach are copied through memory it can
//!   reach), and **IOMMU** when a translation domain ([`IoDomain`]) maps
//!   its buffers at bus addresses of the domain's choosing
//!   (docs/drivers/iommu.md §4.5).
//! - [`DmaCoherent`] is memory shared for a binding's whole life (queues,
//!   rings), allocated within the device's reach and accessed only through
//!   volatile reads and writes of whole [`DeviceShared`] elements. For a
//!   device that does not snoop the CPU's caches the memory is uncached
//!   where the tag asks for it ([`DmaTag::nocache`]) and the kernel can.
//!   Elsewhere each access keeps the caches right itself: a read cleans
//!   and invalidates the element's lines first, so it sees what the device
//!   wrote, and a write is cleaned to the point of coherency after, so the
//!   device sees it (FreeBSD's USB stack does the same around each access,
//!   `usb_pc_cpu_invalidate` and `usb_pc_cpu_flush`). Memory both the CPU
//!   and the device write is therefore not supported on such devices.
//! - [`DmaTag::map`] hands an I/O buffer to the device as a [`Mapped`]:
//!   it does the pre-transfer sync (bounce copy, cache clean) and yields
//!   the bus segments; [`Mapped::unmap`] does the post-transfer sync and
//!   gives the buffer back. While the device owns a buffer the CPU has no
//!   reference to it, because the value moved, so a missed sync cannot
//!   compile. On coherent devices the cache syncs are no-ops. A buffer
//!   that a non-snooping device writes and that shares a cache line with
//!   other memory is bounced. As in
//!   FreeBSD, the mapping refers to the tag's decisions instead of
//!   carrying the tag: the common mapping is the buffer and one segment.
//! - [`DmaPool`] keeps fixed-size buffers allocated and within reach, so
//!   steady-state I/O allocates nothing.
//!
//! Memory comes from the kernel through [`DmaMemory`]; this module holds
//! the policy, tested on the host against fake memory.
//!
//! Behavior reference: sys/kern/subr_bus_dma.c, sys/x86/x86/busdma_bounce.c,
//! sys/dev/iommu/busdma_iommu.c.

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::marker::PhantomData;
use core::mem::ManuallyDrop;
use core::ptr::NonNull;

use regs::DeviceShared;

use crate::PAGE_SIZE;

/// Where DMA memory comes from, and how caches are kept in step. The
/// kernel implements it over the physical allocator and the direct map.
///
/// # Safety
///
/// `alloc` and `alloc_within` return memory exclusively the caller's until
/// freed, mapped at `virt` (read and write), physically contiguous, and
/// wholly below `below` (and, for `alloc_within`, at or above `above`).
/// Memory `uncache` gave true for needs no cache maintenance until `free`,
/// which has it cached again before anyone else gets it. `virt` and `phys` translate within allocated memory and stream
/// buffers. `clean` and `invalidate` operate on the given virtual range.
pub unsafe trait DmaMemory: Sync {
    /// `bytes` at `align`, below physical address `below`, or `None`.
    /// Callers pass a size that is a multiple of `align` (itself a
    /// multiple of the page size), so `free` can work from the size.
    fn alloc(&self, bytes: u64, align: u64, below: u64) -> Option<u64>;
    /// As [`DmaMemory::alloc`], at or above physical address `above` too
    /// (a device that reaches memory only through a window). A memory
    /// that cannot honour a floor gives `None` for one.
    fn alloc_within(&self, bytes: u64, align: u64, above: u64, below: u64) -> Option<u64> {
        if above == 0 {
            self.alloc(bytes, align, below)
        } else {
            None
        }
    }
    /// Whether a block of `bytes` at `align` leaves the free pages kept for
    /// more urgent needs than a driver's own (`vm_page_alloc_contig`'s
    /// `VM_ALLOC_SYSTEM`). Asked for blocks to keep, never for what a transfer
    /// needs: that transfer may be what frees memory.
    fn to_spare(&self, _bytes: u64, _align: u64) -> bool {
        true
    }
    /// Has memory freed so that a block of `bytes` at `align` may be found,
    /// waiting for it where the caller may sleep: the more the more `tries`
    /// there were before. False if nothing was, and asking again would be in
    /// vain.
    fn reclaim(&self, _bytes: u64, _align: u64, _tries: u32) -> bool {
        false
    }
    /// Frees memory from [`DmaMemory::alloc`] or [`DmaMemory::alloc_within`].
    ///
    /// # Safety
    ///
    /// `pa` and `bytes` are from a matching `alloc` or `alloc_within`, and
    /// the memory is no longer used.
    unsafe fn free(&self, pa: u64, bytes: u64);
    /// The kernel virtual address of physical address `pa`.
    fn virt(&self, pa: u64) -> NonNull<u8>;
    /// The physical address of kernel virtual address `va`.
    fn phys(&self, va: *const u8) -> Option<u64>;
    /// A window `(va, len)` of kernel virtual memory mapped linearly from
    /// physical address 0 (a direct map), which mapping translates inline,
    /// as FreeBSD's `pmap_kextract` does; `phys` serves the rest.
    fn linear(&self) -> Option<(usize, usize)> {
        None
    }
    /// Writes back cache lines over `[va, va + len)` (before the device
    /// reads). Not called for coherent devices.
    fn clean(&self, va: *const u8, len: usize);
    /// Discards cache lines over `[va, va + len)` (before the CPU reads
    /// what the device wrote). Not called for coherent devices.
    fn invalidate(&self, va: *const u8, len: usize);
    /// Has the caches leave `[pa, pa + bytes)` alone until
    /// [`DmaMemory::free`], which undoes it; what the block holds stays.
    /// False if that cannot be, and nothing has changed.
    ///
    /// # Safety
    ///
    /// `pa` and `bytes` are from a matching `alloc` or `alloc_within`, for
    /// which this is called once at most; only the caller uses the memory,
    /// and it is mapped nowhere else.
    unsafe fn uncache(&self, _pa: u64, _bytes: u64) -> bool {
        false
    }
    /// The bytes one write-back of a cache line can cover (a power of two).
    fn cache_line(&self) -> usize {
        64
    }
}

/// How often memory is reclaimed for one block.
const RECLAIM_TRIES: u32 = 3;

/// A byte count as `usize` (DMA lengths are far below `usize::MAX` on
/// every supported target).
#[inline]
fn to_usize(n: u64) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX)
}

/// Whether the device snoops CPU caches (ACPI `_CCA`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coherency {
    /// Cache-coherent: no cache maintenance.
    Coherent,
    /// Not coherent: streams are cleaned and invalidated around transfers.
    NonCoherent,
}

/// A device's DMA limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DmaConstraints {
    /// Address bits the device can drive (32, 48, 64, …).
    pub addr_bits: u8,
    /// Required alignment of each segment's start, a power of two.
    pub align: u64,
    /// A segment may not cross a multiple of this (a power of two), or
    /// `None`.
    pub boundary: Option<u64>,
    /// The largest segment.
    pub max_segment: u64,
    /// The most segments one mapping may use.
    pub max_segments: u16,
    /// Cache coherency.
    pub coherency: Coherency,
}

impl DmaConstraints {
    /// No limits a modern 64-bit, coherent device would have.
    pub const UNLIMITED: Self = Self {
        addr_bits: 64,
        align: 1,
        boundary: None,
        max_segment: u64::MAX,
        max_segments: u16::MAX,
        coherency: Coherency::Coherent,
    };

    /// The first physical address the device cannot reach.
    #[must_use]
    pub const fn limit(&self) -> u64 {
        if self.addr_bits >= 64 {
            u64::MAX
        } else {
            1u64 << self.addr_bits
        }
    }

    /// The constraints satisfying both `self` and `other` (a child device
    /// inherits its bus's limits).
    #[must_use]
    pub fn intersect(&self, other: &Self) -> Self {
        let boundary = match (self.boundary, other.boundary) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        Self {
            addr_bits: self.addr_bits.min(other.addr_bits),
            align: self.align.max(other.align),
            boundary,
            max_segment: self.max_segment.min(other.max_segment),
            max_segments: self.max_segments.min(other.max_segments),
            coherency: if self.coherency == Coherency::NonCoherent
                || other.coherency == Coherency::NonCoherent
            {
                Coherency::NonCoherent
            } else {
                Coherency::Coherent
            },
        }
    }
}

/// How a tag maps memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    /// The device reaches all RAM: bus address = physical address.
    Direct,
    /// Some RAM is out of reach: such buffers are copied through bounce
    /// pages within reach.
    Bounce,
    /// An IOMMU translates the device's addresses: buffers are mapped at
    /// bus addresses (IOVAs) of its domain's choosing, and the tag's
    /// constraints apply to those (docs/drivers/iommu.md §4.5).
    Iommu,
}

/// A translated mapping: the domain's entry `[start, end)` (whole pages)
/// and the bus address of the buffer's first byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IoMapping {
    /// The entry's first page.
    pub start: u64,
    /// One past its last page.
    pub end: u64,
    /// The bus address of the first byte mapped.
    pub addr: u64,
    /// The bytes mapped from `addr`.
    pub len: u64,
}

/// A translation domain, as `vm::dma` sees it: what an IOMMU backend maps
/// through (docs/drivers/iommu.md §4.5; `sys/iommu` implements it). Its methods
/// never sleep: they run in submission paths and completion filters.
pub trait IoDomain: Send + Sync {
    /// The first physical address the domain cannot map (the unit's
    /// output size): memory for the device comes from below it.
    fn reach(&self) -> u64;
    /// The first physical address the domain can map: memory for the
    /// device comes from at or above it. Zero for an IOMMU.
    fn floor(&self) -> u64 {
        0
    }
    /// Maps physical `ranges`, in order, at one range of bus addresses
    /// that `c` allows (below its limit, aligned, within its boundary
    /// when the buffer fits in one), read-only to the device unless
    /// `write`. Every range but the first starts on a page boundary and
    /// every range but the last ends on one, so the bytes are contiguous
    /// at the bus side.
    ///
    /// # Errors
    ///
    /// [`DmaError::NoMemory`] when the domain has no space or no memory
    /// for its tables.
    fn map(
        &self,
        ranges: &[(u64, u64)],
        write: bool,
        c: &DmaConstraints,
    ) -> Result<IoMapping, DmaError>;
    /// Unmaps `m`, invalidates the unit's cached translations, and waits
    /// for that before the range is reused (strict). Returns whether the
    /// device can still reach the pages.
    fn unmap(&self, m: &IoMapping) -> Reach;
    /// The bus address at which the MSI doorbell page holding `pa` is
    /// mapped in this domain, mapping it the first time (§4.8).
    ///
    /// # Errors
    ///
    /// [`DmaError::NoMemory`], or [`DmaError::Unsatisfiable`] for a
    /// second doorbell page.
    fn doorbell(&self, pa: u64) -> Result<u64, DmaError>;
}

/// Whether a device can reach memory [`IoDomain::unmap`] took from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use = "memory the device still reaches must not be used again"]
pub enum Reach {
    /// It cannot: the translation is gone, and confirmed to be.
    Gone,
    /// The unit did not confirm it: it may.
    Unconfirmed,
    /// It can: the domain does not isolate (a [`FixedWindow`]).
    Remains,
}

/// A fixed window, the translation devicetree's `dma-ranges` describes:
/// the device sees physical `[cpu, cpu + len)` at bus `[bus, bus + len)`
/// and nothing else. Memory for it comes from inside the window, and
/// mapping is arithmetic: no tables, nothing to invalidate. A buffer
/// outside the window is bounced through memory inside it.
/// The CIX Sky1's audio masters reach memory so, at `cpu - 0x9000_0000`
/// (clean-room `sky1-audio` specification 00 §0.3).
///
/// A buffer is mapped as one run, so a tag's `boundary` and `max_segment`
/// are not applied: `cpu - bus` must be a multiple of the device's
/// alignment and boundary, so that memory aligned on the CPU's side is
/// aligned on the bus's. Build one with [`FixedWindow::new`]. It has no
/// MSI doorbell ([`IoDomain::doorbell`] fails), so it is for a device that
/// signals by wire or is polled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FixedWindow {
    /// The first physical address in the window.
    pub cpu: u64,
    /// The bus address `cpu` appears at.
    pub bus: u64,
    /// The window's length in bytes.
    pub len: u64,
}

impl FixedWindow {
    /// The window of `len` bytes from physical `cpu` at bus `bus`, if
    /// neither end passes the top of the address space.
    #[must_use]
    pub const fn new(cpu: u64, bus: u64, len: u64) -> Option<Self> {
        if cpu.checked_add(len).is_none() || bus.checked_add(len).is_none() {
            return None;
        }
        Some(Self { cpu, bus, len })
    }

    /// The bus address of physical `[pa, pa + len)`, if it lies wholly in
    /// the window.
    #[must_use]
    pub fn translate(&self, pa: u64, len: u64) -> Option<u64> {
        let off = pa.checked_sub(self.cpu)?;
        let end = off.checked_add(len)?;
        if end > self.len {
            return None;
        }
        self.bus.checked_add(off)
    }
}

impl IoDomain for FixedWindow {
    fn reach(&self) -> u64 {
        self.cpu.saturating_add(self.len)
    }

    fn floor(&self) -> u64 {
        self.cpu
    }

    fn map(
        &self,
        ranges: &[(u64, u64)],
        _write: bool,
        c: &DmaConstraints,
    ) -> Result<IoMapping, DmaError> {
        let (&(first, _), rest) = ranges.split_first().ok_or(DmaError::BadBuffer)?;
        // One run of bus addresses means one run of physical ones.
        let mut end = first;
        for &(pa, len) in core::iter::once(&(first, ranges[0].1)).chain(rest) {
            if pa != end {
                return Err(DmaError::TooManySegments);
            }
            end = pa.checked_add(len).ok_or(DmaError::BadBuffer)?;
        }
        let len = end - first;
        let addr = self.translate(first, len).ok_or(DmaError::BadBuffer)?;
        if addr.checked_add(len).is_none_or(|e| e > c.limit()) || addr & (c.align - 1) != 0 {
            return Err(DmaError::Unsatisfiable);
        }
        let end = (addr + len)
            .checked_next_multiple_of(PAGE_SIZE)
            .ok_or(DmaError::Unsatisfiable)?;
        Ok(IoMapping {
            start: addr & !(PAGE_SIZE - 1),
            end,
            addr,
            len,
        })
    }

    fn unmap(&self, _: &IoMapping) -> Reach {
        Reach::Remains
    }

    fn doorbell(&self, _: u64) -> Result<u64, DmaError> {
        Err(DmaError::Unsatisfiable)
    }
}

/// Why DMA memory could not be provided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DmaError {
    /// No memory within the device's reach.
    NoMemory,
    /// The buffer needs more segments than the device allows.
    TooManySegments,
    /// The buffer is not in memory the kernel can translate.
    BadBuffer,
    /// The constraints cannot be met (for example alignment above a page
    /// for a stream buffer that is not aligned).
    Unsatisfiable,
}

/// One bus-address range of a mapping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    /// The address the device uses.
    pub bus: u64,
    /// Length in bytes.
    pub len: u64,
}

/// A mapping's segments. Most buffers are physically contiguous (heap
/// blocks are buddy blocks), so one segment is kept without allocating,
/// as FreeBSD's tags keep a preallocated segment array.
#[derive(Clone, Debug)]
enum Segments {
    None,
    One(Segment),
    Many(Vec<Segment>),
}

impl Segments {
    const fn new() -> Self {
        Self::None
    }

    fn as_slice(&self) -> &[Segment] {
        match self {
            Self::None => &[],
            Self::One(s) => core::slice::from_ref(s),
            Self::Many(v) => v,
        }
    }

    fn len(&self) -> usize {
        self.as_slice().len()
    }

    fn last_mut(&mut self) -> Option<&mut Segment> {
        match self {
            Self::None => None,
            Self::One(s) => Some(s),
            Self::Many(v) => v.last_mut(),
        }
    }

    fn push(&mut self, seg: Segment) {
        match self {
            Self::None => *self = Self::One(seg),
            Self::One(first) => *self = Self::Many(alloc::vec![*first, seg]),
            Self::Many(v) => v.push(seg),
        }
    }

    fn into_vec(self) -> Vec<Segment> {
        match self {
            Self::None => Vec::new(),
            Self::One(seg) => alloc::vec![seg],
            Self::Many(v) => v,
        }
    }
}

/// A device's DMA tag. A translated tag holds its domain (counted), so
/// tags are `Clone`, not `Copy`.
#[derive(Clone)]
pub struct DmaTag {
    constraints: DmaConstraints,
    backend: Backend,
    mem: &'static dyn DmaMemory,
    /// `mem.linear()`, or an empty window.
    linear: (usize, usize),
    /// The domain of an [`Backend::Iommu`] tag.
    domain: Option<Arc<dyn IoDomain>>,
    /// The binding it is for: decides when memory may be used again.
    owner: Option<Arc<DmaOwner>>,
    /// See [`DmaTag::nocache`].
    nocache: bool,
}

/// Takes back memory a device was given and its user is done with. `reach` is
/// what unmapping it left (`None`: it was not translated). Where the device
/// can still reach it, the binding's owner knows whether it has stopped;
/// without an owner the caller vouches for it.
fn give_back(block: Block, reach: Option<Reach>, owner: Option<&Arc<DmaOwner>>) {
    match (reach.unwrap_or(Reach::Remains), owner) {
        (Reach::Unconfirmed, _) => {
            block.quarantine();
        }
        (Reach::Remains, Some(o)) => o.give_back(block),
        // SAFETY: the device cannot reach it, or, with no owner, is done
        // with it by the caller's word; and the caller is done with it.
        (Reach::Gone, _) | (Reach::Remains, None) => unsafe { block.free() },
    }
}

impl core::fmt::Debug for DmaTag {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("DmaTag")
            .field("constraints", &self.constraints)
            .field("backend", &self.backend)
            .finish()
    }
}

impl DmaTag {
    /// A tag for `constraints` on a machine whose RAM ends below
    /// `top_of_ram`.
    #[must_use]
    pub fn new(
        mem: &'static dyn DmaMemory,
        mut constraints: DmaConstraints,
        top_of_ram: u64,
    ) -> Self {
        // Powers of two, as documented, so mapping tests them with masks
        // (as FreeBSD's busdma does) rather than divisions: a stray value
        // is made stricter, never looser.
        constraints.align = constraints.align.max(1).next_power_of_two();
        constraints.boundary = constraints.boundary.map(|b| 1 << b.max(1).ilog2());
        let backend = if top_of_ram <= constraints.limit() {
            Backend::Direct
        } else {
            Backend::Bounce
        };
        Self {
            constraints,
            backend,
            mem,
            linear: mem.linear().unwrap_or((0, 0)),
            domain: None,
            owner: None,
            nocache: false,
        }
    }

    /// The tag, for the binding `owner` is of.
    #[must_use]
    pub fn owned_by(mut self, owner: Arc<DmaOwner>) -> Self {
        owner.set_used();
        self.owner = Some(owner);
        self
    }

    /// The tag, its [`DmaTag::coherent`] memory uncached where
    /// [`DmaMemory::uncache`] can make it so (`BUS_DMA_NOCACHE`): for a
    /// device that does not snoop.
    #[must_use]
    pub fn nocache(mut self) -> Self {
        self.nocache = true;
        self
    }

    /// A tag for the same device, its memory reached through `domain`.
    #[must_use]
    pub fn through(&self, domain: Arc<dyn IoDomain>) -> Self {
        let mut t = Self::translated(self.mem, self.constraints, domain);
        t.owner.clone_from(&self.owner);
        t.nocache = self.nocache;
        t
    }

    /// A tag whose buffers `domain` maps (the IOMMU backend): `constraints`
    /// apply to bus addresses, and memory comes from anywhere the domain
    /// reaches (docs/drivers/iommu.md §4.5).
    #[must_use]
    pub fn translated(
        mem: &'static dyn DmaMemory,
        constraints: DmaConstraints,
        domain: Arc<dyn IoDomain>,
    ) -> Self {
        let mut t = Self::new(mem, constraints, 0);
        t.backend = Backend::Iommu;
        t.domain = Some(domain);
        t
    }

    /// The memory the tag allocates from.
    #[must_use]
    pub fn memory(&self) -> &'static dyn DmaMemory {
        self.mem
    }

    /// The domain of a translated tag.
    #[must_use]
    #[inline]
    pub fn domain(&self) -> Option<&Arc<dyn IoDomain>> {
        self.domain.as_ref()
    }

    /// The lowest physical address memory for the device may start at: the
    /// domain's floor when translated, 0 otherwise.
    fn floor(&self) -> u64 {
        self.domain.as_ref().map_or(0, |d| d.floor())
    }

    /// The first physical address memory for the device may not reach:
    /// the domain's reach when translated, the device's limit otherwise.
    fn alloc_limit(&self) -> u64 {
        match &self.domain {
            Some(d) => d.reach(),
            None => self.constraints.limit(),
        }
    }

    /// The physical address of `va`.
    #[inline]
    fn phys(&self, va: *const u8) -> Option<u64> {
        let (base, len) = self.linear;
        match (va as usize).checked_sub(base) {
            Some(off) if off < len => Some(off as u64),
            _ => self.mem.phys(va),
        }
    }

    /// A tag for a child with further `constraints` (translated if this
    /// one is).
    #[must_use]
    pub fn derive(&self, constraints: &DmaConstraints, top_of_ram: u64) -> Self {
        let c = self.constraints.intersect(constraints);
        let mut t = match &self.domain {
            Some(d) => Self::translated(self.mem, c, Arc::clone(d)),
            None => Self::new(self.mem, c, top_of_ram),
        };
        t.owner.clone_from(&self.owner);
        t.nocache = self.nocache;
        t
    }

    /// The effective constraints.
    #[must_use]
    #[inline]
    pub fn constraints(&self) -> &DmaConstraints {
        &self.constraints
    }

    /// The backend chosen.
    #[must_use]
    #[inline]
    pub fn backend(&self) -> Backend {
        self.backend
    }

    /// Splits physical range `[pa, pa + len)` into segments the device
    /// accepts, appending them to `out`.
    fn split(&self, mut pa: u64, mut len: u64, out: &mut Segments) -> Result<(), DmaError> {
        let c = &self.constraints;
        while len > 0 {
            let mut n = len.min(c.max_segment.max(1));
            if let Some(b) = c.boundary {
                let to_boundary = b - (pa & (b - 1));
                n = n.min(to_boundary);
            }
            // Merge with the previous segment when contiguous and allowed.
            match out.last_mut() {
                Some(last)
                    if last.bus + last.len == pa
                        && last.len + n <= c.max_segment
                        && c.boundary
                            .is_none_or(|b| last.bus & !(b - 1) == (pa + n - 1) & !(b - 1)) =>
                {
                    last.len += n;
                }
                _ => {
                    if out.len() >= usize::from(c.max_segments) {
                        return Err(DmaError::TooManySegments);
                    }
                    out.push(Segment { bus: pa, len: n });
                }
            }
            pa += n;
            len -= n;
        }
        Ok(())
    }

    /// `bytes` in a row within the device's reach, to keep: with none free,
    /// memory is reclaimed and it is tried again, three times at most
    /// (`kmem_alloc_contig_pages`). Not for a transfer's bounce pages: whoever
    /// starts one may be what the page daemon waits for.
    fn block_for_life(&self, bytes: u64, align: u64) -> Option<u64> {
        let alloc = || {
            self.mem
                .to_spare(bytes, align)
                .then(|| {
                    self.mem
                        .alloc_within(bytes, align, self.floor(), self.alloc_limit())
                })
                .flatten()
        };
        for tries in 0..RECLAIM_TRIES {
            let pa = alloc();
            if pa.is_some() || !self.mem.reclaim(bytes, align, tries) {
                return pa;
            }
        }
        alloc()
    }

    /// Allocates `n` elements of `T`, zeroed, for the binding's life.
    pub fn coherent<T: DeviceShared>(&self, n: usize) -> Result<DmaCoherent<T>, DmaError> {
        let align = self.constraints.align.max(PAGE_SIZE);
        // Sizes are multiples of the alignment, so a free can recompute
        // the block from the size alone.
        // A count whose size does not fit is refused, so that `n` never
        // promises more elements than the block holds.
        let bytes = size_of::<T>()
            .checked_mul(n.max(1))
            .and_then(|b| (b as u64).checked_next_multiple_of(align))
            .ok_or(DmaError::Unsatisfiable)?;
        // One allocation must also respect the boundary, if any.
        if self.constraints.boundary.is_some_and(|b| bytes > b) {
            return Err(DmaError::Unsatisfiable);
        }
        let pa = self
            .block_for_life(bytes, align)
            .ok_or(DmaError::NoMemory)?;
        let va = self.mem.virt(pa);
        // SAFETY: freshly allocated, `bytes` long, ours alone.
        unsafe { va.as_ptr().write_bytes(0, to_usize(bytes)) };
        // SAFETY: just allocated, and handed out to nobody yet.
        let uncached = self.nocache && unsafe { self.mem.uncache(pa, bytes) };
        let non_coherent = self.constraints.coherency == Coherency::NonCoherent && !uncached;
        if non_coherent {
            self.mem.clean(va.as_ptr(), to_usize(bytes));
        }
        // Translated: mapped once, for the memory's life (§4.5).
        let (bus, mapping) = match &self.domain {
            Some(d) => match d.map(&[(pa, bytes)], true, &self.constraints) {
                Ok(m) => (m.addr, Some((Arc::clone(d), m))),
                Err(e) => {
                    // SAFETY: just allocated, never handed out.
                    unsafe { self.mem.free(pa, bytes) };
                    return Err(e);
                }
            },
            None => (pa, None),
        };
        Ok(DmaCoherent {
            pa,
            bus,
            va: va.cast(),
            n: n.max(1),
            bytes,
            mem: self.mem,
            non_coherent,
            uncached,
            mapping,
            owner: self.owner.clone(),
            _t: PhantomData,
        })
    }
}

/// `n` elements of `T` shared with a device for a binding's life.
pub struct DmaCoherent<T: DeviceShared> {
    pa: u64,
    /// The address the device uses: `pa`, or its IOVA when translated.
    bus: u64,
    va: NonNull<T>,
    n: usize,
    bytes: u64,
    mem: &'static dyn DmaMemory,
    /// The device does not snoop and the memory is cached: accesses
    /// maintain the caches.
    non_coherent: bool,
    /// The memory is not cached: each access goes to it, so copies to and
    /// from slices are of words.
    uncached: bool,
    /// The translated mapping, removed before the memory is freed.
    mapping: Option<(Arc<dyn IoDomain>, IoMapping)>,
    owner: Option<Arc<DmaOwner>>,
    _t: PhantomData<T>,
}

// SAFETY: the memory is ours alone (the device aside) and only reached
// through volatile accesses of plain old data.
unsafe impl<T: DeviceShared> Send for DmaCoherent<T> {}
// SAFETY: as above. The element accesses are volatile reads and writes
// of plain old data. `copy_to_slice` and `copy_from_slice` are plain
// copies through `&self`, so callers must serialize the CPU's accesses
// to a byte range (one owner of a range at a time, as handing it to the
// device and taking it back already requires); two threads copying
// over one range at once would race.
unsafe impl<T: DeviceShared> Sync for DmaCoherent<T> {}

impl<T: DeviceShared> core::fmt::Debug for DmaCoherent<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("DmaCoherent")
            .field("bus", &format_args!("{:#x}", self.bus))
            .field("len", &self.n)
            .finish()
    }
}

impl<T: DeviceShared> DmaCoherent<T> {
    /// The bus address of element 0: the physical address for direct and
    /// bounce tags (which allocate within reach), the IOVA for a
    /// translated one.
    #[must_use]
    pub fn bus_addr(&self) -> u64 {
        self.bus
    }

    /// The physical address of element 0 (one run of memory), for a
    /// second, processor-side mapping with other attributes: a console
    /// framebuffer the kernel maps write-combining. Not for a
    /// [`DmaTag::nocache`] tag's memory, whose cache type differs.
    #[must_use]
    pub fn phys_addr(&self) -> u64 {
        self.pa
    }

    /// The size in bytes (a multiple of the page).
    #[must_use]
    pub fn size_bytes(&self) -> u64 {
        self.bytes
    }

    /// The number of elements.
    #[must_use]
    pub fn len(&self) -> usize {
        self.n
    }

    /// Whether there are no elements (never: at least one is allocated).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        false
    }

    /// Reads element `i`. What a device wrote is untrusted: callers
    /// validate it.
    ///
    /// # Panics
    ///
    /// If `i` is out of range (an index computed from device data must be
    /// checked first).
    #[must_use]
    pub fn read(&self, i: usize) -> T {
        assert!(i < self.n, "DMA index out of range");
        let p = self.va.as_ptr().wrapping_add(i);
        self.for_cpu(p.cast(), size_of::<T>());
        // SAFETY: in bounds, aligned (page-aligned base, `T`'s natural
        // stride), and every bit pattern is a valid `T`.
        unsafe { p.read_volatile() }
    }

    /// Writes element `i`.
    ///
    /// # Panics
    ///
    /// If `i` is out of range.
    pub fn write(&self, i: usize, v: T) {
        assert!(i < self.n, "DMA index out of range");
        let p = self.va.as_ptr().wrapping_add(i);
        // SAFETY: as for `read`.
        unsafe { p.write_volatile(v) };
        self.for_device(p.cast(), size_of::<T>());
    }

    /// Before the CPU reads `[p, p + len)`: drops cached copies, so the
    /// read sees what a non-snooping device wrote.
    fn for_cpu(&self, p: *const u8, len: usize) {
        if self.non_coherent {
            self.mem.invalidate(p, len);
        }
    }

    /// After the CPU wrote `[p, p + len)`: writes it to memory, where a
    /// non-snooping device reads.
    fn for_device(&self, p: *const u8, len: usize) {
        if self.non_coherent {
            self.mem.clean(p, len);
        }
    }
}

impl<T: DeviceShared> DmaCoherent<T> {
    fn at<U: DeviceShared>(&self, off: usize) -> *mut U {
        assert!(
            off.is_multiple_of(align_of::<U>())
                && off
                    .checked_add(size_of::<U>())
                    .is_some_and(|end| end <= self.n * size_of::<T>()),
            "DMA offset out of range"
        );
        self.va.as_ptr().cast::<u8>().wrapping_add(off).cast()
    }

    /// Reads a `U` at byte offset `off`, for memory a device lays out in
    /// mixed types (a virtqueue's rings). Untrusted, as for `read`.
    ///
    /// # Panics
    ///
    /// If `off` is misaligned for `U` or out of range.
    #[must_use]
    pub fn read_at<U: DeviceShared>(&self, off: usize) -> U {
        let p = self.at::<U>(off);
        self.for_cpu(p.cast(), size_of::<U>());
        // SAFETY: in bounds and aligned (checked by `at`); every bit
        // pattern is a valid `U`.
        unsafe { p.read_volatile() }
    }

    /// Writes a `U` at byte offset `off`.
    ///
    /// # Panics
    ///
    /// If `off` is misaligned for `U` or out of range.
    pub fn write_at<U: DeviceShared>(&self, off: usize, v: U) {
        let p = self.at::<U>(off);
        // SAFETY: as for `read_at`.
        unsafe { p.write_volatile(v) };
        self.for_device(p.cast(), size_of::<U>());
    }
}

/// The bytes from `p` to the next word, but no more than `len`.
fn to_word(p: *const u8, len: usize) -> usize {
    (p.addr().wrapping_neg() % 8).min(len)
}

/// Copies uncached memory at `from` into `dst`, by words of that memory.
///
/// # Safety
///
/// `dst.len()` bytes at `from` are readable, and nothing writes them.
unsafe fn load_words(from: *const u8, dst: &mut [u8]) {
    let (head, rest) = dst.split_at_mut(to_word(from, dst.len()));
    let (words, tail) = rest.as_chunks_mut::<8>();
    // SAFETY: in range per the caller; words are aligned after the head.
    unsafe {
        for (i, b) in head.iter_mut().enumerate() {
            *b = from.add(i).read_volatile();
        }
        let from = from.add(head.len());
        for (i, w) in words.iter_mut().enumerate() {
            *w = from.cast::<u64>().add(i).read_volatile().to_ne_bytes();
        }
        for (i, b) in tail.iter_mut().enumerate() {
            *b = from.add(words.len() * 8 + i).read_volatile();
        }
    }
}

/// Copies `src` to uncached memory at `to`, by words of that memory.
///
/// # Safety
///
/// `src.len()` bytes at `to` are writable, and nothing else uses them.
unsafe fn store_words(src: &[u8], to: *mut u8) {
    let (head, rest) = src.split_at(to_word(to, src.len()));
    let (words, tail) = rest.as_chunks::<8>();
    // SAFETY: as in `load_words`.
    unsafe {
        for (i, b) in head.iter().enumerate() {
            to.add(i).write_volatile(*b);
        }
        let to = to.add(head.len());
        for (i, w) in words.iter().enumerate() {
            to.cast::<u64>()
                .add(i)
                .write_volatile(u64::from_ne_bytes(*w));
        }
        for (i, b) in tail.iter().enumerate() {
            to.add(words.len() * 8 + i).write_volatile(*b);
        }
    }
}

impl DmaCoherent<u8> {
    /// Copies the bytes at `off` into `dst`: what the device wrote, once
    /// it said it was done (untrusted, as for `read`).
    ///
    /// # Panics
    ///
    /// If the range is out of bounds.
    pub fn copy_to_slice(&self, off: usize, dst: &mut [u8]) {
        let end = off.checked_add(dst.len()).expect("DMA range overflows");
        assert!(end <= self.n, "DMA range out of range");
        core::sync::atomic::fence(core::sync::atomic::Ordering::Acquire);
        self.for_cpu(self.va.as_ptr().wrapping_add(off), dst.len());
        if self.uncached {
            // SAFETY: as below.
            unsafe { load_words(self.va.as_ptr().add(off), dst) };
            return;
        }
        // SAFETY: in bounds; the device is done with the range, and `u8`
        // has no invalid values.
        unsafe {
            core::ptr::copy_nonoverlapping(self.va.as_ptr().add(off), dst.as_mut_ptr(), dst.len())
        };
    }

    /// Copies `src` to the bytes at `off`, for the device to read.
    ///
    /// # Panics
    ///
    /// If the range is out of bounds.
    pub fn copy_from_slice(&self, off: usize, src: &[u8]) {
        let end = off.checked_add(src.len()).expect("DMA range overflows");
        assert!(end <= self.n, "DMA range out of range");
        // SAFETY: in bounds; the device does not own the range until it
        // is handed over, after the release fence below.
        unsafe {
            let to = self.va.as_ptr().add(off);
            if self.uncached {
                store_words(src, to);
            } else {
                core::ptr::copy_nonoverlapping(src.as_ptr(), to, src.len());
            }
        }
        self.for_device(self.va.as_ptr().wrapping_add(off), src.len());
        core::sync::atomic::fence(core::sync::atomic::Ordering::Release);
    }

    /// As [`Self::copy_from_slice`], from bytes that may be changing (a
    /// page lent to the network).
    ///
    /// # Panics
    ///
    /// If the range is out of bounds.
    pub fn copy_from_page(&self, off: usize, src: crate::object::PageBytes<'_>) {
        let end = off.checked_add(src.len()).expect("DMA range overflows");
        assert!(end <= self.n, "DMA range out of range");
        // SAFETY: `src.len()` readable bytes (its type), in bounds here by
        // the check; this memory is our own, which a page of an object is
        // not. The device does not own the range until it is handed over,
        // after the release fence below.
        unsafe { hal::mem::copy_shared(src.as_ptr(), self.va.as_ptr().add(off), src.len()) };
        self.for_device(self.va.as_ptr().wrapping_add(off), src.len());
        core::sync::atomic::fence(core::sync::atomic::Ordering::Release);
    }
}

impl<T: DeviceShared> Drop for DmaCoherent<T> {
    fn drop(&mut self) {
        let block = Block {
            mem: self.mem,
            pa: self.pa,
            bytes: self.bytes,
        };
        // Out of the device's reach before the memory goes back.
        let reach = self.mapping.take().map(|(d, m)| d.unmap(&m));
        give_back(block, reach, self.owner.as_ref());
    }
}

/// Transfer directions.
pub mod dir {
    /// The device reads the buffer.
    #[derive(Debug)]
    pub struct ToDevice;
    /// The device writes the buffer.
    #[derive(Debug)]
    pub struct FromDevice;
    /// Both.
    #[derive(Debug)]
    pub struct Bidirectional;
}

/// Directions, as values, for the sync rules.
pub trait Direction {
    /// The device reads the buffer.
    const READS: bool;
    /// The device writes the buffer.
    const WRITES: bool;
}
impl Direction for dir::ToDevice {
    const READS: bool = true;
    const WRITES: bool = false;
}
impl Direction for dir::FromDevice {
    const READS: bool = false;
    const WRITES: bool = true;
}
impl Direction for dir::Bidirectional {
    const READS: bool = true;
    const WRITES: bool = true;
}

/// A byte buffer a stream can carry: it lends its bytes, which lie in
/// kernel memory [`DmaMemory::phys`] can translate, as ranges in order
/// (one for a plain buffer; a gather of pages has one per page run). The
/// ranges are lent by address, not as references: a gather's pages may
/// be written by others while the device reads them (the bytes it sends
/// are then as they were at that moment).
///
/// # Safety
///
/// Each range is `len` bytes of kernel memory at `ptr`, readable while
/// the buffer lives, and writable through it while it is lent to the
/// device for reading into (the mapping holds the buffer meanwhile).
pub unsafe trait DmaBuf {
    /// How many ranges the bytes are in.
    fn ranges(&self) -> usize {
        1
    }
    /// Range `i` of the bytes: where, and how long.
    fn range(&self, i: usize) -> (*mut u8, usize);
    /// How many bytes in all.
    fn total(&self) -> usize {
        (0..self.ranges()).map(|i| self.range(i).1).sum()
    }
    /// Whether the bytes lie in memory that holds only device payload
    /// (buffer-cache pages, mbuf clusters): a translated tag maps such a
    /// buffer in place even where it shares its pages. A buffer from the
    /// general heap (the default) is bounced unless it fills whole pages
    /// (docs/drivers/model.md §8.4, rule 2; docs/drivers/iommu.md §4.12).
    fn payload_only(&self) -> bool {
        false
    }
}

/// Where a heap block of mapped single pages (not in the direct map)
/// has the page at `p` in the direct map, or `None` for an address that is
/// not such memory ([`set_mapped_alias`]).
static MAPPED_ALIAS: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// Registers the kernel's translation of mapped heap pages to their
/// direct-map addresses, which is where a device's mapping finds their
/// frames (a large heap block is not in pages in a row).
pub fn set_mapped_alias(f: fn(*const u8) -> Option<*mut u8>) {
    MAPPED_ALIAS.store(f as usize, core::sync::atomic::Ordering::Release);
}

fn mapped_alias(p: *const u8) -> Option<*mut u8> {
    let f = MAPPED_ALIAS.load(core::sync::atomic::Ordering::Acquire);
    if f == 0 {
        return None;
    }
    // SAFETY: only `set_mapped_alias` stores here, a `fn` of this type.
    let f: fn(*const u8) -> Option<*mut u8> = unsafe { core::mem::transmute(f) };
    f(p)
}

/// Whether `len` bytes at `ptr` go past the end of the page they begin in:
/// even few may, in a slab of mapped pages.
#[inline]
fn crosses_page(ptr: *const u8, len: usize) -> bool {
    ptr.addr() % 4096 + len > 4096
}

/// How many ranges `len` bytes at `ptr` are in: one, or a page each for
/// mapped heap pages.
#[inline]
fn heap_ranges(ptr: *const u8, len: usize) -> usize {
    if crosses_page(ptr, len) && mapped_alias(ptr).is_some() {
        (ptr.addr() % 4096 + len).div_ceil(4096)
    } else {
        1
    }
}

/// Range `i` of `len` bytes at `ptr` (see [`heap_ranges`]).
///
/// Each range of a mapped heap block is translated by its first byte,
/// and the direct-map page after it is not the block's next page, so no
/// range crosses a page boundary: the ranges are cut at the boundaries,
/// wherever `ptr` lies in its page (a slab's object may begin anywhere).
#[inline]
fn heap_range(ptr: *const u8, len: usize, i: usize) -> (*mut u8, usize) {
    if crosses_page(ptr, len)
        && let Some(_) = mapped_alias(ptr)
    {
        let lead = ptr.addr() % 4096;
        let at = (i * 4096).saturating_sub(lead).min(len);
        let end = ((i + 1) * 4096 - lead).min(len);
        let page = ptr.wrapping_add(at);
        let alias = mapped_alias(page).unwrap_or(page.cast_mut());
        return (alias, end - at);
    }
    (ptr.cast_mut(), len)
}

// SAFETY: the boxed bytes, owned.
unsafe impl DmaBuf for alloc::boxed::Box<[u8]> {
    #[inline]
    fn ranges(&self) -> usize {
        heap_ranges(self.as_ptr(), self.len())
    }
    #[inline]
    fn range(&self, i: usize) -> (*mut u8, usize) {
        heap_range(self.as_ptr(), self.len(), i)
    }
}

// SAFETY: the vector's bytes, owned.
unsafe impl DmaBuf for Vec<u8> {
    #[inline]
    fn ranges(&self) -> usize {
        heap_ranges(self.as_ptr(), self.len())
    }
    #[inline]
    fn range(&self, i: usize) -> (*mut u8, usize) {
        heap_range(self.as_ptr(), self.len(), i)
    }
}

/// Bounce pages standing in for a buffer the device cannot reach.
struct Bounce {
    pa: u64,
    bytes: u64,
    owner: Option<Arc<DmaOwner>>,
}

/// What a mapping needs beyond one segment: more segments, bounce pages,
/// a translated mapping, or cache maintenance when it ends. Boxed, so the
/// common mapping stays small: moving a value over 64 bytes costs a
/// `rep movs` here.
struct Spill {
    segments: Vec<Segment>,
    bounce: Option<Bounce>,
    mem: &'static dyn DmaMemory,
    non_coherent: bool,
    /// The domain mapping of a translated tag, unmapped first when the
    /// transfer ends.
    iommu: Option<(Arc<dyn IoDomain>, IoMapping)>,
}

/// A mapping's bus side.
enum Map {
    /// One segment of a coherent device, no bounce pages: nothing to do
    /// when the transfer ends.
    One(Segment),
    Spill(Box<Spill>),
}

/// A buffer the device owns, for transfers in direction `D`, from
/// [`DmaTag::map`]. The CPU gets it back from [`Mapped::unmap`], and only
/// from it: dropped instead, by an attach that fails or a driver that
/// forgets, the buffer is never used again, since nobody said that the
/// device is through with it ([`Mapped::keep`]).
pub struct Mapped<B: DmaBuf, D: Direction> {
    buf: ManuallyDrop<B>,
    map: Map,
    _dir: PhantomData<D>,
}

impl<B: DmaBuf, D: Direction> core::fmt::Debug for Mapped<B, D> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Mapped")
            .field("len", &self.buf.total())
            .field("segments", &self.segments())
            .field("bounced", &self.bounced())
            .finish()
    }
}

impl DmaTag {
    /// Hands `buf` to the device for direction `D`: bounces it if the
    /// device cannot reach it, does the pre-transfer sync, and computes the
    /// segments. On error the buffer comes back.
    #[inline]
    pub fn map<D: Direction, B: DmaBuf>(&self, buf: B) -> Result<Mapped<B, D>, (B, DmaError)> {
        match self.build::<D, B>(&buf) {
            Ok(map) => Ok(Mapped {
                buf: ManuallyDrop::new(buf),
                map,
                _dir: PhantomData,
            }),
            Err(e) => Err((buf, e)),
        }
    }

    #[inline]
    fn build<D: Direction, B: DmaBuf>(&self, buf: &B) -> Result<Map, DmaError> {
        if D::WRITES
            && self.constraints.coherency == Coherency::NonCoherent
            && self.shares_line(buf)
        {
            return self.bounce::<D, B>(buf);
        }
        if let Some(d) = &self.domain {
            return self.build_iommu::<D, B>(buf, d);
        }
        // Nearly every buffer is one range: the loops over the ranges are
        // compiled apart for it.
        match buf.ranges() {
            1 => self.build_direct::<D, B>(buf, 1),
            n => self.build_gather::<D, B>(buf, n),
        }
    }

    /// Whether a cache line at an end of one of `buf`'s ranges also holds
    /// other memory. The CPU may write that memory during the transfer, and
    /// the line's write-back then undoes what a non-snooping device wrote
    /// beside it: such a buffer is bounced (FreeBSD's `cacheline_bounce`).
    fn shares_line<B: DmaBuf>(&self, buf: &B) -> bool {
        let line = self.mem.cache_line();
        (0..buf.ranges()).any(|i| {
            let (ptr, len) = buf.range(i);
            len > 0 && !(ptr.addr().is_multiple_of(line) && len.is_multiple_of(line))
        })
    }

    #[inline(never)]
    fn build_gather<D: Direction, B: DmaBuf>(&self, buf: &B, n: usize) -> Result<Map, DmaError> {
        self.build_direct::<D, B>(buf, n)
    }

    /// [`Self::build`] on an untranslated tag, for a buffer of `ranges`
    /// ranges.
    #[inline(always)]
    fn build_direct<D: Direction, B: DmaBuf>(
        &self,
        buf: &B,
        ranges: usize,
    ) -> Result<Map, DmaError> {
        let c = &self.constraints;
        let mut segments = Segments::new();
        // Direct when every byte is within reach and the start is aligned
        // (later ranges start on page boundaries, so alignment beyond a
        // page needs a single range). The buffer's physical ranges are
        // split into segments as they are found, page by page, across its
        // ranges (adjacent ones join).
        let mut direct = true;
        let mut split_err = None;
        let mut range: Option<(u64, u64)> = None;
        'ranges: for i in 0..ranges {
            let (ptr, len) = buf.range(i);
            let mut off = 0usize;
            while off < len {
                let va = ptr.wrapping_add(off).cast_const();
                let pa = self.phys(va).ok_or(DmaError::BadBuffer)?;
                let in_page = to_usize(PAGE_SIZE - (pa % PAGE_SIZE));
                let n = in_page.min(len - off);
                let n64 = u64::try_from(n).unwrap_or(u64::MAX);
                // A direct tag reaches all RAM (decided once, at creation,
                // as FreeBSD's BUS_DMA_COULD_BOUNCE is).
                let reach = self.backend == Backend::Direct || pa + n64 <= c.limit();
                if !reach || (range.is_none() && pa & (c.align - 1) != 0) {
                    direct = false;
                    break 'ranges;
                }
                range = match range {
                    Some((p, l)) if p + l == pa => Some((p, l + n64)),
                    Some(_) if c.align > PAGE_SIZE => {
                        direct = false;
                        break 'ranges;
                    }
                    Some((p, l)) => {
                        // Keep looking on failure: an unreachable page
                        // later means bouncing, which may need fewer
                        // segments.
                        if split_err.is_none() {
                            split_err = self.split(p, l, &mut segments).err();
                        }
                        Some((pa, n64))
                    }
                    None => Some((pa, n64)),
                };
                off += n;
            }
        }
        if !direct {
            return self.bounce::<D, B>(buf);
        }
        if let Some(e) = split_err {
            return Err(e);
        }
        if let Some((p, l)) = range {
            // The usual buffer is one range that is one segment: no
            // splitting, no merging, no vector.
            let whole = matches!(segments, Segments::None)
                && l > 0
                && l <= c.max_segment
                && c.max_segments > 0
                && c.boundary.is_none_or(|b| (p & (b - 1)) + l <= b);
            if whole {
                segments = Segments::One(Segment { bus: p, len: l });
            } else {
                self.split(p, l, &mut segments)?;
            }
        }
        let non_coherent = c.coherency == Coherency::NonCoherent;
        if non_coherent {
            for i in 0..ranges {
                let (ptr, len) = buf.range(i);
                if D::READS {
                    self.mem.clean(ptr, len);
                } else {
                    self.mem.invalidate(ptr, len);
                }
            }
        }
        Ok(match segments {
            Segments::One(seg) if !non_coherent => Map::One(seg),
            other => self.spill(other.into_vec(), None),
        })
    }

    fn spill(&self, segments: Vec<Segment>, bounce: Option<Bounce>) -> Map {
        Map::Spill(Box::new(Spill {
            segments,
            bounce,
            mem: self.mem,
            non_coherent: self.constraints.coherency == Coherency::NonCoherent,
            iommu: None,
        }))
    }

    /// The IOMMU backend's map: the buffer's physical pages at one range
    /// of bus addresses, as FreeBSD's `iommu_bus_dmamap_load_something`
    /// gives it (a scattered buffer is one segment when the constraints
    /// allow). Bounced instead, through pages the domain maps, when rule
    /// 2 says so, when a page is beyond the domain's reach, when the
    /// start is misaligned, or when the pieces do not meet at page
    /// boundaries.
    #[inline(never)]
    fn build_iommu<D: Direction, B: DmaBuf>(
        &self,
        buf: &B,
        domain: &Arc<dyn IoDomain>,
    ) -> Result<Map, DmaError> {
        let c = &self.constraints;
        let reach = domain.reach();
        let floor = domain.floor();
        let payload = buf.payload_only();
        let page = to_usize(PAGE_SIZE);
        let mut ranges: Vec<(u64, u64)> = Vec::new();
        let mut in_place = true;
        'ranges: for i in 0..buf.ranges() {
            let (ptr, len) = buf.range(i);
            // Rule 2: heap memory only as whole pages of its own.
            if !payload
                && len > 0
                && (!(ptr as usize).is_multiple_of(page) || !len.is_multiple_of(page))
            {
                in_place = false;
                break;
            }
            let mut off = 0usize;
            while off < len {
                let va = ptr.wrapping_add(off).cast_const();
                let pa = self.phys(va).ok_or(DmaError::BadBuffer)?;
                let in_page = to_usize(PAGE_SIZE - (pa % PAGE_SIZE));
                let n = in_page.min(len - off);
                let n64 = u64::try_from(n).unwrap_or(u64::MAX);
                if pa < floor || pa.saturating_add(n64) > reach {
                    in_place = false;
                    break 'ranges;
                }
                match ranges.last_mut() {
                    Some((p, l)) if *p + *l == pa => *l += n64,
                    // The bus side is contiguous only if the pieces meet
                    // at page boundaries.
                    Some((p, l))
                        if (*p + *l).is_multiple_of(PAGE_SIZE) && pa.is_multiple_of(PAGE_SIZE) =>
                    {
                        ranges.push((pa, n64));
                    }
                    Some(_) => {
                        in_place = false;
                        break 'ranges;
                    }
                    None => {
                        // The start's alignment within its page is the
                        // bus address's; beyond a page the domain aligns
                        // a page-aligned start.
                        let misaligned = if c.align > PAGE_SIZE {
                            !pa.is_multiple_of(PAGE_SIZE)
                        } else {
                            pa & (c.align - 1) != 0
                        };
                        if misaligned {
                            in_place = false;
                            break 'ranges;
                        }
                        ranges.push((pa, n64));
                    }
                }
                off += n;
            }
        }
        if !in_place {
            return self.bounce::<D, B>(buf);
        }
        let mut segments = Segments::new();
        let total: u64 = ranges.iter().map(|r| r.1).sum();
        let mapping = if total == 0 {
            None
        } else {
            let m = domain.map(&ranges, D::WRITES, c)?;
            if let Err(e) = self.split(m.addr, total, &mut segments) {
                // The device was never told of it.
                let _ = domain.unmap(&m);
                return Err(e);
            }
            Some((Arc::clone(domain), m))
        };
        let non_coherent = c.coherency == Coherency::NonCoherent;
        if non_coherent {
            for i in 0..buf.ranges() {
                let (ptr, len) = buf.range(i);
                if D::READS {
                    self.mem.clean(ptr, len);
                } else {
                    self.mem.invalidate(ptr, len);
                }
            }
        }
        Ok(Map::Spill(Box::new(Spill {
            segments: segments.into_vec(),
            bounce: None,
            mem: self.mem,
            non_coherent,
            iommu: mapping,
        })))
    }

    /// Bounce: one contiguous allocation within reach. Out of line, so the
    /// direct path stays small enough to inline into drivers.
    #[cold]
    #[inline(never)]
    fn bounce<D: Direction, B: DmaBuf>(&self, buf: &B) -> Result<Map, DmaError> {
        let mem = self.mem;
        let c = &self.constraints;
        let total = buf.total();
        let len = u64::try_from(total).unwrap_or(u64::MAX);
        let align = c.align.max(PAGE_SIZE);
        let alloc = len.next_multiple_of(align);
        let pa = mem
            .alloc_within(alloc, align, self.floor(), self.alloc_limit())
            .ok_or(DmaError::NoMemory)?;
        let bva = mem.virt(pa);
        let non_coherent = c.coherency == Coherency::NonCoherent;
        // For a device that writes and does not snoop, the bytes go along
        // too: every small buffer of such a device comes here, and after a
        // short transfer the rest of it is as the caller had it.
        if D::READS || non_coherent {
            let mut at = 0;
            for i in 0..buf.ranges() {
                let (ptr, n) = buf.range(i);
                // SAFETY: the bounce pages are ours and at least `len`
                // long, which the ranges add up to; the buffer lends `n`
                // readable bytes at `ptr`.
                unsafe { bva.as_ptr().add(at).copy_from_nonoverlapping(ptr, n) };
                at += n;
            }
        }
        if non_coherent {
            // No dirty line is left to be written over what the device
            // writes; `finish` drops the clean ones before the CPU looks.
            mem.clean(bva.as_ptr(), total);
        }
        let mut segments = Segments::new();
        // Translated, the bounce pages are mapped like any buffer (whole
        // pages of their own).
        let mapping = match &self.domain {
            Some(d) if len > 0 => match d.map(&[(pa, len)], D::WRITES, c) {
                Ok(m) => Some((Arc::clone(d), m)),
                Err(e) => {
                    // SAFETY: just allocated, unused.
                    unsafe { mem.free(pa, alloc) };
                    return Err(e);
                }
            },
            _ => None,
        };
        let bus = mapping.as_ref().map_or(pa, |(_, m)| m.addr);
        if let Err(e) = self.split(bus, len, &mut segments) {
            if let Some((d, m)) = &mapping {
                // The device was never told of it.
                let _ = d.unmap(m);
            }
            // SAFETY: just allocated, unused.
            unsafe { mem.free(pa, alloc) };
            return Err(e);
        }
        let mut map = self.spill(
            segments.into_vec(),
            Some(Bounce {
                pa,
                bytes: alloc,
                owner: self.owner.clone(),
            }),
        );
        if let Map::Spill(s) = &mut map {
            s.iommu = mapping;
        }
        Ok(map)
    }
}

impl<B: DmaBuf, D: Direction> Mapped<B, D> {
    /// The bus segments to program into the device.
    #[must_use]
    pub fn segments(&self) -> &[Segment] {
        match &self.map {
            Map::One(seg) => core::slice::from_ref(seg),
            Map::Spill(s) => &s.segments,
        }
    }

    /// Whether the buffer went through bounce pages.
    #[must_use]
    pub fn bounced(&self) -> bool {
        matches!(&self.map, Map::Spill(s) if s.bounce.is_some())
    }

    /// Takes the buffer back after the transfer: copies bounced data in
    /// (if the device wrote), does the post-transfer sync, and frees the
    /// bounce pages. The device is through with it: the transfer ended, or
    /// the device is known to have stopped (`StopCx::has_stopped`).
    #[inline]
    pub fn unmap(self) -> B {
        let Self { buf, map, .. } = self;
        let mut buf = ManuallyDrop::into_inner(buf);
        if let Map::Spill(s) = map {
            Self::finish(&mut buf, *s);
        }
        buf
    }

    /// Gives the buffer up: the device did not confirm that it stopped, and
    /// may still use it, so nothing else does until the next boot
    /// ([`quarantined_bytes`]).
    #[cold]
    pub fn keep(self) {
        owner::kept(self.buf.total());
    }

    #[cold]
    fn finish(buf: &mut B, s: Spill) {
        let mem = s.mem;
        // Strict: out of the device's reach before the CPU looks. The
        // caller's own buffer goes back to it either way: the transfer is
        // over by its word.
        let reach = s.iommu.as_ref().map(|(d, m)| d.unmap(m));
        if let Some(b) = s.bounce {
            let bva = mem.virt(b.pa);
            if D::WRITES {
                if s.non_coherent {
                    mem.invalidate(bva.as_ptr(), buf.total());
                }
                let mut at = 0;
                for i in 0..buf.ranges() {
                    let (ptr, n) = buf.range(i);
                    // SAFETY: the bounce pages hold every range's bytes,
                    // in order; the buffer lends `n` writable bytes at
                    // `ptr` while it is mapped for reading into.
                    unsafe { ptr.copy_from_nonoverlapping(bva.as_ptr().add(at), n) };
                    at += n;
                }
            }
            let block = Block {
                mem,
                pa: b.pa,
                bytes: b.bytes,
            };
            give_back(block, reach, b.owner.as_ref());
        } else if D::WRITES && s.non_coherent {
            for i in 0..buf.ranges() {
                let (ptr, n) = buf.range(i);
                mem.invalidate(ptr, n);
            }
        }
    }
}

/// Fixed-size buffers allocated within a device's reach in advance, for
/// steady-state I/O without allocation (receive buffers, PRP lists).
pub struct DmaPool {
    tag: DmaTag,
    size: u64,
    /// Free buffers: physical and bus address.
    free: sync::SpinLock<Vec<(u64, u64)>>,
    /// The chunks: physical address, bytes, and the translated mapping.
    chunks: Vec<(u64, u64, Option<IoMapping>)>,
}

impl core::fmt::Debug for DmaPool {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("DmaPool")
            .field("size", &self.size)
            .field("free", &self.free.lock().len())
            .finish()
    }
}

/// A buffer from a [`DmaPool`]; returns itself on drop.
pub struct PoolBuf<'p> {
    pool: &'p DmaPool,
    pa: u64,
    bus: u64,
}

impl core::fmt::Debug for PoolBuf<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "PoolBuf({:#x})", self.pa)
    }
}

impl DmaPool {
    /// `count` buffers of `size` bytes (rounded up to the tag's alignment),
    /// carved from page-sized or larger chunks within reach. A buffer never
    /// crosses a page unless it is larger than one. Translated, each chunk
    /// is mapped once, for the pool's life (docs/drivers/iommu.md §4.5).
    pub fn new(tag: &DmaTag, size: u64, count: usize) -> Result<Self, DmaError> {
        let size = size.max(1).next_multiple_of(tag.constraints.align.max(8));
        let per_chunk = if size >= PAGE_SIZE {
            1
        } else {
            PAGE_SIZE / size
        };
        let align = tag.constraints.align.max(PAGE_SIZE);
        let chunk_bytes = if size >= PAGE_SIZE { size } else { PAGE_SIZE }.next_multiple_of(align);
        let mut pool = Self {
            tag: tag.clone(),
            size,
            free: sync::SpinLock::new(Vec::with_capacity(count)),
            chunks: Vec::new(),
        };
        let mut made = 0;
        while made < count {
            let pa = tag
                .block_for_life(chunk_bytes, align)
                .ok_or(DmaError::NoMemory)?;
            let mapping = match &tag.domain {
                Some(d) => match d.map(&[(pa, chunk_bytes)], true, &tag.constraints) {
                    Ok(m) => Some(m),
                    Err(e) => {
                        // SAFETY: just allocated, unused.
                        unsafe { tag.mem.free(pa, chunk_bytes) };
                        return Err(e);
                    }
                },
                None => None,
            };
            let bus = mapping.map_or(pa, |m| m.addr);
            pool.chunks.push((pa, chunk_bytes, mapping));
            let mut free = pool.free.lock();
            for k in 0..per_chunk {
                if made == count {
                    break;
                }
                free.push((pa + k * size, bus + k * size));
                made += 1;
            }
        }
        Ok(pool)
    }

    /// Takes a buffer, or `None` when all are in use.
    pub fn take(&self) -> Option<PoolBuf<'_>> {
        let (pa, bus) = self.free.lock().pop()?;
        Some(PoolBuf {
            pool: self,
            pa,
            bus,
        })
    }

    /// The buffer size.
    #[must_use]
    pub fn size(&self) -> u64 {
        self.size
    }
}

impl Drop for DmaPool {
    fn drop(&mut self) {
        for &(pa, bytes, mapping) in &self.chunks {
            // Every PoolBuf borrows the pool, so none outlives it.
            let block = Block {
                mem: self.tag.mem,
                pa,
                bytes,
            };
            let reach = match (&self.tag.domain, mapping) {
                (Some(d), Some(m)) => Some(d.unmap(&m)),
                _ => None,
            };
            give_back(block, reach, self.tag.owner.as_ref());
        }
    }
}

impl PoolBuf<'_> {
    /// The bus address.
    #[must_use]
    pub fn bus_addr(&self) -> u64 {
        self.bus
    }

    /// The buffer's bytes (the CPU's view between transfers).
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        let va = self.pool.tag.mem.virt(self.pa);
        // SAFETY: a pool buffer of `size` bytes, ours while we hold it.
        unsafe { core::slice::from_raw_parts(va.as_ptr(), to_usize(self.pool.size)) }
    }

    /// The buffer's bytes, writable.
    pub fn bytes_mut(&mut self) -> &mut [u8] {
        let va = self.pool.tag.mem.virt(self.pa);
        // SAFETY: as above, and we hold it exclusively.
        unsafe { core::slice::from_raw_parts_mut(va.as_ptr(), to_usize(self.pool.size)) }
    }
}

impl Drop for PoolBuf<'_> {
    fn drop(&mut self) {
        self.pool.free.lock().push((self.pa, self.bus));
    }
}

mod owner;
#[cfg(test)]
mod tests;

use owner::Block;
pub use owner::{DmaOwner, Lent, quarantined_bytes};

/// What modules import from here that only this crate can name.
pub(crate) fn exports() {
    export::keep!(
        DmaTag::block_for_life,
        DmaTag::alloc_limit,
        DmaTag::floor,
        DmaOwner::stopped,
        DmaOwner::stopping,
        Lent::new,
        Lent::take_back,
        <Lent as core::fmt::Debug>::fmt,
        give_back,
        owner::kept,
        alloc::vec::Vec::<u64>::push,
        core::ptr::drop_in_place::<alloc::sync::Arc<dyn IoDomain>>,
    );
}
