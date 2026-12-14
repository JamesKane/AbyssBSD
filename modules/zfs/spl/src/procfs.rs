// SPDX-License-Identifier: BSD-2-Clause
//! `procfs_list`: a list the C appends records to and a raw statistic shows. FreeBSD has no
//! procfs behind the name either.
//!
//! Behavior reference: OpenZFS's module/os/freebsd/spl/spl_procfs_list.c.

use core::ffi::{c_char, c_int, c_void};
use core::mem::MaybeUninit;

use sched::lock::{LockClass, RawMutex};

static LIST_LOCK: LockClass = LockClass::new_untracked("zfs procfs list");

/// `list_t`, which FreeBSD's list.c (compiled into the module) keeps.
#[repr(C)]
struct List {
    words: [u64; 3],
}

/// C's `procfs_list_t` (sys/procfs_list.h, asserted in modules/zfs/c/os_layer.c).
#[repr(C)]
struct ProcfsList {
    /// The C's own: it is set before the list is installed, and left alone.
    private: *mut c_void,
    lock: [u64; 8],
    list: List,
    next_id: u64,
    node_offset: usize,
}

/// `offsetof(procfs_list_node_t, pln_id)` and its size.
const NODE_ID: usize = 16;
const NODE_SIZE: usize = 24;

// SAFETY: FreeBSD's list.c defines these with these signatures, and is linked into every
// module this crate is.
unsafe extern "C" {
    fn list_create(list: *mut List, size: usize, offset: usize);
    fn list_destroy(list: *mut List);
    fn list_insert_tail(list: *mut List, object: *mut c_void);
    fn list_is_empty(list: *mut List) -> c_int;
}

/// # Safety
/// `list` is a `procfs_list_t` of the C's, not yet installed.
#[unsafe(no_mangle)]
unsafe extern "C" fn procfs_list_install(
    _module: *const c_char,
    _submodule: *const c_char,
    _name: *const c_char,
    _mode: u16,
    list: *mut ProcfsList,
    _show: *const c_void,
    _show_header: *const c_void,
    _clear: *const c_void,
    node_offset: usize,
) {
    // SAFETY: the caller's contract; the storage of the lock and the list is in place.
    unsafe {
        (*(&raw mut (*list).lock).cast::<MaybeUninit<RawMutex>>()).write(RawMutex::new(&LIST_LOCK));
        list_create(&raw mut (*list).list, node_offset + NODE_SIZE, node_offset);
        (*list).next_id = 1;
        (*list).node_offset = node_offset;
    }
}

#[unsafe(no_mangle)]
extern "C" fn procfs_list_uninstall(_list: *mut ProcfsList) {}

/// # Safety
/// `list` was installed, is empty, and is not used again.
#[unsafe(no_mangle)]
unsafe extern "C" fn procfs_list_destroy(list: *mut ProcfsList) {
    // SAFETY: the caller's contract.
    unsafe {
        assert!(
            list_is_empty(&raw mut (*list).list) != 0,
            "zfs: a list destroyed with records on it"
        );
        list_destroy(&raw mut (*list).list);
        (*(&raw const (*list).lock).cast::<RawMutex>()).retire();
    }
}

/// # Safety
/// `list` is installed, its lock held, and `record` has a node at the list's offset.
#[unsafe(no_mangle)]
unsafe extern "C" fn procfs_list_add(list: *mut ProcfsList, record: *mut c_void) {
    // SAFETY: the caller's contract, the lock guarding the list and the count.
    unsafe {
        let id = (*list).next_id;
        (*list).next_id += 1;
        record
            .byte_add((*list).node_offset + NODE_ID)
            .cast::<u64>()
            .write(id);
        list_insert_tail(&raw mut (*list).list, record);
    }
}
