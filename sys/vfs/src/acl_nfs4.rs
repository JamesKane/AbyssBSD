// SPDX-License-Identifier: BSD-2-Clause
//! NFSv4 access control lists: the rules every file system that keeps them
//! shares. Whether an ACL is valid, the ACL a mode stands for and the mode
//! an ACL stands for, what a new file inherits from its directory, and
//! whether a credential may access a node under one.
//!
//! These follow the PSARC/2010/029 semantics, FreeBSD's default
//! (`vfs.acl_nfs4_old_semantics` = 0); the older draft semantics
//! (draft-ietf-nfsv4-minorversion1-03) are not offered, apart from the
//! "canonical six" trivial ACL [`is_trivial`] still recognizes.
//!
//! Behavior reference: sys/kern/subr_acl_nfs4.c (FreeBSD 15.1).

use alloc::vec::Vec;

use abi::acl::{
    ACL_APPEND_DATA, ACL_DELETE, ACL_DELETE_CHILD, ACL_ENTRY_DIRECTORY_INHERIT,
    ACL_ENTRY_FILE_INHERIT, ACL_ENTRY_INHERIT_ONLY, ACL_ENTRY_INHERITED,
    ACL_ENTRY_NO_PROPAGATE_INHERIT, ACL_ENTRY_TYPE_ALLOW, ACL_ENTRY_TYPE_DENY, ACL_EVERYONE,
    ACL_EXECUTE, ACL_GROUP, ACL_GROUP_OBJ, ACL_MAX_ENTRIES, ACL_READ_ACL, ACL_READ_ATTRIBUTES,
    ACL_READ_DATA, ACL_READ_NAMED_ATTRS, ACL_SYNCHRONIZE, ACL_UNDEFINED_ID, ACL_USER, ACL_USER_OBJ,
    ACL_WRITE_ACL, ACL_WRITE_ATTRIBUTES, ACL_WRITE_DATA, ACL_WRITE_NAMED_ATTRS, ACL_WRITE_OWNER,
    AclEntry,
};
use abi::errno::Errno;
use security::{Cred, Priv};

use crate::node::Kind;
use crate::ops::{VEXEC, VREAD, VWRITE};

// The rest of FreeBSD's access mode bits (`accmode_t`, sys/sys/vnode.h).

/// Being the file's owner.
pub const VADMIN: u32 = 0o10000;
/// Permission to write only at the end; a modifier of `VWRITE`.
pub const VAPPEND: u32 = 0o40000;
/// Refuse only what a deny entry refuses: an access no entry allows, but
/// none denies, is let through.
pub const VEXPLICIT_DENY: u32 = 0o100000;
/// Reading named attributes (unused).
pub const VREAD_NAMED_ATTRS: u32 = 0o200000;
/// Writing named attributes (unused).
pub const VWRITE_NAMED_ATTRS: u32 = 0o400000;
/// Removing an entry of a directory.
pub const VDELETE_CHILD: u32 = 0o1000000;
/// Permission to stat(2).
pub const VREAD_ATTRIBUTES: u32 = 0o2000000;
/// Changing the access, modification, and change times.
pub const VWRITE_ATTRIBUTES: u32 = 0o4000000;
/// Removing the node itself.
pub const VDELETE: u32 = 0o10000000;
/// Reading the ACL and the mode.
pub const VREAD_ACL: u32 = 0o20000000;
/// Changing the ACL or the mode.
pub const VWRITE_ACL: u32 = 0o40000000;
/// Changing the owner.
pub const VWRITE_OWNER: u32 = 0o100000000;
/// Synchronous access (unused).
pub const VSYNCHRONIZE: u32 = 0o200000000;
/// What only the owner was traditionally granted (`VADMIN_PERMS`).
pub const VADMIN_PERMS: u32 = VADMIN | VWRITE_ATTRIBUTES | VWRITE_ACL | VWRITE_OWNER;
/// What everyone was traditionally granted (`VSTAT_PERMS`).
pub const VSTAT_PERMS: u32 = VREAD_ATTRIBUTES | VREAD_ACL;
/// What changes the file in any way (`VMODIFY_PERMS`).
pub const VMODIFY_PERMS: u32 = VWRITE | VAPPEND | VADMIN_PERMS | VDELETE_CHILD | VDELETE;

// sys/sys/acl.h constants the application binary interface crate does not
// carry.

/// Flags no file system implements yet (audit and alarm entries).
const ACL_ENTRY_SUCCESSFUL_ACCESS: u16 = 0x0010;
const ACL_ENTRY_FAILED_ACCESS: u16 = 0x0020;
/// Every entry flag there is (`ACL_FLAGS_BITS`).
const ACL_FLAGS_BITS: u16 = ACL_ENTRY_FILE_INHERIT
    | ACL_ENTRY_DIRECTORY_INHERIT
    | ACL_ENTRY_NO_PROPAGATE_INHERIT
    | ACL_ENTRY_INHERIT_ONLY
    | ACL_ENTRY_SUCCESSFUL_ACCESS
    | ACL_ENTRY_FAILED_ACCESS
    | ACL_ENTRY_INHERITED;
/// Every NFSv4 permission there is (`ACL_FULL_SET`, `ACL_NFS4_PERM_BITS`).
const ACL_NFS4_PERM_BITS: u32 = ACL_READ_DATA
    | ACL_WRITE_DATA
    | ACL_APPEND_DATA
    | ACL_READ_NAMED_ATTRS
    | ACL_WRITE_NAMED_ATTRS
    | ACL_EXECUTE
    | ACL_DELETE_CHILD
    | ACL_READ_ATTRIBUTES
    | ACL_WRITE_ATTRIBUTES
    | ACL_DELETE
    | ACL_READ_ACL
    | ACL_WRITE_ACL
    | ACL_WRITE_OWNER
    | ACL_SYNCHRONIZE;
/// The mode bits an ACL does not speak for (`ACL_PRESERVE_MASK`).
const ACL_PRESERVE_MASK: u16 = !0o777;

// Mode bits (sys/sys/stat.h).
const S_IRUSR: u16 = 0o400;
const S_IWUSR: u16 = 0o200;
const S_IXUSR: u16 = 0o100;
const S_IRGRP: u16 = 0o040;
const S_IWGRP: u16 = 0o020;
const S_IXGRP: u16 = 0o010;
const S_IROTH: u16 = 0o004;
const S_IWOTH: u16 = 0o002;
const S_IXOTH: u16 = 0o001;

/// Permissions every class is given in a trivial ACL.
const ALWAYS: u32 = ACL_READ_ACL | ACL_READ_ATTRIBUTES | ACL_READ_NAMED_ATTRS | ACL_SYNCHRONIZE;
/// Permissions only the owner is given in a trivial ACL, and which no
/// entry ever inherits as an allow.
const OWNER_ONLY: u32 =
    ACL_WRITE_ACL | ACL_WRITE_OWNER | ACL_WRITE_ATTRIBUTES | ACL_WRITE_NAMED_ATTRS;

/// An NFSv4 ACL: its entries, in order. Their number is not bounded here;
/// [`check`] refuses one past `ACL_MAX_ENTRIES`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Nfs4Acl(pub Vec<AclEntry>);

/// An entry without an id or flags.
const fn entry(tag: u32, perm: u32, entry_type: u16) -> AclEntry {
    AclEntry {
        ae_tag: tag,
        ae_id: ACL_UNDEFINED_ID,
        ae_perm: perm,
        ae_entry_type: entry_type,
        ae_flags: 0,
    }
}

/// Whether an entry takes part in access decisions and in the mode: an
/// allow or deny entry that applies to this node, not only to its
/// children.
const fn effective(e: &AclEntry) -> bool {
    (e.ae_entry_type == ACL_ENTRY_TYPE_ALLOW || e.ae_entry_type == ACL_ENTRY_TYPE_DENY)
        && e.ae_flags & ACL_ENTRY_INHERIT_ONLY == 0
}

