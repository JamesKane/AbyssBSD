// SPDX-License-Identifier: BSD-2-Clause
//! A znode's list read and set through the system calls (docs/storage/zfs.md §8.6):
//! `zfs_freebsd_getacl`, `zfs_freebsd_setacl` and `zfs_freebsd_aclcheck`, with `zfs_getacl`
//! under its C name for `zfs_getsecattr`, and the conversions between ZFS's entries (`ace_t`)
//! and FreeBSD's (`struct acl_entry`), `acl_from_aces` and `aces_from_acl`.
//!
//! Behavior reference: sys/contrib/openzfs/module/os/freebsd/zfs/zfs_vnops_os.c,
//! zfs/zfs_acl.c (`zfs_getacl`, `zfs_copy_fuid_2_ace`), and spl/spl_acl.c (Copyright (c)
//! 2008, 2009 Edward Tomasz Napierała), whose tables are the ones below.

use alloc::vec::Vec;
use core::ffi::{c_int, c_void};
use core::ptr::null_mut;

use abi::acl::{
    ACL_APPEND_DATA, ACL_DELETE, ACL_DELETE_CHILD, ACL_ENTRY_DIRECTORY_INHERIT,
    ACL_ENTRY_FAILED_ACCESS, ACL_ENTRY_FILE_INHERIT, ACL_ENTRY_INHERIT_ONLY, ACL_ENTRY_INHERITED,
    ACL_ENTRY_NO_PROPAGATE_INHERIT, ACL_ENTRY_SUCCESSFUL_ACCESS, ACL_ENTRY_TYPE_ALARM,
    ACL_ENTRY_TYPE_ALLOW, ACL_ENTRY_TYPE_AUDIT, ACL_ENTRY_TYPE_DENY, ACL_EVERYONE, ACL_EXECUTE,
    ACL_GROUP, ACL_GROUP_OBJ, ACL_MAX_ENTRIES, ACL_READ_ACL, ACL_READ_ATTRIBUTES, ACL_READ_DATA,
    ACL_READ_NAMED_ATTRS, ACL_SYNCHRONIZE, ACL_UNDEFINED_ID, ACL_USER, ACL_USER_OBJ, ACL_WRITE_ACL,
    ACL_WRITE_ATTRIBUTES, ACL_WRITE_DATA, ACL_WRITE_NAMED_ATTRS, ACL_WRITE_OWNER, AclEntry,
};
use abi::errno::Errno;
use vfs::Cred;
use vfs::acl::{Acl, Type};
use vfs::acl_nfs4::Nfs4Acl;

use super::acl::*;
use super::aclset::{
    DIRECTORY_INHERIT, FILE_INHERIT, INHERITED, MAX_ACL_ENTRIES, NO_PROPAGATE, VSA_ACE,
    VSA_ACE_ACLFLAGS, VSA_ACECNT, VSecAttr,
};
use super::sys::*;
use super::zfsvfs::errno;

/// `vsa_mask`'s `VSA_ACE_ALLTYPES`: object entries too.
const VSA_ACE_ALLTYPES: u32 = 0x100;
/// `vsa_aclflags`' bits, from the znode's flags.
const ACL_AUTO_INHERIT: u32 = 0x1;
const ACL_PROTECTED: u32 = 0x2;
const ACL_DEFAULTED: u32 = 0x4;
/// The znode's list flags (`zfs_znode.h`).
const PF_ACL_PROTECTED: u64 = 0x10;
const PF_ACL_DEFAULTED: u64 = 0x20;
const PF_ACL_AUTO_INHERIT: u64 = 0x40;
/// `ace_t`'s other flags (`sys/acl.h`).
const SUCCESSFUL_ACCESS: u16 = 0x10;
const FAILED_ACCESS: u16 = 0x20;
/// `sizeof (ace_t)`; an `ace_object_t` adds the object entry's two identifiers.
const ACE_T: usize = 12;
/// `zfs_fuid_type_t`'s entry kinds.
const ZFS_ACE_USER: c_int = 2;
const ZFS_ACE_GROUP: c_int = 3;

