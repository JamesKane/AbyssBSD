// SPDX-License-Identifier: BSD-2-Clause
//! Names removed (docs/storage/zfs.md §8.3): `zfs_remove` and `zfs_rmdir`, under their C names
//! and FreeBSD's signatures, as `zfs_replay.c` calls them, and as the node operations do
//! (`zfs_remove_`, `zfs_rmdir_`); `zfs_link_destroy`; the unlinked set, which keeps a file
//! whose last name went until its last use does (`zfs_unlinked_add`), and its drain at mount
//! (`zfs_unlinked_drain`); and `zfs_rmnode`, which frees such a file's objects when its vnode
//! is reclaimed (`zfs_zinactive`), with `zfs_purgedir` for an extended attribute directory.
//!
//! Behavior reference: sys/contrib/openzfs/module/os/freebsd/zfs/zfs_vnops_os.c
//! (`zfs_remove_`, `zfs_remove`, `zfs_rmdir_`, `zfs_rmdir`, `zfs_freebsd_reclaim`), zfs_dir.c
//! (`zfs_link_destroy`, `zfs_dropname`, `zfs_dirempty`, `zfs_unlinked_add`,
//! `zfs_unlinked_drain`, `zfs_purgedir`, `zfs_rmnode`), zfs_znode_os.c (`zfs_zinactive`),
//! zfs_vfsops.c (`zfsvfs_setup`'s drain, `zfsvfs_task_unlinked_drain`).

use core::ffi::{CStr, c_char, c_int, c_void};
use core::ptr::null_mut;

use abi::errno::Errno;
use abi::stat::{S_IFDIR, S_IFMT};
use security::Cred;

use super::aclset::OldAclPhys;
use super::dir::{CONTENT_MODIFIED, ZRENAMING, bulk_count, delete_held, enter_verify, sync_always};
use super::sys::*;
use super::zfsvfs::errno;
use super::znode::{ObjHold, zfs_zget, zrele};

/// `zfs_dirlock_t` flags (`zfs_dir.h`): the entry must exist.
const ZEXISTS: c_int = 0x2;
/// The intent log's record types (`zil.h`).
const TX_REMOVE: u64 = 5;
const TX_RMDIR: u64 = 6;
/// `ZFS_NO_OBJECT`.
const NO_OBJECT: u64 = 0;
/// `DMU_OBJECT_END`: to the end of the object.
const OBJECT_END: u64 = u64::MAX;
/// `ZFS_DIRENT_OBJ`: a directory entry's object, below its type.
pub(crate) const DIRENT_OBJ_MASK: u64 = (1 << 48) - 1;
/// `VFS_RDONLY`.
pub(crate) const VFS_RDONLY: u64 = 0x1;

fn is_dir(zp: *mut Znode) -> bool {
    rd!(zp, z_mode) & S_IFMT == S_IFDIR
}

