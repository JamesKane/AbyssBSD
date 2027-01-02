// SPDX-License-Identifier: BSD-2-Clause
//! Vnodes (docs/storage/vfs.md §4): the one in-memory object for an inode while
//! anything refers to it.
//!
//! An `Arc<Vnode>` keeps the vnode valid; a [`VnodeUse`] keeps the file in
//! use (open, a working directory, mapped). The node the file system
//! loaded sits behind the vnode's lock in [`State::Live`] until the vnode
//! is reclaimed or doomed (forced unmount), after which every operation
//! fails as FreeBSD's dead vnodes do.
//!
//! Behavior reference: sys/kern/vfs_subr.c (`vget`, `vrele`, `vinactive`,
//! `vgone`), sys/kern/vfs_vnops.c (`vn_stat`).

use alloc::boxed::Box;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::sync::atomic::{AtomicPtr, AtomicU32, AtomicU64, Ordering};

use abi::errno::Errno;
use abi::stat::Stat;
use sched::Sleepable;
use sched::lock::{LockClass, ReadGuard, SxLock, WriteGuard};
use sync::PreemptLock;

use crate::mount::Mount;
use crate::node::{Attr, Device, DirEntry, Kind, NodeOps};
use crate::{NodeId, Uio};

/// The entry naming a directory: its parent and its name.
type Named = Option<(Weak<Vnode>, Box<[u8]>)>;

/// Vnode locks nest parent before child, and unrelated ones by address
/// (docs/storage/vfs.md §5), which the witness cannot see.
static VNODE: LockClass = LockClass::new_dup_ok("vnode", 340);

/// What a vnode holds.
#[derive(Debug)]
pub enum State {
    Live(NodeOps),
    /// Reclaimed or forcibly unmounted: nothing left to operate on.
    Doomed,
}

impl State {
    /// The node, or `EBADF` for a doomed vnode.
    pub fn live(&self) -> Result<&NodeOps, Errno> {
        match self {
            Self::Live(n) => Ok(n),
            Self::Doomed => Err(Errno::EBADF),
        }
    }

    pub fn live_mut(&mut self) -> Result<&mut NodeOps, Errno> {
        match self {
            Self::Live(n) => Ok(n),
            Self::Doomed => Err(Errno::EBADF),
        }
    }

    /// The node for a read or a write, or `ENXIO` for a doomed vnode (FreeBSD's `dead_read` and
    /// `dead_write`; a terminal's are devfs's, which give the end of the file to a read).
    fn live_io(&mut self) -> Result<&mut NodeOps, Errno> {
        match self {
            Self::Live(n) => Ok(n),
            Self::Doomed => Err(Errno::ENXIO),
        }
    }

    fn live_io_shared(&self) -> Result<&NodeOps, Errno> {
        match self {
            Self::Live(n) => Ok(n),
            Self::Doomed => Err(Errno::ENXIO),
        }
    }
}

/// `f` with what `shared` and `exclusive` hold, the first locked shared and the second
/// exclusive (`vn_lock_pair`): neither is waited for while the other is held, and the one that
/// was busy is waited for next. The two may be one vnode, then locked exclusive.
pub fn locked_pair(
    s: &Sleepable,
    shared: &Vnode,
    exclusive: &Vnode,
    f: &mut dyn FnMut(&State, &State),
) {
    if core::ptr::eq(shared, exclusive) {
        let w = exclusive.write(s);
        return f(&w, &w);
    }
    let mut tries = 0;
    loop {
        let r = shared.read(s);
        if let Some(w) = exclusive.try_write() {
            return f(&r, &w);
        }
        drop(r);
        let w = exclusive.write(s);
        if let Some(r) = shared.try_read() {
            return f(&r, &w);
        }
        drop(w);
        sched::let_run(s, &mut tries);
    }
}

/// A file system object in core.
pub struct Vnode {
    mount: Arc<Mount>,
    /// Its mount's id: with `ino` and `kind`, what a lockless lookup reads
    /// (plain fields, never changed, so readable without a reference; see
    /// [`Peek`]).
    fs: u64,
    ino: u64,
    kind: Kind,
    state: SxLock<State>,
    uses: AtomicU32,
    /// The file system mounted on this directory, if any.
    mounted: PreemptLock<Option<Arc<Mount>>>,
    /// That file system's root vnode, for lockless lookups to cross into
    /// it: published by mounting, cleared by unmounting before the root can
    /// go (the unmount waits out lockless readers).
    mounted_root: AtomicPtr<Vnode>,
    /// The entry that names this directory: its parent and its name, for
    /// `getcwd` (FreeBSD's `v_cache_dd`).
    named: PreemptLock<Named>,
    /// Its name-cache entries, so a purge finds them.
    pub(crate) cache_links: PreemptLock<crate::cache::Links>,
    /// Advisory locks (`fcntl`, `flock`).
    lockf: crate::lockf::Lockf,
    /// When it was last looked up, in [`tick`]s: the reclaimer takes the
    /// longest unused first.
    used: AtomicU64,
    /// The reclaimer is taking it ([`Mount::prune`](crate::Mount::prune)):
    /// a weak reference upgraded meanwhile (the name cache's) must let it
    /// go, as FreeBSD's `vget` fails on a vnode being doomed.
    dying: core::sync::atomic::AtomicBool,
    /// Reclaimed: [`State::Doomed`], readable without the lock (files of
    /// a revoked device look at it on every call).
    doomed: core::sync::atomic::AtomicBool,
    /// Open files writing it (positive) or programs running it
    /// (negative), never both (FreeBSD's `v_writecount`).
    writecount: core::sync::atomic::AtomicI64,
    /// Its pollers and knotes, made on first use (FreeBSD's
    /// `v_pollinfo`).
    poll: sync::Once<alloc::boxed::Box<event::Notify>>,
    /// Its range lock, made on first use (FreeBSD's `v_rl`).
    ranges: sync::Once<alloc::boxed::Box<crate::rangelock::RangeLock>>,
    /// Its size as the generic layer last saw it, kept while it is
    /// watched (for `EVFILT_READ`, whose filter cannot sleep).
    size_hint: AtomicU64,
    /// Its inotify watches (FreeBSD's `vpi_inotify`), and whether it is
    /// watched or may be in a watched directory (`VIRF_INOTIFY`,
    /// `VIRF_INOTIFY_PARENT`): see [`crate::inotify`].
    inotify: PreemptLock<Vec<Arc<crate::inotify::Watch>>>,
    inotify_flags: core::sync::atomic::AtomicU8,
    /// The vnode this one stacks on (a nullfs vnode's lower one), fixed
    /// for its life: advisory locks and the writer and text counts are
    /// that one's ([`crate::Node::lower`]).
    lower: Option<Arc<Vnode>>,
    /// A socket bound here is the lower vnode's ([`crate::Node::unp_bypass`]).
    unp_bypass: bool,
    /// A lookup that crosses it mounts something on it ([`crate::Node::automount`]).
    automount: bool,
}

