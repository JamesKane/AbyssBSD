// SPDX-License-Identifier: BSD-2-Clause
//! Znodes: a file's in-memory state, which the C reads and writes as `znode_t`, made when the
//! VFS loads a file it has no vnode for (`zfs_zget`'s new-znode path, `zfs_znode_alloc`) and
//! freed when the VFS reclaims the vnode (`zfs_freebsd_reclaim`). The VFS's vnode table is the
//! identity: one vnode, so one znode, per object while it is in use.
//!
//! Each znode sits in one allocation with the placeholder vnode its `z_vnode` points to, which
//! the C reads only for the file's type.
//!
//! Behavior reference: sys/contrib/openzfs/module/os/freebsd/zfs/zfs_znode_os.c and
//! zfs_vnops_os.c.

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use core::ffi::{c_int, c_void};
use core::ptr::null_mut;
use core::sync::atomic::{AtomicU64, Ordering};

use abi::errno::Errno;
use abi::stat::{S_IFBLK, S_IFCHR, S_IFDIR, S_IFIFO, S_IFLNK, S_IFMT, S_IFREG, S_IFSOCK};
use abi::time::Timespec;
use sched::Sleepable;
use vfs::node::{
    Attr, Create, DirEntry, DirectoryNode, Kind, Made, NewNode, Node, NodeOps, Perm, RegularNode,
    SetAttr, SymlinkNode,
};
use vfs::pager::Detachable;
use vfs::{Cred, Uio};
use vm::object::{Object, PageIndex, Pager, PagerError};

use super::sys::*;
use super::zfsvfs::errno;
use crate::os::stack::{Path, measure};

/// A znode and its placeholder vnode, in one allocation that does not move while the C may
/// reach it.
#[repr(C)]
pub(crate) struct ZBox {
    pub(crate) zn: Znode,
    pub(crate) vn: CVnode,
    /// The file's VM object, made at its first mapping or page-cache use
    /// (`vnode_create_vobject`), and the kernel's hold on its pager, which reclaim takes back.
    /// Here, beside the vnode, for the C's `vn_has_cached_data`.
    object: sync::PreemptLock<Option<(Arc<Object>, Arc<Detachable>)>>,
    /// The access list as read (`z_acl_cached`, which the C's own code leaves null).
    acl: sync::PreemptLock<Option<super::acl::Acl>>,
    /// The size the pager answers (`vnp_size`), set as `vnode_pager_setsize` sets it; zero
    /// from the zeroed allocation until the object is made.
    psize: AtomicU64,
    /// Moved before the file's data changes under its resident pages (a write's
    /// `update_pages`, a size change, a purge): the pager's [`Pager::stamp`], which a fill that
    /// read before it finds moved and reads again.
    stamp: AtomicU64,
    /// The C's references (`zfs_zget`'s, which `zrele` drops): uses of the vnode, so the last
    /// going runs `inactive` as FreeBSD's `vrele` does.
    holds: sync::PreemptLock<Vec<vfs::VnodeUse>>,
    /// A znode `zfs_mknode` made, its transaction committed, waiting for its vnode: the first
    /// load of its object takes it (under the object's hold) instead of making another.
    made: core::sync::atomic::AtomicBool,
}

/// A page's size, in bytes.
const PAGE: u64 = vm::PAGE_SIZE;

/// `IFTOVT`, as the C's `vtype_t`.
fn vtype(mode: u16) -> c_int {
    match mode & S_IFMT {
        S_IFREG => 1,
        S_IFDIR => 2,
        S_IFBLK => 3,
        S_IFCHR => 4,
        S_IFLNK => 5,
        S_IFSOCK => 6,
        S_IFIFO => 7,
        _ => 0,
    }
}

/// `ZFS_OBJ_MUTEX`: the lock that keeps one object's znode from being made twice, or freed
/// while made.
pub(crate) struct ObjHold(*mut KMutex);

impl ObjHold {
    /// # Safety
    /// `zfsvfs` is live.
    pub(crate) unsafe fn enter(zfsvfs: *mut Zfsvfs, obj: u64) -> Self {
        #[allow(clippy::cast_possible_truncation, reason = "a hash within the table")]
        let i = (obj as usize) & (OBJ_MTX_SZ - 1);
        // SAFETY: the caller's contract; the table's locks live as long as it.
        let m = unsafe { &raw mut (*zfsvfs).z_hold_mtx[i] };
        // SAFETY: made with the `zfsvfs_t`.
        unsafe { mutex_enter(m) };
        Self(m)
    }
}

impl Drop for ObjHold {
    fn drop(&mut self) {
        // SAFETY: entered in `enter`.
        unsafe { mutex_exit(self.0) };
    }
}

/// `zfs_rangelock_cb`: an append is a write at the end, and a write that may grow the
/// file's one block locks the whole file.
unsafe extern "C" fn rangelock_cb(new: *mut LockedRange, arg: *mut c_void) {
    // SAFETY: the range lock passes the range it is taking and the znode it was made with.
    let (new, zp) = unsafe { (&mut *new, &*arg.cast::<Znode>()) };
    if new.lr_type == RL_APPEND {
        new.lr_offset = rd!(zp, z_size);
        new.lr_type = RL_WRITER;
    }
    let blksz = u64::from(rd!(zp, z_blksz));
    let end = rd!(zp, z_size).max(new.lr_offset.saturating_add(new.lr_length));
    // SAFETY: a znode's file system outlives it.
    let max = unsafe { (*rd!(zp, z_zfsvfs)).z_max_blksz };
    if rd!(zp, z_size) <= blksz && end > blksz && (!blksz.is_power_of_two() || blksz < max) {
        new.lr_offset = 0;
        new.lr_length = u64::MAX;
    }
}

/// A new `ZBox`, its locks made (`zfs_znode_cache_constructor`).
fn new_box() -> *mut ZBox {
    let layout = core::alloc::Layout::new::<ZBox>();
    // SAFETY: a nonzero size; zeroed is the C's starting state of every member.
    let zb = unsafe { alloc::alloc::alloc_zeroed(layout) }.cast::<ZBox>();
    if zb.is_null() {
        alloc::alloc::handle_alloc_error(layout);
    }
    // SAFETY: just allocated, and the C's functions make each member in place.
    unsafe {
        let zp = &raw mut (*zb).zn;
        list_link_init(&raw mut (*zp).z_link_node);
        mutex_init(&raw mut (*zp).z_lock, core::ptr::null(), 0, null_mut());
        mutex_init(&raw mut (*zp).z_acl_lock, core::ptr::null(), 0, null_mut());
        rw_init(
            &raw mut (*zp).z_xattr_lock,
            core::ptr::null(),
            0,
            null_mut(),
        );
        zfs_rangelock_init(&raw mut (*zp).z_rangelock, rangelock_cb, zp.cast());
        (*zp).z_vnode = &raw mut (*zb).vn;
        (*zb).vn.v_data = zp;
        (&raw mut (*zb).object).write(sync::PreemptLock::new(None));
        (&raw mut (*zb).acl).write(sync::PreemptLock::new(None));
        (&raw mut (*zb).holds).write(sync::PreemptLock::new(Vec::new()));
        (&raw mut (*zb).made).write(core::sync::atomic::AtomicBool::new(false));
    }
    zb
}

/// Frees a `ZBox` (`zfs_znode_cache_destructor`, `zfs_znode_free_kmem`).
///
/// # Safety
/// `zb` came from `new_box`, has no attribute handle, and nothing reaches it.
unsafe fn free_box(zb: *mut ZBox) {
    // SAFETY: the caller's contract.
    unsafe {
        let zp = &raw mut (*zb).zn;
        if !(*zp).z_xattr_cached.is_null() {
            nvlist_free((*zp).z_xattr_cached);
        }
        // Only the access-list code caches a list, and it comes with `zfs_zaccess` (docs/storage/zfs.md
        // §8.6), which frees it here.
        debug_assert!((*zp).z_acl_cached.is_null());
        mutex_destroy(&raw mut (*zp).z_lock);
        mutex_destroy(&raw mut (*zp).z_acl_lock);
        rw_destroy(&raw mut (*zp).z_xattr_lock);
        zfs_rangelock_fini(&raw mut (*zp).z_rangelock);
        core::ptr::drop_in_place(&raw mut (*zb).object);
        core::ptr::drop_in_place(&raw mut (*zb).acl);
        core::ptr::drop_in_place(&raw mut (*zb).holds);
        alloc::alloc::dealloc(zb.cast(), core::alloc::Layout::new::<ZBox>());
    }
}

/// `zfs_zget` for an object the VFS has no vnode for: its znode made from its attributes
/// (`zfs_znode_alloc`), as the node of the kind its mode says.
pub(crate) fn load(s: &Sleepable, zfsvfs: *mut Zfsvfs, obj: u64) -> Result<NodeOps, Errno> {
    // The caller entered the file system, which is live.
    let z = zfsvfs;
    let mut tries = 0;
    let zb = loop {
        // SAFETY: as above.
        let _hold = unsafe { ObjHold::enter(zfsvfs, obj) };
        let mut db = null_mut();
        // SAFETY: the objset is owned while mounted.
        let error = unsafe { sa_buf_hold(rd!(z, z_os), obj, core::ptr::null(), &raw mut db) };
        if error != 0 {
            return Err(errno(error));
        }
        // SAFETY: zeroed is a valid `dmu_object_info_t` to fill.
        let mut doi: ObjectInfo = unsafe { core::mem::zeroed() };
        // SAFETY: held above.
        unsafe { dmu_object_info_from_db(db, &raw mut doi) };
        if doi.doi_bonus_type != DMU_OT_SA
            && (doi.doi_bonus_type != DMU_OT_ZNODE || doi.doi_bonus_size < ZNODE_PHYS_SIZE)
        {
            // SAFETY: held above.
            unsafe { sa_buf_rele(db, core::ptr::null()) };
            return Err(Errno::EINVAL);
        }
        // SAFETY: held above.
        let hdl = unsafe { dmu_buf_get_user(db) };
        if !hdl.is_null() {
            // SAFETY: held above; a handle's user pointer is its znode, kept by this hold.
            let user = unsafe {
                sa_buf_rele(db, core::ptr::null());
                sa_get_userdata(hdl.cast()).cast::<Znode>()
            };
            // A znode just made, whose vnode this load makes.
            let taken = !user.is_null()
                // SAFETY: as above.
                && unsafe {
                    (*zbox(user))
                        .made
                        .swap(false, core::sync::atomic::Ordering::AcqRel)
                };
            if taken {
                break zbox(user);
            }
            // The vnode table had none, so this is a znode being reclaimed, or one being made
            // whose transaction is not yet committed: its handle goes, or its made flag is
            // set, under this object's hold, which this thread waits out.
            drop(_hold);
            sched::let_run(s, &mut tries);
            continue;
        }
        // SAFETY: held above, and no znode has the object.
        let made = unsafe {
            alloc(
                zfsvfs,
                db,
                doi.doi_data_block_size,
                doi.doi_bonus_type,
                null_mut(),
            )
        };
        match made {
            Some(zb) => break zb,
            None => return Err(Errno::ENOENT),
        }
    };
    Ok(node_ops(zb, zfsvfs))
}

/// The node of a znode, of the kind its mode says.
fn node_ops(zb: *mut ZBox, zfsvfs: *mut Zfsvfs) -> NodeOps {
    let node = ZNode { zb, zfsvfs };
    // SAFETY: a live box.
    let mode = unsafe { (*zb).zn.z_mode };
    match mode & S_IFMT {
        S_IFDIR => NodeOps::Directory(Box::new(node)),
        S_IFREG => NodeOps::Regular(Box::new(node)),
        S_IFLNK => NodeOps::Symlink(Box::new(node)),
        S_IFCHR => NodeOps::Other(Kind::CharDevice, Box::new(node)),
        S_IFBLK => NodeOps::Other(Kind::BlockDevice, Box::new(node)),
        S_IFIFO => NodeOps::Other(Kind::Fifo, Box::new(node)),
        S_IFSOCK => NodeOps::Other(Kind::Socket, Box::new(node)),
        _ => NodeOps::Other(Kind::Regular, Box::new(node)),
    }
}

/// `zfs_znode_alloc` of a znode `zfs_mknode` made, with the handle it wrote the attributes
/// through.
///
/// # Safety
/// As `alloc`, with `hdl` the object's handle, from `db`.
pub(crate) unsafe fn alloc_new(
    zfsvfs: *mut Zfsvfs,
    db: *mut DmuBuf,
    hdl: *mut SaHandle,
    bonus: c_int,
) -> Option<*mut ZBox> {
    // SAFETY: the caller's contract.
    unsafe { alloc(zfsvfs, db, 0, bonus, hdl) }
}