/// `spl_acl.c`'s `perms`: ZFS's access bits and FreeBSD's.
const PERMS: &[(u32, u32)] = &[
    (READ_DATA, ACL_READ_DATA),
    (WRITE_DATA, ACL_WRITE_DATA),
    (EXECUTE, ACL_EXECUTE),
    (APPEND_DATA, ACL_APPEND_DATA),
    (DELETE_CHILD, ACL_DELETE_CHILD),
    (DELETE, ACL_DELETE),
    (READ_ATTRIBUTES, ACL_READ_ATTRIBUTES),
    (WRITE_ATTRIBUTES, ACL_WRITE_ATTRIBUTES),
    (READ_NAMED_ATTRS, ACL_READ_NAMED_ATTRS),
    (WRITE_NAMED_ATTRS, ACL_WRITE_NAMED_ATTRS),
    (READ_ACL, ACL_READ_ACL),
    (WRITE_ACL, ACL_WRITE_ACL),
    (WRITE_OWNER, ACL_WRITE_OWNER),
    (SYNCHRONIZE, ACL_SYNCHRONIZE),
];

/// `spl_acl.c`'s `flags`: ZFS's entry flags and FreeBSD's.
const FLAGS: &[(u16, u16)] = &[
    (FILE_INHERIT, ACL_ENTRY_FILE_INHERIT),
    (DIRECTORY_INHERIT, ACL_ENTRY_DIRECTORY_INHERIT),
    (NO_PROPAGATE, ACL_ENTRY_NO_PROPAGATE_INHERIT),
    (INHERIT_ONLY, ACL_ENTRY_INHERIT_ONLY),
    (INHERITED, ACL_ENTRY_INHERITED),
    (SUCCESSFUL_ACCESS, ACL_ENTRY_SUCCESSFUL_ACCESS),
    (FAILED_ACCESS, ACL_ENTRY_FAILED_ACCESS),
];

fn bsd_perms(zfs: u32) -> u32 {
    PERMS
        .iter()
        .filter(|&&(z, _)| zfs & z != 0)
        .fold(0, |b, &(_, bsd)| b | bsd)
}

fn zfs_perms(bsd: u32) -> u32 {
    PERMS
        .iter()
        .filter(|&&(_, b)| bsd & b != 0)
        .fold(0, |z, &(zfs, _)| z | zfs)
}

fn bsd_flags(zfs: u16) -> u16 {
    FLAGS
        .iter()
        .filter(|&&(z, _)| zfs & z != 0)
        .fold(0, |b, &(_, bsd)| b | bsd)
}

fn zfs_flags(bsd: u16) -> u16 {
    FLAGS
        .iter()
        .filter(|&&(_, b)| bsd & b != 0)
        .fold(0, |z, &(zfs, _)| z | zfs)
}

/// One `ace_t` as `zfs_getacl` lays it out: `a_who`, `a_access_mask`, `a_flags`, `a_type`.
fn put_ace(out: &mut Vec<u8>, who: u32, mask: u32, flags: u16, kind: u16) {
    out.extend_from_slice(&who.to_ne_bytes());
    out.extend_from_slice(&mask.to_ne_bytes());
    out.extend_from_slice(&flags.to_ne_bytes());
    out.extend_from_slice(&kind.to_ne_bytes());
}

fn is_object(kind: u16) -> bool {
    matches!(
        kind,
        ALLOWED_OBJECT | DENIED_OBJECT | AUDIT_OBJECT | ALARM_OBJECT
    )
}

