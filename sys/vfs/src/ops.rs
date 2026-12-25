// SPDX-License-Identifier: BSD-2-Clause
//! The generic layer's operations (docs/storage/vfs.md §2, §7, §13): what every
//! file system's `create`, `remove`, `link`, `rename`, and `setattr` share.
//! Permission checks, name rules, lock order, and name-cache upkeep are done
//! here once; file systems only change their nodes.
//!
//! Locks: a directory before its entries; a cross-directory rename holds
//! its mount's rename lock, takes one vnode lock, and only tries the rest,
//! backing off and retrying when one is busy, since its order can run
//! against a concurrent lookup's or removal's (FreeBSD's `vfs_relookup`
//! dance, in its simplest form).
//!
//! Behavior reference: sys/kern/vfs_syscalls.c, sys/kern/vfs_subr.c
//! (`vaccess`), sys/ufs/ufs/ufs_vnops.c (rename rules).

use abi::event::{NOTE_ATTRIB, NOTE_DELETE, NOTE_EXTEND, NOTE_LINK, NOTE_RENAME, NOTE_WRITE};
use abi::inotify::{IN_ACCESS, IN_ATTRIB, IN_CREATE, IN_DELETE};
use alloc::sync::Arc;
use alloc::vec::Vec;

use abi::dirent::{self, NAME_OFFSET};
use abi::errno::Errno;
use abi::stat::{
    APPEND, IMMUTABLE, NOUNLINK, S_ISGID, S_ISUID, S_ISVTX, SF_APPEND, SF_IMMUTABLE, SF_NOUNLINK,
    SF_SETTABLE, SF_SNAPSHOT,
};
use sched::Sleepable;
use sched::lock::WriteGuard;

use crate::cache::{self, Hit};
use crate::mount::Rename;
use crate::node::{Attr, Create, Kind, NewNode, NodeOps, SetAttr};
use crate::vnode::{State, Vnode};

pub use security::Cred;
use security::Priv;

/// Access modes (FreeBSD's `VEXEC`, `VWRITE`, `VREAD`).
pub const VEXEC: u32 = 0o100;
pub const VWRITE: u32 = 0o200;
pub const VREAD: u32 = 0o400;

/// Whether `cred` may access a node with attributes `a` as `want` says
/// (FreeBSD's `vaccess`): `EACCES` if not, `EPERM` to write an immutable
/// node. What the mode does not grant, a privilege may: `PRIV_VFS_LOOKUP`
/// searching a directory, `PRIV_VFS_EXEC` executing a file with some
/// execute bit, `PRIV_VFS_READ` and `PRIV_VFS_WRITE`.
pub fn access(a: &Attr, kind: Kind, cred: &Cred, want: u32) -> Result<(), Errno> {
    access_perm(&crate::node::Perm::from(a), kind, cred, want)
}

/// [`access`] by what it reads of the attributes.
pub fn access_perm(a: &crate::node::Perm, kind: Kind, cred: &Cred, want: u32) -> Result<(), Errno> {
    // Nobody writes an immutable node (FreeBSD's `ufs_access`).
    if want & VWRITE != 0 && a.flags & (IMMUTABLE | SF_SNAPSHOT) != 0 {
        return Err(Errno::EPERM);
    }
    let shift = if cred.uid == a.uid {
        0
    } else if cred.in_group(a.gid) {
        3
    } else {
        6
    };
    let granted = u32::from(a.mode << shift) & 0o700;
    let missing = want & !granted & 0o700;
    if missing == 0 {
        return Ok(());
    }
    let held = |p| cred.priv_check(p).is_ok();
    let exec_ok = missing & VEXEC == 0
        || if kind == Kind::Directory {
            held(Priv::VfsLookup)
        } else {
            a.mode & 0o111 != 0 && held(Priv::VfsExec)
        };
    if exec_ok
        && (missing & VREAD == 0 || held(Priv::VfsRead))
        && (missing & VWRITE == 0 || held(Priv::VfsWrite))
    {
        Ok(())
    } else {
        Err(Errno::EACCES)
    }
}

/// Whether `cred` may administer the node, changing its mode, times, or
/// flags (`VADMIN`): its owner, or with `PRIV_VFS_ADMIN`; `EPERM` if not.
fn owner(uid: u32, cred: &Cred) -> Result<(), Errno> {
    if cred.uid == uid {
        Ok(())
    } else {
        cred.priv_check(Priv::VfsAdmin)
    }
}

/// The node's attributes, locked.
fn attr_of(s: &Sleepable, st: &State) -> Result<Attr, Errno> {
    st.live()?.node().getattr(s)
}

/// The node's permission bits, locked: what a check reads of its
/// attributes, without copying them all.
fn perm_of(s: &Sleepable, st: &State) -> Result<crate::node::Perm, Errno> {
    st.live()?.node().getperm(s)
}

/// `access` for `v`, locked as `st`, by its ACL where its mount keeps them
/// (`VOP_ACCESS`).
fn access_st(s: &Sleepable, v: &Vnode, st: &State, cred: &Cred, want: u32) -> Result<(), Errno> {
    let node = st.live()?.node();
    crate::acl::access_locked(s, v, node, cred, want)
}

fn read_only(dir: &Vnode) -> Result<(), Errno> {
    if dir.mount().read_only() {
        Err(Errno::EROFS)
    } else {
        Ok(())
    }
}

/// What `name` is in the directory locked as `st`: from the cache, or by
/// asking the file system.
fn entry(
    s: &Sleepable,
    dir: &Arc<Vnode>,
    st: &State,
    name: &[u8],
) -> Result<Option<Arc<Vnode>>, Errno> {
    entry_by(s, dir, st, name, |d| d.lookup(s, name))
}