/// A znode never given a vnode freed (`zfs_znode_free` after `zfs_znode_delete`), its
/// handle already destroyed.
///
/// # Safety
/// `zb` is live, has no handle, and nothing else reaches it.
pub(crate) unsafe fn forget_new(zb: *mut ZBox) {
    // SAFETY: the caller's contract.
    unsafe {
        let zp = &raw mut (*zb).zn;
        let z = (*zp).z_zfsvfs;
        (*zp).z_vnode = null_mut();
        mutex_enter(&raw mut (*z).z_znodes_lock);
        list_remove(&raw mut (*z).z_all_znodes, zp.cast());
        (*zp).z_zfsvfs = null_mut();
        mutex_exit(&raw mut (*z).z_znodes_lock);
        free_box(zb);
    }
}

/// The mount of an entered file system.
///
/// # Safety
/// `zfsvfs` is entered.
unsafe fn mount_of(zfsvfs: *mut Zfsvfs) -> Result<Arc<vfs::Mount>, Errno> {
    // SAFETY: the caller's contract.
    let flags = unsafe { super::zfsvfs::flags_of(zfsvfs.cast()) }.ok_or(Errno::EIO)?;
    flags
        .mount
        .get()
        .and_then(alloc::sync::Weak::upgrade)
        .ok_or(Errno::EIO)
}

/// A new znode given its vnode, after its transaction is committed (`insmntque` at the end of
/// `zfs_mknode`): marked as made under its object's hold, then loaded, by this thread or one
/// that looked its object up first, and held as `zfs_zget` holds it. The znode returned is the
/// one the vnode has, found through the object's handle: once marked, the made one may have been
/// taken by another thread's load, and even reclaimed and freed, so it is not touched again
/// unless its handle shows it is still this thread's (a znode's handle is destroyed under its
/// object's hold before it is freed).
///
/// # Safety
/// `zp` is a znode `zfs_mknode` made whose transaction is committed, of an entered file
/// system, with no vnode; no object hold is held.
pub(crate) unsafe fn adopt_new(zp: *mut Znode) -> Result<*mut Znode, Errno> {
    use core::sync::atomic::Ordering::{AcqRel, Release};
    let z = rd!(zp, z_zfsvfs);
    let obj = rd!(zp, z_id);
    let zb = zbox(zp);
    // SAFETY: the caller's contract.
    let mount = match unsafe { mount_of(z) } {
        Ok(m) => m,
        Err(e) => {
            // SAFETY: not yet marked, so still this thread's alone.
            unsafe { unmade(zp) };
            return Err(e);
        }
    };
    {
        // SAFETY: entered.
        let _hold = unsafe { ObjHold::enter(z, obj) };
        // SAFETY: the caller's contract.
        unsafe { (*zb).made.store(true, Release) };
    }
    // SAFETY: the callers are vnode operations and replay, which may sleep.
    let s = unsafe { Sleepable::assume() };
    let mut tries = 0;
    loop {
        match mount.vget_entered(&s, obj) {
            // The number's last vnode, reclaimed but not yet out of the table.
            Ok(v) if v.gone() => {
                drop(v);
                sched::let_run(&s, &mut tries);
            }
            Ok(v) => {
                let held = v.into_use();
                // SAFETY: entered.
                let _hold = unsafe { ObjHold::enter(z, obj) };
                // SAFETY: the use keeps the vnode's znode, which the handle names.
                let live = unsafe { handle_znode(z, obj) };
                if live.is_null() {
                    return Err(Errno::EIO);
                }
                // SAFETY: as above.
                unsafe { (*zbox(live)).holds.lock().push(held) };
                return Ok(live);
            }
            Err(e) => {
                // SAFETY: entered.
                let hold = unsafe { ObjHold::enter(z, obj) };
                // SAFETY: under the hold, a handle naming the box shows it is live.
                let mine = unsafe { handle_znode(z, obj) } == zp
                    && unsafe { (*zb).made.swap(false, AcqRel) };
                drop(hold);
                if mine {
                    // Not loaded: the znode is let go, as a reclaim would (its file is made).
                    // SAFETY: unmarked under the hold by this thread: nothing else has it.
                    unsafe { unmade(zp) };
                }
                return Err(e);
            }
        }
    }
}

/// The znode the object's attribute handle names, or null (none, or the object unreadable).
///
/// # Safety
/// `zfsvfs` is entered and the object's hold held.
unsafe fn handle_znode(zfsvfs: *mut Zfsvfs, obj: u64) -> *mut Znode {
    let mut db = null_mut();
    // SAFETY: the caller's contract; the buffer is let go at once.
    unsafe {
        if sa_buf_hold(rd!(zfsvfs, z_os), obj, core::ptr::null(), &raw mut db) != 0 {
            return null_mut();
        }
        let hdl = dmu_buf_get_user(db);
        let zp = if hdl.is_null() {
            null_mut()
        } else {
            sa_get_userdata(hdl.cast()).cast::<Znode>()
        };
        sa_buf_rele(db, core::ptr::null());
        zp
    }
}

/// `zfs_rezget`: a znode's state read again from the dataset's (new) objset, after a
/// suspension: its cached pages dropped, its attribute handle made again and its cached
/// attributes reloaded. `EIO` and no handle if the object is not the file it was (another
/// generation or type), or its attributes cannot be read; a file left with no links keeps no
/// handle either, and is removed with the unlinked set. Run with both teardown locks held for
/// writing.
///
/// # Safety
/// `zp` is a live znode of a suspended file system, its handle destroyed.
pub(crate) unsafe fn rezget(zp: *mut Znode) -> Result<(), Errno> {
    let z = rd!(zp, z_zfsvfs);
    let obj = rd!(zp, z_id);
    let zb = zbox(zp);
    // The cached pages go before the znode is read, so none lingers after a failure. Pages
    // being filled are waited for by the cut: a fill takes the teardown lock only before it
    // busies its pages.
    let object = slot(zb).lock().as_ref().map(|(o, _)| Arc::clone(o));
    if let Some(o) = &object {
        // SAFETY: the caller's contract: the stamp is moved before the pages go.
        unsafe { (*zb).stamp.fetch_add(1, Ordering::AcqRel) };
        // SAFETY: the file system's operations are blocked out and its users may sleep.
        let s = unsafe { Sleepable::assume() };
        o.deallocate(&s, 0, u64::MAX);
    }
    // SAFETY: the caller's contract: entered as the suspension.
    let _hold = unsafe { ObjHold::enter(z, obj) };
    // SAFETY: the lists are the znode's; no operation is under way.
    unsafe {
        super::acl::forget(zp);
        let c = (*zp).z_xattr_cached;
        if !c.is_null() {
            (*zp).z_xattr_cached = null_mut();
            nvlist_free(c);
        }
    }
    let mut db = null_mut();
    // SAFETY: the objset is the new one, owned.
    let error = unsafe { sa_buf_hold(rd!(z, z_os), obj, core::ptr::null(), &raw mut db) };
    if error != 0 {
        return Err(errno(error));
    }
    // SAFETY: zeroed is a valid `dmu_object_info_t` to fill; held above.
    let mut doi: ObjectInfo = unsafe { core::mem::zeroed() };
    // SAFETY: as above.
    unsafe { dmu_object_info_from_db(db, &raw mut doi) };
    if doi.doi_bonus_type != DMU_OT_SA
        && (doi.doi_bonus_type != DMU_OT_ZNODE || doi.doi_bonus_size < ZNODE_PHYS_SIZE)
    {
        // SAFETY: held above.
        unsafe { sa_buf_rele(db, core::ptr::null()) };
        return Err(Errno::EINVAL);
    }
    // SAFETY: `zfs_znode_sa_init`: the handle made, which takes the buffer's hold over.
    let error = unsafe {
        sa_handle_get_from_db(
            rd!(z, z_os),
            db,
            zp.cast(),
            SA_HDL_SHARED,
            &raw mut (*zp).z_sa_hdl,
        )
    };
    if error != 0 {
        // SAFETY: held above.
        unsafe { sa_buf_rele(db, core::ptr::null()) };
        return Err(errno(error));
    }
    // SAFETY: made above.
    unsafe { (*zp).z_is_sa = Bool::from(doi.doi_bonus_type == DMU_OT_SA) };
    let size = rd!(zp, z_size);
    let (mut mode, mut generation) = (0u64, 0u64);
    // SAFETY: the handle is made, and each entry points at a place of its length.
    let read = unsafe {
        let mut bulk = [
            Bulk::of(z, ZPL_GEN, (&raw mut generation).cast(), 8),
            Bulk::of(z, ZPL_SIZE, (&raw mut (*zp).z_size).cast(), 8),
            Bulk::of(z, ZPL_LINKS, (&raw mut (*zp).z_links).cast(), 8),
            Bulk::of(z, ZPL_FLAGS, (&raw mut (*zp).z_pflags).cast(), 8),
            Bulk::of(z, ZPL_ATIME, (&raw mut (*zp).z_atime).cast(), 16),
            Bulk::of(z, ZPL_UID, (&raw mut (*zp).z_uid).cast(), 8),
            Bulk::of(z, ZPL_GID, (&raw mut (*zp).z_gid).cast(), 8),
            Bulk::of(z, ZPL_MODE, (&raw mut mode).cast(), 8),
        ];
        sa_bulk_lookup((*zp).z_sa_hdl, bulk.as_mut_ptr(), 8)
    };
    let fini = |zp: *mut Znode| {
        // SAFETY: under the object's hold, the handle made above.
        unsafe {
            sa_handle_destroy((*zp).z_sa_hdl);
            (*zp).z_sa_hdl = null_mut();
        }
    };
    if read != 0 {
        fini(zp);
        return Err(Errno::EIO);
    }
    let mut projid = DEFAULT_PROJID;
    // SAFETY: as above.
    if unsafe { dmu_objset_projectquota_enabled(rd!(z, z_os)) } != 0 {
        // SAFETY: as above.
        let e = unsafe {
            sa_lookup(
                rd!(zp, z_sa_hdl),
                *rd!(z, z_attr_table).add(ZPL_PROJID),
                (&raw mut projid).cast(),
                8,
            )
        };
        if e != 0 && e != Errno::ENOENT.get() {
            fini(zp);
            return Err(errno(e));
        }
    }
    // SAFETY: the znode's own fields.
    unsafe {
        (*zp).z_projid = projid;
        #[allow(
            clippy::cast_possible_truncation,
            reason = "a mode, as the C's `mode_t`"
        )]
        {
            (*zp).z_mode = mode as u16;
        }
    }
    // Another object of this number (a generation, or a kind of file, the old vnode cannot
    // take on): left as it is, with no handle, and found no more.
    // SAFETY: the znode's box.
    let kind = unsafe { (*zb).vn.v_type };
    if generation != rd!(zp, z_gen) || kind != vtype(rd!(zp, z_mode)) {
        fini(zp);
        return Err(Errno::EIO);
    }
    let unlinked = rd!(zp, z_links) == 0;
    // SAFETY: as above.
    unsafe { (*zp).z_unlinked = u8::from(unlinked).into() };
    if unlinked {
        // No access to stale data, and no removal at the last release: the unlinked set's
        // drain takes it.
        fini(zp);
        return Ok(());
    }
    // SAFETY: as above.
    unsafe { (*zp).z_blksz = doi.doi_data_block_size };
    if rd!(zp, z_size) != size {
        // SAFETY: the callers are control requests, which may sleep.
        unsafe { pager_setsize(zp, rd!(zp, z_size)) };
    }
    Ok(())
}

/// The vnodes of the znodes `zfs_rezget` could not read again, doomed (`vgone`), so the file
/// system's table has none for an object that is no longer that file: FreeBSD finds its
/// vnodes by name and object, never by number. A file open on one answers as a doomed file does,
/// where FreeBSD's answers `EIO`. Run with the locks let go.
///
/// # Safety
/// `zfsvfs` is live, resumed.
pub(crate) unsafe fn doom(zfsvfs: *mut Zfsvfs, objects: &[u64]) {
    if objects.is_empty() {
        return;
    }
    // SAFETY: the caller's contract.
    let Ok(mount) = (unsafe { mount_of(zfsvfs) }) else {
        return;
    };
    // SAFETY: the callers are control requests, which may sleep.
    let s = unsafe { Sleepable::assume() };
    for &obj in objects {
        if let Some(v) = mount.cached(obj) {
            v.reclaim(&s);
        }
    }
}

/// A made znode that got no vnode let go: its handle destroyed under its object's hold, then
/// freed.
///
/// # Safety
/// `zp` is a made znode, unmarked, that nothing else reaches; no object hold is held.
unsafe fn unmade(zp: *mut Znode) {
    let z = rd!(zp, z_zfsvfs);
    // SAFETY: the caller's contract.
    unsafe {
        let hold = ObjHold::enter(z, rd!(zp, z_id));
        sa_handle_destroy((*zp).z_sa_hdl);
        (*zp).z_sa_hdl = null_mut();
        drop(hold);
        forget_new(zbox(zp));
    }
}

