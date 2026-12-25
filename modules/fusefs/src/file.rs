// SPDX-License-Identifier: BSD-2-Clause
//! A file of a mounted file system: each operation a request to the daemon.
//!
//! Behavior reference: sys/fs/fuse/fuse_vnops.c, fuse_file.c, fuse_node.c and fuse_internal.c,
//! release/15.2.0.

mod data;
mod extattr;
mod range;

use alloc::boxed::Box;
use alloc::collections::BTreeSet;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;

use abi::errno::Errno;
use abi::fcntl::{FREAD, FWRITE, O_CREAT, O_NONBLOCK, O_RDWR};
use abi::stat::{S_ISGID, S_ISUID, S_ISVTX};
use abi::time::Timespec;
use fusefs_engine::agree::{BLOCK, CacheMode};
use fusefs_engine::names::Named;
use fusefs_engine::node::{
    self, Dirty, Entry, Handle, Handles, Known, OPEN_DIRECT_IO, OPEN_KEEP_CACHE, OPEN_NOFLUSH,
    Opened, Time, Use, User,
};
use fusefs_engine::wire::{Fields, Op, ROOT_ID, Request};
use sched::Sleepable;
use security::Priv;
use sync::PreemptLock;
use vfs::node::{
    Attr, Create, DirEntry, DirectoryNode, Extattr, IoFlags, Kind, Made, NewNode, Node, Perm,
    RegularNode, SetAttr, SymlinkNode,
};
use vfs::ops::{VEXEC, VREAD, VWRITE};
use vfs::{Cred, Rename, Uio};

use crate::fs::{Shared, kind_of};
use crate::kernel;
use crate::session::{Failure, Warning};

/// SETATTR's `valid` bits (`FATTR_*`).
mod valid {
    pub(super) const MODE: u32 = 1 << 0;
    pub(super) const UID: u32 = 1 << 1;
    pub(super) const GID: u32 = 1 << 2;
    pub(super) const SIZE: u32 = 1 << 3;
    pub(super) const ATIME: u32 = 1 << 4;
    pub(super) const MTIME: u32 = 1 << 5;
    pub(super) const HANDLE: u32 = 1 << 6;
    pub(super) const ATIME_NOW: u32 = 1 << 7;
    pub(super) const MTIME_NOW: u32 = 1 << 8;
    pub(super) const CTIME: u32 = 1 << 10;
}

/// READDIR asks for as much as a reader has room for; this much for the kernel itself.
const LISTING: usize = 4096;

#[derive(Default)]
struct State {
    known: Known,
    handles: Handles,
    /// Lookups the daemon counts.
    lookups: u64,
    /// Which of the files that had its number it is, by the daemon.
    generation: u64,
    /// When the last answer to a lookup of it expires.
    found_until: u64,
    /// The directory it was last found in, and its name there.
    at: Option<(u64, Vec<u8>)>,
    /// Its data is not cached (`FN_DIRECTIO`).
    direct: bool,
    /// The daemon has it no more, or another of its number (`FN_REVOKED`).
    revoked: bool,
    /// A name just looked for in this directory and not found, and the thread that did: if it
    /// goes on to make it, it need not look again.
    missed: Option<(sched::Tid, Vec<u8>)>,
    /// The processes that asked for record locks since they last closed it.
    lockers: BTreeSet<i32>,
    cached: data::Cached,
}

pub(crate) struct File {
    pub(crate) id: u64,
    pub(crate) kind: Kind,
    shared: Arc<Shared>,
    state: PreemptLock<State>,
    data: data::Data,
}

fn user(cred: &Cred) -> User {
    User {
        uid: cred.uid,
        rgid: cred.rgid,
        pid: kernel::pid(),
    }
}

fn timespec(t: Time) -> Timespec {
    Timespec {
        tv_sec: t.sec.cast_signed(),
        tv_nsec: i64::from(t.nsec),
    }
}

fn time(t: Timespec) -> Time {
    Time {
        sec: t.tv_sec.cast_unsigned(),
        nsec: u32::try_from(t.tv_nsec).unwrap_or(0),
    }
}

/// The daemon's attributes as `stat` has them.
fn attributes(a: &node::Attr) -> Attr {
    Attr {
        mode: (a.mode & 0o7777) as u16,
        uid: a.uid,
        gid: a.gid,
        nlink: u64::from(a.nlink),
        size: a.size,
        bytes: a.blocks.saturating_mul(512),
        atime: timespec(a.atime),
        mtime: timespec(a.mtime),
        ctime: timespec(a.ctime),
        // The protocol has none (`vn_stat`'s default).
        birthtime: Timespec {
            tv_sec: -1,
            tv_nsec: 0,
        },
        rdev: u64::from(a.rdev),
        blksize: a.blksize.max(4096),
        fileid: a.ino,
        ..Attr::default()
    }
}

impl File {
    pub(crate) fn new(id: u64, kind: Kind, shared: Arc<Shared>) -> Arc<Self> {
        Arc::new(Self {
            id,
            kind,
            shared,
            state: PreemptLock::new(State::default()),
            data: data::Data::default(),
        })
    }

    /// `ENXIO` once the session is over (`fuse_isdeadfs`).
    pub(crate) fn alive(&self) -> Result<(), Errno> {
        if self.shared.session.is_dead() {
            Err(Errno::ENXIO)
        } else {
            Ok(())
        }
    }

    fn may_have(&self, op: Op) -> bool {
        self.shared.session.may_have(op)
    }

    /// A request about this file, on `cred`'s behalf.
    pub(crate) fn request(&self, op: Op, cred: &Cred, len: usize) -> Result<Request, Errno> {
        Request::new(op, self.id, kernel::who(cred), len)
    }

