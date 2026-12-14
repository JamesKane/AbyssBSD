// SPDX-License-Identifier: BSD-2-Clause
//! The buffers the cache keeps blocks in (`abd_t`): a scattered one is an array of pages, a
//! linear one a single allocation, which the portable abd.c makes.
//!
//! The C's `abd_t` is read and written at offsets modules/zfs/c/os_layer.c asserts or hands
//! over, since its shape changes with `ZFS_DEBUG`. Scattered buffers over pages that are not
//! their own, which direct input and output make, come with it (not in Z1).
//!
//! The statistics FreeBSD keeps here, `kstat.zfs.misc.abdstats`, are not kept yet.
//!
//! Behavior reference: OpenZFS's module/os/freebsd/zfs/abd_os.c.

use core::ffi::{c_int, c_void};
use core::sync::atomic::{AtomicI32, AtomicPtr, Ordering};

const PAGE: usize = 4096;
/// `zfs_abd_scatter_min_size`: what is smaller is linear.
const SCATTER_LEAST: usize = PAGE + 1;
/// `SPA_MAXBLOCKSIZE`, 16 MiB.
const MAX_BLOCK: usize = 1 << 24;

const FLAG_LINEAR: u32 = 1 << 0;
const FLAG_OWNER: u32 = 1 << 1;
const FLAG_GANG: u32 = 1 << 6;

const ABDSTAT_INCR: c_int = 0;

/// The C's `abd_t`, of which only the address is known here.
#[repr(C)]
struct Abd {
    flags: u32,
    size: u32,
}

/// `struct abd_iter` (its offsets are asserted in os_layer.c).
#[repr(C)]
struct Iter {
    address: *mut u8,
    length: usize,
    /// The union's third word, which only Linux's pages use.
    unused: usize,
    abd: *mut Abd,
    position: usize,
    offset: usize,
    mapping: *mut c_void,
}

const _: () = assert!(size_of::<Iter>() == 56);

// SAFETY: modules/zfs/c/os_layer.c defines these constants and functions, and the portable
// abd.c and zio.c the others, with these signatures. The constants are never written, and
// the word C may write is read as an atomic of its size, so they are declared safe.
unsafe extern "C" {
    safe static zfs_abyss_abd_size: usize;
    safe static zfs_abyss_abd_union: usize;
    safe static zfs_abd_scatter_enabled: AtomicI32;
    fn zfs_abyss_abd_waste(bytes: i64);
    fn zfs_abyss_abd_lent(abd: *mut Abd, n: usize, buffer: *const u8, lent: c_int);
    fn abd_alloc_struct(size: usize) -> *mut Abd;
    fn abd_free_struct(abd: *mut Abd);
    fn abd_alloc_linear(size: usize, is_metadata: c_int) -> *mut Abd;
    fn abd_to_buf(abd: *mut Abd) -> *mut u8;
    fn abd_copy_to_buf_off(buffer: *mut u8, abd: *mut Abd, off: usize, size: usize);
    fn abd_copy_from_buf_off(abd: *mut Abd, buffer: *const u8, off: usize, size: usize);
    fn abd_cmp_buf_off(abd: *mut Abd, buffer: *const u8, off: usize, size: usize) -> c_int;
    fn zio_buf_alloc(size: usize) -> *mut u8;
    fn zio_buf_free(buffer: *mut u8, size: usize);
}

/// The scattered buffer of `SPA_MAXBLOCKSIZE` whose every page is one page of zeros.
#[unsafe(no_mangle)]
static abd_zero_scatter: AtomicPtr<Abd> = AtomicPtr::new(core::ptr::null_mut());
/// That page.
static ZEROS: AtomicPtr<u8> = AtomicPtr::new(core::ptr::null_mut());

fn pages_for(bytes: usize) -> usize {
    bytes.div_ceil(PAGE)
}

/// A page, page aligned.
///
/// # Safety
/// The caller may sleep.
unsafe fn page() -> *mut u8 {
    // SAFETY: the caller's contract.
    unsafe { zfs_spl::allocate(PAGE) }
}

/// # Safety
/// `abd` points to an `abd_t`.
unsafe fn flags(abd: *const Abd) -> u32 {
    // SAFETY: the caller's contract.
    unsafe { (*abd).flags }
}