/// `zrele`: one of the C's references dropped.
///
/// # Safety
/// As [`vrele`], for the znode.
pub(crate) unsafe fn zrele(zp: *mut Znode) {
    // SAFETY: the caller's contract.
    unsafe { vrele(&raw mut (*zbox(zp)).vn) };
}

/// `zfs_znode_alloc`: a znode for the object of bonus buffer `db`, read from its attributes;
/// `None` (and the buffer let go) if they cannot be read, or say it was never made.
///
/// # Safety
/// `zfsvfs` is live, `db` held, and the object's hold entered.
unsafe fn alloc(
    zfsvfs: *mut Zfsvfs,
    db: *mut DmuBuf,
    blksz: u32,
    bonus: c_int,
    hdl: *mut SaHandle,
) -> Option<*mut ZBox> {
    let z = zfsvfs;
    let zb = new_box();
    // SAFETY: made above, and the C's.
    let zp = unsafe { &mut (*zb).zn };
    // SAFETY: `db_object` is a `dmu_buf_t`'s first member (asserted in os_layer.c).
    zp.z_id = unsafe { *db.cast::<u64>() };
    zp.z_blksz = blksz;
    zp.z_seq = 0x7A_4653;
    // `zfs_znode_sa_init`: the handle made, or the one given pointed at the znode.
    let error = if hdl.is_null() {
        // SAFETY: the bonus buffer is held; the handle takes the hold over.
        unsafe {
            sa_handle_get_from_db(
                rd!(z, z_os),
                db,
                (&raw mut *zp).cast(),
                SA_HDL_SHARED,
                &raw mut zp.z_sa_hdl,
            )
        }
    } else {
        zp.z_sa_hdl = hdl;
        // SAFETY: the caller's contract: the object's handle.
        unsafe { sa_set_userp(hdl, (&raw mut *zp).cast()) };
        0
    };
    if error != 0 {
        // SAFETY: as above.
        unsafe {
            sa_buf_rele(db, core::ptr::null());
            free_box(zb);
        }
        return None;
    }
    zp.z_is_sa = Bool::from(bonus == DMU_OT_SA);
    let (mut mode, mut parent) = (0u64, 0u64);
    let mut bulk = [
        Bulk::of(z, ZPL_MODE, (&raw mut mode).cast(), 8),
        Bulk::of(z, ZPL_GEN, (&raw mut zp.z_gen).cast(), 8),
        Bulk::of(z, ZPL_SIZE, (&raw mut zp.z_size).cast(), 8),
        Bulk::of(z, ZPL_LINKS, (&raw mut zp.z_links).cast(), 8),
        Bulk::of(z, ZPL_FLAGS, (&raw mut zp.z_pflags).cast(), 8),
        Bulk::of(z, ZPL_PARENT, (&raw mut parent).cast(), 8),
        Bulk::of(z, ZPL_ATIME, (&raw mut zp.z_atime).cast(), 16),
        Bulk::of(z, ZPL_UID, (&raw mut zp.z_uid).cast(), 8),
        Bulk::of(z, ZPL_GID, (&raw mut zp.z_gid).cast(), 8),
    ];
    let mut projid = DEFAULT_PROJID;
    // SAFETY: the handle is made, and each entry points at a place of its length.
    let failed = unsafe {
        sa_bulk_lookup(zp.z_sa_hdl, bulk.as_mut_ptr(), 9) != 0
            || zp.z_gen == 0
            || (dmu_objset_projectquota_enabled(rd!(z, z_os)) != 0
                && zp.z_pflags & PFLAG_PROJID != 0
                && sa_lookup(
                    zp.z_sa_hdl,
                    *rd!(z, z_attr_table).add(ZPL_PROJID),
                    (&raw mut projid).cast(),
                    8,
                ) != 0)
    };
    if failed {
        // SAFETY: made above; the handle's destroy lets the buffer go.
        unsafe {
            sa_handle_destroy(zp.z_sa_hdl);
            zp.z_sa_hdl = null_mut();
            free_box(zb);
        }
        return None;
    }
    zp.z_projid = projid;
    #[allow(
        clippy::cast_possible_truncation,
        reason = "a mode, as the C's `mode_t`"
    )]
    {
        zp.z_mode = mode as u16;
    }
    if zp.z_pflags & PFLAG_XATTR != 0 {
        zp.z_xattr_parent = parent;
    }
    // SAFETY: made above.
    unsafe { (*zb).vn.v_type = vtype(zp.z_mode) };
    if zp.z_mode & S_IFMT == S_IFDIR {
        zp.z_zn_prefetch = 1;
    }
    // SAFETY: the list's lock, as the C's.
    unsafe {
        let z = zfsvfs;
        mutex_enter(&raw mut (*z).z_znodes_lock);
        list_insert_tail(&raw mut (*z).z_all_znodes, (&raw mut *zp).cast());
        zp.z_zfsvfs = z;
        mutex_exit(&raw mut (*z).z_znodes_lock);
    }
    Some(zb)
}

/// A file's node: its znode, which it owns until its reclaim.
pub(crate) struct ZNode {
    zb: *mut ZBox,
    zfsvfs: *mut Zfsvfs,
}

// SAFETY: the znode is the C's, made for concurrent use under its own locks; the vnode's lock
// orders this node's own calls.
unsafe impl Send for ZNode {}
// SAFETY: as `Send`.
unsafe impl Sync for ZNode {}

/// `ZFS_TIME_DECODE`.
fn time(stamp: [u64; 2]) -> Timespec {
    #[allow(
        clippy::cast_possible_wrap,
        reason = "the on-disk stamp's words, as the C's"
    )]
    Timespec {
        tv_sec: stamp[0] as i64,
        tv_nsec: stamp[1] as i64,
    }
}

/// `zfs_cmpldev` under its C name, for replay's creates (`zfs_init_vattr`).
#[unsafe(no_mangle)]
pub(crate) extern "C" fn zfs_cmpldev(dev: u64) -> u64 {
    cmpldev(dev)
}

/// `zfs_cmpldev`: the 64-bit on-disk device number as FreeBSD's `dev_t` (`makedev`).
fn cmpldev(dev: u64) -> u64 {
    let (x, y) = (dev >> 32, dev & 0xffff_ffff);
    ((x & 0xffff_ff00) << 32) | ((x & 0xff) << 8) | ((y & 0xff00) << 24) | (y & 0xffff_00ff)
}

/// The `chflags` flags of the znode's (`zfs_freebsd_getattr`).
fn chflags(pflags: u64) -> u32 {
    use abi::stat::{
        SF_APPEND, SF_IMMUTABLE, SF_NOUNLINK, UF_ARCHIVE, UF_HIDDEN, UF_NODUMP, UF_OFFLINE,
        UF_READONLY, UF_REPARSE, UF_SPARSE, UF_SYSTEM,
    };
    const MAP: [(u64, u32); 11] = [
        (0x10_0000_0000, SF_IMMUTABLE),
        (0x40_0000_0000, SF_APPEND),
        (0x20_0000_0000, SF_NOUNLINK),
        (0x08_0000_0000, UF_ARCHIVE),
        (0x80_0000_0000, UF_NODUMP),
        (0x01_0000_0000, UF_READONLY),
        (0x04_0000_0000, UF_SYSTEM),
        (0x02_0000_0000, UF_HIDDEN),
        (0x0800_0000_0000, UF_REPARSE),
        (0x1000_0000_0000, UF_OFFLINE),
        (0x2000_0000_0000, UF_SPARSE),
    ];
    MAP.iter()
        .filter(|(z, _)| pflags & z != 0)
        .fold(0, |f, (_, ours)| f | ours)
}

/// `zfs_show_ctldir`: the root of a file system whose `.zfs` is made and visible. It is made
/// with snapshots' mounts, in stage Z3 (docs/storage/zfs.md §15 b); until then `z_ctldir` is null.
fn show_ctldir(z: *mut Zfsvfs, zp: *mut Znode) -> bool {
    rd!(zp, z_id) == rd!(z, z_root)
        && !rd!(z, z_ctldir).is_null()
        && rd!(z, z_show_ctldir) == SNAPDIR_VISIBLE
}

/// A directory entry's `DT_*` type as a kind; one of none (`DT_UNKNOWN`, which entries of old
/// file systems may have) as a regular file, as a type the VFS checks again at the load.
fn kind(dt: u8) -> Kind {
    match dt {
        1 => Kind::Fifo,
        2 => Kind::CharDevice,
        4 => Kind::Directory,
        6 => Kind::BlockDevice,
        10 => Kind::Symlink,
        12 => Kind::Socket,
        _ => Kind::Regular,
    }
}

/// What `readdir` hands `zfs_abyss_readdir`'s entries to.
struct Walk<'a, 'b> {
    f: &'a mut dyn FnMut(DirEntry<'_>) -> bool,
    _b: core::marker::PhantomData<&'b ()>,
}

unsafe extern "C" fn emit(
    arg: *mut c_void,
    name: *const core::ffi::c_char,
    len: usize,
    ino: u64,
    dt: u8,
    next: u64,
) -> c_int {
    // SAFETY: `readdir` passes its `Walk`, alive for the call, and the C a name of `len`
    // bytes alive for this callback.
    let (w, name) = unsafe {
        (
            &mut *arg.cast::<Walk<'_, '_>>(),
            core::slice::from_raw_parts(name.cast::<u8>(), len),
        )
    };
    c_int::from((w.f)(DirEntry {
        name,
        ino,
        kind: Some(kind(dt)),
        next,
    }))
}

/// `name` with its terminating NUL, for the C.
pub(crate) fn c_name(name: &[u8]) -> Result<Vec<u8>, Errno> {
    if name.contains(&0) {
        return Err(Errno::EINVAL);
    }
    let mut c = Vec::with_capacity(name.len() + 1);
    c.extend_from_slice(name);
    c.push(0);
    Ok(c)
}

/// `zfs_fuid_map_id`: an ID with no domain is itself; any other is nobody.
fn fuid(id: u64) -> u32 {
    if id >> 32 == 0 {
        #[allow(clippy::cast_possible_truncation, reason = "checked above")]
        return id as u32;
    }
    65_534
}

impl ZNode {
    /// Another node's znode, if it is of this file system (`EXDEV` otherwise).
    fn same_fs(&self, other: &mut dyn Any) -> Result<*mut Znode, Errno> {
        match other.downcast_mut::<ZNode>() {
            Some(n) if n.zfsvfs == self.zfsvfs => Ok(n.zp()),
            _ => Err(Errno::EXDEV),
        }
    }

    /// The znode, owned until the reclaim, its members read with `rd!`.
    pub(crate) fn zp(&self) -> *mut Znode {
        // SAFETY: the box is live until the reclaim; no reference is made.
        unsafe { &raw mut (*self.zb).zn }
    }

    /// The file system, which outlives the znode, its members read with `rd!`.
    fn zfsvfs(&self) -> *mut Zfsvfs {
        self.zfsvfs
    }

    /// `zfs_getattr`, with `zfs_freebsd_getattr`'s flags.
    fn getattr(&self) -> Result<Attr, Errno> {
        let _in = super::fs::Entered::new(self.zfsvfs)?;
        let (z, zp) = (self.zfsvfs(), self.zp());
        // `ZFS_VERIFY_ZP`: a file a resumption could not read again has no handle.
        if rd!(zp, z_sa_hdl).is_null() {
            return Err(Errno::EIO);
        }
        let (mut mtime, mut ctime, mut crtime, mut rdev) = ([0u64; 2], [0u64; 2], [0u64; 2], 0u64);
        let device = matches!(rd!(zp, z_mode) & S_IFMT, S_IFBLK | S_IFCHR);
        let mut bulk = [
            Bulk::of(z, ZPL_MTIME, (&raw mut mtime).cast(), 16),
            Bulk::of(z, ZPL_CTIME, (&raw mut ctime).cast(), 16),
            Bulk::of(z, ZPL_CRTIME, (&raw mut crtime).cast(), 16),
            Bulk::of(z, ZPL_RDEV, (&raw mut rdev).cast(), 8),
        ];
        let count = if device { 4 } else { 3 };
        // SAFETY: the handle is the znode's, and each entry points at a place of its length.
        let error = unsafe { sa_bulk_lookup(rd!(zp, z_sa_hdl), bulk.as_mut_ptr(), count) };
        if error != 0 {
            return Err(errno(error));
        }
        // A non-trivial access list is checked for the right to read attributes with
        // `zfs_zaccess`, which comes with the access checks (docs/storage/zfs.md §8.6).
        let (mut blksize, mut nblocks) = (0u32, 0u64);
        // SAFETY: as above.
        unsafe { sa_object_size(rd!(zp, z_sa_hdl), &raw mut blksize, &raw mut nblocks) };
        let mut nlink = rd!(zp, z_links);
        // The root counts `.zfs` among its links when that is shown.
        if show_ctldir(z, zp) && nlink < u64::from(u32::MAX) {
            nlink += 1;
        }
        Ok(Attr {
            mode: rd!(zp, z_mode) & !S_IFMT,
            uid: fuid(rd!(zp, z_uid)),
            gid: fuid(rd!(zp, z_gid)),
            nlink,
            size: rd!(zp, z_size),
            bytes: nblocks << 9,
            atime: time(rd!(zp, z_atime)),
            mtime: time(mtime),
            ctime: time(ctime),
            birthtime: time(crtime),
            flags: if rd!(z, z_use_fuids) != 0 {
                chflags(rd!(zp, z_pflags))
            } else {
                0
            },
            generation: rd!(zp, z_gen),
            rdev: if device { cmpldev(rdev) } else { u64::MAX },
            blksize: if rd!(zp, z_blksz) == 0 {
                u32::try_from(rd!(z, z_max_blksz)).unwrap_or(u32::MAX)
            } else {
                blksize
            },
            ..Attr::default()
        })
    }
}