/// `zfs_getacl`: the znode's list as `ace_t` entries (`VSA_ACE`, in memory of
/// `kmem_alloc`'s that the caller frees), their count (`VSA_ACECNT`) and its flags
/// (`VSA_ACE_ACLFLAGS`), the caller allowed to read it unless `skipaclchk`. An object entry
/// is left out unless `VSA_ACE_ALLTYPES` asks for it, and then takes an `ace_object_t`.
///
/// FreeBSD counts the stored entries without `ZFS_ACL_OBJ_ACE` and then leaves out an object
/// entry all the same, handing back entries it did not write; here the count is what is
/// written.
///
/// # Safety
/// `zp` is a live znode whose file system is entered; `vsecp` points to a `vsecattr_t`; `cr`
/// is a live credential.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn zfs_getacl(
    zp: *mut Znode,
    vsecp: *mut VSecAttr,
    skipaclchk: Bool,
    cr: *mut c_void,
) -> c_int {
    // SAFETY: the caller's contract.
    match unsafe { getacl(zp, &mut *vsecp, skipaclchk != 0, cr) } {
        Ok(()) => 0,
        Err(e) => e as c_int,
    }
}

/// [`zfs_getacl`].
///
/// # Safety
/// As [`zfs_getacl`].
unsafe fn getacl(
    zp: *mut Znode,
    vsec: &mut VSecAttr,
    skipaclchk: bool,
    cr: *mut c_void,
) -> Result<(), Errno> {
    let mask = vsec.vsa_mask & (VSA_ACE | VSA_ACECNT | VSA_ACE_ACLFLAGS | VSA_ACE_ALLTYPES);
    if mask == 0 {
        return Err(Errno::ENOSYS);
    }
    // SAFETY: the caller's contract.
    unsafe { zaccess(zp, READ_ACL, 0, skipaclchk, cr.cast_const().cast()) }?;
    // SAFETY: the caller's contract.
    let list = unsafe { read_list(zp) }?;
    let z = rd!(zp, z_zfsvfs);
    let all = mask & VSA_ACE_ALLTYPES != 0;
    let fuid = list.version != 0;
    let mut out = Vec::new();
    let mut count = 0usize;
    for ace in &list.aces {
        if fuid && is_object(ace.kind) && !all {
            continue;
        }
        // A version 0 list keeps its names as stored; a FUID list's names are mapped, the
        // owner@, group@ and everyone@ entries' as stored.
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_possible_wrap,
            clippy::cast_sign_loss,
            reason = "`(uid_t)(int64_t)who`, as FreeBSD's copy has it"
        )]
        let who = match ace.flags & TYPE_FLAGS {
            OWNER | OWNING_GROUP | EVERYONE => ace.who as i64 as u32,
            t if fuid => {
                let kind = if t & IDENTIFIER_GROUP != 0 {
                    ZFS_ACE_GROUP
                } else {
                    ZFS_ACE_USER
                };
                // SAFETY: the file system is entered; `cr` is live.
                unsafe { zfs_fuid_map_id(z, ace.who, cr, kind) }
            }
            _ => ace.who as u32,
        };
        put_ace(&mut out, who, ace.mask, ace.flags, ace.kind);
        if fuid && is_object(ace.kind) {
            out.extend_from_slice(&ace.data);
        }
        count += 1;
    }
    if mask & VSA_ACECNT != 0 {
        vsec.vsa_aclcnt = c_int::try_from(count).map_err(|_| Errno::EINVAL)?;
    }
    if mask & VSA_ACE != 0 {
        let size = out.len().max(1);
        // SAFETY: an allocation of `size` bytes, which may sleep; the caller frees it with
        // `vsa_aclentsz`.
        let buf = unsafe { zfs_kmem_alloc(size, KM_SLEEP) };
        // SAFETY: `buf` holds `size >= out.len()` bytes, apart from `out`.
        unsafe { core::ptr::copy_nonoverlapping(out.as_ptr(), buf, out.len()) };
        vsec.vsa_aclentp = buf.cast();
        vsec.vsa_aclentsz = size;
    }
    if mask & VSA_ACE_ACLFLAGS != 0 {
        let pflags = rd!(zp, z_pflags);
        vsec.vsa_aclflags = 0;
        if pflags & PF_ACL_DEFAULTED != 0 {
            vsec.vsa_aclflags |= ACL_DEFAULTED;
        }
        if pflags & PF_ACL_PROTECTED != 0 {
            vsec.vsa_aclflags |= ACL_PROTECTED;
        }
        if pflags & PF_ACL_AUTO_INHERIT != 0 {
            vsec.vsa_aclflags |= ACL_AUTO_INHERIT;
        }
    }
    Ok(())
}