    fn ask(&self, s: &Sleepable, r: Request) -> Result<Vec<u8>, Failure> {
        self.shared.session.ask(s, r)
    }

    /// [`ask`](Self::ask) with an operation the daemon may lack: `Ok(None)`, and it is not
    /// asked again.
    fn ask_if_there(&self, s: &Sleepable, op: Op, r: Request) -> Result<Option<Vec<u8>>, Errno> {
        match self.ask(s, r) {
            Ok(b) => Ok(Some(b)),
            Err(Failure::Daemon(Errno::ENOSYS)) => {
                self.shared.session.set_lacks(op);
                Ok(None)
            }
            Err(f) => Err(f.into()),
        }
    }

    /// The daemon has it no more: no name leads to it, and it goes with its last use
    /// (`fuse_internal_vnode_disappear`).
    pub(crate) fn disappear(&self) {
        self.state.lock().revoked = true;
        self.shared.names.lock().forget(self.id);
    }

    /// It was found, in the directory and by the name `at` unless as a `..`: the daemon counts
    /// that. `until` is how long that answer is good, if it was one to a lookup.
    pub(crate) fn arrived(&self, at: Option<(u64, &[u8])>, generation: u64, until: Option<u64>) {
        let mut st = self.state.lock();
        st.lookups += 1;
        st.generation = generation;
        if let Some(until) = until {
            st.found_until = until;
        }
        if let Some((dir, name)) = at {
            st.at = Some((dir, name.to_vec()));
        }
    }

    /// Which of the files that had its number it is.
    pub(crate) fn generation(&self) -> u64 {
        self.state.lock().generation
    }

    /// Whether the daemon's last answer to a lookup of it is still good at `now`
    /// (`entry_cache_timeout`).
    pub(crate) fn is_found(&self, now: u64) -> bool {
        self.state.lock().found_until > now
    }

    /// The directory it was last found in.
    pub(crate) fn parent(&self) -> Option<u64> {
        self.state.lock().at.as_ref().map(|(p, _)| *p)
    }

    pub(crate) fn changed_before(&self, t: u64) -> bool {
        self.state.lock().known.changed < t
    }

    /// This thread's walk found no `name` here, having asked the daemon.
    pub(crate) fn set_missed(&self, name: &[u8]) {
        let made = (sched::current().tid(), name.to_vec());
        self.state.lock().missed = Some(made);
    }

    /// Whether that was so of its last walk, once.
    pub(crate) fn just_missed(&self, name: &[u8]) -> bool {
        let me = sched::current().tid();
        let mut st = self.state.lock();
        st.missed
            .take_if(|(t, _)| *t == me)
            .is_some_and(|(_, n)| n == name)
    }

    pub(crate) fn forget_attr(&self) {
        self.state.lock().known.forget();
    }

    /// Takes the daemon's attributes; what a `stat` shall see.
    pub(crate) fn take_attr(&self, a: node::Attr, valid: Time, answering: bool) -> node::Attr {
        let now = sched::now_ns();
        let (seen, what) = {
            let mut st = self.state.lock();
            let (seen, what) = st.known.take(a, valid, now, answering);
            self.sized(st.known.last().size);
            st.cached.stale |= what.resized_from.is_some();
            (seen, what)
        };
        if self.kind == Kind::Regular && (what.under_writes || what.too_early) {
            let session = &self.shared.session;
            let mode = session.agreed().map_or(CacheMode::Uncached, |a| a.cache);
            if what.under_writes && mode == CacheMode::WriteBack {
                session.warn(if self.version_has(23) {
                    Warning::WriteBackIncoherent
                } else {
                    Warning::OldWriteBackIncoherent
                });
            }
            if what.too_early && mode != CacheMode::Uncached {
                session.warn(Warning::CacheIncoherent);
            }
        }
        seen
    }

    /// `fuse_internal_getattr`.
    pub(crate) fn getattr(&self, s: &Sleepable, cred: &Cred) -> Result<node::Attr, Errno> {
        if let Some(a) = self.state.lock().known.current(sched::now_ns()) {
            return Ok(*a);
        }
        let r = self.request(Op::Getattr, cred, 16)?.u32(0).u32(0).u64(0);
        let body = match self.ask(s, r) {
            Ok(b) => b,
            Err(Failure::Daemon(Errno::ENOENT)) => {
                self.disappear();
                return Err(Errno::ENOENT);
            }
            Err(f) => return Err(f.into()),
        };
        let (valid, a) = node::parse_attr(&body, self.shared.session.version());
        let seen = self.take_attr(a, valid, true);
        if kind_of(a.format()) != Some(self.kind) {
            self.disappear();
            return Err(Errno::ENOENT);
        }
        Ok(seen)
    }

    fn default_permissions(&self) -> bool {
        let o = self.shared.session.options();
        o.is_some_and(|o| o.default_permissions)
    }

    fn read_only(&self) -> bool {
        self.shared.session.mount().is_some_and(|m| m.read_only())
    }

