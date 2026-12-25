// SPDX-License-Identifier: BSD-2-Clause
//! Names moved (docs/storage/zfs.md §8.3): `zfs_rename` under its C name and FreeBSD's
//! signature, as `zfs_replay.c` calls it, and as the node operation does
//! (`zfs_do_rename_impl`, the VFS having locked the two directories and the files, under the
//! mount's rename lock when the directories differ); `zfs_rename_check`, which keeps a
//! directory out of its own subtree.
//!
//! Behavior reference: sys/contrib/openzfs/module/os/freebsd/zfs/zfs_vnops_os.c
//! (`zfs_rename`, `zfs_do_rename`, `zfs_do_rename_impl`, `zfs_rename_check`,
//! `zfs_freebsd_rename`), zfs_acl.c (`zfs_zaccess_rename`).

use core::ffi::{CStr, c_char, c_int, c_uint, c_void};
use core::ptr::null_mut;

use abi::errno::Errno;
use abi::stat::{S_IFDIR, S_IFMT};
use security::Cred;

use super::dir::{
    PF_AV_MODIFIED, PF_PROJINHERIT, PF_XATTR_FLAG as PF_XATTR, ZRENAMING, enter_verify,
    link_create, name_check, name_too_long, sync_always,
};
use super::sys::*;
use super::unlink::{link_destroy, unlinked_add};
use super::zfsvfs::errno;
use super::znode::{zfs_zget, zfs_zrele_async, zrele};

/// The intent log's record type (`zil.h`).
const TX_RENAME: u64 = 8;
/// `AT_RENAME_NOREPLACE` (`fcntl.h`).
const AT_RENAME_NOREPLACE: c_uint = 0x1;
/// How many ancestors the subtree check climbs at most: a path's depth (`is_under`'s bound).
const MAX_DEPTH: usize = abi::fcntl::PATH_MAX;

fn is_dir(zp: *mut Znode) -> bool {
    rd!(zp, z_mode) & S_IFMT == S_IFDIR
}

/// `zfs_rename`: `sname` in `sdzp` moved to `tname` in `tdzp`, both found by name
/// (`zfs_lookup_internal`); `EINVAL` for an exchange or a whiteout (`rflags`).
///
/// # Safety
/// The C's contract: live directory znodes of an entered file system (replaying), the names
/// strings, `cr` live.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn zfs_rename(
    sdzp: *mut Znode,
    sname: *const c_char,
    tdzp: *mut Znode,
    tname: *const c_char,
    cr: *mut c_void,
    _flags: c_int,
    rflags: u64,
    at_flags: c_uint,
    wo_vap: *mut c_void,
    _mnt_ns: *mut c_void,
) -> c_int {
    // SAFETY: the caller's contract.
    let (sname, tname) = unsafe { (CStr::from_ptr(sname), CStr::from_ptr(tname)) };
    // SAFETY: as above.
    match unsafe {
        by_names(
            sdzp,
            sname,
            tdzp,
            tname,
            cr.cast(),
            rflags,
            at_flags,
            wo_vap,
        )
    } {
        Ok(()) => 0,
        Err(e) => e as c_int,
    }
}

/// The body of [`zfs_rename`].
///
/// # Safety
/// As [`zfs_rename`].
#[allow(clippy::too_many_arguments, reason = "FreeBSD's `zfs_rename`'s")]
unsafe fn by_names(
    sdzp: *mut Znode,
    sname: &CStr,
    tdzp: *mut Znode,
    tname: &CStr,
    cr: *const Cred,
    rflags: u64,
    at_flags: c_uint,
    wo_vap: *mut c_void,
) -> Result<(), Errno> {
    let z = rd!(tdzp, z_zfsvfs);
    if name_too_long(z, tname) {
        return Err(Errno::ENAMETOOLONG);
    }
    if rflags != 0 || !wo_vap.is_null() {
        return Err(Errno::EINVAL);
    }
    let (mut szp, mut tzp): (*mut Znode, *mut Znode) = (null_mut(), null_mut());
    let found = (|| {
        // SAFETY: the caller's contract.
        let _in = unsafe { enter_verify(sdzp) }?;
        // SAFETY: entered; the places are writable.
        unsafe {
            szp = lookup(sdzp, sname)?;
            tzp = match lookup(tdzp, tname) {
                Ok(zp) => zp,
                Err(Errno::ENOENT) => null_mut(),
                Err(e) => return Err(e),
            };
        }
        Ok(())
    })();
    let result = found.and_then(|()| {
        // SAFETY: the caller's contract; the znodes found are held.
        unsafe {
            rename(
                sdzp,
                szp,
                sname,
                tdzp,
                tzp,
                tname,
                cr,
                at_flags & AT_RENAME_NOREPLACE != 0,
            )
        }
    });
    for zp in [szp, tzp] {
        if !zp.is_null() {
            // SAFETY: the references `zfs_zget` gave.
            unsafe { zrele(zp) };
        }
    }
    result
}

