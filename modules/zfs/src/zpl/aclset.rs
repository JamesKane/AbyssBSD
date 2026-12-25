// SPDX-License-Identifier: BSD-2-Clause
//! Lists made and stored (docs/storage/zfs.md §8.6): the list a new file starts with, inherited
//! from its directory's or made from its mode, as FreeBSD's `zfs_acl_ids_create` makes it
//! (`zfs_acl_inherit`, `zfs_acl_chmod`, `zfs_mode_compute`), and its stored form (`zfs_acl_t`'s
//! nodes, which `zfs_mknode` writes with the new object, or `zfs_aclset_common` after it).
//!
//! FreeBSD keeps a list being made in nodes of stored entries; here it is the entries
//! themselves ([`Ace`]), laid out in the version's form when written. What the stored form does
//! not say is written as zeros: the name of an owner@, group@ or everyone@ entry, which no
//! reader looks at, and the object identifiers `zfs_acl_chmod` does not carry over.
//!
//! Behavior reference: sys/contrib/openzfs/module/os/freebsd/zfs/zfs_acl.c and
//! sys/contrib/openzfs/module/os/freebsd/spl/acl_common.c (`acl_trivial_access_masks`,
//! `ace_trivial_common`), spl/spl_policy.c.

use alloc::vec::Vec;
use core::ffi::{c_int, c_void};
use core::ptr::null_mut;

use abi::errno::Errno;
use abi::stat::{S_IFMT, S_ISGID};
use security::{Cred, Priv};

use super::acl::*;
use super::sys::*;
use super::zfsvfs::errno;

/// ACE inheritance flags.
pub(crate) const FILE_INHERIT: u16 = 0x1;
pub(crate) const DIRECTORY_INHERIT: u16 = 0x2;
pub(crate) const NO_PROPAGATE: u16 = 0x4;
pub(crate) const INHERITED: u16 = 0x80;
const ALL_INHERIT: u16 = FILE_INHERIT | DIRECTORY_INHERIT | NO_PROPAGATE | INHERIT_ONLY;

/// `aclinherit` and `aclmode` values (`zfs_acl.h`).
const ACL_DISCARD: u32 = 0;
const ACL_NOALLOW: u32 = 1;
const ACL_GROUPMASK: u32 = 2;
const ACL_PASSTHROUGH: u32 = 3;
pub(crate) const ACL_RESTRICTED: u32 = 4;
const ACL_PASSTHROUGH_X: u32 = 5;
/// What `aclinherit=restricted` takes from an inherited allow.
const RESTRICTED_CLEAR: u32 = WRITE_ACL | WRITE_OWNER;

/// Znode flags a list gives (`z_hints`, `ZFS_ACL_WIDE_FLAGS`).
pub(crate) const PF_INHERIT_ACE: u64 = 0x2;
pub(crate) const PF_ACL_TRIVIAL: u64 = 0x4;
const PF_ACL_OBJ_ACE: u64 = 0x8;
pub(crate) const PF_ACL_PROTECTED: u64 = 0x10;
pub(crate) const PF_ACL_DEFAULTED: u64 = 0x20;
pub(crate) const PF_ACL_AUTO_INHERIT: u64 = 0x40;
const PF_ACL_WIDE: u64 = PF_ACL_AUTO_INHERIT
    | PF_ACL_DEFAULTED
    | PF_ACL_PROTECTED
    | PF_ACL_TRIVIAL
    | PF_INHERIT_ACE
    | PF_ACL_OBJ_ACE;

/// The list versions (`ZFS_ACL_VERSION_INITIAL`, `ZFS_ACL_VERSION_FUID`).
pub(crate) const VERSION_INITIAL: u64 = 0;
pub(crate) const VERSION_FUID_FORM: u64 = 1;
/// `ZPL_VERSION_FUID`.
pub(crate) const ZPL_VERSION_FUID: u64 = 3;
/// `ZFS_ACE_SPACE`: what an old znode holds inside it, six `zfs_oldace_t`.
pub(crate) const ACE_SPACE: usize = 6 * 12;

/// `zfs_fuid_type_t`'s owner and group.
const ZFS_OWNER: c_int = 0;
const ZFS_GROUP: c_int = 1;

/// Modes.
const S_IRUSR: u64 = 0o400;
const S_IWUSR: u64 = 0o200;
const S_IXUSR: u64 = 0o100;
const S_IRGRP: u64 = 0o40;
const S_IWGRP: u64 = 0o20;
const S_IXGRP: u64 = 0o10;
const S_IROTH: u64 = 0o4;
const S_IWOTH: u64 = 0o2;
const S_IXOTH: u64 = 0o1;
const ALL_EXECS: u64 = S_IXUSR | S_IXGRP | S_IXOTH;

/// `acl_trivial_access_masks`'s `trivial_acl_t`.
struct Masks {
    allow0: u32,
    deny1: u32,
    deny2: u32,
    owner: u32,
    group: u32,
    everyone: u32,
}

/// `acl_trivial_access_masks`: the entries a mode gives.
fn masks(mode: u64) -> Masks {
    let (read, write, exec) = (READ_DATA, WRITE_DATA | APPEND_DATA, EXECUTE);
    let bit = |b: u64| mode & b != 0;
    let mut m = Masks {
        allow0: 0,
        deny1: 0,
        deny2: 0,
        owner: WRITE_ATTRIBUTES
            | WRITE_OWNER
            | WRITE_ACL
            | WRITE_NAMED_ATTRS
            | READ_ACL
            | READ_ATTRIBUTES
            | READ_NAMED_ATTRS
            | SYNCHRONIZE,
        group: READ_ACL | READ_ATTRIBUTES | READ_NAMED_ATTRS | SYNCHRONIZE,
        everyone: READ_ACL | READ_ATTRIBUTES | READ_NAMED_ATTRS | SYNCHRONIZE,
    };
    for (u, g, o, mask) in [
        (S_IRUSR, S_IRGRP, S_IROTH, read),
        (S_IWUSR, S_IWGRP, S_IWOTH, write),
        (S_IXUSR, S_IXGRP, S_IXOTH, exec),
    ] {
        if !bit(u) && (bit(g) || bit(o)) {
            m.deny1 |= mask;
        }
        if !bit(g) && bit(o) {
            m.deny2 |= mask;
        }
        if bit(u) && !bit(g) && bit(o) {
            m.allow0 |= mask;
        }
        if bit(u) {
            m.owner |= mask;
        }
        if bit(g) {
            m.group |= mask;
        }
        if bit(o) {
            m.everyone |= mask;
        }
    }
    m
}