/// `zfs_link_destroy`: `name` taken out of `dzp`, and unless renaming, `zp`'s link count
/// lowered, and the file marked unlinked when its last name went (`ENOTEMPTY` for a
/// directory with entries); the directory's size, links and times set. Whether the file was
/// unlinked: the caller puts it in the unlinked set.
///
/// # Safety
/// Live znodes of an entered file system, both vnodes locked (or replaying), in the assigned
/// transaction `tx`.
pub(crate) unsafe fn link_destroy(
    dzp: *mut Znode,
    name: &CStr,
    zp: *mut Znode,
    tx: *mut Tx,
    flag: c_int,
) -> Result<bool, Errno> {
    let z = rd!(zp, z_zfsvfs);
    let zp_is_dir = u64::from(is_dir(zp));
    let mut unlinked = false;
    let (mut mtime, mut ctime) = ([0u64; 2], [0u64; 2]);
    // The znodes are reached through their raw places throughout, as the C calls below write
    // them too. SAFETY (for every block): the caller's contract; nothing else changes either
    // while their vnodes are locked; every place in a bulk list lives until its update
    // returns.
    if flag & ZRENAMING == 0 {
        // `zfs_dirempty`.
        if zp_is_dir != 0 && rd!(zp, z_size) != 2 {
            return Err(Errno::ENOTEMPTY);
        }
        // SAFETY: as above.
        let e = unsafe { zfs_abyss_dropname(dzp, name.as_ptr(), tx) };
        if e != 0 {
            return Err(errno(e));
        }
        if rd!(zp, z_links) <= zp_is_dir {
            // SAFETY: as above; the format's three conversions take the three numbers.
            unsafe {
                zfs_panic_recover(
                    c"zfs: link count on object %llu is %llu, should be at least %llu".as_ptr(),
                    rd!(zp, z_id),
                    rd!(zp, z_links),
                    zp_is_dir + 1,
                );
                (*zp).z_links = zp_is_dir + 1;
            }
        }
        let mut bulk = alloc::vec::Vec::with_capacity(3);
        // SAFETY: as above.
        unsafe {
            (*zp).z_links -= 1;
            if (*zp).z_links == zp_is_dir {
                (*zp).z_unlinked = 1;
                (*zp).z_links = 0;
                unlinked = true;
            } else {
                bulk.push(Bulk::of(z, ZPL_CTIME, (&raw mut ctime).cast(), 16));
                bulk.push(Bulk::of(z, ZPL_FLAGS, (&raw mut (*zp).z_pflags).cast(), 8));
                zfs_tstamp_update_setup(zp, STATE_CHANGED, mtime.as_mut_ptr(), ctime.as_mut_ptr());
            }
            bulk.push(Bulk::of(z, ZPL_LINKS, (&raw mut (*zp).z_links).cast(), 8));
            let _ = sa_bulk_update(rd!(zp, z_sa_hdl), bulk.as_mut_ptr(), bulk_count(&bulk), tx);
        }
    } else {
        // SAFETY: as above.
        let e = unsafe { zfs_abyss_dropname(dzp, name.as_ptr(), tx) };
        if e != 0 {
            return Err(errno(e));
        }
    }
    // SAFETY: as above.
    unsafe {
        (*dzp).z_size = (*dzp).z_size.wrapping_sub(1);
        (*dzp).z_links = (*dzp).z_links.wrapping_sub(zp_is_dir);
        let mut bulk = [
            Bulk::of(z, ZPL_LINKS, (&raw mut (*dzp).z_links).cast(), 8),
            Bulk::of(z, ZPL_SIZE, (&raw mut (*dzp).z_size).cast(), 8),
            Bulk::of(z, ZPL_CTIME, (&raw mut ctime).cast(), 16),
            Bulk::of(z, ZPL_MTIME, (&raw mut mtime).cast(), 16),
            Bulk::of(z, ZPL_FLAGS, (&raw mut (*dzp).z_pflags).cast(), 8),
        ];
        zfs_tstamp_update_setup(
            dzp,
            CONTENT_MODIFIED,
            mtime.as_mut_ptr(),
            ctime.as_mut_ptr(),
        );
        let _ = sa_bulk_update(rd!(dzp, z_sa_hdl), bulk.as_mut_ptr(), 5, tx);
    }
    Ok(unlinked)
}

/// `zfs_unlinked_add`: an unlinked file into the set that keeps it until its objects are
/// freed (`zfs_rmnode`), or a later mount's drain frees them.
///
/// # Safety
/// `zp` is a live znode of an entered file system, unlinked, in the assigned transaction `tx`.
pub(crate) unsafe fn unlinked_add(zp: *mut Znode, tx: *mut Tx) {
    debug_assert!(rd!(zp, z_unlinked) != 0 && rd!(zp, z_links) == 0);
    // SAFETY: the caller's contract.
    unsafe { zfs_abyss_unlinked_add(rd!(zp, z_zfsvfs), rd!(zp, z_id), tx) };
}

/// `zfs_remove`: the file named `name` in `dzp` found (`zfs_lookup_internal`), then removed
/// as the node operation removes it.
///
/// # Safety
/// The C's contract: a live directory znode of an entered file system, its vnode locked (or
/// replaying), `name` a string, `cr` live.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn zfs_remove(
    dzp: *mut Znode,
    name: *const c_char,
    cr: *mut c_void,
    _flags: c_int,
) -> c_int {
    // SAFETY: the caller's contract.
    let name = unsafe { CStr::from_ptr(name) };
    // SAFETY: as above.
    match unsafe { by_name(dzp, name, |zp| remove(dzp, zp, name, cr.cast())) } {
        Ok(()) => 0,
        Err(e) => e as c_int,
    }
}

