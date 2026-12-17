// SPDX-License-Identifier: BSD-2-Clause
//! Attributes changed (docs/ZFS-Z2.md step 7.5): `zfs_setattr` under its C name and FreeBSD's
//! signature, as `zfs_replay.c` calls it, and as the node operation does
//! (`zfs_freebsd_setattr`, which makes `chflags`' flags the optional attributes); a file's
//! size changed (`zfs_freesp` and what it calls, `zfs_space` for replay); the optional
//! attributes stored (`zfs_xvattr_set`); the extended attribute directory's files given their
//! file's owner (`zfs_setattr_dir`).
//!
//! Behavior reference: sys/contrib/openzfs/module/os/freebsd/zfs/zfs_vnops_os.c
//! (`zfs_setattr`, `zfs_setattr_dir`, `zfs_freebsd_setattr`, `zfs_space`), zfs_znode_os.c
//! (`zfs_freesp`, `zfs_extend`, `zfs_trunc`, `zfs_free_range`, `zfs_xvattr_set`), zfs_acl.c
//! (`zfs_zaccess_unix`), and spl/spl_policy.c (`secpolicy_vnode_setattr`,
//! `secpolicy_setid_clear`, `secpolicy_setid_setsticky_clear`).

use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_void};
use core::ptr::null_mut;

use abi::errno::Errno;
use abi::stat::{
    S_IFDIR, S_IFIFO, S_IFMT, S_IFREG, S_ISGID, S_ISUID, S_ISVTX, SF_APPEND, SF_IMMUTABLE,
    SF_NOUNLINK, UF_ARCHIVE, UF_HIDDEN, UF_NODUMP, UF_OFFLINE, UF_READONLY, UF_REPARSE, UF_SPARSE,
    UF_SYSTEM,
};
use security::{Cred, Priv};

use super::acl::{
    PF_AV_QUARANTINED, PF_IMMUTABLE, PF_NOUNLINK, PF_READONLY, WRITE_ACL, WRITE_ATTRIBUTES,
    WRITE_DATA, WRITE_OWNER, fs_owner, policy_setdac, zaccess,
};
use super::aclset::{
    ACE_SPACE, ACL_RESTRICTED, PF_ACL_TRIVIAL, VERSION_INITIAL, ZPL_VERSION_FUID, chmod_setattr,
    chown_setattr, set_common,
};
use super::dir::{
    AT_ATIME, AT_GID, AT_MODE, AT_MTIME, AT_UID, AT_XVATTR, CONTENT_MODIFIED, CTime, Vattr,
};
use super::dir::{PF_AV_MODIFIED, PF_PROJINHERIT, enter_verify, sync_always};
use super::sys::*;
use super::unlink::{DIRENT_OBJ_MASK, acl_version, external_acl};
use super::zfsvfs::errno;
use super::znode::{pager_purge, pager_setsize, zfs_zget, zrele};

/// `vattr_t`'s mask bits this needs beside [`super::dir`]'s.
const AT_TYPE: u32 = 0x1;
const AT_FSID: u32 = 0x10;
const AT_NODEID: u32 = 0x20;
const AT_NLINK: u32 = 0x40;
const AT_SIZE: u32 = 0x80;
const AT_RDEV: u32 = 0x800;
const AT_BLKSIZE: u32 = 0x1000;
const AT_NBLOCKS: u32 = 0x2000;
const AT_SEQ: u32 = 0x8000;
/// What no one sets (`AT_NOSET`).
const AT_NOSET: u32 =
    AT_NLINK | AT_RDEV | AT_FSID | AT_NODEID | AT_TYPE | AT_BLKSIZE | AT_NBLOCKS | AT_SEQ;
/// `zfs_setattr`'s flag: no look at the list (`ATTR_NOACLCHECK`).
const ATTR_NOACLCHECK: c_int = 0x20;

/// The intent log's record types (`zil.h`).
const TX_SETATTR: c_int = 11;
const TX_TRUNCATE: c_int = 10;
/// `F_FREESP`, `zfs_space`'s one command.
const F_FREESP: c_int = 11;
/// `DMU_OBJECT_END`.
const OBJECT_END: u64 = u64::MAX;
/// `zfs_rangelock_type_t`'s `RL_WRITER`.
const RL_WRITER: c_int = 1;

/// `xvattr_t`'s check and the size of its bitmaps (`XVA_MAGIC`, `XVA_MAPSIZE`).
const XVA_MAGIC: u32 = 0x7876_6174;
const XVA_MAPSIZE: u32 = 3;

/// The optional attributes' request bits (`XAT_*`, all in the bitmaps' first word).
const XAT_CREATETIME: u32 = 0x1;
const XAT_ARCHIVE: u32 = 0x2;
const XAT_SYSTEM: u32 = 0x4;
const XAT_READONLY: u32 = 0x8;
const XAT_HIDDEN: u32 = 0x10;
const XAT_NOUNLINK: u32 = 0x20;
const XAT_IMMUTABLE: u32 = 0x40;
const XAT_APPENDONLY: u32 = 0x80;
const XAT_NODUMP: u32 = 0x100;
const XAT_OPAQUE: u32 = 0x200;
const XAT_AV_QUARANTINED: u32 = 0x400;
const XAT_AV_MODIFIED: u32 = 0x800;
const XAT_AV_SCANSTAMP: u32 = 0x1000;
const XAT_REPARSE: u32 = 0x2000;
const XAT_OFFLINE: u32 = 0x8000;
const XAT_SPARSE: u32 = 0x1_0000;
const XAT_PROJINHERIT: u32 = 0x2_0000;
const XAT_PROJID: u32 = 0x4_0000;

/// The znode flags of the optional attributes (`ZFS_*`, `zfs_znode.h`).
const PF_HIDDEN: u64 = 0x2_0000_0000;
const PF_SYSTEM: u64 = 0x4_0000_0000;
const PF_ARCHIVE: u64 = 0x8_0000_0000;
const PF_APPENDONLY: u64 = 0x40_0000_0000;
const PF_NODUMP: u64 = 0x80_0000_0000;
const PF_OPAQUE: u64 = 0x100_0000_0000;
const PF_REPARSE: u64 = 0x800_0000_0000;
const PF_OFFLINE: u64 = 0x1000_0000_0000;
const PF_SPARSE: u64 = 0x2000_0000_0000;
const PF_PROJID: u64 = 0x8000_0000_0000;

/// `xoptattr_t` (`sys/xvattr.h`; asserted in os_layer.c).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct XoptAttr {
    createtime: CTime,
    archive: u8,
    system: u8,
    readonly: u8,
    hidden: u8,
    nounlink: u8,
    immutable: u8,
    appendonly: u8,
    nodump: u8,
    opaque: u8,
    av_quarantined: u8,
    av_modified: u8,
    av_scanstamp: [u8; 32],
    reparse: u8,
    generation: u64,
    offline: u8,
    sparse: u8,
    projinherit: u8,
    projid: u64,
}

/// `xvattr_t` (`sys/xvattr.h`; asserted in os_layer.c): a `vattr_t` with the optional
/// attributes, which its mask's `AT_XVATTR` says follow.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct XVattr {
    va: Vattr,
    magic: u32,
    mapsize: u32,
    /// `xva_rtnattrmapp`: the returned bitmap's place, which is this structure's own; set by
    /// [`Self::fix`] where it stays.
    rtnp: *mut u32,
    req: [u32; XVA_MAPSIZE as usize],
    rtn: [u32; XVA_MAPSIZE as usize],
    xoa: XoptAttr,
}

const _: () = {
    assert!(core::mem::offset_of!(XoptAttr, archive) == 16);
    assert!(core::mem::offset_of!(XoptAttr, av_scanstamp) == 27);
    assert!(core::mem::offset_of!(XoptAttr, reparse) == 59);
    assert!(core::mem::offset_of!(XoptAttr, generation) == 64);
    assert!(core::mem::offset_of!(XoptAttr, offline) == 72);
    assert!(core::mem::offset_of!(XoptAttr, projid) == 80);
    assert!(size_of::<XoptAttr>() == 88);
    assert!(core::mem::offset_of!(XVattr, magic) == 152);
    assert!(core::mem::offset_of!(XVattr, rtnp) == 160);
    assert!(core::mem::offset_of!(XVattr, req) == 168);
    assert!(core::mem::offset_of!(XVattr, rtn) == 180);
    assert!(core::mem::offset_of!(XVattr, xoa) == 192);
    assert!(size_of::<XVattr>() == 280);
};