impl Node for ZNode {
    /// As `attr(..).nlink == 0` says it, without the attributes' lookups: a file system torn
    /// down, or a file with no handle, has none and is reclaimed too.
    fn unlinked(&self, _s: &Sleepable) -> bool {
        let Ok(_in) = super::fs::Entered::new(self.zfsvfs) else {
            return true;
        };
        let zp = self.zp();
        rd!(zp, z_sa_hdl).is_null() || rd!(zp, z_links) == 0
    }

    /// What an access check reads, from the znode's own fields: no system-attribute lookups
    /// (FreeBSD's `zfs_freebsd_access` reads `z_mode`, `z_uid`, `z_gid` and `z_pflags`). The
    /// same values `getattr` gives for these fields; a torn-down file system has none.
    fn perm(&self, _s: &Sleepable) -> Perm {
        let Ok(_in) = super::fs::Entered::new(self.zfsvfs) else {
            return Perm::from(&Attr::default());
        };
        let (z, zp) = (self.zfsvfs(), self.zp());
        Perm {
            mode: rd!(zp, z_mode) & !S_IFMT,
            uid: fuid(rd!(zp, z_uid)),
            gid: fuid(rd!(zp, z_gid)),
            flags: if rd!(z, z_use_fuids) != 0 {
                chflags(rd!(zp, z_pflags))
            } else {
                0
            },
        }
    }

    fn attr(&self, _s: &Sleepable) -> Attr {
        // A file system torn down under a forced unmount has no attributes to give: its vnodes
        // are reclaimed before anything asks again.
        self.getattr().unwrap_or_default()
    }

    /// `zfs_freebsd_fsync`: the intent log committed for the file (`zfs_fsync`); the VFS
    /// pushed its pages first.
    fn fsync(&mut self, _s: &Sleepable) -> Result<(), Errno> {
        let cr = crate::os::cred::kcred();
        // SAFETY: the vnode holds the znode; `zfs_fsync` enters the file system itself.
        let error = measure(Path::Fsync, || unsafe {
            zfs_fsync(self.zp(), 0, cr.cast_mut().cast())
        });
        if error == 0 {
            Ok(())
        } else {
            Err(errno(error))
        }
    }

    /// `zfs_freebsd_setattr` ([`super::setattr::vop`]).
    fn setattr(&mut self, _s: &Sleepable, cred: &Cred, a: &SetAttr) -> Result<(), Errno> {
        let zp = self.zp();
        // SAFETY: the vnode is locked for writing by the caller and holds the znode.
        measure(Path::Setattr, || unsafe {
            super::setattr::vop(zp, a, cred)
        })
    }

    /// `VOP_ACCESSX`: the file system decides ([`super::acl::access`]).
    fn access(&self, _s: &Sleepable, cred: &Cred, want: u32) -> Option<Result<(), Errno>> {
        // SAFETY: the vnode holds the znode.
        Some(unsafe { super::acl::access(self.zp(), cred, want) })
    }

    /// `zfs_getextattr` ([`super::xattr::get`]).
    fn get_extattr(
        &self,
        _s: &Sleepable,
        cred: &Cred,
        ns: u8,
        name: &[u8],
    ) -> Result<Vec<u8>, Errno> {
        // SAFETY: the vnode holds the znode.
        unsafe { super::xattr::get(self.zp(), cred, ns, name) }
    }

    /// `zfs_setextattr` ([`super::xattr::set`]).
    fn set_extattr(
        &mut self,
        _s: &Sleepable,
        cred: &Cred,
        ns: u8,
        name: &[u8],
        value: &[u8],
    ) -> Result<(), Errno> {
        // SAFETY: the vnode is locked for writing by the caller and holds the znode.
        unsafe { super::xattr::set(self.zp(), cred, ns, name, value) }
    }

    /// `zfs_deleteextattr` ([`super::xattr::delete`]).
    fn delete_extattr(
        &mut self,
        _s: &Sleepable,
        cred: &Cred,
        ns: u8,
        name: &[u8],
    ) -> Result<(), Errno> {
        // SAFETY: as above.
        unsafe { super::xattr::delete(self.zp(), cred, ns, name) }
    }

    /// `zfs_listextattr` ([`super::xattr::list`]).
    fn list_extattr(&self, _s: &Sleepable, cred: &Cred, ns: u8) -> Result<Vec<Vec<u8>>, Errno> {
        // SAFETY: the vnode holds the znode.
        unsafe { super::xattr::list(self.zp(), cred, ns) }
    }

    /// `zfs_freebsd_getacl` ([`super::aclvop::get`]).
    fn get_acl(
        &self,
        _s: &Sleepable,
        cred: &Cred,
        ty: vfs::acl::Type,
    ) -> Option<Result<vfs::acl::Acl, Errno>> {
        // SAFETY: the vnode holds the znode.
        Some(unsafe { super::aclvop::get(self.zp(), cred, ty) })
    }

    /// `zfs_freebsd_setacl` ([`super::aclvop::set`]).
    fn set_acl(
        &mut self,
        _s: &Sleepable,
        cred: &Cred,
        ty: vfs::acl::Type,
        acl: Option<&vfs::acl::Acl>,
    ) -> Option<Result<(), Errno>> {
        // SAFETY: the vnode is locked for writing by the caller and holds the znode.
        Some(unsafe { super::aclvop::set(self.zp(), cred, ty, acl) })
    }

    /// `zfs_freebsd_aclcheck`.
    fn check_acl(&self, _ty: vfs::acl::Type, _acl: &vfs::acl::Acl) -> Option<Result<(), Errno>> {
        Some(super::aclvop::check())
    }

    /// `zfs_freebsd_ioctl`'s `FIOSEEKDATA` and `FIOSEEKHOLE` (`zfs_holey`): the next data
    /// from `offset` (`ENXIO` if none), or the next hole, the file's end if none before it.
    fn seek_extent(&self, _s: &Sleepable, offset: u64, data: bool) -> Result<Option<u64>, Errno> {
        let mut off = i64::try_from(offset).map_err(|_| Errno::ENXIO)?;
        let cmd = if data { F_SEEK_DATA } else { F_SEEK_HOLE };
        // SAFETY: the vnode holds the znode; `zfs_holey` enters the file system itself.
        let error = unsafe { zfs_holey(self.zp(), cmd, &raw mut off) };
        if error != 0 {
            return Err(errno(error));
        }
        Ok(Some(off.cast_unsigned()))
    }

    /// `zfs_pathconf`'s `_PC_MIN_HOLE_SIZE`: a file's block size, or the record size for a
    /// file of one block (which may grow) and a directory.
    fn pathconf(&self, _s: &Sleepable, name: u32) -> Option<Result<i64, Errno>> {
        if name != abi::fcntl::_PC_MIN_HOLE_SIZE {
            return None;
        }
        let (z, zp) = (self.zfsvfs(), self.zp());
        let iosize = i64::try_from(rd!(z, z_max_blksz)).unwrap_or(i64::MAX);
        Some(match rd!(zp, z_mode) & S_IFMT {
            S_IFREG => {
                let blksz = i64::from(rd!(zp, z_blksz));
                Ok(if rd!(zp, z_size) <= u64::from(rd!(zp, z_blksz)) {
                    blksz.max(iosize)
                } else {
                    blksz
                })
            }
            S_IFDIR => Ok(iosize),
            _ => Err(Errno::EINVAL),
        })
    }