/// `zfs_lookup_internal`: the znode `dzp` names `name`, with a reference.
///
/// # Safety
/// `dzp` is a live directory znode of an entered file system.
unsafe fn lookup(dzp: *mut Znode, name: &CStr) -> Result<*mut Znode, Errno> {
    let mut zoid = 0u64;
    // SAFETY: the caller's contract; a C string and a place for the result.
    let e = unsafe { zfs_abyss_dirlook(dzp, name.as_ptr(), &raw mut zoid) };
    if e != 0 {
        return Err(errno(e));
    }
    let mut zp = null_mut();
    // SAFETY: as above.
    let e = unsafe { zfs_zget(rd!(dzp, z_zfsvfs), zoid, &raw mut zp) };
    if e != 0 {
        return Err(errno(e));
    }
    Ok(zp)
}

/// `zfs_do_rename_impl`: `szp`, named `sname` in `sdzp`, renamed `tname` in `tdzp`, replacing
/// `tzp` (null for none), in FreeBSD's order of checks; `noreplace` refuses a target
/// (`AT_RENAME_NOREPLACE`).
///
/// # Safety
/// Live znodes of one file system, every vnode locked (or replaying), `tzp` live or null;
/// `cr` live.
#[allow(clippy::too_many_arguments, reason = "FreeBSD's ends of a rename")]
pub(crate) unsafe fn rename(
    sdzp: *mut Znode,
    szp: *mut Znode,
    sname: &CStr,
    tdzp: *mut Znode,
    tzp: *mut Znode,
    tname: &CStr,
    cr: *const Cred,
    noreplace: bool,
) -> Result<(), Errno> {
    let z = rd!(tdzp, z_zfsvfs);
    // SAFETY: the caller's contract.
    let _in = unsafe { enter_verify(tdzp) }?;
    if rd!(sdzp, z_sa_hdl).is_null() {
        return Err(Errno::EIO);
    }
    // SAFETY: entered.
    unsafe { name_check(z, tname) }?;
    if szp == tzp {
        // FreeBSD's `out:`, where a file system that syncs always commits.
        // SAFETY: entered.
        return match unsafe { sync_always(z) } {
            0 => Ok(()),
            e => Err(errno(e)),
        };
    }
    // A mount point is refused before (the VFS's `EBUSY`).
    if rd!(szp, z_sa_hdl).is_null() || (!tzp.is_null() && rd!(tzp, z_sa_hdl).is_null()) {
        return Err(Errno::EIO);
    }
    if rd!(tdzp, z_pflags) & PF_XATTR != rd!(sdzp, z_pflags) & PF_XATTR {
        return Err(Errno::EINVAL);
    }
    if rd!(tdzp, z_pflags) & PF_PROJINHERIT != 0 && rd!(tdzp, z_projid) != rd!(szp, z_projid) {
        return Err(Errno::EXDEV);
    }
    // SAFETY: entered, every vnode locked.
    unsafe { super::acl::zaccess_rename(sdzp, szp, tdzp, tzp, cr) }?;
    if is_dir(szp) {
        // `.` and `..` are refused before (the VFS's `EINVAL`).
        if sdzp == szp {
            return Err(Errno::EINVAL);
        }
        // SAFETY: as above.
        unsafe { rename_check(szp, sdzp, tdzp) }?;
    }
    if !tzp.is_null() {
        if noreplace {
            return Err(Errno::EEXIST);
        }
        match (is_dir(szp), is_dir(tzp)) {
            (true, false) => return Err(Errno::ENOTDIR),
            (false, true) => return Err(Errno::EISDIR),
            _ => {}
        }
    }
    // SAFETY: entered and locked throughout; the names live across the calls.
    unsafe {
        let tx = dmu_tx_create(rd!(z, z_os));
        dmu_tx_hold_sa(tx, rd!(szp, z_sa_hdl), 0);
        dmu_tx_hold_sa(tx, rd!(sdzp, z_sa_hdl), 0);
        dmu_tx_hold_zap(tx, rd!(sdzp, z_id), 0, sname.as_ptr());
        dmu_tx_hold_zap(tx, rd!(tdzp, z_id), 1, tname.as_ptr());
        if sdzp != tdzp {
            dmu_tx_hold_sa(tx, rd!(tdzp, z_sa_hdl), 0);
            zfs_sa_upgrade_txholds(tx, tdzp);
        }
        if !tzp.is_null() {
            dmu_tx_hold_sa(tx, rd!(tzp, z_sa_hdl), 0);
            zfs_sa_upgrade_txholds(tx, tzp);
        }
        zfs_sa_upgrade_txholds(tx, szp);
        dmu_tx_hold_zap(tx, rd!(z, z_unlinkedobj), 0, core::ptr::null());
        let e = dmu_tx_assign(tx, DMU_TX_WAIT);
        if e != 0 {
            dmu_tx_abort(tx);
            return Err(errno(e));
        }
        let result = moved(sdzp, szp, sname, tdzp, tzp, tname, tx);
        dmu_tx_commit(tx);
        result?;
        match sync_always(z) {
            0 => Ok(()),
            e => Err(errno(e)),
        }
    }
}

