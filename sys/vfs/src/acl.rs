// SPDX-License-Identifier: BSD-2-Clause
//! POSIX.1e access control lists, as UFS keeps them: in the system
//! namespace's `posix1e.acl_access` and `posix1e.acl_default` extended
//! attributes, each a `struct oldacl`, on a mount with `MNT_ACLS`. The
//! mode stays the truth for the owner, the group class (the mask, if
//! there is one), and others: an ACL read back is brought in line with it,
//! and an access ACL written sets it.
//!
//! Behavior reference: sys/kern/subr_acl_posix1e.c, sys/kern/vfs_acl.c,
//! sys/ufs/ufs/ufs_acl.c, and `ufs_accessx` and the `ufs_do_posix1e_acl_
//! inheritance_*` functions in sys/ufs/ufs/ufs_vnops.c.

use alloc::vec::Vec;

use abi::acl::{
    ACL_EXECUTE, ACL_GROUP, ACL_GROUP_OBJ, ACL_MASK, ACL_OTHER, ACL_PERM_BITS, ACL_READ,
    ACL_UNDEFINED_ID, ACL_USER, ACL_USER_OBJ, ACL_WRITE, AclEntry, OLDACL_MAX_ENTRIES,
    POSIX1E_ACL_ACCESS_EXTATTR_NAME, POSIX1E_ACL_DEFAULT_EXTATTR_NAME,
};
use abi::errno::Errno;
use abi::event::NOTE_ATTRIB;
use abi::mount::{MNT_ACLS, MNT_NFS4ACLS};
use abi::stat::{APPEND, IMMUTABLE};
use sched::Sleepable;
use security::{Cred, Priv};

use crate::node::{Attr, Kind, Node, SetAttr};
use crate::ops::{self, VEXEC, VREAD, VWRITE, extattr};
use crate::vnode::Vnode;

/// The mode bits an ACL speaks for (`ACL_OVERRIDE_MASK`); the rest
/// (`ACL_PRESERVE_MASK`) it leaves alone.
const OVERRIDE: u16 = 0o777;

/// What an `__acl_*` call names, its old types already mapped to the new
/// (`acl_type_unold`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    Access,
    Default,
    Nfs4,
}

impl Type {
    /// `ACL_TYPE_*`; `EINVAL` for anything else.
    pub fn from_raw(t: u32) -> Result<Self, Errno> {
        use abi::acl::{
            ACL_TYPE_ACCESS, ACL_TYPE_ACCESS_OLD, ACL_TYPE_DEFAULT, ACL_TYPE_DEFAULT_OLD,
            ACL_TYPE_NFS4,
        };
        match t {
            ACL_TYPE_ACCESS | ACL_TYPE_ACCESS_OLD => Ok(Self::Access),
            ACL_TYPE_DEFAULT | ACL_TYPE_DEFAULT_OLD => Ok(Self::Default),
            ACL_TYPE_NFS4 => Ok(Self::Nfs4),
            _ => Err(Errno::EINVAL),
        }
    }

    fn attr_name(self) -> &'static [u8] {
        match self {
            Self::Default => POSIX1E_ACL_DEFAULT_EXTATTR_NAME,
            _ => POSIX1E_ACL_ACCESS_EXTATTR_NAME,
        }
    }
}

/// A POSIX.1e ACL: its entries, in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Acl(pub Vec<AclEntry>);

/// `struct oldacl`'s size: a count, then 32 entries of a tag, an id, and
/// a `mode_t` permission, padded.
pub const OLDACL_SIZE: usize = 4 + OLDACL_MAX_ENTRIES * 12;

fn entry(tag: u32, perm: u32) -> AclEntry {
    AclEntry {
        ae_tag: tag,
        ae_id: ACL_UNDEFINED_ID,
        ae_perm: perm,
        ae_entry_type: 0,
        ae_flags: 0,
    }
}

/// The permissions mode `m` gives an `_OBJ` entry or others
/// (`acl_posix1e_mode_to_perm`).
fn perm_of(tag: u32, m: u16) -> u32 {
    let shift = match tag {
        ACL_USER_OBJ => 6,
        ACL_GROUP_OBJ => 3,
        _ => 0,
    };
    u32::from(m >> shift) & ACL_PERM_BITS
}

/// What permissions `p` grant, as access modes.
fn granted(p: u32) -> u32 {
    let mut g = 0;
    if p & ACL_EXECUTE != 0 {
        g |= VEXEC;
    }
    if p & ACL_READ != 0 {
        g |= VREAD;
    }
    if p & ACL_WRITE != 0 {
        g |= VWRITE;
    }
    g
}

