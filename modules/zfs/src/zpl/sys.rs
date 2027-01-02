// SPDX-License-Identifier: BSD-2-Clause
//! What the file system layer shares with OpenZFS's C: `zfsvfs_t` and `znode_t` as FreeBSD's
//! headers lay them out (`include/os/freebsd/zfs/sys/zfs_vfsops_os.h`, `sys/zfs_znode.h`), the
//! C's functions it calls, and its constants. modules/zfs/c/os_layer.c asserts every offset,
//! size and constant here against the C's own, on both architectures.
//!
//! The members the layer never reads itself (the C's locks, lists, trees and statistics) are
//! opaque bytes of their size, made and taken down by the C's own functions.

#![allow(dead_code)]

use core::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void};
use core::mem::offset_of;

/// Bytes the C owns, aligned as its structures are.
#[repr(C, align(8))]
pub(crate) struct Opaque<const N: usize>([u8; N]);

pub(crate) type KMutex = Opaque<64>;
pub(crate) type KRwLock = Opaque<96>;
/// `struct rmslock`, the teardown locks.
pub(crate) type Rms = Opaque<96>;
pub(crate) type List = Opaque<24>;
pub(crate) type ListNode = Opaque<16>;
pub(crate) type Avl = Opaque<32>;
pub(crate) type DatasetKstats = Opaque<224>;
pub(crate) type Task = Opaque<32>;
pub(crate) type RangeLock = Opaque<112>;

/// `boolean_t`.
pub(crate) type Bool = c_int;

/// `KM_SLEEP`: an allocation that may wait for memory.
pub(crate) const KM_SLEEP: c_int = 0x0002;

macro_rules! opaque {
    ($($name:ident)*) => {
        $(
            #[repr(C)]
            pub(crate) struct $name {
                _opaque: [u8; 0],
            }
        )*
    };
}

opaque!(Objset Spa DslPool DslDataset DslDir Zilog DmuBuf SaHandle Nvlist Nvpair Taskq Tx);

/// The placeholder `struct vnode` (`include/os/abyss/sys/vnode.h`) a znode points to: the C
/// reads its type and data, nothing else.
#[repr(C)]
pub(crate) struct CVnode {
    pub(crate) v_data: *mut Znode,
    pub(crate) v_type: c_int,
    pub(crate) v_opaque: [usize; 4],
}

/// The placeholder `struct mount` (`include/os/abyss/sys/vfs.h`) a `zfsvfs_t` points to.
#[repr(C)]
pub(crate) struct CMount {
    pub(crate) vfs_data: *mut Zfsvfs,
    pub(crate) vfs_flag: u64,
    pub(crate) mnt_opaque: [usize; 2],
}

/// `zfsvfs_t`.
#[repr(C)]
pub(crate) struct Zfsvfs {
    pub(crate) z_vfs: *mut CMount,
    pub(crate) z_parent: *mut Zfsvfs,
    pub(crate) z_os: *mut Objset,
    pub(crate) z_flags: u64,
    pub(crate) z_root: u64,
    pub(crate) z_unlinkedobj: u64,
    pub(crate) z_max_blksz: u64,
    pub(crate) z_fuid_obj: u64,
    pub(crate) z_fuid_size: u64,
    pub(crate) z_fuid_idx: Avl,
    pub(crate) z_fuid_domain: Avl,
    pub(crate) z_fuid_lock: KRwLock,
    pub(crate) z_fuid_loaded: Bool,
    pub(crate) z_fuid_dirty: Bool,
    pub(crate) z_fuid_replay: *mut c_void,
    pub(crate) z_log: *mut Zilog,
    pub(crate) z_acl_type: u32,
    pub(crate) z_acl_mode: u32,
    pub(crate) z_acl_inherit: u32,
    pub(crate) z_case: u32,
    pub(crate) z_utf8: Bool,
    pub(crate) z_norm: c_int,
    pub(crate) z_atime: Bool,
    pub(crate) z_unmounted: Bool,
    pub(crate) z_use_hold: Bool,
    pub(crate) z_teardown_lock: Rms,
    pub(crate) z_teardown_inactive_lock: Rms,
    pub(crate) z_all_znodes: List,
    pub(crate) z_znodes_lock: KMutex,
    pub(crate) z_ctldir: *mut c_void,
    pub(crate) z_show_ctldir: u32,
    pub(crate) z_issnap: Bool,
    pub(crate) z_use_fuids: Bool,
    pub(crate) z_replay: Bool,
    pub(crate) z_use_sa: Bool,
    pub(crate) z_xattr_sa: Bool,
    pub(crate) z_use_namecache: Bool,
    pub(crate) z_longname: Bool,
    pub(crate) z_xattr: u8,
    pub(crate) z_version: u64,
    pub(crate) z_shares_dir: u64,
    pub(crate) z_kstat: DatasetKstats,
    pub(crate) z_lock: KMutex,
    pub(crate) z_userquota_obj: u64,
    pub(crate) z_groupquota_obj: u64,
    pub(crate) z_userobjquota_obj: u64,
    pub(crate) z_groupobjquota_obj: u64,
    pub(crate) z_projectquota_obj: u64,
    pub(crate) z_projectobjquota_obj: u64,
    pub(crate) z_defaultuserquota: u64,
    pub(crate) z_defaultgroupquota: u64,
    pub(crate) z_defaultprojectquota: u64,
    pub(crate) z_defaultuserobjquota: u64,
    pub(crate) z_defaultgroupobjquota: u64,
    pub(crate) z_defaultprojectobjquota: u64,
    pub(crate) z_replay_eof: u64,
    pub(crate) z_attr_table: *mut u16,
    pub(crate) z_hold_mtx: [KMutex; OBJ_MTX_SZ],
    pub(crate) z_unlinked_drain_task: Task,
}

/// `ZFS_OBJ_MTX_SZ`.
pub(crate) const OBJ_MTX_SZ: usize = 64;

/// `znode_t`, with FreeBSD's `ZNODE_OS_FIELDS`.
#[repr(C)]
pub(crate) struct Znode {
    pub(crate) z_id: u64,
    pub(crate) z_lock: KMutex,
    pub(crate) z_parent_lock: KRwLock,
    pub(crate) z_name_lock: KRwLock,
    pub(crate) z_dirlocks: *mut c_void,
    pub(crate) z_rangelock: RangeLock,
    pub(crate) z_unlinked: Bool,
    pub(crate) z_atime_dirty: Bool,
    pub(crate) z_zn_prefetch: Bool,
    pub(crate) z_is_sa: Bool,
    pub(crate) z_is_ctldir: Bool,
    pub(crate) z_suspended: Bool,
    pub(crate) z_blksz: u32,
    pub(crate) z_seq: u32,
    pub(crate) z_mapcnt: u64,
    pub(crate) z_dnodesize: u64,
    pub(crate) z_size: u64,
    pub(crate) z_pflags: u64,
    pub(crate) z_sync_cnt: u32,
    pub(crate) z_mode: u16,
    pub(crate) z_acl_lock: KMutex,
    pub(crate) z_acl_cached: *mut c_void,
    pub(crate) z_xattr_lock: KRwLock,
    pub(crate) z_xattr_cached: *mut Nvlist,
    pub(crate) z_xattr_parent: u64,
    pub(crate) z_projid: u64,
    pub(crate) z_link_node: ListNode,
    pub(crate) z_sa_hdl: *mut SaHandle,
    pub(crate) z_zfsvfs: *mut Zfsvfs,
    pub(crate) z_vnode: *mut CVnode,
    pub(crate) z_cached_symlink: *mut c_char,
    pub(crate) z_uid: u64,
    pub(crate) z_gid: u64,
    pub(crate) z_gen: u64,
    pub(crate) z_atime: [u64; 2],
    pub(crate) z_links: u64,
}