/// `zfs_rmdir`: as [`zfs_remove`], for a directory.
///
/// # Safety
/// As [`zfs_remove`].
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn zfs_rmdir(
    dzp: *mut Znode,
    name: *const c_char,
    _cwd: *mut Znode,
    cr: *mut c_void,
    _flags: c_int,
) -> c_int {
    // SAFETY: the caller's contract.
    let name = unsafe { CStr::from_ptr(name) };
    // SAFETY: as above.
    match unsafe { by_name(dzp, name, |zp| rmdir(dzp, zp, name, cr.cast())) } {
        Ok(()) => 0,
        Err(e) => e as c_int,
    }
}

/// `zfs_lookup_internal` for a removal: the znode `dzp` names `name`, given to `f` with a
/// reference that is dropped after it (`vput`).
///
/// # Safety
/// As [`zfs_remove`]; `f` is given a live znode.
unsafe fn by_name(
    dzp: *mut Znode,
    name: &CStr,
    f: impl FnOnce(*mut Znode) -> Result<(), Errno>,
) -> Result<(), Errno> {
    let z = rd!(dzp, z_zfsvfs);
    let mut zp = null_mut();
    {
        // SAFETY: the caller's contract.
        let _in = unsafe { enter_verify(dzp) }?;
        let mut zoid = 0u64;
        // SAFETY: entered; a C string and a place for the result.
        let e = unsafe { zfs_abyss_dirlook(dzp, name.as_ptr(), &raw mut zoid) };
        if e != 0 {
            return Err(errno(e));
        }
        // SAFETY: entered; the place is writable.
        let e = unsafe { zfs_zget(z, zoid, &raw mut zp) };
        if e != 0 {
            return Err(errno(e));
        }
    }
    let result = f(zp);
    // SAFETY: the reference `zfs_zget` gave.
    unsafe { zrele(zp) };
    result
}

/// `zfs_remove_`: the file `zp` named `name` in `dzp` removed, with its extended attribute
/// directory's hold, and put in the unlinked set when it was its last name.
///
/// # Safety
/// Live znodes of one file system, both vnodes locked (or replaying); `cr` live.
pub(crate) unsafe fn remove(
    dzp: *mut Znode,
    zp: *mut Znode,
    name: &CStr,
    cr: *const Cred,
) -> Result<(), Errno> {
    let z = rd!(dzp, z_zfsvfs);
    // SAFETY: the caller's contract.
    let _in = unsafe { enter_verify(dzp) }?;
    if rd!(zp, z_sa_hdl).is_null() {
        return Err(Errno::EIO);
    }
    let zilog = rd!(z, z_log);
    let mut xzp: *mut Znode = null_mut();
    // SAFETY (for every block): entered, and both vnodes locked throughout.
    let result = 'out: {
        // SAFETY: as above.
        if let Err(e) = unsafe { super::acl::zaccess_delete(dzp, zp, cr) } {
            break 'out Err(e);
        }
        if is_dir(zp) {
            break 'out Err(Errno::EPERM);
        }
        let obj = rd!(zp, z_id);
        let mut xattr_obj = 0u64;
        // SAFETY: as above; the place is 8 bytes.
        let e = unsafe {
            sa_lookup(
                rd!(zp, z_sa_hdl),
                attr(z, ZPL_XATTR),
                (&raw mut xattr_obj).cast(),
                8,
            )
        };
        if e == 0 && xattr_obj != 0 {
            // FreeBSD asserts this finds the directory (`ASSERT0`, debug builds only); a
            // damaged pool's number finds none, and the removal goes on without its hold.
            // SAFETY: as above.
            if unsafe { zfs_zget(z, xattr_obj, &raw mut xzp) } != 0 {
                xzp = null_mut();
            }
        }
        // SAFETY: as above.
        unsafe {
            let tx = dmu_tx_create(rd!(z, z_os));
            dmu_tx_hold_zap(tx, rd!(dzp, z_id), 0, name.as_ptr());
            dmu_tx_hold_sa(tx, rd!(zp, z_sa_hdl), 0);
            zfs_sa_upgrade_txholds(tx, zp);
            zfs_sa_upgrade_txholds(tx, dzp);
            if !xzp.is_null() {
                dmu_tx_hold_sa(tx, rd!(zp, z_sa_hdl), 1);
                dmu_tx_hold_sa(tx, rd!(xzp, z_sa_hdl), 0);
            }
            dmu_tx_hold_zap(tx, rd!(z, z_unlinkedobj), 0, core::ptr::null());
            // The removal frees space: it may go ahead when the pool is full.
            dmu_tx_mark_netfree(tx);
            let e = dmu_tx_assign(tx, DMU_TX_WAIT);
            if e != 0 {
                dmu_tx_abort(tx);
                // FreeBSD returns here holding the attribute directory's reference, which then
                // never goes; it is let go below.
                break 'out Err(errno(e));
            }
            match link_destroy(dzp, name, zp, tx, ZEXISTS) {
                Err(e) => {
                    dmu_tx_commit(tx);
                    break 'out Err(e);
                }
                Ok(unlinked) => {
                    if unlinked {
                        unlinked_add(zp, tx);
                    }
                    zfs_log_remove(
                        zilog,
                        tx,
                        TX_REMOVE,
                        dzp,
                        name.as_ptr(),
                        obj,
                        unlinked.into(),
                    );
                    dmu_tx_commit(tx);
                }
            }
        }
        Ok(())
    };
    if !xzp.is_null() {
        // SAFETY: the reference `zfs_zget` gave.
        unsafe { zrele(xzp) };
    }
    result?;
    // SAFETY: entered.
    match unsafe { sync_always(z) } {
        0 => Ok(()),
        e => Err(errno(e)),
    }
}