/// `acl_from_aces`: `zfs_getacl`'s `ace_t` entries as a FreeBSD list. An empty list or one
/// of more than `ACL_MAX_ENTRIES` is refused (`EINVAL`), as FreeBSD's is; an entry of a kind
/// FreeBSD's lists have no word for (a compound or callback entry, which the reader lets
/// through) is refused too, where FreeBSD's would panic.
fn acl_from_aces(aces: &[u8]) -> Result<Acl, Errno> {
    let n = aces.len() / ACE_T;
    if !(1..=ACL_MAX_ENTRIES).contains(&n) {
        return Err(Errno::EINVAL);
    }
    let mut entries = Vec::with_capacity(n);
    for raw in aces.as_chunks::<ACE_T>().0 {
        let who = u32::from_ne_bytes([raw[0], raw[1], raw[2], raw[3]]);
        let mask = u32::from_ne_bytes([raw[4], raw[5], raw[6], raw[7]]);
        let flags = u16::from_ne_bytes([raw[8], raw[9]]);
        let kind = u16::from_ne_bytes([raw[10], raw[11]]);
        let tag = if flags & OWNER != 0 {
            ACL_USER_OBJ
        } else if flags & GROUP != 0 {
            ACL_GROUP_OBJ
        } else if flags & EVERYONE != 0 {
            ACL_EVERYONE
        } else if flags & IDENTIFIER_GROUP != 0 {
            ACL_GROUP
        } else {
            ACL_USER
        };
        let entry_type = match kind {
            ALLOW => ACL_ENTRY_TYPE_ALLOW,
            DENY => ACL_ENTRY_TYPE_DENY,
            AUDIT => ACL_ENTRY_TYPE_AUDIT,
            ALARM => ACL_ENTRY_TYPE_ALARM,
            _ => return Err(Errno::EINVAL),
        };
        entries.push(AclEntry {
            ae_tag: tag,
            ae_id: if tag == ACL_USER || tag == ACL_GROUP {
                who
            } else {
                ACL_UNDEFINED_ID
            },
            ae_perm: bsd_perms(mask),
            ae_entry_type: entry_type,
            ae_flags: bsd_flags(flags),
        });
    }
    Ok(Acl(entries))
}

/// `aces_from_acl`: a FreeBSD list as `ace_t` entries for `zfs_setsecattr`. The list was
/// checked (`acl_nfs4_check`), so every entry's type is one of the four.
fn aces_from_acl(acl: &Acl) -> Vec<u8> {
    let mut out = Vec::with_capacity(acl.0.len() * ACE_T);
    for e in &acl.0 {
        let who_flags = match e.ae_tag {
            ACL_USER_OBJ => OWNER,
            ACL_GROUP_OBJ => GROUP | IDENTIFIER_GROUP,
            ACL_GROUP => IDENTIFIER_GROUP,
            ACL_EVERYONE => EVERYONE,
            _ => 0,
        };
        let kind = match e.ae_entry_type {
            ACL_ENTRY_TYPE_DENY => DENY,
            ACL_ENTRY_TYPE_ALARM => ALARM,
            ACL_ENTRY_TYPE_AUDIT => AUDIT,
            _ => ALLOW,
        };
        put_ace(
            &mut out,
            e.ae_id,
            zfs_perms(e.ae_perm),
            who_flags | zfs_flags(e.ae_flags),
            kind,
        );
    }
    out
}