    /// `fuse_vnop_access` and `fuse_internal_access`. Only the daemon's own user gets in unless
    /// the mount is `allow_other`: a daemon could otherwise hold up, or lie to, anybody.
    pub(crate) fn access(&self, s: &Sleepable, cred: &Cred, want: u32) -> Result<(), Errno> {
        let session = &self.shared.session;
        if session.is_dead() {
            return if self.id == ROOT_ID {
                Ok(())
            } else {
                Err(Errno::ENXIO)
            };
        }
        if self.kind == Kind::Symlink || want == 0 {
            return Ok(());
        }
        let ours = matches!(self.kind, Kind::Directory | Kind::Regular);
        if want & VWRITE != 0 && ours && self.read_only() {
            return Err(Errno::EROFS);
        }
        let options = session.options().ok_or(Errno::ENXIO)?;
        let o = &session.owner;
        let same = [cred.uid, cred.ruid, cred.svuid] == [o.uid; 3]
            && [cred.gid, cred.rgid, cred.svgid] == [o.gid; 3];
        if !same && !options.allow_other {
            return Err(Errno::EPERM);
        }
        if options.default_permissions {
            let p = Perm::from(&attributes(&self.getattr(s, cred)?));
            return vfs::ops::access_perm(&p, self.kind, cred, want);
        }
        if !self.may_have(Op::Access) {
            return Ok(());
        }
        // `R_OK`, `W_OK`, `X_OK`.
        let mask = [(VREAD, 4), (VWRITE, 2), (VEXEC, 1)]
            .iter()
            .filter(|(v, _)| want & v != 0)
            .map(|(_, bit)| bit)
            .sum();
        let r = self.request(Op::Access, cred, 8)?.u32(mask).u32(0);
        self.ask_if_there(s, Op::Access, r).map(|_| ())
    }

    /// Whether `cred` owns the file, or may do as its owner may (`VADMIN`).
    fn administer(&self, s: &Sleepable, cred: &Cred) -> Result<(), Errno> {
        if self.getattr(s, cred)?.uid == cred.uid {
            return Ok(());
        }
        cred.priv_check(Priv::VfsAdmin)
    }

    /// With `default_permissions`, whether `cred` may take the entry for `child` out of this
    /// directory.
    fn may_remove(&self, s: &Sleepable, cred: &Cred, child: &Self) -> Result<(), Errno> {
        if !self.default_permissions() {
            return Ok(());
        }
        self.access(s, cred, VWRITE)?;
        let sticky = self.getattr(s, cred)?.mode & u32::from(S_ISVTX) != 0;
        if sticky && self.administer(s, cred).is_err() && child.administer(s, cred).is_err() {
            return Err(Errno::EPERM);
        }
        Ok(())
    }

    /// `fuse_vnop_open`: a handle this user has already serves again.
    pub(crate) fn open(
        self: &Arc<Self>,
        s: &Sleepable,
        flags: u32,
        cred: &Cred,
    ) -> Result<(), Errno> {
        self.open_handle(s, flags, cred)?;
        // `fuse_vnode_open`
        if self.kind == Kind::Regular {
            let _ = self.object(s);
        }
        Ok(())
    }

    fn open_handle(&self, s: &Sleepable, flags: u32, cred: &Cred) -> Result<(), Errno> {
        self.alive()?;
        let usage = Use::of(flags).ok_or(Errno::EINVAL)?;
        if self.state.lock().handles.owned(usage, user(cred)).is_some() {
            return Ok(());
        }
        // `fuse_filehandle_open`
        let (op, release) = if self.kind == Kind::Directory {
            (Op::Opendir, Op::Releasedir)
        } else {
            (Op::Open, Op::Release)
        };
        let opened = if self.may_have(op) {
            let r = self.request(op, cred, 8)?.u32(usage.flags()).u32(0);
            match self.ask_if_there(s, op, r) {
                Ok(Some(b)) => Opened::read(&mut Fields::new(&b)),
                Ok(None) => {
                    self.shared.session.set_lacks(release);
                    Opened::IMPLIED
                }
                Err(e) => {
                    if e == Errno::ENOENT {
                        self.disappear();
                    }
                    return Err(e);
                }
            }
        } else {
            Opened::IMPLIED
        };
        self.add_handle(s, opened, usage, cred);
        Ok(())
    }

    /// `fuse_filehandle_init`.
    fn add_handle(&self, s: &Sleepable, o: Opened, usage: Use, cred: &Cred) {
        {
            let mut st = self.state.lock();
            st.direct = o.flags & OPEN_DIRECT_IO != 0;
            st.handles.add(Handle {
                id: o.handle,
                usage,
                user: user(cred),
                flags: o.flags,
            });
        }
        if o.flags & (OPEN_DIRECT_IO | OPEN_KEEP_CACHE) != OPEN_KEEP_CACHE {
            self.invalidate(s);
        }
    }

    fn handle(&self, usage: Use, cred: &Cred) -> Result<Handle, Errno> {
        let st = self.state.lock();
        st.handles
            .serving(usage, Some(user(cred)))
            .ok_or(Errno::EBADF)
    }

    /// `fuse_filehandle_close`; its errors are nobody's.
    fn release(&self, s: &Sleepable, h: Handle) {
        let op = if self.kind == Kind::Directory {
            Op::Releasedir
        } else {
            Op::Release
        };
        if self.alive().is_err() || !self.may_have(op) {
            return;
        }
        if let Ok(r) = self.request(op, &kernel::cred(), 24) {
            let r = r.u64(h.id).u32(h.usage.flags()).u32(0);
            let _ = self.ask(s, r.u64(u64::from(kernel::pid())));
        }
    }

    /// `fuse_vnop_close`.
    pub(crate) fn close(&self, s: &Sleepable, flags: u32, cred: &Cred) -> Result<(), Errno> {
        if self.alive().is_err() || self.kind == Kind::Directory || flags & O_NONBLOCK != 0 {
            return Ok(());
        }
        let done = self.flush(s, flags, cred);
        let atime = {
            let st = self.state.lock();
            st.known.dirty.atime.then_some(st.known.last().atime)
        };
        if let Some(t) = atime
            && done.is_ok()
            && !self.read_only()
            && (!self.default_permissions() || self.access(s, cred, VWRITE).is_ok())
        {
            let a = SetAttr {
                atime: Some(timespec(t)),
                ..SetAttr::default()
            };
            let _ = self.setattr(s, None, &a);
        }
        self.save_size(s);
        done
    }