/// The NFSv4 permissions mode bits `r`, `w`, and `x` (one class's, in the
/// low three bits) stand for.
fn perms_of(class: u16) -> u32 {
    let mut p = 0;
    if class & 0o4 != 0 {
        p |= ACL_READ_DATA;
    }
    if class & 0o2 != 0 {
        p |= ACL_WRITE_DATA | ACL_APPEND_DATA;
    }
    if class & 0o1 != 0 {
        p |= ACL_EXECUTE;
    }
    p
}

/// Whether `acl` is a valid NFSv4 ACL for a directory or not
/// (`acl_nfs4_check`): `EINVAL` if it is empty or past `ACL_MAX_ENTRIES`,
/// or for any entry with an unknown tag, an id where none belongs (or none
/// where one does), an unknown permission, a type other than allow or
/// deny, an unknown or unimplemented flag, or, on anything but a
/// directory, an inheritance flag.
pub fn check(acl: &Nfs4Acl, is_directory: bool) -> Result<(), Errno> {
    if acl.0.is_empty() || acl.0.len() > ACL_MAX_ENTRIES {
        return Err(Errno::EINVAL);
    }
    for e in &acl.0 {
        let named = match e.ae_tag {
            ACL_USER_OBJ | ACL_GROUP_OBJ | ACL_EVERYONE => false,
            ACL_USER | ACL_GROUP => true,
            _ => return Err(Errno::EINVAL),
        };
        if named == (e.ae_id == ACL_UNDEFINED_ID) {
            return Err(Errno::EINVAL);
        }
        if e.ae_perm & !ACL_NFS4_PERM_BITS != 0 {
            return Err(Errno::EINVAL);
        }
        // Audit and alarm entries are refused for now.
        if e.ae_entry_type != ACL_ENTRY_TYPE_ALLOW && e.ae_entry_type != ACL_ENTRY_TYPE_DENY {
            return Err(Errno::EINVAL);
        }
        if e.ae_flags & !ACL_FLAGS_BITS != 0 {
            return Err(Errno::EINVAL);
        }
        if e.ae_flags & (ACL_ENTRY_SUCCESSFUL_ACCESS | ACL_ENTRY_FAILED_ACCESS) != 0 {
            return Err(Errno::EINVAL);
        }
        if !is_directory
            && e.ae_flags
                & (ACL_ENTRY_FILE_INHERIT
                    | ACL_ENTRY_DIRECTORY_INHERIT
                    | ACL_ENTRY_NO_PROPAGATE_INHERIT
                    | ACL_ENTRY_INHERIT_ONLY)
                != 0
        {
            return Err(Errno::EINVAL);
        }
    }
    Ok(())
}

/// The ACL mode `mode` stands for (`acl_nfs4_trivial_from_mode`): what
/// getfacl shows for a file without one. Only the permission bits count;
/// `file_owner_id` is unused (FreeBSD's takes none), kept so the callers
/// read like the other functions here.
pub fn trivial_from_mode(mode: u16, _file_owner_id: u32) -> Nfs4Acl {
    compute_inherited_acl_psarc(None, mode, false)
}

/// `acl` brought in line with a new mode, as chmod does
/// (`acl_nfs4_sync_acl_from_mode`). Under the PSARC/2010/029 semantics the
/// old entries are dropped: it becomes [`trivial_from_mode`]'s ACL.
/// `file_owner_id` only mattered to the older draft semantics.
pub fn sync_acl_from_mode(acl: &mut Nfs4Acl, mode: u16, _file_owner_id: u32) {
    *acl = trivial_from_mode(mode, ACL_UNDEFINED_ID);
}

/// The permission bits `acl` makes the mode, the rest of `*mode` kept
/// (`acl_nfs4_sync_mode_from_acl`). Each of the owner's, the group's, and
/// others' read, write, and execute bits is decided by the first effective
/// owner@, group@, or everyone@ entry naming that permission (everyone@
/// deciding all three classes): set if it allows, clear if it denies.
/// Named users and groups do not count.
pub fn sync_mode_from_acl(mode: &mut u16, acl: &Nfs4Acl) {
    // The read, write, and execute bits of each class, highest first.
    const BITS: [(u32, [u16; 3]); 3] = [
        (ACL_READ_DATA, [S_IRUSR, S_IRGRP, S_IROTH]),
        (ACL_WRITE_DATA, [S_IWUSR, S_IWGRP, S_IWOTH]),
        (ACL_EXECUTE, [S_IXUSR, S_IXGRP, S_IXOTH]),
    ];
    let mut new: u16 = 0;
    let mut seen: u16 = 0;
    for e in acl.0.iter().filter(|e| effective(e)) {
        // Which classes the entry speaks for.
        let classes: &[usize] = match e.ae_tag {
            ACL_USER_OBJ => &[0],
            ACL_GROUP_OBJ => &[1],
            ACL_EVERYONE => &[0, 1, 2],
            _ => continue,
        };
        for (perm, bits) in BITS {
            if e.ae_perm & perm == 0 {
                continue;
            }
            for &c in classes {
                let bit = bits[c];
                if seen & bit == 0 {
                    seen |= bit;
                    if e.ae_entry_type == ACL_ENTRY_TYPE_ALLOW {
                        new |= bit;
                    }
                }
            }
        }
    }
    *mode = new | (*mode & ACL_PRESERVE_MASK);
}

/// The "canonical six" trivial ACL of the draft semantics: what
/// `acl_nfs4_sync_acl_from_mode_draft` makes of an empty ACL.
fn canonical_six(mode: u16) -> Nfs4Acl {
    let mut a = [
        entry(ACL_USER_OBJ, 0, ACL_ENTRY_TYPE_DENY),
        entry(ACL_USER_OBJ, OWNER_ONLY, ACL_ENTRY_TYPE_ALLOW),
        entry(ACL_GROUP_OBJ, 0, ACL_ENTRY_TYPE_DENY),
        entry(ACL_GROUP_OBJ, 0, ACL_ENTRY_TYPE_ALLOW),
        entry(ACL_EVERYONE, OWNER_ONLY, ACL_ENTRY_TYPE_DENY),
        entry(ACL_EVERYONE, ALWAYS, ACL_ENTRY_TYPE_ALLOW),
    ];
    // Each class's bits go to its allow entry if set, its deny if not.
    for (class, shift) in [6u16, 3, 0].into_iter().enumerate() {
        let bits = mode >> shift;
        for p in [0o4, 0o2, 0o1] {
            let i = class * 2 + usize::from(bits & p != 0);
            a[i].ae_perm |= perms_of(p);
        }
    }
    Nfs4Acl(a.to_vec())
}

/// Whether `acl` says no more than the mode it stands for, so a file
/// system need not keep it (`acl_nfs4_is_trivial`): it is the ACL
/// [`trivial_from_mode`] makes of that mode, or the draft semantics'
/// "canonical six" for it.
pub fn is_trivial(acl: &Nfs4Acl, _file_owner_id: u32) -> bool {
    if acl.0.len() > 6 {
        return false;
    }
    let mut mode = 0;
    sync_mode_from_acl(&mut mode, acl);
    *acl == trivial_from_mode(mode, ACL_UNDEFINED_ID) || *acl == canonical_six(mode)
}