impl XVattr {
    /// `xva_init` with `xva_vattr` then given `va` (`zfs_freebsd_setattr`'s order: the mask
    /// is `va`'s).
    fn with(va: Vattr) -> Self {
        Self {
            va,
            magic: XVA_MAGIC,
            mapsize: XVA_MAPSIZE,
            rtnp: null_mut(),
            req: [0; XVA_MAPSIZE as usize],
            rtn: [0; XVA_MAPSIZE as usize],
            xoa: XoptAttr::default(),
        }
    }

    /// The caller's `vattr_t`, an `xvattr_t` if its mask says so, copied: what this changes
    /// of it (the mask, the mode, the requests) the C callers do not read afterwards.
    ///
    /// # Safety
    /// `vap` is a readable `vattr_t`, an `xvattr_t` if its mask has `AT_XVATTR`.
    unsafe fn from_c(vap: *const Vattr) -> Self {
        // SAFETY: the caller's contract.
        unsafe {
            if (*vap).va_mask & AT_XVATTR != 0 {
                vap.cast::<Self>().read()
            } else {
                let mut x = Self::with(vap.read());
                // A plain `vattr_t` has no requests (`XVA_ISSET_REQ`'s magic check).
                x.magic = 0;
                x
            }
        }
    }

    /// The returned bitmap's place made this one's, before the C reads it.
    fn fix(&mut self) {
        self.rtnp = self.rtn.as_mut_ptr();
    }

    /// `XVA_ISSET_REQ`: whether one of `bit` is requested.
    fn isset(&self, bit: u32) -> bool {
        self.va.va_mask & AT_XVATTR != 0
            && self.magic == XVA_MAGIC
            && self.mapsize > 0
            && self.req[0] & bit != 0
    }

    /// `XVA_SET_REQ`.
    fn set(&mut self, bit: u32) {
        self.req[0] |= bit;
    }

    /// `XVA_CLR_REQ`.
    fn clr(&mut self, bit: u32) {
        self.req[0] &= !bit;
    }
}

/// `zfs_setattr`: as [`setattr`], for the C (replay, which passes an `xvattr_t`).
///
/// # Safety
/// The C's contract: `zp` a live znode, `vap` a `vattr_t` (an `xvattr_t` if its mask has
/// `AT_XVATTR`), `cr` live.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_setattr(
    zp: *mut Znode,
    vap: *mut Vattr,
    flags: c_int,
    cr: *const Cred,
    _mnt_ns: *mut c_void,
) -> c_int {
    // SAFETY: the caller's contract.
    let (mut x, cr) = unsafe { (XVattr::from_c(vap), &*cr) };
    // SAFETY: as above.
    match unsafe { setattr(zp, &mut x, flags, cr, false) } {
        Ok(()) => 0,
        Err(e) => e as c_int,
    }
}

/// `zfs_freebsd_setattr`: the VFS's request as a `vattr_t` (`vattr_init_mask`), its flags
/// checked and made the optional attributes they stand for, a birth time the creation time's.
///
/// # Safety
/// `zp` is a live znode, its vnode locked for writing.
pub(crate) unsafe fn vop(zp: *mut Znode, a: &vfs::SetAttr, cr: &Cred) -> Result<(), Errno> {
    let mut va = Vattr::default();
    if let Some(mode) = a.mode {
        va.va_mask |= AT_MODE;
        va.va_mode = mode;
    }
    if let Some(uid) = a.uid {
        va.va_mask |= AT_UID;
        va.va_uid = uid;
    }
    if let Some(gid) = a.gid {
        va.va_mask |= AT_GID;
        va.va_gid = gid;
    }
    if let Some(size) = a.size {
        va.va_mask |= AT_SIZE;
        va.va_size = size;
    }
    if let Some(t) = a.atime {
        va.va_mask |= AT_ATIME;
        va.va_atime = CTime {
            sec: t.tv_sec,
            nsec: t.tv_nsec,
        };
    }
    if let Some(t) = a.mtime {
        va.va_mask |= AT_MTIME;
        va.va_mtime = CTime {
            sec: t.tv_sec,
            nsec: t.tv_nsec,
        };
    }
    if a.flags.is_some() {
        va.va_mask |= AT_XVATTR;
    }
    let mut x = XVattr::with(va);
    let zflags = rd!(zp, z_pflags);
    if let Some(fflags) = a.flags {
        let z = rd!(zp, z_zfsvfs);
        if rd!(z, z_use_fuids) == 0 {
            return Err(Errno::EOPNOTSUPP);
        }
        if fflags & !FLAGS.iter().fold(0, |m, f| m | f.0) != 0 {
            return Err(Errno::EOPNOTSUPP);
        }
        let system = PF_IMMUTABLE | PF_APPENDONLY | PF_NOUNLINK;
        // Unprivileged callers may not toggle the system flags, nor any flag while one is set.
        if fs_owner(cr) || cr.priv_check(Priv::VfsSysflags).is_ok() {
            if zflags & system != 0 {
                cr.securelevel_gt(0)?;
            }
        } else {
            // SAFETY: the caller's contract.
            unsafe { super::acl::access(zp, cr, vfs::acl_nfs4::VADMIN) }?;
            if zflags & system != 0 || fflags & (SF_IMMUTABLE | SF_APPEND | SF_NOUNLINK) != 0 {
                return Err(Errno::EPERM);
            }
        }
        for &(fflag, zflag, xat, field) in FLAGS {
            let on = fflags & fflag != 0;
            if on != (zflags & zflag != 0) {
                x.set(xat);
                *field(&mut x.xoa) = u8::from(on);
            }
        }
    }
    if let Some(t) = a.birthtime {
        x.va.va_mask |= AT_XVATTR;
        x.set(XAT_CREATETIME);
        x.va.va_birthtime = CTime {
            sec: t.tv_sec,
            nsec: t.tv_nsec,
        };
    }
    // SAFETY: the caller's contract.
    unsafe { setattr(zp, &mut x, 0, cr, a.now) }
}

/// The flag of an optional attribute's place.
type Field = fn(&mut XoptAttr) -> &mut u8;

/// `chflags`' flags, the znode's they stand for, and the optional attributes that change
/// them (`zfs_freebsd_setattr`'s `FLAG_CHANGE`s, in its order).
const FLAGS: &[(u32, u64, u32, Field)] = &[
    (SF_IMMUTABLE, PF_IMMUTABLE, XAT_IMMUTABLE, |o| {
        &mut o.immutable
    }),
    (SF_APPEND, PF_APPENDONLY, XAT_APPENDONLY, |o| {
        &mut o.appendonly
    }),
    (SF_NOUNLINK, PF_NOUNLINK, XAT_NOUNLINK, |o| &mut o.nounlink),
    (UF_ARCHIVE, PF_ARCHIVE, XAT_ARCHIVE, |o| &mut o.archive),
    (UF_NODUMP, PF_NODUMP, XAT_NODUMP, |o| &mut o.nodump),
    (UF_READONLY, PF_READONLY, XAT_READONLY, |o| &mut o.readonly),
    (UF_SYSTEM, PF_SYSTEM, XAT_SYSTEM, |o| &mut o.system),
    (UF_HIDDEN, PF_HIDDEN, XAT_HIDDEN, |o| &mut o.hidden),
    (UF_REPARSE, PF_REPARSE, XAT_REPARSE, |o| &mut o.reparse),
    (UF_OFFLINE, PF_OFFLINE, XAT_OFFLINE, |o| &mut o.offline),
    (UF_SPARSE, PF_SPARSE, XAT_SPARSE, |o| &mut o.sparse),
];

/// The optional attributes whose change is only the owner's or a writer of attributes'
/// (`zfs_setattr`'s `ACE_WRITE_ATTRIBUTES` check), and those a request asking for no change
/// carries to the log as asked (its `tmpxvattr`).
const WRITE_ATTRS: u32 = XAT_HIDDEN
    | XAT_READONLY
    | XAT_ARCHIVE
    | XAT_OFFLINE
    | XAT_SPARSE
    | XAT_CREATETIME
    | XAT_SYSTEM;