    /// `fuse_flush`.
    fn flush(&self, s: &Sleepable, flags: u32, cred: &Cred) -> Result<(), Errno> {
        if !self.may_have(Op::Flush) {
            return Ok(());
        }
        let usage = Use::of(flags).ok_or(Errno::EBADF)?;
        let h = self.handle(usage, cred)?;
        let agreed = self.shared.session.agreed();
        let write_back = agreed.is_some_and(|a| a.cache == CacheMode::WriteBack);
        if h.flags & OPEN_NOFLUSH != 0 && !write_back {
            return Ok(());
        }
        let r = self.request(Op::Flush, cred, 24)?.u64(h.id).u32(0).u32(0);
        let r = r.u64(u64::from(kernel::pid()));
        self.ask_if_there(s, Op::Flush, r).map(|_| ())
    }

    /// `fuse_internal_fsync`: every handle, as nobody can tell which one is meant.
    fn fsync(&self, s: &Sleepable, data_only: bool) -> Result<(), Errno> {
        // The generic layer had the data written: a write that failed since the last time is
        // told now.
        if let Some(e) = self.state.lock().cached.error.take() {
            return Err(e);
        }
        let op = if self.kind == Kind::Directory {
            Op::Fsyncdir
        } else {
            Op::Fsync
        };
        if self.alive().is_err() || !self.may_have(op) {
            return Ok(());
        }
        let handles = self.state.lock().handles.clone();
        let cred = kernel::cred();
        let mut result = Ok(());
        for h in handles.all() {
            let r = self.request(op, &cred, 16)?.u64(h.id);
            let r = r.u32(u32::from(data_only)).u32(0);
            match self.ask_if_there(s, op, r) {
                Ok(Some(_)) => result = Ok(()),
                Ok(None) => return Ok(()),
                Err(e) => result = Err(e),
            }
        }
        result
    }

    /// `fuse_internal_setattr`: `a`, and the times the daemon was not told of; for the
    /// superuser if there is no `cred`, and unchecked.
    fn setattr(&self, s: &Sleepable, cred: Option<&Cred>, a: &SetAttr) -> Result<(), Errno> {
        let caller = kernel::cred();
        let mut who = kernel::who(cred.unwrap_or(&caller));
        if cred.is_none() {
            (who.uid, who.gid) = (0, 0);
        }
        let version = self.shared.session.version();
        let mut bits = 0;
        let (mut atime, mut mtime, mut ctime) = (Time::default(), Time::default(), Time::default());
        let mut handle = 0;
        {
            let mut st = self.state.lock();
            if a.size.is_some() {
                bits |= valid::SIZE;
                let user = cred.map(user);
                if let Some(h) = st.handles.serving(Use::Write, user) {
                    handle = h.id;
                    bits |= valid::HANDLE;
                }
                st.known.dirty.size = false;
            }
            let (dirty, last) = (st.known.dirty, st.known.last());
            if let Some(t) = a.atime {
                atime = time(t);
                bits |= valid::ATIME | if a.now { valid::ATIME_NOW } else { 0 };
            } else if dirty.atime {
                atime = last.atime;
                bits |= valid::ATIME;
            }
            if let Some(t) = a.mtime {
                mtime = time(t);
                bits |= valid::MTIME | if a.now { valid::MTIME_NOW } else { 0 };
            } else if dirty.mtime {
                mtime = last.mtime;
                bits |= valid::MTIME;
            }
            if version.has(23) && dirty.ctime {
                ctime = last.ctime;
                bits |= valid::CTIME;
            }
        }
        for (there, bit) in [
            (a.uid.is_some(), valid::UID),
            (a.gid.is_some(), valid::GID),
            (a.mode.is_some(), valid::MODE),
        ] {
            bits |= if there { bit } else { 0 };
        }
        if bits == 0 {
            return Ok(());
        }
        let r = Request::new(Op::Setattr, self.id, who, 88)?
            .u32(bits)
            .u32(0)
            .u64(handle)
            .u64(a.size.unwrap_or(0))
            .u64(0)
            .u64(atime.sec)
            .u64(mtime.sec)
            .u64(ctime.sec)
            .u32(atime.nsec)
            .u32(mtime.nsec)
            .u32(ctime.nsec)
            .u32(u32::from(a.mode.unwrap_or(0) & 0o7777))
            .u32(0)
            .u32(a.uid.unwrap_or(0))
            .u32(a.gid.unwrap_or(0))
            .u32(0);
        let body = self.ask(s, r)?;
        let (valid, new) = node::parse_attr(&body, version);
        if kind_of(new.format()) != Some(self.kind) {
            self.disappear();
            return Err(Errno::ENOENT);
        }
        self.state.lock().known.told(true);
        self.take_attr(new, valid, false);
        self.state.lock().known.changed = sched::now_ns();
        Ok(())
    }