/// `zfs_locked_range_t`, as far as the range lock's callback reads it.
#[repr(C)]
pub(crate) struct LockedRange {
    _head: [u64; 4],
    pub(crate) lr_offset: u64,
    pub(crate) lr_length: u64,
    _count: u32,
    pub(crate) lr_type: c_int,
    _rest: [u64; 13],
}

/// `dmu_object_info_t`.
#[repr(C)]
pub(crate) struct ObjectInfo {
    pub(crate) doi_data_block_size: u32,
    pub(crate) doi_metadata_block_size: u32,
    pub(crate) doi_type: c_int,
    pub(crate) doi_bonus_type: c_int,
    pub(crate) doi_bonus_size: u64,
    _rest: [u64; 5],
}

/// `sa_bulk_attr_t`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Bulk {
    pub(crate) data: *const c_void,
    pub(crate) locator: Option<Locator>,
    pub(crate) length: u16,
    pub(crate) attr: u16,
    pub(crate) addr: *mut c_void,
    pub(crate) buftype: u16,
    pub(crate) size: u16,
}

/// `sa_data_locator_t`.
pub(crate) type Locator = unsafe extern "C" fn(
    data: *mut *const c_void,
    len: *mut u32,
    total: u32,
    start: Bool,
    arg: *mut c_void,
);

/// A file system's attribute number for index `idx` of its table.
pub(crate) fn attr(zfsvfs: *mut Zfsvfs, idx: usize) -> u16 {
    // SAFETY: the table has `ZPL_END` entries from `sa_setup` on.
    unsafe { *rd!(zfsvfs, z_attr_table).add(idx) }
}

impl Bulk {
    /// `SA_ADD_BULK_ATTR` with a locator, which gives the bytes in pieces from `arg`.
    pub(crate) fn located(
        zfsvfs: *mut Zfsvfs,
        idx: usize,
        locator: Locator,
        arg: *mut c_void,
        length: u16,
    ) -> Self {
        Self {
            data: arg.cast_const(),
            locator: Some(locator),
            length,
            attr: attr(zfsvfs, idx),
            addr: core::ptr::null_mut(),
            buftype: 0,
            size: 0,
        }
    }

    /// `SA_ADD_BULK_ATTR`: attribute `attr` of `zfsvfs`'s table into `data`, `length` bytes.
    pub(crate) fn of(zfsvfs: *mut Zfsvfs, attr: usize, data: *mut c_void, length: u16) -> Self {
        Self {
            data: data.cast_const(),
            locator: None,
            length,
            // SAFETY: the table has `ZPL_END` entries from `sa_setup` on.
            attr: unsafe { *rd!(zfsvfs, z_attr_table).add(attr) },
            addr: core::ptr::null_mut(),
            buftype: 0,
            size: 0,
        }
    }
}

// `zfs_userquota_prop_t`: the master node's quota objects, by their prefixes.
pub(crate) const USERQUOTA: usize = 1;
pub(crate) const GROUPQUOTA: usize = 3;
pub(crate) const USEROBJQUOTA: usize = 5;
pub(crate) const GROUPOBJQUOTA: usize = 7;
pub(crate) const PROJECTQUOTA: usize = 9;
pub(crate) const PROJECTOBJQUOTA: usize = 11;

// `zfs_prop_t`.
pub(crate) const PROP_RECORDSIZE: c_int = 12;
pub(crate) const PROP_ATIME: c_int = 17;
pub(crate) const PROP_EXEC: c_int = 19;
pub(crate) const PROP_SETUID: c_int = 20;
pub(crate) const PROP_READONLY: c_int = 21;
pub(crate) const PROP_SNAPDIR: c_int = 23;
pub(crate) const PROP_ACLMODE: c_int = 24;
pub(crate) const PROP_ACLINHERIT: c_int = 25;
pub(crate) const PROP_XATTR: c_int = 30;
pub(crate) const PROP_VERSION: c_int = 33;
pub(crate) const PROP_UTF8ONLY: c_int = 34;
pub(crate) const PROP_NORMALIZE: c_int = 35;
pub(crate) const PROP_CASE: c_int = 36;
pub(crate) const PROP_ACLTYPE: c_int = 72;
pub(crate) const PROP_LONGNAME: c_int = 99;
pub(crate) const PROP_DEFAULTUSERQUOTA: c_int = 100;
pub(crate) const PROP_DEFAULTGROUPQUOTA: c_int = 101;
pub(crate) const PROP_DEFAULTPROJECTQUOTA: c_int = 102;
pub(crate) const PROP_DEFAULTUSEROBJQUOTA: c_int = 103;
pub(crate) const PROP_DEFAULTGROUPOBJQUOTA: c_int = 104;
pub(crate) const PROP_DEFAULTPROJECTOBJQUOTA: c_int = 105;

pub(crate) const XATTR_OFF: u64 = 0;
pub(crate) const XATTR_DIR: u64 = 1;
pub(crate) const XATTR_SA: u64 = 2;
/// `ZSB_XATTR`.
pub(crate) const ZSB_XATTR: u64 = 1;
/// `U8_TEXTPREP_TOUPPER`.
pub(crate) const TEXTPREP_TOUPPER: c_int = 2;
pub(crate) const CASE_INSENSITIVE: u32 = 1;
pub(crate) const CASE_MIXED: u32 = 2;
pub(crate) const SPA_OLD_MAXBLOCKSIZE: u64 = 128 << 10;
pub(crate) const SPA_MINBLOCKSIZE: u64 = 512;
pub(crate) const SPA_MINBLOCKSHIFT: u32 = 9;
pub(crate) const SNAPDIR_VISIBLE: u32 = 1;
pub(crate) const RL_WRITER: c_int = 1;
pub(crate) const RL_APPEND: c_int = 2;
/// `ZIL_REPLAY_NEEDED`.
pub(crate) const ZIL_REPLAY_NEEDED: u64 = 1;
pub(crate) const DMU_OST_ZFS: c_int = 2;
pub(crate) const DMU_OT_NONE: c_int = 0;
pub(crate) const DMU_OT_ZNODE: c_int = 17;
pub(crate) const DMU_OT_OLDACL: c_int = 18;
pub(crate) const DMU_OT_PLAIN_FILE_CONTENTS: c_int = 19;
pub(crate) const DMU_OT_DIRECTORY_CONTENTS: c_int = 20;
pub(crate) const DMU_OT_ACL: c_int = 33;
pub(crate) const DMU_OT_SYSACL: c_int = 34;
pub(crate) const DMU_OT_SA: c_int = 44;
/// `F_SEEK_DATA` and `F_SEEK_HOLE`: FreeBSD's `FIOSEEKDATA` and `FIOSEEKHOLE`, which
/// `zfs_holey` takes (the shim's sys/misc.h).
pub(crate) const F_SEEK_DATA: c_ulong = 0xc008_6661;
pub(crate) const F_SEEK_HOLE: c_ulong = 0xc008_6662;