/// Vnode recency as a generation, advanced by each reclaim pass
/// ([`next_generation`]): a lookup reads it, and writes its vnode only
/// when the vnode was last used in an older one. So lookups write no
/// shared line, and a vnode's line at most once a pass (FreeBSD batches
/// its LRU requeues per CPU, `vdbatch`, to the same end).
static GENERATION: AtomicU64 = AtomicU64::new(1);

fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

/// A reclaim pass begins: uses from now on count as newer than any
/// before.
pub(crate) fn next_generation() {
    GENERATION.fetch_add(1, Ordering::Relaxed);
}

impl core::fmt::Debug for Vnode {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "Vnode({:#x}:{} {:?})",
            self.mount.id, self.ino, self.kind
        )
    }
}

impl Vnode {
    pub(crate) fn new(mount: Arc<Mount>, ino: u64, ops: NodeOps) -> Self {
        let lower = ops.node().lower();
        let unp_bypass = ops.node().unp_bypass();
        let automount = ops.node().automount();
        Self {
            lower,
            unp_bypass,
            automount,
            kind: ops.kind(),
            fs: mount.id,
            mount,
            ino,
            state: SxLock::new(&VNODE, State::Live(ops)),
            uses: AtomicU32::new(0),
            mounted: PreemptLock::new(None),
            mounted_root: AtomicPtr::new(core::ptr::null_mut()),
            named: PreemptLock::new(None),
            cache_links: PreemptLock::new(crate::cache::Links::new()),
            lockf: crate::lockf::Lockf::new(),
            used: AtomicU64::new(generation()),
            dying: core::sync::atomic::AtomicBool::new(false),
            doomed: core::sync::atomic::AtomicBool::new(false),
            writecount: core::sync::atomic::AtomicI64::new(0),
            poll: sync::Once::new(),
            ranges: sync::Once::new(),
            size_hint: AtomicU64::new(0),
            inotify: PreemptLock::new(Vec::new()),
            inotify_flags: core::sync::atomic::AtomicU8::new(0),
        }
    }

    /// Its inotify flags ([`crate::inotify::WATCHED`], `PARENT`).
    pub(crate) fn inotify_flags(&self) -> u8 {
        self.inotify_flags.load(Ordering::Relaxed)
    }

    pub(crate) fn set_inotify(&self, flag: u8) {
        if self.inotify_flags() & flag != flag {
            self.inotify_flags.fetch_or(flag, Ordering::Relaxed);
        }
    }

    pub(crate) fn clear_inotify(&self, flag: u8) {
        if self.inotify_flags() & flag != 0 {
            self.inotify_flags.fetch_and(!flag, Ordering::Relaxed);
        }
    }

    pub(crate) fn inotify_watches(&self) -> &PreemptLock<Vec<Arc<crate::inotify::Watch>>> {
        &self.inotify
    }

    /// The size as last seen while watched ([`Vnode::watch_size`]).
    pub fn cached_size(&self) -> u64 {
        self.size_hint.load(Ordering::Relaxed)
    }

    /// Starts keeping [`Vnode::cached_size`]: a knote is attaching.
    pub fn watch_size(&self, s: &Sleepable) {
        if let Ok(size) = self.size(s) {
            self.size_hint.store(size, Ordering::Relaxed);
        }
    }

    /// Its size is now `size` (a truncation).
    pub fn size_changed(&self, size: u64) {
        self.size_hint.store(size, Ordering::Relaxed);
    }

    /// Whether anything polls or watches it.
    pub fn watched(&self) -> bool {
        self.poll.get().is_some_and(|n| n.is_armed())
    }

    /// Its range lock (`vn_rangelock_*`).
    pub fn ranges(&self) -> &crate::rangelock::RangeLock {
        loop {
            if let Some(r) = self.ranges.get() {
                return r;
            }
            let _ = self
                .ranges
                .set(alloc::boxed::Box::new(crate::rangelock::RangeLock::new()));
        }
    }