    /// `fuse_vnop_setattr`'s rules.
    fn change(&self, s: &Sleepable, cred: &Cred, a: &SetAttr) -> Result<(), Errno> {
        self.alive()?;
        let check = self.default_permissions();
        let mut a = *a;
        let mut admin = a.mode.is_some();
        let mut write = false;
        let mut drop_suid = false;
        if check
            && (a.uid.is_some() || a.gid.is_some())
            && let Err(e) = cred.priv_check(Priv::VfsChown)
        {
            // Only the superuser gives a file away; a change to what it is already is none.
            if let Some(u) = a.uid
                && u != self.getattr(s, cred)?.uid
            {
                return Err(e);
            }
            if let Some(g) = a.gid
                && !cred.in_group(g)
                && g != self.getattr(s, cred)?.gid
            {
                return Err(e);
            }
            drop_suid = true;
        }
        admin |= a.uid.is_some() || a.gid.is_some();
        if a.size.is_some() {
            match self.kind {
                Kind::Directory => return Err(Errno::EISDIR),
                Kind::Regular | Kind::Symlink if self.read_only() => return Err(Errno::EROFS),
                Kind::Regular | Kind::Symlink => {}
                _ => return Ok(()),
            }
        }
        if a.atime.is_some() || a.mtime.is_some() {
            if a.now {
                write = true;
            } else {
                admin = true;
            }
        }
        if drop_suid {
            let mode = match a.mode {
                Some(m) => m,
                None => attributes(&self.getattr(s, cred)?).mode,
            };
            a.mode = Some(mode & !(S_ISUID | S_ISGID));
            admin = true;
        }
        if let Some(m) = a.mode
            && check
        {
            if self.kind != Kind::Directory
                && m & S_ISVTX != 0
                && cred.priv_check(Priv::VfsStickyfile).is_err()
            {
                return Err(Errno::EFTYPE);
            }
            if m & S_ISGID != 0 && !cred.in_group(self.getattr(s, cred)?.gid) {
                cred.priv_check(Priv::VfsSetgid)?;
            }
        }
        if self.read_only() {
            return Err(Errno::EROFS);
        }
        if check {
            // Who may administer it may also set its times to now.
            let owner = if admin || write {
                self.administer(s, cred)
            } else {
                Ok(())
            };
            if admin {
                owner?;
            } else if write && owner.is_err() {
                self.access(s, cred, VWRITE)?;
            }
        }
        self.setattr(s, Some(cred), &a)
    }

    /// The kernel changed times (`fuse_vnode_update`).
    fn touch(&self, which: Dirty) {
        let session = &self.shared.session;
        let mut which = which;
        let quiet = |m: Arc<vfs::Mount>| m.flags() & abi::mount::MNT_NOATIME != 0;
        if session.mount().is_some_and(quiet) {
            which.atime = false;
        }
        let mut t = time(vfs::now());
        let gran = session.agreed().map_or(1, |a| a.time_gran.max(1));
        t.nsec -= t.nsec % gran;
        self.state.lock().known.touch(t, which);
    }

    fn version_has(&self, minor: u32) -> bool {
        self.shared.session.version().has(minor)
    }

    /// The file's size, the daemon asked if need be (`fuse_vnode_size`).
    fn size(&self, s: &Sleepable, cred: &Cred) -> Result<u64, Errno> {
        if let Some(n) = self.state.lock().known.size(sched::now_ns()) {
            return Ok(n);
        }
        Ok(self.getattr(s, cred)?.size)
    }

    /// `fuse_internal_clear_suid_on_write`.
    fn clear_suid(&self, s: &Sleepable, cred: &Cred) {
        if !self.default_permissions() || cred.priv_check(Priv::VfsRetainsugid).is_ok() {
            return;
        }
        let Ok(a) = self.getattr(s, cred) else {
            return;
        };
        let mode = attributes(&a).mode;
        if mode & (S_ISUID | S_ISGID) != 0 {
            let a = SetAttr {
                mode: Some(mode & !(S_ISUID | S_ISGID)),
                ..SetAttr::default()
            };
            let _ = self.setattr(s, None, &a);
        }
    }

    /// The use of the last vnode went (`fuse_vnop_inactive`).
    fn inactive(&self, s: &Sleepable) {
        if self.kind == Kind::Regular && !self.state.lock().handles.is_empty() {
            self.save_size(s);
            if self.state.lock().revoked {
                self.invalidate(s);
            } else {
                let _ = self.write_out(s);
            }
        }
        let handles = self.state.lock().handles.take();
        for h in handles {
            self.release(s, h);
        }
    }

    /// `fuse_vnop_reclaim`.
    fn reclaim(self: Arc<Self>, s: &Sleepable) {
        self.inactive(s);
        self.drop_cached(s);
        self.shared.gone(&self);
        let times = core::mem::take(&mut self.state.lock().lookups);
        if self.id != ROOT_ID && times > 0 && self.alive().is_ok() {
            self.shared.forget(self.id, times);
        }
    }
}