fn is_dir(zp: *mut Znode) -> bool {
    rd!(zp, z_mode) & S_IFMT == S_IFDIR
}

/// `ZFS_TIME_ENCODE`.
fn encode(t: CTime) -> [u64; 2] {
    [t.sec.cast_unsigned(), t.nsec.cast_unsigned()]
}

/// `secpolicy_setid_clear`: a change of owner clears the set-ID bits, unless the caller may
/// keep them (`PRIV_VFS_RETAINSUGID`).
fn setid_clear(va: &mut Vattr, cr: &Cred) {
    if fs_owner(cr) {
        return;
    }
    if va.va_mode & (S_ISUID | S_ISGID) != 0 && cr.priv_check(Priv::VfsRetainsugid).is_err() {
        va.va_mask |= AT_MODE;
        va.va_mode &= !(S_ISUID | S_ISGID);
    }
}

/// `secpolicy_setid_setsticky_clear`: the sticky bit on a file is `PRIV_VFS_STICKYFILE`'s
/// (`EFTYPE`), set-group-ID outside the file's group `PRIV_VFS_SETGID`'s, set-user-ID on
/// another's file `PRIV_VFS_ADMIN`'s.
fn setid_setsticky_clear(
    dir: bool,
    va: &Vattr,
    ouid: u32,
    ogid: u32,
    cr: &Cred,
) -> Result<(), Errno> {
    if fs_owner(cr) {
        return Ok(());
    }
    if !dir && va.va_mode & S_ISVTX != 0 && cr.priv_check(Priv::VfsStickyfile).is_err() {
        return Err(Errno::EFTYPE);
    }
    // `secpolicy_vnode_setids_setgids`.
    if va.va_mode & S_ISGID != 0 && !cr.in_group(ogid) {
        cr.priv_check(Priv::VfsSetgid)?;
    }
    if va.va_mode & S_ISUID != 0 && ouid != cr.uid {
        cr.priv_check(Priv::VfsAdmin)?;
    }
    Ok(())
}

/// What a file was before the change (`zfs_setattr`'s `oldva`).
struct Old {
    mode: u16,
    uid: u32,
    gid: u32,
}

/// `secpolicy_vnode_setattr`, with `zfs_zaccess_unix` for its write check: what the list did
/// not let the caller change, by ownership and privilege.
///
/// # Safety
/// `zp` is a live znode of an entered file system.
unsafe fn policy_setattr(
    zp: *mut Znode,
    va: &mut Vattr,
    old: &Old,
    utimes_null: bool,
    cr: &Cred,
) -> Result<(), Errno> {
    let mask = va.va_mask;
    // SAFETY: the caller's contract. `VWRITE` as `zfs_unix_to_v4` makes it.
    let writable = || unsafe { zaccess(zp, WRITE_DATA, 0, false, cr) };
    if mask & AT_SIZE != 0 {
        if is_dir(zp) {
            return Err(Errno::EISDIR);
        }
        writable()?;
    }
    if mask & AT_MODE != 0 {
        policy_setdac(cr, old.uid)?;
        setid_setsticky_clear(is_dir(zp), va, old.uid, old.gid, cr)?;
    } else {
        va.va_mode = old.mode;
    }
    if mask & (AT_UID | AT_GID) != 0 {
        policy_setdac(cr, old.uid)?;
        let uid_change = mask & AT_UID != 0 && va.va_uid != old.uid;
        let gid_change = mask & AT_GID != 0 && va.va_gid != old.gid;
        if (uid_change || (gid_change && !cr.in_group(va.va_gid))) && !fs_owner(cr) {
            cr.priv_check(Priv::VfsChown)?;
        }
        if uid_change || gid_change {
            setid_clear(va, cr);
        }
    }
    if mask & (AT_ATIME | AT_MTIME) != 0 {
        let mut r = policy_setdac(cr, old.uid);
        if r.is_err() && utimes_null {
            r = writable();
        }
        r?;
    }
    Ok(())
}