/// `DMU_NEW_OBJECT`, and the accounting objects (`DMU_*USED_OBJECT`).
pub(crate) const DMU_NEW_OBJECT: u64 = u64::MAX;
pub(crate) const DMU_USERUSED_OBJECT: u64 = u64::MAX;
pub(crate) const DMU_GROUPUSED_OBJECT: u64 = u64::MAX - 1;
pub(crate) const DMU_PROJECTUSED_OBJECT: u64 = u64::MAX - 2;
/// `DMU_TX_WAIT`.
pub(crate) const DMU_TX_WAIT: c_int = 1;
/// `DMU_READ_NO_PREFETCH`.
pub(crate) const DMU_READ_NO_PREFETCH: c_int = 1 << 3;
/// `DNODE_MIN_SIZE`; a dnode's bytes that are not its bonus (`DN_BONUS_SIZE`'s
/// `DNODE_CORE_SIZE` and one block pointer); `DN_OLD_MAX_BONUSLEN`.
pub(crate) const DNODE_MIN_SIZE: c_int = 512;
/// `DNODE_MAX_SIZE`: 32 slots.
pub(crate) const DNODE_MAX_SIZE: c_int = 16384;
pub(crate) const DNODE_NOT_BONUS: c_int = 64 + 128;
pub(crate) const DN_OLD_MAX_BONUSLEN: c_int = 320;
/// `ZFS_OLD_ZNODE_PHYS_SIZE`.
pub(crate) const OLD_ZNODE_PHYS_SIZE: c_int = 0x108;
/// `zfs_tstamp_update_setup`'s `STATE_CHANGED` (`ATTR_CTIME`).
pub(crate) const STATE_CHANGED: u32 = 0x400;
/// `SA_HDL_SHARED`.
pub(crate) const SA_HDL_SHARED: c_int = 0;
pub(crate) const MASTER_NODE_OBJ: u64 = 1;
pub(crate) const ZAP_MAXNAMELEN_NEW: u64 = 1024;
pub(crate) const MAXNAMELEN: u64 = 256;
pub(crate) const TXG_SIZE: c_int = 4;
pub(crate) const ZPL_VERSION_SA: u64 = 5;
/// `sizeof (znode_phys_t)`.
pub(crate) const ZNODE_PHYS_SIZE: u64 = 264;
/// `pflags`: an extended attribute's file (`ZFS_XATTR`), and one with a project ID.
pub(crate) const PFLAG_XATTR: u64 = 0x1;
pub(crate) const PFLAG_PROJID: u64 = 1 << 47;
pub(crate) const DEFAULT_PROJID: u64 = 0;
pub(crate) const INVALID_PROJID: u64 = u64::MAX;

// The system attributes' indices in a file system's table (`zpl_attr_t`).
pub(crate) const ZPL_ATIME: usize = 0;
pub(crate) const ZPL_MTIME: usize = 1;
pub(crate) const ZPL_CTIME: usize = 2;
pub(crate) const ZPL_CRTIME: usize = 3;
pub(crate) const ZPL_GEN: usize = 4;
pub(crate) const ZPL_MODE: usize = 5;
pub(crate) const ZPL_SIZE: usize = 6;
pub(crate) const ZPL_PARENT: usize = 7;
pub(crate) const ZPL_LINKS: usize = 8;
pub(crate) const ZPL_XATTR: usize = 9;
pub(crate) const ZPL_RDEV: usize = 10;
pub(crate) const ZPL_FLAGS: usize = 11;
pub(crate) const ZPL_UID: usize = 12;
pub(crate) const ZPL_GID: usize = 13;
pub(crate) const ZPL_PAD: usize = 14;
pub(crate) const ZPL_ZNODE_ACL: usize = 15;
pub(crate) const ZPL_DACL_COUNT: usize = 16;
pub(crate) const ZPL_SYMLINK: usize = 17;
pub(crate) const ZPL_DACL_ACES: usize = 19;
pub(crate) const ZPL_PROJID: usize = 21;
pub(crate) const ZPL_END: c_int = 22;

// The master node's names.
pub(crate) const SA_ATTRS: &[u8] = b"SA_ATTRS\0";
pub(crate) const ROOT_OBJ: &[u8] = b"ROOT\0";
pub(crate) const UNLINKED_SET: &[u8] = b"DELETE_QUEUE\0";
pub(crate) const FUID_TABLES: &[u8] = b"FUID\0";
pub(crate) const SHARES_DIR: &[u8] = b"SHARES\0";

/// What `zil_open` calls to fetch a write's data (`zfs_get_data`).
pub(crate) type GetData = unsafe extern "C" fn(
    arg: *mut c_void,
    generation: u64,
    lr: *mut c_void,
    buf: *mut c_char,
    lwb: *mut c_void,
    zio: *mut c_void,
) -> c_int;

/// What `zfs_abyss_readdir` gives each entry to: its name, object, `DT_*` type and the offset
/// after it; nonzero to go on.
pub(crate) type Emit = unsafe extern "C" fn(
    arg: *mut c_void,
    name: *const c_char,
    len: usize,
    ino: u64,
    kind: u8,
    next: u64,
) -> c_int;

/// `struct uio` (`include/os/abyss/sys/uio.h`), as a user-space transfer has it: no vectors,
/// the file system layer's transfer in `abyss`.
#[repr(C)]
pub(crate) struct CUio {
    pub(crate) iov: *mut c_void,
    pub(crate) iovcnt: c_int,
    pub(crate) offset: i64,
    pub(crate) resid: isize,
    pub(crate) segflg: c_int,
    pub(crate) rw: c_int,
    pub(crate) td: *mut c_void,
    pub(crate) abyss: *mut c_void,
}

/// `zfs_uio_t`.
#[repr(C)]
pub(crate) struct ZfsUio {
    pub(crate) uio: *mut CUio,
    pub(crate) soffset: i64,
    pub(crate) extflg: u32,
    pub(crate) dio_pages: *mut c_void,
    pub(crate) dio_npages: c_long,
}

const _: () = {
    assert!(size_of::<CUio>() == 56 && offset_of!(CUio, offset) == 16);
    assert!(offset_of!(CUio, iovcnt) == 8 && offset_of!(CUio, td) == 40);
    assert!(offset_of!(ZfsUio, uio) == 0);
    assert!(offset_of!(CUio, resid) == 24 && offset_of!(CUio, segflg) == 32);
    assert!(offset_of!(CUio, rw) == 36 && offset_of!(CUio, abyss) == 48);
    assert!(size_of::<ZfsUio>() == 40 && offset_of!(ZfsUio, soffset) == 8);
    assert!(offset_of!(ZfsUio, extflg) == 16 && offset_of!(ZfsUio, dio_pages) == 24);
};

/// `enum uio_seg`'s `UIO_USERSPACE` and `enum uio_rw`.
pub(crate) const UIO_USERSPACE: c_int = 0;
pub(crate) const UIO_SYSSPACE: c_int = 1;
pub(crate) const UIO_READ: c_int = 0;
pub(crate) const UIO_WRITE: c_int = 1;
/// The open flags `zfs_write` reads (the C's `sys/fcntl.h`, asserted in os_layer.c).
pub(crate) const O_APPEND: c_int = 0x0008;
pub(crate) const O_SYNC: c_int = 0x0080;
pub(crate) const O_DIRECT: c_int = 0x0001_0000;

