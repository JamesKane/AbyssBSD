// SPDX-License-Identifier: BSD-2-Clause
//! Names made (docs/storage/zfs.md §8.3): `zfs_create`, `zfs_mkdir`, `zfs_symlink` and
//! `zfs_link`, under their C names and FreeBSD's signatures, as `zfs_replay.c` calls them and
//! the node operations do; `zfs_mknode`, which makes the new object and its znode; and the
//! directory entry (`zfs_link_create`) after a lookup that must find none
//! (`zfs_dirent_lookup`'s `ZNEW`).
//!
//! A new znode is given its vnode once its transaction is committed and its object's hold let
//! go: the VFS's load lock is taken before `ZFS_OBJ_HOLD` (docs/storage/zfs.md §8.1), never under
//! it. Until then it is marked as being made, and a load of its object by number finds
//! nothing, as no name leads to it yet.
//!
//! Behavior reference: sys/contrib/openzfs/module/os/freebsd/zfs/zfs_vnops_os.c
//! (`zfs_create`, `zfs_mkdir`, `zfs_symlink`, `zfs_link`), zfs_dir.c (`zfs_dirent_lookup`,
//! `zfs_link_create`), zfs_znode_os.c (`zfs_mknode`, `zfs_znode_delete`), spl/spl_policy.c.

use core::ffi::{CStr, c_char, c_int, c_void};
use core::ptr::null_mut;

use abi::errno::Errno;
use abi::stat::{S_IFDIR, S_IFMT, S_IFREG, S_ISVTX};
use security::{Cred, Priv};

use super::aclset::{self, AclIds, Made, NewFile, OldAclPhys, VSecAttr};
use super::setattr::XVattr;
use super::sys::*;
use super::zfsvfs::errno;
use super::znode::{ObjHold, zbox};

/// `vtype_t` (`include/os/abyss/sys/vnode.h`).
pub(crate) const VREG: c_int = 1;
pub(crate) const VDIR: c_int = 2;
pub(crate) const VBLK: c_int = 3;
pub(crate) const VCHR: c_int = 4;
pub(crate) const VLNK: c_int = 5;
pub(crate) const VSOCK: c_int = 6;
pub(crate) const VFIFO: c_int = 7;

/// `vattr_t`'s mask bits.
pub(crate) const AT_TYPE: u32 = 0x1;
pub(crate) const AT_MODE: u32 = 0x2;
pub(crate) const AT_UID: u32 = 0x4;
pub(crate) const AT_GID: u32 = 0x8;
pub(crate) const AT_ATIME: u32 = 0x100;
pub(crate) const AT_MTIME: u32 = 0x200;
pub(crate) const AT_XVATTR: u32 = 0x1_0000;

/// `timestruc_t`.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct CTime {
    pub(crate) sec: i64,
    pub(crate) nsec: i64,
}

/// `vattr_t` (`include/os/abyss/sys/vnode.h`; asserted in os_layer.c).
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Vattr {
    pub(crate) va_mask: u32,
    pub(crate) va_type: c_int,
    pub(crate) va_mode: u16,
    pub(crate) va_uid: u32,
    pub(crate) va_gid: u32,
    pub(crate) va_fsid: u64,
    pub(crate) va_nodeid: u64,
    pub(crate) va_nlink: u64,
    pub(crate) va_size: u64,
    pub(crate) va_atime: CTime,
    pub(crate) va_mtime: CTime,
    pub(crate) va_ctime: CTime,
    pub(crate) va_birthtime: CTime,
    pub(crate) va_rdev: u64,
    pub(crate) va_nblocks: u64,
    pub(crate) va_blksize: u32,
    pub(crate) va_seq: u32,
    pub(crate) va_fsflags: u64,
}

const _: () = {
    assert!(core::mem::offset_of!(Vattr, va_mode) == 8);
    assert!(core::mem::offset_of!(Vattr, va_fsid) == 24);
    assert!(core::mem::offset_of!(Vattr, va_atime) == 56);
    assert!(core::mem::offset_of!(Vattr, va_rdev) == 120);
    assert!(core::mem::offset_of!(Vattr, va_fsflags) == 144);
    assert!(size_of::<Vattr>() == 152);
};

/// `zfs_dirent_lookup`'s and `zfs_link_create`'s flags.
const ZNEW: c_int = 0x1;
pub(crate) const ZRENAMING: c_int = 0x10;

/// `zfs_mknode`'s flags.
const IS_ROOT_NODE: u32 = 0x1;
const IS_XATTR: u32 = 0x2;
/// `TX_MKXATTR`.
const TX_MKXATTR: u64 = 3;

/// `MAXPATHLEN`.
const MAXPATHLEN: usize = 1024;

/// The access a new entry needs of its directory (`ACE_ADD_FILE`, `ACE_ADD_SUBDIRECTORY`).
const ADD_FILE: u32 = 0x2;
const ADD_SUBDIRECTORY: u32 = 0x4;

/// `ZFS_SA_BASE_ATTR_SIZE`: an old znode's size less its list.
const SA_BASE_ATTR_SIZE: u64 = 264 - size_of::<OldAclPhys>() as u64;

/// `zfs_log_create_txtype`'s object kinds, and the intent log's record types.
const Z_FILE: c_int = 0;
const Z_DIR: c_int = 1;
const TX_SYMLINK: u64 = 4;
const TX_LINK: u64 = 7;

/// Znode flags.
const PF_ARCHIVE: u64 = 0x8_0000_0000;
pub(crate) const PF_AV_MODIFIED: u64 = 0x400_0000_0000;
const PF_APPENDONLY: u64 = 0x40_0000_0000;
pub(crate) const PF_PROJINHERIT: u64 = 0x4000_0000_0000;
const PF_PROJID: u64 = 0x8000_0000_0000;
pub(crate) const PF_XATTR_FLAG: u64 = 0x1;
const PF_READONLY_FLAG: u64 = 0x1_0000_0000;
const PF_IMMUTABLE_FLAG: u64 = 0x10_0000_0000;

/// `zfs_tstamp_update_setup`'s states.
pub(crate) const CONTENT_MODIFIED: u32 = 0x600;

/// `ZPL_VERSION_DIRENT_TYPE`.
const ZPL_VERSION_DIRENT_TYPE: u64 = 2;

/// `is_nametoolong`.
pub(crate) fn name_too_long(zfsvfs: *mut Zfsvfs, name: &CStr) -> bool {
    let len = name.count_bytes() as u64;
    (rd!(zfsvfs, z_longname) == 0 && len >= MAXNAMELEN) || len >= ZAP_MAXNAMELEN_NEW
}

/// FreeBSD's `major` and `minor` of a `dev_t`, and `zfs_expldev`.
fn expldev(dev: u64) -> u64 {
    let major = ((dev >> 32) & 0xffff_ff00) | ((dev >> 8) & 0xff);
    let minor = ((dev >> 24) & 0xff00) | (dev & 0xffff_00ff);
    (major << 32) | minor
}