/// `zfs_setattr`: the attributes `x`'s mask names changed, as FreeBSD's: what is refused
/// outright, a size first (`zfs_freesp`), then who may change what (the list, and
/// `secpolicy_vnode_setattr` for what it does not grant), then one transaction for the rest,
/// logged. `utimes_null` is `VA_UTIMES_NULL`: times set to now, which a writer may.
///
/// # Safety
/// `zp` is a live znode, its vnode locked for writing (or the file system replaying).
pub(crate) unsafe fn setattr(
    zp: *mut Znode,
    x: &mut XVattr,
    flags: c_int,
    cr: &Cred,
    utimes_null: bool,
) -> Result<(), Errno> {
    let mut mask = x.va.va_mask;
    if mask == 0 {
        return Ok(());
    }
    if mask & AT_NOSET != 0 {
        return Err(Errno::EINVAL);
    }
    // SAFETY: the caller's contract.
    let _in = unsafe { enter_verify(zp) }?;
    let z = rd!(zp, z_zfsvfs);
    let os = rd!(z, z_os);
    // No identifier is ephemeral (`IS_EPHEMERAL`) on FreeBSD.
    if rd!(z, z_use_fuids) == 0 && mask & AT_XVATTR != 0 {
        return Err(Errno::EINVAL);
    }
    let kind = rd!(zp, z_mode) & S_IFMT;
    if mask & AT_SIZE != 0 && kind == S_IFDIR {
        return Err(Errno::EISDIR);
    }
    if mask & AT_SIZE != 0 && kind != S_IFREG && kind != S_IFIFO {
        return Err(Errno::EINVAL);
    }
    // The requests a request asking for no change keeps for the log (`tmpxvattr`).
    let mut kept = 0u32;
    if rd!(zp, z_pflags) & PF_IMMUTABLE != 0
        && (mask & (AT_SIZE | AT_UID | AT_GID | AT_MTIME | AT_MODE) != 0
            || (mask & AT_XVATTR != 0 && x.isset(XAT_CREATETIME)))
    {
        return Err(Errno::EPERM);
    }
    // `TIMESPEC_OVERFLOW` is never true where `time_t` is 64 bits: no `EOVERFLOW`.
    let mut projid = INVALID_PROJID;
    let mut need_policy = false;
    if mask & AT_XVATTR != 0 {
        // SAFETY: the objset is the mounted file system's.
        let quotas = unsafe { dmu_objset_projectquota_enabled(os) } != 0;
        let reg_or_dir = kind == S_IFREG || kind == S_IFDIR;
        if x.isset(XAT_PROJID) {
            if !quotas || !reg_or_dir {
                return Err(Errno::EOPNOTSUPP);
            }
            projid = x.xoa.projid;
            if projid == INVALID_PROJID {
                return Err(Errno::EINVAL);
            }
            if projid == rd!(zp, z_projid) && rd!(zp, z_pflags) & PF_PROJID != 0 {
                projid = INVALID_PROJID;
            } else {
                need_policy = true;
            }
        }
        if x.isset(XAT_PROJINHERIT)
            && (x.xoa.projinherit != 0) != (rd!(zp, z_pflags) & PF_PROJINHERIT != 0)
            && (!quotas || !reg_or_dir)
        {
            return Err(Errno::EOPNOTSUPP);
        }
    }
    // SAFETY: the file system is entered.
    if unsafe { zfs_is_readonly(z) } != 0 {
        return Err(Errno::EROFS);
    }
    if mask & AT_SIZE != 0 {
        // SAFETY: the caller's contract; entered.
        unsafe { freesp(zp, x.va.va_size, 0, false) }?;
    }
    let skip = flags & ATTR_NOACLCHECK != 0;
    if mask & (AT_ATIME | AT_MTIME) != 0 || (mask & AT_XVATTR != 0 && x.isset(WRITE_ATTRS)) {
        // SAFETY: as above.
        need_policy = unsafe { zaccess(zp, WRITE_ATTRIBUTES, 0, skip, cr) }.is_err();
    }
    let mut trim_mask = 0;
    if mask & (AT_UID | AT_GID) != 0 {
        let idmask = mask & (AT_UID | AT_GID);
        if mask & AT_MODE == 0 {
            x.va.va_mode = rd!(zp, z_mode);
        }
        let take_owner = mask & AT_UID != 0 && x.va.va_uid == cr.uid;
        let take_group = mask & AT_GID != 0
            // SAFETY: as above; the credential is live.
            && unsafe { zfs_groupmember(z, u64::from(x.va.va_gid), cred_ptr(cr)) } != 0;
        let taking = match idmask {
            m if m == AT_UID | AT_GID => take_owner && take_group,
            AT_UID => take_owner,
            _ => take_group,
        };
        // SAFETY: as above.
        if taking && unsafe { zaccess(zp, WRITE_OWNER, 0, skip, cr) }.is_ok() {
            setid_clear(&mut x.va, cr);
            trim_mask = idmask;
        } else {
            need_policy = true;
        }
    }
    let (mut ouid, mut ogid) = (0, 0);
    // SAFETY: as above; the places are writable.
    unsafe { zfs_fuid_map_ids(zp, cred_ptr(cr), &raw mut ouid, &raw mut ogid) };
    let old = Old {
        mode: rd!(zp, z_mode),
        uid: ouid,
        gid: ogid,
    };
    if mask & AT_XVATTR != 0 {
        let pflags = rd!(zp, z_pflags);
        let toggles: [(u32, u8, u64); 6] = [
            (XAT_APPENDONLY, x.xoa.appendonly, PF_APPENDONLY),
            (XAT_PROJINHERIT, x.xoa.projinherit, PF_PROJINHERIT),
            (XAT_NOUNLINK, x.xoa.nounlink, PF_NOUNLINK),
            (XAT_IMMUTABLE, x.xoa.immutable, PF_IMMUTABLE),
            (XAT_NODUMP, x.xoa.nodump, PF_NODUMP),
            (XAT_AV_MODIFIED, x.xoa.av_modified, PF_AV_MODIFIED),
        ];
        for (bit, want, pf) in toggles {
            if x.isset(bit) {
                if (want != 0) != (pflags & pf != 0) {
                    need_policy = true;
                } else {
                    x.clr(bit);
                    kept |= bit;
                }
            }
        }
        if x.isset(XAT_AV_QUARANTINED) {
            let q = x.xoa.av_quarantined != 0;
            if (kind != S_IFREG && q) || q != (pflags & PF_AV_QUARANTINED != 0) {
                need_policy = true;
            } else {
                x.clr(XAT_AV_QUARANTINED);
                kept |= XAT_AV_QUARANTINED;
            }
        }
        if x.isset(XAT_REPARSE) {
            return Err(Errno::EPERM);
        }
        if !need_policy && (x.isset(XAT_AV_SCANSTAMP) || x.isset(XAT_OPAQUE)) {
            need_policy = true;
        }
    }
    if mask & AT_MODE != 0 {
        // SAFETY: as above.
        if unsafe { zaccess(zp, WRITE_ACL, 0, skip, cr) }.is_ok() {
            setid_setsticky_clear(kind == S_IFDIR, &x.va, old.uid, old.gid, cr)?;
            trim_mask |= AT_MODE;
        } else {
            need_policy = true;
        }
    }
    if need_policy {
        let (saved_mask, saved_mode) = (x.va.va_mask, x.va.va_mode);
        x.va.va_mask &= !trim_mask;
        // SAFETY: as above.
        unsafe { policy_setattr(zp, &mut x.va, &old, utimes_null, cr) }?;
        if trim_mask != 0 {
            x.va.va_mask |= saved_mask;
            if trim_mask & AT_MODE != 0 {
                x.va.va_mode = saved_mode;
            }
        }
    }
    mask = x.va.va_mask;
    let mut attrzp: *mut Znode = null_mut();
    let (mut new_uid, mut new_gid) = (0u64, 0u64);
    let handle_eadir = mask & (AT_UID | AT_GID) != 0 || projid != INVALID_PROJID;
    if handle_eadir {
        let mut xattr_obj = 0u64;
        // SAFETY: as above; the place is the attribute's size.
        let e = unsafe {
            sa_lookup(
                rd!(zp, z_sa_hdl),
                attr(z, ZPL_XATTR),
                (&raw mut xattr_obj).cast(),
                8,
            )
        };
        if e == 0 && xattr_obj != 0 {
            // FreeBSD locks the directory's vnode too; nothing else reaches it without its
            // file's, which the caller holds.
            // SAFETY: as above.
            let e = unsafe { zfs_zget(z, xattr_obj, &raw mut attrzp) };
            if e != 0 {
                return Err(errno(e));
            }
        }
        // An identifier is its own FUID on FreeBSD (`zfs_fuid_create`).
        let over = |used: u64, id: u64| {
            // SAFETY: as above.
            (unsafe { zfs_id_overquota(z, used, id) }) != 0
        };
        let refused = (mask & AT_UID != 0 && {
            new_uid = u64::from(x.va.va_uid);
            new_uid != rd!(zp, z_uid) && over(DMU_USERUSED_OBJECT, new_uid)
        }) || (mask & AT_GID != 0 && {
            new_gid = u64::from(x.va.va_gid);
            new_gid != rd!(zp, z_gid) && over(DMU_GROUPUSED_OBJECT, new_gid)
        }) || (projid != INVALID_PROJID && over(DMU_PROJECTUSED_OBJECT, projid));
        if refused {
            if !attrzp.is_null() {
                // SAFETY: held above.
                unsafe { zrele(attrzp) };
            }
            return Err(Errno::EDQUOT);
        }
    }
    // SAFETY: as above, for the transaction's calls to its end; `attrzp` is held.
    let mut result = unsafe { changed(zp, attrzp, x, mask, projid, new_uid, new_gid, kept) };
    if !attrzp.is_null() {
        // The attribute directory's files follow when its file's update was stored.
        if result == Ok(true) && handle_eadir {
            // SAFETY: held, and committed with its file.
            result = unsafe { setattr_dir(attrzp) }.map(|()| true);
        }
        // SAFETY: held above.
        unsafe { zrele(attrzp) };
    }
    result?;
    // SAFETY: entered.
    match unsafe { sync_always(z) } {
        0 => Ok(()),
        e => Err(errno(e)),
    }
}

/// The credential as the C takes it.
fn cred_ptr(cr: &Cred) -> *mut c_void {
    core::ptr::from_ref(cr).cast_mut().cast()
}

