// SPDX-License-Identifier: BSD-2-Clause
//! The C's memory (docs/ZFS.md §5.3), over the kernel heap: `kmem_alloc`, the C library's
//! `malloc` for the FreeBSD files built as it builds them, and `kmem_cache`.
//!
//! `kmem_free` gives the size it took, as OpenZFS's allocators ask, and it is trusted. A debug
//! build writes each size before its block and checks it, but for blocks aligned to a page,
//! where that would take a page more. Nothing is kept in a table, which would have to
//! allocate where a thread may not wait.
//!
//! Behavior reference: `kmem_alloc(9F)`, `kmem_cache_create(9F)`, `malloc(9)`.

use alloc::alloc::{alloc, dealloc};
use core::alloc::Layout;
use core::ffi::{c_char, c_int, c_void};
use core::ptr;
use core::sync::atomic::{AtomicUsize, Ordering};

use sched::Sleepable;

// SAFETY: the kernel defines these with these signatures (kernel/src/exports.rs), and both
// are of one build.
unsafe extern "Rust" {
    fn abyss_alloc_wait(s: &Sleepable, layout: Layout) -> *mut u8;
    safe fn abyss_page_counts() -> (u64, u64);
}

/// sys/kmem.h's flags.
pub(crate) const KM_SLEEP: c_int = 0x0002;
const KM_NOSLEEP: c_int = 0x0001;
pub(crate) const KM_ZERO: c_int = 0x0100;

const PAGE: usize = 4096;

/// Allocations not freed, and their bytes.
static COUNT: AtomicUsize = AtomicUsize::new(0);
static BYTES: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn outstanding() -> (usize, usize) {
    (COUNT.load(Ordering::Relaxed), BYTES.load(Ordering::Relaxed))
}

/// `kmem_zalloc(size, KM_SLEEP)`, for the operating-system layer's own blocks, which the
/// ledger then counts.
///
/// # Safety
/// The caller may sleep.
#[must_use]
pub unsafe fn allocate(size: usize) -> *mut u8 {
    take(size, 0, KM_SLEEP | KM_ZERO)
}

/// `kmem_alloc(size, KM_NOSLEEP)`, which may give null: for a caller that must not wait, as
/// FreeBSD's `malloc(9)` with `M_NOWAIT` is used.
#[must_use]
pub fn allocate_nowait(size: usize) -> *mut u8 {
    take(size, 0, KM_NOSLEEP)
}

/// Frees what [`allocate`] or [`allocate_nowait`] gave for `size`.
///
/// # Safety
/// `p` came from `allocate(size)` or `allocate_nowait(size)` and is not used again.
pub unsafe fn release(p: *mut u8, size: usize) {
    // SAFETY: the caller's contract.
    unsafe { give(p, size, 0) };
}

/// The layout of `size` bytes, which a free works out again: page aligned when it is whole
/// pages, as the slab allocators OpenZFS is written for give.
fn layout(size: usize, align: usize) -> Layout {
    let size = size.max(1);
    let align = if align != 0 {
        align.max(8)
    } else if size.is_multiple_of(PAGE) {
        PAGE
    } else {
        16
    };
    Layout::from_size_align(size, align).expect("zfs: an allocation no layout describes")
}

/// Allocates for `layout`, waiting until there is memory; a `KM_SLEEP` or `TQ_SLEEP` caller's.
///
/// # Safety
/// The caller may sleep, and `layout`'s size is not zero.
pub(crate) unsafe fn alloc_wait(layout: Layout) -> *mut u8 {
    // SAFETY: the caller's contract.
    unsafe { abyss_alloc_wait(&Sleepable::assume(), layout) }
}

/// The bytes before a block that hold its size in a debug build, and the layout of the whole.
fn whole(block: Layout) -> (Layout, usize) {
    if !cfg!(debug_assertions) || block.align() >= PAGE {
        return (block, 0);
    }
    let header = block.align();
    let layout = Layout::from_size_align(block.size() + header, header)
        .expect("zfs: an allocation no layout describes");
    (layout, header)
}