/// A property callback (`dsl_prop_changed_cb_t`).
pub(crate) type PropCallback = unsafe extern "C" fn(arg: *mut c_void, value: u64);

/// The range lock's callback (`zfs_rangelock_cb_t`).
pub(crate) type RangeCallback = unsafe extern "C" fn(new: *mut LockedRange, arg: *mut c_void);

// SAFETY: OpenZFS's portable C, its FreeBSD porting layer's C and this module's own C
// (modules/zfs/c/os_layer.c) define these with these signatures; os_layer.c asserts the layouts
// and constants they take.
unsafe extern "C" {
    pub(crate) static zfs_attr_table: u8;
    pub(crate) static zfs_userquota_prop_prefixes: [*const c_char; 12];
    pub(crate) static zil_replay_disable: c_int;

    pub(crate) fn mutex_init(m: *mut KMutex, name: *const c_char, kind: c_int, arg: *mut c_void);
    pub(crate) fn mutex_destroy(m: *mut KMutex);
    pub(crate) fn mutex_enter(m: *mut KMutex);
    pub(crate) fn mutex_exit(m: *mut KMutex);
    pub(crate) fn rw_init(l: *mut KRwLock, name: *const c_char, kind: c_int, arg: *mut c_void);
    pub(crate) fn rw_destroy(l: *mut KRwLock);
    pub(crate) fn rms_init(l: *mut Rms, name: *const c_char);
    pub(crate) fn rms_destroy(l: *mut Rms);
    pub(crate) fn rms_rlock(l: *mut Rms);
    pub(crate) fn rms_runlock(l: *mut Rms);
    pub(crate) fn rms_wlock(l: *mut Rms);
    pub(crate) fn rms_wunlock(l: *mut Rms);
    pub(crate) fn list_create(list: *mut List, size: usize, offset: usize);
    pub(crate) fn list_destroy(list: *mut List);
    pub(crate) fn list_insert_tail(list: *mut List, object: *mut c_void);
    pub(crate) fn list_remove(list: *mut List, object: *mut c_void);
    pub(crate) fn list_head(list: *mut List) -> *mut c_void;
    pub(crate) fn list_next(list: *mut List, object: *mut c_void) -> *mut c_void;
    pub(crate) fn list_is_empty(list: *mut List) -> c_int;
    pub(crate) fn list_link_init(node: *mut ListNode);
    pub(crate) fn zfs_rangelock_init(rl: *mut RangeLock, cb: RangeCallback, arg: *mut c_void);
    pub(crate) fn zfs_rangelock_fini(rl: *mut RangeLock);

    pub(crate) fn dmu_objset_own(
        name: *const c_char,
        kind: c_int,
        readonly: Bool,
        decrypt: Bool,
        tag: *const c_void,
        os: *mut *mut Objset,
    ) -> c_int;
    pub(crate) fn dmu_objset_disown(os: *mut Objset, decrypt: Bool, tag: *const c_void);
    pub(crate) fn dmu_buf_user_evict_wait();
    pub(crate) fn dmu_objset_hold(
        name: *const c_char,
        tag: *const c_void,
        os: *mut *mut Objset,
    ) -> c_int;
    pub(crate) fn dmu_objset_rele(os: *mut Objset, tag: *const c_void);
    pub(crate) fn dmu_objset_type(os: *mut Objset) -> c_int;
    pub(crate) fn dmu_objset_spa(os: *mut Objset) -> *mut Spa;
    pub(crate) fn dmu_objset_id(os: *mut Objset) -> u64;
    pub(crate) fn dmu_objset_pool(os: *mut Objset) -> *mut DslPool;
    pub(crate) fn dmu_objset_ds(os: *mut Objset) -> *mut DslDataset;
    pub(crate) fn dmu_objset_is_snapshot(os: *mut Objset) -> Bool;
    pub(crate) fn dmu_objset_is_dirty(os: *mut Objset, txg: u64) -> Bool;
    pub(crate) fn dmu_objset_fsid_guid(os: *mut Objset) -> u64;
    pub(crate) fn dmu_objset_space(
        os: *mut Objset,
        refd: *mut u64,
        avail: *mut u64,
        usedobjs: *mut u64,
        availobjs: *mut u64,
    );
    pub(crate) fn dmu_objset_evict_dbufs(os: *mut Objset);
    pub(crate) fn dmu_objset_projectquota_enabled(os: *mut Objset) -> Bool;
    pub(crate) fn spa_version(spa: *mut Spa) -> u64;
    pub(crate) fn spa_writeable(spa: *mut Spa) -> Bool;
    pub(crate) fn zfs_zpl_version_map(spa_version: c_int) -> c_int;
    pub(crate) fn zfs_get_zplprop(os: *mut Objset, prop: c_int, value: *mut u64) -> c_int;
    pub(crate) fn zap_lookup(
        os: *mut Objset,
        obj: u64,
        name: *const c_char,
        int_size: u64,
        count: u64,
        buf: *mut c_void,
    ) -> c_int;
    pub(crate) fn sa_setup(
        os: *mut Objset,
        sa_obj: u64,
        registry: *const u8,
        count: c_int,
        table: *mut *mut u16,
    ) -> c_int;
    pub(crate) fn sa_register_update_callback(os: *mut Objset, callback: *const c_void);
    pub(crate) fn zfs_sa_upgrade(hdl: *mut SaHandle, tx: *mut Tx);
    pub(crate) fn zfs_fuid_destroy(zfsvfs: *mut Zfsvfs);
    pub(crate) fn dataset_kstats_create(kstats: *mut DatasetKstats, os: *mut Objset) -> c_int;
    pub(crate) fn dataset_kstats_destroy(kstats: *mut DatasetKstats);
    pub(crate) fn zil_open(os: *mut Objset, get_data: GetData, sums: *mut c_void) -> *mut Zilog;
    pub(crate) fn zil_close(zilog: *mut Zilog);
    pub(crate) fn zil_commit(zilog: *mut Zilog, oid: u64) -> c_int;
    pub(crate) fn zil_destroy(zilog: *mut Zilog, keep_first: Bool) -> Bool;
    pub(crate) fn zfs_get_data(
        arg: *mut c_void,
        generation: u64,
        lr: *mut c_void,
        buf: *mut c_char,
        lwb: *mut c_void,
        zio: *mut c_void,
    ) -> c_int;
    pub(crate) fn txg_wait_synced(dp: *mut DslPool, txg: u64);
    pub(crate) fn dsl_dir_cancel_waiters(dd: *mut DslDir);
    pub(crate) fn dsl_pool_zrele_taskq(dp: *mut DslPool) -> *mut Taskq;
    pub(crate) safe fn spl_usleep_range(least: core::ffi::c_ulong, most: core::ffi::c_ulong);
    pub(crate) fn taskq_wait_outstanding(tq: *mut Taskq, id: u64);
    pub(crate) fn taskq_dispatch(
        tq: *mut Taskq,
        func: unsafe extern "C" fn(*mut c_void),
        arg: *mut c_void,
        flags: u32,
    ) -> u64;
    pub(crate) fn dsl_prop_get_integer(
        name: *const c_char,
        prop: *const c_char,
        value: *mut u64,
        setpoint: *mut c_char,
    ) -> c_int;
    pub(crate) fn dsl_prop_get_int_ds(
        ds: *mut DslDataset,
        prop: *const c_char,
        v: *mut u64,
    ) -> c_int;
    pub(crate) fn dsl_prop_register(
        ds: *mut DslDataset,
        prop: *const c_char,
        callback: PropCallback,
        arg: *mut c_void,
    ) -> c_int;
    pub(crate) fn dsl_prop_unregister_all(ds: *mut DslDataset, arg: *mut c_void);
    pub(crate) fn dsl_pool_config_enter(dp: *mut DslPool, tag: *const c_void);
    pub(crate) fn dsl_pool_config_exit(dp: *mut DslPool, tag: *const c_void);
    pub(crate) fn zfs_prop_to_name(prop: c_int) -> *const c_char;

    pub(crate) fn sa_buf_hold(
        os: *mut Objset,
        obj: u64,
        tag: *const c_void,
        db: *mut *mut DmuBuf,
    ) -> c_int;
    pub(crate) fn sa_buf_rele(db: *mut DmuBuf, tag: *const c_void);
    pub(crate) fn dmu_object_info_from_db(db: *mut DmuBuf, doi: *mut ObjectInfo);
    pub(crate) fn dmu_buf_get_user(db: *mut DmuBuf) -> *mut c_void;
    pub(crate) fn sa_get_userdata(hdl: *mut SaHandle) -> *mut c_void;
    pub(crate) fn sa_handle_get_from_db(
        os: *mut Objset,
        db: *mut DmuBuf,
        userp: *mut c_void,
        kind: c_int,
        hdl: *mut *mut SaHandle,
    ) -> c_int;
    pub(crate) fn sa_handle_destroy(hdl: *mut SaHandle);
    pub(crate) fn sa_set_userp(hdl: *mut SaHandle, user: *mut c_void);
    pub(crate) fn sa_update(
        hdl: *mut SaHandle,
        attr: u16,
        buf: *mut c_void,
        len: u32,
        tx: *mut Tx,
    ) -> c_int;
    pub(crate) fn sa_bulk_update(
        hdl: *mut SaHandle,
        attrs: *mut Bulk,
        count: c_int,
        tx: *mut Tx,
    ) -> c_int;
    pub(crate) fn sa_replace_all_by_template(
        hdl: *mut SaHandle,
        attrs: *mut Bulk,
        count: c_int,
        tx: *mut Tx,
    ) -> c_int;
    pub(crate) fn dmu_tx_create(os: *mut Objset) -> *mut Tx;
    pub(crate) fn dmu_tx_assign(tx: *mut Tx, flags: c_int) -> c_int;
    pub(crate) fn dmu_tx_abort(tx: *mut Tx);
    pub(crate) fn dmu_tx_commit(tx: *mut Tx);
    pub(crate) fn dmu_tx_get_txg(tx: *mut Tx) -> u64;
    pub(crate) fn dmu_tx_hold_sa_create(tx: *mut Tx, size: c_int);
    pub(crate) fn dmu_tx_hold_sa(tx: *mut Tx, hdl: *mut SaHandle, may_grow: Bool);
    pub(crate) fn dmu_tx_hold_zap(tx: *mut Tx, obj: u64, add: c_int, name: *const c_char);
    pub(crate) fn dmu_tx_hold_write(tx: *mut Tx, obj: u64, off: u64, len: c_int);
    pub(crate) fn dmu_objset_dnodesize(os: *mut Objset) -> u64;
    pub(crate) fn dmu_object_alloc(
        os: *mut Objset,
        ot: c_int,
        blocksize: c_int,
        bonus_type: c_int,
        bonus_len: c_int,
        tx: *mut Tx,
    ) -> u64;
    pub(crate) fn dmu_object_alloc_dnsize(
        os: *mut Objset,
        ot: c_int,
        blocksize: c_int,
        bonus_type: c_int,
        bonus_len: c_int,
        dnodesize: c_int,
        tx: *mut Tx,
    ) -> u64;
    pub(crate) fn dmu_object_claim_dnsize(
        os: *mut Objset,
        obj: u64,
        ot: c_int,
        blocksize: c_int,
        bonus_type: c_int,
        bonus_len: c_int,
        dnodesize: c_int,
        tx: *mut Tx,
    ) -> c_int;
    pub(crate) fn dmu_object_free(os: *mut Objset, obj: u64, tx: *mut Tx) -> c_int;
    pub(crate) fn dmu_object_set_blocksize(
        os: *mut Objset,
        obj: u64,
        size: u64,
        ibs: c_int,
        tx: *mut Tx,
    ) -> c_int;
    pub(crate) fn dmu_write(
        os: *mut Objset,
        obj: u64,
        off: u64,
        size: u64,
        buf: *const c_void,
        tx: *mut Tx,
        flags: c_int,
    );
    pub(crate) fn zap_create_norm_dnsize(
        os: *mut Objset,
        norm: c_int,
        ot: c_int,
        bonus_type: c_int,
        bonus_len: c_int,
        dnodesize: c_int,
        tx: *mut Tx,
    ) -> u64;
    pub(crate) fn zap_create_claim_norm_dnsize(
        os: *mut Objset,
        obj: u64,
        norm: c_int,
        ot: c_int,
        bonus_type: c_int,
        bonus_len: c_int,
        dnodesize: c_int,
        tx: *mut Tx,
    ) -> c_int;
    pub(crate) fn zap_add(
        os: *mut Objset,
        obj: u64,
        name: *const c_char,
        integer_size: c_int,
        integers: u64,
        value: *const c_void,
        tx: *mut Tx,
    ) -> c_int;
    pub(crate) fn zfs_fuid_txhold(z: *mut Zfsvfs, tx: *mut Tx);
    pub(crate) fn zfs_fuid_sync(z: *mut Zfsvfs, tx: *mut Tx);
    pub(crate) fn zfs_fuid_create(
        z: *mut Zfsvfs,
        id: u64,
        cr: *mut c_void,
        kind: c_int,
        fuidp: *mut *mut c_void,
    ) -> u64;
    pub(crate) fn zfs_fuid_info_free(fuidp: *mut c_void);
    pub(crate) fn zfs_log_acl(
        zilog: *mut Zilog,
        tx: *mut Tx,
        zp: *mut Znode,
        vsecp: *mut c_void,
        fuidp: *mut c_void,
    );
    pub(crate) fn zfs_id_overquota(z: *mut Zfsvfs, usedobj: u64, id: u64) -> Bool;
    pub(crate) fn zfs_tstamp_update_setup(
        zp: *mut Znode,
        flag: u32,
        mtime: *mut u64,
        ctime: *mut u64,
    );
    pub(crate) fn zfs_sa_symlink(zp: *mut Znode, link: *mut c_char, len: c_int, tx: *mut Tx);
    pub(crate) fn zfs_sa_upgrade_txholds(tx: *mut Tx, zp: *mut Znode);
    pub(crate) fn zfs_log_create_txtype(kind: c_int, vsecp: *mut c_void, vap: *mut c_void)
    -> c_int;
    pub(crate) fn zfs_log_create(
        zilog: *mut Zilog,
        tx: *mut Tx,
        txtype: u64,
        dzp: *mut Znode,
        zp: *mut Znode,
        name: *const c_char,
        vsecp: *mut c_void,
        fuidp: *mut c_void,
        vap: *mut c_void,
    );
    pub(crate) fn zfs_log_symlink(
        zilog: *mut Zilog,
        tx: *mut Tx,
        txtype: u64,
        dzp: *mut Znode,
        zp: *mut Znode,
        name: *const c_char,
        link: *const c_char,
    );
    pub(crate) fn zfs_log_link(
        zilog: *mut Zilog,
        tx: *mut Tx,
        txtype: u64,
        dzp: *mut Znode,
        zp: *mut Znode,
        name: *const c_char,
    );
    pub(crate) fn zfs_abyss_name_valid(z: *mut Zfsvfs, name: *const c_char) -> c_int;
    pub(crate) fn zfs_abyss_sync_always(z: *mut Zfsvfs) -> c_int;
    pub(crate) fn zfs_abyss_activate_longname(z: *mut Zfsvfs);
    pub(crate) fn zfs_abyss_dropname(dzp: *mut Znode, name: *const c_char, tx: *mut Tx) -> c_int;
    pub(crate) fn zfs_abyss_unlinked_add(z: *mut Zfsvfs, obj: u64, tx: *mut Tx);
    pub(crate) fn zfs_abyss_unlinked_remove(z: *mut Zfsvfs, obj: u64, tx: *mut Tx);
    pub(crate) fn zfs_abyss_zap_each(
        os: *mut Objset,
        obj: u64,
        each: unsafe extern "C" fn(*mut c_void, *const c_char, u64),
        arg: *mut c_void,
        strict: c_int,
    ) -> c_int;
    pub(crate) fn zfs_log_remove(
        zilog: *mut Zilog,
        tx: *mut Tx,
        txtype: u64,
        dzp: *mut Znode,
        name: *const c_char,
        foid: u64,
        unlinked: Bool,
    );
    pub(crate) fn zfs_log_rename(
        zilog: *mut Zilog,
        tx: *mut Tx,
        txtype: u64,
        sdzp: *mut Znode,
        sname: *const c_char,
        tdzp: *mut Znode,
        tname: *const c_char,
        szp: *mut Znode,
    );
    pub(crate) fn zfs_panic_recover(fmt: *const c_char, ...);
    pub(crate) fn dmu_tx_hold_free(tx: *mut Tx, obj: u64, off: u64, len: u64);
    pub(crate) fn dmu_tx_mark_netfree(tx: *mut Tx);
    pub(crate) fn zap_add_int(os: *mut Objset, obj: u64, value: u64, tx: *mut Tx) -> c_int;
    pub(crate) fn dmu_free_long_range(os: *mut Objset, obj: u64, off: u64, len: u64) -> c_int;
    pub(crate) fn dmu_object_info(os: *mut Objset, obj: u64, doi: *mut ObjectInfo) -> c_int;
    pub(crate) fn sa_bulk_lookup(hdl: *mut SaHandle, bulk: *mut Bulk, count: c_int) -> c_int;
    pub(crate) fn sa_object_size(hdl: *mut SaHandle, blksize: *mut u32, nblocks: *mut u64);
    pub(crate) fn nvlist_free(nvl: *mut Nvlist);
    pub(crate) fn nvlist_lookup_byte_array(
        nvl: *mut Nvlist,
        name: *const c_char,
        value: *mut *mut u8,
        size: *mut c_uint,
    ) -> c_int;
    pub(crate) fn nvlist_add_byte_array(
        nvl: *mut Nvlist,
        name: *const c_char,
        value: *const u8,
        size: c_uint,
    ) -> c_int;
    pub(crate) fn nvlist_remove(nvl: *mut Nvlist, name: *const c_char, kind: c_int) -> c_int;
    pub(crate) fn nvlist_size(nvl: *mut Nvlist, size: *mut usize, encoding: c_int) -> c_int;
    pub(crate) fn nvlist_next_nvpair(nvl: *mut Nvlist, nvp: *mut Nvpair) -> *mut Nvpair;
    pub(crate) fn nvpair_name(nvp: *mut Nvpair) -> *const c_char;
    pub(crate) fn zfs_sa_get_xattr(zp: *mut Znode) -> c_int;
    pub(crate) fn zfs_sa_set_xattr(
        zp: *mut Znode,
        name: *const c_char,
        value: *const c_void,
        size: usize,
    ) -> c_int;
    /// The spl's `rw_enter` and `rw_exit` (`krw_t`'s writer is 0).
    pub(crate) fn rw_enter(l: *mut KRwLock, rw: c_int);
    pub(crate) fn rw_exit(l: *mut KRwLock);
    pub(crate) fn sa_lookup(hdl: *mut SaHandle, attr: u16, buf: *mut c_void, len: u32) -> c_int;
    pub(crate) fn zfs_rangelock_enter(
        rl: *mut RangeLock,
        off: u64,
        len: u64,
        kind: c_int,
    ) -> *mut LockedRange;
    pub(crate) fn zfs_rangelock_exit(lr: *mut LockedRange);
    pub(crate) fn sa_add_projid(hdl: *mut SaHandle, tx: *mut Tx, projid: u64) -> c_int;
    pub(crate) fn zfs_sa_set_scanstamp(zp: *mut Znode, xvap: *mut c_void, tx: *mut Tx);
    pub(crate) fn zfs_log_setattr(
        zilog: *mut Zilog,
        tx: *mut Tx,
        txtype: c_int,
        zp: *mut Znode,
        vap: *mut c_void,
        mask: u32,
        fuidp: *mut c_void,
    );
    pub(crate) fn zfs_log_truncate(
        zilog: *mut Zilog,
        tx: *mut Tx,
        txtype: c_int,
        zp: *mut Znode,
        off: u64,
        len: u64,
    );
    pub(crate) fn zfs_grow_blocksize(zp: *mut Znode, size: u64, tx: *mut Tx);
    pub(crate) fn zfs_is_readonly(z: *mut Zfsvfs) -> Bool;

    // modules/zfs/c/os_layer.c.
    pub(crate) fn zfs_abyss_objset_set_user(os: *mut Objset, user: *mut c_void);
    pub(crate) fn zfs_abyss_objset_dir(os: *mut Objset) -> *mut DslDir;
    pub(crate) fn zfs_abyss_snap_next(
        os: *mut Objset,
        name: *mut c_char,
        namelen: usize,
        id: *mut u64,
        off: *mut u64,
    ) -> c_int;
    pub(crate) fn zfs_abyss_snap_lookup(
        os: *mut Objset,
        name: *const c_char,
        id: *mut u64,
    ) -> c_int;
    pub(crate) fn zfs_abyss_snap_count(os: *mut Objset) -> u64;
    pub(crate) fn zfs_abyss_snap_cmtime(os: *mut Objset, sec: *mut u64, nsec: *mut u64);
    pub(crate) fn zfs_abyss_root_crtime(z: *mut Zfsvfs, sec: *mut u64, nsec: *mut u64) -> c_int;
    pub(crate) fn zfs_abyss_objset_nosync(os: *mut Objset);
    pub(crate) fn dmu_objset_name(os: *mut Objset, buf: *mut c_char);
    pub(crate) fn zfs_abyss_owned_objset(zfsvfs: *mut Zfsvfs, ds: *mut DslDataset) -> *mut Objset;
    pub(crate) fn zfs_abyss_activity_resumed(zfsvfs: *mut Zfsvfs);
    pub(crate) fn zfs_abyss_acl_cached_free(zp: *mut Znode);
    pub(crate) fn zfs_abyss_zil_header_flags(zilog: *mut Zilog) -> u64;
    pub(crate) fn zfs_abyss_zil_replay(os: *mut Objset, zfsvfs: *mut Zfsvfs) -> Bool;
    pub(crate) fn zfs_abyss_zil_unreplayable(zilog: *mut Zilog) -> u64;
    // modules/zfs/spl/src/mem.rs.
    pub(crate) fn zfs_kmem_alloc(size: usize, flags: c_int) -> *mut u8;
    pub(crate) fn zfs_kmem_free(p: *mut u8, size: usize);
    // zfs/zfs_vnops.c.
    pub(crate) fn zfs_getsecattr(
        zp: *mut Znode,
        vsecp: *mut super::aclset::VSecAttr,
        flag: c_int,
        cr: *mut c_void,
    ) -> c_int;
    pub(crate) fn zfs_setsecattr(
        zp: *mut Znode,
        vsecp: *mut super::aclset::VSecAttr,
        flag: c_int,
        cr: *mut c_void,
    ) -> c_int;
    pub(crate) fn zfs_abyss_clone_blksize(zfsvfs: *mut Zfsvfs) -> u64;
    pub(crate) fn zfs_abyss_dirlook(dzp: *mut Znode, name: *const c_char, zoid: *mut u64) -> c_int;
    pub(crate) fn zfs_abyss_readdir(
        zp: *mut Znode,
        offset: u64,
        show_ctldir: c_int,
        emit: Emit,
        arg: *mut c_void,
    ) -> c_int;
    pub(crate) fn zfs_abyss_readlink(
        zp: *mut Znode,
        buf: *mut u8,
        len: usize,
        done: *mut usize,
    ) -> c_int;
    pub(crate) fn zfs_read(
        zp: *mut Znode,
        uio: *mut ZfsUio,
        ioflag: c_int,
        cr: *mut c_void,
    ) -> c_int;
    pub(crate) fn zfs_abyss_getpages(zp: *mut Znode, start: u64, buf: *mut u8, len: u64) -> c_int;
    pub(crate) fn zfs_holey(zp: *mut Znode, cmd: c_ulong, off: *mut i64) -> c_int;
    pub(crate) fn zfs_clone_range(
        inzp: *mut Znode,
        inoff: *mut u64,
        outzp: *mut Znode,
        outoff: *mut u64,
        len: *mut u64,
        cr: *mut c_void,
    ) -> c_int;
    pub(crate) fn zfs_abyss_putpages(
        zp: *mut Znode,
        off: u64,
        len: u64,
        pagesz: u64,
        commit: c_int,
        copy: unsafe extern "C" fn(*mut c_void, u64, *mut u8) -> c_int,
        arg: *mut c_void,
    ) -> c_int;
    pub(crate) fn zfs_abyss_read_dbuf(zp: *mut Znode, uio: *mut ZfsUio, n: u64) -> c_int;
    pub(crate) fn zfs_abyss_acl_read(
        zp: *mut Znode,
        data: *mut *mut c_void,
        size: *mut c_int,
        count: *mut c_int,
        version: *mut c_int,
    ) -> c_int;
    pub(crate) fn zfs_abyss_acl_free(data: *mut c_void, size: c_int);
    pub(crate) fn zfs_fuid_map_ids(zp: *mut Znode, cr: *mut c_void, uid: *mut u32, gid: *mut u32);
    pub(crate) fn zfs_fuid_map_id(z: *mut Zfsvfs, fuid: u64, cr: *mut c_void, kind: c_int) -> u32;
    pub(crate) fn zfs_groupmember(z: *mut Zfsvfs, id: u64, cr: *mut c_void) -> c_int;
    pub(crate) fn zfs_access(zp: *mut Znode, mode: c_int, flag: c_int, cr: *mut c_void) -> c_int;
    pub(crate) fn zfs_write(
        zp: *mut Znode,
        uio: *mut ZfsUio,
        ioflag: c_int,
        cr: *mut c_void,
    ) -> c_int;
    pub(crate) fn zfs_fsync(zp: *mut Znode, syncflag: c_int, cr: *mut c_void) -> c_int;
    pub(crate) fn zfs_abyss_read_into(zp: *mut Znode, off: u64, len: u64, buf: *mut u8) -> c_int;
    pub(crate) fn zfs_abyss_setup_rw(zfsvfs: *mut Zfsvfs);
    pub(crate) fn dmu_objset_incompatible_encryption_version(os: *mut Objset) -> Bool;
}