fn is_object(kind: u16) -> bool {
    matches!(
        kind,
        ALLOWED_OBJECT | DENIED_OBJECT | AUDIT_OBJECT | ALARM_OBJECT
    )
}

/// Whether an entry names no one (owner@, group@, everyone@), which `zfs_set_ace` gives no
/// name.
fn names_no_one(flags: u16) -> bool {
    matches!(flags & TYPE_FLAGS, OWNER | OWNING_GROUP | EVERYONE)
}

/// A list being made (`zfs_acl_t`): its form's version, its entries in order, and the flags
/// it gives the znode (`z_hints`).
#[derive(Clone, Debug)]
pub(crate) struct NewAcl {
    pub(crate) version: u64,
    pub(crate) aces: Vec<Ace>,
    pub(crate) hints: u64,
}

impl NewAcl {
    /// `zfs_acl_alloc`.
    pub(crate) const fn new(version: u64) -> Self {
        Self {
            version,
            aces: Vec::new(),
            hints: 0,
        }
    }

    /// An entry as `zfs_set_ace` writes it into a fresh node.
    fn set(kind: u16, flags: u16, mask: u32, who: u64) -> Ace {
        Ace {
            who: if names_no_one(flags) { u64::MAX } else { who },
            mask,
            flags,
            kind,
            data: [0; 32],
        }
    }

    /// One entry's stored size in this list's form.
    fn size(&self, a: &Ace) -> usize {
        if self.version == VERSION_INITIAL {
            12
        } else {
            fuid_size(a.kind, a.flags)
        }
    }

    /// `z_acl_bytes`.
    pub(crate) fn bytes(&self) -> usize {
        self.aces.iter().map(|a| self.size(a)).sum()
    }

    /// `z_acl_count`.
    pub(crate) fn count(&self) -> u64 {
        self.aces.len() as u64
    }

    /// The stored form: `ace_t` (version 0), or `zfs_ace_hdr_t`, `zfs_ace_t` and
    /// `zfs_object_ace_t` as each entry needs (the FUID form).
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.bytes());
        for a in &self.aces {
            let who = if names_no_one(a.flags) { 0 } else { a.who };
            if self.version == VERSION_INITIAL {
                #[allow(
                    clippy::cast_possible_truncation,
                    reason = "a version 0 name is 32 bits"
                )]
                out.extend_from_slice(&(who as u32).to_ne_bytes());
                out.extend_from_slice(&a.mask.to_ne_bytes());
                out.extend_from_slice(&a.flags.to_ne_bytes());
                out.extend_from_slice(&a.kind.to_ne_bytes());
                continue;
            }
            out.extend_from_slice(&a.kind.to_ne_bytes());
            out.extend_from_slice(&a.flags.to_ne_bytes());
            out.extend_from_slice(&a.mask.to_ne_bytes());
            let size = fuid_size(a.kind, a.flags);
            if size >= 16 {
                out.extend_from_slice(&who.to_ne_bytes());
            }
            if size == 48 {
                out.extend_from_slice(&a.data);
            }
        }
        out
    }

    /// `zfs_acl_chmod`: the list made to say `mode`. The entries the mode decides come first
    /// and last; between them the list's own, owner@, group@ and everyone@ ones dropped (or,
    /// on a directory, kept only to be inherited) when `split`, and allows cut to the group's
    /// permissions when `trim`.
    pub(crate) fn chmod(&mut self, isdir: bool, mode: u64, split: bool, trim: bool) {
        let m = masks(mode);
        let mut out = Vec::with_capacity(self.aces.len() + 6);
        if m.allow0 != 0 {
            out.push(Self::set(ALLOW, OWNER, m.allow0, 0));
        }
        if m.deny1 != 0 {
            out.push(Self::set(DENY, OWNER, m.deny1, 0));
        }
        if m.deny2 != 0 {
            out.push(Self::set(DENY, OWNING_GROUP, m.deny2, 0));
        }
        for a in &self.aces {
            let mut flags = a.flags;
            let mut mask = a.mask;
            if split && names_no_one(flags) {
                if !isdir || flags & (FILE_INHERIT | DIRECTORY_INHERIT) == 0 {
                    continue;
                }
                flags |= INHERIT_ONLY;
            }
            if isdir && flags & (FILE_INHERIT | DIRECTORY_INHERIT) != 0 {
                self.hints |= PF_INHERIT_ACE;
            }
            if (a.kind != ALLOW && a.kind != DENY) || flags & INHERIT_ONLY != 0 {
                if is_object(a.kind) {
                    self.hints |= PF_ACL_OBJ_ACE;
                }
            } else if a.kind == ALLOW && trim {
                mask &= m.group;
            }
            out.push(Self::set(a.kind, flags, mask, a.who));
        }
        out.push(Self::set(ALLOW, OWNER, m.owner, 0));
        out.push(Self::set(ALLOW, OWNING_GROUP, m.group, 0));
        out.push(Self::set(ALLOW, EVERYONE, m.everyone, 0));
        self.aces = out;
    }

    /// `ace_trivial_common`: whether the list says only what a mode could.
    pub(crate) fn is_trivial(&self) -> bool {
        self.aces.iter().all(|a| {
            if !names_no_one(a.flags) {
                return false;
            }
            if a.flags & (FILE_INHERIT | DIRECTORY_INHERIT | NO_PROPAGATE | INHERIT_ONLY) != 0 {
                return false;
            }
            if a.mask & (READ_ACL | READ_ATTRIBUTES) != 0 && a.kind == DENY {
                return false;
            }
            if a.mask & (DELETE | DELETE_CHILD) != 0 {
                return false;
            }
            !(a.kind == ALLOW
                && a.flags & OWNER == 0
                && a.mask & (WRITE_OWNER | WRITE_ACL | WRITE_ATTRIBUTES | WRITE_NAMED_ATTRS) != 0)
        })
    }
}