/// `zfs_enter_verify_zp`: the file system entered, the znode not torn down.
///
/// # Safety
/// `zp` is a live znode.
pub(crate) unsafe fn enter_verify(zp: *mut Znode) -> Result<super::fs::Entered, Errno> {
    let entered = super::fs::Entered::new(rd!(zp, z_zfsvfs))?;
    if rd!(zp, z_sa_hdl).is_null() {
        return Err(Errno::EIO);
    }
    Ok(entered)
}

/// `zfs_dirent_lookup` with `ZNEW`: nothing named `name` in `dzp` (`EEXIST` if something
/// is, or if it is `.`, `..`, or `.zfs` at the root, where FreeBSD's control directory always
/// is); `ENOENT` in a directory that was removed.
///
/// # Safety
/// `dzp` is a live directory's znode of an entered file system.
unsafe fn dirent_new(dzp: *mut Znode, name: &CStr) -> Result<(), Errno> {
    let z = rd!(dzp, z_zfsvfs);
    let b = name.to_bytes();
    if b == b"." || b == b".." || (rd!(dzp, z_id) == rd!(z, z_root) && b == b".zfs") {
        return Err(Errno::EEXIST);
    }
    if rd!(dzp, z_unlinked) != 0 {
        return Err(Errno::ENOENT);
    }
    let mut zoid = 0u64;
    // SAFETY: the caller's contract; a C string and a place for the result.
    match unsafe { zfs_abyss_dirlook(dzp, name.as_ptr(), &raw mut zoid) } {
        0 => Err(Errno::EEXIST),
        e if e == Errno::ENOENT as c_int => Ok(()),
        e => Err(errno(e)),
    }
}

/// `zfs_dirent`: a directory entry's value, its object with its type above (from
/// `ZPL_VERSION_DIRENT_TYPE` on).
fn dirent(zfsvfs: *mut Zfsvfs, obj: u64, mode: u64) -> u64 {
    if rd!(zfsvfs, z_version) >= ZPL_VERSION_DIRENT_TYPE {
        obj | (((mode & u64::from(S_IFMT)) >> 12) << 60)
    } else {
        obj
    }
}