impl Acl {
    /// The three entries a mode stands for.
    pub fn of_mode(m: u16) -> Self {
        Self(
            [ACL_USER_OBJ, ACL_GROUP_OBJ, ACL_OTHER]
                .into_iter()
                .map(|t| entry(t, perm_of(t, m)))
                .collect(),
        )
    }

    fn find(&self, tag: u32) -> Option<&AclEntry> {
        self.0.iter().find(|e| e.ae_tag == tag)
    }

    /// `struct oldacl`, as UFS stores it (`acl_copy_oldacl_into_acl`):
    /// `EPERM` for a stored ACL of the wrong size, `EINVAL` for a count
    /// out of range.
    pub fn decode(b: &[u8]) -> Result<Self, Errno> {
        if b.len() != OLDACL_SIZE {
            return Err(Errno::EPERM);
        }
        let word = |at: usize| u32::from_ne_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
        // `acl_cnt` is an `int`: a negative one is past the limit too.
        let n = usize::try_from(word(0))
            .ok()
            .filter(|&n| n <= OLDACL_MAX_ENTRIES)
            .ok_or(Errno::EINVAL)?;
        Ok(Self(
            (0..n)
                .map(|i| {
                    let at = 4 + i * 12;
                    AclEntry {
                        ae_tag: word(at),
                        ae_id: word(at + 4),
                        ae_perm: u32::from(u16::from_ne_bytes([b[at + 8], b[at + 9]])),
                        ae_entry_type: 0,
                        ae_flags: 0,
                    }
                })
                .collect(),
        ))
    }

    /// The `struct oldacl` to store (`acl_copy_acl_into_oldacl`): `EINVAL`
    /// past its 32 entries.
    pub fn encode(&self) -> Result<Vec<u8>, Errno> {
        if self.0.len() > OLDACL_MAX_ENTRIES {
            return Err(Errno::EINVAL);
        }
        let mut b = alloc::vec![0u8; OLDACL_SIZE];
        let n = u32::try_from(self.0.len()).map_err(|_| Errno::EINVAL)?;
        b[..4].copy_from_slice(&n.to_ne_bytes());
        for (i, e) in self.0.iter().enumerate() {
            let at = 4 + i * 12;
            b[at..at + 4].copy_from_slice(&e.ae_tag.to_ne_bytes());
            b[at + 4..at + 8].copy_from_slice(&e.ae_id.to_ne_bytes());
            // `mode_t`: the permission bits fit (`check` saw to that).
            let perm = u16::try_from(e.ae_perm & ACL_PERM_BITS).unwrap_or(0);
            b[at + 8..at + 10].copy_from_slice(&perm.to_ne_bytes());
        }
        Ok(b)
    }

    /// Whether this is a valid POSIX.1e ACL (`acl_posix1e_check`): one
    /// owner, owning group, and others entry, a mask if there are named
    /// users or groups, an id on each of those, and no permissions but
    /// read, write, and execute. `EINVAL` if not. Whatever id the other
    /// entries carry becomes `ACL_UNDEFINED_ID`, as FreeBSD's does (libc
    /// leaves the ones it parses from text at 0).
    pub fn check(&mut self) -> Result<(), Errno> {
        let mut count = [0usize; 6];
        for e in &mut self.0 {
            let (slot, named) = match e.ae_tag {
                ACL_USER_OBJ => (0, false),
                ACL_USER => (1, true),
                ACL_GROUP_OBJ => (2, false),
                ACL_GROUP => (3, true),
                ACL_MASK => (4, false),
                ACL_OTHER => (5, false),
                _ => return Err(Errno::EINVAL),
            };
            if !named {
                e.ae_id = ACL_UNDEFINED_ID;
            } else if e.ae_id == ACL_UNDEFINED_ID {
                return Err(Errno::EINVAL);
            }
            if e.ae_perm & !ACL_PERM_BITS != 0 {
                return Err(Errno::EINVAL);
            }
            count[slot] += 1;
        }
        let [user_obj, user, group_obj, group, mask, other] = count;
        if user_obj != 1 || group_obj != 1 || other != 1 || mask > 1 {
            return Err(Errno::EINVAL);
        }
        if (user != 0 || group != 0) && mask != 1 {
            return Err(Errno::EINVAL);
        }
        Ok(())
    }