/// Allocates `size` bytes as `flags` say: null only for `KM_NOSLEEP`.
pub(crate) fn take(size: usize, align: usize, flags: c_int) -> *mut u8 {
    let (layout, header) = whole(layout(size, align));
    let p = if flags & KM_NOSLEEP != 0 {
        // SAFETY: the layout's size is not zero.
        sched::no_wait(|| unsafe { alloc(layout) })
    } else {
        // SAFETY: a `KM_SLEEP` caller is a thread that may sleep, by C's contract for it,
        // and the size is not zero.
        unsafe { alloc_wait(layout) }
    };
    if p.is_null() {
        return p;
    }
    // SAFETY: the layout is the header and then the block, aligned for a word.
    let p = unsafe {
        if header != 0 {
            p.cast::<usize>().write(size);
        }
        p.add(header)
    };
    if flags & KM_ZERO != 0 {
        // SAFETY: `size` bytes of it were just allocated.
        unsafe { p.write_bytes(0, size) };
    }
    COUNT.fetch_add(1, Ordering::Relaxed);
    BYTES.fetch_add(size, Ordering::Relaxed);
    p
}

/// Frees what [`take`] gave for the same `size` and `align`.
///
/// # Safety
/// `p` is null or came from `take(size, align, _)`, and is not used again.
pub(crate) unsafe fn give(p: *mut u8, size: usize, align: usize) {
    if p.is_null() {
        return;
    }
    let (layout, header) = whole(layout(size, align));
    // SAFETY: by the caller's contract the block is `header` bytes into its allocation.
    let p = unsafe { p.sub(header) };
    if header != 0 {
        // SAFETY: the word `take` wrote there.
        let made = unsafe { p.cast::<usize>().read() };
        assert!(
            made == size,
            "zfs: a block of {made} bytes freed with {size}"
        );
    }
    COUNT.fetch_sub(1, Ordering::Relaxed);
    BYTES.fetch_sub(size, Ordering::Relaxed);
    // SAFETY: the caller's contract: the layout is the one it was allocated with.
    unsafe { dealloc(p, layout) };
}

#[unsafe(no_mangle)]
extern "C" fn zfs_kmem_alloc(size: usize, flags: c_int) -> *mut u8 {
    take(size, 0, flags)
}

/// # Safety
/// As `kmem_free(9F)`: what was allocated, with its size.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_kmem_free(p: *mut u8, size: usize) {
    // SAFETY: the caller's contract.
    unsafe { give(p, size, 0) };
}

/// The bytes before a `malloc`'s block, which hold its size for `free`, which is not told it.
const HEADER: usize = 16;

fn heap_alloc(size: usize) -> *mut u8 {
    let Some(whole) = size.checked_add(HEADER) else {
        return ptr::null_mut();
    };
    let p = take(whole, HEADER, 0);
    // SAFETY: `whole` bytes, aligned for the size's own word.
    unsafe {
        p.cast::<usize>().write(whole);
        p.add(HEADER)
    }
}

#[unsafe(no_mangle)]
extern "C" fn malloc(size: usize) -> *mut u8 {
    heap_alloc(size)
}

#[unsafe(no_mangle)]
extern "C" fn calloc(n: usize, size: usize) -> *mut u8 {
    let Some(bytes) = n.checked_mul(size) else {
        return ptr::null_mut();
    };
    let p = heap_alloc(bytes);
    if !p.is_null() {
        // SAFETY: `bytes` were just allocated.
        unsafe { p.write_bytes(0, bytes) };
    }
    p
}

/// # Safety
/// As C's `free`.
#[unsafe(no_mangle)]
unsafe extern "C" fn free(p: *mut u8) {
    if p.is_null() {
        return;
    }
    // SAFETY: `malloc` and `calloc` put the whole size `HEADER` bytes before what they gave.
    unsafe {
        let block = p.sub(HEADER);
        give(block, block.cast::<usize>().read(), HEADER);
    }
}

/// A string of exactly `text` and its NUL, for `kmem_strfree` to free.
fn string(text: &[u8]) -> *mut u8 {
    let p = take(text.len() + 1, 0, 0);
    // SAFETY: that many bytes were just allocated.
    unsafe {
        ptr::copy_nonoverlapping(text.as_ptr(), p, text.len());
        p.add(text.len()).write(0);
    }
    p
}

/// # Safety
/// `s` is a string.
#[unsafe(no_mangle)]
unsafe extern "C" fn kmem_strdup(s: *const c_char) -> *mut u8 {
    // SAFETY: the caller's contract.
    string(unsafe { core::ffi::CStr::from_ptr(s) }.to_bytes())
}

/// # Safety
/// As `kmem_vasprintf(9F)`.
#[unsafe(no_mangle)]
unsafe extern "C" fn kmem_vasprintf(
    format: *const c_char,
    mut ap: core::ffi::VaList<'_>,
) -> *mut u8 {
    // SAFETY: the caller's contract.
    string(&unsafe { crate::print::text(format, &mut ap) })
}

#[unsafe(no_mangle)]
extern "C" fn zfs_physmem() -> u64 {
    abyss_page_counts().1
}