/// `zfs_setattr` from its transaction on: the holds, the changes in core and stored, the
/// list made again for a new mode or owner, the log record; the attribute directory's
/// ownership with its file's. `Ok` once committed, with whether the file's update was stored
/// (FreeBSD returns success either way, its error only stopping `zfs_setattr_dir`).
///
/// # Safety
/// As [`setattr`], entered, past every check; `attrzp` null or held.
#[allow(
    clippy::too_many_arguments,
    reason = "`zfs_setattr`'s state, past its checks"
)]
#[allow(clippy::too_many_lines, reason = "one transaction, as FreeBSD's")]
unsafe fn changed(
    zp: *mut Znode,
    attrzp: *mut Znode,
    x: &mut XVattr,
    mask: u32,
    mut projid: u64,
    mut new_uid: u64,
    mut new_gid: u64,
    kept: u32,
) -> Result<bool, Errno> {
    let z = rd!(zp, z_zfsvfs);
    let os = rd!(z, z_os);
    let hdl = rd!(zp, z_sa_hdl);
    let mut new_mode = 0u64;
    let mut acl = None;
    if mask & (AT_UID | AT_GID) != 0 {
        // The lists `chown_setattr` reads, read now, before the transaction: FreeBSD asserts
        // that read succeeds after it (the lists are kept from the access checks).
        for z in [zp, attrzp] {
            if !z.is_null() {
                // SAFETY: the caller's contract; `attrzp` is held.
                unsafe { super::acl::read_list(z) }?;
            }
        }
    }
    // SAFETY: the caller's contract.
    let tx = unsafe { dmu_tx_create(os) };
    let abort = |e: Errno| -> Result<bool, Errno> {
        // SAFETY: not assigned, or assigned and not committed: given up.
        unsafe { dmu_tx_abort(tx) };
        Err(e)
    };
    if mask & AT_MODE != 0 {
        let pmode = u64::from(rd!(zp, z_mode));
        new_mode = (pmode & u64::from(S_IFMT)) | (u64::from(x.va.va_mode) & !u64::from(S_IFMT));
        if rd!(z, z_acl_mode) == ACL_RESTRICTED && rd!(zp, z_pflags) & PF_ACL_TRIVIAL == 0 {
            return abort(Errno::EPERM);
        }
        // SAFETY: the caller's contract.
        let a = match unsafe { chmod_setattr(zp, new_mode) } {
            Ok(a) => a,
            Err(e) => return abort(e),
        };
        let bytes = a.bytes();
        let len = c_int::try_from(bytes).unwrap_or(c_int::MAX);
        if rd!(zp, z_is_sa) == 0 {
            // SAFETY: as above.
            let acl_obj = unsafe { external_acl(zp) };
            // SAFETY: as above, for the holds.
            unsafe {
                if acl_obj != 0 {
                    if rd!(z, z_version) >= ZPL_VERSION_FUID && acl_version(zp) == VERSION_INITIAL {
                        dmu_tx_hold_free(tx, acl_obj, 0, OBJECT_END);
                        dmu_tx_hold_write(tx, DMU_NEW_OBJECT, 0, len);
                    } else {
                        dmu_tx_hold_write(tx, acl_obj, 0, len);
                    }
                } else if bytes > ACE_SPACE {
                    dmu_tx_hold_write(tx, DMU_NEW_OBJECT, 0, len);
                }
            }
        }
        // SAFETY: as above.
        unsafe { dmu_tx_hold_sa(tx, hdl, 1) };
        acl = Some(a);
    } else {
        let grow = (mask & AT_XVATTR != 0 && x.isset(XAT_AV_SCANSTAMP))
            || (projid != INVALID_PROJID && rd!(zp, z_pflags) & PF_PROJID == 0);
        // SAFETY: as above.
        unsafe { dmu_tx_hold_sa(tx, hdl, Bool::from(grow)) };
    }
    if !attrzp.is_null() {
        // SAFETY: held by the caller.
        unsafe { dmu_tx_hold_sa(tx, rd!(attrzp, z_sa_hdl), 0) };
    }
    let fuid_dirtied = rd!(z, z_fuid_dirty) != 0;
    // SAFETY: as above.
    unsafe {
        if fuid_dirtied {
            zfs_fuid_txhold(z, tx);
        }
        zfs_sa_upgrade_txholds(tx, zp);
    }
    // SAFETY: as above.
    let e = unsafe { dmu_tx_assign(tx, DMU_TX_WAIT) };
    if e != 0 {
        return abort(errno(e));
    }
    if projid != INVALID_PROJID && rd!(zp, z_pflags) & PF_PROJID == 0 {
        let mut e = 0;
        // SAFETY: assigned; the handles are the held znodes'.
        unsafe {
            if !attrzp.is_null() {
                e = sa_add_projid(rd!(attrzp, z_sa_hdl), tx, projid);
            }
            if e == 0 {
                e = sa_add_projid(hdl, tx, projid);
            }
            // The access list `sa_add_projid` read, kept for its call.
            if !attrzp.is_null() {
                zfs_abyss_acl_cached_free(attrzp);
            }
            zfs_abyss_acl_cached_free(zp);
        }
        if e == Errno::EEXIST as c_int {
            // Added meanwhile: set with the rest below.
        } else if e != 0 {
            return abort(errno(e));
        } else {
            projid = INVALID_PROJID;
        }
    }
    let mut mtime = [0u64; 2];
    let mut ctime = [0u64; 2];
    // The places the updates read live to the commit: these locals, and the znodes' own.
    // SAFETY: the znodes are live and the writer's.
    let at = |zp: *mut Znode| unsafe {
        (
            (&raw mut (*zp).z_pflags).cast::<c_void>(),
            (&raw mut (*zp).z_projid).cast::<c_void>(),
            (&raw mut (*zp).z_atime).cast::<c_void>(),
        )
    };
    let mut bulk: Vec<Bulk> = Vec::with_capacity(7);
    let mut xbulk: Vec<Bulk> = Vec::with_capacity(7);
    bulk.push(Bulk::of(z, ZPL_FLAGS, at(zp).0, 8));
    if !attrzp.is_null() {
        xbulk.push(Bulk::of(z, ZPL_FLAGS, at(attrzp).0, 8));
        if projid != INVALID_PROJID {
            // SAFETY: held by the caller.
            unsafe { (*attrzp).z_projid = projid };
            xbulk.push(Bulk::of(z, ZPL_PROJID, at(attrzp).1, 8));
        }
    }
    if mask & (AT_UID | AT_GID) != 0 {
        if mask & AT_UID != 0 {
            bulk.push(Bulk::of(z, ZPL_UID, (&raw mut new_uid).cast(), 8));
            // SAFETY: the znodes are the writer's.
            unsafe { (*zp).z_uid = new_uid };
            if !attrzp.is_null() {
                xbulk.push(Bulk::of(z, ZPL_UID, (&raw mut new_uid).cast(), 8));
                // SAFETY: as above.
                unsafe { (*attrzp).z_uid = new_uid };
            }
        }
        if mask & AT_GID != 0 {
            bulk.push(Bulk::of(z, ZPL_GID, (&raw mut new_gid).cast(), 8));
            // SAFETY: as above.
            unsafe { (*zp).z_gid = new_gid };
            if !attrzp.is_null() {
                xbulk.push(Bulk::of(z, ZPL_GID, (&raw mut new_gid).cast(), 8));
                // SAFETY: as above.
                unsafe { (*attrzp).z_gid = new_gid };
            }
        }
        if mask & AT_MODE == 0 {
            // The mode stored is the one before the list's new owner moves it, as FreeBSD's.
            bulk.push(Bulk::of(z, ZPL_MODE, (&raw mut new_mode).cast(), 8));
            new_mode = u64::from(rd!(zp, z_mode));
        }
        // FreeBSD asserts these succeed: the lists were read before, so they are kept.
        // SAFETY: the znodes are the writer's.
        let _ = unsafe { chown_setattr(zp) };
        if !attrzp.is_null() {
            // SAFETY: as above.
            let _ = unsafe { chown_setattr(attrzp) };
        }
    }
    if let Some(a) = acl.as_mut() {
        bulk.push(Bulk::of(z, ZPL_MODE, (&raw mut new_mode).cast(), 8));
        #[allow(
            clippy::cast_possible_truncation,
            reason = "a mode, as the C's `mode_t`"
        )]
        // SAFETY: as above.
        unsafe {
            (*zp).z_mode = new_mode as u16;
        }
        // FreeBSD asserts it succeeds; it replaces the kept list (`z_acl_cached`).
        // SAFETY: assigned; the znode is the writer's.
        let _ = unsafe { set_common(zp, a, tx) };
    }
    if mask & AT_ATIME != 0 {
        // SAFETY: as above.
        unsafe { (*zp).z_atime = encode(x.va.va_atime) };
        bulk.push(Bulk::of(z, ZPL_ATIME, at(zp).2, 16));
    }
    if mask & AT_MTIME != 0 {
        mtime = encode(x.va.va_mtime);
        bulk.push(Bulk::of(z, ZPL_MTIME, (&raw mut mtime).cast(), 16));
    }
    if projid != INVALID_PROJID {
        // SAFETY: as above.
        unsafe { (*zp).z_projid = projid };
        bulk.push(Bulk::of(z, ZPL_PROJID, at(zp).1, 8));
    }
    // SAFETY: as above, for the times set up and the record.
    unsafe {
        if mask & AT_SIZE != 0 && mask & AT_MTIME == 0 {
            bulk.push(Bulk::of(z, ZPL_MTIME, (&raw mut mtime).cast(), 16));
            bulk.push(Bulk::of(z, ZPL_CTIME, (&raw mut ctime).cast(), 16));
            zfs_tstamp_update_setup(
                zp,
                CONTENT_MODIFIED,
                (&raw mut mtime).cast(),
                (&raw mut ctime).cast(),
            );
        } else if mask != 0 {
            bulk.push(Bulk::of(z, ZPL_CTIME, (&raw mut ctime).cast(), 16));
            zfs_tstamp_update_setup(
                zp,
                STATE_CHANGED,
                (&raw mut mtime).cast(),
                (&raw mut ctime).cast(),
            );
            if !attrzp.is_null() {
                xbulk.push(Bulk::of(z, ZPL_CTIME, (&raw mut ctime).cast(), 16));
                zfs_tstamp_update_setup(
                    attrzp,
                    STATE_CHANGED,
                    (&raw mut mtime).cast(),
                    (&raw mut ctime).cast(),
                );
            }
        }
        if mask & AT_XVATTR != 0 {
            if x.isset(XAT_CREATETIME) {
                x.xoa.createtime = x.va.va_birthtime;
            }
            x.req[0] |= kept;
            x.fix();
            xvattr_set(zp, x, tx);
        }
        if fuid_dirtied {
            zfs_fuid_sync(z, tx);
        }
        if mask != 0 {
            x.fix();
            zfs_log_setattr(
                rd!(z, z_log),
                tx,
                TX_SETATTR,
                zp,
                (&raw mut *x).cast(),
                mask,
                null_mut(),
            );
        }
        // FreeBSD asserts the attribute directory's update succeeds.
        if !attrzp.is_null() {
            let _ = sa_bulk_update(
                rd!(attrzp, z_sa_hdl),
                xbulk.as_mut_ptr(),
                c_int::try_from(xbulk.len()).unwrap_or(0),
                tx,
            );
        }
        let e = sa_bulk_update(
            hdl,
            bulk.as_mut_ptr(),
            c_int::try_from(bulk.len()).unwrap_or(0),
            tx,
        );
        dmu_tx_commit(tx);
        Ok(e == 0)
    }
}

