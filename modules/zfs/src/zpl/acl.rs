// SPDX-License-Identifier: BSD-2-Clause
//! Access checks (docs/ZFS-Z2.md §5.6, step 6.5): a znode's access list read in either of its
//! stored forms and walked as FreeBSD's `zfs_zaccess_aces_check` does, `zfs_zaccess` and
//! `zfs_zaccess_rwx` for the C's callers (the portable `zfs_access`, later `zfs_write`), and
//! `zfs_freebsd_access`, the vnode operation, with what FreeBSD's VFS does before it
//! (`vop_stdaccessx`) and after it (`vaccess` for `VADMIN`).
//!
//! The list comes from the pool: it is parsed into entries, never asserted. An entry that runs
//! past the stored bytes ends the walk, as `zfs_acl_next_ace`'s bound does.
//!
//! Behavior reference: sys/contrib/openzfs/module/os/freebsd/zfs/zfs_acl.c and
//! zfs_vnops_os.c (`zfs_freebsd_access`), spl/spl_policy.c, kern/vfs_subr.c (`vaccess`,
//! `vfs_unixify_accmode`).

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ffi::{c_int, c_void};

use abi::errno::Errno;
use abi::stat::{S_IFDIR, S_IFMT};
use security::{Cred, Priv};
use vfs::acl_nfs4::{
    VADMIN, VADMIN_PERMS, VAPPEND, VDELETE, VDELETE_CHILD, VEXPLICIT_DENY, VSTAT_PERMS,
    VSYNCHRONIZE,
};
use vfs::ops::{VEXEC, VREAD, VWRITE};

use super::sys::*;
use super::zfsvfs::errno;

/// ACE types (`sys/acl.h`, `zfs_acl.c`'s `ALLOW`, `DENY`, `MAX_ACE_TYPE`).
pub(crate) const ALLOW: u16 = 0;
pub(crate) const DENY: u16 = 1;
pub(crate) const AUDIT: u16 = 2;
pub(crate) const ALARM: u16 = 3;
pub(crate) const ALLOWED_OBJECT: u16 = 5;
pub(crate) const DENIED_OBJECT: u16 = 6;
pub(crate) const AUDIT_OBJECT: u16 = 7;
pub(crate) const ALARM_OBJECT: u16 = 8;
pub(crate) const MAX_ACE_TYPE: u16 = 0x10;

/// ACE flags.
pub(crate) const INHERIT_ONLY: u16 = 0x8;
pub(crate) const IDENTIFIER_GROUP: u16 = 0x40;
pub(crate) const OWNER: u16 = 0x1000;
pub(crate) const GROUP: u16 = 0x2000;
pub(crate) const EVERYONE: u16 = 0x4000;
pub(crate) const TYPE_FLAGS: u16 = OWNER | GROUP | EVERYONE | IDENTIFIER_GROUP;
pub(crate) const OWNING_GROUP: u16 = GROUP | IDENTIFIER_GROUP;

/// ACE access masks.
pub(crate) const READ_DATA: u32 = 0x1;
pub(crate) const WRITE_DATA: u32 = 0x2;
pub(crate) const APPEND_DATA: u32 = 0x4;
pub(crate) const READ_NAMED_ATTRS: u32 = 0x8;
pub(crate) const WRITE_NAMED_ATTRS: u32 = 0x10;
pub(crate) const EXECUTE: u32 = 0x20;
pub(crate) const DELETE_CHILD: u32 = 0x40;
pub(crate) const READ_ATTRIBUTES: u32 = 0x80;
pub(crate) const WRITE_ATTRIBUTES: u32 = 0x100;
pub(crate) const DELETE: u32 = 0x1_0000;
pub(crate) const READ_ACL: u32 = 0x2_0000;
pub(crate) const WRITE_ACL: u32 = 0x4_0000;
pub(crate) const WRITE_OWNER: u32 = 0x8_0000;
pub(crate) const SYNCHRONIZE: u32 = 0x10_0000;

pub(crate) const CHECKED_MASKS: u32 = READ_ACL
    | READ_ATTRIBUTES
    | READ_DATA
    | READ_NAMED_ATTRS
    | WRITE_DATA
    | WRITE_ATTRIBUTES
    | WRITE_NAMED_ATTRS
    | APPEND_DATA
    | EXECUTE
    | WRITE_OWNER
    | WRITE_ACL
    | DELETE
    | DELETE_CHILD
    | SYNCHRONIZE;