/// What every kind of node does alike.
macro_rules! node {
    ($t:ident) => {
        pub(crate) struct $t(pub(crate) Arc<File>);

        impl Node for $t {
            fn attr(&self, _s: &Sleepable) -> Attr {
                attributes(self.0.state.lock().known.last())
            }

            fn getattr(&self, s: &Sleepable) -> Result<Attr, Errno> {
                let got = self.0.getattr(s, &kernel::cred());
                self.0.settled(s);
                match got {
                    Ok(a) => Ok(attributes(&a)),
                    // Somebody must be able to unmount it.
                    Err(Errno::ENOTCONN) if self.0.id == ROOT_ID => Ok(Attr::default()),
                    Err(e) => Err(e),
                }
            }

            fn getperm(&self, s: &Sleepable) -> Result<Perm, Errno> {
                self.getattr(s).map(|a| Perm::from(&a))
            }

            fn access(&self, s: &Sleepable, cred: &Cred, want: u32) -> Option<Result<(), Errno>> {
                Some(self.0.access(s, cred, want))
            }

            fn setattr(&mut self, s: &Sleepable, cred: &Cred, a: &SetAttr) -> Result<(), Errno> {
                let done = self.0.change(s, cred, a);
                self.0.settled(s);
                done
            }

            fn fsync(&mut self, s: &Sleepable) -> Result<(), Errno> {
                self.0.fsync(s, false)
            }

            fn fdatasync(&mut self, s: &Sleepable) -> Result<(), Errno> {
                self.0.fsync(s, true)
            }

            fn pathconf(&self, s: &Sleepable, name: u32) -> Option<Result<i64, Errno>> {
                (name == abi::fcntl::_PC_MIN_HOLE_SIZE).then(|| self.0.least_hole(s))
            }

            fn seek_extent(
                &self,
                s: &Sleepable,
                offset: u64,
                data: bool,
            ) -> Result<Option<u64>, Errno> {
                self.0.seek(s, offset, data)
            }

            fn get_extattr(
                &self,
                s: &Sleepable,
                cred: &Cred,
                ns: u8,
                name: &[u8],
            ) -> Result<Vec<u8>, Errno> {
                match self.0.get_extattr(s, cred, ns, name, Some(65536))? {
                    Extattr::Value(v) => Ok(v),
                    Extattr::Size(_) => Err(Errno::EIO),
                }
            }

            fn get_extattr_within(
                &self,
                s: &Sleepable,
                cred: &Cred,
                ns: u8,
                name: &[u8],
                room: Option<usize>,
            ) -> Result<Extattr, Errno> {
                self.0.get_extattr(s, cred, ns, name, room)
            }

            fn set_extattr(
                &mut self,
                s: &Sleepable,
                cred: &Cred,
                ns: u8,
                name: &[u8],
                value: &[u8],
            ) -> Result<(), Errno> {
                self.0.set_extattr(s, cred, ns, name, value)
            }

            fn delete_extattr(
                &mut self,
                s: &Sleepable,
                cred: &Cred,
                ns: u8,
                name: &[u8],
            ) -> Result<(), Errno> {
                self.0.delete_extattr(s, cred, ns, name)
            }

            fn list_extattr(
                &self,
                s: &Sleepable,
                cred: &Cred,
                ns: u8,
            ) -> Result<Vec<Vec<u8>>, Errno> {
                self.0.list_extattr(s, cred, ns)
            }

            fn need_inactive(&self, _s: &Sleepable) -> bool {
                let st = self.0.state.lock();
                st.revoked || !st.handles.is_empty()
            }

            fn inactive(&mut self, s: &Sleepable) {
                self.0.inactive(s);
            }

            fn unlinked(&self, _s: &Sleepable) -> bool {
                self.0.state.lock().revoked
            }

            fn reclaim(self: Box<Self>, s: &Sleepable) {
                self.0.reclaim(s);
            }

            fn vptocnp(&self, _s: &Sleepable) -> Option<(u64, Vec<u8>)> {
                self.0.state.lock().at.clone()
            }

            fn as_any(&self) -> &dyn Any {
                self
            }

            fn as_any_mut(&mut self) -> &mut dyn Any {
                self
            }
        }
    };
}

node!(Regular);
node!(Directory);
node!(Symlink);
node!(Other);

/// The file behind a node the generic layer hands over; every one is of this file system.
fn file_of(n: &dyn Node) -> Result<&Arc<File>, Errno> {
    let any = n.as_any();
    any.downcast_ref::<Regular>()
        .map(|n| &n.0)
        .or_else(|| any.downcast_ref::<Directory>().map(|n| &n.0))
        .or_else(|| any.downcast_ref::<Symlink>().map(|n| &n.0))
        .or_else(|| any.downcast_ref::<Other>().map(|n| &n.0))
        .ok_or(Errno::EXDEV)
}

impl RegularNode for Regular {
    fn read(&self, s: &Sleepable, offset: u64, uio: &mut dyn Uio) -> Result<usize, Errno> {
        self.0.read(s, offset, uio, IoFlags::default())
    }

    fn read_with(
        &self,
        s: &Sleepable,
        offset: u64,
        uio: &mut dyn Uio,
        io: IoFlags,
    ) -> Result<usize, Errno> {
        self.0.read(s, offset, uio, io)
    }

    fn write(&mut self, s: &Sleepable, offset: u64, uio: &mut dyn Uio) -> Result<usize, Errno> {
        self.0
            .write(s, &kernel::cred(), offset, uio, IoFlags::default())
    }

    fn write_with(
        &mut self,
        s: &Sleepable,
        cred: Option<&Cred>,
        offset: u64,
        uio: &mut dyn Uio,
        io: IoFlags,
    ) -> Result<usize, Errno> {
        match cred {
            Some(c) => self.0.write(s, c, offset, uio, io),
            None => self.0.write(s, &kernel::cred(), offset, uio, io),
        }
    }

    fn object(&self, s: &Sleepable) -> Option<Arc<vm::object::Object>> {
        self.0.settled(s);
        self.0.object(s)
    }
}

impl SymlinkNode for Symlink {
    /// `fuse_vnop_readlink`.
    fn target(&self, s: &Sleepable) -> Result<Vec<u8>, Errno> {
        let f = &self.0;
        f.alive()?;
        let t = f.ask(s, f.request(Op::Readlink, &kernel::cred(), 0)?)?;
        // One NUL at the end is left as it is: `readlink` returns it too.
        if t.iter()
            .position(|&b| b == 0)
            .is_some_and(|i| i + 1 < t.len())
        {
            f.shared.session.warn(Warning::LinkNul);
            return Err(Errno::EIO);
        }
        let push = f
            .shared
            .session
            .options()
            .is_some_and(|o| o.push_symlinks_in);
        if push
            && t.first() == Some(&b'/')
            && let Some(m) = f.shared.session.mount()
        {
            let mut whole = m.on();
            whole.extend_from_slice(&t);
            return Ok(whole);
        }
        Ok(t)
    }
}