/// The rename's changes in `tx`: the target removed (into the unlinked set if that was its
/// last name), the new name made, the file marked modified, the old name removed (or, failing
/// that, the new one taken back), and the intent log's record.
///
/// # Safety
/// As [`rename`], in the assigned transaction `tx`.
unsafe fn moved(
    sdzp: *mut Znode,
    szp: *mut Znode,
    sname: &CStr,
    tdzp: *mut Znode,
    tzp: *mut Znode,
    tname: &CStr,
    tx: *mut Tx,
) -> Result<(), Errno> {
    let z = rd!(szp, z_zfsvfs);
    // SAFETY: the caller's contract; the flags' place outlives the update.
    unsafe {
        if !tzp.is_null() && link_destroy(tdzp, tname, tzp, tx, 0)? {
            unlinked_add(tzp, tx);
        }
        link_create(tdzp, tname, szp, tx, ZRENAMING)?;
        (*szp).z_pflags |= PF_AV_MODIFIED;
        let _ = sa_update(
            rd!(szp, z_sa_hdl),
            attr(z, ZPL_FLAGS),
            (&raw mut (*szp).z_pflags).cast(),
            8,
            tx,
        );
        match link_destroy(sdzp, sname, szp, tx, ZRENAMING) {
            Ok(_) => {
                zfs_log_rename(
                    rd!(z, z_log),
                    tx,
                    TX_RENAME,
                    sdzp,
                    sname.as_ptr(),
                    tdzp,
                    tname.as_ptr(),
                    szp,
                );
                Ok(())
            }
            Err(e) => {
                // FreeBSD verifies the new name's removal, which was just made.
                let _ = link_destroy(tdzp, tname, szp, tx, ZRENAMING);
                Err(e)
            }
        }
    }
}

/// `zfs_rename_check`: `EINVAL` if the directory `szp` would move into its own subtree: the
/// target directory's ancestors, up to the root or the source directory, do not include it.
///
/// # Safety
/// As [`rename`]; the mount's rename lock keeps the tree's shape still.
unsafe fn rename_check(szp: *mut Znode, sdzp: *mut Znode, tdzp: *mut Znode) -> Result<(), Errno> {
    let z = rd!(tdzp, z_zfsvfs);
    if tdzp == szp {
        return Err(Errno::EINVAL);
    }
    if tdzp == sdzp || rd!(tdzp, z_id) == rd!(z, z_root) {
        return Ok(());
    }
    let mut zp = tdzp;
    let mut depth = 0;
    let result = loop {
        // FreeBSD climbs without a bound; a damaged pool's cycle of parents ends here.
        depth += 1;
        if depth > MAX_DEPTH {
            break Err(Errno::ELOOP);
        }
        let mut parent = 0u64;
        // SAFETY: the caller's contract; `zp` is the target directory or held below.
        let e = unsafe {
            sa_lookup(
                rd!(zp, z_sa_hdl),
                attr(z, ZPL_PARENT),
                (&raw mut parent).cast(),
                8,
            )
        };
        if e != 0 {
            // FreeBSD panics on `ENOTDIR` here ("checkpath"); a damaged pool's error is
            // returned.
            break Err(errno(e));
        }
        if parent == rd!(szp, z_id) {
            break Err(Errno::EINVAL);
        }
        if parent == rd!(z, z_root) || parent == rd!(sdzp, z_id) {
            break Ok(());
        }
        let mut zp1 = null_mut();
        // SAFETY: entered; the place is writable.
        let e = unsafe { zfs_zget(z, parent, &raw mut zp1) };
        if e != 0 {
            break Err(errno(e));
        }
        if zp != tdzp {
            // SAFETY: the reference taken on the way up, let go on the release queue
            // (`VN_RELE_ASYNC`).
            unsafe { zfs_zrele_async(zp) };
        }
        zp = zp1;
    };
    if zp != tdzp {
        // SAFETY: as above.
        unsafe { zfs_zrele_async(zp) };
    }
    result
}