    /// Its pollers and knotes (`v_addpollinfo`).
    pub fn notify(&self) -> &event::Notify {
        loop {
            if let Some(n) = self.poll.get() {
                return n;
            }
            // Another caller may be setting it: then look again.
            let _ = self.poll.set(alloc::boxed::Box::new(event::Notify::new()));
        }
    }

    /// Tells its knotes of `hint`, a `NOTE_*` (`VFS_KNOTE_LOCKED`).
    pub fn knote(&self, hint: u32) {
        if let Some(n) = self.poll.get() {
            n.knote(u64::from(hint));
        }
    }

    /// Whether a lookup crossing it mounts something on it ([`crate::Node::automount`]).
    #[must_use]
    pub fn is_automount(&self) -> bool {
        self.automount
    }

    /// Whether the reclaimer is taking it (see `dying`).
    pub(crate) fn is_dying(&self) -> bool {
        self.dying.load(Ordering::SeqCst)
    }

    /// The vnode this one stacks on, if it is a layered file system's.
    #[must_use]
    pub fn lower(&self) -> Option<&Arc<Vnode>> {
        self.lower.as_ref()
    }

    /// The vnode at the bottom of the stack this one is in (itself, unless
    /// it is a layered file system's): the one whose FIFO an open shares.
    #[must_use]
    pub fn lowest(&self) -> &Vnode {
        let mut v = self;
        while let Some(l) = &v.lower {
            v = l;
        }
        v
    }

    /// The vnode a UNIX-domain socket bound at this one belongs to: the
    /// lowest, unless a layer keeps its own (`nounixbypass`).
    #[must_use]
    pub fn unp_vnode(&self) -> &Vnode {
        let mut v = self;
        while let Some(l) = v.lower.as_ref().filter(|_| v.unp_bypass) {
            v = l;
        }
        v
    }