    /// `zfs_freebsd_reclaim`, after `vgone`'s `vinvalbuf(V_SAVE)`: the object's pages
    /// written back, its pager taken back once no call is inside it and dropped here, in the
    /// module, the clean pages given up, so a mapping that stays finds plain memory, as
    /// FreeBSD's does; then the znode goes.
    fn reclaim(self: Box<Self>, s: &Sleepable) {
        // The object stays in its slot until the pager is detached, which waits out every
        // write-back under way, this one's and another thread's (an `msync` that took the
        // pages first): each finds its pages through the slot ([`put_copy`]), and an empty
        // one would pass for pages cut. The detach sleeps, which the slot's lock may not.
        let held = slot(self.zb)
            .lock()
            .as_ref()
            .map(|(o, pager)| (Arc::clone(o), Arc::clone(pager)));
        if let Some((o, pager)) = held {
            let pages = pager.size();
            o.remove_write(s);
            // An unlinked file's pages are not written back: its objects are freed next
            // (FreeBSD's `zfs_remove_` sets `VV_NOSYNC`, which `vinactivef` honours).
            // SAFETY: the vnode's last moment: nothing else changes the znode.
            if unsafe { (*self.zp()).z_unlinked } == 0 {
                // Waiting for a walk another thread has under way, which may have been left
                // some: the detach would end it before it wrote them.
                let _ = o.sync_waiting(s, 0, pages);
            }
            drop(pager.detach(s));
            // In its own statement, so the object's drop runs with the lock given up.
            let emptied = slot(self.zb).lock().take();
            drop(emptied);
            o.remove_clean(s, 0, pages);
        }
        // `zfs_zinactive`, under the teardown's inactive lock as FreeBSD's reclaim takes it.
        // Freeing an extended attribute directory takes it again, nested, for its files'
        // reclaims, as FreeBSD's does: no writer waits meanwhile, since the teardown takes it
        // only once every vnode of the mount is reclaimed.
        // SAFETY: the vnode's last moment: nothing else reaches the znode, and its file system
        // outlives it.
        unsafe {
            let z = self.zfsvfs;
            rms_rlock(&raw mut (*z).z_teardown_inactive_lock);
            super::unlink::zinactive(self.zp());
            rms_runlock(&raw mut (*z).z_teardown_inactive_lock);
        }
        drop(self);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

impl Drop for ZNode {
    /// The attribute handle let go under the object's hold, then the znode freed
    /// (`zfs_znode_dmu_fini`, `zfs_znode_free`). The VFS drops a node only by reclaiming it,
    /// and every vnode of a mount is reclaimed before its file system is torn down, which
    /// waits for its znodes to go.
    fn drop(&mut self) {
        let (zfsvfs, zb) = (self.zfsvfs, self.zb);
        // Reclaim took the object's pager back, which points at the box.
        debug_assert!(slot(zb).lock().is_none());
        // SAFETY: the vnode's last moment: nothing else reaches the znode, and its file system
        // outlives it.
        unsafe {
            rms_rlock(&raw mut (*zfsvfs).z_teardown_inactive_lock);
            let zp = &raw mut (*zb).zn;
            {
                let _hold = ObjHold::enter(zfsvfs, (*zp).z_id);
                if !(*zp).z_sa_hdl.is_null() {
                    sa_handle_destroy((*zp).z_sa_hdl);
                    (*zp).z_sa_hdl = null_mut();
                }
            }
            rms_runlock(&raw mut (*zfsvfs).z_teardown_inactive_lock);
            (*zp).z_vnode = null_mut();
            mutex_enter(&raw mut (*zfsvfs).z_znodes_lock);
            list_remove(&raw mut (*zfsvfs).z_all_znodes, zp.cast());
            (*zp).z_zfsvfs = null_mut();
            mutex_exit(&raw mut (*zfsvfs).z_znodes_lock);
            free_box(zb);
        }
    }
}

impl DirectoryNode for ZNode {
    /// `zfs_lookup` of a name (the VFS has `.` and `..`, and checks the right to search):
    /// `zfs_dirent_lookup`'s match, the object number of the entry. `.zfs` is found from
    /// stage Z3 (docs/storage/zfs.md §15 b), when it is made.
    fn lookup(&self, _s: &Sleepable, name: &[u8]) -> Result<u64, Errno> {
        // SAFETY: the znode is live; one whose attributes could not be read again is refused.
        let _in = unsafe { super::dir::enter_verify(self.zp()) }?;
        // `.zfs` is found in the root of a file system that has one, shown or not.
        if name == b".zfs"
            && rd!(self.zp(), z_id) == rd!(self.zfsvfs(), z_root)
            && !rd!(self.zfsvfs(), z_ctldir).is_null()
        {
            return Ok(super::ctldir::ROOT);
        }
        let cname = c_name(name)?;
        let mut zoid = 0u64;
        // SAFETY: the znode is live and entered; a C string and a place for the result.
        let error = measure(Path::Lookup, || unsafe {
            zfs_abyss_dirlook(&raw mut (*self.zb).zn, cname.as_ptr().cast(), &raw mut zoid)
        });
        if error != 0 {
            return Err(errno(error));
        }
        // Lookups turn directory prefetching on again (`zfs_dirlook`'s caller,
        // `zfs_lookup`, through `zfs_dirent_lookup`).
        // SAFETY: a plain store to the znode's flag, as the C's.
        unsafe { (*self.zb).zn.z_zn_prefetch = 1 };
        Ok(zoid)
    }

    /// The parent, from the znode's attributes; the root is its own.
    fn parent(&self, _s: &Sleepable) -> u64 {
        let (z, zp) = (self.zfsvfs(), self.zp());
        // SAFETY: the znode is live; one whose attributes could not be read again is refused.
        let Ok(_in) = (unsafe { super::dir::enter_verify(zp) }) else {
            // A forced unmount, or a znode doomed by a resume: it is being reclaimed.
            return rd!(zp, z_id);
        };
        if rd!(zp, z_id) == rd!(z, z_root) {
            return rd!(zp, z_id);
        }
        let mut parent = rd!(zp, z_id);
        // SAFETY: the handle is the znode's; one 8-byte attribute into `parent`.
        let _ = unsafe {
            sa_lookup(
                rd!(zp, z_sa_hdl),
                *rd!(z, z_attr_table).add(ZPL_PARENT),
                (&raw mut parent).cast(),
                8,
            )
        };
        parent
    }

    /// `zfs_freebsd_create`, `zfs_freebsd_mknod`, `zfs_freebsd_mkdir`, `zfs_freebsd_symlink`:
    /// the C's `vattr` of the type and mode (`vattr_init_mask`'s `AT_TYPE | AT_MODE`; a
    /// device's number), the file made, and its vnode loaded (`Made` without a node).
    fn create(
        &mut self,
        _s: &Sleepable,
        cred: &Cred,
        name: &[u8],
        node: &NewNode,
        c: &Create,
    ) -> Result<Made, Errno> {
        use super::dir::{self, Vattr};
        let cname = c_name(name)?;
        let cname = core::ffi::CStr::from_bytes_with_nul(&cname).map_err(|_| Errno::EINVAL)?;
        let (va_type, rdev) = match node {
            NewNode::Regular => (dir::VREG, 0),
            NewNode::Directory => (dir::VDIR, 0),
            NewNode::Symlink(_) => (dir::VLNK, 0),
            NewNode::CharDevice(d) => (dir::VCHR, *d),
            NewNode::BlockDevice(d) => (dir::VBLK, *d),
            NewNode::Fifo => (dir::VFIFO, 0),
            NewNode::Socket => (dir::VSOCK, 0),
        };
        let mut va = Vattr {
            va_mask: dir::AT_TYPE | dir::AT_MODE,
            va_type,
            va_mode: c.mode & 0o7777,
            va_rdev: rdev,
            ..Vattr::default()
        };
        let cr: *const Cred = cred;
        let dzp = self.zp();
        let target = match node {
            NewNode::Symlink(target) => c_name(target)?,
            _ => Vec::new(),
        };
        // SAFETY: the directory's vnode is locked by the caller; the name, the attributes and
        // the credential live across the call.
        let zp = measure(Path::Create, || unsafe {
            match node {
                NewNode::Directory => dir::mkdir(dzp, cname, &va, None, cr, null_mut()),
                NewNode::Symlink(_) => {
                    let target =
                        core::ffi::CStr::from_bytes_with_nul(&target).map_err(|_| Errno::EINVAL)?;
                    dir::symlink(dzp, cname, &va, target, cr)
                }
                _ => dir::create(dzp, cname, &mut va, None, cr, null_mut(), null_mut()),
            }
        })?;
        let ino = rd!(zp, z_id);
        // SAFETY: the reference the create gave; the vnode stays in the table.
        unsafe { zrele(zp) };
        Ok(Made { ino, ops: None })
    }

    /// `zfs_freebsd_link`: `zfs_link` of the target's znode.
    fn link(
        &mut self,
        _s: &Sleepable,
        cred: &Cred,
        name: &[u8],
        _ino: u64,
        target: &mut dyn Node,
    ) -> Result<(), Errno> {
        let szp = self.same_fs(target.as_any_mut())?;
        let cname = c_name(name)?;
        let cname = core::ffi::CStr::from_bytes_with_nul(&cname).map_err(|_| Errno::EINVAL)?;
        let dzp = self.zp();
        // SAFETY: both vnodes are locked by the caller; the name and credential live across
        // the call.
        measure(Path::Link, || unsafe {
            super::dir::link(dzp, szp, cname, cred)
        })
    }

    /// `zfs_freebsd_remove`: `zfs_remove_` of the child's znode.
    fn remove(
        &mut self,
        _s: &Sleepable,
        cred: &Cred,
        name: &[u8],
        child: &mut dyn Node,
    ) -> Result<(), Errno> {
        let zp = self.same_fs(child.as_any_mut())?;
        let cname = c_name(name)?;
        let cname = core::ffi::CStr::from_bytes_with_nul(&cname).map_err(|_| Errno::EINVAL)?;
        let dzp = self.zp();
        // SAFETY: both vnodes are locked by the caller; the name and credential live across
        // the call.
        measure(Path::Remove, || unsafe {
            super::unlink::remove(dzp, zp, cname, cred)
        })
    }

    /// `zfs_freebsd_rmdir`: `zfs_rmdir_` of the child's znode.
    fn rmdir(
        &mut self,
        _s: &Sleepable,
        cred: &Cred,
        name: &[u8],
        child: &mut dyn DirectoryNode,
    ) -> Result<(), Errno> {
        let zp = self.same_fs(child.as_any_mut())?;
        let cname = c_name(name)?;
        let cname = core::ffi::CStr::from_bytes_with_nul(&cname).map_err(|_| Errno::EINVAL)?;
        let dzp = self.zp();
        // SAFETY: as in `remove`.
        measure(Path::Remove, || unsafe {
            super::unlink::rmdir(dzp, zp, cname, cred)
        })
    }

    /// `zfs_readdir`: `.`, `..`, then the directory's entries in its ZAP's order, each with
    /// the serialized cursor after it as its offset.
    fn readdir(
        &self,
        _s: &Sleepable,
        from: u64,
        f: &mut dyn FnMut(DirEntry<'_>) -> bool,
    ) -> Result<(), Errno> {
        // SAFETY: the znode is live; one whose attributes could not be read again is refused.
        let _in = unsafe { super::dir::enter_verify(self.zp()) }?;
        let show = c_int::from(show_ctldir(self.zfsvfs(), self.zp()));
        let mut walk = Walk {
            f,
            _b: core::marker::PhantomData,
        };
        // SAFETY: the znode is live and entered; `emit` gets `walk` for this call only.
        let error = measure(Path::Readdir, || unsafe {
            zfs_abyss_readdir(
                &raw mut (*self.zb).zn,
                from,
                show,
                emit,
                (&raw mut walk).cast(),
            )
        });
        if error != 0 {
            return Err(errno(error));
        }
        Ok(())
    }
}

/// `zfs_freebsd_copy_file_range`: `len` bytes of `inv` from `inoff` cloned to `outv` at
/// `outoff`, the bytes cloned; `None` (FreeBSD's `ENOSYS`) where the generic copy is to do it:
/// cloning off or not enabled on the pool, another pool, a range not of whole blocks.
pub(crate) fn clone_range(
    s: &Sleepable,
    inv: &vfs::Vnode,
    inoff: u64,
    outv: &vfs::Vnode,
    outoff: u64,
    len: u64,
    cred: &Cred,
) -> Option<Result<u64, Errno>> {
    // What a mapping stored in the source goes to the pool first, with nothing held
    // (`zfs_clone_range`'s flush: [`vn_flush_cached_data`]). If it cannot, the generic copy
    // reads the pages; FreeBSD's would clone the blocks without it.
    if let Some(o) = inv.object(s) {
        let end = inoff.saturating_add(len).div_ceil(PAGE);
        if o.sync_waiting(s, inoff / PAGE, end).is_err() {
            return None;
        }
    }
    let mut result = None;
    vfs::vnode::locked_pair(s, inv, outv, &mut |ing, outg| {
        let zp_of = |st: &vfs::vnode::State| {
            let n = st.live().ok()?.node().as_any().downcast_ref::<ZNode>()?;
            Some(n.zp())
        };
        let (Some(inzp), Some(outzp)) = (zp_of(ing), zp_of(outg)) else {
            return;
        };
        // SAFETY: both vnodes are live and locked, so their znodes stay for the call.
        result = unsafe { clone_locked(inzp, inoff, outzp, outoff, len, cred) };
        if outv.watched() {
            // A knote's view of the size; FreeBSD's clone tells its knotes nothing.
            outv.size_changed(rd!(outzp, z_size));
        }
    });
    result
}

/// [`clone_range`] with both vnodes locked.
///
/// # Safety
/// Live znodes, the source's vnode locked and the destination's exclusively.
unsafe fn clone_locked(
    inzp: *mut Znode,
    mut inoff: u64,
    outzp: *mut Znode,
    mut outoff: u64,
    len: u64,
    cred: &Cred,
) -> Option<Result<u64, Errno>> {
    // In pieces (of whole blocks, whatever their size): `zfs_clone_range` refreshes the
    // destination's resident pages through `update_pages`, whose length is an `int`, and one
    // of its own chunks of 16 MiB blocks is more than that holds.
    const PIECE: u64 = 1 << 30;
    let mut done = 0;
    let mut result = Ok(());
    while done < len {
        let asked = (len - done).min(PIECE);
        let mut n = asked;
        // SAFETY: the caller's contract; `zfs_clone_range` enters their file systems itself;
        // the offsets, the length and the credential outlive it.
        let error = measure(Path::Clone, || unsafe {
            zfs_clone_range(
                inzp,
                &raw mut inoff,
                outzp,
                &raw mut outoff,
                &raw mut n,
                core::ptr::from_ref(cred).cast_mut().cast(),
            )
        });
        if error != 0 {
            result = Err(errno(error));
            break;
        }
        done += n;
        if n < asked {
            break;
        }
    }
    match result {
        Err(Errno::EXDEV | Errno::EAGAIN | Errno::EINVAL | Errno::EOPNOTSUPP) if done == 0 => None,
        Err(e) if done == 0 => Some(Err(e)),
        // What was cloned before an error is what was copied, as `zfs_clone_range` has it.
        _ => Some(Ok(done)),
    }
}

/// `zfs_freebsd_rename`: the VFS's ends of a rename as znodes (`EXDEV` for another file
/// system's), then `zfs_do_rename_impl`, every vnode locked by the caller.
pub(crate) fn rename(zfsvfs: *mut Zfsvfs, r: vfs::Rename<'_>) -> Result<(), Errno> {
    let zp_of = |n: &mut dyn Any| match n.downcast_mut::<ZNode>() {
        Some(n) if n.zfsvfs == zfsvfs => Ok(n.zp()),
        _ => Err(Errno::EXDEV),
    };
    let sdzp = zp_of(r.from_dir.as_any_mut())?;
    let tdzp = match r.to_dir {
        Some(d) => zp_of(d.as_any_mut())?,
        None => sdzp,
    };
    let szp = zp_of(r.from.node_mut().as_any_mut())?;
    let tzp = match r.to {
        Some((_, ops)) => zp_of(ops.node_mut().as_any_mut())?,
        None => null_mut(),
    };
    let (sname, tname) = (c_name(r.from_name)?, c_name(r.to_name)?);
    let sname = core::ffi::CStr::from_bytes_with_nul(&sname).map_err(|_| Errno::EINVAL)?;
    let tname = core::ffi::CStr::from_bytes_with_nul(&tname).map_err(|_| Errno::EINVAL)?;
    let cred: *const Cred = r.cred;
    // SAFETY: the caller locked every vnode; the names and credential live across the call.
    measure(Path::Rename, || unsafe {
        super::rename::rename(sdzp, szp, sname, tdzp, tzp, tname, cred, false)
    })
}

/// The `ZBox` a znode is the first member of.
pub(crate) fn zbox(zp: *mut Znode) -> *mut ZBox {
    zp.cast()
}

/// The access list slot of a live znode's `ZBox`, borrowed alone.
///
/// # Safety
/// `zp` is a live znode in its `ZBox`, which outlives the borrow.
pub(crate) unsafe fn acl_slot<'a>(
    zp: *mut Znode,
) -> &'a sync::PreemptLock<Option<super::acl::Acl>> {
    // SAFETY: the caller's contract; `new_box` wrote the slot before any use, and only the
    // slot is referenced.
    unsafe { &(*zbox(zp)).acl }
}

/// The object slot of a live `ZBox`, borrowed alone: the C writes the znode beside it.
fn slot<'a>(zb: *mut ZBox) -> &'a sync::PreemptLock<Option<(Arc<Object>, Arc<Detachable>)>> {
    // SAFETY: the callers' `ZBox` is live (a vnode's, until its reclaim), and the slot is
    // written in place by `new_box` before any use; only the slot is referenced.
    unsafe { &(*zb).object }
}

/// `vn_flush_cached_data`: nothing to do. Its callers reached here are `zfs_holey` and
/// `zfs_clone_range`, whose dirty pages [`vfs::Vnode::seek_extent`] and [`clone_range`] wrote
/// back first, with nothing held. FreeBSD's writes them here, inside the caller's entry of the
/// file system; the put enters it again, and this teardown lock, unlike FreeBSD's, does not
/// let a reader in past a waiting writer (a forced unmount), so the nested entry would never
/// return. `zfs_rewrite`, the last caller, must push its pages before it enters when it is
/// brought in.
#[unsafe(no_mangle)]
extern "C" fn vn_flush_cached_data(_vp: *mut CVnode, _sync: Bool) {}

/// `vn_has_cached_data`: whether the file has an object with pages resident, which
/// `zfs_read` must read (`mappedread`) and `zfs_write` refresh (`update_pages`).
///
/// # Safety
/// `vp` is a live znode's vnode.
#[unsafe(no_mangle)]
unsafe extern "C" fn vn_has_cached_data(vp: *mut CVnode) -> c_int {
    // SAFETY: the caller's contract: the vnode is a `ZBox`'s.
    let zb = unsafe { vp.byte_sub(core::mem::offset_of!(ZBox, vn)).cast::<ZBox>() };
    c_int::from(
        slot(zb)
            .lock()
            .as_ref()
            .is_some_and(|(o, _)| o.resident() > 0),
    )
}

/// `mappedread`: `nbytes` of the file into a read's transfer, each page's piece from the page
/// if it is resident, which may hold what a mapping wrote, else from the cache.
///
/// # Safety
/// `zp` is a live znode, under `zfs_read`'s range lock; `uio` is the transfer
/// [`ZNode::read`] made.
#[unsafe(no_mangle)]
unsafe extern "C" fn mappedread(zp: *mut Znode, nbytes: c_int, uio: *mut ZfsUio) -> c_int {
    // Raw pointers only: the C moves the transfer too (`zfs_abyss_read_dbuf`), through these.
    // SAFETY: the caller's contract.
    let cu = unsafe { (*uio).uio };
    if rd!(cu, segflg) != UIO_USERSPACE {
        // Only `ZNode::read` calls `zfs_read`.
        return Errno::EFAULT as c_int;
    }
    let t = rd!(cu, abyss).cast::<Transfer<'_>>();
    let object = slot(zbox(zp)).lock().as_ref().map(|(o, _)| Arc::clone(o));
    let mut len = u64::try_from(nbytes).unwrap_or(0);
    let mut start = rd!(cu, offset).cast_unsigned();
    while len > 0 {
        let off = start % PAGE;
        let bytes = (PAGE - off).min(len);
        let held = object.as_ref().map(|o| (o, o.io()));
        let page = held
            .as_ref()
            .and_then(|(o, _)| o.resident_page(start / PAGE));
        let error = match (held.as_ref(), page) {
            (Some((o, _)), Some(pfn)) => {
                let mut r = Ok(0);
                #[allow(clippy::cast_possible_truncation)] // within a page
                o.access(pfn, &mut |p| {
                    // SAFETY: a user-space transfer's `abyss` is `ZNode::read`'s `Transfer`,
                    // alive for the call; this is its only reference while it lives.
                    let t = unsafe { &mut *t };
                    r = t.uio.copy_out_page(p.sub(off as usize, bytes as usize));
                });
                let (moved, error) = match r {
                    Ok(m) if (m as u64) < bytes => (m, Errno::EFAULT as c_int),
                    Ok(m) => (m, 0),
                    Err(e) => (0, e as c_int),
                };
                // SAFETY: the transfer's `struct uio`, which nothing else touches meanwhile.
                unsafe {
                    (*cu).resid -= moved.cast_signed();
                    (*cu).offset += i64::try_from(moved).unwrap_or(i64::MAX);
                }
                error
            }
            // SAFETY: the caller's contract; the piece is within the transfer.
            _ => unsafe { zfs_abyss_read_dbuf(zp, uio, bytes) },
        };
        if error != 0 {
            return error;
        }
        len -= bytes;
        start += bytes;
    }
    0
}

/// A read's or write's transfer, as a user-space `struct uio` carries it to the C
/// (`uio_abyss`): what `zfs_abyss_uio_move` moves through.
struct Transfer<'a> {
    uio: &'a mut dyn Uio,
    /// Bytes `zfs_abyss_uio_copy` copied and no `zfs_abyss_uio_skip` took yet: the transfer
    /// is past them, marked where it was.
    pending: usize,
    /// A user's write, which `RLIMIT_FSIZE` limits (`vn_rlimit_fsize`'s thread; the kernel's
    /// own writes have none).
    limit: bool,
}