/// `zfs_rmdir_`: the directory `zp` named `name` in `dzp` removed, if it has no entries, and
/// put in the unlinked set.
///
/// # Safety
/// As [`remove`].
pub(crate) unsafe fn rmdir(
    dzp: *mut Znode,
    zp: *mut Znode,
    name: &CStr,
    cr: *const Cred,
) -> Result<(), Errno> {
    let z = rd!(dzp, z_zfsvfs);
    // SAFETY: the caller's contract.
    let _in = unsafe { enter_verify(dzp) }?;
    if rd!(zp, z_sa_hdl).is_null() {
        return Err(Errno::EIO);
    }
    // SAFETY: entered, both vnodes locked.
    unsafe { super::acl::zaccess_delete(dzp, zp, cr) }?;
    if !is_dir(zp) {
        return Err(Errno::ENOTDIR);
    }
    // SAFETY: entered and locked throughout.
    unsafe {
        let tx = dmu_tx_create(rd!(z, z_os));
        dmu_tx_hold_zap(tx, rd!(dzp, z_id), 0, name.as_ptr());
        dmu_tx_hold_sa(tx, rd!(zp, z_sa_hdl), 0);
        dmu_tx_hold_zap(tx, rd!(z, z_unlinkedobj), 0, core::ptr::null());
        zfs_sa_upgrade_txholds(tx, zp);
        zfs_sa_upgrade_txholds(tx, dzp);
        dmu_tx_mark_netfree(tx);
        let e = dmu_tx_assign(tx, DMU_TX_WAIT);
        if e != 0 {
            dmu_tx_abort(tx);
            return Err(errno(e));
        }
        let result = link_destroy(dzp, name, zp, tx, ZEXISTS);
        if let Ok(unlinked) = result {
            if unlinked {
                unlinked_add(zp, tx);
            }
            zfs_log_remove(
                rd!(z, z_log),
                tx,
                TX_RMDIR,
                dzp,
                name.as_ptr(),
                NO_OBJECT,
                0,
            );
        }
        dmu_tx_commit(tx);
        result?;
        match sync_always(z) {
            0 => Ok(()),
            e => Err(errno(e)),
        }
    }
}