    /// Counts an open file writing it: `ETXTBSY` while a program runs it.
    /// A layer's count is the vnode's below (`null_add_writecount`).
    pub fn add_writer(&self) -> Result<(), Errno> {
        if let Some(l) = &self.lower {
            return l.add_writer();
        }
        self.writecount
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n >= 0).then_some(n + 1)
            })
            .map(drop)
            .map_err(|_| Errno::ETXTBSY)
    }

    /// An open file writing it closed.
    pub fn drop_writer(&self) {
        if let Some(l) = &self.lower {
            return l.drop_writer();
        }
        self.writecount.fetch_sub(1, Ordering::AcqRel);
    }

    /// Counts a program running it: `ETXTBSY` while a file writes it
    /// (FreeBSD's `VOP_SET_TEXT`, which nullfs passes down).
    pub fn add_text(&self) -> Result<(), Errno> {
        if let Some(l) = &self.lower {
            return l.add_text();
        }
        self.writecount
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n <= 0).then_some(n - 1)
            })
            .map(drop)
            .map_err(|_| Errno::ETXTBSY)
    }

    /// A program running it ended or replaced itself.
    pub fn drop_text(&self) {
        if let Some(l) = &self.lower {
            return l.drop_text();
        }
        self.writecount.fetch_add(1, Ordering::AcqRel);
    }

    /// Whether a program runs it (FreeBSD's `VV_TEXT`).
    #[must_use]
    pub fn is_text(&self) -> bool {
        if let Some(l) = &self.lower {
            return l.is_text();
        }
        self.writecount.load(Ordering::Acquire) < 0
    }

    pub(crate) fn set_dying(&self, dying: bool) {
        self.dying.store(dying, Ordering::SeqCst);
    }

    /// Records a use, for the reclaimer's order.
    pub fn touch(&self) {
        let g = generation();
        if self.used.load(Ordering::Relaxed) != g {
            self.used.store(g, Ordering::Relaxed);
        }
    }

    /// When it was last used.
    #[must_use]
    pub fn last_used(&self) -> u64 {
        self.used.load(Ordering::Relaxed)
    }

    /// The advisory locks on this file: a layer's are the file's below
    /// (`null_advlock`).
    #[must_use]
    pub fn lockf(&self) -> &crate::lockf::Lockf {
        match &self.lower {
            Some(l) => l.lockf(),
            None => &self.lockf,
        }
    }

    #[must_use]
    #[inline]
    pub const fn ino(&self) -> u64 {
        self.ino
    }

    #[must_use]
    #[inline]
    pub const fn kind(&self) -> Kind {
        self.kind
    }

    #[must_use]
    pub const fn is_dir(&self) -> bool {
        matches!(self.kind, Kind::Directory)
    }

    #[must_use]
    #[inline]
    pub fn mount(&self) -> &Arc<Mount> {
        &self.mount
    }

    #[must_use]
    #[inline]
    pub fn id(&self) -> NodeId {
        NodeId {
            fs: self.fs,
            ino: self.ino,
        }
    }

    /// Publishes (or with `None`, withdraws) the root vnode of the file
    /// system mounted here, for lockless lookups. A withdrawn root may go
    /// only after [`crate::cache::synchronize`].
    pub(crate) fn set_mounted_root(&self, root: Option<&Arc<Vnode>>) {
        let p = root.map_or(core::ptr::null_mut(), |r| Arc::as_ptr(r).cast_mut());
        self.mounted_root.store(p, Ordering::Release);
    }

    /// Whether this is its file system's root.
    #[must_use]
    pub fn is_mount_root(&self) -> bool {
        self.ino == self.mount.fs().root()
    }

    /// Use references held.
    #[must_use]
    pub fn uses(&self) -> u32 {
        self.uses.load(Ordering::Relaxed)
    }

    /// Shared access to the node.
    pub fn read(&self, s: &Sleepable) -> ReadGuard<'_, State> {
        self.state.read(s)
    }

    /// Exclusive access to the node.
    pub fn write(&self, s: &Sleepable) -> WriteGuard<'_, State> {
        self.state.write(s)
    }

    /// Shared access if it needs no wait.
    pub fn try_read(&self) -> Option<ReadGuard<'_, State>> {
        self.state.try_read()
    }

    /// Exclusive access if nobody holds the lock now.
    pub fn try_write(&self) -> Option<WriteGuard<'_, State>> {
        self.state.try_write()
    }

    /// Whether the running thread holds the lock exclusively (FreeBSD's
    /// `VOP_ISLOCKED(vp) == LK_EXCLUSIVE`).
    #[must_use]
    pub fn is_write_mine(&self) -> bool {
        self.state.is_write_mine()
    }

    /// After an unlink: with no use left, the file goes now.
    pub(crate) fn release_if_unlinked(self: &Arc<Self>, s: &Sleepable) {
        if self.uses() == 0 {
            self.inactive(s);
        }
    }

    /// What an operation on it came to, for a file system that learns from an answer that the
    /// file is no more ([`crate::Node::unlinked`]): with no use left it goes at once.
    pub fn checked<T>(self: &Arc<Self>, s: &Sleepable, r: Result<T, Errno>) -> Result<T, Errno> {
        if matches!(r, Err(Errno::ENOENT)) && self.mount.tracks_opens() {
            self.release_if_unlinked(s);
        }
        r
    }

    /// A use reference: the file is in use (FreeBSD's `vref`).
    #[must_use]
    pub fn use_ref(self: &Arc<Self>) -> VnodeUse {
        self.uses.fetch_add(1, Ordering::Relaxed);
        VnodeUse(Arc::clone(self))
    }

    /// [`Self::use_ref`] that takes the caller's reference for the use
    /// (as the reference `namei` returns becomes the open file's
    /// `f_vnode`): no second count taken and the first given back.
    #[must_use]
    #[inline]
    pub fn into_use(self: Arc<Self>) -> VnodeUse {
        self.uses.fetch_add(1, Ordering::Relaxed);
        VnodeUse(self)
    }

    /// The file system mounted here.
    #[must_use]
    pub fn mounted(&self) -> Option<Arc<Mount>> {
        self.mounted.lock().clone()
    }

    pub(crate) fn set_mounted(&self, m: Option<Arc<Mount>>) {
        *self.mounted.lock() = m;
    }

    /// The parent and name recorded for this directory.
    #[must_use]
    pub fn named(&self) -> Option<(Arc<Vnode>, Vec<u8>)> {
        let n = self.named.lock();
        let (p, name) = n.as_ref()?;
        let p = p.upgrade().filter(|p| !p.is_dying())?;
        Some((p, name.to_vec()))
    }

    pub(crate) fn set_named(&self, parent: &Arc<Vnode>, name: &[u8]) {
        *self.named.lock() = Some((Arc::downgrade(parent), name.into()));
        // Named in a watched directory: its events look for the watch
        // (`cache_enter_time` setting `VIRF_INOTIFY_PARENT`).
        if crate::inotify::watched(parent) {
            self.set_inotify(crate::inotify::PARENT);
        }
    }

    pub(crate) fn clear_named(&self) {
        *self.named.lock() = None;
    }

    pub fn attr(&self, s: &Sleepable) -> Result<Attr, Errno> {
        self.read(s).live()?.node().getattr(s)
    }

    /// Its own answer to `pathconf` of `name`, if its file system has one per file
    /// ([`crate::node::Node::pathconf`]).
    pub fn pathconf(&self, s: &Sleepable, name: u32) -> Result<Option<i64>, Errno> {
        self.read(s).live()?.node().pathconf(s, name).transpose()
    }

    /// What an access check reads of it.
    /// [`attr`](Self::attr) as far as known without asking anybody ([`crate::Node::attr`]).
    pub fn known_attr(&self, s: &Sleepable) -> Result<Attr, Errno> {
        Ok(self.read(s).live()?.node().attr(s))
    }

    pub fn perm(&self, s: &Sleepable) -> Result<crate::node::Perm, Errno> {
        self.read(s).live()?.node().getperm(s)
    }

    /// `struct stat` (FreeBSD's `vn_stat`).
    pub fn stat(&self, s: &Sleepable) -> Result<Stat, Errno> {
        // The node's attributes made in place, not through a result.
        let a = self.read(s).live()?.node().getattr(s)?;
        let mut st = self.stat_of(&a);
        // A file system's root says it is a mount point (15.2's
        // `kern_statat` and `vn_statfile`, for `VV_ROOT`).
        if self.is_mount_root() {
            st.st_bsdflags |= abi::stat::SFBSD_MNTPOINT.cast_signed();
        }
        Ok(st)
    }

    /// `struct stat` from attributes already read.
    #[must_use]
    pub fn stat_of(&self, a: &Attr) -> Stat {
        let blksize = if a.blksize == 0 {
            self.mount.info().io_size
        } else {
            a.blksize
        };
        Stat {
            st_dev: self.mount.dev(),
            st_ino: if a.fileid != 0 { a.fileid } else { self.ino },
            st_nlink: a.nlink,
            st_mode: a.kind.unwrap_or(self.kind).ifmt() | (a.mode & 0o7777),
            st_uid: a.uid,
            st_gid: a.gid,
            st_rdev: a.rdev,
            st_atim: a.atime,
            st_mtim: a.mtime,
            st_ctim: a.ctime,
            st_birthtim: a.birthtime,
            st_size: i64::try_from(a.size).unwrap_or(i64::MAX),
            st_blocks: i64::try_from(a.bytes.div_ceil(512)).unwrap_or(i64::MAX),
            st_blksize: i32::try_from(blksize).unwrap_or(i32::MAX),
            st_flags: a.flags,
            st_gen: a.generation,
            ..Stat::default()
        }
    }

    /// The size `stat` reports.
    pub fn size(&self, s: &Sleepable) -> Result<u64, Errno> {
        Ok(self.attr(s)?.size)
    }

    /// Reads a regular file at `offset`.
    pub fn read_at(&self, s: &Sleepable, offset: u64, uio: &mut dyn Uio) -> Result<usize, Errno> {
        self.read_with(s, offset, uio, crate::IoFlags::default())
    }

    /// [`read_at`](Self::read_at) as a file's `read` makes it (`VOP_READ`), with FreeBSD's I/O
    /// flags.
    pub fn read_with(
        &self,
        s: &Sleepable,
        offset: u64,
        uio: &mut dyn Uio,
        io: crate::IoFlags,
    ) -> Result<usize, Errno> {
        if self.mount.no_fault_io() {
            return io_fault(s, offset, uio, true, |at, u| self.read_once(s, at, u, io));
        }
        self.read_once(s, offset, uio, io)
    }

    fn read_once(
        &self,
        s: &Sleepable,
        offset: u64,
        uio: &mut dyn Uio,
        io: crate::IoFlags,
    ) -> Result<usize, Errno> {
        let n = match self.read(s).live_io_shared()? {
            NodeOps::Regular(f) => f.read_with(s, offset, uio, io),
            NodeOps::Directory(_) => Err(Errno::EISDIR),
            _ => Err(Errno::EINVAL),
        }?;
        // `vop_read_post`.
        self.knote(abi::event::NOTE_READ);
        crate::inotify::event(self, abi::inotify::IN_ACCESS);
        Ok(n)
    }

    /// Writes a regular file at `offset`.
    pub fn write_at(&self, s: &Sleepable, offset: u64, uio: &mut dyn Uio) -> Result<usize, Errno> {
        self.write_with(s, None, offset, uio, crate::IoFlags::default())
    }

    /// [`write_at`](Self::write_at) as a file's `write` makes it (`VOP_WRITE`): the writer's
    /// credential and FreeBSD's I/O flags reach the file system.
    pub fn write_with(
        &self,
        s: &Sleepable,
        cred: Option<&crate::Cred>,
        offset: u64,
        uio: &mut dyn Uio,
        io: crate::IoFlags,
    ) -> Result<usize, Errno> {
        if self.mount.no_fault_io() {
            return io_fault(s, offset, uio, false, |at, u| {
                self.write_once(s, cred, at, u, io)
            });
        }
        self.write_once(s, cred, offset, uio, io)
    }

    fn write_once(
        &self,
        s: &Sleepable,
        cred: Option<&crate::Cred>,
        offset: u64,
        uio: &mut dyn Uio,
        io: crate::IoFlags,
    ) -> Result<usize, Errno> {
        if self.mount.read_only() {
            return Err(Errno::EROFS);
        }
        let watched = self.watched();
        let mut st = self.write(s);
        let before = if watched {
            st.live_io()?.node().attr(s).size
        } else {
            0
        };
        let n = match st.live_io()? {
            NodeOps::Regular(f) => f.write_with(s, cred, offset, uio, io),
            NodeOps::Directory(_) => Err(Errno::EISDIR),
            _ => Err(Errno::EINVAL),
        }?;
        drop(st);
        // FreeBSD's file systems note a write that moved something
        // (`ffs_write`'s `VN_KNOTE`).
        if watched && n > 0 {
            let end = offset.saturating_add(n as u64);
            let mut hint = abi::event::NOTE_WRITE;
            if end > before {
                hint |= abi::event::NOTE_EXTEND;
            }
            self.size_hint.fetch_max(end, Ordering::Relaxed);
            self.knote(hint);
        }
        // `vop_write_post`.
        crate::inotify::event(self, abi::inotify::IN_MODIFY);
        Ok(n)
    }

    /// Makes the part of `len` bytes at `offset` that is within the file read as zeros;
    /// the file keeps its size (`vn_deallocate`). A file system that can gives the space
    /// back; on the others zeros are written over what is not already a hole
    /// (`vop_stddeallocate`). Returns where it ended: the range's end, or the file's.
    pub fn deallocate(&self, s: &Sleepable, offset: u64, len: u64) -> Result<u64, Errno> {
        /// `vp_zerofill` writes at most this much at once (`ZERO_REGION_SIZE`).
        const PIECE: u64 = 65536;
        if self.mount.read_only() {
            return Err(Errno::EROFS);
        }
        if let Some(r) = self.mount.fs().punch(s, self, offset, len) {
            r?;
            self.knote(abi::event::NOTE_WRITE);
            crate::inotify::event(self, abi::inotify::IN_MODIFY);
            // An offset past the file's end comes back to it (`fuse_vnop_deallocate`).
            return Ok(self.size(s)?.min(offset.saturating_add(len)));
        }
        let size = self.size(s)?;
        let end = size.min(offset.saturating_add(len));
        if end <= offset {
            return Ok(offset);
        }
        let given = match self.write(s).live_mut()? {
            NodeOps::Regular(f) => f.deallocate(s, offset, end),
            NodeOps::Directory(_) => Err(Errno::EISDIR),
            _ => Err(Errno::EINVAL),
        };
        match given {
            Ok(()) => {
                if self.watched() {
                    self.knote(abi::event::NOTE_WRITE);
                }
                crate::inotify::event(self, abi::inotify::IN_MODIFY);
                return Ok(end);
            }
            Err(Errno::EOPNOTSUPP) => {}
            Err(e) => return Err(e),
        }
        let most = usize::try_from((end - offset).min(PIECE)).map_err(|_| Errno::EINVAL)?;
        let mut zeros = Vec::new();
        zeros.try_reserve_exact(most).map_err(|_| Errno::ENOMEM)?;
        zeros.resize(most, 0u8);
        let mut at = offset;
        // FreeBSD asks for the blocks here (`vn_bmap_seekhole_locked`), and a remote file
        // system has none to tell of.
        let remote = self.mount.fs().is_remote();
        while at < end {
            // The data from here on, up to the next hole: all of it on a file system that
            // does not say where its holes are.
            let data = match self.seek_extent_if(s, !remote, at, true) {
                Ok(d) => d.unwrap_or(at),
                Err(Errno::ENXIO) => break,
                Err(e) => return Err(e),
            };
            let stop = self
                .seek_extent_if(s, !remote, data, false)?
                .map_or(end, |h| h.min(end));
            at = data;
            while at < stop {
                let n = usize::try_from(stop - at).map_or(most, |n| n.min(most));
                let mut w = crate::WriteBuf::new(&zeros[..n]);
                let done = self.write_at(s, at, &mut w)?;
                if done == 0 {
                    return Err(Errno::EIO);
                }
                at += u64::try_from(done).map_err(|_| Errno::EIO)?;
            }
        }
        Ok(end)
    }

    /// The contents of a memory-resident regular file. Not a module's file system's: the kernel
    /// keeps the contents' pager for good, and the module may go.
    pub fn resident(&self, s: &Sleepable) -> Option<&'static [u8]> {
        if self.mount.from_module() {
            return None;
        }
        match self.read(s).live().ok()? {
            NodeOps::Regular(f) => f.resident(s),
            _ => None,
        }
    }

    /// The VM object holding a regular file's pages, if its file system
    /// keeps one.
    pub fn object(&self, s: &Sleepable) -> Option<Arc<vm::object::Object>> {
        match self.read(s).live().ok()? {
            NodeOps::Regular(f) => f.object(s),
            _ => None,
        }
    }

    /// [`Node::seek_extent`], the file's dirty pages written first: what
    /// was stored through a mapping has no block until then
    /// (`vn_bmap_seekhole_locked`'s `vnode_pager_clean_sync`).
    pub fn seek_extent(
        &self,
        s: &Sleepable,
        offset: u64,
        data: bool,
    ) -> Result<Option<u64>, Errno> {
        if let Some(o) = self.object(s) {
            o.sync_waiting(s, 0, u64::MAX).map_err(|_| Errno::EIO)?;
        }
        let st = self.read(s);
        st.live()?.node().seek_extent(s, offset, data)
    }

    /// [`seek_extent`](Self::seek_extent), or `None` without asking.
    fn seek_extent_if(
        &self,
        s: &Sleepable,
        ask: bool,
        offset: u64,
        data: bool,
    ) -> Result<Option<u64>, Errno> {
        if ask {
            self.seek_extent(s, offset, data)
        } else {
            Ok(None)
        }
    }

    /// Writes a file's dirty pages, then its metadata (`fsync`).
    pub fn fsync(&self, s: &Sleepable) -> Result<(), Errno> {
        self.sync_with(s, |n| n.fsync(s))
    }

    /// Writes a file's dirty pages, and the metadata they need (`fdatasync`).
    pub fn fdatasync(&self, s: &Sleepable) -> Result<(), Errno> {
        self.sync_with(s, |n| n.fdatasync(s))
    }

    fn sync_with(
        &self,
        s: &Sleepable,
        sync: impl FnOnce(&mut dyn crate::Node) -> Result<(), Errno>,
    ) -> Result<(), Errno> {
        // The pages go with the vnode unlocked: a pager may lock it.
        if let Some(o) = self.object(s) {
            o.sync_waiting(s, 0, u64::MAX).map_err(|_| Errno::EIO)?;
        }
        if self.mount().read_only() {
            return Ok(());
        }
        let mut st = self.write(s);
        // A dead vnode's `fsync` is `VOP_NULL`'s: nothing to write, no error.
        match &mut *st {
            State::Live(n) => sync(n.node_mut()),
            State::Doomed => Ok(()),
        }
    }

    /// A symbolic link's target, or what a node that answers
    /// `readlink(2)` reads ([`crate::Node::read_link`]).
    pub fn readlink(&self, s: &Sleepable) -> Result<Vec<u8>, Errno> {
        if let Some(r) = self.mount.fs().readlink_unlocked(s, self) {
            return r;
        }
        match self.read(s).live()? {
            NodeOps::Symlink(l) => l.target(s),
            other => other.node().read_link(s),
        }
    }

    /// The device behind a devfs node.
    pub fn device(&self, s: &Sleepable) -> Result<Device, Errno> {
        match self.read(s).live()? {
            NodeOps::Device(d) => d.device(s),
            // A device node outside devfs (FreeBSD: `ENXIO`).
            NodeOps::Other(Kind::CharDevice | Kind::BlockDevice, _) => Err(Errno::ENXIO),
            _ => Err(Errno::ENODEV),
        }
    }

    /// Calls `f` with a directory's entries from cookie `from` on.
    pub fn readdir(
        &self,
        s: &Sleepable,
        from: u64,
        f: &mut dyn FnMut(DirEntry<'_>) -> bool,
    ) -> Result<(), Errno> {
        self.readdir_within(s, from, None, f)
    }

    /// [`Self::readdir`] for a reader with `room` bytes, if it has a limit.
    pub fn readdir_within(
        &self,
        s: &Sleepable,
        from: u64,
        room: Option<usize>,
        f: &mut dyn FnMut(DirEntry<'_>) -> bool,
    ) -> Result<(), Errno> {
        if let Some(r) = self.mount.fs().readdir_unlocked(s, self, from, f) {
            return r;
        }
        match (self.read(s).live()?, room) {
            (NodeOps::Directory(d), Some(room)) => d.readdir_within(s, from, room, f),
            (NodeOps::Directory(d), None) => d.readdir(s, from, f),
            _ => Err(Errno::ENOTDIR),
        }
    }

    /// Reclaims the vnode: the node goes back to its file system, the
    /// vnode leaves its mount's table and the name cache, and holders of
    /// references find it doomed (FreeBSD's `vgone`).
    pub fn reclaim(self: &Arc<Self>, s: &Sleepable) {
        // Its watches end (`vop_reclaim_post`'s `INOTIFY_REVOKE`).
        crate::inotify::revoke(self);
        crate::cache::purge(self);
        self.mount.going(self);
        let ops = {
            let mut st = self.write(s);
            self.doomed.store(true, Ordering::Release);
            core::mem::replace(&mut *st, State::Doomed)
        };
        if let State::Live(ops) = ops {
            ops.reclaim(s);
        }
        self.mount.forget(self);
    }

    /// [`Self::reclaim`] for a caller that holds other vnodes' locks: `false`, and nothing done,
    /// if somebody holds this one's, who may be waiting for one of those.
    #[must_use]
    pub fn try_reclaim(self: &Arc<Self>, s: &Sleepable) -> bool {
        let Some(mut st) = self.try_write() else {
            return false;
        };
        self.mount.going(self);
        self.doomed.store(true, Ordering::Release);
        let ops = core::mem::replace(&mut *st, State::Doomed);
        drop(st);
        crate::inotify::revoke(self);
        crate::cache::purge(self);
        if let State::Live(ops) = ops {
            ops.reclaim(s);
        }
        self.mount.forget(self);
        true
    }

    /// Whether it was doomed.
    pub fn is_doomed(&self, s: &Sleepable) -> bool {
        matches!(*self.read(s), State::Doomed)
    }

    /// Whether it was doomed, without taking its lock: a device's open
    /// files ask before each call, and a revoked one's fail
    /// (`devfs_fp_check`).
    pub fn gone(&self) -> bool {
        self.doomed.load(Ordering::Acquire)
    }

    /// The last use went (FreeBSD's `vinactive`): the file system frees an
    /// unlinked file, and an unlinked vnode is reclaimed at once, since no
    /// name can find it again.
    fn inactive(self: &Arc<Self>, s: &Sleepable) {
        // An unlink racing this sees no use left and comes here itself.
        if !self
            .read(s)
            .live()
            .is_ok_and(|ops| ops.node().need_inactive(s))
        {
            return;
        }
        let (unlinked, recycle) = {
            let mut st = self.write(s);
            let Ok(ops) = st.live_mut() else {
                return;
            };
            let node = ops.node_mut();
            node.inactive(s);
            (node.unlinked(s), node.recycle_when_unused())
        };
        // A use taken meanwhile keeps it. A mount's root stays until the
        // unmount, as in `reclaim_if_idle_held`: the vnode it covers
        // names it (`mounted_root`) for lookups that hold no reference,
        // and a nullfs root's lower directory can be removed under the
        // mount (FreeBSD's mount holds its root: `mnt_rootvnode`, and
        // nullfs's own reference from `nullfs_mount`).
        if unlinked && self.uses() == 0 && !self.is_mount_root() {
            self.reclaim(s);
        } else if recycle && self.uses() == 0 {
            // Unless someone else holds it now (`vrecycle`'s check).
            self.mount.reclaim_if_idle_held(s, self);
        }
    }
}

/// What a lockless lookup reads of a vnode it holds no reference to.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Peek {
    pub(crate) id: NodeId,
    pub(crate) kind: Kind,
    pub(crate) dying: bool,
    /// A lookup that crosses it mounts something on it.
    pub(crate) automount: bool,
    /// The root of what is mounted here.
    pub(crate) mounted_root: *const Vnode,
}

