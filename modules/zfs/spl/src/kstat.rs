// SPDX-License-Identifier: BSD-2-Clause
//! Kernel statistics, `kstat(9)`: the objects the C fills and keeps. A named one is shown as
//! `kstat.<module>.<class>.<name>.<statistic>` sysctls from when it is installed until it is
//! deleted. The raw ones, message rings and lists of records, are not shown yet.
//!
//! Behavior reference: OpenZFS's module/os/freebsd/spl/spl_kstat.c, for what a new one holds.

use alloc::boxed::Box;
use alloc::string::String;
use core::ffi::{CStr, c_char, c_int, c_void};
use core::mem::MaybeUninit;
use core::sync::atomic::{AtomicUsize, Ordering};

use sched::Sleepable;
use sched::lock::{LockClass, RawMutex};
use sysctl::{NodeId, Number, Tree, Value};

use crate::{mem, time};

// SAFETY: the kernel defines it with this signature (kernel/src/exports.rs), and both are of
// one build.
unsafe extern "Rust" {
    safe fn abyss_with_sysctls(s: &Sleepable, f: &mut dyn FnMut(&mut Tree));
}

/// The statistics now shown.
static SHOWN: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn shown() -> usize {
    SHOWN.load(Ordering::Relaxed)
}

/// Removes `kstat`, the top node, once nothing is shown under it; at unload.
pub(crate) fn stop(s: &Sleepable) {
    if shown() == 0 {
        abyss_with_sysctls(s, &mut |t| {
            if let Some(top) = t.child(t.root(), "kstat") {
                t.remove(top);
            }
        });
    }
}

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
    /// Its node, once shown.
    node: Option<NodeId>,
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
    module: *const c_char,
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
        copy_name(&mut held.kstat.module, module);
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

/// `kstat_named_t`: its name, its type, and its value.
const NAMED_TYPE: usize = 255;
const NAMED_VALUE: usize = 256;

/// `KSTAT_DATA_*`, on a 64-bit machine.
const DATA_CHAR: u8 = 0;
const DATA_INT32: u8 = 1;
const DATA_UINT32: u8 = 2;
const DATA_INT64: u8 = 3;
const DATA_UINT64: u8 = 4;

/// One statistic of an installed `kstat_t`'s data, for its sysctl to read.
#[derive(Clone, Copy)]
struct Field {
    kstat: *mut Kstat,
    index: usize,
}

// SAFETY: read only under the statistic's lock, while its node is there, which is removed
// before the statistic is freed.
unsafe impl Send for Field {}
// SAFETY: as `Send`.
unsafe impl Sync for Field {}

// SAFETY: the porting layer's own, with these signatures.
unsafe extern "C" {
    fn mutex_enter(mutex: *mut c_void);
    fn mutex_exit(mutex: *mut c_void);
}

impl Field {
    /// Runs `f` on the statistic's `kstat_named_t`, brought up to date and locked.
    fn read<R>(self, f: impl FnOnce(*const u8) -> R) -> R {
        // SAFETY: the node is there, so the statistic is; its maker's lock guards its data,
        // and its `ks_update` is called with it held.
        unsafe {
            // Read by value: `ks_update` writes the statistic.
            let (lock, update) = ((*self.kstat).lock, (*self.kstat).update);
            if !lock.is_null() {
                mutex_enter(lock);
            }
            if let Some(update) = core::mem::transmute::<
                *const c_void,
                Option<unsafe extern "C" fn(*mut Kstat, c_int) -> c_int>,
            >(update)
            {
                update(self.kstat, 0);
            }
            let result = f((*self.kstat).data.add(self.index * NAMED_SIZE));
            if !lock.is_null() {
                mutex_exit(lock);
            }
            result
        }
    }

    fn word(self) -> u64 {
        // SAFETY: the value is eight bytes into the record, aligned.
        self.read(|named| unsafe { named.add(NAMED_VALUE).cast::<u64>().read() })
    }