pub(crate) const WRITE_MASK_DATA: u32 = WRITE_DATA | APPEND_DATA | WRITE_NAMED_ATTRS;
pub(crate) const WRITE_MASK_ATTRS: u32 =
    WRITE_ACL | WRITE_OWNER | WRITE_ATTRIBUTES | DELETE | DELETE_CHILD;
pub(crate) const WRITE_MASK: u32 = WRITE_MASK_DATA | WRITE_MASK_ATTRS;

/// Znode flags (`z_pflags`).
pub(crate) const PF_XATTR: u64 = 0x1;
pub(crate) const PF_NO_EXECS_DENIED: u64 = 0x100;
pub(crate) const PF_READONLY: u64 = 0x1_0000_0000;
pub(crate) const PF_IMMUTABLE: u64 = 0x10_0000_0000;
pub(crate) const PF_NOUNLINK: u64 = 0x20_0000_0000;
pub(crate) const PF_AV_QUARANTINED: u64 = 0x200_0000_0000;

/// `zfs_zaccess`'s flags (`include/os/abyss/sys/vnode.h`).
pub(crate) const V_APPEND: c_int = 0x2;

/// `zfs_fuid_type_t`.
pub(crate) const ZFS_OWNER: c_int = 0;
pub(crate) const ZFS_ACE_USER: c_int = 2;

/// `UID_NOBODY`.
pub(crate) const UID_NOBODY: u32 = 65534;

/// The stored list's FUID version; any other is read as version 0's `ace_t`, as
/// `zfs_acl_alloc` chooses its operations.
pub(crate) const VERSION_FUID: c_int = 1;

/// One entry, as `zfs_acl_next_ace` gives it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ace {
    pub(crate) who: u64,
    pub(crate) mask: u32,
    pub(crate) flags: u16,
    pub(crate) kind: u16,
    /// An object entry's two GUIDs (`zfs_object_ace_t`), in the FUID form only.
    pub(crate) data: [u8; 32],
}

/// A list as read: its version (`z_version`), which `zfs_acl_inherit` keeps, and its entries.
#[derive(Debug)]
pub(crate) struct List {
    pub(crate) version: u64,
    pub(crate) aces: Vec<Ace>,
}

/// A znode's list, as read: FreeBSD's `z_acl_cached`.
pub(crate) type Acl = Arc<List>;

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_ne_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_ne_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    let mut w = [0u8; 8];
    w.copy_from_slice(&b[at..at + 8]);
    u64::from_ne_bytes(w)
}

/// `zfs_ace_fuid_size`: an entry's bytes in the FUID form, from its header.
pub(crate) fn fuid_size(kind: u16, flags: u16) -> usize {
    match kind {
        ALLOWED_OBJECT | DENIED_OBJECT | AUDIT_OBJECT | ALARM_OBJECT => 48,
        ALLOW | DENY if matches!(flags & TYPE_FLAGS, OWNER | OWNING_GROUP | EVERYONE) => 8,
        _ => 16,
    }
}

/// The entries of a stored list of `count` entries in `data`, in `version`'s form
/// (`zfs_acl_next_ace` over `zfs_acl_v0_ops` or `zfs_acl_fuid_ops`), stopping where one would
/// run past the bytes.
fn parse(version: c_int, data: &[u8], count: usize) -> Vec<Ace> {
    let mut aces = Vec::with_capacity(count.min(data.len() / 8));
    let mut at = 0;
    while aces.len() < count {
        let ace = if version != VERSION_FUID {
            // `ace_t`: who, mask, flags, type.
            if at + 12 > data.len() {
                break;
            }
            let ace = Ace {
                who: u64::from(u32_at(data, at)),
                mask: u32_at(data, at + 4),
                flags: u16_at(data, at + 8),
                kind: u16_at(data, at + 10),
                data: [0; 32],
            };
            at += 12;
            ace
        } else {
            // `zfs_ace_hdr_t`: type, flags, mask; then the FUID unless an owner@, group@ or
            // everyone@ entry (`zfs_ace_fuid_get_who`'s -1).
            if at + 8 > data.len() {
                break;
            }
            let (kind, flags) = (u16_at(data, at), u16_at(data, at + 2));
            let size = fuid_size(kind, flags);
            if at + size > data.len() {
                break;
            }
            let who = if matches!(flags & TYPE_FLAGS, OWNER | OWNING_GROUP | EVERYONE) {
                u64::MAX
            } else {
                u64_at(data, at + 8)
            };
            let mut object = [0u8; 32];
            if size == 48 {
                object.copy_from_slice(&data[at + 16..at + 48]);
            }
            let ace = Ace {
                who,
                mask: u32_at(data, at + 4),
                flags,
                kind,
                data: object,
            };
            at += size;
            ace
        };
        aces.push(ace);
    }
    aces
}