/// `zfs_ace_can_use`: whether a directory's entry is inherited by a new file of type `dir`.
fn can_use(dir: bool, flags: u16) -> bool {
    let i = flags & 0xf;
    if dir && i & DIRECTORY_INHERIT != 0 {
        true
    } else if i & FILE_INHERIT != 0 {
        !(dir && i & NO_PROPAGATE != 0)
    } else {
        false
    }
}

/// What a new file is (its `vtype_t`'s cases the list cares for).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Made {
    Regular,
    Directory,
    Symlink,
    /// A device, a fifo or a socket.
    Other,
}

/// `zfs_acl_inherit`: the entries of the directory's list `parent` (of `version`'s form) a new
/// file of kind `made` and mode `mode` inherits under `aclinherit`, and whether the mode's
/// entries must still be added (`need_chmod`: not when passed-through owner@, group@ or
/// everyone@ entries already say them).
pub(crate) fn inherit(
    version: u64,
    parent: &[Ace],
    made: Made,
    mode: u64,
    aclinherit: u32,
    aclmode: u32,
) -> (NewAcl, bool) {
    let mut acl = NewAcl::new(version);
    let mut need_chmod = true;
    let (isdir, isreg) = (made == Made::Directory, made == Made::Regular);
    if aclinherit == ACL_DISCARD || made == Made::Symlink {
        return (acl, need_chmod);
    }
    for p in parent {
        if !valid_type(p.kind, p.flags) {
            continue;
        }
        if (aclinherit == ACL_NOALLOW && p.kind == ALLOW) || !can_use(isdir, p.flags) {
            continue;
        }
        let iflags = p.flags;
        if (aclinherit == ACL_PASSTHROUGH || aclinherit == ACL_PASSTHROUGH_X)
            && (iflags & (OWNER | EVERYONE) != 0 || iflags & OWNING_GROUP == OWNING_GROUP)
            && (isreg || (isdir && iflags & DIRECTORY_INHERIT != 0))
        {
            need_chmod = false;
        }
        let mut mask = p.mask;
        if aclinherit == ACL_PASSTHROUGH_X && p.kind == ALLOW && !isdir && mode & ALL_EXECS == 0 {
            mask &= !EXECUTE;
        }
        if aclinherit == ACL_RESTRICTED && p.kind == ALLOW {
            mask &= !RESTRICTED_CLEAR;
        }
        let mut flags = iflags | INHERITED;
        if !isdir || iflags & NO_PROPAGATE != 0 {
            flags &= !ALL_INHERIT;
        } else {
            acl.hints |= PF_INHERIT_ACE;
            if iflags & (FILE_INHERIT | DIRECTORY_INHERIT) == FILE_INHERIT {
                flags |= INHERIT_ONLY;
            } else {
                flags &= !INHERIT_ONLY;
            }
        }
        let mut ace = NewAcl::set(p.kind, flags | INHERITED, mask, p.who);
        // The object identifiers go with the entry (`ace_data`), in the FUID form only.
        if version != VERSION_INITIAL && is_object(p.kind) {
            ace.data = p.data;
        }
        acl.aces.push(ace);
    }
    // Under `aclmode=restricted` an inherited list is kept as it is.
    if aclmode == ACL_RESTRICTED && !acl.aces.is_empty() {
        need_chmod = false;
    }
    (acl, need_chmod)
}

/// `zfs_mode_compute`: the mode the list says, with `fmode`'s type and set-id bits, for the
/// owner `fuid` and group `fgid`; `pflags` told whether execution is denied to anyone
/// (`ZFS_NO_EXECS_DENIED`).
pub(crate) fn mode_compute(
    fmode: u64,
    acl: &NewAcl,
    pflags: &mut u64,
    fuid: u64,
    fgid: u64,
) -> u64 {
    let mut mode = fmode & (u64::from(S_IFMT) | 0o7000);
    let mut seen = 0u64;
    let mut exec_denied = false;
    for a in &acl.aces {
        if !valid_type(a.kind, a.flags) || a.flags & INHERIT_ONLY != 0 {
            continue;
        }
        let entry = a.flags & TYPE_FLAGS;
        let allow = a.kind == ALLOW;
        // The mode bits for read, write and execute each entry speaks for.
        let whom: &[[u64; 3]] = if entry == OWNER || (entry == 0 && a.who == fuid) {
            &[[S_IRUSR, S_IWUSR, S_IXUSR]]
        } else if entry == OWNING_GROUP || (entry == IDENTIFIER_GROUP && a.who == fgid) {
            &[[S_IRGRP, S_IWGRP, S_IXGRP]]
        } else if entry == EVERYONE {
            &[
                [S_IRUSR, S_IWUSR, S_IXUSR],
                [S_IRGRP, S_IWGRP, S_IXGRP],
                [S_IROTH, S_IWOTH, S_IXOTH],
            ]
        } else {
            if a.mask & EXECUTE != 0 && a.kind == DENY {
                exec_denied = true;
            }
            &[]
        };
        // `zfs_mode_compute` takes read, write and execute in turn, for everyone@ each of the
        // owner's, the group's and others' bits.
        for (i, access) in [READ_DATA, WRITE_DATA, EXECUTE].into_iter().enumerate() {
            if a.mask & access == 0 {
                continue;
            }
            for bits in whom {
                let b = bits[i];
                if seen & b == 0 {
                    seen |= b;
                    if allow {
                        mode |= b;
                    }
                }
            }
        }
    }
    // Everyone was given execution, by owner@, group@ and everyone@ entries that all allow
    // it, and nobody denied it.
    if !exec_denied && (seen & ALL_EXECS != ALL_EXECS || mode & ALL_EXECS != ALL_EXECS) {
        exec_denied = true;
    }
    if exec_denied {
        *pflags &= !PF_NO_EXECS_DENIED;
    } else {
        *pflags |= PF_NO_EXECS_DENIED;
    }
    mode
}

