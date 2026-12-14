// SPDX-License-Identifier: BSD-2-Clause
//! Kernel statistics, `kstat(9)`: the objects the C fills and keeps. Publishing them as
//! `kstat.zfs.*` sysctls comes with the sysctls (docs/ZFS.md §8 step 5); until then they are
//! made and freed, and nothing reads them.
//!
//! Behavior reference: OpenZFS's module/os/freebsd/spl/spl_kstat.c, for what a new one holds.

use core::ffi::{CStr, c_char, c_int, c_void};
use core::mem::MaybeUninit;

use sched::lock::{LockClass, RawMutex};

use crate::{mem, time};

static KSTAT_LOCK: LockClass = LockClass::new_untracked("zfs kstat");

const STRLEN: usize = 255;
const FLAG_VIRTUAL: u8 = 0x01;
/// `kstat_named_t`, `kstat_intr_t` and `kstat_io_t` (their sizes are asserted in
/// modules/zfs/c/os_layer.c).
const NAMED_SIZE: usize = 272;
const INTR_SIZE: usize = 20;
const IO_SIZE: usize = 80;
/// `kmutex_t`.
const MUTEX_SIZE: usize = 64;

/// C's `kstat_t` (sys/kstat.h).
#[repr(C)]
struct Kstat {
    created: i64,
    next: *mut Kstat,
    id: c_int,
    module: [u8; STRLEN],
    reserved: u8,
    instance: c_int,
    name: [u8; STRLEN],
    kind: u8,
    class: [u8; STRLEN],
    flags: u8,
    data: *mut u8,
    records: u32,
    data_size: usize,
    snapshot_time: i64,
    update: *const c_void,
    private: *mut c_void,
    snapshot: *const c_void,
    lock: *mut c_void,
}

const _: () = assert!(core::mem::offset_of!(Kstat, data) == 792);
const _: () = assert!(core::mem::offset_of!(Kstat, lock) == 848);
const _: () = assert!(size_of::<Kstat>() == 856);

/// A statistic and what the C does not see of it.
#[repr(C)]
struct Full {
    /// First: the C's pointer is to this.
    kstat: Kstat,
    /// The `ks_lock` of one whose maker sets none.
    lock: [u64; MUTEX_SIZE / 8],
    /// How a raw one is shown (`kstat_set_raw_ops`): headers, a record, and where the next
    /// is.
    raw: [*const c_void; 3],
}

/// # Safety
/// `from` is null or a string.
unsafe fn copy_name(to: &mut [u8; STRLEN], from: *const c_char) {
    if from.is_null() {
        return;
    }
    // SAFETY: the caller's contract.
    let from = unsafe { CStr::from_ptr(from) }.to_bytes();
    let n = from.len().min(STRLEN - 1);
    to[..n].copy_from_slice(&from[..n]);
}

/// # Safety
/// As `__kstat_create`: `name` and `class` are strings or `class` is null.
#[unsafe(no_mangle)]
unsafe extern "C" fn kstat_create(
    _module: *const c_char,
    instance: c_int,
    name: *const c_char,
    class: *const c_char,
    kind: u8,
    records: u32,
    flags: u8,
) -> *mut Kstat {
    let n = records as usize;
    let (records, data_size) = match kind {
        // Raw: the maker counts its records itself, and `records` is their size.
        0 => (1, n),
        1 => (records, n * NAMED_SIZE),
        2 => (records, n * INTR_SIZE),
        3 => (records, n * IO_SIZE),
        _ => panic!("zfs: kstat of unknown type {kind}"),
    };
    let full = mem::take(size_of::<Full>(), 0, mem::KM_SLEEP | mem::KM_ZERO).cast::<Full>();
    let now = i64::try_from(time::now_ns()).unwrap_or(i64::MAX);
    // SAFETY: just allocated and zeroed, which is a valid `Full`: null pointers, zero words.
    let held = unsafe { &mut *full };
    // SAFETY: the storage is a `kmutex_t`'s, in place for as long as the statistic.
    let mutex = unsafe { &mut *held.lock.as_mut_ptr().cast::<MaybeUninit<RawMutex>>() };
    mutex.write(RawMutex::new(&KSTAT_LOCK));
    held.kstat.created = now;
    held.kstat.snapshot_time = now;
    held.kstat.instance = instance;
    // SAFETY: the caller's contract.
    unsafe {
        copy_name(&mut held.kstat.name, name);
        let class = if class.is_null() {
            c"misc".as_ptr()
        } else {
            class
        };
        copy_name(&mut held.kstat.class, class);
    }
    held.kstat.kind = kind;
    held.kstat.flags = flags;
    held.kstat.records = records;
    held.kstat.data_size = data_size;
    held.kstat.lock = held.lock.as_mut_ptr().cast();
    if flags & FLAG_VIRTUAL == 0 {
        held.kstat.data = mem::take(data_size, 0, mem::KM_SLEEP | mem::KM_ZERO);
    }
    full.cast()
}

/// Publishes a statistic: nothing until there are sysctls.
#[unsafe(no_mangle)]
extern "C" fn kstat_install(_kstat: *mut Kstat) {}

/// # Safety
/// `kstat` came from `kstat_create`, and is not used again.
#[unsafe(no_mangle)]
unsafe extern "C" fn kstat_delete(kstat: *mut Kstat) {
    let full = kstat.cast::<Full>();
    // SAFETY: the caller's contract: the `Full` that `kstat_create` made.
    unsafe {
        (*(&raw const (*full).lock).cast::<RawMutex>()).retire();
        let k = &(*full).kstat;
        if k.flags & FLAG_VIRTUAL == 0 {
            mem::give(k.data, k.data_size, 0);
        }
        mem::give(full.cast(), size_of::<Full>(), 0);
    }
}

/// # Safety
/// `kstat` came from `kstat_create`.
#[unsafe(no_mangle)]
unsafe extern "C" fn kstat_set_raw_ops(
    kstat: *mut Kstat,
    headers: *const c_void,
    data: *const c_void,
    address: *const c_void,
) {
    // SAFETY: the caller's contract.
    unsafe { (*kstat.cast::<Full>()).raw = [headers, data, address] };
}