/// `zfs_acl_node_read`: the znode's list, read once and kept (`z_acl_cached`).
///
/// # Safety
/// `zp` is a live znode whose file system is entered.
unsafe fn read(zp: *mut Znode) -> Result<Acl, Errno> {
    // SAFETY: the caller's contract; the znode outlives this call.
    let slot = unsafe { super::znode::acl_slot(zp) };
    if let Some(acl) = slot.lock().as_ref() {
        return Ok(Arc::clone(acl));
    }
    let (mut data, mut size, mut count, mut version) = (core::ptr::null_mut(), 0, 0, 0);
    // SAFETY: the caller's contract; the places are writable.
    let error = unsafe {
        zfs_abyss_acl_read(
            zp,
            &raw mut data,
            &raw mut size,
            &raw mut count,
            &raw mut version,
        )
    };
    if error != 0 {
        return Err(errno(error));
    }
    let len = usize::try_from(size).unwrap_or(0);
    let aces = if data.is_null() {
        Vec::new()
    } else {
        // SAFETY: the C made `size` bytes at `data`, which this frees once read.
        let bytes = unsafe { core::slice::from_raw_parts(data.cast::<u8>(), len) };
        let aces = parse(version, bytes, usize::try_from(count).unwrap_or(0));
        // SAFETY: as above.
        unsafe { zfs_abyss_acl_free(data, size) };
        aces
    };
    let acl = Arc::new(List {
        // As `parse` read it: any version but the FUID form's is version 0's.
        version: u64::from(version == VERSION_FUID),
        aces,
    });
    let mut held = slot.lock();
    // A list another reader kept first wins; this one is dropped after the lock.
    match held.as_ref() {
        Some(kept) => Ok(Arc::clone(kept)),
        None => {
            *held = Some(Arc::clone(&acl));
            Ok(acl)
        }
    }
}

/// `zfs_acl_node_read` for a list to inherit from.
///
/// # Safety
/// As `read`.
pub(crate) unsafe fn read_list(zp: *mut Znode) -> Result<Acl, Errno> {
    // SAFETY: the caller's contract.
    unsafe { read(zp) }
}

/// The kept list let go, where FreeBSD replaces `z_acl_cached` (`zfs_aclset_common`).
///
/// # Safety
/// `zp` is a live znode.
pub(crate) unsafe fn forget(zp: *mut Znode) {
    // SAFETY: the caller's contract.
    let old = unsafe { super::znode::acl_slot(zp) }.lock().take();
    drop(old);
}

/// `zfs_acl_valid_ace_type`.
pub(crate) fn valid_type(kind: u16, flags: u16) -> bool {
    match kind {
        ALLOW | DENY | AUDIT | ALARM => matches!(
            flags & TYPE_FLAGS,
            OWNER | OWNING_GROUP | EVERYONE | 0 | IDENTIFIER_GROUP
        ),
        _ => kind <= MAX_ACE_TYPE,
    }
}

fn is_dir(zp: *mut Znode) -> bool {
    rd!(zp, z_mode) & S_IFMT == S_IFDIR
}

/// What `zfs_zaccess_aces_check` answers: all granted, something denied, or nothing said of
/// some (`-1`), for the privileges to decide.
enum Aces {
    Granted,
    Denied,
    Undecided,
}