/// The entries of `parent` a new file or directory inherits, appended to
/// `child` (`acl_nfs4_inherit_entries`). owner@, group@, and everyone@
/// entries are never inherited; an inherited allow entry loses the
/// owner-only permissions and those the new mode's group bits do not
/// grant.
fn inherit_entries(parent: &Nfs4Acl, child: &mut Vec<AclEntry>, mode: u16, is_directory: bool) {
    for p in &parent.0 {
        let flags = p.ae_flags;
        if matches!(p.ae_tag, ACL_USER_OBJ | ACL_GROUP_OBJ | ACL_EVERYONE) {
            continue;
        }
        // Not inheritable at all.
        if flags & (ACL_ENTRY_DIRECTORY_INHERIT | ACL_ENTRY_FILE_INHERIT) == 0 {
            continue;
        }
        // A file, but the entry is not for files.
        if !is_directory && flags & ACL_ENTRY_FILE_INHERIT == 0 {
            continue;
        }
        // A directory, but the entry is only for files and would not
        // propagate to any file in it.
        if is_directory
            && flags & ACL_ENTRY_DIRECTORY_INHERIT == 0
            && flags & ACL_ENTRY_NO_PROPAGATE_INHERIT != 0
        {
            continue;
        }
        let mut e = *p;
        e.ae_flags &= !ACL_ENTRY_INHERIT_ONLY;
        e.ae_flags |= ACL_ENTRY_INHERITED;
        if e.ae_entry_type == ACL_ENTRY_TYPE_ALLOW || e.ae_entry_type == ACL_ENTRY_TYPE_DENY {
            // It stops here: the inheritance flags go.
            if e.ae_flags & ACL_ENTRY_NO_PROPAGATE_INHERIT != 0 || !is_directory {
                e.ae_flags &= !(ACL_ENTRY_NO_PROPAGATE_INHERIT
                    | ACL_ENTRY_FILE_INHERIT
                    | ACL_ENTRY_DIRECTORY_INHERIT
                    | ACL_ENTRY_INHERIT_ONLY);
            }
            // A directory passes an entry for files on, without it
            // applying to the directory itself.
            if is_directory
                && e.ae_flags & ACL_ENTRY_FILE_INHERIT != 0
                && e.ae_flags & ACL_ENTRY_DIRECTORY_INHERIT == 0
            {
                e.ae_flags |= ACL_ENTRY_INHERIT_ONLY;
            }
            if e.ae_entry_type == ACL_ENTRY_TYPE_ALLOW && e.ae_flags & ACL_ENTRY_INHERIT_ONLY == 0 {
                e.ae_perm &= !OWNER_ONLY;
                if mode & S_IRGRP == 0 {
                    e.ae_perm &= !ACL_READ_DATA;
                }
                if mode & S_IWGRP == 0 {
                    e.ae_perm &= !(ACL_WRITE_DATA | ACL_APPEND_DATA);
                }
                if mode & S_IXGRP == 0 {
                    e.ae_perm &= !ACL_EXECUTE;
                }
            }
        }
        child.push(e);
    }
}

/// The PSARC/2010/029 ACL of a new node (`acl_nfs4_compute_inherited_acl_
/// psarc`), or with no parent the trivial ACL: deny entries for what a
/// class's mode bits withhold that a later class's grant, then the
/// inherited entries, then owner@, group@, and everyone@ allows.
fn compute_inherited_acl_psarc(parent: Option<&Nfs4Acl>, mode: u16, is_directory: bool) -> Nfs4Acl {
    let user_allow = ALWAYS | OWNER_ONLY | perms_of(mode >> 6);
    let group_allow = ALWAYS | perms_of(mode >> 3);
    let everyone_allow = ALWAYS | perms_of(mode);

    let user_deny = (group_allow | everyone_allow) & !user_allow;
    let group_deny = everyone_allow & !group_allow;
    let user_allow_first = group_deny & !user_deny;

    let mut v = Vec::new();
    if user_allow_first != 0 {
        v.push(entry(ACL_USER_OBJ, user_allow_first, ACL_ENTRY_TYPE_ALLOW));
    }
    if user_deny != 0 {
        v.push(entry(ACL_USER_OBJ, user_deny, ACL_ENTRY_TYPE_DENY));
    }
    if group_deny != 0 {
        v.push(entry(ACL_GROUP_OBJ, group_deny, ACL_ENTRY_TYPE_DENY));
    }
    if let Some(p) = parent {
        inherit_entries(p, &mut v, mode, is_directory);
    }
    v.push(entry(ACL_USER_OBJ, user_allow, ACL_ENTRY_TYPE_ALLOW));
    v.push(entry(ACL_GROUP_OBJ, group_allow, ACL_ENTRY_TYPE_ALLOW));
    v.push(entry(ACL_EVERYONE, everyone_allow, ACL_ENTRY_TYPE_ALLOW));
    Nfs4Acl(v)
}

/// The ACL of a node created with `mode` in a directory whose ACL is
/// `parent` (`acl_nfs4_compute_inherited_acl`): the mode's trivial ACL
/// with `parent`'s inheritable entries for a file or a directory placed
/// before its allow entries, those masked by the mode's group bits.
///
/// Nothing bounds the result: a parent with over `ACL_MAX_ENTRIES` - 6
/// inheritable entries gives one [`check`] refuses. UFS keeps a stored ACL
/// to (`ACL_MAX_ENTRIES` - 6) / 2 entries, so it does not happen there.
pub fn compute_inherited_acl(
    parent: &Nfs4Acl,
    mode: u16,
    _file_owner_id: u32,
    is_directory: bool,
) -> Nfs4Acl {
    compute_inherited_acl_psarc(Some(parent), mode, is_directory)
}

/// The NFSv4 permissions access modes `accmode` ask for
/// (`_access_mask_from_accmode`). With `VAPPEND`, `ACL_APPEND_DATA` alone
/// stands for the write.
fn access_mask_from_accmode(accmode: u32) -> u32 {
    const MAP: [(u32, u32); 14] = [
        (VREAD, ACL_READ_DATA),
        (VWRITE, ACL_WRITE_DATA),
        (VAPPEND, ACL_APPEND_DATA),
        (VEXEC, ACL_EXECUTE),
        (VREAD_NAMED_ATTRS, ACL_READ_NAMED_ATTRS),
        (VWRITE_NAMED_ATTRS, ACL_WRITE_NAMED_ATTRS),
        (VDELETE_CHILD, ACL_DELETE_CHILD),
        (VREAD_ATTRIBUTES, ACL_READ_ATTRIBUTES),
        (VWRITE_ATTRIBUTES, ACL_WRITE_ATTRIBUTES),
        (VDELETE, ACL_DELETE),
        (VREAD_ACL, ACL_READ_ACL),
        (VWRITE_ACL, ACL_WRITE_ACL),
        (VWRITE_OWNER, ACL_WRITE_OWNER),
        (VSYNCHRONIZE, ACL_SYNCHRONIZE),
    ];
    let mut mask = MAP
        .iter()
        .filter(|&&(a, _)| accmode & a != 0)
        .fold(0, |m, &(_, p)| m | p);
    if mask & ACL_APPEND_DATA != 0 {
        mask &= !ACL_WRITE_DATA;
    }
    mask
}

/// How an ACL answers a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Allowed,
    /// Some permission was left ungranted, but no deny entry named it.
    NotAllowed,
    /// A deny entry named a permission asked for.
    Denied,
}