impl Directory {
    /// The answer to a request that made `name` here.
    fn made(
        &self,
        s: &Sleepable,
        name: &[u8],
        kind: Kind,
        body: &[u8],
    ) -> Result<(Made, Arc<File>), Errno> {
        let f = &self.0;
        let (e, _) = Entry::parse(body, f.shared.session.version());
        e.check_new(u32::from(kind.ifmt()))?;
        // The generic layer takes the vnode from the table, where it stays until then.
        let (v, new) = f.shared.arrive(s, Some((f, name)), &e, None)?;
        f.forget_attr();
        let made = Made {
            ino: v.ino(),
            ops: None,
        };
        Ok((made, new))
    }

    fn umask(&self) -> u32 {
        if self.0.version_has(12) {
            kernel::umask()
        } else {
            0
        }
    }

    /// MKNOD, of `kind` (`fuse_internal_mknod`).
    fn mknod(
        &self,
        s: &Sleepable,
        cred: &Cred,
        name: &[u8],
        kind: Kind,
        mode: u32,
        rdev: u64,
    ) -> Result<Vec<u8>, Errno> {
        let f = &self.0;
        // The protocol has 32 bits for it.
        #[allow(clippy::cast_possible_truncation)]
        let mut r = f
            .request(Op::Mknod, cred, 16 + name.len() + 1)?
            .u32(u32::from(kind.ifmt()) | mode)
            .u32(rdev as u32);
        if f.version_has(12) {
            r = r.u32(self.umask()).u32(0);
        }
        Ok(f.ask(s, r.name(name))?)
    }

    /// `fuse_vnop_create`: made and opened at once, or one after the other.
    fn create_file(
        &self,
        s: &Sleepable,
        cred: &Cred,
        name: &[u8],
        mode: u32,
    ) -> Result<Made, Errno> {
        let f = &self.0;
        let session = &f.shared.session;
        let format = u32::from(Kind::Regular.ifmt());
        if f.may_have(Op::Create) {
            let mut r = f
                .request(Op::Create, cred, 16 + name.len() + 1)?
                .u32(O_CREAT | O_RDWR)
                .u32(format | mode);
            if f.version_has(12) {
                r = r.u32(self.umask()).u32(0);
            }
            if let Some(body) = f.ask_if_there(s, Op::Create, r.name(name))? {
                let (made, new) = self.made(s, name, Kind::Regular, &body)?;
                let (_, mut rest) = Entry::parse(&body, session.version());
                new.add_handle(s, Opened::read(&mut rest), Use::Both, cred);
                return Ok(made);
            }
        }
        let body = self.mknod(s, cred, name, Kind::Regular, mode, 0)?;
        let (made, new) = self.made(s, name, Kind::Regular, &body)?;
        new.open(s, FREAD | FWRITE, cred)?;
        Ok(made)
    }
}

impl DirectoryNode for Directory {
    /// For an entry about to be made, removed or renamed, with the directory locked: the daemon
    /// is asked if the name is not known to be there.
    fn lookup(&self, s: &Sleepable, name: &[u8]) -> Result<u64, Errno> {
        let f = &self.0;
        f.alive()?;
        let cred = kernel::cred();
        if cred.is_root() {
            f.access(s, &cred, VEXEC)?;
        }
        let known = f.shared.names.lock().get(f.id, name, sched::now_ns());
        if let Some(Named::Node(n)) = known
            && f.shared.file(n).is_some()
        {
            return Ok(n);
        }
        match f.shared.ask_name(s, f, name, &cred)? {
            Some((v, _)) => Ok(v.ino()),
            None => Err(Errno::ENOENT),
        }
    }

    fn lookup_after_walk(&self, s: &Sleepable, name: &[u8]) -> Result<u64, Errno> {
        if self.0.just_missed(name) {
            return Err(Errno::ENOENT);
        }
        self.lookup(s, name)
    }

    fn parent(&self, _s: &Sleepable) -> u64 {
        if self.0.id == ROOT_ID {
            return ROOT_ID;
        }
        // 0 is no node: `ESTALE`.
        let up = self.0.parent().unwrap_or(0);
        if up != 0 {
            self.0.shared.expect_directory(up);
        }
        up
    }

    fn create(
        &mut self,
        s: &Sleepable,
        cred: &Cred,
        name: &[u8],
        node: &NewNode,
        c: &Create,
    ) -> Result<Made, Errno> {
        let f = &self.0;
        f.alive()?;
        if f.default_permissions() {
            f.access(s, cred, VWRITE)?;
        }
        let mode = u32::from(c.mode);
        let (kind, rdev) = match node {
            NewNode::Regular => return self.create_file(s, cred, name, mode),
            NewNode::Directory => {
                let r = f
                    .request(Op::Mkdir, cred, 8 + name.len() + 1)?
                    .u32(u32::from(Kind::Directory.ifmt()) | mode)
                    .u32(kernel::umask());
                let body = f.ask(s, r.name(name))?;
                return self.made(s, name, Kind::Directory, &body).map(|m| m.0);
            }
            NewNode::Symlink(target) => {
                let r = f.request(Op::Symlink, cred, name.len() + target.len() + 2)?;
                let body = f.ask(s, r.name(name).name(target))?;
                return self.made(s, name, Kind::Symlink, &body).map(|m| m.0);
            }
            NewNode::CharDevice(d) => (Kind::CharDevice, *d),
            NewNode::BlockDevice(d) => (Kind::BlockDevice, *d),
            // `VNOVAL`.
            NewNode::Fifo => (Kind::Fifo, u64::MAX),
            NewNode::Socket => (Kind::Socket, u64::MAX),
        };
        let body = self.mknod(s, cred, name, kind, mode, rdev)?;
        self.made(s, name, kind, &body).map(|m| m.0)
    }