/// [`entry`], the file system asked by `ask`.
fn entry_by(
    s: &Sleepable,
    dir: &Arc<Vnode>,
    st: &State,
    name: &[u8],
    ask: impl FnOnce(&dyn crate::node::DirectoryNode) -> Result<u64, Errno>,
) -> Result<Option<Arc<Vnode>>, Errno> {
    if dir.mount().names_cached() {
        match cache::lookup(dir, name) {
            Some(Hit::Positive(v)) => return Ok(Some(v)),
            Some(Hit::Negative) => return Ok(None),
            None => {}
        }
    }
    let NodeOps::Directory(d) = st.live()? else {
        return Err(Errno::ENOTDIR);
    };
    match ask(&**d) {
        Ok(ino) => Ok(Some(dir.mount().vget(s, ino)?)),
        Err(Errno::ENOENT) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Why `name` cannot be made in `dir`, a directory whose names cannot
/// change: it exists (`EEXIST`), or its lookup's error.
fn fixed_name(s: &Sleepable, dir: &Arc<Vnode>, name: &[u8]) -> Errno {
    match crate::namei::Namespace::child(s, dir, name) {
        Ok(_) => Errno::EEXIST,
        Err(e) => e,
    }
}

/// `cred`, with write and search permission on directory `dir`, may
/// remove or rename `child` out of it (the sticky bit, and the no-unlink
/// flags).
fn may_unlink(
    dir: &crate::node::Perm,
    child: &crate::node::Perm,
    cred: &Cred,
) -> Result<(), Errno> {
    if dir.mode & S_ISVTX != 0 && owner(dir.uid, cred).is_err() && owner(child.uid, cred).is_err() {
        return Err(Errno::EPERM);
    }
    if child.flags & (IMMUTABLE | APPEND | NOUNLINK) != 0 || dir.flags & APPEND != 0 {
        return Err(Errno::EPERM);
    }
    Ok(())
}

/// On a mount with NFSv4 access control lists, whether `cred` may remove `child` from `dir`
/// (FreeBSD's `ufs_delete_denied`): delete permission on the file or on the directory's
/// entries, unless explicitly denied, then the Unix rule, write permission and the sticky bit
/// with administration permission in place of ownership.
fn nfs4_may_delete(
    s: &Sleepable,
    dir: &Vnode,
    dst: &State,
    child: &Vnode,
    cst: &State,
    cred: &Cred,
) -> Result<(), Errno> {
    use crate::acl_nfs4::{VADMIN, VDELETE, VDELETE_CHILD, VEXPLICIT_DENY};
    access_st(s, dir, dst, cred, VEXEC)?;
    if access_st(s, child, cst, cred, VDELETE).is_ok()
        || access_st(s, dir, dst, cred, VDELETE_CHILD).is_ok()
    {
        return Ok(());
    }
    access_st(s, dir, dst, cred, VEXPLICIT_DENY | VDELETE_CHILD)?;
    access_st(s, dir, dst, cred, VWRITE)?;
    if perm_of(s, dst)?.mode & S_ISVTX != 0
        && access_st(s, dir, dst, cred, VADMIN).is_err()
        && access_st(s, child, cst, cred, VADMIN).is_err()
    {
        return Err(Errno::EPERM);
    }
    Ok(())
}

/// The flags that keep `child` in `dir` (FreeBSD's `ufs_remove`, `ufs_rmdir`, `ufs_rename`).
fn unlink_flags(dir: &crate::node::Perm, child: &crate::node::Perm) -> Result<(), Errno> {
    if child.flags & (IMMUTABLE | APPEND | NOUNLINK) != 0 || dir.flags & APPEND != 0 {
        return Err(Errno::EPERM);
    }
    Ok(())
}

/// What a new entry in `dir` needs of it (FreeBSD's `ufs_lookup_ino` for `CREATE`): write
/// permission, and on an NFSv4 mount, for a directory, `VAPPEND` (add a subdirectory) too.
fn add_entry_mode(dir: &Vnode, new_dir: bool) -> u32 {
    if new_dir && crate::acl::nfs4_enabled(dir) {
        VWRITE | crate::acl_nfs4::VAPPEND
    } else {
        VWRITE
    }
}

/// Creates `name` in `dir` (`open(O_CREAT)`, `mkdir`, `symlink`, `mknod`,
/// `mkfifo`). An existing `name` is `EEXIST` if `exclusive`, or returned
/// as is (`open` without `O_EXCL`); the flag says whether it was made.
pub fn create(
    s: &Sleepable,
    dir: &Arc<Vnode>,
    name: &[u8],
    node: &NewNode,
    c: &Create,
    cred: &Cred,
    exclusive: bool,
) -> Result<(Arc<Vnode>, bool), Errno> {
    match name {
        b"" => return Err(Errno::EISDIR),
        b"." | b".." => {
            return Err(if exclusive {
                Errno::EEXIST
            } else {
                Errno::EISDIR
            });
        }
        _ => {}
    }
    // Names that cannot change (fdescfs's): only what the lookup says.
    if dir.mount().fs().fixed_names() {
        return Err(fixed_name(s, dir, name));
    }
    let mut st = dir.write(s);
    // A regular file is made by `open`, whose walk has just looked for it.
    let found = if *node == NewNode::Regular {
        entry_by(s, dir, &st, name, |d| d.lookup_after_walk(s, name))?
    } else {
        entry(s, dir, &st, name)?
    };
    if let Some(v) = found {
        return if exclusive {
            Err(Errno::EEXIST)
        } else {
            Ok((v, false))
        };
    }
    read_only(dir)?;
    let mut c = *c;
    // A file system that decides chooses the group, the set-group-ID bit and what is
    // inherited itself, in its `create` (K3).
    let dacl = if dir.mount().decides() {
        None
    } else {
        let da = perm_of(s, &st)?;
        access_st(
            s,
            dir,
            &st,
            cred,
            add_entry_mode(dir, *node == NewNode::Directory) | VEXEC,
        )?;
        if da.flags & IMMUTABLE != 0 {
            return Err(Errno::EPERM);
        }
        // A new node takes its directory's group (BSD semantics); a creator
        // outside that group cannot make it setgid (FreeBSD's
        // `ufs_makeinode`).
        c.gid = da.gid;
        if c.mode & S_ISGID != 0
            && !cred.in_group(da.gid)
            && cred.priv_check(Priv::VfsSetgid).is_err()
        {
            c.mode &= !S_ISGID;
        }
        // Under a default ACL, the new node takes no permission it withholds,
        // and inherits it (FreeBSD's `ufs_do_posix1e_acl_inheritance_*`).
        let dacl = crate::acl::inherited(s, dir, st.live()?.node())?;
        if let Some(d) = &dacl {
            c.mode = crate::acl::new_file_mode(c.mode, d);
        }
        dacl
    };
    // Under NFSv4 lists, the new node inherits from its directory's list after it is made
    // (`ufs_do_nfs4_acl_inheritance`).
    let parent = if !dir.mount().decides() && dir.lower().is_none() && crate::acl::nfs4_enabled(dir)
    {
        // UFS keeps no extended attributes on a device's inode (`ffs_*extattr`), so the list
        // cannot be stored and `ufs_makeinode` gives up before the entry is made.
        if matches!(node, NewNode::CharDevice(_) | NewNode::BlockDevice(_)) {
            return Err(Errno::EOPNOTSUPP);
        }
        Some(crate::acl::nfs4_parent(s, dir, st.live()?.node())?)
    } else {
        None
    };
    let NodeOps::Directory(d) = st.live_mut()? else {
        return Err(Errno::ENOTDIR);
    };
    let made = d.create(s, cred, name, node, &c)?;
    let v = match made.ops {
        Some(ops) => dir.mount().adopt(s, made.ino, ops),
        None => dir.mount().vget(s, made.ino)?,
    };
    if let Some(d) = &dacl {
        crate::acl::inherit(s, &v, c.mode, d)?;
    }
    if let Some(p) = &parent {
        crate::acl::nfs4_inherit(s, &v, c.mode, p)?;
    }
    if dir.mount().fs().caches_created() || v.is_dir() || crate::inotify::watched(dir) {
        cache::enter_made(dir, name, &v);
    } else {
        // A negative entry for the name goes.
        cache::remove(dir, name);
    }
    // `vop_create_post`, `vop_mkdir_post` (a new `..`), and the rest.
    dir.knote(if v.is_dir() {
        NOTE_WRITE | NOTE_LINK
    } else {
        NOTE_WRITE
    });
    crate::inotify::name_event(s, &v, dir, name, IN_CREATE);
    Ok((v, true))
}

/// Removes `name` from `dir`: `unlink`, or `rmdir` with `dir_wanted`.
pub fn remove(
    s: &Sleepable,
    dir: &Arc<Vnode>,
    name: &[u8],
    cred: &Cred,
    dir_wanted: bool,
) -> Result<(), Errno> {
    match name {
        b"" => return Err(Errno::EISDIR),
        // `.` and `..` are directories, which `unlink` refuses first.
        b"." | b".." if !dir_wanted => return Err(Errno::EPERM),
        b"." | b".." => return Err(Errno::EINVAL),
        _ => {}
    }
    // fdescfs: a removal is refused before the name is looked up
    // (`fdesc_lookup`'s `DELETE`).
    if dir.mount().fs().fixed_names() {
        return Err(Errno::EROFS);
    }
    let child = {
        let mut st = dir.write(s);
        let child = entry(s, dir, &st, name)?.ok_or(Errno::ENOENT)?;
        match (dir_wanted, child.is_dir()) {
            (false, true) => return Err(Errno::EPERM),
            (true, false) => return Err(Errno::ENOTDIR),
            _ => {}
        }
        if child.mounted().is_some() {
            return Err(Errno::EBUSY);
        }
        read_only(dir)?;
        let mut cst = child.write(s);
        // A file system that decides checks in its `remove` and `rmdir` (K3).
        if dir.mount().decides() {
        } else if crate::acl::nfs4_enabled(dir) {
            nfs4_may_delete(s, dir, &st, &child, &cst, cred)?;
            unlink_flags(&perm_of(s, &st)?, &perm_of(s, &cst)?)?;
        } else {
            let da = perm_of(s, &st)?;
            access_st(s, dir, &st, cred, VWRITE | VEXEC)?;
            may_unlink(&da, &perm_of(s, &cst)?, cred)?;
        }
        let NodeOps::Directory(d) = st.live_mut()? else {
            return Err(Errno::ENOTDIR);
        };
        match cst.live_mut()? {
            NodeOps::Directory(c) if dir_wanted => d.rmdir(s, cred, name, &mut **c)?,
            other => d.remove(s, cred, name, other.node_mut())?,
        }
        cache::remove(dir, name);
        drop(cst);
        drop(st);
        if dir_wanted {
            cache::purge(&child);
        }
        // `vop_remove_post`, `vop_rmdir_post`.
        dir.knote(if dir_wanted {
            NOTE_WRITE | NOTE_LINK
        } else {
            NOTE_WRITE
        });
        child.knote(NOTE_DELETE);
        // A directory's removal is its deletion; a file's changes its link
        // count first.
        if !dir_wanted {
            crate::inotify::name_event(s, &child, dir, name, crate::inotify::ATTRIB_LINKCOUNT);
        }
        crate::inotify::name_event(s, &child, dir, name, IN_DELETE);
        child
    };
    child.release_if_unlinked(s);
    // Layers above let their idle vnodes of it go.
    dir.mount().notify_unlinked(s, child.ino());
    Ok(())
}

/// Links `target` into `dir` as `name` (`link`).
pub fn link(
    s: &Sleepable,
    target: &Arc<Vnode>,
    dir: &Arc<Vnode>,
    name: &[u8],
    cred: &Cred,
) -> Result<(), Errno> {
    match name {
        b"" | b"." | b".." => return Err(Errno::EEXIST),
        _ => {}
    }
    if target.mount().id != dir.mount().id {
        return Err(Errno::EXDEV);
    }
    if target.is_dir() {
        return Err(Errno::EPERM);
    }
    if dir.mount().fs().fixed_names() {
        return Err(fixed_name(s, dir, name));
    }
    let mut st = dir.write(s);
    if entry(s, dir, &st, name)?.is_some() {
        return Err(Errno::EEXIST);
    }
    read_only(dir)?;
    let mut tst = target.write(s);
    // A file system that decides checks in its `link` (K3).
    if !dir.mount().decides() {
        access_st(s, dir, &st, cred, VWRITE | VEXEC)?;
        if perm_of(s, &tst)?.flags & (IMMUTABLE | APPEND) != 0 {
            return Err(Errno::EPERM);
        }
    }
    let NodeOps::Directory(d) = st.live_mut()? else {
        return Err(Errno::ENOTDIR);
    };
    d.link(s, cred, name, target.ino(), tst.live_mut()?.node_mut())?;
    cache::enter_made(dir, name, target);
    // `vop_link_post`.
    target.knote(NOTE_LINK);
    dir.knote(NOTE_WRITE);
    crate::inotify::name_event(s, target, dir, name, crate::inotify::ATTRIB_LINKCOUNT);
    crate::inotify::name_event(s, target, dir, name, IN_CREATE);
    Ok(())
}

/// Write locks on up to four vnodes, in address order.
type Locked<'a> = [Option<(&'a Vnode, WriteGuard<'a, State>)>; 4];

/// Write locks on `vs` (duplicates once), taken one blocking and the rest
/// tried, retrying from scratch when one is busy.
fn lock_all<'a>(s: &Sleepable, vs: &[&'a Vnode; 4]) -> Locked<'a> {
    let mut uniq: [&Vnode; 4] = *vs;
    uniq.sort_by_key(|v| core::ptr::from_ref(*v).addr());
    let mut n = 1;
    for i in 1..uniq.len() {
        if !core::ptr::eq(uniq[i], uniq[n - 1]) {
            uniq[n] = uniq[i];
            n += 1;
        }
    }
    let uniq = &uniq[..n];
    let mut tries = 0;
    loop {
        let mut held: Locked<'a> = Default::default();
        held[0] = Some((uniq[0], uniq[0].write(s)));
        let ok = uniq[1..]
            .iter()
            .zip(&mut held[1..])
            .all(|(v, slot)| match v.try_write() {
                Some(g) => {
                    *slot = Some((*v, g));
                    true
                }
                None => false,
            });
        if ok {
            return held;
        }
        drop(held);
        sched::let_run(s, &mut tries);
    }
}