/// # Safety
/// As [`flags`].
unsafe fn size(abd: *const Abd) -> usize {
    // SAFETY: the caller's contract.
    unsafe { (*abd).size as usize }
}

/// A scattered buffer's offset into its first page (`abd_scatter.abd_offset`).
///
/// # Safety
/// `abd` points to a scattered `abd_t`.
unsafe fn offset(abd: *mut Abd) -> *mut u32 {
    // SAFETY: the caller's contract.
    unsafe { abd.byte_add(zfs_abyss_abd_union).cast() }
}

/// A scattered buffer's pages (`abd_scatter.abd_chunks`).
///
/// # Safety
/// As [`offset`].
unsafe fn chunks(abd: *mut Abd) -> *mut *mut u8 {
    // SAFETY: the caller's contract; the array follows the offset, aligned for pointers.
    unsafe { abd.byte_add(zfs_abyss_abd_union + 8).cast() }
}

/// A linear buffer's memory (`abd_linear.abd_buf`).
///
/// # Safety
/// `abd` points to a linear `abd_t`.
unsafe fn linear(abd: *mut Abd) -> *mut u8 {
    // SAFETY: the caller's contract.
    unsafe { abd.byte_add(zfs_abyss_abd_union).cast::<*mut u8>().read() }
}

/// The pages a scattered buffer spans.
///
/// # Safety
/// As [`offset`].
unsafe fn chunk_count(abd: *mut Abd) -> usize {
    // SAFETY: the caller's contract.
    unsafe { pages_for(offset(abd).read() as usize + size(abd)) }
}

/// The bytes of the structure for `chunk_count` pages.
fn struct_bytes(chunk_count: usize) -> usize {
    let array = zfs_abyss_abd_union + 8 + chunk_count * size_of::<*mut u8>();
    array.max(zfs_abyss_abd_size)
}

#[unsafe(no_mangle)]
extern "C" fn abd_size_alloc_linear(bytes: usize) -> c_int {
    (zfs_abd_scatter_enabled.load(Ordering::Relaxed) == 0 || bytes < SCATTER_LEAST).into()
}

/// # Safety
/// The caller may sleep.
#[unsafe(no_mangle)]
unsafe extern "C" fn abd_alloc_struct_impl(bytes: usize) -> *mut Abd {
    // SAFETY: the caller's contract.
    unsafe { zfs_spl::allocate(struct_bytes(pages_for(bytes))) }.cast()
}

/// # Safety
/// `abd` came from [`abd_alloc_struct_impl`], its flags, size and offset still saying what.
#[unsafe(no_mangle)]
unsafe extern "C" fn abd_free_struct_impl(abd: *mut Abd) {
    // SAFETY: the caller's contract.
    unsafe {
        let count = if flags(abd) & (FLAG_LINEAR | FLAG_GANG) != 0 {
            0
        } else {
            chunk_count(abd)
        };
        zfs_spl::release(abd.cast(), struct_bytes(count));
    }
}

/// # Safety
/// `abd` was allocated for a scattered buffer of `bytes`.
#[unsafe(no_mangle)]
unsafe extern "C" fn abd_alloc_chunks(abd: *mut Abd, bytes: usize) {
    for i in 0..pages_for(bytes) {
        // SAFETY: the caller's contract: the array holds that many, and it may sleep.
        unsafe { chunks(abd).add(i).write(page()) };
    }
}

/// # Safety
/// `abd` is a scattered buffer that owns its pages, and they are not used again.
#[unsafe(no_mangle)]
unsafe extern "C" fn abd_free_chunks(abd: *mut Abd) {
    // SAFETY: the caller's contract.
    unsafe {
        for i in 0..chunk_count(abd) {
            zfs_spl::release(chunks(abd).add(i).read(), PAGE);
        }
    }
}

/// # Safety
/// `abd` is a scattered buffer.
#[unsafe(no_mangle)]
unsafe extern "C" fn abd_update_scatter_stats(abd: *mut Abd, how: c_int) {
    // SAFETY: the caller's contract.
    let waste = unsafe { chunk_count(abd) * PAGE - size(abd) };
    let waste = i64::try_from(waste).unwrap_or(0);
    // SAFETY: the C's own accounting, which takes any amount.
    unsafe { zfs_abyss_abd_waste(if how == ABDSTAT_INCR { waste } else { -waste }) };
}