/// Member `$f` of the C structure `$p` points to, read in place: the C writes some members of a
/// `zfsvfs_t` (its properties, from `zfs set`) and of a znode (its prefetch flag, its access
/// time) on other threads, so no reference to the whole structure is made.
macro_rules! rd {
    ($p:expr, $f:ident) => {{
        #[allow(unused_unsafe)]
        // SAFETY: the callers' pointers are live: a znode's file system outlives it, and a
        // znode lives until its vnode's reclaim; a plain read of one member, as the C's.
        let v = unsafe { (*$p).$f };
        v
    }};
}
pub(crate) use rd;

/// The tag the C's holds are taken under (`FTAG`): any address of the layer's.
pub(crate) fn tag() -> *const c_void {
    static TAG: u8 = 0;
    (&raw const TAG).cast()
}

// The same numbers modules/zfs/c/os_layer.c asserts of the C's own.
const _: () = {
    use core::mem::{offset_of, size_of};
    assert!(offset_of!(Zfsvfs, z_vfs) == 0);
    assert!(offset_of!(Zfsvfs, z_parent) == 8);
    assert!(offset_of!(Zfsvfs, z_os) == 16);
    assert!(offset_of!(Zfsvfs, z_flags) == 24);
    assert!(offset_of!(Zfsvfs, z_root) == 32);
    assert!(offset_of!(Zfsvfs, z_unlinkedobj) == 40);
    assert!(offset_of!(Zfsvfs, z_max_blksz) == 48);
    assert!(offset_of!(Zfsvfs, z_fuid_obj) == 56);
    assert!(offset_of!(Zfsvfs, z_fuid_size) == 64);
    assert!(offset_of!(Zfsvfs, z_fuid_idx) == 72);
    assert!(offset_of!(Zfsvfs, z_fuid_domain) == 104);
    assert!(offset_of!(Zfsvfs, z_fuid_lock) == 136);
    assert!(offset_of!(Zfsvfs, z_fuid_loaded) == 232);
    assert!(offset_of!(Zfsvfs, z_fuid_dirty) == 236);
    assert!(offset_of!(Zfsvfs, z_fuid_replay) == 240);
    assert!(offset_of!(Zfsvfs, z_log) == 248);
    assert!(offset_of!(Zfsvfs, z_acl_type) == 256);
    assert!(offset_of!(Zfsvfs, z_acl_mode) == 260);
    assert!(offset_of!(Zfsvfs, z_acl_inherit) == 264);
    assert!(offset_of!(Zfsvfs, z_case) == 268);
    assert!(offset_of!(Zfsvfs, z_utf8) == 272);
    assert!(offset_of!(Zfsvfs, z_norm) == 276);
    assert!(offset_of!(Zfsvfs, z_atime) == 280);
    assert!(offset_of!(Zfsvfs, z_unmounted) == 284);
    assert!(offset_of!(Zfsvfs, z_use_hold) == 288);
    assert!(offset_of!(Zfsvfs, z_teardown_lock) == 296);
    assert!(offset_of!(Zfsvfs, z_teardown_inactive_lock) == 392);
    assert!(offset_of!(Zfsvfs, z_all_znodes) == 488);
    assert!(offset_of!(Zfsvfs, z_znodes_lock) == 512);
    assert!(offset_of!(Zfsvfs, z_ctldir) == 576);
    assert!(offset_of!(Zfsvfs, z_show_ctldir) == 584);
    assert!(offset_of!(Zfsvfs, z_issnap) == 588);
    assert!(offset_of!(Zfsvfs, z_use_fuids) == 592);
    assert!(offset_of!(Zfsvfs, z_replay) == 596);
    assert!(offset_of!(Zfsvfs, z_use_sa) == 600);
    assert!(offset_of!(Zfsvfs, z_xattr_sa) == 604);
    assert!(offset_of!(Zfsvfs, z_use_namecache) == 608);
    assert!(offset_of!(Zfsvfs, z_longname) == 612);
    assert!(offset_of!(Zfsvfs, z_xattr) == 616);
    assert!(offset_of!(Zfsvfs, z_version) == 624);
    assert!(offset_of!(Zfsvfs, z_shares_dir) == 632);
    assert!(offset_of!(Zfsvfs, z_kstat) == 640);
    assert!(offset_of!(Zfsvfs, z_lock) == 864);
    assert!(offset_of!(Zfsvfs, z_userquota_obj) == 928);
    assert!(offset_of!(Zfsvfs, z_groupquota_obj) == 936);
    assert!(offset_of!(Zfsvfs, z_userobjquota_obj) == 944);
    assert!(offset_of!(Zfsvfs, z_groupobjquota_obj) == 952);
    assert!(offset_of!(Zfsvfs, z_projectquota_obj) == 960);
    assert!(offset_of!(Zfsvfs, z_projectobjquota_obj) == 968);
    assert!(offset_of!(Zfsvfs, z_defaultuserquota) == 976);
    assert!(offset_of!(Zfsvfs, z_defaultgroupquota) == 984);
    assert!(offset_of!(Zfsvfs, z_defaultprojectquota) == 992);
    assert!(offset_of!(Zfsvfs, z_defaultuserobjquota) == 1000);
    assert!(offset_of!(Zfsvfs, z_defaultgroupobjquota) == 1008);
    assert!(offset_of!(Zfsvfs, z_defaultprojectobjquota) == 1016);
    assert!(offset_of!(Zfsvfs, z_replay_eof) == 1024);
    assert!(offset_of!(Zfsvfs, z_attr_table) == 1032);
    assert!(offset_of!(Zfsvfs, z_hold_mtx) == 1040);
    assert!(offset_of!(Zfsvfs, z_unlinked_drain_task) == 5136);
    assert!(offset_of!(Znode, z_id) == 0);
    assert!(offset_of!(Znode, z_lock) == 8);
    assert!(offset_of!(Znode, z_parent_lock) == 72);
    assert!(offset_of!(Znode, z_name_lock) == 168);
    assert!(offset_of!(Znode, z_dirlocks) == 264);
    assert!(offset_of!(Znode, z_rangelock) == 272);
    assert!(offset_of!(Znode, z_unlinked) == 384);
    assert!(offset_of!(Znode, z_atime_dirty) == 388);
    assert!(offset_of!(Znode, z_zn_prefetch) == 392);
    assert!(offset_of!(Znode, z_is_sa) == 396);
    assert!(offset_of!(Znode, z_is_ctldir) == 400);
    assert!(offset_of!(Znode, z_suspended) == 404);
    assert!(offset_of!(Znode, z_blksz) == 408);
    assert!(offset_of!(Znode, z_seq) == 412);
    assert!(offset_of!(Znode, z_mapcnt) == 416);
    assert!(offset_of!(Znode, z_dnodesize) == 424);
    assert!(offset_of!(Znode, z_size) == 432);
    assert!(offset_of!(Znode, z_pflags) == 440);
    assert!(offset_of!(Znode, z_sync_cnt) == 448);
    assert!(offset_of!(Znode, z_mode) == 452);
    assert!(offset_of!(Znode, z_acl_lock) == 456);
    assert!(offset_of!(Znode, z_acl_cached) == 520);
    assert!(offset_of!(Znode, z_xattr_lock) == 528);
    assert!(offset_of!(Znode, z_xattr_cached) == 624);
    assert!(offset_of!(Znode, z_xattr_parent) == 632);
    assert!(offset_of!(Znode, z_projid) == 640);
    assert!(offset_of!(Znode, z_link_node) == 648);
    assert!(offset_of!(Znode, z_sa_hdl) == 664);
    assert!(offset_of!(Znode, z_zfsvfs) == 672);
    assert!(offset_of!(Znode, z_vnode) == 680);
    assert!(offset_of!(Znode, z_cached_symlink) == 688);
    assert!(offset_of!(Znode, z_uid) == 696);
    assert!(offset_of!(Znode, z_gid) == 704);
    assert!(offset_of!(Znode, z_gen) == 712);
    assert!(offset_of!(Znode, z_atime) == 720);
    assert!(offset_of!(Znode, z_links) == 736);
    assert!(offset_of!(LockedRange, lr_offset) == 32);
    assert!(offset_of!(LockedRange, lr_length) == 40);
    assert!(offset_of!(LockedRange, lr_type) == 52);
    assert!(offset_of!(ObjectInfo, doi_data_block_size) == 0);
    assert!(offset_of!(ObjectInfo, doi_type) == 8);
    assert!(offset_of!(ObjectInfo, doi_bonus_type) == 12);
    assert!(offset_of!(ObjectInfo, doi_bonus_size) == 16);
    assert!(size_of::<Zfsvfs>() == 5168);
    assert!(size_of::<Znode>() == 744);
    assert!(size_of::<LockedRange>() == 160);
    assert!(size_of::<ObjectInfo>() == 64);
    assert!(size_of::<KMutex>() == 64);
    assert!(size_of::<KRwLock>() == 96);
    assert!(size_of::<Rms>() == 96);
    assert!(size_of::<List>() == 24);
    assert!(size_of::<ListNode>() == 16);
    assert!(size_of::<Avl>() == 32);
    assert!(size_of::<DatasetKstats>() == 224);
    assert!(size_of::<RangeLock>() == 112);
    assert!(size_of::<Bulk>() == 40);
    assert!(size_of::<CVnode>() == 48);
    assert!(size_of::<CMount>() == 32);
    assert!(offset_of!(CVnode, v_data) == 0 && offset_of!(CVnode, v_type) == 8);
    assert!(offset_of!(CVnode, v_opaque) == 16);
    assert!(offset_of!(CMount, vfs_data) == 0 && offset_of!(CMount, vfs_flag) == 8);
    assert!(offset_of!(CMount, mnt_opaque) == 16);
};