impl Peek {
    /// Reads `v`'s fields that never change, and its atomics.
    ///
    /// # Safety
    ///
    /// `v`'s allocation must stay for the call: a weak reference (a
    /// name-cache entry's, within an epoch section) is enough. Its value
    /// may already be dropped: only plain fields and atomics, which a drop
    /// leaves as they were, are read, through the pointer.
    #[allow(unsafe_code)]
    pub(crate) unsafe fn of(v: *const Vnode) -> Self {
        // SAFETY: the allocation stays (the caller's contract); the fields
        // read are `Copy` or atomic, set at creation, and no reference to
        // the whole (possibly dropped) value is made.
        unsafe {
            Self {
                id: NodeId {
                    fs: core::ptr::addr_of!((*v).fs).read(),
                    ino: core::ptr::addr_of!((*v).ino).read(),
                },
                kind: core::ptr::addr_of!((*v).kind).read(),
                dying: (*core::ptr::addr_of!((*v).dying)).load(Ordering::Acquire),
                automount: core::ptr::addr_of!((*v).automount).read(),
                mounted_root: (*core::ptr::addr_of!((*v).mounted_root))
                    .load(Ordering::Acquire)
                    .cast_const(),
            }
        }
    }
}

/// A use reference (FreeBSD's `v_usecount`): held by open files, working
/// and root directories, and mappings. The last one going runs the file
/// system's `inactive`.
#[derive(Debug)]
pub struct VnodeUse(Arc<Vnode>);