/// `zfs_link_create`: `zp` entered in `dzp` as `name`, its link count raised (unless
/// renaming), its parent and the directory's size, links and times set.
///
/// # Safety
/// Both are live znodes of an entered file system, in the assigned transaction `tx`.
pub(crate) unsafe fn link_create(
    dzp: *mut Znode,
    name: &CStr,
    zp: *mut Znode,
    tx: *mut Tx,
    flag: c_int,
) -> Result<(), Errno> {
    let z = rd!(zp, z_zfsvfs);
    // The znodes are reached through their raw places throughout, as the C calls below write
    // them too. SAFETY (for every block): the caller's contract; nothing else changes either
    // while the directory's vnode is locked (or, new, the file has none); every place in a
    // bulk list lives until its update returns.
    let is_dir = u64::from(rd!(zp, z_mode) & S_IFMT == S_IFDIR);
    if is_dir != 0 && rd!(dzp, z_links) == u64::MAX {
        return Err(Errno::EMLINK);
    }
    let mut bulk = alloc::vec::Vec::with_capacity(5);
    if flag & ZRENAMING == 0 {
        if rd!(zp, z_unlinked) != 0 {
            return Err(Errno::ENOENT);
        }
        if rd!(zp, z_links) >= u64::MAX - is_dir {
            return Err(Errno::EMLINK);
        }
        // SAFETY: as above.
        unsafe { (*zp).z_links += 1 };
        // SAFETY: as above.
        bulk.push(Bulk::of(
            z,
            ZPL_LINKS,
            unsafe { (&raw mut (*zp).z_links).cast() },
            8,
        ));
    }
    let value = dirent(z, rd!(zp, z_id), u64::from(rd!(zp, z_mode)));
    // SAFETY: as above; the value is read before the call returns.
    let error = unsafe {
        zap_add(
            rd!(z, z_os),
            rd!(dzp, z_id),
            name.as_ptr(),
            8,
            1,
            (&raw const value).cast(),
            tx,
        )
    };
    if error != 0 {
        if flag & (ZRENAMING | ZNEW) == 0 {
            // SAFETY: as above.
            unsafe { (*zp).z_links -= 1 };
        }
        return Err(errno(error));
    }
    if name.count_bytes() as u64 >= MAXNAMELEN {
        // SAFETY: entered; the dataset's feature flag, as `zfs_link_create` sets it.
        unsafe { zfs_abyss_activate_longname(z) };
    }
    let (mut mtime, mut ctime) = ([0u64; 2], [0u64; 2]);
    // SAFETY: as above.
    unsafe {
        bulk.push(Bulk::of(z, ZPL_PARENT, (&raw mut (*dzp).z_id).cast(), 8));
        bulk.push(Bulk::of(z, ZPL_FLAGS, (&raw mut (*zp).z_pflags).cast(), 8));
        if flag & ZNEW == 0 {
            bulk.push(Bulk::of(z, ZPL_CTIME, (&raw mut ctime).cast(), 16));
            zfs_tstamp_update_setup(zp, STATE_CHANGED, mtime.as_mut_ptr(), ctime.as_mut_ptr());
        }
        let _ = sa_bulk_update(rd!(zp, z_sa_hdl), bulk.as_mut_ptr(), bulk_count(&bulk), tx);
        (*dzp).z_size = (*dzp).z_size.wrapping_add(1);
        (*dzp).z_links = (*dzp).z_links.wrapping_add(is_dir);
        let mut bulk = [
            Bulk::of(z, ZPL_SIZE, (&raw mut (*dzp).z_size).cast(), 8),
            Bulk::of(z, ZPL_LINKS, (&raw mut (*dzp).z_links).cast(), 8),
            Bulk::of(z, ZPL_MTIME, (&raw mut mtime).cast(), 16),
            Bulk::of(z, ZPL_CTIME, (&raw mut ctime).cast(), 16),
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
    Ok(())
}

pub(crate) fn bulk_count(b: &[Bulk]) -> c_int {
    c_int::try_from(b.len()).unwrap_or(0)
}

/// `zfs_mknode`: the new object of `va`'s type made in `tx`, its attributes written from
/// `ids` and `va` (or, replaying, the logged object, time, generation and dnode size), and its
/// znode, not yet given a vnode.
///
/// # Safety
/// `dzp` is a live directory's znode of an entered file system, in the assigned transaction
/// `tx`.
unsafe fn mknode(
    dzp: *mut Znode,
    va: &Vattr,
    tx: *mut Tx,
    ids: &mut AclIds,
    mut flag: u32,
) -> Result<*mut Znode, Errno> {
    let z = rd!(dzp, z_zfsvfs);
    let os = rd!(z, z_os);
    let replay = rd!(z, z_replay) != 0;
    let (mut obj, now, generation, mut dnodesize);
    // SAFETY: entered and assigned throughout.
    unsafe {
        if replay {
            obj = va.va_nodeid;
            now = va.va_ctime;
            generation = va.va_nblocks;
            dnodesize = c_int::try_from(va.va_fsid).unwrap_or(0);
        } else {
            obj = 0;
            let t = vfs::now();
            now = CTime {
                sec: t.tv_sec,
                nsec: t.tv_nsec,
            };
            generation = dmu_tx_get_txg(tx);
            dnodesize = c_int::try_from(dmu_objset_dnodesize(os)).unwrap_or(0);
        }
    }
    if dnodesize == 0 {
        dnodesize = DNODE_MIN_SIZE;
    }
    // A replayed record's size is the log's: one FreeBSD would assert on (`DNODE_MIN_SLOTS` to
    // `DNODE_MAX_SLOTS` whole slots) is refused.
    if replay
        && (!(DNODE_MIN_SIZE..=DNODE_MAX_SIZE).contains(&dnodesize)
            || dnodesize % DNODE_MIN_SIZE != 0)
    {
        return Err(Errno::EINVAL);
    }
    let sa = rd!(z, z_use_sa) != 0;
    let obj_type = if sa { DMU_OT_SA } else { DMU_OT_ZNODE };
    let bonuslen = if sa {
        dnodesize - DNODE_NOT_BONUS
    } else {
        OLD_ZNODE_PHYS_SIZE
    };
    // SAFETY: as above.
    unsafe {
        if va.va_type == VDIR {
            if replay {
                let e = zap_create_claim_norm_dnsize(
                    os,
                    obj,
                    rd!(z, z_norm),
                    DMU_OT_DIRECTORY_CONTENTS,
                    obj_type,
                    bonuslen,
                    dnodesize,
                    tx,
                );
                if e != 0 {
                    return Err(errno(e));
                }
            } else {
                obj = zap_create_norm_dnsize(
                    os,
                    rd!(z, z_norm),
                    DMU_OT_DIRECTORY_CONTENTS,
                    obj_type,
                    bonuslen,
                    dnodesize,
                    tx,
                );
            }
        } else if replay {
            let e = dmu_object_claim_dnsize(
                os,
                obj,
                DMU_OT_PLAIN_FILE_CONTENTS,
                0,
                obj_type,
                bonuslen,
                dnodesize,
                tx,
            );
            if e != 0 {
                return Err(errno(e));
            }
        } else {
            obj = dmu_object_alloc_dnsize(
                os,
                DMU_OT_PLAIN_FILE_CONTENTS,
                0,
                obj_type,
                bonuslen,
                dnodesize,
                tx,
            );
        }
    }
    // SAFETY: entered.
    let _hold = unsafe { ObjHold::enter(z, obj) };
    let mut db = null_mut();
    // SAFETY: the object was just made.
    let e = unsafe { sa_buf_hold(os, obj, core::ptr::null(), &raw mut db) };
    if e != 0 {
        // SAFETY: made in this transaction; nothing names it.
        let _ = unsafe { dmu_object_free(os, obj, tx) };
        return Err(errno(e));
    }
    let dzp_pflags = rd!(dzp, z_pflags);
    if dzp_pflags & PF_XATTR_FLAG != 0 {
        flag |= IS_XATTR;
    }
    let mut pflags = if rd!(z, z_use_fuids) != 0 {
        PF_ARCHIVE | PF_AV_MODIFIED
    } else {
        0
    };
    let (size, links) = if va.va_type == VDIR {
        (
            2u64,
            if flag & (IS_ROOT_NODE | IS_XATTR) != 0 {
                2u64
            } else {
                1
            },
        )
    } else {
        (0, 0)
    };
    let rdev = if va.va_type == VBLK || va.va_type == VCHR {
        expldev(va.va_rdev)
    } else {
        0
    };
    let parent = rd!(dzp, z_id);
    let mut mode = ids.mode;
    if flag & IS_XATTR != 0 {
        pflags |= PF_XATTR_FLAG;
    }
    let mut projid = DEFAULT_PROJID;
    // SAFETY: entered.
    let projects = unsafe { dmu_objset_projectquota_enabled(os) } != 0;
    if va.va_type == VREG || va.va_type == VDIR {
        if obj_type != DMU_OT_ZNODE && projects {
            pflags |= PF_PROJID;
        }
        projid = inherit_projid(dzp);
        if dzp_pflags & PF_PROJINHERIT != 0 {
            pflags |= PF_PROJINHERIT;
        }
    }
    pflags |= ids.acl.hints
        & (aclset::PF_ACL_TRIVIAL
            | aclset::PF_INHERIT_ACE
            | aclset::PF_ACL_AUTO_INHERIT
            | aclset::PF_ACL_DEFAULTED
            | aclset::PF_ACL_PROTECTED);
    let encode = |t: CTime| [t.sec.cast_unsigned(), t.nsec.cast_unsigned()];
    let crtime = encode(now);
    let ctime = crtime;
    let atime = if va.va_mask & AT_ATIME != 0 {
        encode(va.va_atime)
    } else {
        crtime
    };
    let mtime = if va.va_mask & AT_MTIME != 0 {
        encode(va.va_mtime)
    } else {
        crtime
    };
    let mut handle = null_mut();
    // SAFETY: the bonus buffer is held; the handle takes the hold over.
    let e = unsafe { sa_handle_get_from_db(os, db, null_mut(), SA_HDL_SHARED, &raw mut handle) };
    if e != 0 {
        // SAFETY: held above.
        unsafe { sa_buf_rele(db, core::ptr::null()) };
        // SAFETY: made in this transaction; nothing names it.
        let _ = unsafe { dmu_object_free(os, obj, tx) };
        return Err(errno(e));
    }
    let zero = 0u64;
    let pad = [0u64; 4];
    let acl_phys = OldAclPhys::default();
    let count = ids.acl.count();
    let bytes = ids.acl.encode();
    let locate = aclset::Locate { bytes: &bytes };
    let fuid_form = ids.acl.version >= aclset::VERSION_FUID_FORM;
    // The attributes in `zfs_mknode`'s order, which is an old znode's layout.
    let mut t: alloc::vec::Vec<Bulk> = alloc::vec::Vec::with_capacity(ZPL_END as usize);
    let add = |t: &mut alloc::vec::Vec<Bulk>, attr: usize, p: *const c_void, len: u16| {
        t.push(Bulk::of(z, attr, p.cast_mut(), len));
    };
    if obj_type == DMU_OT_ZNODE {
        add(&mut t, ZPL_ATIME, (&raw const atime).cast(), 16);
        add(&mut t, ZPL_MTIME, (&raw const mtime).cast(), 16);
        add(&mut t, ZPL_CTIME, (&raw const ctime).cast(), 16);
        add(&mut t, ZPL_CRTIME, (&raw const crtime).cast(), 16);
        add(&mut t, ZPL_GEN, (&raw const generation).cast(), 8);
        add(&mut t, ZPL_MODE, (&raw const mode).cast(), 8);
        add(&mut t, ZPL_SIZE, (&raw const size).cast(), 8);
        add(&mut t, ZPL_PARENT, (&raw const parent).cast(), 8);
    } else {
        add(&mut t, ZPL_MODE, (&raw const mode).cast(), 8);
        add(&mut t, ZPL_SIZE, (&raw const size).cast(), 8);
        add(&mut t, ZPL_GEN, (&raw const generation).cast(), 8);
        add(&mut t, ZPL_UID, (&raw const ids.fuid).cast(), 8);
        add(&mut t, ZPL_GID, (&raw const ids.fgid).cast(), 8);
        add(&mut t, ZPL_PARENT, (&raw const parent).cast(), 8);
        add(&mut t, ZPL_FLAGS, (&raw const pflags).cast(), 8);
        add(&mut t, ZPL_ATIME, (&raw const atime).cast(), 16);
        add(&mut t, ZPL_MTIME, (&raw const mtime).cast(), 16);
        add(&mut t, ZPL_CTIME, (&raw const ctime).cast(), 16);
        add(&mut t, ZPL_CRTIME, (&raw const crtime).cast(), 16);
    }
    add(&mut t, ZPL_LINKS, (&raw const links).cast(), 8);
    if obj_type == DMU_OT_ZNODE {
        add(&mut t, ZPL_XATTR, (&raw const zero).cast(), 8);
    } else if projects && pflags & PF_PROJID != 0 {
        add(&mut t, ZPL_PROJID, (&raw const projid).cast(), 8);
    }
    if obj_type == DMU_OT_ZNODE || va.va_type == VBLK || va.va_type == VCHR {
        add(&mut t, ZPL_RDEV, (&raw const rdev).cast(), 8);
    }
    if obj_type == DMU_OT_ZNODE {
        add(&mut t, ZPL_FLAGS, (&raw const pflags).cast(), 8);
        add(&mut t, ZPL_UID, (&raw const ids.fuid).cast(), 8);
        add(&mut t, ZPL_GID, (&raw const ids.fgid).cast(), 8);
        add(&mut t, ZPL_PAD, (&raw const pad).cast(), 32);
        #[allow(clippy::cast_possible_truncation, reason = "88 bytes")]
        add(
            &mut t,
            ZPL_ZNODE_ACL,
            (&raw const acl_phys).cast(),
            size_of::<OldAclPhys>() as u16,
        );
    } else if fuid_form {
        add(&mut t, ZPL_DACL_COUNT, (&raw const count).cast(), 8);
        t.push(Bulk::located(
            z,
            ZPL_DACL_ACES,
            aclset::locator,
            (&raw const locate).cast_mut().cast(),
            u16::try_from(bytes.len()).unwrap_or(u16::MAX),
        ));
        mode = aclset::mode_compute(mode, &ids.acl, &mut pflags, ids.fuid, ids.fgid);
    }
    // SAFETY: the handle is the new object's; every value lives until the write returns.
    let e = unsafe { sa_replace_all_by_template(handle, t.as_mut_ptr(), bulk_count(&t), tx) };
    if e != 0 {
        // SAFETY: made above; its destroy lets the buffer go.
        unsafe { sa_handle_destroy(handle) };
        // SAFETY: made in this transaction; nothing names it.
        let _ = unsafe { dmu_object_free(os, obj, tx) };
        return Err(errno(e));
    }
    // SAFETY: the object's hold is entered, its handle made and nothing else has it.
    let Some(zb) = (unsafe { super::znode::alloc_new(z, db, handle, obj_type) }) else {
        // `alloc` destroyed the handle.
        // SAFETY: made in this transaction; nothing names it.
        let _ = unsafe { dmu_object_free(os, obj, tx) };
        return Err(Errno::EIO);
    };
    // SAFETY: made above and not yet reachable by anything else.
    let zp = unsafe { &raw mut (*zb).zn };
    // SAFETY: as above.
    unsafe {
        (*zp).z_pflags = pflags;
        #[allow(
            clippy::cast_possible_truncation,
            reason = "a mode, as the C's `mode_t`"
        )]
        {
            (*zp).z_mode = mode as u16;
        }
        (*zp).z_dnodesize = u64::try_from(dnodesize).unwrap_or(0);
        (*zp).z_projid = projid;
    }
    if obj_type == DMU_OT_ZNODE || !fuid_form {
        // SAFETY: as above.
        if let Err(e) = unsafe { aclset::set_common(zp, &mut ids.acl, tx) } {
            // SAFETY: made above, under its object's hold, and reached by nothing else.
            unsafe {
                delete_held(zp, tx);
                drop(_hold);
                super::znode::forget_new(zb);
            }
            return Err(e);
        }
    }
    Ok(zp)
}