/// `zfs_xvattr_set`: the optional attributes requested stored, each as asked
/// (`ZFS_ATTR_SET`), and marked returned.
///
/// # Safety
/// `zp` is a live znode, the writer's, in the assigned `tx`; `x` is fixed.
unsafe fn xvattr_set(zp: *mut Znode, x: &mut XVattr, tx: *mut Tx) {
    let z = rd!(zp, z_zfsvfs);
    let hdl = rd!(zp, z_sa_hdl);
    if x.isset(XAT_CREATETIME) {
        let mut times = encode(x.xoa.createtime);
        // SAFETY: the caller's contract; FreeBSD ignores the result.
        let _ = unsafe { sa_update(hdl, attr(z, ZPL_CRTIME), (&raw mut times).cast(), 16, tx) };
        x.rtn[0] |= XAT_CREATETIME;
    }
    let o = x.xoa;
    let set: [(u32, u8, u64); 15] = [
        (XAT_READONLY, o.readonly, PF_READONLY),
        (XAT_HIDDEN, o.hidden, PF_HIDDEN),
        (XAT_SYSTEM, o.system, PF_SYSTEM),
        (XAT_ARCHIVE, o.archive, PF_ARCHIVE),
        (XAT_IMMUTABLE, o.immutable, PF_IMMUTABLE),
        (XAT_NOUNLINK, o.nounlink, PF_NOUNLINK),
        (XAT_APPENDONLY, o.appendonly, PF_APPENDONLY),
        (XAT_NODUMP, o.nodump, PF_NODUMP),
        (XAT_OPAQUE, o.opaque, PF_OPAQUE),
        (XAT_AV_QUARANTINED, o.av_quarantined, PF_AV_QUARANTINED),
        (XAT_AV_MODIFIED, o.av_modified, PF_AV_MODIFIED),
        (XAT_REPARSE, o.reparse, PF_REPARSE),
        (XAT_OFFLINE, o.offline, PF_OFFLINE),
        (XAT_SPARSE, o.sparse, PF_SPARSE),
        (XAT_PROJINHERIT, o.projinherit, PF_PROJINHERIT),
    ];
    for (bit, value, pf) in set {
        if bit == XAT_REPARSE && x.isset(XAT_AV_SCANSTAMP) {
            // FreeBSD's order: the scan stamp before the reparse point.
            // SAFETY: the caller's contract; `x` is an `xvattr_t`.
            unsafe { zfs_sa_set_scanstamp(zp, (&raw mut *x).cast(), tx) };
            x.rtn[0] |= XAT_AV_SCANSTAMP;
        }
        if !x.isset(bit) {
            continue;
        }
        let mut pflags = rd!(zp, z_pflags);
        if value != 0 {
            pflags |= pf;
        } else {
            pflags &= !pf;
        }
        // SAFETY: the caller's contract. FreeBSD verifies the update; it cannot fail for an
        // attribute the handle has.
        unsafe {
            (*zp).z_pflags = pflags;
            let _ = sa_update(
                hdl,
                attr(z, ZPL_FLAGS),
                (&raw mut (*zp).z_pflags).cast(),
                8,
                tx,
            );
        }
        x.rtn[0] |= bit;
    }
}

/// `zfs_setattr_dir`: each file of an attribute directory given the directory's owner,
/// group and project, one transaction each.
///
/// # Safety
/// `dzp` is a held attribute directory's znode of an entered file system.
unsafe fn setattr_dir(dzp: *mut Znode) -> Result<(), Errno> {
    /// One entry: its file brought to the directory's ownership.
    unsafe extern "C" fn each(arg: *mut c_void, _name: *const c_char, value: u64) {
        // SAFETY: `setattr_dir`'s walk, for this call only.
        let w = unsafe { &mut *arg.cast::<Walk>() };
        if w.error != 0 {
            return;
        }
        let dzp = w.dzp;
        let z = rd!(dzp, z_zfsvfs);
        let mut zp = null_mut();
        // SAFETY: the directory's file system is entered, as the caller has it.
        match unsafe { zfs_zget(z, value & DIRENT_OBJ_MASK, &raw mut zp) } {
            0 => {}
            // Gone meanwhile: the next.
            e if e == Errno::ENOENT as c_int => return,
            e => {
                w.error = e;
                return;
            }
        }
        // SAFETY: `zp` is held here, `dzp` by the caller.
        w.error = unsafe { owner_to(dzp, zp) };
        // SAFETY: held above.
        unsafe { zrele(zp) };
    }
    let mut w = Walk { dzp, error: 0 };
    let z = rd!(dzp, z_zfsvfs);
    // SAFETY: the caller's contract; `each` gets `w` for this call only.
    let e =
        unsafe { zfs_abyss_zap_each(rd!(z, z_os), rd!(dzp, z_id), each, (&raw mut w).cast(), 1) };
    let e = if w.error != 0 { w.error } else { e };
    if e == 0 || e == Errno::ENOENT as c_int {
        Ok(())
    } else {
        Err(errno(e))
    }
}

/// What [`setattr_dir`]'s walk keeps.
struct Walk {
    dzp: *mut Znode,
    error: c_int,
}

/// One file of an attribute directory given the directory's owner, group and project
/// (`zfs_setattr_dir`'s loop body); the error, or 0.
///
/// # Safety
/// Both znodes are held, of an entered file system.
unsafe fn owner_to(dzp: *mut Znode, zp: *mut Znode) -> c_int {
    let z = rd!(dzp, z_zfsvfs);
    if rd!(zp, z_uid) == rd!(dzp, z_uid)
        && rd!(zp, z_gid) == rd!(dzp, z_gid)
        && rd!(zp, z_projid) == rd!(dzp, z_projid)
    {
        return 0;
    }
    // A project identifier added to a file that has none is refused, as in `changed`.
    if rd!(zp, z_projid) != rd!(dzp, z_projid) && rd!(zp, z_pflags) & PF_PROJID == 0 {
        return Errno::EOPNOTSUPP as c_int;
    }
    let hdl = rd!(zp, z_sa_hdl);
    // SAFETY: the caller's contract.
    unsafe {
        let tx = dmu_tx_create(rd!(z, z_os));
        dmu_tx_hold_sa(tx, hdl, Bool::from(rd!(zp, z_pflags) & PF_PROJID == 0));
        let e = dmu_tx_assign(tx, DMU_TX_WAIT);
        if e != 0 {
            dmu_tx_abort(tx);
            return e;
        }
        let mut bulk: Vec<Bulk> = Vec::with_capacity(4);
        mutex_enter(&raw mut (*dzp).z_lock);
        // Read under the directory's lock, and live to the update.
        let (uid, gid) = (rd!(dzp, z_uid), rd!(dzp, z_gid));
        if rd!(zp, z_uid) != uid {
            bulk.push(Bulk::of(z, ZPL_UID, (&raw const uid).cast_mut().cast(), 8));
            (*zp).z_uid = uid;
        }
        if rd!(zp, z_gid) != gid {
            bulk.push(Bulk::of(z, ZPL_GID, (&raw const gid).cast_mut().cast(), 8));
            (*zp).z_gid = gid;
        }
        let mut projid = rd!(dzp, z_projid);
        let mut e = 0;
        if rd!(zp, z_projid) != projid {
            if rd!(zp, z_pflags) & PF_PROJID == 0 {
                e = sa_add_projid(hdl, tx, projid);
                if e == Errno::EEXIST as c_int {
                    e = 0;
                } else if e == 0 {
                    projid = INVALID_PROJID;
                }
            }
            if e == 0 && projid != INVALID_PROJID {
                (*zp).z_projid = projid;
                bulk.push(Bulk::of(z, ZPL_PROJID, (&raw mut (*zp).z_projid).cast(), 8));
            }
        }
        mutex_exit(&raw mut (*dzp).z_lock);
        if !bulk.is_empty() {
            e = sa_bulk_update(
                hdl,
                bulk.as_mut_ptr(),
                c_int::try_from(bulk.len()).unwrap_or(0),
                tx,
            );
            dmu_tx_commit(tx);
        } else if projid == INVALID_PROJID {
            dmu_tx_commit(tx);
        } else {
            dmu_tx_abort(tx);
        }
        if e == Errno::ENOENT as c_int { 0 } else { e }
    }
}