    /// The permission bits this ACL makes the mode (`acl_posix1e_acl_to_mode`):
    /// the owner's, the mask's (or the owning group's), and others'. `None`
    /// for one missing an entry it needs.
    pub fn to_mode(&self) -> Option<u16> {
        let user = self.find(ACL_USER_OBJ)?;
        let group = self.find(ACL_MASK).or_else(|| self.find(ACL_GROUP_OBJ))?;
        let other = self.find(ACL_OTHER)?;
        let bits = |p: u32| (p & ACL_PERM_BITS) as u16;
        Some(bits(user.ae_perm) << 6 | bits(group.ae_perm) << 3 | bits(other.ae_perm))
    }

    /// Brought in line with mode `m` (`ufs_sync_acl_from_inode`): the
    /// owner's, others', and the mask's (or, without one, the owning
    /// group's) permissions are the mode's.
    pub fn sync_from_mode(&mut self, m: u16) {
        let has_mask = self.find(ACL_MASK).is_some();
        for e in &mut self.0 {
            match e.ae_tag {
                ACL_USER_OBJ | ACL_OTHER => {
                    e.ae_perm = perm_of(e.ae_tag, m);
                    e.ae_id = ACL_UNDEFINED_ID;
                }
                ACL_MASK => {
                    e.ae_perm = perm_of(ACL_GROUP_OBJ, m);
                    e.ae_id = ACL_UNDEFINED_ID;
                }
                ACL_GROUP_OBJ => {
                    if !has_mask {
                        e.ae_perm = perm_of(ACL_GROUP_OBJ, m);
                    }
                    e.ae_id = ACL_UNDEFINED_ID;
                }
                _ => {}
            }
        }
    }

    /// Whether `cred` may access a node owned by `uid` and `gid` as `want`
    /// says under this ACL (`vaccess_acl_posix1e`): the owner by its
    /// entry; else a named user's, masked; else the best of the groups the
    /// caller is in, masked; else others'. What the matching entry does
    /// not grant, a privilege may, as in `ops::access`.
    pub fn access(
        &self,
        kind: Kind,
        uid: u32,
        gid: u32,
        cred: &Cred,
        want: u32,
    ) -> Result<(), Errno> {
        let held = |p| cred.priv_check(p).is_ok();
        let mut privileged = 0;
        if want & VEXEC != 0
            && if kind == Kind::Directory {
                held(Priv::VfsLookup)
            } else {
                self.to_mode().is_some_and(|m| m & 0o111 != 0) && held(Priv::VfsExec)
            }
        {
            privileged |= VEXEC;
        }
        if want & VREAD != 0 && held(Priv::VfsRead) {
            privileged |= VREAD;
        }
        if want & VWRITE != 0 && held(Priv::VfsWrite) {
            privileged |= VWRITE;
        }
        let enough = |g: u32| want & (g | privileged) == want;
        if cred.uid == uid
            && let Some(e) = self.find(ACL_USER_OBJ)
        {
            return if enough(granted(e.ae_perm)) {
                Ok(())
            } else {
                Err(Errno::EACCES)
            };
        }
        let Some(other) = self.find(ACL_OTHER) else {
            return Err(Errno::EPERM);
        };
        let mask = self
            .find(ACL_MASK)
            .map_or(VEXEC | VREAD | VWRITE, |e| granted(e.ae_perm));
        if let Some(e) = self
            .0
            .iter()
            .find(|e| e.ae_tag == ACL_USER && e.ae_id == cred.uid)
        {
            return if enough(granted(e.ae_perm) & mask) {
                Ok(())
            } else {
                Err(Errno::EACCES)
            };
        }
        // The groups: any that grants it outright, else any that grants
        // it with privilege; one that matches ends the search either way.
        let groups: Vec<u32> = self
            .0
            .iter()
            .filter(|e| match e.ae_tag {
                ACL_GROUP_OBJ => cred.in_group(gid),
                ACL_GROUP => cred.in_group(e.ae_id),
                _ => false,
            })
            .map(|e| granted(e.ae_perm) & mask)
            .collect();
        if !groups.is_empty() {
            return if groups.iter().any(|&g| want & g == want) || groups.iter().any(|&g| enough(g))
            {
                Ok(())
            } else {
                Err(Errno::EACCES)
            };
        }
        if enough(granted(other.ae_perm)) {
            Ok(())
        } else {
            Err(Errno::EACCES)
        }
    }
}