/// `zfs_zaccess_aces_check`: the list walked for the accesses in `working`, each entry that
/// applies to `cr` granting or denying those it names and taking them out; `working` left
/// with the denied, or the undecided.
///
/// # Safety
/// `zp` is a live znode whose file system is entered; `cr` is a live credential.
unsafe fn aces_check(
    zp: *mut Znode,
    working: &mut u32,
    anyaccess: bool,
    cr: *const Cred,
) -> Result<Aces, Errno> {
    let z = rd!(zp, z_zfsvfs);
    // SAFETY: the caller's contract.
    let uid = unsafe { (*cr).uid };
    let (mut fowner, mut gowner) = (0u32, 0u32);
    // SAFETY: as above; the places are writable.
    unsafe { zfs_fuid_map_ids(zp, cr.cast_mut().cast(), &raw mut fowner, &raw mut gowner) };
    // SAFETY: as above.
    let acl = unsafe { read(zp) }?;
    let dir = is_dir(zp);
    let mut deny = 0u32;
    for ace in acl.aces.iter() {
        if !valid_type(ace.kind, ace.flags) {
            continue;
        }
        if dir && ace.flags & INHERIT_ONLY != 0 {
            continue;
        }
        let matched = ace.mask & *working;
        if matched == 0 {
            continue;
        }
        let entry = ace.flags & TYPE_FLAGS;
        let applies = match entry {
            OWNER => uid == fowner,
            // SAFETY: as above.
            OWNING_GROUP => unsafe {
                zfs_groupmember(z, u64::from(gowner), cr.cast_mut().cast()) != 0
            },
            // SAFETY: as above.
            IDENTIFIER_GROUP => unsafe { zfs_groupmember(z, ace.who, cr.cast_mut().cast()) != 0 },
            EVERYONE => true,
            0 => {
                // SAFETY: as above.
                let id = unsafe { zfs_fuid_map_id(z, ace.who, cr.cast_mut().cast(), ZFS_ACE_USER) };
                id != UID_NOBODY && uid == id
            }
            _ => return Err(Errno::EIO),
        };
        if applies {
            if ace.kind == DENY {
                deny |= matched;
            } else if anyaccess {
                return Ok(Aces::Granted);
            }
            *working &= !matched;
        }
        if *working == 0 {
            break;
        }
    }
    if deny != 0 {
        *working |= deny;
        Ok(Aces::Denied)
    } else if *working != 0 {
        Ok(Aces::Undecided)
    } else {
        Ok(Aces::Granted)
    }
}

/// `zfs_zaccess_dataset_check`.
fn dataset_check(zp: *mut Znode, mode: u32) -> Result<(), Errno> {
    let z = rd!(zp, z_zfsvfs);
    let vfs = rd!(z, z_vfs);
    let read_only = !vfs.is_null() && rd!(vfs, vfs_flag) & 0x1 != 0;
    let device = matches!(
        rd!(zp, z_mode) & S_IFMT,
        abi::stat::S_IFBLK | abi::stat::S_IFCHR
    );
    let flags = rd!(zp, z_pflags);
    if mode & WRITE_MASK != 0 && read_only && (!device || mode & WRITE_MASK_ATTRS != 0) {
        return Err(Errno::EROFS);
    }
    if mode & WRITE_MASK_DATA != 0 && flags & PF_IMMUTABLE != 0 {
        return Err(Errno::EPERM);
    }
    // FreeBSD lets a directory's contents change under `sunlnk`; only its removal is refused
    // (`zfs_zaccess_delete`).
    if mode & DELETE != 0 && flags & PF_NOUNLINK != 0 {
        return Err(Errno::EPERM);
    }
    if mode & (READ_DATA | EXECUTE) != 0 && flags & PF_AV_QUARANTINED != 0 {
        return Err(Errno::EACCES);
    }
    Ok(())
}

/// What `zfs_zaccess_common` leaves: granted, refused with no privilege to override, refused
/// for the privileges to look at, or nothing said by the list of some of it (`-1`), which the
/// privileges look at too, but which [`zaccess_delete`] does not take for a refusal.
enum Common {
    Granted,
    Final(Errno),
    Privs(Errno),
    Undecided,
}

/// `zfs_zaccess_common`.
///
/// # Safety
/// As [`aces_check`].
unsafe fn common(
    zp: *mut Znode,
    mode: u32,
    working: &mut u32,
    skipaclchk: bool,
    cr: *const Cred,
) -> Common {
    *working = mode;
    let z = rd!(zp, z_zfsvfs);
    if mode == 0 || rd!(z, z_replay) != 0 {
        *working = 0;
        return Common::Granted;
    }
    if let Err(e) = dataset_check(zp, mode) {
        return Common::Final(e);
    }
    if skipaclchk {
        *working = 0;
        return Common::Granted;
    }
    // The DOS read-only flag, as if part of the list; not for directories.
    if mode & WRITE_MASK_DATA != 0 && !is_dir(zp) && rd!(zp, z_pflags) & PF_READONLY != 0 {
        return Common::Privs(Errno::EPERM);
    }
    // SAFETY: the caller's contract.
    match unsafe { aces_check(zp, working, false, cr) } {
        Ok(Aces::Granted) => Common::Granted,
        Ok(Aces::Denied) => Common::Privs(Errno::EACCES),
        Ok(Aces::Undecided) => Common::Undecided,
        Err(e) => Common::Privs(e),
    }
}