/// The optional attributes a create's caller gave with `vap` (`AT_XVATTR`, replay's), copied.
///
/// # Safety
/// `vap` is a readable `vattr_t`, an `xvattr_t` if its mask has `AT_XVATTR`.
pub(crate) unsafe fn given(vap: *const Vattr) -> Option<XVattr> {
    // SAFETY: the caller's contract.
    unsafe { ((*vap).va_mask & AT_XVATTR != 0).then(|| XVattr::from_c(vap)) }
}

/// `secpolicy_xvattr`: whether `cr` may give a new file optional attributes.
pub(crate) fn policy_xvattr(cr: &Cred) -> Result<(), Errno> {
    if fs_owner(cr) {
        Ok(())
    } else {
        cr.priv_check(Priv::VfsSysflags)
    }
}

/// `zfs_mknode`'s `zfs_xvattr_set` of a new file's optional attributes; what it returns of
/// them goes to a copy, which no caller reads.
///
/// # Safety
/// `zp` is the new file's znode, `tx` assigned.
pub(crate) unsafe fn set_new(zp: *mut Znode, x: &XVattr, tx: *mut Tx) {
    let mut x = *x;
    x.fix();
    // SAFETY: the caller's contract.
    unsafe { xvattr_set(zp, &mut x, tx) };
}

/// The `vattr_t` the intent log reads of `x`: the copy's own, with its optional attributes.
pub(crate) fn as_vattr(x: &XVattr) -> *mut Vattr {
    core::ptr::from_ref(x).cast_mut().cast()
}

/// `zfs_space`: `F_FREESP` of the range `bfp` names (`l_len` 0: to the end), logged; for
/// replay's truncate records.
///
/// # Safety
/// The C's contract: `zp` a live znode, `bfp` a `struct flock`, `cr` live.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_space(
    zp: *mut Znode,
    cmd: c_int,
    bfp: *const Flock,
    _flag: c_int,
    _offset: i64,
    cr: *const Cred,
) -> c_int {
    // SAFETY: the caller's contract.
    let r = (|| unsafe {
        let _in = enter_verify(zp)?;
        if cmd != F_FREESP {
            return Err(Errno::EINVAL);
        }
        if zfs_is_readonly(rd!(zp, z_zfsvfs)) != 0 {
            return Err(Errno::EROFS);
        }
        let (start, len) = ((*bfp).l_start, (*bfp).l_len);
        if len < 0 {
            return Err(Errno::EINVAL);
        }
        zaccess(zp, WRITE_DATA, 0, false, cr)?;
        freesp(zp, start.cast_unsigned(), len.cast_unsigned(), true)
    })();
    match r {
        Ok(()) => 0,
        Err(e) => e as c_int,
    }
}

/// `struct flock`'s range (`force.h`; asserted in os_layer.c).
#[repr(C)]
pub(crate) struct Flock {
    l_start: i64,
    l_len: i64,
}

/// `zfs_freesp`: the file's bytes from `off` freed, `len` of them (0: to its end, which moves
/// there), or the file grown to `off + len` if it ends before `off`; with `log`, the change
/// and modification times set and a truncate record logged.
///
/// # Safety
/// `zp` is a live regular file's (or a FIFO's) znode of an entered file system, the writer's.
pub(crate) unsafe fn freesp(zp: *mut Znode, off: u64, len: u64, log: bool) -> Result<(), Errno> {
    let z = rd!(zp, z_zfsvfs);
    let mut mode = 0u64;
    // SAFETY: the caller's contract; the place is the attribute's size.
    let e = unsafe {
        sa_lookup(
            rd!(zp, z_sa_hdl),
            attr(z, ZPL_MODE),
            (&raw mut mode).cast(),
            8,
        )
    };
    if e != 0 {
        return Err(errno(e));
    }
    let end = off.wrapping_add(len);
    // SAFETY: the caller's contract, for each.
    unsafe {
        if off > rd!(zp, z_size) {
            extend(zp, end)?;
        } else if len == 0 {
            trunc(zp, off)?;
        } else {
            free_range(zp, off, len)?;
            if end > rd!(zp, z_size) {
                extend(zp, end)?;
            }
        }
    }
    if !log {
        return Ok(());
    }
    // SAFETY: the caller's contract, for the transaction.
    unsafe {
        let tx = dmu_tx_create(rd!(z, z_os));
        dmu_tx_hold_sa(tx, rd!(zp, z_sa_hdl), 0);
        zfs_sa_upgrade_txholds(tx, zp);
        let e = dmu_tx_assign(tx, DMU_TX_WAIT);
        if e != 0 {
            dmu_tx_abort(tx);
            return Err(errno(e));
        }
        let (mut mtime, mut ctime) = ([0u64; 2], [0u64; 2]);
        let mut bulk = [
            Bulk::of(z, ZPL_MTIME, (&raw mut mtime).cast(), 16),
            Bulk::of(z, ZPL_CTIME, (&raw mut ctime).cast(), 16),
            Bulk::of(z, ZPL_FLAGS, (&raw mut (*zp).z_pflags).cast(), 8),
        ];
        zfs_tstamp_update_setup(
            zp,
            CONTENT_MODIFIED,
            (&raw mut mtime).cast(),
            (&raw mut ctime).cast(),
        );
        // FreeBSD asserts it succeeds.
        let _ = sa_bulk_update(rd!(zp, z_sa_hdl), bulk.as_mut_ptr(), 3, tx);
        zfs_log_truncate(rd!(z, z_log), tx, TX_TRUNCATE, zp, off, len);
        dmu_tx_commit(tx);
    }
    Ok(())
}

/// The whole file's range locked for writing until dropped (`zfs_rangelock_enter`), or `off`
/// for `len`.
struct Ranged(*mut LockedRange);

impl Ranged {
    /// # Safety
    /// `zp` is a live znode.
    unsafe fn enter(zp: *mut Znode, off: u64, len: u64) -> Self {
        // SAFETY: the caller's contract.
        Self(unsafe { zfs_rangelock_enter(&raw mut (*zp).z_rangelock, off, len, RL_WRITER) })
    }
}

impl Drop for Ranged {
    fn drop(&mut self) {
        // SAFETY: entered by `enter`, exited once.
        unsafe { zfs_rangelock_exit(self.0) };
    }
}

/// `highbit64`: the highest bit set, counted from 1; 0 for none.
fn highbit64(v: u64) -> u32 {
    64 - v.leading_zeros()
}