/// What `v`, one of the held vnodes, holds, shared: two at once for one check.
fn state_of<'g>(held: &'g Locked<'_>, v: &Vnode) -> &'g State {
    &held
        .iter()
        .flatten()
        .find(|(x, _)| core::ptr::eq(*x, v))
        .expect("locked above")
        .1
}

fn guard_of<'g, 'a>(held: &'g mut Locked<'a>, v: &Vnode) -> &'g mut WriteGuard<'a, State> {
    &mut held
        .iter_mut()
        .flatten()
        .find(|(x, _)| core::ptr::eq(*x, v))
        .expect("locked above")
        .1
}

/// Whether directory `v` holds nothing but `.` and `..`.
fn empty_dir(s: &Sleepable, st: &State) -> Result<bool, Errno> {
    let NodeOps::Directory(d) = st.live()? else {
        return Err(Errno::ENOTDIR);
    };
    let mut empty = true;
    d.readdir(s, 0, &mut |e| {
        if e.name == b"." || e.name == b".." {
            true
        } else {
            empty = false;
            false
        }
    })?;
    Ok(empty)
}

/// Whether directory `dir` is `ancestor` or below it, within one mount.
fn is_under(s: &Sleepable, dir: &Arc<Vnode>, ancestor: &Vnode) -> Result<bool, Errno> {
    let m = dir.mount();
    let mut ino = dir.ino();
    let root = m.fs().root();
    // Bounded by the depth a path can have.
    for _ in 0..abi::fcntl::PATH_MAX {
        if ino == ancestor.ino() {
            return Ok(true);
        }
        if ino == root {
            return Ok(false);
        }
        let v = m.vget(s, ino)?;
        let parent = match v.read(s).live()? {
            NodeOps::Directory(d) => d.parent(s),
            _ => return Err(Errno::ENOTDIR),
        };
        ino = parent;
    }
    Err(Errno::ELOOP)
}