/// `zfs_zinactive` at a vnode's reclaim: an unlinked file's objects freed (`zfs_rmnode`),
/// unless the mount is read-only, when it stays in the unlinked set for a later drain. The
/// znode itself goes after, with its node.
///
/// # Safety
/// `zp` is the reclaimed vnode's znode, which nothing else reaches; its file system outlives
/// it.
pub(crate) unsafe fn zinactive(zp: *mut Znode) {
    let z = rd!(zp, z_zfsvfs);
    let readonly = rd!(rd!(z, z_vfs), vfs_flag) & VFS_RDONLY != 0;
    if !rd!(zp, z_sa_hdl).is_null() && rd!(zp, z_unlinked) != 0 && !readonly {
        // SAFETY: the caller's contract.
        crate::os::stack::measure(crate::os::stack::Path::Free, || unsafe { rmnode(zp) });
    }
}

/// `zfs_rmnode`: an unlinked file's data freed, then its objects (and its old-layout access
/// list's) in one transaction that takes it out of the unlinked set, adding its extended
/// attribute directory, which a drain then frees. On a failure the file stays in the set and
/// its attribute handle is let go with the znode.
///
/// # Safety
/// As [`zinactive`], with the handle made and the mount writable.
unsafe fn rmnode(zp: *mut Znode) {
    let z = rd!(zp, z_zfsvfs);
    let os = rd!(z, z_os);
    let obj = rd!(zp, z_id);
    debug_assert_eq!(rd!(zp, z_links), 0);
    // SAFETY (for every block): the caller's contract.
    let failed = if is_dir(zp) && rd!(zp, z_pflags) & PFLAG_XATTR != 0 {
        // SAFETY: as above.
        (unsafe { purgedir(zp) }) != 0
    } else {
        // SAFETY: as above.
        (unsafe { dmu_free_long_range(os, obj, 0, OBJECT_END) }) != 0
    };
    if failed {
        return;
    }
    let mut xattr_obj = 0u64;
    // SAFETY: as above; the place is 8 bytes.
    if unsafe {
        sa_lookup(
            rd!(zp, z_sa_hdl),
            attr(z, ZPL_XATTR),
            (&raw mut xattr_obj).cast(),
            8,
        )
    } != 0
    {
        xattr_obj = 0;
    }
    // SAFETY: as above.
    let acl_obj = unsafe { external_acl(zp) };
    // SAFETY: as above.
    unsafe {
        let tx = dmu_tx_create(os);
        dmu_tx_hold_free(tx, obj, 0, OBJECT_END);
        dmu_tx_hold_zap(tx, rd!(z, z_unlinkedobj), 0, core::ptr::null());
        if xattr_obj != 0 {
            dmu_tx_hold_zap(tx, rd!(z, z_unlinkedobj), 1, core::ptr::null());
        }
        if acl_obj != 0 {
            dmu_tx_hold_free(tx, acl_obj, 0, OBJECT_END);
        }
        zfs_sa_upgrade_txholds(tx, zp);
        if dmu_tx_assign(tx, DMU_TX_WAIT) != 0 {
            dmu_tx_abort(tx);
            return;
        }
        if xattr_obj != 0 {
            // FreeBSD verifies this (`VERIFY3U`, a panic); it fails only on a damaged pool
            // whose set has the directory already (`EEXIST`), which then stays listed.
            let _ = zap_add_int(os, rd!(z, z_unlinkedobj), xattr_obj, tx);
        }
        zfs_abyss_unlinked_remove(z, obj, tx);
        // `zfs_znode_delete`, the znode freed by its node after.
        let hold = ObjHold::enter(z, obj);
        delete_held(zp, tx);
        drop(hold);
        dmu_tx_commit(tx);
        if xattr_obj != 0 {
            drain_later(z);
        }
    }
}

/// [`external_acl`] under its C name, for `zfs_sa_upgrade_txholds`.
///
/// # Safety
/// As [`external_acl`].
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn zfs_external_acl(zp: *mut Znode) -> u64 {
    // SAFETY: the caller's contract.
    unsafe { external_acl(zp) }
}