/// `secpolicy_fs_owner`: the mount's owner is the superuser of its files only with
/// `vfs.zfs.super_owner`, which is off (FreeBSD's default; the tunable is not offered yet).
pub(crate) fn fs_owner(_cr: &Cred) -> bool {
    false
}

/// `secpolicy_vnode_access2`: what the list did not grant of `want`, by privilege.
fn policy_access2(cr: &Cred, dir: bool, cur: u32, want: u32) -> Result<(), Errno> {
    let mode = !cur & want;
    if mode == 0 || fs_owner(cr) {
        return Ok(());
    }
    let refused = |p| cr.priv_check(p).is_err();
    if (mode & VREAD != 0 && refused(Priv::VfsRead))
        || (mode & VWRITE != 0 && refused(Priv::VfsWrite))
        || (mode & VEXEC != 0 && refused(if dir { Priv::VfsLookup } else { Priv::VfsExec }))
    {
        return Err(Errno::EACCES);
    }
    Ok(())
}

/// `secpolicy_vnode_chown`.
fn policy_chown(cr: &Cred) -> Result<(), Errno> {
    if fs_owner(cr) {
        return Ok(());
    }
    cr.priv_check(Priv::VfsChown)
}

/// `secpolicy_vnode_setdac`.
pub(crate) fn policy_setdac(cr: &Cred, owner: u32) -> Result<(), Errno> {
    if owner == cr.uid || fs_owner(cr) {
        return Ok(());
    }
    cr.priv_check(Priv::VfsAdmin)
}

/// `secpolicy_vnode_remove`.
fn policy_remove(cr: &Cred) -> Result<(), Errno> {
    if fs_owner(cr) {
        return Ok(());
    }
    cr.priv_check(Priv::VfsAdmin)
}

/// The `V*` bits a set of ACE accesses stands for (`zfs_zaccess`'s `needed_bits` and
/// `checkmode`).
fn vbits(mode: u32) -> u32 {
    let mut bits = 0;
    if mode & (READ_DATA | READ_NAMED_ATTRS | READ_ACL | READ_ATTRIBUTES | SYNCHRONIZE) != 0 {
        bits |= VREAD;
    }
    if mode & (WRITE_DATA | WRITE_NAMED_ATTRS | APPEND_DATA | WRITE_ATTRIBUTES | SYNCHRONIZE) != 0 {
        bits |= VWRITE;
    }
    if mode & EXECUTE != 0 {
        bits |= VEXEC;
    }
    bits
}