#[unsafe(no_mangle)]
extern "C" fn abd_update_linear_stats(_abd: *mut Abd, _how: c_int) {}

/// # Safety
/// `abd` is a scattered buffer.
#[unsafe(no_mangle)]
unsafe extern "C" fn abd_verify_scatter(abd: *mut Abd) {
    // SAFETY: the caller's contract.
    unsafe {
        debug_assert!((offset(abd).read() as usize) < PAGE);
        for i in 0..chunk_count(abd) {
            debug_assert!(!chunks(abd).add(i).read().is_null());
        }
    }
}

/// # Safety
/// The caller may sleep.
#[unsafe(no_mangle)]
unsafe extern "C" fn abd_alloc_for_io(bytes: usize, is_metadata: c_int) -> *mut Abd {
    // SAFETY: the C's allocator of a linear buffer, for a caller that may sleep.
    unsafe { abd_alloc_linear(bytes, is_metadata) }
}

/// A scattered buffer that looks into `from` at `off`, for `bytes`, in `into` if it is big
/// enough.
///
/// # Safety
/// `from` is a scattered buffer of at least `off + bytes`, and `into` null or a buffer's
/// structure of at least `sizeof (abd_t)`.
#[unsafe(no_mangle)]
unsafe extern "C" fn abd_get_offset_scatter(
    into: *mut Abd,
    from: *mut Abd,
    off: usize,
    bytes: usize,
) -> *mut Abd {
    // SAFETY: the caller's contract.
    unsafe {
        let start = offset(from).read() as usize + off;
        let count = pages_for(start % PAGE + bytes);
        let into = if !into.is_null() && struct_bytes(count) <= zfs_abyss_abd_size {
            into
        } else {
            abd_alloc_struct(count * PAGE)
        };
        offset(into).write(u32::try_from(start % PAGE).expect("below a page"));
        core::ptr::copy_nonoverlapping(chunks(from).add(start / PAGE), chunks(into), count);
        into
    }
}

/// # Safety
/// `iter` is good for writing and `abd` a buffer that is not a gang.
#[unsafe(no_mangle)]
unsafe extern "C" fn abd_iter_init(iter: *mut Iter, abd: *mut Abd) {
    // SAFETY: the caller's contract.
    unsafe {
        iter.write(Iter {
            address: core::ptr::null_mut(),
            length: 0,
            unused: 0,
            abd,
            position: 0,
            offset: 0,
            mapping: core::ptr::null_mut(),
        });
    }
}

/// # Safety
/// `iter` was initialized and its buffer lives.
unsafe fn at_end(iter: *const Iter) -> bool {
    // SAFETY: the caller's contract.
    unsafe { (*iter).position == size((*iter).abd) }
}

/// # Safety
/// As [`at_end`].
#[unsafe(no_mangle)]
unsafe extern "C" fn abd_iter_at_end(iter: *const Iter) -> c_int {
    // SAFETY: the caller's contract.
    unsafe { at_end(iter) }.into()
}

/// # Safety
/// As [`at_end`], with nothing mapped.
#[unsafe(no_mangle)]
unsafe extern "C" fn abd_iter_advance(iter: *mut Iter, bytes: usize) {
    // SAFETY: the caller's contract.
    unsafe {
        debug_assert!((*iter).address.is_null());
        if !at_end(iter) {
            (*iter).position += bytes;
        }
    }
}

/// Points the iterator at what is contiguous from its position.
///
/// # Safety
/// As [`abd_iter_advance`].
#[unsafe(no_mangle)]
unsafe extern "C" fn abd_iter_map(iter: *mut Iter) {
    // SAFETY: the caller's contract.
    unsafe {
        debug_assert!((*iter).address.is_null());
        if at_end(iter) {
            return;
        }
        let abd = (*iter).abd;
        let position = (*iter).position;
        let left = size(abd) - position;
        if flags(abd) & FLAG_LINEAR != 0 {
            (*iter).address = linear(abd).add(position);
            (*iter).length = left;
        } else {
            let at = offset(abd).read() as usize + position;
            (*iter).address = chunks(abd).add(at / PAGE).read().add(at % PAGE);
            (*iter).length = left.min(PAGE - at % PAGE);
        }
    }
}