/// `zfs_acl_ids_t`: who a new file belongs to, its mode, and its list.
pub(crate) struct AclIds {
    pub(crate) fuid: u64,
    pub(crate) fgid: u64,
    pub(crate) mode: u64,
    pub(crate) acl: NewAcl,
    /// The domains of the identifiers (`z_fuidp`): none without ephemeral identifiers, which
    /// FreeBSD has none of (`zfs_fuid_create` returns the identifier itself).
    pub(crate) fuidp: *mut c_void,
}

impl Drop for AclIds {
    /// `zfs_acl_ids_free`'s domains.
    fn drop(&mut self) {
        if !self.fuidp.is_null() {
            // SAFETY: made by `zfs_fuid_create` for these identifiers, freed once.
            unsafe { zfs_fuid_info_free(self.fuidp) };
        }
    }
}

/// The flags of a list's own that a `chmod` keeps (`V4_ACL_WIDE_FLAGS`).
const V4_ACL_WIDE: u64 = PF_ACL_AUTO_INHERIT | PF_ACL_DEFAULTED | PF_ACL_PROTECTED;

/// A list as read, to be changed (`zfs_acl_node_read` with `will_modify`: a copy).
fn copy_of(list: &super::acl::List) -> NewAcl {
    NewAcl {
        version: list.version,
        aces: list.aces.clone(),
        hints: 0,
    }
}

/// `zfs_acl_chmod_setattr`: the znode's list made to say `mode`, to be stored by
/// [`set_common`]. With `aclmode=discard` the list starts empty; with `groupmask` its allows
/// are cut to the group's permissions.
///
/// # Safety
/// `zp` is a live znode of an entered file system, locked for writing.
pub(crate) unsafe fn chmod_setattr(zp: *mut Znode, mode: u64) -> Result<NewAcl, Errno> {
    let z = rd!(zp, z_zfsvfs);
    let aclmode = rd!(z, z_acl_mode);
    let mut acl = if aclmode == ACL_DISCARD {
        NewAcl::new(version_of(z))
    } else {
        // SAFETY: the caller's contract.
        copy_of(&*unsafe { read_list(zp) }?)
    };
    acl.hints = rd!(zp, z_pflags) & V4_ACL_WIDE;
    let isdir = u32::from(rd!(zp, z_mode) & S_IFMT) == u32::from(abi::stat::S_IFDIR);
    acl.chmod(isdir, mode, true, aclmode == ACL_GROUPMASK);
    Ok(acl)
}

/// `zfs_acl_chown_setattr`: the znode's mode computed again from its list for its new owner
/// and group (`zfs_mode_compute`), as are its flags.
///
/// # Safety
/// `zp` is a live znode of an entered file system, locked for writing.
pub(crate) unsafe fn chown_setattr(zp: *mut Znode) -> Result<(), Errno> {
    // SAFETY: the caller's contract.
    let acl = copy_of(&*unsafe { read_list(zp) }?);
    let mut pflags = rd!(zp, z_pflags);
    let mode = mode_compute(
        u64::from(rd!(zp, z_mode)),
        &acl,
        &mut pflags,
        rd!(zp, z_uid),
        rd!(zp, z_gid),
    );
    #[allow(
        clippy::cast_possible_truncation,
        reason = "a mode, as the C's `mode_t`"
    )]
    // SAFETY: the caller's contract: the znode is the writer's.
    unsafe {
        (*zp).z_pflags = pflags;
        (*zp).z_mode = mode as u16;
    }
    Ok(())
}

/// `zfs_acl_version_zp`: the form a file system's new lists take.
pub(crate) fn version_of(zfsvfs: *mut Zfsvfs) -> u64 {
    if rd!(zfsvfs, z_version) < ZPL_VERSION_FUID {
        VERSION_INITIAL
    } else {
        VERSION_FUID_FORM
    }
}

/// `secpolicy_vnode_setids_setgids`: whether `cr` may give a file it makes the set-group-ID bit
/// with group `gid`.
fn may_setgid(cr: &Cred, gid: u32) -> bool {
    cr.in_group(gid) || cr.priv_check(Priv::VfsSetgid).is_ok()
}

/// What `zfs_acl_ids_create` is told of the new file: its kind and mode, and the owner and
/// group it is made with where they are given (`IS_ROOT_NODE`, replay, an extended attribute
/// directory: `forced`) or the group asked for (`AT_GID`).
pub(crate) struct NewFile {
    pub(crate) made: Made,
    /// `MAKEIMODE`'s: the type's bits with the permissions.
    pub(crate) mode: u64,
    pub(crate) uid: u32,
    pub(crate) gid: u32,
    pub(crate) gid_given: bool,
    pub(crate) forced: bool,
    /// `IS_ROOT_NODE`: no set-group-ID bit from a directory, and no list inherited.
    pub(crate) root: bool,
}