/// `zfs_extend`: the file grown to `end`, its one block grown with it if it may; the pager's
/// size after.
///
/// # Safety
/// As [`freesp`].
unsafe fn extend(zp: *mut Znode, end: u64) -> Result<(), Errno> {
    let z = rd!(zp, z_zfsvfs);
    // SAFETY: the caller's contract.
    let lr = unsafe { Ranged::enter(zp, 0, u64::MAX) };
    if end <= rd!(zp, z_size) {
        return Ok(());
    }
    let blksz = u64::from(rd!(zp, z_blksz));
    let max = rd!(z, z_max_blksz);
    // SAFETY: the caller's contract, for the transaction.
    unsafe {
        let tx = dmu_tx_create(rd!(z, z_os));
        dmu_tx_hold_sa(tx, rd!(zp, z_sa_hdl), 0);
        zfs_sa_upgrade_txholds(tx, zp);
        let newblksz = if end > blksz && (!blksz.is_power_of_two() || blksz < max) {
            let n = if blksz > max {
                end.min(1u64.checked_shl(highbit64(blksz)).unwrap_or(u64::MAX))
            } else {
                end.min(max)
            };
            dmu_tx_hold_write(
                tx,
                rd!(zp, z_id),
                0,
                c_int::try_from(n).unwrap_or(c_int::MAX),
            );
            n
        } else {
            0
        };
        let e = dmu_tx_assign(tx, DMU_TX_WAIT);
        if e != 0 {
            dmu_tx_abort(tx);
            return Err(errno(e));
        }
        if newblksz != 0 {
            zfs_grow_blocksize(zp, newblksz, tx);
        }
        (*zp).z_size = end;
        // FreeBSD verifies it.
        let _ = sa_update(
            rd!(zp, z_sa_hdl),
            attr(z, ZPL_SIZE),
            (&raw mut (*zp).z_size).cast(),
            8,
            tx,
        );
        pager_setsize(zp, end);
        drop(lr);
        dmu_tx_commit(tx);
    }
    Ok(())
}

/// `zfs_free_range`: the file's bytes `[off, off + len)` freed, as far as it goes; the pages
/// over them purged (`vnode_pager_purge_range`).
///
/// # Safety
/// As [`freesp`].
unsafe fn free_range(zp: *mut Znode, off: u64, len: u64) -> Result<(), Errno> {
    let z = rd!(zp, z_zfsvfs);
    // SAFETY: the caller's contract.
    let _lr = unsafe { Ranged::enter(zp, off, len) };
    let size = rd!(zp, z_size);
    if off >= size {
        return Ok(());
    }
    let len = if off.wrapping_add(len) > size {
        size - off
    } else {
        len
    };
    // SAFETY: the caller's contract.
    let e = unsafe { dmu_free_long_range(rd!(z, z_os), rd!(zp, z_id), off, len) };
    if e != 0 {
        return Err(errno(e));
    }
    // SAFETY: as above.
    unsafe { pager_purge(zp, off, off.saturating_add(len)) };
    Ok(())
}

/// `zfs_trunc`: the file cut to `end`, its blocks past it freed; the pager's size after, under
/// the range lock.
///
/// # Safety
/// As [`freesp`].
unsafe fn trunc(zp: *mut Znode, end: u64) -> Result<(), Errno> {
    let z = rd!(zp, z_zfsvfs);
    // SAFETY: the caller's contract.
    let _lr = unsafe { Ranged::enter(zp, 0, u64::MAX) };
    if end >= rd!(zp, z_size) {
        return Ok(());
    }
    // SAFETY: the caller's contract, for the frees and the transaction.
    unsafe {
        let e = dmu_free_long_range(rd!(z, z_os), rd!(zp, z_id), end, OBJECT_END);
        if e != 0 {
            return Err(errno(e));
        }
        let tx = dmu_tx_create(rd!(z, z_os));
        dmu_tx_hold_sa(tx, rd!(zp, z_sa_hdl), 0);
        zfs_sa_upgrade_txholds(tx, zp);
        dmu_tx_mark_netfree(tx);
        let e = dmu_tx_assign(tx, DMU_TX_WAIT);
        if e != 0 {
            dmu_tx_abort(tx);
            return Err(errno(e));
        }
        (*zp).z_size = end;
        let mut bulk = alloc::vec![Bulk::of(z, ZPL_SIZE, (&raw mut (*zp).z_size).cast(), 8)];
        if end == 0 {
            (*zp).z_pflags &= !PF_SPARSE;
            bulk.push(Bulk::of(z, ZPL_FLAGS, (&raw mut (*zp).z_pflags).cast(), 8));
        }
        // FreeBSD verifies it.
        let _ = sa_bulk_update(
            rd!(zp, z_sa_hdl),
            bulk.as_mut_ptr(),
            c_int::try_from(bulk.len()).unwrap_or(0),
            tx,
        );
        dmu_tx_commit(tx);
        pager_setsize(zp, end);
    }
    Ok(())
}

/// `zfsxattr_t`'s size, and the requests that carry it (`_IOR('X', 31, ..)`, `_IOW('X', 32, ..)`).
const FSX_SIZE: usize = 28;
const IOC_OUT: u32 = 0x4000_0000;
const IOC_IN: u32 = 0x8000_0000;
#[allow(
    clippy::cast_possible_truncation,
    reason = "a size within the request's 13 bits"
)]
const fn ioc(dir: u32, group: u8, num: u32) -> u32 {
    dir | ((FSX_SIZE as u32) << 16) | ((group as u32) << 8) | num
}
const FSGETXATTR: u32 = ioc(IOC_OUT, b'X', 31);
const FSSETXATTR: u32 = ioc(IOC_IN, b'X', 32);
pub(crate) const FSSETXATTR_REQ: u32 = FSSETXATTR;
/// `FS_PROJINHERIT_FL`.
const FS_PROJINHERIT_FL: u32 = 0x2000_0000;

/// `zfs_ioctl_getxattr` and `zfs_ioctl_setxattr`, the project requests of a file or directory:
/// the project identifier and the inherit flag, read or set (the set one as
/// `zfs_setattr`, with `XAT_PROJINHERIT` where the flag changes and `XAT_PROJID`). `None` for
/// any other request.
///
/// # Safety
/// `zp` is a live znode, its vnode locked (shared to read, exclusively to set).
pub(crate) unsafe fn project_ioctl(
    zp: *mut Znode,
    req: u32,
    arg: &mut [u8],
    cr: &Cred,
) -> Option<Result<usize, Errno>> {
    if (req != FSGETXATTR && req != FSSETXATTR) || arg.len() < FSX_SIZE {
        return None;
    }
    let word = |arg: &[u8], at: usize| {
        u32::from_ne_bytes([arg[at], arg[at + 1], arg[at + 2], arg[at + 3]])
    };
    if req == FSGETXATTR {
        // SAFETY: the caller's contract.
        let _in = match unsafe { enter_verify(zp) } {
            Ok(i) => i,
            Err(e) => return Some(Err(e)),
        };
        arg[..FSX_SIZE].fill(0);
        let inherit = rd!(zp, z_pflags) & PF_PROJINHERIT != 0;
        arg[0..4].copy_from_slice(&(if inherit { FS_PROJINHERIT_FL } else { 0 }).to_ne_bytes());
        // The identifier is 32 bits in the request.
        #[allow(clippy::cast_possible_truncation, reason = "identifiers are 32 bits")]
        arg[12..16].copy_from_slice(&(rd!(zp, z_projid) as u32).to_ne_bytes());
        return Some(Ok(0));
    }
    let (xflags, projid) = (word(arg, 0), word(arg, 12));
    // `zpl_is_valid_projid`.
    if projid == u32::MAX {
        return Some(Err(Errno::EINVAL));
    }
    if xflags & !FS_PROJINHERIT_FL != 0 {
        return Some(Err(Errno::EOPNOTSUPP));
    }
    let mut x = XVattr::with(Vattr::default());
    x.va.va_mask |= AT_XVATTR;
    let inherit = rd!(zp, z_pflags) & PF_PROJINHERIT != 0;
    if inherit != (xflags & FS_PROJINHERIT_FL != 0) {
        x.set(XAT_PROJINHERIT);
        x.xoa.projinherit = u8::from(xflags & FS_PROJINHERIT_FL != 0);
    }
    x.set(XAT_PROJID);
    x.xoa.projid = u64::from(projid);
    // SAFETY: the caller's contract.
    Some(unsafe { setattr(zp, &mut x, 0, cr, false) }.map(|()| 0))
}