/// # Safety
/// As [`at_end`].
#[unsafe(no_mangle)]
unsafe extern "C" fn abd_iter_unmap(iter: *mut Iter) {
    // SAFETY: the caller's contract.
    unsafe {
        (*iter).address = core::ptr::null_mut();
        (*iter).length = 0;
    }
}

/// The pages come from the kernel heap, which keeps no cache of them to reap.
#[unsafe(no_mangle)]
extern "C" fn abd_cache_reap_now() {}

/// A flat buffer of `n` bytes for `abd`: its own memory if it is linear, else one to be
/// given back, of unknown contents.
///
/// # Safety
/// `abd` is a buffer of at least `n` bytes, and the caller may sleep.
#[unsafe(no_mangle)]
unsafe extern "C" fn abd_borrow_buf(abd: *mut Abd, n: usize) -> *mut u8 {
    // SAFETY: the caller's contract.
    unsafe {
        let buffer = if flags(abd) & FLAG_LINEAR != 0 {
            abd_to_buf(abd)
        } else {
            zio_buf_alloc(n)
        };
        zfs_abyss_abd_lent(abd, n, buffer, 1);
        buffer
    }
}

/// # Safety
/// As [`abd_borrow_buf`].
#[unsafe(no_mangle)]
unsafe extern "C" fn abd_borrow_buf_copy(abd: *mut Abd, n: usize) -> *mut u8 {
    // SAFETY: the caller's contract.
    unsafe {
        let buffer = abd_borrow_buf(abd, n);
        if flags(abd) & FLAG_LINEAR == 0 {
            abd_copy_to_buf_off(buffer, abd, 0, n);
        }
        buffer
    }
}

/// Gives back a borrowed buffer whose contents were not changed.
///
/// # Safety
/// `buffer` was borrowed from `abd` for `n` bytes, and is not used again.
#[unsafe(no_mangle)]
unsafe extern "C" fn abd_return_buf(abd: *mut Abd, buffer: *mut u8, n: usize) {
    // SAFETY: the caller's contract.
    unsafe {
        zfs_abyss_abd_lent(abd, n, buffer, 0);
        if flags(abd) & FLAG_LINEAR != 0 {
            debug_assert!(buffer == abd_to_buf(abd));
        } else {
            debug_assert!(flags(abd) & FLAG_GANG != 0 || abd_cmp_buf_off(abd, buffer, 0, n) == 0);
            zio_buf_free(buffer, n);
        }
    }
}

/// Gives back a borrowed buffer, taking its contents.
///
/// # Safety
/// As [`abd_return_buf`].
#[unsafe(no_mangle)]
unsafe extern "C" fn abd_return_buf_copy(abd: *mut Abd, buffer: *mut u8, n: usize) {
    // SAFETY: the caller's contract.
    unsafe {
        if flags(abd) & FLAG_LINEAR == 0 {
            abd_copy_from_buf_off(abd, buffer, 0, n);
        }
        abd_return_buf(abd, buffer, n);
    }
}

#[unsafe(no_mangle)]
extern "C" fn abd_init() {
    // SAFETY: `dmu_init` is a thread that may sleep; the structure is the C's own, filled as
    // it expects a scattered buffer that owns what it shows.
    unsafe {
        let zeros = page();
        ZEROS.store(zeros, Ordering::Release);
        let abd = abd_alloc_struct(MAX_BLOCK);
        (*abd).flags |= FLAG_OWNER;
        (*abd).size = u32::try_from(MAX_BLOCK).expect("16 MiB");
        offset(abd).write(0);
        for i in 0..pages_for(MAX_BLOCK) {
            chunks(abd).add(i).write(zeros);
        }
        abd_zero_scatter.store(abd, Ordering::Release);
    }
}

#[unsafe(no_mangle)]
extern "C" fn abd_fini() {
    let abd = abd_zero_scatter.swap(core::ptr::null_mut(), Ordering::AcqRel);
    let zeros = ZEROS.swap(core::ptr::null_mut(), Ordering::AcqRel);
    // SAFETY: what `abd_init` made, with nothing left that looks into it.
    unsafe {
        abd_free_struct(abd);
        zfs_spl::release(zeros, PAGE);
    }
}