impl VnodeUse {
    #[must_use]
    #[inline]
    pub fn vnode(&self) -> &Arc<Vnode> {
        &self.0
    }
}

impl core::ops::Deref for VnodeUse {
    type Target = Arc<Vnode>;
    fn deref(&self) -> &Arc<Vnode> {
        &self.0
    }
}

impl Clone for VnodeUse {
    fn clone(&self) -> Self {
        self.0.use_ref()
    }
}

impl VnodeUse {
    /// What dropping it does besides letting its vnode reference go: the use
    /// counted out, and the last one's `inactive` run. A module's drop glue
    /// reaches this through the kernel's stand-in for [`Drop::drop`], then drops
    /// the reference itself.
    ///
    /// # Safety
    /// Called once, as the use goes, and the use is not dropped again
    /// otherwise than by letting its one field go.
    #[allow(unsafe_code)]
    #[inline(never)]
    pub unsafe fn release(&mut self) {
        if self.0.uses.fetch_sub(1, Ordering::AcqRel) == 1 {
            // SAFETY: this relies on a rule the types do not enforce: a use
            // reference is dropped only in thread context where the caller
            // could sleep (closing a file, changing directory, exiting),
            // never under a spin lock or inside an epoch section. One
            // dropped there would sleep there.
            let s = unsafe { Sleepable::assume() };
            self.0.inactive(&s);
        }
    }
}