/// `zfs_inherit_projid`.
fn inherit_projid(dzp: *mut Znode) -> u64 {
    if rd!(dzp, z_pflags) & PF_PROJINHERIT != 0 {
        rd!(dzp, z_projid)
    } else {
        DEFAULT_PROJID
    }
}

/// `zfs_znode_delete`: a new file whose entry could not be made freed with its list's object,
/// in the transaction that made it, and its znode let go.
///
/// # Safety
/// `zp` is a znode `mknode` made in `tx`, which nothing else reaches.
unsafe fn znode_delete(zp: *mut Znode, tx: *mut Tx) {
    let z = rd!(zp, z_zfsvfs);
    // SAFETY: the caller's contract.
    unsafe {
        let hold = ObjHold::enter(z, rd!(zp, z_id));
        delete_held(zp, tx);
        drop(hold);
        super::znode::forget_new(zbox(zp));
    }
}

/// [`znode_delete`]'s part under the object's hold: the objects freed and the handle
/// destroyed, the znode left to free.
///
/// # Safety
/// As [`znode_delete`], with the object's hold held.
pub(crate) unsafe fn delete_held(zp: *mut Znode, tx: *mut Tx) {
    let z = rd!(zp, z_zfsvfs);
    let os = rd!(z, z_os);
    let obj = rd!(zp, z_id);
    // SAFETY: the caller's contract.
    unsafe {
        if rd!(zp, z_is_sa) == 0 {
            let mut old = OldAclPhys::default();
            if sa_lookup(
                rd!(zp, z_sa_hdl),
                attr(z, ZPL_ZNODE_ACL),
                (&raw mut old).cast(),
                u32::try_from(size_of::<OldAclPhys>()).unwrap_or(0),
            ) == 0
                && old.external != 0
            {
                let _ = dmu_object_free(os, old.external, tx);
            }
        }
        let _ = dmu_object_free(os, obj, tx);
        sa_handle_destroy(rd!(zp, z_sa_hdl));
        (*zp).z_sa_hdl = null_mut();
    }
}