/// `zfs_zaccess`: whether `cr` may access the znode as the ACE accesses `mode` say, the list
/// first and the privileges for what it does not grant.
///
/// # Safety
/// `zp` is a live znode whose file system is entered; `cr` is a live credential.
pub(crate) unsafe fn zaccess(
    zp: *mut Znode,
    mut mode: u32,
    flags: c_int,
    skipaclchk: bool,
    cr: *const Cred,
) -> Result<(), Errno> {
    // FreeBSD does not check an extended attribute's own permissions; a named-attribute
    // lookup (`V_NAMEDATTR`) would, through the attribute directory's file, but there are no
    // named attributes here, so the attribute directory's branch is never reached.
    if rd!(zp, z_pflags) & PF_XATTR != 0 {
        return Ok(());
    }
    // SAFETY: the caller's contract.
    let c = unsafe { &*cr };
    let dir = is_dir(zp);
    let z = rd!(zp, z_zfsvfs);
    // SAFETY: as above.
    let owner = unsafe { zfs_fuid_map_id(z, rd!(zp, z_uid), cr.cast_mut().cast(), ZFS_OWNER) };
    let mut working = mode;
    if working & (READ_ACL | READ_ATTRIBUTES) != 0 && owner == c.uid {
        working &= !(READ_ACL | READ_ATTRIBUTES);
    }
    let needed = vbits(working);
    // SAFETY: as above.
    let mut error = match unsafe { common(zp, mode, &mut working, skipaclchk, cr) } {
        Common::Granted => return policy_access2(c, dir, needed, needed),
        Common::Final(e) => return Err(e),
        Common::Privs(e) => e,
        Common::Undecided => Errno::EACCES,
    };
    let mut privs = true;
    if flags & V_APPEND != 0 {
        // `zfs_zaccess_append`.
        if working == WRITE_DATA {
            mode = APPEND_DATA;
            // SAFETY: as above.
            match unsafe { common(zp, mode, &mut working, false, cr) } {
                Common::Granted => return policy_access2(c, dir, needed, needed),
                Common::Final(e) => {
                    error = e;
                    privs = false;
                }
                Common::Privs(e) => error = e,
                Common::Undecided => error = Errno::EACCES,
            }
        } else {
            error = Errno::EACCES;
        }
    }
    if !privs {
        return Err(error);
    }
    if working & (READ_ACL | READ_ATTRIBUTES) != 0 && owner == c.uid {
        working &= !(READ_ACL | READ_ATTRIBUTES);
    }
    let check = vbits(working);
    policy_access2(c, dir, needed & !check, needed)?;
    if working & WRITE_OWNER != 0 {
        policy_chown(c)?;
    }
    if working & WRITE_ACL != 0 {
        policy_setdac(c, owner)?;
    }
    if working & (DELETE | DELETE_CHILD) != 0 {
        policy_remove(c)?;
    }
    if working & SYNCHRONIZE != 0 {
        policy_chown(c)?;
    }
    if working & !CHECKED_MASKS != 0 {
        return Err(Errno::EACCES);
    }
    let _ = error;
    Ok(())
}

/// `zfs_zaccess_delete`: whether `cr` may remove `zp` from the directory `dzp`: the
/// directory's `delete_child` or the file's `delete`; failing both, write and search on the
/// directory, by its list or by privilege, and the sticky bit's rule
/// (`zfs_delete_final_check`).
///
/// # Safety
/// Live znodes of an entered file system; `cr` is a live credential.
pub(crate) unsafe fn zaccess_delete(
    dzp: *mut Znode,
    zp: *mut Znode,
    cr: *const Cred,
) -> Result<(), Errno> {
    if rd!(zp, z_pflags) & (PF_IMMUTABLE | PF_NOUNLINK) != 0 {
        return Err(Errno::EPERM);
    }
    // SAFETY: the caller's contract.
    let c = unsafe { &*cr };
    let (mut dworking, mut working) = (0, 0);
    // SAFETY: as above.
    let derror = match unsafe { common(dzp, DELETE_CHILD, &mut dworking, false, cr) } {
        Common::Granted => return Ok(()),
        e => e,
    };
    // SAFETY: as above.
    let error = match unsafe { common(zp, DELETE, &mut working, false, cr) } {
        Common::Granted => return Ok(()),
        e => e,
    };
    // A refusal no privilege overrides.
    for e in [&derror, &error] {
        if let Common::Final(e) = e {
            return Err(*e);
        }
    }
    // `delete_child` denied by an entry, which write and search do not make up for. One the
    // list says nothing of (a list that is only the mode's never names it) is decided by them.
    if matches!(derror, Common::Privs(Errno::EACCES)) {
        return policy_remove(c);
    }
    // SAFETY: as above.
    if let Common::Final(e) = unsafe { common(dzp, EXECUTE | WRITE_DATA, &mut dworking, false, cr) }
    {
        return Err(e);
    }
    let available = if dworking & WRITE_DATA != 0 {
        0
    } else {
        VWRITE
    } | if dworking & EXECUTE != 0 { 0 } else { VEXEC };
    // `zfs_delete_final_check`.
    policy_access2(c, true, available, VWRITE | VEXEC)?;
    // SAFETY: as above.
    unsafe { sticky_remove_access(dzp, zp, cr) }
}