/// The mode a node made with mode `m` under a directory whose default
/// ACL is `dacl` gets (`acl_posix1e_newfilemode`): no permission the
/// default ACL withholds.
pub fn new_file_mode(m: u16, dacl: &Acl) -> u16 {
    (m & !OVERRIDE) | (m & OVERRIDE & dacl.to_mode().unwrap_or(OVERRIDE))
}

/// Whether `v`'s mount keeps POSIX.1e ACLs.
pub fn enabled(v: &Vnode) -> bool {
    // A layer's ACLs are the file system's below (nullfs bypasses
    // `VOP_GETACL` and `VOP_ACCESS`).
    match v.lower() {
        Some(l) => enabled(l),
        None => v.mount().flags() & MNT_ACLS != 0,
    }
}

/// The stored ACL of `ty` on `node`, if it has one.
fn stored(s: &Sleepable, node: &dyn Node, ty: Type) -> Result<Option<Acl>, Errno> {
    match node.get_extattr(s, &Cred::root(), extattr::SYSTEM, ty.attr_name()) {
        Ok(b) => Acl::decode(&b).map(Some),
        Err(Errno::ENOATTR) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The default ACL a new node under `dir` inherits, if `dir`'s mount
/// keeps ACLs and it has a non-empty one.
pub(crate) fn inherited(s: &Sleepable, dir: &Vnode, node: &dyn Node) -> Result<Option<Acl>, Errno> {
    if !enabled(dir) {
        return Ok(None);
    }
    Ok(stored(s, node, Type::Default)?.filter(|a| !a.0.is_empty()))
}

/// Gives the new node `v`, made with mode `m` under a directory whose
/// default ACL is `dacl`, its ACLs (`ufs_do_posix1e_acl_inheritance_*`):
/// the default ACL in line with `m` as its access ACL and, for a
/// directory, the default ACL as its own.
pub(crate) fn inherit(s: &Sleepable, v: &Vnode, m: u16, dacl: &Acl) -> Result<(), Errno> {
    let mut access = dacl.clone();
    access.sync_from_mode(m);
    let mut st = v.write(s);
    let node = st.live_mut()?.node_mut();
    node.set_extattr(
        s,
        &Cred::root(),
        extattr::SYSTEM,
        POSIX1E_ACL_ACCESS_EXTATTR_NAME,
        &access.encode()?,
    )?;
    if v.is_dir() {
        node.set_extattr(
            s,
            &Cred::root(),
            extattr::SYSTEM,
            POSIX1E_ACL_DEFAULT_EXTATTR_NAME,
            &dacl.encode()?,
        )?;
    }
    Ok(())
}

/// Whether `cred` may access `v` as `want` says (`ufs_accessx`): by its
/// access ACL on a mount that keeps them, by its mode otherwise.
pub fn access(s: &Sleepable, v: &Vnode, cred: &Cred, want: u32) -> Result<(), Errno> {
    // fdescfs has a check of its own; a layer asks the vnode below
    // (`null_access`), the caller having refused writes to a read-only
    // layer.
    if !v.mount().access_checked() {
        return v.mount().fs().access(s, v, want);
    }
    if let Some(l) = v.lower() {
        return access(s, l, cred, want);
    }
    if !enabled(v) && !nfs4_enabled(v) && !v.mount().decides() {
        return ops::access_perm(&v.perm(s)?, v.kind(), cred, want);
    }
    let st = v.read(s);
    let node = st.live()?.node();
    access_locked(s, v, node, cred, want)
}

/// `access`, for `v` locked, with its node `node`. The node's attributes are read only where
/// the file system does not decide itself: one may have to ask for them.
pub(crate) fn access_locked(
    s: &Sleepable,
    v: &Vnode,
    node: &dyn Node,
    cred: &Cred,
    want: u32,
) -> Result<(), Errno> {
    if !v.mount().access_checked() {
        return v.mount().fs().access(s, v, want);
    }
    if let Some(l) = v.lower() {
        return access(s, l, cred, want);
    }
    if v.mount().decides()
        && let Some(r) = node.access(s, cred, want)
    {
        return r;
    }
    if nfs4_enabled(v) {
        return nfs4_access(s, v.kind(), node, cred, want);
    }
    let a = &node.getperm(s)?;
    if enabled(v)
        && let Ok(Some(mut acl)) = stored(s, node, Type::Access)
    {
        if want & VWRITE != 0 && a.flags & IMMUTABLE != 0 {
            return Err(Errno::EPERM);
        }
        acl.sync_from_mode(a.mode);
        return acl.access(v.kind(), a.uid, a.gid, cred, want);
    }
    ops::access_perm(a, v.kind(), cred, want)
}

/// Which kind of ACL a mount keeps: `EOPNOTSUPP` for none, `EINVAL` for
/// an `ACL_TYPE_NFS4` request on a POSIX.1e mount (and the reverse), or
/// a default ACL asked of anything but a directory.
fn supported(v: &Vnode, ty: Type) -> Result<(), Errno> {
    // Through a layer, the file system below answers: nullfs passes `VOP_GETACL`, `VOP_SETACL`
    // and `VOP_ACLCHECK` down.
    let flags = v.lowest().mount().flags();
    if flags & (MNT_ACLS | MNT_NFS4ACLS) == 0 {
        return Err(Errno::EOPNOTSUPP);
    }
    let nfs4 = flags & MNT_NFS4ACLS != 0;
    if (ty == Type::Nfs4) != nfs4 {
        return Err(Errno::EINVAL);
    }
    if ty == Type::Default && !v.is_dir() {
        return Err(Errno::EINVAL);
    }
    // A device node has no extended attributes to keep one in
    // (`ffs_getextattr` and `ffs_setextattr`: `VN_ISDEV`).
    if matches!(v.kind(), Kind::CharDevice | Kind::BlockDevice) {
        return Err(Errno::EOPNOTSUPP);
    }
    Ok(())
}

/// `__acl_get_*` (`ufs_getacl_posix1e`): the access ACL in line with the
/// mode, or the three entries the mode stands for; a directory's default
/// ACL, or an empty one.
pub fn get(s: &Sleepable, v: &Vnode, cred: &Cred, ty: Type) -> Result<Acl, Errno> {
    // A file system that keeps its lists answers itself; through a layer, the one below
    // (nullfs passes `VOP_GETACL` down).
    {
        let st = v.lowest().read(s);
        if let Some(r) = st.live()?.node().get_acl(s, cred, ty) {
            return r;
        }
    }
    supported(v, ty)?;
    if ty == Type::Nfs4 {
        return nfs4_get(s, v, cred);
    }
    let a = v.attr(s)?;
    let st = v.read(s);
    let acl = stored(s, st.live()?.node(), ty)?;
    Ok(match (ty, acl) {
        (Type::Access, Some(mut acl)) => {
            acl.sync_from_mode(a.mode);
            acl
        }
        (Type::Access, None) => Acl::of_mode(a.mode),
        (_, acl) => acl.unwrap_or_default(),
    })
}

/// `__acl_aclcheck_*` (`ufs_aclcheck_posix1e`): whether `acl` could be
/// set on `v` as `ty`, its ids normalized as [`Acl::check`] does.
pub fn check(s: &Sleepable, v: &Vnode, ty: Type, acl: &mut Acl) -> Result<(), Errno> {
    {
        let st = v.lowest().read(s);
        if let Some(r) = st.live()?.node().check_acl(ty, acl) {
            return r;
        }
    }
    supported(v, ty)?;
    if ty == Type::Nfs4 {
        return nfs4_check(v, acl);
    }
    if acl.0.len() > OLDACL_MAX_ENTRIES {
        return Err(Errno::EINVAL);
    }
    acl.check()
}

/// `__acl_set_*`, or with no `acl`, `__acl_delete_*` (`ufs_setacl_posix1e`):
/// the caller must own `v` (or hold `PRIV_VFS_ADMIN`), and `v` must be
/// neither immutable nor append-only. An access ACL sets the mode's
/// permission bits.
pub fn set(
    s: &Sleepable,
    v: &Vnode,
    cred: &Cred,
    ty: Type,
    acl: Option<&Acl>,
) -> Result<(), Errno> {
    // A file system that keeps its lists decides (its own read-only refusal included), after a
    // read-only layer over it has refused.
    if v.mount().read_only() && !core::ptr::eq(v, v.lowest()) {
        return Err(Errno::EROFS);
    }
    let own = {
        let mut st = v.lowest().write(s);
        st.live_mut()?.node_mut().set_acl(s, cred, ty, acl)
    };
    if let Some(r) = own {
        r?;
        if !core::ptr::eq(v, v.lowest()) {
            v.knote(NOTE_ATTRIB);
        }
        v.lowest().knote(NOTE_ATTRIB);
        crate::inotify::event(v.lowest(), abi::inotify::IN_ATTRIB);
        return Ok(());
    }
    if ty == Type::Nfs4 {
        supported(v, ty)?;
        return nfs4_set(s, v, cred, acl);
    }
    let acl = match acl {
        Some(acl) => {
            let mut acl = acl.clone();
            check(s, v, ty, &mut acl)?;
            Some(acl)
        }
        None => {
            supported(v, ty)?;
            if ty != Type::Default {
                return Err(Errno::EINVAL);
            }
            None
        }
    };
    if v.mount().read_only() {
        return Err(Errno::EROFS);
    }
    let a: Attr = v.attr(s)?;
    if a.flags & (IMMUTABLE | APPEND) != 0 {
        return Err(Errno::EPERM);
    }
    if cred.uid != a.uid {
        cred.priv_check(Priv::VfsAdmin)?;
    }
    {
        let mut st = v.write(s);
        let node = st.live_mut()?.node_mut();
        match &acl {
            Some(acl) => node.set_extattr(
                s,
                &Cred::root(),
                extattr::SYSTEM,
                ty.attr_name(),
                &acl.encode()?,
            )?,
            None => match node.delete_extattr(s, &Cred::root(), extattr::SYSTEM, ty.attr_name()) {
                Ok(()) | Err(Errno::ENOATTR) => {}
                Err(e) => return Err(e),
            },
        }
        if ty == Type::Access
            && let Some(m) = acl.as_ref().and_then(Acl::to_mode)
        {
            node.setattr(
                s,
                &Cred::root(),
                &SetAttr {
                    mode: Some((a.mode & !OVERRIDE) | m),
                    ..SetAttr::default()
                },
            )?;
        }
    }
    v.knote(NOTE_ATTRIB);
    crate::inotify::event(v, abi::inotify::IN_ATTRIB);
    Ok(())
}

// NFSv4 access control lists, as UFS keeps them with `nfsv4acls` (docs/storage/vfs.md §16, K4): a
// whole `struct acl` in the system namespace's `nfs4.acl` extended attribute, none when the list
// is trivial (what the mode says); the mode follows the list, and a `chmod` rewrites the list.
// Behavior reference: `ufs_getacl_nfs4_internal`, `ufs_setacl_nfs4_internal`, `ufs_setacl_nfs4`,
// `ufs_aclcheck_nfs4` (sys/ufs/ufs/ufs_acl.c), `ufs_update_nfs4_acl_after_mode_change` and
// `ufs_do_nfs4_acl_inheritance` (sys/ufs/ufs/ufs_vnops.c); the rules are `crate::acl_nfs4`'s.

use crate::acl_nfs4::{self as nfs4, Nfs4Acl};

/// `struct acl` as stored: its counts, four spare words, and `ACL_MAX_ENTRIES` entries.
const NFS4_RAW_SIZE: usize = core::mem::size_of::<abi::acl::Acl>();
/// Where the entries start in a `struct acl`.
const NFS4_ENTRIES: usize = 24;
const NFS4_ENTRY_SIZE: usize = core::mem::size_of::<AclEntry>();

/// Whether `v`'s mount keeps NFSv4 access control lists (`MNT_NFS4ACLS`); a layer's are the
/// file system's below.
pub fn nfs4_enabled(v: &Vnode) -> bool {
    match v.lower() {
        Some(l) => nfs4_enabled(l),
        None => v.mount().flags() & MNT_NFS4ACLS != 0,
    }
}

fn nfs4_word(b: &[u8], at: usize) -> u32 {
    u32::from_ne_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// A stored `struct acl`, if it is one: the whole size, `acl_maxcnt` and a count it holds.
fn nfs4_decode(b: &[u8]) -> Option<Nfs4Acl> {
    if b.len() != NFS4_RAW_SIZE {
        return None;
    }
    let n = usize::try_from(nfs4_word(b, 4))
        .ok()
        .filter(|&n| n <= abi::acl::ACL_MAX_ENTRIES)?;
    Some(Nfs4Acl(
        (0..n)
            .map(|i| {
                let at = NFS4_ENTRIES + i * NFS4_ENTRY_SIZE;
                AclEntry {
                    ae_tag: nfs4_word(b, at),
                    ae_id: nfs4_word(b, at + 4),
                    ae_perm: nfs4_word(b, at + 8),
                    ae_entry_type: u16::from_ne_bytes([b[at + 12], b[at + 13]]),
                    ae_flags: u16::from_ne_bytes([b[at + 14], b[at + 15]]),
                }
            })
            .collect(),
    ))
}

/// `acl` as FreeBSD stores it: a zeroed `struct acl`, `acl_maxcnt` `ACL_MAX_ENTRIES`.
fn nfs4_encode(acl: &Nfs4Acl) -> Result<Vec<u8>, Errno> {
    if acl.0.len() > abi::acl::ACL_MAX_ENTRIES {
        return Err(Errno::EINVAL);
    }
    let mut b = alloc::vec![0u8; NFS4_RAW_SIZE];
    b[..4].copy_from_slice(&abi::acl::ACL_MAX_COUNT.to_ne_bytes());
    let n = u32::try_from(acl.0.len()).map_err(|_| Errno::EINVAL)?;
    b[4..8].copy_from_slice(&n.to_ne_bytes());
    for (i, e) in acl.0.iter().enumerate() {
        let at = NFS4_ENTRIES + i * NFS4_ENTRY_SIZE;
        b[at..at + 4].copy_from_slice(&e.ae_tag.to_ne_bytes());
        b[at + 4..at + 8].copy_from_slice(&e.ae_id.to_ne_bytes());
        b[at + 8..at + 12].copy_from_slice(&e.ae_perm.to_ne_bytes());
        b[at + 12..at + 14].copy_from_slice(&e.ae_entry_type.to_ne_bytes());
        b[at + 14..at + 16].copy_from_slice(&e.ae_flags.to_ne_bytes());
    }
    Ok(b)
}

/// The list of `node`, of kind `kind` with attributes `a` (`ufs_getacl_nfs4_internal`): the
/// stored one, or with none the trivial list of its mode; `EPERM` for a stored one that is not
/// a whole valid list, since the file's protection is then unknown.
fn nfs4_of(s: &Sleepable, node: &dyn Node, kind: Kind, a: &Attr) -> Result<Nfs4Acl, Errno> {
    match node.get_extattr(
        s,
        &Cred::root(),
        extattr::SYSTEM,
        abi::acl::NFS4_ACL_EXTATTR_NAME,
    ) {
        Err(Errno::ENOATTR) => Ok(nfs4::trivial_from_mode(a.mode, a.uid)),
        Err(e) => Err(e),
        Ok(b) => {
            let acl = nfs4_decode(&b).ok_or(Errno::EPERM)?;
            nfs4::check(&acl, kind == Kind::Directory).map_err(|_| Errno::EPERM)?;
            Ok(acl)
        }
    }
}

/// Keeps `acl` for `node`, whose attributes were `a` (`ufs_setacl_nfs4_internal`): a trivial
/// list is no stored list; the mode's permission bits then follow the list.
fn nfs4_store(s: &Sleepable, node: &mut dyn Node, a: &Attr, acl: &Nfs4Acl) -> Result<(), Errno> {
    let name = abi::acl::NFS4_ACL_EXTATTR_NAME;
    let r = if nfs4::is_trivial(acl, a.uid) {
        match node.delete_extattr(s, &Cred::root(), extattr::SYSTEM, name) {
            Err(Errno::ENOATTR) => Ok(()),
            r => r,
        }
    } else {
        node.set_extattr(s, &Cred::root(), extattr::SYSTEM, name, &nfs4_encode(acl)?)
    };
    match r {
        Err(Errno::ENOATTR) => return Err(Errno::EOPNOTSUPP),
        Err(e) => return Err(e),
        Ok(()) => {}
    }
    let mut mode = a.mode;
    nfs4::sync_mode_from_acl(&mut mode, acl);
    node.setattr(
        s,
        &Cred::root(),
        &SetAttr {
            mode: Some((a.mode & !OVERRIDE) | mode),
            ..SetAttr::default()
        },
    )
}

/// `access` on an NFSv4 mount (`ufs_accessx`): no change to an immutable file, then the list.
fn nfs4_access(
    s: &Sleepable,
    kind: Kind,
    node: &dyn Node,
    cred: &Cred,
    want: u32,
) -> Result<(), Errno> {
    let a = node.attr(s);
    // The administrative rights stay, so the immutable flag can be taken off again.
    if want & (nfs4::VMODIFY_PERMS & !nfs4::VADMIN_PERMS) != 0
        && a.flags & (IMMUTABLE | abi::stat::SF_SNAPSHOT) != 0
    {
        return Err(Errno::EPERM);
    }
    match nfs4_of(s, node, kind, &a) {
        Ok(acl) => nfs4::vaccess(kind, a.uid, a.gid, &acl, want, cred),
        // As FreeBSD falls back to the mode for a list it cannot read.
        Err(_) => nfs4::vaccess(
            kind,
            a.uid,
            a.gid,
            &nfs4::trivial_from_mode(a.mode, a.uid),
            want,
            cred,
        ),
    }
}

/// After a `chmod` of `node` on an NFSv4 mount (`ufs_update_nfs4_acl_after_mode_change`): the
/// list takes the new mode.
pub(crate) fn nfs4_after_chmod(s: &Sleepable, v: &Vnode, node: &mut dyn Node) -> Result<(), Errno> {
    let a = node.attr(s);
    let mut acl = nfs4_of(s, node, v.kind(), &a)?;
    nfs4::sync_acl_from_mode(&mut acl, a.mode, a.uid);
    nfs4_store(s, node, &a, &acl)
}

/// The parent's list, for a node made under `dir` (`ufs_do_nfs4_acl_inheritance` reads it with
/// `ufs_getacl_nfs4_internal`, which checks no credential: the maker needs no `VREAD_ACL`).
pub(crate) fn nfs4_parent(s: &Sleepable, dir: &Vnode, node: &dyn Node) -> Result<Nfs4Acl, Errno> {
    let a = node.attr(s);
    nfs4_of(s, node, dir.kind(), &a)
}

/// Gives the new node `v`, made with mode `m` under a directory whose list is `parent`, what it
/// inherits (`ufs_do_nfs4_acl_inheritance`).
pub(crate) fn nfs4_inherit(
    s: &Sleepable,
    v: &Vnode,
    m: u16,
    parent: &Nfs4Acl,
) -> Result<(), Errno> {
    let mut st = v.write(s);
    let node = st.live_mut()?.node_mut();
    let a = node.attr(s);
    let acl = nfs4::compute_inherited_acl(parent, m, a.uid, v.is_dir());
    nfs4_store(s, node, &a, &acl)
}

/// `__acl_get_*` of `ACL_TYPE_NFS4` (`ufs_getacl_nfs4`): needs `VREAD_ACL`.
fn nfs4_get(s: &Sleepable, v: &Vnode, cred: &Cred) -> Result<Acl, Errno> {
    let v = v.lowest();
    let st = v.read(s);
    let node = st.live()?.node();
    nfs4_access(s, v.kind(), node, cred, nfs4::VREAD_ACL)?;
    let a = node.attr(s);
    Ok(Acl(nfs4_of(s, node, v.kind(), &a)?.0))
}

/// `__acl_aclcheck_*` of `ACL_TYPE_NFS4` (`ufs_aclcheck_nfs4`): room for what a `chmod` may
/// add (each entry split in two and six more), and a valid list.
fn nfs4_check(v: &Vnode, acl: &Acl) -> Result<(), Errno> {
    let v = v.lowest();
    if acl.0.len() > (abi::acl::ACL_MAX_ENTRIES - 6) / 2 {
        return Err(Errno::ENOSPC);
    }
    nfs4::check(&Nfs4Acl(acl.0.clone()), v.is_dir())
}

/// `__acl_set_*` of `ACL_TYPE_NFS4` (`ufs_setacl_nfs4`); deleting one is `EINVAL`.
fn nfs4_set(s: &Sleepable, v: &Vnode, cred: &Cred, acl: Option<&Acl>) -> Result<(), Errno> {
    // A read-only layer refuses before the file system below is asked.
    if v.mount().read_only() {
        return Err(Errno::EROFS);
    }
    let upper = v;
    let v = v.lowest();
    if v.mount().read_only() {
        return Err(Errno::EROFS);
    }
    let acl = acl.ok_or(Errno::EINVAL)?;
    nfs4_check(v, acl)?;
    {
        let mut st = v.write(s);
        let node = st.live_mut()?.node_mut();
        let a = node.attr(s);
        if a.flags & (IMMUTABLE | APPEND) != 0 {
            return Err(Errno::EPERM);
        }
        nfs4_access(s, v.kind(), node, cred, nfs4::VWRITE_ACL)?;
        nfs4_store(s, node, &a, &Nfs4Acl(acl.0.clone()))?;
    }
    if !core::ptr::eq(upper, v) {
        upper.knote(NOTE_ATTRIB);
    }
    v.knote(NOTE_ATTRIB);
    crate::inotify::event(v, abi::inotify::IN_ATTRIB);
    Ok(())
}