/// `zfs_external_acl`: an old-layout file's access list object, or 0.
///
/// # Safety
/// `zp` is a live znode with its handle.
pub(crate) unsafe fn external_acl(zp: *mut Znode) -> u64 {
    if rd!(zp, z_is_sa) != 0 {
        return 0;
    }
    let z = rd!(zp, z_zfsvfs);
    let mut old = OldAclPhys::default();
    // SAFETY: the caller's contract; the place is the attribute's size.
    let e = unsafe {
        sa_lookup(
            rd!(zp, z_sa_hdl),
            attr(z, ZPL_ZNODE_ACL),
            (&raw mut old).cast(),
            u32::try_from(size_of::<OldAclPhys>()).unwrap_or(0),
        )
    };
    if e == 0 { old.external } else { 0 }
}

/// `zfs_znode_acl_version`: the form of the file's list, the FUID form's for a file with
/// system attributes.
///
/// # Safety
/// `zp` is a live znode with its handle.
pub(crate) unsafe fn acl_version(zp: *mut Znode) -> u64 {
    if rd!(zp, z_is_sa) != 0 {
        return super::aclset::VERSION_FUID_FORM;
    }
    let z = rd!(zp, z_zfsvfs);
    let mut old = OldAclPhys::default();
    // SAFETY: the caller's contract; the place is the attribute's size.
    let e = unsafe {
        sa_lookup(
            rd!(zp, z_sa_hdl),
            attr(z, ZPL_ZNODE_ACL),
            (&raw mut old).cast(),
            u32::try_from(size_of::<OldAclPhys>()).unwrap_or(0),
        )
    };
    // FreeBSD verifies a lookup that fails is a file with system attributes'; on a damaged
    // pool it is taken for the FUID form.
    if e == 0 {
        u64::from(old.version)
    } else {
        super::aclset::VERSION_FUID_FORM
    }
}

/// What [`purgedir`]'s walk keeps.
struct Purge {
    dzp: *mut Znode,
    skipped: u32,
}

/// `zfs_purgedir`: an unlinked extended attribute directory's files removed, each into the
/// unlinked set as its last name goes. How many could not be.
///
/// # Safety
/// As [`rmnode`], for a directory.
unsafe fn purgedir(dzp: *mut Znode) -> u32 {
    /// One entry: its file found and its name destroyed.
    unsafe extern "C" fn each(arg: *mut c_void, name: *const c_char, value: u64) {
        // SAFETY: `purgedir`'s walk, for this call only; the name is the cursor's, a string.
        let (p, name) = unsafe { (&mut *arg.cast::<Purge>(), CStr::from_ptr(name)) };
        let dzp = p.dzp;
        let z = rd!(dzp, z_zfsvfs);
        let mut xzp = null_mut();
        // SAFETY: the directory's file system is live, as `purgedir`'s caller has it.
        if unsafe { zfs_zget(z, value & DIRENT_OBJ_MASK, &raw mut xzp) } != 0 {
            p.skipped += 1;
            return;
        }
        // SAFETY: both znodes are live; nothing else names the attribute directory's files.
        unsafe {
            let tx = dmu_tx_create(rd!(z, z_os));
            dmu_tx_hold_sa(tx, rd!(dzp, z_sa_hdl), 0);
            dmu_tx_hold_zap(tx, rd!(dzp, z_id), 0, name.as_ptr());
            dmu_tx_hold_sa(tx, rd!(xzp, z_sa_hdl), 0);
            dmu_tx_hold_zap(tx, rd!(z, z_unlinkedobj), 0, core::ptr::null());
            zfs_sa_upgrade_txholds(tx, xzp);
            dmu_tx_mark_netfree(tx);
            if dmu_tx_assign(tx, DMU_TX_WAIT) != 0 {
                dmu_tx_abort(tx);
                zrele(xzp);
                p.skipped += 1;
                return;
            }
            match link_destroy(dzp, name, xzp, tx, 0) {
                Ok(true) => unlinked_add(xzp, tx),
                Ok(false) => {}
                Err(_) => p.skipped += 1,
            }
            dmu_tx_commit(tx);
            zrele(xzp);
        }
    }
    let mut p = Purge { dzp, skipped: 0 };
    let z = rd!(dzp, z_zfsvfs);
    // SAFETY: the caller's contract; `each` gets `p` for this call only.
    let e =
        unsafe { zfs_abyss_zap_each(rd!(z, z_os), rd!(dzp, z_id), each, (&raw mut p).cast(), 0) };
    if e != Errno::ENOENT as c_int {
        p.skipped += 1;
    }
    p.skipped
}