/// `zfs_acl_ids_create`, with a list given (`vsecp`, replay's) or not (every FreeBSD create's):
/// the owner (the creator), the group (the one asked for if the creator may, else the
/// directory's), the set-group-ID bit (a directory's passes to a new directory; a creator
/// outside the group, without the privilege, loses it), and the list, inherited from the
/// directory's where that has inheritable entries.
///
/// # Safety
/// `dzp` is a live directory's znode whose file system is entered; `cr` is live.
pub(crate) unsafe fn ids_create(
    dzp: *mut Znode,
    f: &NewFile,
    cr: *const Cred,
    vsecp: Option<&VSecAttr>,
) -> Result<AclIds, Errno> {
    let z = rd!(dzp, z_zfsvfs);
    // SAFETY: the caller's contract.
    let cred = unsafe { &*cr };
    let mut mode = f.mode;
    let made_dir = f.made == Made::Directory;
    let mut fuidp: *mut c_void = null_mut();
    let given = match vsecp {
        // SAFETY: the caller's contract, for the list.
        Some(v) => match unsafe { vsec_2_aclp(z, made_dir, v, cr, &mut fuidp) } {
            Ok(a) => Some(a),
            Err(e) => {
                if !fuidp.is_null() {
                    // SAFETY: made for this call.
                    unsafe { zfs_fuid_info_free(fuidp) };
                }
                return Err(e);
            }
        },
        None => None,
    };
    let (fuid, fgid, gid);
    if f.forced {
        // SAFETY: entered; the credential is live; replay's identifiers, mapped through its
        // record's domains.
        unsafe {
            fuid = zfs_fuid_create(
                z,
                u64::from(f.uid),
                cr.cast_mut().cast(),
                ZFS_OWNER,
                &mut fuidp,
            );
            fgid = zfs_fuid_create(
                z,
                u64::from(f.gid),
                cr.cast_mut().cast(),
                ZFS_GROUP,
                &mut fuidp,
            );
        }
        gid = f.gid;
    } else {
        fuid = u64::from(cred.uid);
        let mut g = 0u64;
        let mut chosen = 0u32;
        if f.gid_given {
            g = u64::from(f.gid);
            chosen = f.gid;
            // `secpolicy_vnode_create_gid` refuses, always.
            if g != rd!(dzp, z_gid) && !cred.in_group(f.gid) {
                g = 0;
            }
        }
        if g == 0 {
            g = rd!(dzp, z_gid);
            // SAFETY: entered; the credential is live.
            chosen = unsafe { zfs_fuid_map_id(z, g, cr.cast_mut().cast(), ZFS_GROUP) };
        }
        fgid = g;
        gid = chosen;
    }
    if !f.root && rd!(dzp, z_mode) & S_ISGID != 0 && made_dir {
        mode |= u64::from(S_ISGID);
    } else if mode & u64::from(S_ISGID) != 0 && !may_setgid(cred, gid) {
        mode &= !u64::from(S_ISGID);
    }
    let pflags = rd!(dzp, z_pflags);
    let inheriting =
        given.is_none() && !f.root && pflags & PF_INHERIT_ACE != 0 && pflags & PF_XATTR == 0;
    let (mut acl, need_chmod) = if let Some(a) = given {
        (a, false)
    } else if inheriting {
        // SAFETY: the caller's contract.
        let parent = unsafe { super::acl::read_list(dzp) }?;
        inherit(
            parent.version,
            &parent.aces,
            f.made,
            mode,
            rd!(z, z_acl_inherit),
            rd!(z, z_acl_mode),
        )
    } else {
        let mut acl = NewAcl::new(version_of(z));
        acl.hints |= PF_ACL_TRIVIAL;
        (acl, true)
    };
    if need_chmod {
        if made_dir {
            acl.hints |= PF_ACL_AUTO_INHERIT;
        }
        let inherit_prop = rd!(z, z_acl_inherit);
        let trim = rd!(z, z_acl_mode) == ACL_GROUPMASK
            && inherit_prop != ACL_PASSTHROUGH
            && inherit_prop != ACL_PASSTHROUGH_X;
        acl.chmod(made_dir, mode, false, trim);
    }
    if inheriting || vsecp.is_some() {
        let mut hints = acl.hints;
        mode = mode_compute(mode, &acl, &mut hints, fuid, fgid);
        acl.hints = hints;
        if acl.is_trivial() {
            acl.hints |= PF_ACL_TRIVIAL;
        }
    }
    Ok(AclIds {
        fuid,
        fgid,
        mode,
        acl,
        fuidp,
    })
}

/// `zfs_acl_ids_overquota`, over the C's `zfs_id_overquota`.
///
/// # Safety
/// `zfsvfs` is entered.
pub(crate) unsafe fn overquota(zfsvfs: *mut Zfsvfs, ids: &AclIds, projid: u64) -> bool {
    // SAFETY: the caller's contract.
    unsafe {
        zfs_id_overquota(zfsvfs, DMU_USERUSED_OBJECT, ids.fuid) != 0
            || zfs_id_overquota(zfsvfs, DMU_GROUPUSED_OBJECT, ids.fgid) != 0
            || (projid != DEFAULT_PROJID
                && projid != INVALID_PROJID
                && zfs_id_overquota(zfsvfs, DMU_PROJECTUSED_OBJECT, projid) != 0)
    }
}

/// `zfs_acl_xform`: a version 0 list in the FUID form, as a file system that has FUIDs
/// stores it. A name is its own FUID (`zfs_fuid_create`).
fn xform(acl: &mut NewAcl) {
    acl.version = VERSION_FUID_FORM;
}