/// The intent log's commit for a file system that syncs always (`os_sync`).
///
/// # Safety
/// `zfsvfs` is entered.
pub(crate) unsafe fn sync_always(zfsvfs: *mut Zfsvfs) -> c_int {
    // SAFETY: the caller's contract.
    unsafe {
        if zfs_abyss_sync_always(zfsvfs) != 0 {
            zil_commit(rd!(zfsvfs, z_log), 0)
        } else {
            0
        }
    }
}

/// What the three creates share after their checks: the transaction made and assigned with
/// `hold`'s holds, the node made and entered, `after` run on it (a symbolic link's target),
/// the creation logged by `log`, and the vnode given. The new znode, with one reference the
/// caller lets go (`zrele`).
///
/// # Safety
/// `dzp` is a live directory's znode, entered, whose vnode is locked.
unsafe fn make(
    dzp: *mut Znode,
    name: &CStr,
    va: &Vattr,
    ids: &mut AclIds,
    hold: &dyn Fn(*mut Tx),
    after: &dyn Fn(*mut Znode, *mut Tx),
    log: &dyn Fn(*mut Znode, *mut Tx),
) -> Result<*mut Znode, Errno> {
    let z = rd!(dzp, z_zfsvfs);
    // SAFETY: the caller's contract, throughout.
    unsafe {
        let tx = dmu_tx_create(rd!(z, z_os));
        hold(tx);
        let fuid_dirtied = rd!(z, z_fuid_dirty) != 0;
        if fuid_dirtied {
            zfs_fuid_txhold(z, tx);
        }
        let e = dmu_tx_assign(tx, DMU_TX_WAIT);
        if e != 0 {
            dmu_tx_abort(tx);
            return Err(errno(e));
        }
        let zp = match mknode(dzp, va, tx, ids, 0) {
            Ok(zp) => zp,
            Err(e) => {
                dmu_tx_commit(tx);
                return Err(e);
            }
        };
        after(zp, tx);
        if let Err(e) = link_create(dzp, name, zp, tx, ZNEW) {
            znode_delete(zp, tx);
            dmu_tx_commit(tx);
            return Err(e);
        }
        if fuid_dirtied {
            zfs_fuid_sync(z, tx);
        }
        log(zp, tx);
        dmu_tx_commit(tx);
        super::znode::adopt_new(zp)
    }
}

/// `zfs_create` (`zfs_freebsd_create`, `zfs_freebsd_mknod`, and replay's): a file, device,
/// fifo or socket named `name` in `dzp`, of `vap`'s type and mode.
///
/// # Safety
/// The C's contract: `dzp` a live directory's znode whose vnode is locked (or replaying),
/// `name` a string, `vap` and `cr` live, `zpp` writable.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn zfs_create(
    dzp: *mut Znode,
    name: *const c_char,
    vap: *mut Vattr,
    _excl: c_int,
    _mode: c_int,
    zpp: *mut *mut Znode,
    cr: *mut c_void,
    _flag: c_int,
    vsecp: *mut c_void,
    _mnt_ns: *mut c_void,
) -> c_int {
    // SAFETY: the caller's contract: an `xvattr_t` if its mask says so, copied before `va`.
    let xva = unsafe { super::setattr::given(vap) };
    // SAFETY: the caller's contract.
    let (name, va) = unsafe { (CStr::from_ptr(name), &mut *vap) };
    // SAFETY: the caller's contract.
    match unsafe { create(dzp, name, va, xva.as_ref(), cr.cast(), vsecp.cast(), zpp) } {
        Ok(zp) => {
            // SAFETY: the caller's contract.
            unsafe { zpp.write(zp) };
            0
        }
        Err(e) => e as c_int,
    }
}

/// The body of [`zfs_create`].
///
/// # Safety
/// As [`zfs_create`].
pub(crate) unsafe fn create(
    dzp: *mut Znode,
    name: &CStr,
    va: &mut Vattr,
    xva: Option<&XVattr>,
    cr: *const Cred,
    vsecp: *mut VSecAttr,
    zpp: *mut *mut Znode,
) -> Result<*mut Znode, Errno> {
    let z = rd!(dzp, z_zfsvfs);
    if name_too_long(z, name) {
        return Err(Errno::ENAMETOOLONG);
    }
    if rd!(z, z_use_fuids) == 0 && (!vsecp.is_null() || va.va_mask & AT_XVATTR != 0) {
        return Err(Errno::EINVAL);
    }
    // SAFETY: the caller's contract.
    let _in = unsafe { enter_verify(dzp) }?;
    // SAFETY: entered.
    unsafe { name_check(z, name) }?;
    if xva.is_some() {
        // SAFETY: the caller's contract.
        super::setattr::policy_xvattr(unsafe { &*cr })?;
    }
    if !zpp.is_null() {
        // SAFETY: the caller's contract.
        unsafe { zpp.write(null_mut()) };
    }
    // `secpolicy_vnode_stky_modify` refuses everyone: no new file keeps the sticky bit.
    va.va_mode &= !S_ISVTX;
    // SAFETY: entered; the directory is locked.
    unsafe { dirent_new(dzp, name) }?;
    // SAFETY: as above.
    unsafe { super::acl::zaccess(dzp, ADD_FILE, 0, false, cr) }?;
    if rd!(dzp, z_pflags) & PF_XATTR_FLAG != 0 && va.va_type != VREG {
        return Err(Errno::EINVAL);
    }
    // SAFETY: as above; a list given is readable (the caller's contract).
    let mut ids = unsafe { aclset::ids_create(dzp, &new_file(va, z), cr, vsecp.as_ref()) }?;
    // `S_ISREG` and `S_ISDIR` of the mode as given, which a create's is not (its permissions
    // only) and replay's is.
    let projid = match va.va_mode & S_IFMT {
        S_IFREG | S_IFDIR => inherit_projid(dzp),
        _ => DEFAULT_PROJID,
    };
    // SAFETY: as above.
    if unsafe { aclset::overquota(z, &ids, projid) } {
        return Err(Errno::EDQUOT);
    }
    let acl_bytes = ids.acl.bytes() as u64;
    let fuidp = ids.fuidp;
    let dz = dzp;
    let vap: *const Vattr = va;
    let logvap = xva.map_or(vap.cast_mut(), super::setattr::as_vattr);
    // SAFETY: as above, for each closure's call inside `make`.
    let zp = unsafe {
        make(
            dzp,
            name,
            va,
            &mut ids,
            &|tx| {
                dmu_tx_hold_sa_create(
                    tx,
                    c_int::try_from(acl_bytes + SA_BASE_ATTR_SIZE).unwrap_or(0),
                );
                dmu_tx_hold_zap(tx, rd!(dz, z_id), 1, name.as_ptr());
                dmu_tx_hold_sa(tx, rd!(dz, z_sa_hdl), 0);
                if rd!(z, z_use_sa) == 0 && acl_bytes > aclset::ACE_SPACE as u64 {
                    dmu_tx_hold_write(
                        tx,
                        DMU_NEW_OBJECT,
                        0,
                        c_int::try_from(acl_bytes).unwrap_or(0),
                    );
                }
            },
            &|zp, tx| {
                if let Some(x) = xva {
                    super::setattr::set_new(zp, x, tx);
                }
            },
            &|zp, tx| {
                let txtype = u64::from(
                    zfs_log_create_txtype(Z_FILE, vsecp.cast(), logvap.cast()).cast_unsigned(),
                );
                zfs_log_create(
                    rd!(z, z_log),
                    tx,
                    txtype,
                    dz,
                    zp,
                    name.as_ptr(),
                    vsecp.cast(),
                    fuidp,
                    logvap.cast(),
                );
            },
        )
    }?;
    // SAFETY: entered.
    let e = unsafe { sync_always(z) };
    if e != 0 {
        // SAFETY: the reference `make` gave.
        unsafe { super::znode::zrele(zp) };
        return Err(errno(e));
    }
    Ok(zp)
}