/// Walks `acl`'s effective entries that apply to `cred` in order
/// (`_acl_denies`): a deny entry naming any permission still wanted
/// refuses, an allow entry grants what it names, and the request is
/// allowed once nothing is left.
fn acl_denies(acl: &Nfs4Acl, mut want: u32, cred: &Cred, file_uid: u32, file_gid: u32) -> Verdict {
    for e in acl.0.iter().filter(|e| effective(e)) {
        let applies = match e.ae_tag {
            ACL_USER_OBJ => file_uid == cred.uid,
            ACL_USER => e.ae_id == cred.uid,
            ACL_GROUP_OBJ => cred.in_group(file_gid),
            ACL_GROUP => cred.in_group(e.ae_id),
            // everyone@; FreeBSD only asserts an unknown tag away, and a
            // kernel without assertions treats it the same.
            _ => true,
        };
        if !applies {
            continue;
        }
        if e.ae_entry_type == ACL_ENTRY_TYPE_DENY && e.ae_perm & want != 0 {
            return Verdict::Denied;
        }
        want &= !e.ae_perm;
        if want == 0 {
            return Verdict::Allowed;
        }
    }
    if want == 0 {
        Verdict::Allowed
    } else {
        Verdict::NotAllowed
    }
}

/// Whether `cred` may access a node of type `kind`, owned by `file_uid`
/// and `file_gid`, under `acl`, as `accmode` asks (`vaccess_acl_nfs4`).
///
/// The owner always may read and write the ACL and the attributes, and
/// only the owner has `VADMIN`. Executing a non-directory needs an execute
/// bit in the mode the ACL stands for. With `VEXPLICIT_DENY`, only a deny
/// entry refuses. What the ACL refuses, privileges may still grant:
/// `PRIV_VFS_LOOKUP` (searching a directory), `PRIV_VFS_EXEC` (executing a
/// file with an execute bit), `PRIV_VFS_READ`, `PRIV_VFS_WRITE` (with
/// appending and deleting a child), `PRIV_VFS_ADMIN`, and `PRIV_VFS_STAT`.
/// A refusal is `EPERM` if an administrative or delete permission was
/// asked for, `EACCES` otherwise.
pub fn vaccess(
    kind: Kind,
    file_uid: u32,
    file_gid: u32,
    acl: &Nfs4Acl,
    accmode: u32,
    cred: &Cred,
) -> Result<(), Errno> {
    let must_be_owner = accmode & VADMIN != 0;
    // Synchronous access is not checked.
    let mut accmode = accmode & !VSYNCHRONIZE;
    let mut want = access_mask_from_accmode(accmode);
    let is_directory = kind == Kind::Directory;
    let owner = file_uid == cred.uid;

    // The owner can always undo a change to the ACL it made.
    if owner {
        want &= !(ACL_READ_ACL | ACL_WRITE_ACL | ACL_READ_ATTRIBUTES | ACL_WRITE_ATTRIBUTES);
    }
    // Appending to a regular file needs the write permission instead.
    if !is_directory && want & ACL_APPEND_DATA != 0 {
        want &= !ACL_APPEND_DATA;
        want |= ACL_WRITE_DATA;
    }

    let verdict = acl_denies(acl, want, cred, file_uid, file_gid);
    let mut denied = verdict != Verdict::Allowed || (must_be_owner && !owner);

    // As execve(2) does, executing a non-directory needs an execute bit.
    let mut file_mode = 0;
    sync_mode_from_acl(&mut file_mode, acl);
    let executable = file_mode & (S_IXUSR | S_IXGRP | S_IXOTH) != 0;
    if !denied && !is_directory && accmode & VEXEC != 0 && !executable {
        denied = true;
    }
    if !denied {
        return Ok(());
    }
    if accmode & VEXPLICIT_DENY != 0 && verdict != Verdict::Denied {
        return Ok(());
    }
    accmode &= !VEXPLICIT_DENY;

    let has = |p: Priv| cred.priv_check(p).is_ok();
    let mut granted = 0;
    if accmode & VEXEC != 0 {
        let p = if is_directory {
            has(Priv::VfsLookup)
        } else {
            // Not even a privileged user executes what has no execute
            // bit.
            executable && has(Priv::VfsExec)
        };
        if p {
            granted |= VEXEC;
        }
    }
    if accmode & VREAD != 0 && has(Priv::VfsRead) {
        granted |= VREAD;
    }
    if accmode & (VWRITE | VAPPEND | VDELETE_CHILD) != 0 && has(Priv::VfsWrite) {
        granted |= VWRITE | VAPPEND | VDELETE_CHILD;
    }
    if accmode & VADMIN_PERMS != 0 && has(Priv::VfsAdmin) {
        granted |= VADMIN_PERMS;
    }
    if accmode & VSTAT_PERMS != 0 && has(Priv::VfsStat) {
        granted |= VSTAT_PERMS;
    }
    if accmode & granted == accmode {
        return Ok(());
    }
    if accmode & (VADMIN_PERMS | VDELETE_CHILD | VDELETE) != 0 {
        Err(Errno::EPERM)
    } else {
        Err(Errno::EACCES)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::String;
    use alloc::{format, vec};

    /// getfacl's permission letters, in `ae_perm` order.
    const PERMS: [(u8, u32); 14] = [
        (b'r', ACL_READ_DATA),
        (b'w', ACL_WRITE_DATA),
        (b'x', ACL_EXECUTE),
        (b'p', ACL_APPEND_DATA),
        (b'D', ACL_DELETE_CHILD),
        (b'd', ACL_DELETE),
        (b'a', ACL_READ_ATTRIBUTES),
        (b'A', ACL_WRITE_ATTRIBUTES),
        (b'R', ACL_READ_NAMED_ATTRS),
        (b'W', ACL_WRITE_NAMED_ATTRS),
        (b'c', ACL_READ_ACL),
        (b'C', ACL_WRITE_ACL),
        (b'o', ACL_WRITE_OWNER),
        (b's', ACL_SYNCHRONIZE),
    ];
    /// getfacl's flag letters.
    const FLAGS: [(u8, u16); 7] = [
        (b'f', ACL_ENTRY_FILE_INHERIT),
        (b'd', ACL_ENTRY_DIRECTORY_INHERIT),
        (b'i', ACL_ENTRY_INHERIT_ONLY),
        (b'n', ACL_ENTRY_NO_PROPAGATE_INHERIT),
        (b'S', ACL_ENTRY_SUCCESSFUL_ACCESS),
        (b'F', ACL_ENTRY_FAILED_ACCESS),
        (b'I', ACL_ENTRY_INHERITED),
    ];

    /// One `getfacl -n` line: `tag[:id]:perms:flags:type`.
    fn line(l: &str) -> AclEntry {
        let f: Vec<&str> = l.trim().split(':').collect();
        let (tag, id, rest) = match f[0] {
            "owner@" => (ACL_USER_OBJ, ACL_UNDEFINED_ID, &f[1..]),
            "group@" => (ACL_GROUP_OBJ, ACL_UNDEFINED_ID, &f[1..]),
            "everyone@" => (ACL_EVERYONE, ACL_UNDEFINED_ID, &f[1..]),
            "user" => (ACL_USER, f[1].parse().unwrap(), &f[2..]),
            "group" => (ACL_GROUP, f[1].parse().unwrap(), &f[2..]),
            t => panic!("tag {t}"),
        };
        let letters = |s: &str| -> Vec<u8> { s.bytes().filter(|&b| b != b'-').collect() };
        let perm = letters(rest[0]).iter().fold(0, |m, b| {
            m | PERMS.iter().find(|(c, _)| c == b).expect("permission").1
        });
        let flags = letters(rest[1]).iter().fold(0, |m, b| {
            m | FLAGS.iter().find(|(c, _)| c == b).expect("flag").1
        });
        let ty = match rest[2] {
            "allow" => ACL_ENTRY_TYPE_ALLOW,
            "deny" => ACL_ENTRY_TYPE_DENY,
            t => panic!("type {t}"),
        };
        AclEntry {
            ae_tag: tag,
            ae_id: id,
            ae_perm: perm,
            ae_entry_type: ty,
            ae_flags: flags,
        }
    }

    fn acl(lines: &[&str]) -> Nfs4Acl {
        Nfs4Acl(lines.iter().map(|l| line(l)).collect())
    }

    #[test]
    fn trivial_0644() {
        // tools-nfs4-psarc.test: touch under umask 022.
        assert_eq!(
            trivial_from_mode(0o644, 0),
            acl(&[
                "owner@:rw-p--aARWcCos:-------:allow",
                "group@:r-----a-R-c--s:-------:allow",
                "everyone@:r-----a-R-c--s:-------:allow",
            ])
        );
    }

    #[test]
    fn trivial_0755_0600_0000() {
        assert_eq!(
            trivial_from_mode(0o755, 0),
            acl(&[
                "owner@:rwxp--aARWcCos:-------:allow",
                "group@:r-x---a-R-c--s:-------:allow",
                "everyone@:r-x---a-R-c--s:-------:allow",
            ])
        );
        assert_eq!(
            trivial_from_mode(0o600, 0),
            acl(&[
                "owner@:rw-p--aARWcCos:-------:allow",
                "group@:------a-R-c--s:-------:allow",
                "everyone@:------a-R-c--s:-------:allow",
            ])
        );
        assert_eq!(
            trivial_from_mode(0o000, 0),
            acl(&[
                "owner@:------aARWcCos:-------:allow",
                "group@:------a-R-c--s:-------:allow",
                "everyone@:------a-R-c--s:-------:allow",
            ])
        );
    }

    #[test]
    fn trivial_ignores_special_bits() {
        for special in [0o4000, 0o2000, 0o1000, 0o7000] {
            assert_eq!(
                trivial_from_mode(special | 0o755, 0),
                trivial_from_mode(0o755, 0)
            );
        }
        let mut m = 0o7000;
        sync_mode_from_acl(&mut m, &trivial_from_mode(0o751, 0));
        assert_eq!(m, 0o7751);
    }

    #[test]
    fn trivial_with_denies() {
        // chmod 124 and chmod 412 in tools-nfs4-psarc.test.
        assert_eq!(
            trivial_from_mode(0o124, 0),
            acl(&[
                "owner@:rw-p----------:-------:deny",
                "group@:r-------------:-------:deny",
                "owner@:--x---aARWcCos:-------:allow",
                "group@:-w-p--a-R-c--s:-------:allow",
                "everyone@:r-----a-R-c--s:-------:allow",
            ])
        );
        assert_eq!(
            trivial_from_mode(0o412, 0),
            acl(&[
                "owner@:-wxp----------:-------:deny",
                "group@:-w-p----------:-------:deny",
                "owner@:r-----aARWcCos:-------:allow",
                "group@:--x---a-R-c--s:-------:allow",
                "everyone@:-w-p--a-R-c--s:-------:allow",
            ])
        );
        // umask 770 in the inheritance block: user_allow_first is unused
        // whenever group_deny is a subset of user_deny.
        assert_eq!(
            trivial_from_mode(0o006, 0),
            acl(&[
                "owner@:rw-p----------:-------:deny",
                "group@:rw-p----------:-------:deny",
                "owner@:------aARWcCos:-------:allow",
                "group@:------a-R-c--s:-------:allow",
                "everyone@:rw-p--a-R-c--s:-------:allow",
            ])
        );
        // And here it is used: the owner may read, the group not, others
        // may.
        assert_eq!(
            trivial_from_mode(0o404, 0),
            acl(&[
                "owner@:r-------------:-------:allow",
                "group@:r-------------:-------:deny",
                "owner@:r-----aARWcCos:-------:allow",
                "group@:------a-R-c--s:-------:allow",
                "everyone@:r-----a-R-c--s:-------:allow",
            ])
        );
    }

    #[test]
    fn chmod_replaces_nontrivial() {
        let mut a = acl(&[
            "user:42:r-------------:-------:allow",
            "user:43:-w------------:-------:deny",
            "user:43:-w------------:-------:allow",
            "user:44:--x-----------:-------:allow",
            "owner@:rw-p--aARWcCos:-------:allow",
            "group@:r-----a-R-c--s:-------:allow",
        ]);
        sync_acl_from_mode(&mut a, 0o600, 0);
        assert_eq!(a, trivial_from_mode(0o600, 0));
        let mut d = acl(&[
            "user:42:r-x-----------:f-i----:allow",
            "group:42:-w--D---------:-d-----:allow",
            "owner@:rwxp--aARWcCos:-------:allow",
            "everyone@:-w-p--a-R-c--s:f-i----:allow",
        ]);
        sync_acl_from_mode(&mut d, 0o777, 0);
        assert_eq!(
            d,
            acl(&[
                "owner@:rwxp--aARWcCos:-------:allow",
                "group@:rwxp--a-R-c--s:-------:allow",
                "everyone@:rwxp--a-R-c--s:-------:allow",
            ])
        );
    }

    /// The ACL setfacl -a0 makes: `added`, then the trivial ACL of 0.
    fn with_mode_zero(added: &[&str]) -> Nfs4Acl {
        let mut a = acl(added);
        a.0.extend(trivial_from_mode(0, 0).0);
        a
    }

    #[test]
    fn mode_from_acl() {
        // "Test applying ACL to mode" in tools-nfs4-psarc.test.
        let mut m = 0o40000;
        sync_mode_from_acl(
            &mut m,
            &with_mode_zero(&[
                "owner@:r-------------:-------:allow",
                "group@:-w------------:-------:deny",
                "group@:-wx-----------:-------:allow",
            ]),
        );
        assert_eq!(m, 0o40410);
        let mut m = 0;
        sync_mode_from_acl(
            &mut m,
            &with_mode_zero(&[
                "owner@:r-------------:-------:allow",
                "group@:-w------------:f-i----:deny",
                "group@:-wx-----------:-------:allow",
            ]),
        );
        assert_eq!(m, 0o430);
        for who in ["group:43", "user:43"] {
            let deny = format!("{who}:-w------------:-------:deny");
            let allow = format!("{who}:-wx-----------:-------:allow");
            let mut m = 0;
            sync_mode_from_acl(
                &mut m,
                &with_mode_zero(&["owner@:r-------------:-------:allow", &deny, &allow]),
            );
            assert_eq!(m, 0o400);
        }
        // An inherit-only named user leaves the mode alone.
        let mut a = acl(&["user:42:rwx-----------:f-i----:allow"]);
        a.0.extend(trivial_from_mode(0o755, 0).0);
        let mut m = 0;
        sync_mode_from_acl(&mut m, &a);
        assert_eq!(m, 0o755);
    }

    #[test]
    fn triviality() {
        for m in [0o644, 0o755, 0o124, 0o412, 0o006, 0o404, 0, 0o777] {
            assert!(is_trivial(&trivial_from_mode(m, 0), 0), "{m:o}");
            assert!(is_trivial(&canonical_six(m), 0), "{m:o}");
        }
        assert_eq!(
            canonical_six(0o644),
            acl(&[
                "owner@:--x-----------:-------:deny",
                "owner@:rw-p---A-W-Co-:-------:allow",
                "group@:-wxp----------:-------:deny",
                "group@:r-------------:-------:allow",
                "everyone@:-wxp---A-W-Co-:-------:deny",
                "everyone@:r-----a-R-c--s:-------:allow",
            ])
        );
        let mut a = trivial_from_mode(0o644, 0);
        a.0.insert(0, line("user:42:r-------------:-------:allow"));
        assert!(!is_trivial(&a, 0));
        let mut b = trivial_from_mode(0o644, 0);
        b.0[1].ae_perm |= ACL_DELETE;
        assert!(!is_trivial(&b, 0));
    }

    /// The ACL of ddd in tools-nfs4-psarc.test's inheritance block.
    fn ddd() -> Nfs4Acl {
        acl(&[
            "user:41:-w-----A------:f--n---:allow",
            "group:41:r-----a-------:-din---:allow",
            "user:42:-----------Co-:f-i----:allow",
            "user:42:r-x-----------:f-i----:allow",
            "group:42:-w--D---------:-d-n---:deny",
            "group:43:-w---------C--:f-in---:deny",
            "user:43:rwxp----------:-------:allow",
            "owner@:rwxp--aARWcCos:-------:allow",
            "group@:r-x---a-R-c--s:-------:allow",
            "everyone@:r-x---a-R-c--s:-------:allow",
        ])
    }

    #[test]
    fn inherit_file() {
        let p = ddd();
        assert_eq!(
            compute_inherited_acl(&p, 0o644, 0, false),
            acl(&[
                "user:41:--------------:------I:allow",
                "user:42:--------------:------I:allow",
                "user:42:r-------------:------I:allow",
                "group:43:-w---------C--:------I:deny",
                "owner@:rw-p--aARWcCos:-------:allow",
                "group@:r-----a-R-c--s:-------:allow",
                "everyone@:r-----a-R-c--s:-------:allow",
            ])
        );
        assert_eq!(
            compute_inherited_acl(&p, 0o600, 0, false),
            acl(&[
                "user:41:--------------:------I:allow",
                "user:42:--------------:------I:allow",
                "user:42:--------------:------I:allow",
                "group:43:-w---------C--:------I:deny",
                "owner@:rw-p--aARWcCos:-------:allow",
                "group@:------a-R-c--s:-------:allow",
                "everyone@:------a-R-c--s:-------:allow",
            ])
        );
        assert_eq!(
            compute_inherited_acl(&p, 0o006, 0, false),
            acl(&[
                "owner@:rw-p----------:-------:deny",
                "group@:rw-p----------:-------:deny",
                "user:41:--------------:------I:allow",
                "user:42:--------------:------I:allow",
                "user:42:--------------:------I:allow",
                "group:43:-w---------C--:------I:deny",
                "owner@:------aARWcCos:-------:allow",
                "group@:------a-R-c--s:-------:allow",
                "everyone@:rw-p--a-R-c--s:-------:allow",
            ])
        );
        assert_eq!(
            compute_inherited_acl(&p, 0o060, 0, false),
            acl(&[
                "owner@:rw-p----------:-------:deny",
                "user:41:-w------------:------I:allow",
                "user:42:--------------:------I:allow",
                "user:42:r-------------:------I:allow",
                "group:43:-w---------C--:------I:deny",
                "owner@:------aARWcCos:-------:allow",
                "group@:rw-p--a-R-c--s:-------:allow",
                "everyone@:------a-R-c--s:-------:allow",
            ])
        );
    }

    #[test]
    fn inherit_directory() {
        let p = ddd();
        assert_eq!(
            compute_inherited_acl(&p, 0o700, 0, true),
            acl(&[
                "group:41:------a-------:------I:allow",
                "user:42:-----------Co-:f-i---I:allow",
                "user:42:r-x-----------:f-i---I:allow",
                "group:42:-w--D---------:------I:deny",
                "owner@:rwxp--aARWcCos:-------:allow",
                "group@:------a-R-c--s:-------:allow",
                "everyone@:------a-R-c--s:-------:allow",
            ])
        );
        assert_eq!(
            compute_inherited_acl(&p, 0o007, 0, true),
            acl(&[
                "owner@:rwxp----------:-------:deny",
                "group@:rwxp----------:-------:deny",
                "group:41:------a-------:------I:allow",
                "user:42:-----------Co-:f-i---I:allow",
                "user:42:r-x-----------:f-i---I:allow",
                "group:42:-w--D---------:------I:deny",
                "owner@:------aARWcCos:-------:allow",
                "group@:------a-R-c--s:-------:allow",
                "everyone@:rwxp--a-R-c--s:-------:allow",
            ])
        );
        assert_eq!(
            compute_inherited_acl(&p, 0o070, 0, true),
            acl(&[
                "owner@:rwxp----------:-------:deny",
                "group:41:r-----a-------:------I:allow",
                "user:42:-----------Co-:f-i---I:allow",
                "user:42:r-x-----------:f-i---I:allow",
                "group:42:-w--D---------:------I:deny",
                "owner@:------aARWcCos:-------:allow",
                "group@:rwxp--a-R-c--s:-------:allow",
                "everyone@:------a-R-c--s:-------:allow",
            ])
        );
    }

    /// The write_acl/write_owner matrix of tools-nfs4-psarc.test: users
    /// 42 to 53 with every combination of f, d, i, and n.
    fn co_matrix(ty: &str) -> Nfs4Acl {
        let flags = [
            (53, "fdin"),
            (52, "-din"),
            (51, "f-in"),
            (50, "fd-n"),
            (49, "-d-n"),
            (48, "f--n"),
            (47, "fdi-"),
            (46, "-di-"),
            (45, "f-i-"),
            (44, "fd--"),
            (43, "-d--"),
            (42, "f---"),
        ];
        let mut lines: Vec<String> = flags
            .iter()
            .map(|(u, f)| format!("user:{u}:-----------Co-:{f}---:{ty}"))
            .collect();
        lines.extend(
            [
                "owner@:rw-p--aARWcCos:-------:allow",
                "group@:r-----a-R-c--s:-------:allow",
                "everyone@:r-----a-R-c--s:-------:allow",
            ]
            .map(String::from),
        );
        Nfs4Acl(lines.iter().map(|l| line(l)).collect())
    }

    #[test]
    fn inherit_owner_only_permissions() {
        let allow = co_matrix("allow");
        let file: Vec<String> = [53, 51, 50, 48, 47, 45, 44, 42]
            .iter()
            .map(|u| format!("user:{u}:--------------:------I:allow"))
            .collect();
        let mut want: Vec<&str> = file.iter().map(String::as_str).collect();
        want.extend([
            "owner@:rw-p--aARWcCos:-------:allow",
            "group@:r-----a-R-c--s:-------:allow",
            "everyone@:r-----a-R-c--s:-------:allow",
        ]);
        assert_eq!(compute_inherited_acl(&allow, 0o644, 0, false), acl(&want));

        let dir_tail = [
            "owner@:rwxp--aARWcCos:-------:allow",
            "group@:r-x---a-R-c--s:-------:allow",
            "everyone@:r-x---a-R-c--s:-------:allow",
        ];
        let mut want = vec![
            "user:53:--------------:------I:allow",
            "user:52:--------------:------I:allow",
            "user:50:--------------:------I:allow",
            "user:49:--------------:------I:allow",
            "user:47:--------------:fd----I:allow",
            "user:46:--------------:-d----I:allow",
            "user:45:-----------Co-:f-i---I:allow",
            "user:44:--------------:fd----I:allow",
            "user:43:--------------:-d----I:allow",
            "user:42:-----------Co-:f-i---I:allow",
        ];
        want.extend(dir_tail);
        assert_eq!(compute_inherited_acl(&allow, 0o755, 0, true), acl(&want));

        let deny = co_matrix("deny");
        let file: Vec<String> = [53, 51, 50, 48, 47, 45, 44, 42]
            .iter()
            .map(|u| format!("user:{u}:-----------Co-:------I:deny"))
            .collect();
        let mut want: Vec<&str> = file.iter().map(String::as_str).collect();
        want.extend([
            "owner@:rw-p--aARWcCos:-------:allow",
            "group@:r-----a-R-c--s:-------:allow",
            "everyone@:r-----a-R-c--s:-------:allow",
        ]);
        assert_eq!(compute_inherited_acl(&deny, 0o644, 0, false), acl(&want));
        let mut want = vec![
            "user:53:-----------Co-:------I:deny",
            "user:52:-----------Co-:------I:deny",
            "user:50:-----------Co-:------I:deny",
            "user:49:-----------Co-:------I:deny",
            "user:47:-----------Co-:fd----I:deny",
            "user:46:-----------Co-:-d----I:deny",
            "user:45:-----------Co-:f-i---I:deny",
            "user:44:-----------Co-:fd----I:deny",
            "user:43:-----------Co-:-d----I:deny",
            "user:42:-----------Co-:f-i---I:deny",
        ];
        want.extend(dir_tail);
        assert_eq!(compute_inherited_acl(&deny, 0o755, 0, true), acl(&want));
    }

    #[test]
    fn inherit_recursive_owner_entry_is_not_inherited() {
        // setfacl -R -m owner@:full_set:f:allow: owner@ is never
        // inherited, so the new file gets the trivial ACL.
        let p = acl(&[
            "owner@:rwxpDdaARWcCos:f------:allow",
            "group@:rwxpDdaARWcCos:-------:allow",
            "everyone@:rwxpDdaARWcCos:-------:allow",
        ]);
        assert_eq!(
            compute_inherited_acl(&p, 0o644, 0, false),
            trivial_from_mode(0o644, 0)
        );
    }

    #[test]
    fn check_refuses() {
        let good = trivial_from_mode(0o644, 0);
        assert_eq!(check(&good, false), Ok(()));
        assert_eq!(check(&Nfs4Acl::default(), false), Err(Errno::EINVAL));
        let too_many = Nfs4Acl(vec![good.0[0]; ACL_MAX_ENTRIES + 1]);
        assert_eq!(check(&too_many, false), Err(Errno::EINVAL));
        assert_eq!(
            check(&Nfs4Acl(vec![good.0[0]; ACL_MAX_ENTRIES]), false),
            Ok(())
        );

        let bad = |f: &dyn Fn(&mut AclEntry), dir: bool| {
            let mut a = good.clone();
            f(&mut a.0[0]);
            check(&a, dir)
        };
        // POSIX.1e tags.
        assert_eq!(
            bad(&|e| e.ae_tag = abi::acl::ACL_MASK, true),
            Err(Errno::EINVAL)
        );
        assert_eq!(
            bad(&|e| e.ae_tag = abi::acl::ACL_OTHER, true),
            Err(Errno::EINVAL)
        );
        // An id where none belongs, and none where one does.
        assert_eq!(bad(&|e| e.ae_id = 0, true), Err(Errno::EINVAL));
        assert_eq!(bad(&|e| e.ae_tag = ACL_USER, true), Err(Errno::EINVAL));
        assert_eq!(
            bad(
                &|e| {
                    e.ae_tag = ACL_GROUP;
                    e.ae_id = 5;
                },
                false
            ),
            Ok(())
        );
        // Unknown permission bits.
        assert_eq!(bad(&|e| e.ae_perm |= 0x10000, true), Err(Errno::EINVAL));
        // POSIX.1e's write and read bits are not NFSv4 permissions.
        assert_eq!(
            bad(&|e| e.ae_perm |= abi::acl::ACL_WRITE, true),
            Err(Errno::EINVAL)
        );
        assert_eq!(
            bad(&|e| e.ae_perm |= abi::acl::ACL_READ, true),
            Err(Errno::EINVAL)
        );
        // Audit and alarm.
        for t in [
            abi::acl::ACL_ENTRY_TYPE_AUDIT,
            abi::acl::ACL_ENTRY_TYPE_ALARM,
            0,
        ] {
            assert_eq!(bad(&|e| e.ae_entry_type = t, true), Err(Errno::EINVAL));
        }
        // Unknown and unimplemented flags.
        assert_eq!(bad(&|e| e.ae_flags = 0x40, true), Err(Errno::EINVAL));
        assert_eq!(
            bad(&|e| e.ae_flags = ACL_ENTRY_SUCCESSFUL_ACCESS, true),
            Err(Errno::EINVAL)
        );
        assert_eq!(
            bad(&|e| e.ae_flags = ACL_ENTRY_FAILED_ACCESS, true),
            Err(Errno::EINVAL)
        );
        assert_eq!(bad(&|e| e.ae_flags = ACL_ENTRY_INHERITED, false), Ok(()));
        // Inheritance only on directories.
        for f in [
            ACL_ENTRY_FILE_INHERIT,
            ACL_ENTRY_DIRECTORY_INHERIT,
            ACL_ENTRY_NO_PROPAGATE_INHERIT,
            ACL_ENTRY_INHERIT_ONLY,
        ] {
            assert_eq!(bad(&|e| e.ae_flags = f, false), Err(Errno::EINVAL));
            assert_eq!(bad(&|e| e.ae_flags = f, true), Ok(()));
        }
    }

    fn user(uid: u32, gid: u32) -> Cred {
        Cred::user(uid, gid, &[])
    }

    #[test]
    fn access_mask() {
        assert_eq!(access_mask_from_accmode(VWRITE), ACL_WRITE_DATA);
        assert_eq!(access_mask_from_accmode(VWRITE | VAPPEND), ACL_APPEND_DATA);
        assert_eq!(
            access_mask_from_accmode(VREAD | VEXEC | VDELETE | VSYNCHRONIZE),
            ACL_READ_DATA | ACL_EXECUTE | ACL_DELETE | ACL_SYNCHRONIZE
        );
    }

    #[test]
    fn access_trivial() {
        let a = trivial_from_mode(0o640, 0);
        let reg = Kind::Regular;
        assert_eq!(
            vaccess(reg, 10, 20, &a, VREAD | VWRITE, &user(10, 99)),
            Ok(())
        );
        assert_eq!(vaccess(reg, 10, 20, &a, VREAD, &user(11, 20)), Ok(()));
        assert_eq!(
            vaccess(reg, 10, 20, &a, VWRITE, &user(11, 20)),
            Err(Errno::EACCES)
        );
        assert_eq!(
            vaccess(reg, 10, 20, &a, VREAD, &user(11, 21)),
            Err(Errno::EACCES)
        );
        // Supplementary groups count.
        assert_eq!(
            vaccess(reg, 10, 20, &a, VREAD, &Cred::user(11, 21, &[20])),
            Ok(())
        );
        // Everyone may stat.
        assert_eq!(
            vaccess(reg, 10, 20, &a, VREAD_ATTRIBUTES, &user(11, 21)),
            Ok(())
        );
        // Appending to a regular file asks for write_data.
        assert_eq!(
            vaccess(reg, 10, 20, &a, VWRITE | VAPPEND, &user(10, 99)),
            Ok(())
        );
        assert_eq!(
            vaccess(reg, 10, 20, &a, VWRITE | VAPPEND, &user(11, 20)),
            Err(Errno::EACCES)
        );
    }

    #[test]
    fn access_first_match_wins() {
        // A deny before an allow refuses; an allow before a deny grants.
        let deny_first = acl(&[
            "user:11:r-------------:-------:deny",
            "user:11:r-------------:-------:allow",
            "everyone@:r-------------:-------:allow",
        ]);
        let allow_first = acl(&[
            "user:11:r-------------:-------:allow",
            "user:11:r-------------:-------:deny",
        ]);
        let reg = Kind::Regular;
        let c = user(11, 21);
        assert_eq!(
            vaccess(reg, 10, 20, &deny_first, VREAD, &c),
            Err(Errno::EACCES)
        );
        assert_eq!(vaccess(reg, 10, 20, &allow_first, VREAD, &c), Ok(()));
        // Permissions add up across entries, until a deny names one still
        // wanted.
        let split = acl(&[
            "user:11:r-------------:-------:allow",
            "group@:-w------------:-------:allow",
            "everyone@:rw------------:-------:deny",
        ]);
        assert_eq!(vaccess(reg, 10, 21, &split, VREAD | VWRITE, &c), Ok(()));
        assert_eq!(
            vaccess(reg, 10, 22, &split, VREAD | VWRITE, &c),
            Err(Errno::EACCES)
        );
        // Inherit-only entries do not apply.
        let io = acl(&["user:11:r-------------:-------:allow"]);
        let mut io2 = io.clone();
        io2.0[0].ae_flags = ACL_ENTRY_INHERIT_ONLY;
        assert_eq!(vaccess(Kind::Directory, 10, 20, &io, VREAD, &c), Ok(()));
        assert_eq!(
            vaccess(Kind::Directory, 10, 20, &io2, VREAD, &c),
            Err(Errno::EACCES)
        );
    }

    #[test]
    fn access_explicit_deny() {
        let reg = Kind::Regular;
        let c = user(11, 21);
        let none = acl(&["owner@:r-------------:-------:allow"]);
        let denied = acl(&["everyone@:r-------------:-------:deny"]);
        assert_eq!(
            vaccess(reg, 10, 20, &none, VREAD | VEXPLICIT_DENY, &c),
            Ok(())
        );
        assert_eq!(
            vaccess(reg, 10, 20, &denied, VREAD | VEXPLICIT_DENY, &c),
            Err(Errno::EACCES)
        );
        assert_eq!(
            vaccess(reg, 10, 20, &denied, VDELETE | VEXPLICIT_DENY, &c),
            Ok(())
        );
        let del = acl(&["everyone@:-----d--------:-------:deny"]);
        assert_eq!(
            vaccess(reg, 10, 20, &del, VDELETE | VEXPLICIT_DENY, &c),
            Err(Errno::EPERM)
        );
    }

    #[test]
    fn access_owner() {
        let reg = Kind::Regular;
        // Everything denied, even to the owner.
        let a = acl(&["everyone@:rwxpDdaARWcCos:-------:deny"]);
        let owner = user(10, 99);
        for m in [VREAD_ACL, VWRITE_ACL, VREAD_ATTRIBUTES, VWRITE_ATTRIBUTES] {
            assert_eq!(vaccess(reg, 10, 20, &a, m, &owner), Ok(()));
        }
        assert_eq!(
            vaccess(reg, 10, 20, &a, VWRITE_OWNER, &owner),
            Err(Errno::EPERM)
        );
        assert_eq!(vaccess(reg, 10, 20, &a, VREAD, &owner), Err(Errno::EACCES));
        // VADMIN is the owner's only.
        assert_eq!(vaccess(reg, 10, 20, &a, VADMIN, &owner), Ok(()));
        let open = trivial_from_mode(0o777, 0);
        assert_eq!(
            vaccess(reg, 10, 20, &open, VADMIN, &user(11, 20)),
            Err(Errno::EPERM)
        );
        // Someone else may not read the ACL the owner hid.
        let hidden = acl(&[
            "everyone@:----------c---:-------:deny",
            "everyone@:rwxpDdaARWcCos:-------:allow",
        ]);
        assert_eq!(vaccess(reg, 10, 20, &hidden, VREAD_ACL, &owner), Ok(()));
        assert_eq!(vaccess(reg, 10, 20, &hidden, VREAD, &user(11, 21)), Ok(()));
        assert_eq!(
            vaccess(reg, 10, 20, &hidden, VREAD_ACL, &user(11, 21)),
            Err(Errno::EACCES)
        );
    }

    #[test]
    fn access_exec_needs_a_mode_bit() {
        // The named user may execute, but the mode the ACL stands for
        // has no execute bit: refused, even to root.
        let a = acl(&[
            "user:11:--x-----------:-------:allow",
            "owner@:rw-p--aARWcCos:-------:allow",
            "group@:r-----a-R-c--s:-------:allow",
            "everyone@:r-----a-R-c--s:-------:allow",
        ]);
        assert_eq!(
            vaccess(Kind::Regular, 10, 20, &a, VEXEC, &user(11, 21)),
            Err(Errno::EACCES)
        );
        assert_eq!(
            vaccess(Kind::Regular, 10, 20, &a, VEXEC, &Cred::root()),
            Err(Errno::EACCES)
        );
        // A directory is searched without one.
        assert_eq!(
            vaccess(Kind::Directory, 10, 20, &a, VEXEC, &user(11, 21)),
            Ok(())
        );
        // Root searches any directory and executes what has a bit.
        let x = trivial_from_mode(0o100, 0);
        assert_eq!(
            vaccess(Kind::Directory, 10, 20, &a.clone(), VEXEC, &Cred::root()),
            Ok(())
        );
        assert_eq!(
            vaccess(Kind::Regular, 10, 20, &x, VEXEC, &Cred::root()),
            Ok(())
        );
        assert_eq!(
            vaccess(Kind::Regular, 10, 20, &x, VEXEC, &user(11, 21)),
            Err(Errno::EACCES)
        );
    }

    #[test]
    fn access_privilege() {
        let reg = Kind::Regular;
        let root = Cred::root();
        let a = acl(&["everyone@:rwxpDdaARWcCos:-------:deny"]);
        for m in [
            VREAD,
            VWRITE,
            VWRITE | VAPPEND,
            VADMIN,
            VWRITE_ACL,
            VWRITE_OWNER,
            VREAD_ACL,
            VREAD_ATTRIBUTES,
            VWRITE_ATTRIBUTES,
            VDELETE_CHILD,
        ] {
            assert_eq!(vaccess(reg, 10, 20, &a, m, &root), Ok(()), "{m:o}");
        }
        assert_eq!(vaccess(Kind::Directory, 10, 20, &a, VEXEC, &root), Ok(()));
        // No privilege grants deleting the node or named attributes.
        assert_eq!(vaccess(reg, 10, 20, &a, VDELETE, &root), Err(Errno::EPERM));
        assert_eq!(
            vaccess(reg, 10, 20, &a, VREAD_NAMED_ATTRS, &root),
            Err(Errno::EACCES)
        );
        assert_eq!(
            vaccess(reg, 10, 20, &a, VREAD | VDELETE, &root),
            Err(Errno::EPERM)
        );
        // The unprivileged: EPERM for administrative and delete requests,
        // EACCES for the rest.
        let c = user(11, 21);
        assert_eq!(vaccess(reg, 10, 20, &a, VREAD, &c), Err(Errno::EACCES));
        assert_eq!(vaccess(reg, 10, 20, &a, VWRITE_ACL, &c), Err(Errno::EPERM));
        assert_eq!(
            vaccess(reg, 10, 20, &a, VDELETE_CHILD, &c),
            Err(Errno::EPERM)
        );
        assert_eq!(vaccess(reg, 10, 20, &a, VDELETE, &c), Err(Errno::EPERM));
        assert_eq!(
            vaccess(reg, 10, 20, &a, VREAD_ATTRIBUTES, &c),
            Err(Errno::EACCES)
        );
        // Synchronize is never checked.
        assert_eq!(vaccess(reg, 10, 20, &a, VSYNCHRONIZE, &c), Ok(()));
    }

    #[test]
    fn access_directory_append() {
        // On a directory VAPPEND is add_subdirectory, not write_data.
        let a = acl(&[
            "user:11:-w------------:-------:allow",
            "everyone@:---p----------:-------:deny",
        ]);
        let c = user(11, 21);
        assert_eq!(vaccess(Kind::Directory, 10, 20, &a, VWRITE, &c), Ok(()));
        assert_eq!(
            vaccess(Kind::Directory, 10, 20, &a, VWRITE | VAPPEND, &c),
            Err(Errno::EACCES)
        );
        assert_eq!(
            vaccess(Kind::Regular, 10, 20, &a, VWRITE | VAPPEND, &c),
            Ok(())
        );
    }
}