/// `zfs_aclset_common`: `acl` stored as the znode's list, with the mode it says and the
/// flags it gives, and the change time; the kept list let go. An old znode holds the list in
/// itself if it fits (`ZFS_ACE_SPACE`), else in an object of its own.
///
/// # Safety
/// `zp` is a live znode of an entered file system, in the assigned transaction `tx`.
pub(crate) unsafe fn set_common(
    zp: *mut Znode,
    acl: &mut NewAcl,
    tx: *mut Tx,
) -> Result<(), Errno> {
    let z = rd!(zp, z_zfsvfs);
    // The znode is reached through its raw places, as the C calls below write it too.
    let mut pflags = rd!(zp, z_pflags);
    let mode = mode_compute(
        u64::from(rd!(zp, z_mode)),
        acl,
        &mut pflags,
        rd!(zp, z_uid),
        rd!(zp, z_gid),
    );
    // SAFETY: the caller's contract.
    unsafe { (*zp).z_pflags = pflags };
    #[allow(
        clippy::cast_possible_truncation,
        reason = "a mode, as the C's `mode_t`"
    )]
    {
        // SAFETY: the caller's contract.
        unsafe { (*zp).z_mode = mode as u16 };
    }
    // SAFETY: the caller's contract.
    unsafe { super::acl::forget(zp) };
    let fuids = rd!(z, z_use_fuids) != 0;
    if fuids && acl.version == VERSION_INITIAL && rd!(z, z_version) >= ZPL_VERSION_FUID {
        xform(acl);
    }
    let bytes = acl.encode();
    let count = acl.count();
    let mut ctime = [0u64; 2];
    let mut old = OldAclPhys::default();
    // SAFETY: the caller's contract: a live znode, whose flags' place outlives the update.
    let pflags_at = unsafe { (&raw mut (*zp).z_pflags).cast() };
    let mut bulk = alloc::vec![
        Bulk::of(z, ZPL_MODE, (&raw const mode).cast_mut().cast(), 8),
        Bulk::of(z, ZPL_FLAGS, pflags_at, 8),
        Bulk::of(z, ZPL_CTIME, (&raw mut ctime).cast(), 16),
    ];
    let locate = Locate { bytes: &bytes };
    if rd!(zp, z_is_sa) != 0 {
        bulk.push(Bulk::located(
            z,
            ZPL_DACL_ACES,
            locator,
            (&raw const locate).cast_mut().cast(),
            u16::try_from(bytes.len()).unwrap_or(u16::MAX),
        ));
        bulk.push(Bulk::of(
            z,
            ZPL_DACL_COUNT,
            (&raw const count).cast_mut().cast(),
            8,
        ));
    } else {
        // SAFETY: the handle is the znode's; `old` is a `zfs_acl_phys_t`'s size.
        let error = unsafe {
            sa_lookup(
                rd!(zp, z_sa_hdl),
                attr(z, ZPL_ZNODE_ACL),
                (&raw mut old).cast(),
                u32::try_from(size_of::<OldAclPhys>()).unwrap_or(0),
            )
        };
        if error != 0 {
            return Err(errno(error));
        }
        let os = rd!(z, z_os);
        let mut aoid = old.external;
        if bytes.len() > ACE_SPACE {
            // SAFETY: assigned; the objects are this znode's.
            unsafe {
                if aoid != 0 && acl.version != u64::from(old.version) {
                    let error = dmu_object_free(os, aoid, tx);
                    if error != 0 {
                        return Err(errno(error));
                    }
                    aoid = 0;
                }
                let otype = if fuids { DMU_OT_ACL } else { DMU_OT_OLDACL };
                let len = c_int::try_from(bytes.len()).unwrap_or(c_int::MAX);
                if aoid == 0 {
                    let (bonus_type, bonus_len) = if otype == DMU_OT_ACL {
                        (DMU_OT_SYSACL, DN_OLD_MAX_BONUSLEN)
                    } else {
                        (DMU_OT_NONE, 0)
                    };
                    aoid = dmu_object_alloc(os, otype, len, bonus_type, bonus_len, tx);
                } else {
                    let _ = dmu_object_set_blocksize(os, aoid, bytes.len() as u64, 0, tx);
                }
                dmu_write(
                    os,
                    aoid,
                    0,
                    bytes.len() as u64,
                    bytes.as_ptr().cast(),
                    tx,
                    DMU_READ_NO_PREFETCH,
                );
            }
            old.external = aoid;
        } else {
            if old.external != 0 {
                // SAFETY: as above.
                let error = unsafe { dmu_object_free(os, old.external, tx) };
                if error != 0 {
                    return Err(errno(error));
                }
                old.external = 0;
            }
            old.entries = [0; ACE_SPACE];
            old.entries[..bytes.len()].copy_from_slice(&bytes);
        }
        // The old form's two fields are the other way round in version 0.
        let (size, cnt) = if acl.version == VERSION_INITIAL {
            (count, bytes.len() as u64)
        } else {
            (bytes.len() as u64, count)
        };
        old.size = u32::try_from(size).unwrap_or(0);
        old.count = u16::try_from(cnt).unwrap_or(0);
        old.version = u16::try_from(acl.version).unwrap_or(0);
        bulk.push(Bulk::of(
            z,
            ZPL_ZNODE_ACL,
            (&raw mut old).cast(),
            u16::try_from(size_of::<OldAclPhys>()).unwrap_or(0),
        ));
    }
    let mut flags = (rd!(zp, z_pflags) & !PF_ACL_WIDE) | acl.hints;
    if acl.is_trivial() {
        flags |= PF_ACL_TRIVIAL;
    }
    // SAFETY: the caller's contract; the places live across the update.
    let error = unsafe {
        (*zp).z_pflags = flags;
        zfs_tstamp_update_setup(zp, STATE_CHANGED, core::ptr::null_mut(), ctime.as_mut_ptr());
        sa_bulk_update(
            rd!(zp, z_sa_hdl),
            bulk.as_mut_ptr(),
            c_int::try_from(bulk.len()).unwrap_or(0),
            tx,
        )
    };
    if error == 0 {
        Ok(())
    } else {
        Err(errno(error))
    }
}

/// `zfs_acl_phys_t`, the list inside an old znode.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct OldAclPhys {
    pub(crate) external: u64,
    pub(crate) size: u32,
    pub(crate) version: u16,
    pub(crate) count: u16,
    pub(crate) entries: [u8; ACE_SPACE],
}