#[unsafe(no_mangle)]
extern "C" fn zfs_freemem() -> u64 {
    abyss_page_counts().0
}

#[unsafe(no_mangle)]
extern "C" fn kmem_size() -> u64 {
    abyss_page_counts().1 * PAGE as u64
}

#[unsafe(no_mangle)]
extern "C" fn kmem_used() -> u64 {
    let (free, all) = abyss_page_counts();
    all.saturating_sub(free) * PAGE as u64
}

/// `int (*)(void *, void *, int)` and `void (*)(void *, void *)`.
type Constructor = unsafe extern "C" fn(*mut c_void, *mut c_void, c_int) -> c_int;
type Destructor = unsafe extern "C" fn(*mut c_void, *mut c_void);

/// C's `kmem_cache_t`. The kernel heap caches per processor, so this keeps no objects: each
/// is constructed when it is taken and destroyed when it is given back.
pub(crate) struct Cache {
    size: usize,
    align: usize,
    constructor: Option<Constructor>,
    destructor: Option<Destructor>,
    private: *mut c_void,
    live: AtomicUsize,
}

#[unsafe(no_mangle)]
extern "C" fn kmem_cache_create(
    _name: *const c_char,
    size: usize,
    align: usize,
    constructor: Option<Constructor>,
    destructor: Option<Destructor>,
    _reclaim: *const c_void,
    private: *mut c_void,
    _vmem: *const c_void,
    _flags: c_int,
) -> *mut Cache {
    let cache = take(size_of::<Cache>(), 0, 0).cast::<Cache>();
    // SAFETY: just allocated, for one.
    unsafe {
        cache.write(Cache {
            size,
            align,
            constructor,
            destructor,
            private,
            live: AtomicUsize::new(0),
        });
    }
    cache
}

/// # Safety
/// `cache` came from `kmem_cache_create`, has no object out, and is not used again.
#[unsafe(no_mangle)]
unsafe extern "C" fn kmem_cache_destroy(cache: *mut Cache) {
    // SAFETY: the caller's contract.
    unsafe {
        let live = (*cache).live.load(Ordering::Relaxed);
        assert!(live == 0, "zfs: a cache destroyed with {live} objects out");
        give(cache.cast(), size_of::<Cache>(), 0);
    }
}

#[unsafe(no_mangle)]
extern "C" fn kmem_cache_alloc(cache: &Cache, flags: c_int) -> *mut u8 {
    let p = take(cache.size, cache.align, flags & !KM_ZERO);
    if p.is_null() {
        return p;
    }
    if let Some(constructor) = cache.constructor {
        // SAFETY: the cache's creator gave it for objects of this size, with this argument.
        if unsafe { constructor(p.cast(), cache.private, flags) } != 0 {
            // SAFETY: just allocated so.
            unsafe { give(p, cache.size, cache.align) };
            return ptr::null_mut();
        }
    }
    cache.live.fetch_add(1, Ordering::Relaxed);
    p
}

/// # Safety
/// `p` came from `kmem_cache_alloc` of `cache` and is not used again.
#[unsafe(no_mangle)]
unsafe extern "C" fn kmem_cache_free(cache: &Cache, p: *mut u8) {
    // As `uma_zfree(9)`: null is nothing to free.
    if p.is_null() {
        return;
    }
    if let Some(destructor) = cache.destructor {
        // SAFETY: the object was constructed, and is destroyed once.
        unsafe { destructor(p.cast(), cache.private) };
    }
    cache.live.fetch_sub(1, Ordering::Relaxed);
    // SAFETY: the caller's contract.
    unsafe { give(p, cache.size, cache.align) };
}

#[unsafe(no_mangle)]
extern "C" fn spl_kmem_cache_entry_size(cache: &Cache) -> u64 {
    cache.size as u64
}

#[unsafe(no_mangle)]
extern "C" fn spl_kmem_cache_inuse(cache: &Cache) -> u64 {
    cache.live.load(Ordering::Relaxed) as u64
}

#[unsafe(no_mangle)]
extern "C" fn kmem_cache_reap_active() -> c_int {
    0
}

/// The heap keeps no objects of a cache's own to give back.
#[unsafe(no_mangle)]
extern "C" fn kmem_cache_reap_now(_cache: &Cache) {}

/// Objects do not move (FreeBSD's is as empty).
#[unsafe(no_mangle)]
extern "C" fn kmem_cache_set_move(_cache: &Cache, _move: *const c_void) {}

#[unsafe(no_mangle)]
extern "C" fn kmem_debugging() -> c_int {
    0
}