/// `zfs_zaccess_rename`: whether `cr` may move `szp` from `sdzp` into `tdzp`, replacing `tzp`
/// (null for none): a quarantined file never; a directory moved to another directory needs
/// write on itself (its `..`); then removal from the source, the target's removal, and a new
/// entry in the target directory.
///
/// # Safety
/// Live znodes of an entered file system (`tzp` live or null); `cr` is a live credential.
pub(crate) unsafe fn zaccess_rename(
    sdzp: *mut Znode,
    szp: *mut Znode,
    tdzp: *mut Znode,
    tzp: *mut Znode,
    cr: *const Cred,
) -> Result<(), Errno> {
    if rd!(szp, z_pflags) & PF_AV_QUARANTINED != 0 {
        return Err(Errno::EACCES);
    }
    let dir = is_dir(szp);
    // `ACE_ADD_SUBDIRECTORY` and `ACE_ADD_FILE`, the same bits as append and write.
    let add = if dir { APPEND_DATA } else { WRITE_DATA };
    // SAFETY: the caller's contract.
    unsafe {
        if dir && sdzp != tdzp {
            zaccess(szp, WRITE_DATA, 0, false, cr)?;
        }
        zaccess_delete(sdzp, szp, cr)?;
        if !tzp.is_null() {
            zaccess_delete(tdzp, tzp, cr)?;
        }
        zaccess(tdzp, add, 0, false, cr)
    }
}

/// `zfs_sticky_remove_access`: in a sticky directory, only the directory's owner, the file's,
/// a writer of a regular file, or privilege removes it.
///
/// # Safety
/// As [`zaccess_delete`].
pub(crate) unsafe fn sticky_remove_access(
    dzp: *mut Znode,
    zp: *mut Znode,
    cr: *const Cred,
) -> Result<(), Errno> {
    let z = rd!(dzp, z_zfsvfs);
    if rd!(z, z_replay) != 0 || rd!(dzp, z_mode) & abi::stat::S_ISVTX == 0 {
        return Ok(());
    }
    // SAFETY: the caller's contract.
    let c = unsafe { &*cr };
    // SAFETY: as above.
    let (downer, fowner) = unsafe {
        (
            zfs_fuid_map_id(z, rd!(dzp, z_uid), cr.cast_mut().cast(), ZFS_OWNER),
            zfs_fuid_map_id(z, rd!(zp, z_uid), cr.cast_mut().cast(), ZFS_OWNER),
        )
    };
    let regular = rd!(zp, z_mode) & abi::stat::S_IFMT == abi::stat::S_IFREG;
    // SAFETY: as above.
    let writer = regular && unsafe { zaccess(zp, WRITE_DATA, 0, false, cr) }.is_ok();
    if c.uid == downer || c.uid == fowner || writer {
        return Ok(());
    }
    policy_remove(c)
}

/// `zfs_zaccess`, for the C.
///
/// # Safety
/// `zp` is a live znode whose file system is entered; `cr` is a live credential.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_zaccess(
    zp: *mut Znode,
    mode: c_int,
    flags: c_int,
    skipaclchk: c_int,
    cr: *const Cred,
    _mnt_ns: *mut c_void,
) -> c_int {
    // SAFETY: the caller's contract.
    match unsafe { zaccess(zp, mode.cast_unsigned(), flags, skipaclchk != 0, cr) } {
        Ok(()) => 0,
        Err(e) => e as c_int,
    }
}

/// `zfs_unix_to_v4`: the other-class mode bits as ACE accesses.
fn unix_to_v4(mode: u32) -> u32 {
    let mut v4 = 0;
    if mode & 0o1 != 0 {
        v4 |= EXECUTE;
    }
    if mode & 0o2 != 0 {
        v4 |= WRITE_DATA;
    }
    if mode & 0o4 != 0 {
        v4 |= READ_DATA;
    }
    v4
}

/// `zfs_zaccess_rwx`: `VREAD`, `VWRITE` and `VEXEC` as ACE accesses.
///
/// # Safety
/// As [`zfs_zaccess`].
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_zaccess_rwx(
    zp: *mut Znode,
    mode: u16,
    flags: c_int,
    cr: *const Cred,
    _mnt_ns: *mut c_void,
) -> c_int {
    let v4 = unix_to_v4(u32::from(mode >> 6));
    // SAFETY: the caller's contract.
    match unsafe { zaccess(zp, v4, flags, false, cr) } {
        Ok(()) => 0,
        Err(e) => e as c_int,
    }
}