/// What `zfs_acl_ids_create` is told of a file made from `va`.
fn new_file(va: &Vattr, z: *mut Zfsvfs) -> NewFile {
    let made = match va.va_type {
        VREG => Made::Regular,
        VDIR => Made::Directory,
        VLNK => Made::Symlink,
        _ => Made::Other,
    };
    let type_bits = match va.va_type {
        VREG => 0o100_000,
        VDIR => 0o040_000,
        VBLK => 0o060_000,
        VCHR => 0o020_000,
        VLNK => 0o120_000,
        VSOCK => 0o140_000,
        VFIFO => 0o010_000,
        _ => 0,
    };
    NewFile {
        made,
        mode: type_bits | u64::from(va.va_mode),
        uid: va.va_uid,
        gid: va.va_gid,
        gid_given: va.va_mask & AT_GID != 0,
        forced: rd!(z, z_replay) != 0,
        root: false,
    }
}

/// The UTF-8 check of a file system that asks for it (`EILSEQ`).
///
/// # Safety
/// `zfsvfs` is entered.
pub(crate) unsafe fn name_check(zfsvfs: *mut Zfsvfs, name: &CStr) -> Result<(), Errno> {
    // SAFETY: the caller's contract; a C string.
    match unsafe { zfs_abyss_name_valid(zfsvfs, name.as_ptr()) } {
        0 => Ok(()),
        e => Err(errno(e)),
    }
}

/// `zfs_make_xattrdir`: the extended attribute directory of `zp`, made from `vap` (its owner
/// and group taken as given, as `zfs_acl_ids_create` takes an attribute directory's) and
/// recorded in the file's attributes, logged as `TX_MKXATTR`; held, in `*xzpp`. Replay's
/// `TX_MKXATTR` comes here too.
///
/// # Safety
/// The C's contract: `zp` a live znode of an entered file system, its attribute lock held as
/// a writer (or replaying); `vap` and `cr` live; `xzpp` writable.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn zfs_make_xattrdir(
    zp: *mut Znode,
    vap: *mut Vattr,
    xzpp: *mut *mut Znode,
    cr: *mut c_void,
) -> c_int {
    // SAFETY: the caller's contract.
    unsafe { xzpp.write(null_mut()) };
    // SAFETY: the caller's contract.
    match unsafe { make_xattrdir(zp, &*vap, cr.cast()) } {
        Ok(xzp) => {
            // SAFETY: the caller's contract.
            unsafe { xzpp.write(xzp) };
            0
        }
        Err(e) => e as c_int,
    }
}

/// The body of [`zfs_make_xattrdir`].
///
/// # Safety
/// As [`zfs_make_xattrdir`].
pub(crate) unsafe fn make_xattrdir(
    zp: *mut Znode,
    va: &Vattr,
    cr: *const Cred,
) -> Result<*mut Znode, Errno> {
    let z = rd!(zp, z_zfsvfs);
    let f = NewFile {
        forced: true,
        ..new_file(va, z)
    };
    // SAFETY: the caller's contract.
    let mut ids = unsafe { aclset::ids_create(zp, &f, cr, None) }?;
    // SAFETY: entered.
    if unsafe { aclset::overquota(z, &ids, rd!(zp, z_projid)) } {
        return Err(Errno::EDQUOT);
    }
    let acl_bytes = ids.acl.bytes() as u64;
    // SAFETY: the caller's contract, throughout.
    unsafe {
        let tx = dmu_tx_create(rd!(z, z_os));
        dmu_tx_hold_sa_create(
            tx,
            c_int::try_from(acl_bytes + SA_BASE_ATTR_SIZE).unwrap_or(0),
        );
        dmu_tx_hold_sa(tx, rd!(zp, z_sa_hdl), 1);
        dmu_tx_hold_zap(tx, DMU_NEW_OBJECT, 0, core::ptr::null());
        let fuid_dirtied = rd!(z, z_fuid_dirty) != 0;
        if fuid_dirtied {
            zfs_fuid_txhold(z, tx);
        }
        let e = dmu_tx_assign(tx, DMU_TX_WAIT);
        if e != 0 {
            dmu_tx_abort(tx);
            return Err(errno(e));
        }
        let xzp = match mknode(zp, va, tx, &mut ids, IS_XATTR) {
            Ok(xzp) => xzp,
            Err(e) => {
                dmu_tx_commit(tx);
                return Err(e);
            }
        };
        if fuid_dirtied {
            zfs_fuid_sync(z, tx);
        }
        let mut xoid = rd!(xzp, z_id);
        // FreeBSD's `VERIFY0`: the file's attributes were held for this update.
        let e = sa_update(
            rd!(zp, z_sa_hdl),
            *rd!(z, z_attr_table).add(ZPL_XATTR),
            (&raw mut xoid).cast(),
            8,
            tx,
        );
        if e != 0 {
            znode_delete(xzp, tx);
            dmu_tx_commit(tx);
            return Err(errno(e));
        }
        zfs_log_create(
            rd!(z, z_log),
            tx,
            TX_MKXATTR,
            zp,
            xzp,
            c"".as_ptr(),
            null_mut(),
            ids.fuidp,
            (&raw const *va).cast_mut().cast(),
        );
        dmu_tx_commit(tx);
        super::znode::adopt_new(xzp)
    }
}