/// `zfs_uiomove` of a user-space transfer (spl/src/uio.rs): `n` bytes between `cp` and the
/// transfer, out to it for a read (`UIO_READ`), in from it for a write. A copy that stops
/// short stopped at a page it would have faulted on, with the VFS's copies set not to fault
/// (`Uio::set_no_fault`): `EFAULT`, as FreeBSD's `vn_io_fault_uiomove`, which the VFS's
/// `io_fault` takes up, what moved kept.
///
/// # Safety
/// `abyss` is a live [`Transfer`] made by [`ZNode::read`], and `cp` is good for `n` bytes,
/// for reading on a read and for writing on a write, and is not the transfer's own memory.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_abyss_uio_move(
    abyss: *mut c_void,
    cp: *mut u8,
    n: usize,
    rw: c_int,
    moved: *mut usize,
) -> c_int {
    // SAFETY: the caller's contract.
    let t = unsafe { &mut *abyss.cast::<Transfer<'_>>() };
    let r = match rw {
        // SAFETY: the caller's contract: `cp` is the file's `n` bytes.
        UIO_READ => t
            .uio
            .copy_out(unsafe { core::slice::from_raw_parts(cp, n) }),
        // SAFETY: as above, for writing.
        UIO_WRITE => t
            .uio
            .copy_in(unsafe { core::slice::from_raw_parts_mut(cp, n) }),
        _ => Err(Errno::EINVAL),
    };
    let (done, error) = match r {
        Ok(m) if m < n => (m, Errno::EFAULT as c_int),
        Ok(m) => (m, 0),
        Err(e) => (0, e as c_int),
    };
    // SAFETY: the caller's contract.
    unsafe { moved.write(done) };
    error
}

/// `zfs_uiocopy` of a user-space transfer (spl/src/uio.rs): `n` bytes from the transfer to
/// `cp`, the transfer then marked where it was and past them, until `zfs_abyss_uio_skip` takes
/// them or the write ends without (`ZNode::write_with` goes back). A copy that stops short
/// goes back at once: `EFAULT`, the transfer as it was, as FreeBSD's copy from a clone.
///
/// # Safety
/// `abyss` is a live [`Transfer`] made by [`ZNode::write_with`], and `cp` is good for writing
/// `n` bytes and is not the transfer's own memory.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_abyss_uio_copy(
    abyss: *mut c_void,
    cp: *mut u8,
    n: usize,
    copied: *mut usize,
) -> c_int {
    // SAFETY: the caller's contract.
    let t = unsafe { &mut *abyss.cast::<Transfer<'_>>() };
    // SAFETY: as above.
    unsafe { copied.write(0) };
    if t.pending != 0 || !t.uio.mark() {
        // One copy at a time, as `zfs_write` makes them; a transfer that cannot go back
        // cannot copy.
        return Errno::EFAULT as c_int;
    }
    // SAFETY: the caller's contract: `cp` is writable for `n` bytes.
    let dest = unsafe { core::slice::from_raw_parts_mut(cp, n) };
    match t.uio.copy_in(dest) {
        Ok(m) if m == n => {
            t.pending = n;
            // SAFETY: as above.
            unsafe { copied.write(n) };
            0
        }
        Ok(_) => {
            t.uio.restore();
            Errno::EFAULT as c_int
        }
        Err(e) => {
            t.uio.restore();
            e as c_int
        }
    }
}

/// `zfs_uioskip` of a user-space transfer: the `n` bytes `zfs_abyss_uio_copy` copied, taken.
///
/// # Safety
/// As [`zfs_abyss_uio_copy`].
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_abyss_uio_skip(abyss: *mut c_void, n: usize) -> c_int {
    // SAFETY: the caller's contract.
    let t = unsafe { &mut *abyss.cast::<Transfer<'_>>() };
    if t.pending != n {
        return Errno::EFAULT as c_int;
    }
    t.pending = 0;
    t.uio.unmark();
    0
}

/// `vfs_timestamp`, for the C's time stamps (`zfs_tstamp_update_setup_ext`): the VFS's clock,
/// which every file system stamps with.
///
/// # Safety
/// `ts` is writable.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_abyss_vfs_timestamp(ts: *mut Timespec) {
    // SAFETY: the caller's contract.
    unsafe { ts.write(vfs::now()) };
}

/// `zfs_rlimit_fsize`: a clone ending at `end` refused past the running thread's
/// `RLIMIT_FSIZE`, `EFBIG` with `SIGXFSZ` sent.
#[unsafe(no_mangle)]
extern "C" fn zfs_rlimit_fsize(end: i64) -> c_int {
    match vfs::rlimit_fsize(end.cast_unsigned()) {
        Ok(()) => 0,
        Err(e) => e as c_int,
    }
}

/// `vn_rlimit_fsize` (FreeBSD's `vn_rlimit_fsizex` without adjustment): a user's write to a
/// regular file that would end past `RLIMIT_FSIZE` is refused whole, `EFBIG` with `SIGXFSZ`;
/// the generic layer leaves the limit to this (`FileSystem::limits_writes`).
///
/// # Safety
/// `vp` is a znode's placeholder vnode and `uio` the `struct uio` of a `zfs_write`, whose
/// `abyss` is null or its [`Transfer`].
#[unsafe(no_mangle)]
unsafe extern "C" fn vn_rlimit_fsize(vp: *mut CVnode, uio: *mut CUio, _td: *mut c_void) -> c_int {
    // SAFETY: the caller's contract.
    let (regular, u) = unsafe { ((*vp).v_type == vtype(S_IFREG), &*uio) };
    // SAFETY: as above.
    if !regular || u.abyss.is_null() || !unsafe { (*u.abyss.cast::<Transfer<'_>>()).limit } {
        return 0;
    }
    let end = u
        .offset
        .cast_unsigned()
        .saturating_add(u.resid.cast_unsigned() as u64);
    match vfs::rlimit_fsize(end) {
        Ok(()) => 0,
        Err(e) => e as c_int,
    }
}

/// `update_pages`: the resident pages over `[start, start + len)` take the file's new bytes
/// from the cache, under `zfs_write`'s range lock; pages that are not resident stay so.
///
/// # Safety
/// `zp` is a live znode whose file system is entered, with the range locked for writing.
#[unsafe(no_mangle)]
unsafe extern "C" fn update_pages(zp: *mut Znode, start: i64, len: c_int, _os: *mut c_void) {
    let zb = zbox(zp);
    let Some(o) = slot(zb).lock().as_ref().map(|(o, _)| Arc::clone(o)) else {
        return;
    };
    // Before the pages are looked at: a fill that read the old bytes puts in nothing.
    // SAFETY: the caller's contract.
    unsafe { (*zb).stamp.fetch_add(1, Ordering::AcqRel) };
    let _io = o.io();
    let (mut at, mut left) = (start.cast_unsigned(), u64::try_from(len).unwrap_or(0));
    while left > 0 {
        let within = at % PAGE;
        let piece = (PAGE - within).min(left);
        if let Some(pfn) = o.resident_page(at / PAGE) {
            #[allow(clippy::cast_possible_truncation)] // within a page
            o.access(pfn, &mut |p| {
                let p = p.sub(within as usize, piece as usize);
                // SAFETY: the caller's contract; the piece is within its page, which this
                // writes alone under the range lock. An error leaves the page as it was, as
                // FreeBSD's `update_pages` ignores `dmu_read`'s.
                let _ = unsafe { zfs_abyss_read_into(zp, at, piece, p.as_ptr()) };
            });
        }
        at += piece;
        left -= piece;
    }
}

/// `zfs_znode_update_vfs`: the pager's size follows the file's ([`pager_setsize`]).
///
/// # Safety
/// `zp` is a live znode.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_znode_update_vfs(zp: *mut Znode) {
    // SAFETY: the caller's contract.
    unsafe { pager_setsize(zp, rd!(zp, z_size)) };
}

/// `vnode_pager_setsize`: the pager's size `size`, its pages past a smaller end freed and the
/// last one's tail zeroed.
///
/// # Safety
/// `zp` is a live znode; the caller may sleep.
pub(crate) unsafe fn pager_setsize(zp: *mut Znode, size: u64) {
    let zb = zbox(zp);
    let Some(o) = slot(zb).lock().as_ref().map(|(o, _)| Arc::clone(o)) else {
        return;
    };
    // SAFETY: the caller's contract.
    let old = unsafe { (*zb).psize.swap(size, Ordering::AcqRel) };
    if size < old {
        // Before the pages are cut: a fill of the last page that read past the new end puts
        // in nothing.
        // SAFETY: as above.
        unsafe { (*zb).stamp.fetch_add(1, Ordering::AcqRel) };
        // SAFETY: the callers are vnode and file operations, which may sleep.
        let s = unsafe { Sleepable::assume() };
        o.truncate(&s, size.div_ceil(PAGE));
        let within = usize::try_from(size % PAGE).unwrap_or(0);
        if within != 0 {
            let _io = o.io();
            if let Some(pfn) = o.resident_page(size / PAGE) {
                o.access(pfn, &mut |p| p.from(within).fill(0));
            }
        }
    }
}

/// `vnode_pager_purge_range`: the file's bytes `[start, end)` read as zeros from its pages:
/// the whole pages among them dropped, the rest of the resident ones zeroed there.
///
/// # Safety
/// `zp` is a live znode, its range locked for writing; the caller may sleep.
pub(crate) unsafe fn pager_purge(zp: *mut Znode, start: u64, end: u64) {
    let zb = zbox(zp);
    let Some(o) = slot(zb).lock().as_ref().map(|(o, _)| Arc::clone(o)) else {
        return;
    };
    // Before the pages are dropped: a fill that read the freed bytes puts in nothing.
    // SAFETY: the caller's contract.
    unsafe { (*zb).stamp.fetch_add(1, Ordering::AcqRel) };
    let (first, last) = (start.div_ceil(PAGE), end / PAGE);
    if first < last {
        // SAFETY: the callers are vnode operations, which may sleep.
        let s = unsafe { Sleepable::assume() };
        o.deallocate(&s, first, last);
    }
    let _io = o.io();
    // Only the pages at the two ends can be partly in the range.
    let zero = |page: u64| {
        let from = start.max(page * PAGE);
        let to = end.min((page + 1) * PAGE);
        if from < to
            && to - from != PAGE
            && let Some(pfn) = o.resident_page(page)
        {
            #[allow(clippy::cast_possible_truncation)] // within a page
            o.access(pfn, &mut |p| {
                p.sub((from % PAGE) as usize, (to - from) as usize).fill(0);
            });
        }
    };
    if start < end {
        zero(start / PAGE);
        if (end - 1) / PAGE != start / PAGE {
            zero((end - 1) / PAGE);
        }
    }
}

/// `zfs_zget` for the C (the intent log's `zfs_get_data`, replay, the unlinked drain): the
/// object's vnode, in core or loaded (`Mount::vget`, which takes the object's hold only to
/// load, so the order is the VFS's load lock, then `ZFS_OBJ_HOLD`, as §8.1 has it), and its
/// znode, found as FreeBSD's is through the attribute handle's user pointer, with a use of the
/// vnode the caller's `zrele` drops.
///
/// # Safety
/// `zfsvfs` is mounted and entered; `zpp` is writable.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn zfs_zget(
    zfsvfs: *mut Zfsvfs,
    obj: u64,
    zpp: *mut *mut Znode,
) -> c_int {
    // SAFETY: the caller's contract.
    let Some(flags) = (unsafe { super::zfsvfs::flags_of(zfsvfs.cast()) }) else {
        return Errno::EIO as c_int;
    };
    let Some(mount) = flags.mount.get().and_then(alloc::sync::Weak::upgrade) else {
        return Errno::EIO as c_int;
    };
    // SAFETY: the C's callers are threads that may sleep (vnode and file operations, the
    // intent log's commit, replay at mount).
    let s = unsafe { Sleepable::assume() };
    let mut tries = 0;
    loop {
        // The vnode, from the table, under whose lock a reclaimer that frees an idle one
        // checks it has no other reference: from here on, none starts on it.
        let v = match mount.cached(obj) {
            Some(v) => v,
            None => {
                // A new vnode is refused on a mount being unmounted once its vnodes are gone
                // or when forced, as FreeBSD's `insmntque` refuses one (`EBUSY`): the intent
                // log's commit at teardown (`zil_close`) then skips the record, whose data
                // the transaction group has.
                use core::sync::atomic::Ordering::SeqCst;
                if flags.going.load(SeqCst) && (flags.forced.load(SeqCst) || mount.vnodes() == 0) {
                    return Errno::EBUSY as c_int;
                }
                // The callers have entered the file system (`zfs_enter`), which the load
                // would otherwise take.
                match mount.vget_entered(&s, obj) {
                    Ok(v) => v,
                    Err(e) => return e as c_int,
                }
            }
        };
        // A vnode doomed by this thread, which holds its lock to reclaim it, is being
        // reclaimed from inside: the intent log's commit as its pages go (FreeBSD's
        // `zfs_zget` returns it then). It takes no use, whose last going would run `inactive`
        // under the lock this thread holds; `zrele` finds none to drop.
        // The use is taken first: the last use of an unlinked vnode going reclaims it at once
        // (`Vnode::inactive`), which a reference alone does not stop, and this use is then
        // seen there.
        let mine = v.is_write_mine();
        let held = if mine { None } else { Some(v.into_use()) };
        let z = zfsvfs;
        // SAFETY: entered, so the file system is live.
        let hold = unsafe { ObjHold::enter(z, obj) };
        let mut db = null_mut();
        // SAFETY: entered, so the objset is owned; the buffer is let go below.
        let error = unsafe { sa_buf_hold(rd!(z, z_os), obj, core::ptr::null(), &raw mut db) };
        if error != 0 {
            drop(hold);
            drop(held);
            return error;
        }
        // SAFETY: held above; a handle's user pointer is its znode (`alloc`), whose reclaim
        // lets the handle go under this object's hold.
        let zp = unsafe {
            let hdl = dmu_buf_get_user(db);
            let zp = if hdl.is_null() {
                null_mut()
            } else {
                sa_get_userdata(hdl.cast()).cast::<Znode>()
            };
            sa_buf_rele(db, core::ptr::null());
            zp
        };
        // A vnode doomed by another thread is being reclaimed: its znode goes (or went) once
        // this hold is let go. The doom comes before the reclaim's hold of the object, so it
        // is seen here if the handle still is.
        let doomed = !mine && (zp.is_null() || held.as_ref().is_some_and(|u| u.vnode().gone()));
        if doomed {
            drop(hold);
            drop(held);
            sched::let_run(&s, &mut tries);
            continue;
        }
        // An unlinked file is not found. The use taken may be its last, whose going frees the
        // file: let go on the release queue, not here inside the C's caller (FreeBSD's
        // `zfs_zget` checks before its `vhold`, its `zfs_zinactive` under the object's hold).
        // SAFETY: the handle's znode, kept by the object's hold.
        if unsafe { (*zp).z_unlinked } != 0 {
            drop(hold);
            if let Some(u) = held {
                // SAFETY: entered, so the file system is live.
                unsafe { release_later(z, u) };
            }
            return Errno::ENOENT as c_int;
        }
        if let Some(u) = held {
            // SAFETY: as above; the use keeps the znode once the hold is let go, as nothing
            // reclaims a vnode in use but a forced unmount, which waits for the callers to
            // leave the file system.
            unsafe { (*zbox(zp)).holds.lock().push(u) };
        }
        drop(hold);
        // SAFETY: the caller's contract.
        unsafe { zpp.write(zp) };
        return 0;
    }
}