/// Checks a rename's ends against each other; `Ok(false)` when they are
/// one file under two names, which leaves nothing to do.
/// An exchange takes ends of any kinds.
fn ends_differ(from: &Arc<Vnode>, to: Option<&Arc<Vnode>>, exchange: bool) -> Result<bool, Errno> {
    if let Some(t) = to {
        if Arc::ptr_eq(t, from) {
            return Ok(false);
        }
        match (from.is_dir(), t.is_dir()) {
            (true, false) if !exchange => return Err(Errno::ENOTDIR),
            (false, true) if !exchange => return Err(Errno::EISDIR),
            _ => {}
        }
        if t.mounted().is_some() {
            return Err(Errno::EBUSY);
        }
    }
    if from.mounted().is_some() {
        return Err(Errno::EBUSY);
    }
    Ok(true)
}

/// What else holds for a [`rename`].
#[derive(Clone, Copy, Debug, Default)]
pub struct RenameHow {
    /// Never over anything (`AT_RENAME_NOREPLACE`): `EEXIST`, before the
    /// other checks of the target, as `kern_renameat` makes it.
    pub noreplace: bool,
    /// An end was looked up from a descriptor that must be looked beneath
    /// (`NIRES_BENEATH`), so no directory moves (`ENOTCAPABLE`): one could
    /// carry a working directory out of its jail.
    pub beneath: bool,
    /// The two names swap their files (`AT_RENAME_EXCHANGE`, 15.2): both
    /// must exist, of any kinds, and nothing is removed. Only some file
    /// systems can (`EOPNOTSUPP`).
    pub exchange: bool,
}