/// `zfs_mkdir`: a directory named `name` in `dzp`.
///
/// # Safety
/// As [`zfs_create`].
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn zfs_mkdir(
    dzp: *mut Znode,
    name: *const c_char,
    vap: *mut Vattr,
    zpp: *mut *mut Znode,
    cr: *mut c_void,
    _flags: c_int,
    _vsecp: *mut c_void,
    _mnt_ns: *mut c_void,
) -> c_int {
    // SAFETY: the caller's contract: an `xvattr_t` if its mask says so, copied.
    let xva = unsafe { super::setattr::given(vap) };
    // SAFETY: the caller's contract.
    let (name, va) = unsafe { (CStr::from_ptr(name), &*vap) };
    // SAFETY: the caller's contract.
    match unsafe { mkdir(dzp, name, va, xva.as_ref(), cr.cast(), zpp) } {
        Ok(zp) => {
            // SAFETY: the caller's contract.
            unsafe { zpp.write(zp) };
            0
        }
        Err(e) => e as c_int,
    }
}

/// The body of [`zfs_mkdir`].
///
/// # Safety
/// As [`zfs_create`].
pub(crate) unsafe fn mkdir(
    dzp: *mut Znode,
    name: &CStr,
    va: &Vattr,
    xva: Option<&XVattr>,
    cr: *const Cred,
    zpp: *mut *mut Znode,
) -> Result<*mut Znode, Errno> {
    let z = rd!(dzp, z_zfsvfs);
    if name_too_long(z, name) {
        return Err(Errno::ENAMETOOLONG);
    }
    if rd!(z, z_use_fuids) == 0 && va.va_mask & AT_XVATTR != 0 {
        return Err(Errno::EINVAL);
    }
    // SAFETY: the caller's contract.
    let _in = unsafe { enter_verify(dzp) }?;
    if rd!(dzp, z_pflags) & PF_XATTR_FLAG != 0 {
        return Err(Errno::EINVAL);
    }
    // SAFETY: entered.
    unsafe { name_check(z, name) }?;
    if xva.is_some() {
        // SAFETY: the caller's contract.
        super::setattr::policy_xvattr(unsafe { &*cr })?;
    }
    // FreeBSD's `zfs_mkdir` takes no list (`vsecp`): replay's is dropped there too.
    // SAFETY: entered; the directory is locked.
    let mut ids = unsafe { aclset::ids_create(dzp, &new_file(va, z), cr, None) }?;
    if !zpp.is_null() {
        // SAFETY: the caller's contract.
        unsafe { zpp.write(null_mut()) };
    }
    // SAFETY: as above.
    unsafe { dirent_new(dzp, name) }?;
    // SAFETY: as above.
    unsafe { super::acl::zaccess(dzp, ADD_SUBDIRECTORY, 0, false, cr) }?;
    // SAFETY: as above.
    if unsafe { aclset::overquota(z, &ids, inherit_projid(dzp)) } {
        return Err(Errno::EDQUOT);
    }
    let acl_bytes = ids.acl.bytes() as u64;
    let fuidp = ids.fuidp;
    let dz = dzp;
    let vap: *const Vattr = va;
    let logvap = xva.map_or(vap.cast_mut(), super::setattr::as_vattr);
    // SAFETY: as above, for each closure's call inside `make`.
    let zp = unsafe {
        make(
            dzp,
            name,
            va,
            &mut ids,
            &|tx| {
                dmu_tx_hold_zap(tx, rd!(dz, z_id), 1, name.as_ptr());
                dmu_tx_hold_zap(tx, DMU_NEW_OBJECT, 0, core::ptr::null());
                if rd!(z, z_use_sa) == 0 && acl_bytes > aclset::ACE_SPACE as u64 {
                    dmu_tx_hold_write(
                        tx,
                        DMU_NEW_OBJECT,
                        0,
                        c_int::try_from(acl_bytes).unwrap_or(0),
                    );
                }
                dmu_tx_hold_sa_create(
                    tx,
                    c_int::try_from(acl_bytes + SA_BASE_ATTR_SIZE).unwrap_or(0),
                );
            },
            &|zp, tx| {
                if let Some(x) = xva {
                    super::setattr::set_new(zp, x, tx);
                }
            },
            &|zp, tx| {
                let txtype = u64::from(
                    zfs_log_create_txtype(Z_DIR, null_mut(), logvap.cast()).cast_unsigned(),
                );
                zfs_log_create(
                    rd!(z, z_log),
                    tx,
                    txtype,
                    dz,
                    zp,
                    name.as_ptr(),
                    null_mut(),
                    fuidp,
                    logvap.cast(),
                );
            },
        )
    }?;
    // SAFETY: entered.
    let e = unsafe { sync_always(z) };
    if e != 0 {
        // SAFETY: the reference `make` gave.
        unsafe { super::znode::zrele(zp) };
        return Err(errno(e));
    }
    Ok(zp)
}

/// `zfs_symlink`: a symbolic link named `name` in `dzp` to `link`.
///
/// # Safety
/// As [`zfs_create`]; `link` a string.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn zfs_symlink(
    dzp: *mut Znode,
    name: *const c_char,
    vap: *mut Vattr,
    link: *const c_char,
    zpp: *mut *mut Znode,
    cr: *mut c_void,
    _flags: c_int,
    _mnt_ns: *mut c_void,
) -> c_int {
    // SAFETY: the caller's contract.
    let (name, link, va) = unsafe { (CStr::from_ptr(name), CStr::from_ptr(link), &*vap) };
    // SAFETY: the caller's contract.
    match unsafe { symlink(dzp, name, va, link, cr.cast()) } {
        Ok(zp) => {
            // SAFETY: the caller's contract.
            unsafe { zpp.write(zp) };
            0
        }
        Err(e) => e as c_int,
    }
}