/// `zfs_unlinked_drain`: every file the unlinked set keeps, left by a crash or a read-only
/// mount (or an extended attribute directory's, from [`rmnode`]), marked unlinked and let
/// go, so its reclaim frees it.
///
/// Not entered, as FreeBSD's is not: at mount nothing else reaches the file system yet; after `mount -u -o rw` it may run beside live operations, which `zfs_zget`'s refusal of an unlinked file allows, and
/// the queued drain runs before an unmount's teardown, which waits for the release queue.
/// Run before a replay, it will come before the intent log's (docs/storage/zfs.md §8.2).
///
/// # Safety
/// `zfsvfs` is mounted read-write, and stays so until this returns.
pub(crate) unsafe fn unlinked_drain(zfsvfs: *mut Zfsvfs) {
    /// One object of the set.
    unsafe extern "C" fn each(arg: *mut c_void, _name: *const c_char, obj: u64) {
        let z = arg.cast::<Zfsvfs>();
        // SAFETY: zeroed is a valid `dmu_object_info_t` to fill.
        let mut doi: ObjectInfo = unsafe { core::mem::zeroed() };
        // A freed object stays listed if a crash came between: skipped.
        // SAFETY: the drain's contract.
        if unsafe { dmu_object_info(rd!(z, z_os), obj, &raw mut doi) } != 0 {
            return;
        }
        // FreeBSD asserts the object is a file or a directory (debug builds only); on a
        // damaged pool another kind is refused by the load below, or freed as FreeBSD's
        // release build frees it.
        let mut zp = null_mut();
        // A file still in use (removed while open, its vnode live) is not found: its own
        // reclaim frees it.
        // SAFETY: as above.
        if unsafe { zfs_zget(z, obj, &raw mut zp) } != 0 {
            return;
        }
        // Nothing else reaches the file: no name leads to it, and a live vnode of it would
        // have been unlinked already, so it is not locked as FreeBSD's is.
        // SAFETY: the znode `zfs_zget` gave; its file system is live.
        unsafe {
            if rd!(zp, z_links) != 0 {
                let tx = dmu_tx_create(rd!(z, z_os));
                dmu_tx_hold_sa(tx, rd!(zp, z_sa_hdl), 0);
                if dmu_tx_assign(tx, DMU_TX_WAIT) != 0 {
                    dmu_tx_abort(tx);
                    zrele(zp);
                    return;
                }
                (*zp).z_links = 0;
                // FreeBSD verifies the update, which fails only on a damaged pool.
                let _ = sa_update(
                    rd!(zp, z_sa_hdl),
                    attr(z, ZPL_LINKS),
                    (&raw mut (*zp).z_links).cast(),
                    8,
                    tx,
                );
                dmu_tx_commit(tx);
            }
            (*zp).z_unlinked = 1;
            zrele(zp);
        }
    }
    // SAFETY: the caller's contract; `each` gets the file system for this call only.
    let _ = unsafe {
        zfs_abyss_zap_each(
            rd!(zfsvfs, z_os),
            rd!(zfsvfs, z_unlinkedobj),
            each,
            zfsvfs.cast(),
            0,
        )
    };
}

/// `zfsvfs_task_unlinked_drain`, queued by [`rmnode`] for the extended attribute directory it
/// added: on the pool's release queue, which an unmount waits for before its teardown (FreeBSD
/// cancels or waits for its task there).
///
/// # Safety
/// `zfsvfs` is mounted read-write.
unsafe fn drain_later(zfsvfs: *mut Zfsvfs) {
    /// The queued drain.
    unsafe extern "C" fn task(arg: *mut c_void) {
        // SAFETY: queued by `drain_later`; the unmount waits for it.
        unsafe { unlinked_drain(arg.cast()) };
    }
    // SAFETY: the caller's contract.
    let tq = unsafe { dsl_pool_zrele_taskq(dmu_objset_pool(rd!(zfsvfs, z_os))) };
    // SAFETY: as above; `TQ_SLEEP` (0) waits for memory, so the task is queued.
    let _ = unsafe { taskq_dispatch(tq, task, zfsvfs.cast(), 0) };
}