/// `zfs_freebsd_getacl`: the list, of type `ACL_TYPE_NFS4` only.
///
/// # Safety
/// `zp` is a live znode held by the caller's vnode.
pub(crate) unsafe fn get(zp: *mut Znode, cred: &Cred, ty: Type) -> Result<Acl, Errno> {
    if ty != Type::Nfs4 {
        return Err(Errno::EINVAL);
    }
    let mut v = VSecAttr {
        vsa_mask: VSA_ACE | VSA_ACECNT,
        vsa_aclcnt: 0,
        vsa_aclentp: null_mut(),
        vsa_dfaclcnt: 0,
        vsa_dfaclentp: null_mut(),
        vsa_aclentsz: 0,
        vsa_aclflags: 0,
    };
    let cr = core::ptr::from_ref(cred).cast_mut().cast();
    // SAFETY: the caller's contract; `zfs_getsecattr` enters the file system itself.
    let error = unsafe { zfs_getsecattr(zp, &raw mut v, 0, cr) };
    if error != 0 {
        return Err(errno(error));
    }
    let r = if v.vsa_aclentp.is_null() {
        Err(Errno::EINVAL)
    } else {
        let n = usize::try_from(v.vsa_aclcnt).unwrap_or(0);
        let len = (n * ACE_T).min(v.vsa_aclentsz);
        // SAFETY: `zfs_getacl` wrote `vsa_aclcnt` entries of `ace_t` (no object entries, which
        // were not asked for) into `vsa_aclentsz` bytes at `vsa_aclentp`.
        let bytes = unsafe { core::slice::from_raw_parts(v.vsa_aclentp.cast::<u8>(), len) };
        acl_from_aces(bytes)
    };
    if !v.vsa_aclentp.is_null() {
        // SAFETY: `zfs_getacl`'s allocation, of `vsa_aclentsz` bytes, freed once.
        unsafe { zfs_kmem_free(v.vsa_aclentp.cast(), v.vsa_aclentsz) };
    }
    r
}

/// `zfs_freebsd_setacl`: the list set, of type `ACL_TYPE_NFS4` only, after FreeBSD's checks:
/// some entries and at most `MAX_ACL_ENTRIES`; room for `chmod` to split every entry and add
/// six (`ENOSPC`); `acl_nfs4_check`.
///
/// # Safety
/// `zp` is a live znode held by the caller's vnode, locked for writing.
pub(crate) unsafe fn set(
    zp: *mut Znode,
    cred: &Cred,
    ty: Type,
    acl: Option<&Acl>,
) -> Result<(), Errno> {
    if ty != Type::Nfs4 {
        return Err(Errno::EINVAL);
    }
    let acl = acl.ok_or(Errno::EINVAL)?;
    let n = acl.0.len();
    if n < 1 || n > usize::try_from(MAX_ACL_ENTRIES).unwrap_or(0) {
        return Err(Errno::EINVAL);
    }
    if n * 2 + 6 > ACL_MAX_ENTRIES {
        return Err(Errno::ENOSPC);
    }
    let dir = rd!(zp, z_mode) & abi::stat::S_IFMT == abi::stat::S_IFDIR;
    vfs::acl_nfs4::check(&Nfs4Acl(acl.0.clone()), dir)?;
    let mut aces = aces_from_acl(acl);
    let mut v = VSecAttr {
        vsa_mask: VSA_ACE,
        vsa_aclcnt: c_int::try_from(n).map_err(|_| Errno::EINVAL)?,
        vsa_aclentp: aces.as_mut_ptr().cast(),
        vsa_dfaclcnt: 0,
        vsa_dfaclentp: null_mut(),
        vsa_aclentsz: aces.len(),
        vsa_aclflags: 0,
    };
    let cr = core::ptr::from_ref(cred).cast_mut().cast();
    // SAFETY: the caller's contract; `aces` lives across the call, which enters the file
    // system itself (`zfs_setsecattr`, then `zfs_setacl`).
    let error = unsafe { zfs_setsecattr(zp, &raw mut v, 0, cr) };
    if error != 0 {
        return Err(errno(error));
    }
    Ok(())
}

/// `zfs_freebsd_aclcheck`: not offered.
pub(crate) fn check() -> Result<(), Errno> {
    Err(Errno::EOPNOTSUPP)
}