/// `vfs_unixify_accmode`: FreeBSD's `VOP_ACCESSX` default for a file system that checks
/// only `VOP_ACCESS`'s bits; `None` for nothing left to check.
fn unixify(mut accmode: u32) -> Result<Option<u32>, Errno> {
    if accmode & VEXPLICIT_DENY != 0 {
        return Ok(None);
    }
    if accmode & (VDELETE_CHILD | VDELETE) != 0 {
        return Err(Errno::EPERM);
    }
    if accmode & VADMIN_PERMS != 0 {
        accmode &= !VADMIN_PERMS;
        accmode |= VADMIN;
    }
    accmode &= !(VSTAT_PERMS | VSYNCHRONIZE);
    Ok((accmode != 0).then_some(accmode))
}

/// FreeBSD's `vaccess`: `accmode` by the mode bits, owner, group and privileges.
fn vaccess(dir: bool, mode: u16, uid: u32, gid: u32, accmode: u32, cr: &Cred) -> Result<(), Errno> {
    let mode = u32::from(mode);
    let mut granted = 0;
    let class = if cr.uid == uid {
        granted |= VADMIN;
        6
    } else if cr.in_group(gid) {
        3
    } else {
        0
    };
    if (mode >> class) & 0o1 != 0 {
        granted |= VEXEC;
    }
    if (mode >> class) & 0o4 != 0 {
        granted |= VREAD;
    }
    if (mode >> class) & 0o2 != 0 {
        granted |= VWRITE | VAPPEND;
    }
    if accmode & granted == accmode {
        return Ok(());
    }
    let held = |p| cr.priv_check(p).is_ok();
    let mut privs = 0;
    if accmode & VEXEC != 0 && granted & VEXEC == 0 {
        let ok = if dir {
            held(Priv::VfsLookup)
        } else {
            mode & 0o111 != 0 && held(Priv::VfsExec)
        };
        if ok {
            privs |= VEXEC;
        }
    }
    if accmode & VREAD != 0 && granted & VREAD == 0 && held(Priv::VfsRead) {
        privs |= VREAD;
    }
    if accmode & VWRITE != 0 && granted & VWRITE == 0 && held(Priv::VfsWrite) {
        privs |= VWRITE | VAPPEND;
    }
    if accmode & VADMIN != 0 && granted & VADMIN == 0 && held(Priv::VfsAdmin) {
        privs |= VADMIN;
    }
    if accmode & (privs | granted) == accmode {
        Ok(())
    } else if accmode & VADMIN != 0 {
        Err(Errno::EPERM)
    } else {
        Err(Errno::EACCES)
    }
}

/// `zfs_fastaccesschk_execute`: whether a search of the directory is granted without a look at
/// its list (everyone may execute it).
fn fast_execute(zp: *mut Znode) -> bool {
    let flags = rd!(zp, z_pflags);
    flags & PF_AV_QUARANTINED == 0
        && !(flags & PF_XATTR != 0 && is_dir(zp))
        && flags & PF_NO_EXECS_DENIED != 0
}

/// `VOP_ACCESSX` on a znode: `vop_stdaccessx`, then `zfs_freebsd_access`.
///
/// # Safety
/// `zp` is a live znode.
pub(crate) unsafe fn access(zp: *mut Znode, cr: &Cred, want: u32) -> Result<(), Errno> {
    let Some(accmode) = unixify(want)? else {
        return Ok(());
    };
    if accmode == VEXEC && fast_execute(zp) {
        return Ok(());
    }
    let zfs = accmode & (VREAD | VWRITE | VEXEC | VAPPEND);
    if zfs != 0 {
        let cred = core::ptr::from_ref(cr).cast_mut().cast();
        // SAFETY: the caller's contract; `zfs_access` enters the file system itself.
        let error = unsafe { zfs_access(zp, zfs.cast_signed(), 0, cred) };
        if error != 0 {
            return Err(errno(error));
        }
    }
    let rest = accmode & !(VREAD | VWRITE | VEXEC | VAPPEND);
    if rest != 0 {
        #[allow(
            clippy::cast_possible_truncation,
            reason = "IDs of POSIX users and groups"
        )]
        vaccess(
            is_dir(zp),
            rd!(zp, z_mode),
            rd!(zp, z_uid) as u32,
            rd!(zp, z_gid) as u32,
            rest,
            cr,
        )?;
    }
    // A file to execute needs an execute bit, even for the superuser.
    if accmode & VEXEC != 0 && !is_dir(zp) && rd!(zp, z_mode) & 0o111 == 0 {
        return Err(Errno::EACCES);
    }
    Ok(())
}