/// `vrele` of a znode's vnode (`zrele`): one of the C's references dropped, after the lock,
/// since the last use runs `inactive`, which may sleep.
///
/// # Safety
/// `vp` is the placeholder vnode of a live znode the caller holds a reference to.
#[unsafe(no_mangle)]
unsafe extern "C" fn vrele(vp: *mut CVnode) {
    // SAFETY: the caller's contract; the placeholder follows the znode in its box.
    let zb = unsafe { vp.byte_sub(core::mem::offset_of!(ZBox, vn)) }.cast::<ZBox>();
    // SAFETY: as above.
    let held = unsafe { (*zb).holds.lock().pop() };
    drop(held);
}

/// What `zfs_zrele_async` queued: a reference to drop.
unsafe extern "C" fn rele_task(arg: *mut c_void) {
    // SAFETY: `zfs_zrele_async` made it from a box.
    drop(unsafe { Box::from_raw(arg.cast::<vfs::VnodeUse>()) });
}

/// `zfs_zrele_async`: a reference dropped on the pool's release queue, as `VN_RELE_ASYNC`
/// does, since a last use may reach the disk; unmount waits for the queue before tearing down.
///
/// # Safety
/// As [`vrele`], for the znode.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn zfs_zrele_async(zp: *mut Znode) {
    // SAFETY: the caller's contract.
    let Some(held) = (unsafe { (*zbox(zp)).holds.lock().pop() }) else {
        return;
    };
    // SAFETY: the file system is mounted while the reference is held.
    unsafe { release_later(rd!(zp, z_zfsvfs), held) };
}

/// A use dropped on the pool's release queue, which an unmount waits for.
///
/// # Safety
/// `z` is mounted.
unsafe fn release_later(z: *mut Zfsvfs, held: vfs::VnodeUse) {
    // SAFETY: the caller's contract.
    let tq = unsafe { dsl_pool_zrele_taskq(dmu_objset_pool(rd!(z, z_os))) };
    let arg = Box::into_raw(Box::new(held));
    // SAFETY: the queue runs the task once with `arg`; `TQ_SLEEP` (0) waits for memory.
    if unsafe { taskq_dispatch(tq, rele_task, arg.cast(), 0) } == 0 {
        // Not queued (`TASKQID_INVALID`): dropped here.
        // SAFETY: the queue did not take it.
        unsafe { rele_task(arg.cast()) };
    }
}

impl RegularNode for ZNode {
    /// `zfs_freebsd_read`: `zfs_read` over the transfer, which moves it from the cache
    /// (`dmu_read_uio_dbuf`), or from resident pages where the file has them (`mappedread`).
    /// What moved is what the transfer says, an error coming with it as FreeBSD's `VOP_READ`
    /// returns both.
    fn read(&self, _s: &Sleepable, offset: u64, uio: &mut dyn Uio) -> Result<usize, Errno> {
        let before = uio.resid();
        let resid = isize::try_from(before).unwrap_or(isize::MAX);
        let mut t = Transfer {
            uio,
            pending: 0,
            limit: false,
        };
        let mut cu = CUio {
            iov: null_mut(),
            iovcnt: 0,
            // A larger offset is negative, which `zfs_read` refuses (`EINVAL`).
            offset: offset.cast_signed(),
            resid,
            segflg: UIO_USERSPACE,
            rw: UIO_READ,
            td: null_mut(),
            abyss: (&raw mut t).cast(),
        };
        let mut zu = ZfsUio {
            uio: &raw mut cu,
            soffset: offset.cast_signed(),
            extflg: 0,
            dio_pages: null_mut(),
            dio_npages: 0,
        };
        // SAFETY: the znode is live (the vnode holds it); `zfs_read` enters the file system
        // itself (`zfs_enter_verify_zp`) and moves only through `zu`, whose transfer `t` lives
        // across the call. It ignores the credential.
        let error = measure(Path::Read, || unsafe {
            zfs_read(&raw mut (*self.zb).zn, &raw mut zu, 0, null_mut())
        });
        let done = before - t.uio.resid();
        match error {
            0 => Ok(done),
            e => Err(errno(e)),
        }
    }