/// Renames `fname` in `fdir` to `tname` in `tdir` (`rename`), with
/// FreeBSD's rules: a file over a file, a directory over an empty
/// directory, never a directory into itself.
pub fn rename(
    s: &Sleepable,
    fdir: &Arc<Vnode>,
    fname: &[u8],
    tdir: &Arc<Vnode>,
    tname: &[u8],
    cred: &Cred,
    how: RenameHow,
) -> Result<(), Errno> {
    let RenameHow {
        noreplace,
        beneath,
        exchange,
    } = how;
    // Both ends must be there to swap (`kern_renameat`).
    let both = |to: Option<&Arc<Vnode>>| {
        if exchange && to.is_none() {
            Err(Errno::ENOENT)
        } else {
            Ok(())
        }
    };
    let allowed = |from: &Vnode| {
        if beneath && from.is_dir() {
            Err(Errno::ENOTCAPABLE)
        } else {
            Ok(())
        }
    };
    for n in [fname, tname] {
        match n {
            b"" => return Err(Errno::EISDIR),
            b"." | b".." => return Err(Errno::EINVAL),
            _ => {}
        }
    }
    // A read-only side is EROFS before the mounts are compared, as
    // FreeBSD's lookups for a rename report it; so is fdescfs.
    read_only(fdir)?;
    read_only(tdir)?;
    if fdir.mount().fs().fixed_names() || tdir.mount().fs().fixed_names() {
        return Err(Errno::EROFS);
    }
    if fdir.mount().id != tdir.mount().id {
        // `kern_renameat` looks both names up before any file system compares the mounts.
        crate::namei::Namespace::child(s, fdir, fname)?;
        match crate::namei::Namespace::child(s, tdir, tname) {
            Ok(_) | Err(Errno::ENOENT) => {}
            Err(e) => return Err(e),
        }
        return Err(Errno::EXDEV);
    }
    // A layered file system's rename is its lower one's, done there with
    // that mount's rename lock and vnode locks (`null_rename`); the ends
    // are checked here first as they stand in this layer.
    if let (Some(lf), Some(lt)) = (fdir.lower(), tdir.lower()) {
        let from = crate::namei::Namespace::child(s, fdir, fname)?;
        let to = match crate::namei::Namespace::child(s, tdir, tname) {
            Ok(v) => Some(v),
            Err(Errno::ENOENT) => None,
            Err(e) => return Err(e),
        };
        if noreplace && to.is_some() {
            return Err(Errno::EEXIST);
        }
        if !ends_differ(&from, to.as_ref(), exchange)? {
            return Ok(());
        }
        // `kern_renameat`'s `fvp == tdvp`.
        if Arc::ptr_eq(&from, tdir) {
            return Err(Errno::EINVAL);
        }
        allowed(&from)?;
        both(to.as_ref())?;
        rename(s, lf, fname, lt, tname, cred, how)?;
        rename_notes(fdir, tdir, &from, to.as_deref());
        if let Some(t) = to {
            t.release_if_unlinked(s);
        }
        return Ok(());
    }
    let same_dir = Arc::ptr_eq(fdir, tdir);
    let _serial = (!same_dir).then(|| fdir.mount().rename_lock().lock(s));
    let from: Arc<Vnode>;
    let to: Option<Arc<Vnode>>;
    let mut held: Locked<'_> = Default::default();
    if same_dir {
        // One directory: locked exclusively, then the files in it (the
        // order `remove` takes), so what the names are found to be stays.
        let st = fdir.write(s);
        from = entry(s, fdir, &st, fname)?.ok_or(Errno::ENOENT)?;
        to = entry(s, fdir, &st, tname)?;
        if noreplace && to.is_some() {
            return Err(Errno::EEXIST);
        }
        if !ends_differ(&from, to.as_ref(), exchange)? {
            return Ok(());
        }
        allowed(&from)?;
        both(to.as_ref())?;
        held[0] = Some((&**fdir, st));
        let mut files = [&*from, to.as_deref().unwrap_or(&from)];
        files.sort_by_key(|v| core::ptr::from_ref(*v).addr());
        held[1] = Some((files[0], files[0].write(s)));
        if !core::ptr::eq(files[0], files[1]) {
            held[2] = Some((files[1], files[1].write(s)));
        }
    } else {
        // Find both ends with the directories locked shared.
        let fst = fdir.read(s);
        from = entry(s, fdir, &fst, fname)?.ok_or(Errno::ENOENT)?;
        drop(fst);
        let tst = tdir.read(s);
        to = entry(s, tdir, &tst, tname)?;
        drop(tst);
        // A target that appears once the locks are taken starts the
        // rename over, and is found here.
        if noreplace && to.is_some() {
            return Err(Errno::EEXIST);
        }
        if !ends_differ(&from, to.as_ref(), exchange)? {
            return Ok(());
        }
        // `kern_renameat`'s `fvp == tdvp`, before any file system's checks.
        if Arc::ptr_eq(&from, tdir) {
            return Err(Errno::EINVAL);
        }
        allowed(&from)?;
        both(to.as_ref())?;
        // A directory may not move under itself (the rename lock keeps the
        // tree's shape still meanwhile). A file system that decides checks it
        // in its `rename`, after its access checks (`zfs_rename_check`).
        if from.is_dir() && !fdir.mount().decides() && is_under(s, tdir, &from)? {
            return Err(Errno::EINVAL);
        }
        // Nor, swapped, the other end under where it goes.
        if exchange
            && let Some(t) = &to
            && t.is_dir()
            && is_under(s, fdir, t)?
        {
            return Err(Errno::EINVAL);
        }
        // Without a target, `from` stands in for it: locked once.
        let want = [&**fdir, &**tdir, &*from, to.as_deref().unwrap_or(&from)];
        held = lock_all(s, &want);
        // Things may have moved before the locks: check the names again. What a remote file
        // system's names are, its server says, and what it says may change with no lock here.
        let again = !fdir.mount().fs().is_remote();
        if again {
            let fst = guard_of(&mut held, fdir);
            let again = entry(s, fdir, fst, fname)?;
            if !again.is_some_and(|v| Arc::ptr_eq(&v, &from)) {
                return Err(Errno::ENOENT);
            }
        }
        let tst = guard_of(&mut held, tdir);
        let same = !again
            || match (&entry(s, tdir, tst, tname)?, &to) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            };
        if !same {
            // Lost a race with a creation or removal: start over.
            drop(held);
            drop(_serial);
            return rename(s, fdir, fname, tdir, tname, cred, how);
        }
    }
    // A file system that decides checks in its `rename` (K3).
    let decides = fdir.mount().decides();
    if !decides && crate::acl::nfs4_enabled(fdir) {
        // `ufs_lookup_ino` for `RENAME`: the source as a removal, the target's directory as a
        // new entry, and a replaced target as a removal.
        nfs4_may_delete(
            s,
            fdir,
            state_of(&held, fdir),
            &from,
            state_of(&held, &from),
            cred,
        )?;
        let fda = perm_of(s, guard_of(&mut held, fdir))?;
        let fa = perm_of(s, guard_of(&mut held, &from))?;
        unlink_flags(&fda, &fa)?;
        // The target's directory takes a new entry either way (`ufs_lookup_ino`'s `RENAME`).
        let want = add_entry_mode(tdir, from.is_dir()) | VEXEC;
        access_st(s, tdir, guard_of(&mut held, tdir), cred, want)?;
        if let Some(t) = &to {
            nfs4_may_delete(s, tdir, state_of(&held, tdir), t, state_of(&held, t), cred)?;
            let tda = perm_of(s, guard_of(&mut held, tdir))?;
            let ta = perm_of(s, guard_of(&mut held, t))?;
            unlink_flags(&tda, &ta)?;
        }
        if perm_of(s, guard_of(&mut held, tdir))?.flags & IMMUTABLE != 0 {
            return Err(Errno::EPERM);
        }
    } else if !decides {
        let fda = perm_of(s, guard_of(&mut held, fdir))?;
        let tda = perm_of(s, guard_of(&mut held, tdir))?;
        let fa = perm_of(s, guard_of(&mut held, &from))?;
        access_st(s, fdir, guard_of(&mut held, fdir), cred, VWRITE | VEXEC)?;
        may_unlink(&fda, &fa, cred)?;
        access_st(s, tdir, guard_of(&mut held, tdir), cred, VWRITE | VEXEC)?;
        if tda.flags & IMMUTABLE != 0 {
            return Err(Errno::EPERM);
        }
        if let Some(t) = &to {
            let ta = perm_of(s, guard_of(&mut held, t))?;
            may_unlink(&tda, &ta, cred)?;
        }
    }
    // A file system that decides finds a replaced directory's entries itself
    // (`zfs_link_destroy`), after its access checks.
    if let Some(t) = &to
        && !decides
        && !exchange
        && t.is_dir()
        && !empty_dir(s, guard_of(&mut held, t))?
    {
        return Err(Errno::ENOTEMPTY);
    }
    // Moving a directory to another parent rewrites its `..`.
    if !decides && from.is_dir() && !same_dir {
        access_st(s, &from, guard_of(&mut held, &from), cred, VWRITE)?;
    }
    if exchange
        && let Some(t) = &to
        && t.is_dir()
        && !same_dir
    {
        access_st(s, t, guard_of(&mut held, t), cred, VWRITE)?;
    }
    // Take the guards apart for the file system.
    let mut fdir_g = None;
    let mut tdir_g = None;
    let mut from_g = None;
    let mut to_g = None;
    for (v, g) in held.iter_mut().flatten() {
        if core::ptr::eq(*v, &**fdir) {
            fdir_g = Some(g);
        } else if core::ptr::eq(*v, &**tdir) {
            tdir_g = Some(g);
        } else if core::ptr::eq(*v, &*from) {
            from_g = Some(g);
        } else {
            to_g = Some(g);
        }
    }
    let fdir_g = fdir_g.ok_or(Errno::EINVAL)?;
    let NodeOps::Directory(fd) = fdir_g.live_mut()? else {
        return Err(Errno::ENOTDIR);
    };
    let to_dir = match tdir_g {
        Some(g) => match g.live_mut()? {
            NodeOps::Directory(d) => Some(&mut **d),
            _ => return Err(Errno::ENOTDIR),
        },
        None => None,
    };
    let from_ops = from_g.ok_or(Errno::EINVAL)?.live_mut()?;
    let to_ops = match (&to, to_g) {
        (Some(t), Some(g)) => Some((t.ino(), g.live_mut()?)),
        _ => None,
    };
    let r = Rename {
        from_dir: &mut **fd,
        from_name: fname,
        from_ino: from.ino(),
        from: from_ops,
        to_dir,
        to_name: tname,
        to: to_ops,
        cred,
    };
    if exchange {
        fdir.mount().fs().exchange(s, r)?;
    } else {
        fdir.mount().fs().rename(s, r)?;
    }
    cache::remove(fdir, fname);
    cache::remove(tdir, tname);
    // The new name is left for a lookup to enter, as FreeBSD does; a
    // directory's goes in now, for its name (`getcwd`).
    if from.is_dir() {
        cache::enter_made(tdir, tname, &from);
    }
    let swapped = to.as_ref().filter(|_| exchange);
    if let Some(t) = swapped
        && t.is_dir()
    {
        cache::enter_made(fdir, fname, t);
    }
    drop(held);
    rename_notes(fdir, tdir, &from, to.as_deref());
    // A file now in a watched directory answers to its new name there.
    if !from.is_dir() && crate::inotify::watched(tdir) {
        from.set_named(tdir, tname);
    }
    if let Some(t) = swapped
        && !t.is_dir()
        && crate::inotify::watched(fdir)
    {
        t.set_named(fdir, fname);
    }
    crate::inotify::move_event(s, &from, (fdir, fname), (tdir, tname), to.as_deref());
    // A file swapped in stays linked.
    if let Some(t) = to.filter(|_| !exchange) {
        if t.is_dir() {
            cache::purge(&t);
        }
        t.release_if_unlinked(s);
        tdir.mount().notify_unlinked(s, t.ino());
    }
    Ok(())
}