impl Drop for VnodeUse {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: once, as the use goes; its field is dropped after.
        unsafe { self.release() };
    }
}

/// FreeBSD's `vn_io_fault1` for a file system that asks for it (`FileSystem::no_fault_io`):
/// `once` runs with copies that do not fault. A read tries the whole transfer so first; where
/// it stops, what moved stands. Then, as a write does from the start, it goes a piece at a
/// time, at most `io_hold_cnt` pages of one buffer, each piece's pages brought in first with
/// no file system lock held. A piece whose page cannot be had fails the transfer with `EFAULT`
/// and none of it moves, as FreeBSD's holding fails before its piece: a write that fails so
/// leaves the pieces before it written, and none of its own (FreeBSD's first try at a write is
/// put back, `IO_UNIT`). An error after some moved is the error (`dofilewrite` keeps the count
/// only for an interruption, which these copies do not make).
fn io_fault(
    s: &Sleepable,
    offset: u64,
    uio: &mut dyn Uio,
    read: bool,
    mut once: impl FnMut(u64, &mut dyn Uio) -> Result<usize, Errno>,
) -> Result<usize, Errno> {
    /// `io_hold_cnt`, in bytes.
    #[allow(clippy::cast_possible_truncation)] // a page's size fits
    const PIECE: usize = 16 * vm::PAGE_SIZE as usize;
    /// Pieces in a row that moved nothing although their pages were brought in: past a few, the
    /// pages keep going before the copy reaches them, and the transfer fails as a fault.
    const IDLE: u32 = 16;
    uio.set_no_fault(true);
    let mut done = 0usize;
    let r = (|| {
        if read {
            let before = uio.resid();
            let r = once(offset, uio);
            done = before - uio.resid();
            if !uio.stopped() || matches!(r, Err(e) if e != Errno::EFAULT) {
                return r.map(|_| done);
            }
        }
        let mut idle = 0;
        while uio.resid() > 0 {
            let len = uio.prefault(s, read, PIECE)?;
            let before = uio.resid();
            let r = once(
                offset + done as u64,
                &mut crate::Limited {
                    uio,
                    left: len,
                    marked: len,
                },
            );
            let moved = before - uio.resid();
            done += moved;
            let stopped = uio.stopped();
            match r {
                Err(e) if e != Errno::EFAULT || !stopped => return Err(e),
                // Short, not for a page: the end of the file, or the file system's own stop.
                Ok(_) if !stopped && moved < len => break,
                _ => {}
            }
            idle = if moved > 0 { 0 } else { idle + 1 };
            if idle > IDLE {
                return Err(Errno::EFAULT);
            }
        }
        Ok(done)
    })();
    uio.set_no_fault(false);
    r
}