    fn write(&mut self, s: &Sleepable, offset: u64, uio: &mut dyn Uio) -> Result<usize, Errno> {
        self.write_with(s, None, offset, uio, vfs::IoFlags::default())
    }

    /// `zfs_freebsd_write`: `zfs_write` over the transfer, with `ioflags`' open flags
    /// (`IO_APPEND`, `IO_DIRECT`, `IO_SYNC`; `IO_NDELAY`'s `O_NONBLOCK` is not one `zfs_write`
    /// reads). What moved is what the transfer says; a copy `zfs_write` made and did not take
    /// is given back to the transfer.
    fn write_with(
        &mut self,
        _s: &Sleepable,
        cred: Option<&Cred>,
        offset: u64,
        uio: &mut dyn Uio,
        io: vfs::IoFlags,
    ) -> Result<usize, Errno> {
        use vfs::IoFlags as F;
        let mut ioflag = 0;
        if io.has(F::APPEND) {
            ioflag |= O_APPEND;
        }
        if io.has(F::DIRECT) {
            ioflag |= O_DIRECT;
        }
        if io.has(F::SYNC) {
            ioflag |= O_SYNC;
        }
        let before = uio.resid();
        let resid = isize::try_from(before).unwrap_or(isize::MAX);
        let mut t = Transfer {
            uio,
            pending: 0,
            limit: cred.is_some(),
        };
        let mut cu = CUio {
            iov: null_mut(),
            iovcnt: 0,
            offset: offset.cast_signed(),
            resid,
            segflg: UIO_USERSPACE,
            rw: UIO_WRITE,
            td: null_mut(),
            abyss: (&raw mut t).cast(),
        };
        let mut zu = ZfsUio {
            uio: &raw mut cu,
            soffset: offset.cast_signed(),
            extflg: 0,
            dio_pages: null_mut(),
            dio_npages: 0,
        };
        let cr = cred.map_or_else(crate::os::cred::kcred, core::ptr::from_ref);
        // SAFETY: the znode is live (the vnode holds it); `zfs_write` enters the file system
        // itself and moves only through `zu`, whose transfer `t` lives across the call; the
        // credential outlives it.
        let error = measure(Path::Write, || unsafe {
            zfs_write(
                &raw mut (*self.zb).zn,
                &raw mut zu,
                ioflag,
                cr.cast_mut().cast(),
            )
        });
        if t.pending != 0 {
            t.pending = 0;
            t.uio.restore();
        }
        let done = before - t.uio.resid();
        match error {
            0 => Ok(done),
            e => Err(errno(e)),
        }
    }

    /// The object, made at the first need (`zfs_freebsd_open`'s `vnode_create_vobject`): its
    /// pager is FreeBSD's `zfs_getpages`, reached through the kernel's [`Detachable`].
    fn object(&self, _s: &Sleepable) -> Option<Arc<Object>> {
        let slot = slot(self.zb);
        if let Some((o, _)) = slot.lock().as_ref() {
            return Some(Arc::clone(o));
        }
        let ops = vfs::page_ops()?;
        let (z, zp) = (self.zfsvfs(), self.zp());
        let run = (rd!(z, z_max_blksz) / PAGE).max(1);
        // The pager's size from the file's (`vnode_create_vobject`'s), before any fill.
        // SAFETY: the vnode holds the box.
        unsafe { (*self.zb).psize.store(rd!(zp, z_size), Ordering::Release) };
        let made = Detachable::with_object(ops, Arc::new(ZPager { zb: self.zb, run }));
        let mut held = slot.lock();
        if let Some((o, _)) = held.as_ref() {
            // Another thread made one meanwhile: this one goes, after the lock.
            let o = Arc::clone(o);
            drop(held);
            drop(made);
            return Some(o);
        }
        let o = Arc::clone(&made.0);
        *held = Some(made);
        Some(o)
    }
}

/// `zfs_write_simple` (replay's `TX_WRITE`): `len` bytes of the kernel's `data` written at
/// `pos` as `vn_rdwr` writes them (`IO_SYNC`, the kernel's credential, no `RLIMIT_FSIZE`), what
/// was not written in `*presid`, or `EIO` for it without `presid`.
///
/// # Safety
/// The C's contract: `zp` is a live znode of an entered file system, `data` readable for
/// `len` bytes, `presid` null or writable.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn zfs_write_simple(
    zp: *mut Znode,
    data: *const c_void,
    len: usize,
    pos: i64,
    presid: *mut usize,
) -> c_int {
    // SAFETY: the caller's contract; the kernel's credential lives for ever.
    let left = match unsafe {
        kernel_io(
            zp,
            data.cast::<u8>().cast_mut(),
            len,
            pos,
            UIO_WRITE,
            O_SYNC,
            crate::os::cred::kcred().cast_mut().cast(),
        )
    } {
        Ok(left) => left,
        Err(e) => return e as c_int,
    };
    if presid.is_null() {
        if left != 0 {
            return Errno::EIO as c_int;
        }
    } else {
        // SAFETY: the caller's contract.
        unsafe { presid.write(left) };
    }
    0
}

/// One transfer between the kernel's buffer `buf` of `len` bytes and the file at `pos`
/// (`zfs_read` for `UIO_READ`, `zfs_write` for `UIO_WRITE`), as `VOP_READ` and `VOP_WRITE`
/// of a kernel `uio` make it: what was not transferred.
///
/// # Safety
/// `zp` is a live znode of an entered file system; `buf` is readable (a write) or writable (a
/// read) for `len` bytes; `cr` is a live credential.
pub(crate) unsafe fn kernel_io(
    zp: *mut Znode,
    buf: *mut u8,
    len: usize,
    pos: i64,
    rw: c_int,
    ioflag: c_int,
    cr: *mut c_void,
) -> Result<usize, Errno> {
    /// `struct iovec`.
    #[repr(C)]
    struct Iovec {
        base: *mut c_void,
        len: usize,
    }
    let resid = isize::try_from(len).map_err(|_| Errno::EINVAL)?;
    let mut iov = Iovec {
        base: buf.cast(),
        len,
    };
    let mut cu = CUio {
        iov: (&raw mut iov).cast(),
        iovcnt: 1,
        offset: pos,
        resid,
        segflg: UIO_SYSSPACE,
        rw,
        td: null_mut(),
        abyss: null_mut(),
    };
    let mut zu = ZfsUio {
        uio: &raw mut cu,
        soffset: pos,
        extflg: 0,
        dio_pages: null_mut(),
        dio_npages: 0,
    };
    // SAFETY: the caller's contract; the transfer's vector is the caller's buffer, and `cu`
    // and `zu` live across the call.
    let e = unsafe {
        if rw == UIO_READ {
            zfs_read(zp, &raw mut zu, ioflag, cr)
        } else {
            zfs_write(zp, &raw mut zu, ioflag, cr)
        }
    };
    if e != 0 {
        return Err(super::zfsvfs::errno(e));
    }
    Ok(cu.resid.cast_unsigned())
}

/// A file's pager (`zfs_getpages`). The file's size is the box's `psize`, which
/// `zfs_znode_update_vfs` sets as FreeBSD's sets `vnp_size` (`vnode_pager_setsize`).
struct ZPager {
    zb: *mut ZBox,
    /// The pages of a record: a fill reads its whole block, as `zfs_getpages`'s read-ahead
    /// and read-behind do.
    run: PageIndex,
}

// SAFETY: the znode is the C's, made for concurrent use under its own locks; reclaim takes the
// pager back (`Detachable::detach`) once no call is inside it, before the znode goes.
unsafe impl Send for ZPager {}
// SAFETY: as `Send`.
unsafe impl Sync for ZPager {}

impl ZPager {
    /// The pages `[index, index + len / PAGE)` written back (`zfs_putpages`, asynchronous:
    /// `fsync` commits the intent log after the VFS pushed them). The caller's copy is not
    /// written: each page is copied again from the object under the blocks' range lock, as
    /// FreeBSD's `zfs_putpages` copies its busy pages, so a `write` that refreshed a page
    /// meanwhile (`update_pages`) is not undone. An error leaves the pages dirty.
    fn put(&self, index: PageIndex, len: usize) -> Result<(), PagerError> {
        // SAFETY: the znode is live until reclaim detaches this pager, which waits for this
        // call; the callback's argument is the box, live as long.
        let error = measure(Path::Put, || unsafe {
            zfs_abyss_putpages(
                &raw mut (*self.zb).zn,
                index * PAGE,
                len as u64,
                PAGE,
                0,
                put_copy,
                self.zb.cast(),
            )
        });
        if error == 0 { Ok(()) } else { Err(PagerError) }
    }
}

/// [`ZPager::put`]'s copy of page `index` into `page` (`PAGE` bytes), from the file's object:
/// nonzero if the object no longer has it (cut by a truncate or a hole's punch, so not
/// written).
///
/// # Safety
/// `arg` is a live `ZBox`; `page` is writable for `PAGE` bytes.
unsafe extern "C" fn put_copy(arg: *mut c_void, index: u64, page: *mut u8) -> c_int {
    let zb = arg.cast::<ZBox>();
    let Some(o) = slot(zb).lock().as_ref().map(|(o, _)| Arc::clone(o)) else {
        return 1;
    };
    let _io = o.io();
    let Some(pfn) = o.resident_page(index) else {
        return 1;
    };
    const LEN: usize = 4096;
    const { assert!(LEN as u64 == PAGE) };
    // SAFETY: the caller's contract.
    let out = unsafe { core::slice::from_raw_parts_mut(page, LEN) };
    o.access(pfn, &mut |p| p.read(out));
    0
}

impl Pager for ZPager {
    fn size(&self) -> PageIndex {
        // SAFETY: the box is live while the pager is attached (reclaim detaches it first).
        unsafe { (*self.zb).psize.load(Ordering::Acquire) }.div_ceil(PAGE)
    }

    fn fill(&self, index: PageIndex, page: &mut [u8]) -> Result<(), PagerError> {
        self.fill_run(index, page)
    }

    fn stamp(&self) -> u64 {
        // SAFETY: as in `size`.
        unsafe { (*self.zb).stamp.load(Ordering::Acquire) }
    }

    fn max_run(&self) -> PageIndex {
        self.run
    }

    fn fill_run(&self, index: PageIndex, buf: &mut [u8]) -> Result<(), PagerError> {
        // SAFETY: the znode is live until reclaim detaches this pager, which waits for this
        // call; the buffer is the call's whole pages.
        let error = measure(Path::Fill, || unsafe {
            zfs_abyss_getpages(
                &raw mut (*self.zb).zn,
                index * PAGE,
                buf.as_mut_ptr(),
                buf.len() as u64,
            )
        });
        if error == 0 { Ok(()) } else { Err(PagerError) }
    }

    /// `zfs_putpages`: pages a mapping wrote go back to the pool.
    fn writes_back(&self) -> bool {
        true
    }

    fn write_back(&self, index: PageIndex, page: &[u8]) -> Result<(), PagerError> {
        self.put(index, page.len())
    }

    fn write_back_run(&self, index: PageIndex, buf: &[u8]) -> Result<(), PagerError> {
        self.put(index, buf.len())
    }

    fn block_pages(&self) -> PageIndex {
        self.run
    }
}

impl SymlinkNode for ZNode {
    /// `zfs_readlink`: the link's text, its size the znode's, read into a buffer of
    /// `MAXPATHLEN` at most, as FreeBSD's callers give one (`namei`, `kern_readlinkat` reading
    /// a link no larger: ZFS makes none longer, `zfs_symlink`). The size is the pool's word,
    /// not to be trusted further.
    fn target(&self, _s: &Sleepable) -> Result<Vec<u8>, Errno> {
        /// `MAXPATHLEN`.
        const MAXPATHLEN: u64 = 1024;
        let zp = self.zp();
        // SAFETY: the znode is live; one whose attributes could not be read again is refused.
        let _in = unsafe { super::dir::enter_verify(zp) }?;
        #[allow(clippy::cast_possible_truncation, reason = "at most 1024")]
        let len = rd!(zp, z_size).min(MAXPATHLEN) as usize;
        let mut buf = alloc::vec![0u8; len];
        let mut done = 0usize;
        // SAFETY: the znode is live and entered; the buffer is `len` bytes.
        let error = measure(Path::Readlink, || unsafe {
            zfs_abyss_readlink(&raw mut (*self.zb).zn, buf.as_mut_ptr(), len, &raw mut done)
        });
        if error != 0 {
            return Err(errno(error));
        }
        buf.truncate(done);
        Ok(buf)
    }
}