/// What a rename tells the vnodes' knotes (`vop_rename_post`).
fn rename_notes(fdir: &Vnode, tdir: &Vnode, from: &Vnode, to: Option<&Vnode>) {
    let mut hint = NOTE_WRITE;
    if core::ptr::eq(fdir, tdir) {
        if to.is_some_and(Vnode::is_dir) {
            hint |= NOTE_LINK;
        }
        fdir.knote(hint);
        tdir.knote(hint);
    } else {
        hint |= NOTE_EXTEND;
        if from.is_dir() {
            hint |= NOTE_LINK;
        }
        fdir.knote(hint);
        if from.is_dir() && to.is_some_and(Vnode::is_dir) {
            hint &= !NOTE_LINK;
        }
        tdir.knote(hint);
    }
    from.knote(NOTE_RENAME);
    if let Some(t) = to {
        t.knote(NOTE_DELETE);
    }
}

/// Changes attributes (`chmod`, `chown`, `utimensat`, `truncate`,
/// `chflags`) with FreeBSD's permission rules. `times_now`: the times are
/// being set to the current time (`utimensat` with `UTIME_NOW` or a null
/// array), which write access permits as well as ownership.
pub fn setattr(
    s: &Sleepable,
    v: &Vnode,
    a: &SetAttr,
    cred: &Cred,
    times_now: bool,
) -> Result<(), Errno> {
    // Nothing to change (`chown` to -1 and -1): nothing is checked, and
    // the change time stays (FreeBSD's `ufs_setattr`).
    if *a == SetAttr::default() {
        return Ok(());
    }
    // fdescfs changes the file a descriptor holds, with that file
    // system's checks (`fdesc_setattr`).
    if let Some(r) = v.mount().fs().setattr_unlocked(s, v, a, cred) {
        return r;
    }
    // A file system that decides refuses a read-only mount's change in its own order, after
    // the refusals that come first (ZFS's `zfs_setattr`: a size on a directory, an immutable
    // file); a layer over one still refuses its own read-only mount (`null_setattr`).
    let decides_here = v.mount().decides() && v.lower().is_none();
    if v.mount().read_only() && !decides_here {
        return Err(Errno::EROFS);
    }
    let mut st = v.write(s);
    // One that decides checks its own; the notes below make do with what is known.
    let cur = if v.mount().decides() {
        st.live()?.node().attr(s)
    } else {
        attr_of(s, &st)?
    };
    let mut a = *a;
    // A program running it keeps its size (FreeBSD's `vn_truncate`).
    if a.size.is_some() && v.is_text() {
        return Err(Errno::ETXTBSY);
    }
    a.now = times_now;
    if v.mount().decides() {
        // The file system applies its own rules in its `setattr` (K3); the kinds are the
        // system calls' (`kern_truncate`).
        if a.size.is_some() {
            match v.kind() {
                Kind::Directory => return Err(Errno::EISDIR),
                Kind::Symlink => return Err(Errno::EINVAL),
                _ => {}
            }
        }
    } else {
        setattr_rules(s, v, &st, &cur, &mut a, cred)?;
    }
    if a.atime.is_some() || a.mtime.is_some() || a.birthtime.is_some() {
        // A file is not born after it was last modified (FreeBSD's
        // `setutimes`).
        if let Some(m) = a.mtime
            && a.birthtime.is_none()
            && (m.tv_sec, m.tv_nsec) < (cur.birthtime.tv_sec, cur.birthtime.tv_nsec)
        {
            a.birthtime = Some(m);
        }
    }
    st.live_mut()?.node_mut().setattr(s, cred, &a)?;
    if a.mode.is_some()
        && !v.mount().decides()
        && v.lower().is_none()
        && crate::acl::nfs4_enabled(v)
    {
        crate::acl::nfs4_after_chmod(s, v, st.live_mut()?.node_mut())?;
    }
    drop(st);
    // `vop_setattr_post`; a size change moves what `EVFILT_READ` sees.
    let mut hint = NOTE_ATTRIB;
    if let Some(size) = a.size {
        if size > cur.size {
            hint |= NOTE_EXTEND;
        }
        v.size_changed(size);
    }
    v.knote(hint);
    crate::inotify::event(v, IN_ATTRIB);
    Ok(())
}