/// The body of [`zfs_symlink`].
///
/// # Safety
/// As [`zfs_symlink`].
pub(crate) unsafe fn symlink(
    dzp: *mut Znode,
    name: &CStr,
    va: &Vattr,
    link: &CStr,
    cr: *const Cred,
) -> Result<*mut Znode, Errno> {
    let z = rd!(dzp, z_zfsvfs);
    let len = link.count_bytes();
    if name_too_long(z, name) {
        return Err(Errno::ENAMETOOLONG);
    }
    // SAFETY: the caller's contract.
    let _in = unsafe { enter_verify(dzp) }?;
    // SAFETY: entered.
    unsafe { name_check(z, name) }?;
    if len > MAXPATHLEN {
        return Err(Errno::ENAMETOOLONG);
    }
    // SAFETY: entered; the directory is locked.
    let mut ids = unsafe { aclset::ids_create(dzp, &new_file(va, z), cr, None) }?;
    // SAFETY: as above.
    unsafe { dirent_new(dzp, name) }?;
    // SAFETY: as above.
    unsafe { super::acl::zaccess(dzp, ADD_FILE, 0, false, cr) }?;
    // SAFETY: as above.
    if unsafe { aclset::overquota(z, &ids, DEFAULT_PROJID) } {
        return Err(Errno::EDQUOT);
    }
    let acl_bytes = ids.acl.bytes() as u64;
    let dz = dzp;
    let len64 = len as u64;
    // SAFETY: as above, for each closure's call inside `make`.
    let zp = unsafe {
        make(
            dzp,
            name,
            va,
            &mut ids,
            &|tx| {
                dmu_tx_hold_write(
                    tx,
                    DMU_NEW_OBJECT,
                    0,
                    c_int::try_from(len.max(1)).unwrap_or(0),
                );
                dmu_tx_hold_zap(tx, rd!(dz, z_id), 1, name.as_ptr());
                dmu_tx_hold_sa_create(
                    tx,
                    c_int::try_from(acl_bytes + SA_BASE_ATTR_SIZE + len64).unwrap_or(0),
                );
                dmu_tx_hold_sa(tx, rd!(dz, z_sa_hdl), 0);
                if rd!(z, z_use_sa) == 0 && acl_bytes > aclset::ACE_SPACE as u64 {
                    dmu_tx_hold_write(
                        tx,
                        DMU_NEW_OBJECT,
                        0,
                        c_int::try_from(acl_bytes).unwrap_or(0),
                    );
                }
            },
            &|zp, tx| {
                if rd!(zp, z_is_sa) != 0 {
                    let _ = sa_update(
                        rd!(zp, z_sa_hdl),
                        attr(z, ZPL_SYMLINK),
                        link.as_ptr().cast_mut().cast(),
                        u32::try_from(len).unwrap_or(0),
                        tx,
                    );
                } else {
                    zfs_sa_symlink(
                        zp,
                        link.as_ptr().cast_mut(),
                        c_int::try_from(len).unwrap_or(0),
                        tx,
                    );
                }
                (*zp).z_size = len64;
                let _ = sa_update(
                    rd!(zp, z_sa_hdl),
                    attr(z, ZPL_SIZE),
                    (&raw mut (*zp).z_size).cast(),
                    8,
                    tx,
                );
            },
            &|zp, tx| {
                zfs_log_symlink(
                    rd!(z, z_log),
                    tx,
                    TX_SYMLINK,
                    dz,
                    zp,
                    name.as_ptr(),
                    link.as_ptr(),
                );
            },
        )
    }?;
    // SAFETY: entered.
    let e = unsafe { sync_always(z) };
    if e != 0 {
        // SAFETY: the reference `make` gave.
        unsafe { super::znode::zrele(zp) };
        return Err(errno(e));
    }
    Ok(zp)
}

/// `secpolicy_basic_link`: whether `cr` may link a file it does not own
/// (`security.bsd.hardlink_check_uid`).
fn may_link(cr: &Cred) -> bool {
    !security::knobs::hardlink_check_uid() || cr.priv_check(Priv::VfsLink).is_ok()
}

/// `zfs_link`: `szp` entered in `tdzp` as `name`.
///
/// # Safety
/// The C's contract: live znodes of one entered file system, the directory's vnode locked,
/// `name` a string, `cr` live.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn zfs_link(
    tdzp: *mut Znode,
    szp: *mut Znode,
    name: *const c_char,
    cr: *mut c_void,
    _flags: c_int,
) -> c_int {
    // SAFETY: the caller's contract.
    let name = unsafe { CStr::from_ptr(name) };
    // SAFETY: the caller's contract.
    match unsafe { link(tdzp, szp, name, cr.cast()) } {
        Ok(()) => 0,
        Err(e) => e as c_int,
    }
}

/// The body of [`zfs_link`].
///
/// # Safety
/// As [`zfs_link`].
pub(crate) unsafe fn link(
    tdzp: *mut Znode,
    szp: *mut Znode,
    name: &CStr,
    cr: *const Cred,
) -> Result<(), Errno> {
    let z = rd!(tdzp, z_zfsvfs);
    if name_too_long(z, name) {
        return Err(Errno::ENAMETOOLONG);
    }
    // SAFETY: the caller's contract.
    let _in = unsafe { enter_verify(tdzp) }?;
    if rd!(szp, z_mode) & S_IFMT == S_IFDIR {
        return Err(Errno::EPERM);
    }
    if rd!(szp, z_sa_hdl).is_null() {
        return Err(Errno::EIO);
    }
    let tflags = rd!(tdzp, z_pflags);
    let sflags = rd!(szp, z_pflags);
    if tflags & PF_PROJINHERIT != 0 && rd!(tdzp, z_projid) != rd!(szp, z_projid) {
        return Err(Errno::EXDEV);
    }
    if sflags & (PF_APPENDONLY | PF_IMMUTABLE_FLAG | PF_READONLY_FLAG) != 0 {
        return Err(Errno::EPERM);
    }
    let mut parent = 0u64;
    // SAFETY: entered; the place is 8 bytes.
    let e = unsafe {
        sa_lookup(
            rd!(szp, z_sa_hdl),
            attr(z, ZPL_PARENT),
            (&raw mut parent).cast(),
            8,
        )
    };
    if e != 0 {
        return Err(errno(e));
    }
    if parent == rd!(z, z_shares_dir) {
        return Err(Errno::EPERM);
    }
    // SAFETY: entered.
    unsafe { name_check(z, name) }?;
    if sflags & PF_XATTR_FLAG != tflags & PF_XATTR_FLAG {
        return Err(Errno::EINVAL);
    }
    // SAFETY: the caller's contract.
    let cred = unsafe { &*cr };
    // SAFETY: entered; the credential is live.
    let owner = unsafe { zfs_fuid_map_id(z, rd!(szp, z_uid), cr.cast_mut().cast(), ZFS_OWNER) };
    if owner != cred.uid && !may_link(cred) {
        return Err(Errno::EPERM);
    }
    // SAFETY: entered; the directory is locked.
    unsafe { super::acl::zaccess(tdzp, ADD_FILE, 0, false, cr) }?;
    // SAFETY: as above.
    unsafe { dirent_new(tdzp, name) }?;
    // SAFETY: entered and locked throughout.
    unsafe {
        let tx = dmu_tx_create(rd!(z, z_os));
        dmu_tx_hold_sa(tx, rd!(szp, z_sa_hdl), 0);
        dmu_tx_hold_zap(tx, rd!(tdzp, z_id), 1, name.as_ptr());
        zfs_sa_upgrade_txholds(tx, szp);
        zfs_sa_upgrade_txholds(tx, tdzp);
        let e = dmu_tx_assign(tx, DMU_TX_WAIT);
        if e != 0 {
            dmu_tx_abort(tx);
            return Err(errno(e));
        }
        let result = link_create(tdzp, name, szp, tx, 0);
        if result.is_ok() {
            zfs_log_link(rd!(z, z_log), tx, TX_LINK, tdzp, szp, name.as_ptr());
        }
        dmu_tx_commit(tx);
        result?;
        let e = sync_always(z);
        if e != 0 {
            return Err(errno(e));
        }
    }
    Ok(())
}

/// `ZFS_OWNER` (`zfs_fuid_type_t`).
const ZFS_OWNER: c_int = 0;