impl Default for OldAclPhys {
    fn default() -> Self {
        Self {
            external: 0,
            size: 0,
            version: 0,
            count: 0,
            entries: [0; ACE_SPACE],
        }
    }
}

/// What [`locator`] hands the attribute layer.
pub(crate) struct Locate<'a> {
    pub(crate) bytes: &'a [u8],
}

/// `zfs_acl_data_locator`: the list's bytes, in one piece.
///
/// # Safety
/// `data` and `len` are writable, and `arg` is the [`Locate`] the attribute was added with.
pub(crate) unsafe extern "C" fn locator(
    data: *mut *const c_void,
    len: *mut u32,
    _total: u32,
    _start: Bool,
    arg: *mut c_void,
) {
    // SAFETY: the caller's contract.
    unsafe {
        let l = &*arg.cast::<Locate<'_>>();
        data.write(l.bytes.as_ptr().cast());
        len.write(u32::try_from(l.bytes.len()).unwrap_or(0));
    }
}

/// `vsecattr_t`: a list handed to [`zfs_setacl`] or to a create, its entries as `ace_t` and
/// `ace_object_t` one after another.
#[repr(C)]
pub(crate) struct VSecAttr {
    pub(crate) vsa_mask: u32,
    pub(crate) vsa_aclcnt: c_int,
    pub(crate) vsa_aclentp: *mut c_void,
    pub(crate) vsa_dfaclcnt: c_int,
    pub(crate) vsa_dfaclentp: *mut c_void,
    pub(crate) vsa_aclentsz: usize,
    pub(crate) vsa_aclflags: u32,
}
const _: () = {
    use core::mem::offset_of;
    assert!(offset_of!(VSecAttr, vsa_aclcnt) == 4);
    assert!(offset_of!(VSecAttr, vsa_aclentp) == 8);
    assert!(offset_of!(VSecAttr, vsa_aclentsz) == 32);
    assert!(offset_of!(VSecAttr, vsa_aclflags) == 40);
    assert!(size_of::<VSecAttr>() == 48);
};

/// `vsa_mask`'s bits.
pub(crate) const VSA_ACE: u32 = 0x10;
pub(crate) const VSA_ACECNT: u32 = 0x20;
pub(crate) const VSA_ACE_ACLFLAGS: u32 = 0x80;
/// `vsa_aclflags`' bits.
const ACL_AUTO_INHERIT: u32 = 0x1;
const ACL_PROTECTED: u32 = 0x2;
const ACL_DEFAULTED: u32 = 0x4;
/// `MAX_ACL_ENTRIES`.
pub(crate) const MAX_ACL_ENTRIES: c_int = 1024;
/// `zfs_fuid_type_t`'s entry kinds.
const ZFS_ACE_USER: c_int = 2;
const ZFS_ACE_GROUP: c_int = 3;
/// `sizeof (ace_t)` and `sizeof (ace_object_t)`.
const ACE_T: usize = 12;
const ACE_OBJECT_T: usize = 44;

/// `zfs_ace_valid`: whether an entry of `kind` with `flags` may be in `acl` of a file (or a
/// directory, `dir`), noting in the list's flags what it gives.
fn ace_valid(dir: bool, acl: &mut NewAcl, kind: u16, flags: u16) -> bool {
    if !valid_type(kind, flags) {
        return false;
    }
    if is_object(kind) {
        if acl.version < VERSION_FUID_FORM {
            return false;
        }
        acl.hints |= PF_ACL_OBJ_ACE;
    }
    if dir && flags & (FILE_INHERIT | DIRECTORY_INHERIT) != 0 {
        acl.hints |= PF_INHERIT_ACE;
    }
    !(flags & (INHERIT_ONLY | NO_PROPAGATE) != 0 && flags & (FILE_INHERIT | DIRECTORY_INHERIT) == 0)
}

/// `zfs_vsec_2_aclp`, with `zfs_copy_ace_2_oldace` and `zfs_copy_ace_2_fuid`: the list `v`
/// gives, in the file system's form, its names made FUIDs (`zfs_fuid_create`, which notes
/// their domains in `*fuidp`).
///
/// # Safety
/// `z` is entered; `cr` is live; `v`'s entries are readable for `vsa_aclcnt` of them, each as
/// long as its type says (`ace_t`, or `ace_object_t` for an object entry).
pub(crate) unsafe fn vsec_2_aclp(
    z: *mut Zfsvfs,
    dir: bool,
    v: &VSecAttr,
    cr: *const Cred,
    fuidp: &mut *mut c_void,
) -> Result<NewAcl, Errno> {
    let count = v.vsa_aclcnt;
    if count > MAX_ACL_ENTRIES || count <= 0 {
        return Err(Errno::EINVAL);
    }
    let mut acl = NewAcl::new(version_of(z));
    acl.hints = 0;
    let mut at = v.vsa_aclentp.cast::<u8>().cast_const();
    for _ in 0..count {
        // SAFETY: the caller's contract: an `ace_t` here, perhaps the start of an
        // `ace_object_t`.
        let (who, mask, flags, kind) = unsafe {
            (
                at.cast::<u32>().read_unaligned(),
                at.add(4).cast::<u32>().read_unaligned(),
                at.add(8).cast::<u16>().read_unaligned(),
                at.add(10).cast::<u16>().read_unaligned(),
            )
        };
        let mut ace = Ace {
            who: u64::from(who),
            mask,
            flags,
            kind,
            data: [0; 32],
        };
        let step = if acl.version == VERSION_INITIAL {
            ACE_T
        } else {
            let entry = flags & TYPE_FLAGS;
            if names_no_one(flags) {
                ace.who = u64::MAX;
            } else {
                let kind = if entry == 0 {
                    ZFS_ACE_USER
                } else {
                    ZFS_ACE_GROUP
                };
                // SAFETY: entered; the credential is live.
                ace.who = unsafe {
                    zfs_fuid_create(z, u64::from(who), cr.cast_mut().cast(), kind, fuidp)
                };
            }
            if is_object(kind) {
                // SAFETY: the caller's contract: an object entry is an `ace_object_t`.
                unsafe {
                    core::ptr::copy_nonoverlapping(at.add(ACE_T), ace.data.as_mut_ptr(), 32);
                }
                ACE_OBJECT_T
            } else {
                ACE_T
            }
        };
        if !ace_valid(dir, &mut acl, kind, flags) {
            return Err(Errno::EINVAL);
        }
        acl.aces.push(ace);
        at = at.wrapping_add(step);
    }
    if v.vsa_mask & VSA_ACE_ACLFLAGS != 0 {
        for (bit, hint) in [
            (ACL_PROTECTED, PF_ACL_PROTECTED),
            (ACL_DEFAULTED, PF_ACL_DEFAULTED),
            (ACL_AUTO_INHERIT, PF_ACL_AUTO_INHERIT),
        ] {
            if v.vsa_aclflags & bit != 0 {
                acl.hints |= hint;
            }
        }
    }
    Ok(acl)
}