    fn value(self, kind: u8) -> Option<Value> {
        Some(match kind {
            DATA_CHAR => Value::Str(Box::new(move |out| {
                self.read(|named| {
                    // SAFETY: sixteen bytes of value.
                    let c = unsafe { core::slice::from_raw_parts(named.add(NAMED_VALUE), 16) };
                    let end = c.iter().position(|&b| b == 0).unwrap_or(c.len());
                    out.push_str(&String::from_utf8_lossy(&c[..end]));
                });
            })),
            #[allow(
                clippy::cast_possible_truncation,
                reason = "a 32-bit value is the low half of the word: these targets are little-endian"
            )]
            DATA_INT32 => Value::Int(Box::new(move || (self.word() as u32).cast_signed())),
            #[allow(
                clippy::cast_possible_truncation,
                reason = "a 32-bit value is the low half of the word"
            )]
            DATA_UINT32 => Value::Uint(Box::new(move || self.word() as u32)),
            DATA_INT64 => Value::S64(Box::new(move || self.word() as i64)),
            DATA_UINT64 => Value::U64(Box::new(move || self.word())),
            _ => return None,
        })
    }
}

/// The child of `parent` named by `name`'s string, made if it is not there.
fn node(t: &mut Tree, parent: NodeId, name: &str) -> Option<NodeId> {
    t.child(parent, name).or_else(|| {
        t.add_node(parent, Number::Auto, name, "Kernel statistics")
            .ok()
    })
}

fn string(name: &[u8]) -> &str {
    let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    core::str::from_utf8(&name[..end]).unwrap_or("")
}

/// Publishes a named statistic's records.
///
/// # Safety
/// `kstat` came from `kstat_create`, its data filled and, if virtual, set; the caller may
/// sleep.
#[unsafe(no_mangle)]
unsafe extern "C" fn kstat_install(kstat: *mut Kstat) {
    let full = kstat.cast::<Full>();
    // SAFETY: the caller's contract.
    let k = unsafe { &*kstat };
    if k.kind != 1 || k.data.is_null() {
        return;
    }
    let mut shown = None;
    // SAFETY: a thread that is making a statistic may sleep.
    abyss_with_sysctls(&unsafe { Sleepable::assume() }, &mut |t| {
        let root = t.root();
        // A module's name may be a path, `zfs/<pool>`: a node for each part.
        let parent = string(&k.module)
            .split('/')
            .try_fold(node(t, root, "kstat"), |at, part| {
                at.map(|at| node(t, at, part))
            })
            .flatten()
            .and_then(|module| node(t, module, string(&k.class)));
        // One of this name already, from another pool's instance, keeps the name.
        let Some(group) = parent.and_then(|p| {
            t.add_node(p, Number::Auto, string(&k.name), "Kernel statistics")
                .ok()
        }) else {
            return;
        };
        for index in 0..k.records as usize {
            // SAFETY: `records` records are there; each begins with its name.
            let (name, kind) = unsafe {
                let named = k.data.add(index * NAMED_SIZE);
                (
                    core::slice::from_raw_parts(named, STRLEN),
                    named.add(NAMED_TYPE).read(),
                )
            };
            if let Some(value) = (Field { kstat, index }).value(kind) {
                let _ = t.add_value(group, Number::Auto, string(name), "Statistic", value);
            }
        }
        shown = Some(group);
    });
    if shown.is_some() {
        SHOWN.fetch_add(1, Ordering::Relaxed);
    }
    // SAFETY: the maker's, which no one else changes.
    unsafe { (*full).node = shown };
}

/// Takes a statistic's sysctls away, waiting for a reader.
///
/// # Safety
/// `kstat` came from `kstat_create`; the caller may sleep.
unsafe fn hide(kstat: *mut Kstat) {
    let full = kstat.cast::<Full>();
    // SAFETY: the caller's contract.
    if let Some(node) = unsafe { (*full).node.take() } {
        // SAFETY: as above.
        abyss_with_sysctls(&unsafe { Sleepable::assume() }, &mut |t| {
            // A pool's nodes go with its last statistic.
            if let Some(top) = t.child(t.root(), "kstat") {
                t.remove_and_prune(node, top);
            }
        });
        SHOWN.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Takes a statistic's sysctls away before its maker frees the data they read, which
/// OpenZFS does ahead of `kstat_delete` for a few (modules/zfs/c/os_layer.c).
///
/// # Safety
/// As [`hide`]; `kstat` may be null.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_abyss_kstat_hide(kstat: *mut Kstat) {
    if !kstat.is_null() {
        // SAFETY: the caller's contract.
        unsafe { hide(kstat) };
    }
}

/// # Safety
/// `kstat` came from `kstat_create`, and is not used again.
#[unsafe(no_mangle)]
unsafe extern "C" fn kstat_delete(kstat: *mut Kstat) {
    let full = kstat.cast::<Full>();
    // SAFETY: the caller's contract: the `Full` that `kstat_create` made.
    unsafe {
        hide(kstat);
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