    /// `fuse_vnop_link`.
    fn link(
        &mut self,
        s: &Sleepable,
        cred: &Cred,
        name: &[u8],
        _ino: u64,
        target: &mut dyn Node,
    ) -> Result<(), Errno> {
        let f = &self.0;
        f.alive()?;
        if f.default_permissions() {
            f.access(s, cred, VWRITE)?;
        }
        let t = file_of(target)?;
        let full = t
            .state
            .lock()
            .known
            .current(sched::now_ns())
            .map(|a| a.nlink);
        if full == Some(u32::MAX) {
            return Err(Errno::EMLINK);
        }
        let r = f.request(Op::Link, cred, 8 + name.len() + 1)?.u64(t.id);
        let body = f.ask(s, r.name(name))?;
        let (e, _) = Entry::parse(&body, f.shared.session.version());
        if e.node != t.id {
            f.shared.session.warn(Warning::LinkInode);
            t.forget_attr();
            f.forget_attr();
            return Err(Errno::EIO);
        }
        e.check_new(u32::from(t.kind.ifmt()))?;
        f.forget_attr();
        f.shared.names.lock().remove_name(f.id, name);
        t.take_attr(e.attr, e.attr_valid, false);
        Ok(())
    }

    fn remove(
        &mut self,
        s: &Sleepable,
        cred: &Cred,
        name: &[u8],
        child: &mut dyn Node,
    ) -> Result<(), Errno> {
        remove(s, &self.0, cred, name, file_of(child)?, Op::Unlink)
    }

    fn rmdir(
        &mut self,
        s: &Sleepable,
        cred: &Cred,
        name: &[u8],
        child: &mut dyn DirectoryNode,
    ) -> Result<(), Errno> {
        remove(s, &self.0, cred, name, file_of(child)?, Op::Rmdir)
    }

    fn readdir(
        &self,
        s: &Sleepable,
        from: u64,
        f: &mut dyn FnMut(DirEntry<'_>) -> bool,
    ) -> Result<(), Errno> {
        self.readdir_within(s, from, LISTING, f)
    }

    /// One READDIR (`fuse_internal_readdir`): its entries' cookies are the daemon's.
    fn readdir_within(
        &self,
        s: &Sleepable,
        from: u64,
        room: usize,
        f: &mut dyn FnMut(DirEntry<'_>) -> bool,
    ) -> Result<(), Errno> {
        let d = &self.0;
        d.alive()?;
        let cred = kernel::cred();
        let h = {
            let st = d.state.lock();
            st.handles.exact(Use::Read, Some(user(&cred)))
        }
        .ok_or(Errno::EBADF)?;
        let most = d.shared.session.options().map_or(BLOCK, |o| o.max_read);
        // What one answer may be: the kernel holds it whole.
        #[allow(clippy::cast_possible_truncation)]
        let most = most.min(room.min(1 << 20) as u32);
        let r = d
            .request(Op::Readdir, &cred, 40)?
            .asking(most as usize)
            .u64(h.id)
            .u64(from)
            .u32(most)
            .u32(0)
            .u64(0)
            .u32(0)
            .u32(0);
        let body = d.ask(s, r)?;
        let mut rest = &body[..];
        while let Some(e) = node::Listed::next(&mut rest)? {
            let more = f(DirEntry {
                name: e.name,
                ino: e.ino,
                kind: kind_of(e.kind << 12),
                next: e.next,
            });
            if !more {
                break;
            }
        }
        Ok(())
    }
}

/// `fuse_internal_remove`.
fn remove(
    s: &Sleepable,
    dir: &Arc<File>,
    cred: &Cred,
    name: &[u8],
    child: &Arc<File>,
    op: Op,
) -> Result<(), Errno> {
    dir.alive()?;
    dir.may_remove(s, cred, child)?;
    dir.ask(s, dir.request(op, cred, name.len() + 1)?.name(name))?;
    let last = child.state.lock().known.unlinked();
    dir.forget_attr();
    if last || child.kind == Kind::Directory {
        child.disappear();
    } else {
        child.shared.names.lock().forget(child.id);
        child.touch(Dirty {
            ctime: true,
            ..Dirty::default()
        });
    }
    Ok(())
}

/// `fuse_vnop_rename`.
pub(crate) fn rename(s: &Sleepable, r: Rename<'_>) -> Result<(), Errno> {
    let from = file_of(&*r.from_dir)?;
    let to = match &r.to_dir {
        Some(d) => file_of(&**d)?,
        None => from,
    };
    let moved = file_of(r.from.node())?;
    let replaced = match &r.to {
        Some((_, n)) => Some(file_of(n.node())?),
        None => None,
    };
    from.alive()?;
    if from.default_permissions() {
        from.may_remove(s, r.cred, moved)?;
        match replaced {
            Some(t) => to.may_remove(s, r.cred, t)?,
            None => to.access(s, r.cred, VWRITE)?,
        }
        // Its `..` changes.
        if moved.kind == Kind::Directory && from.id != to.id {
            moved.access(s, r.cred, VWRITE)?;
        }
    }
    let shared = &from.shared;
    shared.names.lock().forget(moved.id);
    let len = 8 + r.from_name.len() + r.to_name.len() + 2;
    let q = from.request(Op::Rename, r.cred, len)?.u64(to.id);
    let done = from.ask(s, q.name(r.from_name).name(r.to_name));
    if done.is_ok() {
        moved.state.lock().at = Some((to.id, r.to_name.to_vec()));
        if let Some(t) = replaced
            && t.id != moved.id
        {
            t.state.lock().at = None;
        }
    }
    let mut names = shared.names.lock();
    if let Some(t) = replaced {
        names.forget(t.id);
    }
    // What was known not to be there may be there now.
    names.remove_name(to.id, r.to_name);
    if moved.kind == Kind::Directory {
        names.forget(to.id);
        names.forget(from.id);
    }
    drop(names);
    done.map(|_| ()).map_err(Errno::from)
}