/// Whether `cred` may make the change of `v` that `mask` names (FreeBSD's `VOP_ACCESSX` with
/// `VADMIN`, `VWRITE_ACL`, `VWRITE_OWNER` or `VWRITE_ATTRIBUTES`): on a mount with NFSv4 access
/// control lists, as its list says; elsewhere these all mean the owner, or `PRIV_VFS_ADMIN`
/// (`vfs_unixify_accmode`).
fn admin(
    s: &Sleepable,
    v: &Vnode,
    st: &State,
    cur: &Attr,
    cred: &Cred,
    mask: u32,
) -> Result<(), Errno> {
    if crate::acl::nfs4_enabled(v) {
        access_st(s, v, st, cred, mask)
    } else {
        owner(cur.uid, cred)
    }
}

/// The generic rules of a `setattr` (FreeBSD's `ufs_setattr`, `ufs_chmod`, `ufs_chown`,
/// `vn_utimes_perm`), for a file system that does not decide them itself; may change `a` (the
/// set-ID bits a change of owner clears, a size ignored for a FIFO).
fn setattr_rules(
    s: &Sleepable,
    v: &Vnode,
    st: &State,
    cur: &Attr,
    a: &mut SetAttr,
    cred: &Cred,
) -> Result<(), Errno> {
    if let Some(flags) = a.flags {
        admin(s, v, st, cur, cred, crate::acl_nfs4::VADMIN)?;
        // With `PRIV_VFS_SYSFLAGS` (root, or root in a jail with
        // `allow.chflags`), system flags change, but once one is set only
        // at securelevel 0 or below; without it, no system flag changes,
        // nor any flag while one is set (FreeBSD's `ufs_setattr`).
        if cred.priv_check(Priv::VfsSysflags).is_ok() {
            if cur.flags & (SF_NOUNLINK | SF_IMMUTABLE | SF_APPEND) != 0 {
                cred.securelevel_gt(0)?;
            }
            // Not even the superuser toggles the snapshot flag.
            if (flags ^ cur.flags) & SF_SNAPSHOT != 0 {
                return Err(Errno::EPERM);
            }
        } else if cur.flags & (SF_NOUNLINK | SF_IMMUTABLE | SF_APPEND) != 0
            || (flags ^ cur.flags) & SF_SETTABLE != 0
        {
            return Err(Errno::EPERM);
        }
    }
    // An immutable or append-only file keeps its other attributes
    // (FreeBSD's `ufs_setattr`, `tmpfs_chmod` and the rest).
    let others = a.mode.is_some()
        || a.uid.is_some()
        || a.gid.is_some()
        || a.size.is_some()
        || a.atime.is_some()
        || a.mtime.is_some()
        || a.birthtime.is_some();
    if others && a.flags.unwrap_or(cur.flags) & (IMMUTABLE | APPEND) != 0 {
        return Err(Errno::EPERM);
    }
    if let Some(mode) = a.mode {
        admin(s, v, st, cur, cred, crate::acl_nfs4::VWRITE_ACL)?;
        // The sticky bit on a file needs `PRIV_VFS_STICKYFILE`, setgid
        // outside the file's group `PRIV_VFS_SETGID`, and setuid on
        // another's file `PRIV_VFS_ADMIN` (FreeBSD's `ufs_chmod`).
        if v.kind() != Kind::Directory
            && mode & S_ISVTX != 0
            && cred.priv_check(Priv::VfsStickyfile).is_err()
        {
            return Err(Errno::EFTYPE);
        }
        if mode & S_ISGID != 0 && !cred.in_group(cur.gid) {
            cred.priv_check(Priv::VfsSetgid)?;
        }
        if mode & S_ISUID != 0 && cur.uid != cred.uid {
            cred.priv_check(Priv::VfsAdmin)?;
        }
    }
    if a.uid.is_some() || a.gid.is_some() {
        admin(s, v, st, cur, cred, crate::acl_nfs4::VWRITE_OWNER)?;
        let uid = a.uid.unwrap_or(cur.uid);
        let gid = a.gid.unwrap_or(cur.gid);
        // Giving a file away, or to a group one is not in, needs
        // `PRIV_VFS_CHOWN` (FreeBSD's `ufs_chown`).
        if (uid != cur.uid && uid != cred.uid) || (gid != cur.gid && !cred.in_group(gid)) {
            cred.priv_check(Priv::VfsChown)?;
        }
        // The set-id bits go, unless `PRIV_VFS_RETAINSUGID` keeps them.
        if cur.mode & (S_ISUID | S_ISGID) != 0 && cred.priv_check(Priv::VfsRetainsugid).is_err() {
            a.mode = Some(a.mode.unwrap_or(cur.mode) & !(S_ISUID | S_ISGID));
        }
    }
    if a.size.is_some() {
        match v.kind() {
            Kind::Directory => return Err(Errno::EISDIR),
            Kind::Regular => {
                if cur.flags & APPEND != 0 {
                    return Err(Errno::EPERM);
                }
                access_st(s, v, st, cred, VWRITE)?;
            }
            // "The result is unspecified for file types other than
            // regular files": FreeBSD's file systems ignore the request
            // for a FIFO, a socket or a device (`ufs_setattr`,
            // `tmpfs_chsize`), once `kern_truncate` found it writable.
            Kind::Fifo | Kind::Socket | Kind::CharDevice | Kind::BlockDevice => {
                access_st(s, v, st, cred, VWRITE)?;
                a.size = None;
            }
            Kind::Symlink => return Err(Errno::EINVAL),
        }
    }
    if a.atime.is_some() || a.mtime.is_some() || a.birthtime.is_some() {
        // The owner sets times; to the current time, so does a writer, and
        // a caller who is neither hears why it may not write (FreeBSD's
        // `vn_utimes_perm`).
        if admin(s, v, st, cur, cred, crate::acl_nfs4::VWRITE_ATTRIBUTES).is_err() {
            if a.now {
                access_st(s, v, st, cred, VWRITE)?;
            } else {
                return Err(Errno::EPERM);
            }
        }
    }
    Ok(())
}