/// `zfs_setacl`: the list `vsecp` gives made the file's (`zfs_aclset_common`), with the mode
/// it implies, and logged (`zfs_log_acl`). `zfs_setsecattr` (replay's `TX_ACL`) calls it.
///
/// # Safety
/// The C's contract: `zp` is a live znode of an entered file system, its vnode locked for
/// writing (or replaying); `vsecp` is a `vsecattr_t` whose entries are readable as
/// [`vsec_2_aclp`] needs; `cr` is a live credential.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn zfs_setacl(
    zp: *mut Znode,
    vsecp: *mut VSecAttr,
    skipaclchk: Bool,
    cr: *mut c_void,
) -> c_int {
    // SAFETY: the caller's contract.
    match unsafe { setacl(zp, vsecp, skipaclchk != 0, cr.cast()) } {
        Ok(()) => 0,
        Err(e) => e as c_int,
    }
}

/// [`zfs_setacl`]'s body.
///
/// # Safety
/// As [`zfs_setacl`].
unsafe fn setacl(
    zp: *mut Znode,
    vsecp: *mut VSecAttr,
    skipaclchk: bool,
    cr: *const Cred,
) -> Result<(), Errno> {
    use super::unlink::{acl_version, external_acl};
    let z = rd!(zp, z_zfsvfs);
    // SAFETY: the caller's contract.
    let v = unsafe { &*vsecp };
    if v.vsa_mask & (VSA_ACE | VSA_ACECNT) == 0 {
        return Err(Errno::ENOSYS);
    }
    if rd!(zp, z_pflags) & PF_IMMUTABLE != 0 {
        return Err(Errno::EPERM);
    }
    // SAFETY: the caller's contract.
    unsafe { super::acl::zaccess(zp, WRITE_ACL, 0, skipaclchk, cr) }?;
    let dir = u32::from(rd!(zp, z_mode) & S_IFMT) == u32::from(abi::stat::S_IFDIR);
    let mut fuidp: *mut c_void = null_mut();
    let free = |fuidp: *mut c_void| {
        if !fuidp.is_null() {
            // SAFETY: made by `zfs_fuid_create` for this call, not yet freed.
            unsafe { zfs_fuid_info_free(fuidp) };
        }
    };
    // SAFETY: the caller's contract.
    let mut acl = match unsafe { vsec_2_aclp(z, dir, v, cr, &mut fuidp) } {
        Ok(a) => a,
        Err(e) => {
            free(fuidp);
            return Err(e);
        }
    };
    // The list's own flags kept unless the caller gives them.
    if v.vsa_mask & VSA_ACE_ACLFLAGS == 0 {
        acl.hints |= rd!(zp, z_pflags) & V4_ACL_WIDE;
    }
    let bytes = acl.bytes();
    let len = c_int::try_from(bytes).unwrap_or(c_int::MAX);
    // SAFETY: entered; the znode and its handle are live for the call.
    let tx = unsafe { dmu_tx_create(rd!(z, z_os)) };
    let fuid_dirtied = rd!(z, z_fuid_dirty) != 0;
    // SAFETY: as above, for the holds.
    unsafe {
        dmu_tx_hold_sa(tx, rd!(zp, z_sa_hdl), 1);
        if fuid_dirtied {
            zfs_fuid_txhold(z, tx);
        }
        let acl_obj = external_acl(zp);
        if acl_obj != 0 {
            if rd!(z, z_version) >= ZPL_VERSION_FUID && acl_version(zp) == VERSION_INITIAL {
                dmu_tx_hold_free(tx, acl_obj, 0, u64::MAX);
                dmu_tx_hold_write(tx, DMU_NEW_OBJECT, 0, len);
            } else {
                dmu_tx_hold_write(tx, acl_obj, 0, len);
            }
        } else if rd!(zp, z_is_sa) == 0 && bytes > ACE_SPACE {
            dmu_tx_hold_write(tx, DMU_NEW_OBJECT, 0, len);
        }
        zfs_sa_upgrade_txholds(tx, zp);
    }
    // SAFETY: as above.
    let e = unsafe { dmu_tx_assign(tx, DMU_TX_WAIT) };
    if e != 0 {
        // SAFETY: not assigned: given up.
        unsafe { dmu_tx_abort(tx) };
        free(fuidp);
        return Err(errno(e));
    }
    // FreeBSD asserts this cannot fail; an error is the answer, after the commit.
    // SAFETY: assigned; the znode is the writer's.
    let r = unsafe { set_common(zp, &mut acl, tx) };
    // SAFETY: as above.
    unsafe {
        if fuid_dirtied {
            zfs_fuid_sync(z, tx);
        }
        zfs_log_acl(rd!(z, z_log), tx, zp, vsecp.cast(), fuidp);
    }
    free(fuidp);
    // SAFETY: assigned, now committed.
    unsafe { dmu_tx_commit(tx) };
    r
}