/// Packs a directory's entries from cookie `from` into `out` as FreeBSD's
/// `getdirentries` returns them, at most `room` bytes; returns the cookie
/// to resume at. `EINVAL` if not even one entry fits.
pub fn getdirentries(
    s: &Sleepable,
    dir: &Vnode,
    from: u64,
    room: usize,
    out: &mut Vec<u8>,
) -> Result<u64, Errno> {
    // A directory removed while open has nothing to read
    // (`kern_getdirentries`' `VV_UNLINKED`).
    if dir.read(s).live()?.node().unlinked(s) {
        return Err(Errno::ENOENT);
    }
    let mut next = from;
    let mut full = false;
    dir.readdir_within(s, from, Some(room), &mut |e| {
        let len = dirent::reclen(e.name.len());
        if out.len() + len > room {
            full = true;
            return false;
        }
        let at = out.len();
        out.resize(at + len, 0);
        let r = &mut out[at..];
        r[0..8].copy_from_slice(&e.ino.to_ne_bytes());
        r[8..16].copy_from_slice(&e.next.to_ne_bytes());
        r[16..18].copy_from_slice(&u16::try_from(len).unwrap_or(u16::MAX).to_ne_bytes());
        r[18] = e.kind.map_or(dirent::DT_UNKNOWN, crate::Kind::dtype);
        r[20..22].copy_from_slice(&u16::try_from(e.name.len()).unwrap_or(0).to_ne_bytes());
        r[NAME_OFFSET..NAME_OFFSET + e.name.len()].copy_from_slice(e.name);
        next = e.next;
        true
    })?;
    if out.is_empty() && full {
        return Err(Errno::EINVAL);
    }
    // `vop_readdir_post`.
    crate::inotify::event(dir, IN_ACCESS);
    Ok(next)
}

/// Extended attribute namespaces (`EXTATTR_NAMESPACE_*`).
pub mod extattr {
    pub const USER: u8 = 1;
    pub const SYSTEM: u8 = 2;
    /// The longest name (`EXTATTR_MAXNAMELEN`).
    pub const MAXNAMELEN: usize = 255;
}

/// Whether `cred` may reach `v`'s extended attributes in `ns`, wanting
/// `want` (`VREAD` or `VWRITE`) (`extattr_check_cred`): the system
/// namespace takes `PRIV_VFS_EXTATTR_SYSTEM`, the user one the file's
/// own permission; any other is `EPERM`. Devices have none
/// (`EOPNOTSUPP`), and a name must be neither empty nor too long.
fn extattr_check(
    s: &Sleepable,
    v: &Vnode,
    cred: &Cred,
    ns: u8,
    name: Option<&[u8]>,
    want: u32,
) -> Result<(), Errno> {
    if matches!(v.kind(), Kind::CharDevice | Kind::BlockDevice) {
        return Err(Errno::EOPNOTSUPP);
    }
    // A file system that decides checks the caller in its own calls (K3), as FreeBSD's ZFS
    // calls `extattr_check_cred` itself.
    match ns {
        extattr::SYSTEM | extattr::USER if v.mount().decides() => {}
        extattr::SYSTEM => cred.priv_check(Priv::VfsExtattrSystem)?,
        extattr::USER => crate::acl::access(s, v, cred, want)?,
        _ => return Err(Errno::EPERM),
    }
    if let Some(n) = name
        && (n.is_empty() || n.len() > extattr::MAXNAMELEN)
    {
        return Err(Errno::EINVAL);
    }
    Ok(())
}

/// `extattr_get_*`: the value of attribute `name`, for a reader with `room` bytes, or none who
/// asks for its size.
pub fn get_extattr(
    s: &Sleepable,
    v: &Vnode,
    cred: &Cred,
    ns: u8,
    name: &[u8],
    room: Option<usize>,
) -> Result<crate::node::Extattr, Errno> {
    extattr_check(s, v, cred, ns, Some(name), VREAD)?;
    let st = v.read(s);
    st.live()?
        .node()
        .get_extattr_within(s, cred, ns, name, room)
}

/// `extattr_set_*`: attribute `name` becomes `value`.
pub fn set_extattr(
    s: &Sleepable,
    v: &Vnode,
    cred: &Cred,
    ns: u8,
    name: &[u8],
    value: &[u8],
) -> Result<(), Errno> {
    extattr_check(s, v, cred, ns, Some(name), VWRITE)?;
    let mut st = v.write(s);
    st.live_mut()?
        .node_mut()
        .set_extattr(s, cred, ns, name, value)?;
    drop(st);
    // `vop_setextattr_post`.
    crate::inotify::event(v, IN_ATTRIB);
    Ok(())
}

/// `extattr_delete_*`.
pub fn delete_extattr(
    s: &Sleepable,
    v: &Vnode,
    cred: &Cred,
    ns: u8,
    name: &[u8],
) -> Result<(), Errno> {
    extattr_check(s, v, cred, ns, Some(name), VWRITE)?;
    let mut st = v.write(s);
    st.live_mut()?
        .node_mut()
        .delete_extattr(s, cred, ns, name)?;
    drop(st);
    // `vop_deleteextattr_post`.
    crate::inotify::event(v, IN_ATTRIB);
    Ok(())
}

/// `extattr_list_*`: each name in `ns`, as the list `extattr_list_*`
/// returns: a length byte, then the name, no NUL.
pub fn list_extattr(s: &Sleepable, v: &Vnode, cred: &Cred, ns: u8) -> Result<Vec<u8>, Errno> {
    extattr_check(s, v, cred, ns, None, VREAD)?;
    let names = {
        let st = v.read(s);
        st.live()?.node().list_extattr(s, cred, ns)?
    };
    let mut out = Vec::new();
    for n in names {
        out.push(u8::try_from(n.len()).unwrap_or(u8::MAX));
        out.extend_from_slice(&n);
    }
    Ok(out)
}
