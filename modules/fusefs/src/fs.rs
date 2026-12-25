// SPDX-License-Identifier: BSD-2-Clause
//! A mounted file system: which files the kernel has of it, and how a name becomes one.
//!
//! Behavior reference: sys/fs/fuse/fuse_vfsops.c, fuse_node.c, and `fuse_vnop_lookup` of
//! fuse_vnops.c, release/15.2.0.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;

use abi::errno::Errno;
use abi::mount::Fid;
use fusefs_engine::agree::{self, BLOCK, CacheMode};
use fusefs_engine::names::{Named, Names};
use fusefs_engine::node::Entry;
use fusefs_engine::wire::{Fields, Op, ROOT_ID, Request, Statfs};
use sched::Sleepable;
use security::Priv;
use sync::PreemptLock;
use vfs::lockf::Lock;
use vfs::node::{Kind, NodeOps};
use vfs::ops::VEXEC;
use vfs::{Advlock, Carried, Cred, FileSystem, FsStats, Mount, Rename, Vnode};

use crate::file::{Directory, File, Other, Regular, Symlink};
use crate::kernel;
use crate::session::{Failure, Session, Warning};

/// A file, with its vnode.
type Found = (Arc<Vnode>, Arc<File>);

/// What a mount's files share.
pub(crate) struct Shared {
    pub(crate) session: Arc<Session>,
    /// The files that have vnodes.
    files: PreemptLock<BTreeMap<u64, Arc<File>>>,
    pub(crate) names: PreemptLock<Names>,
    /// Files whose vnodes are being made, how many threads each: what [`FileSystem::load`] needs
    /// of a lookup's answer, as it asks nobody itself.
    arrivals: PreemptLock<BTreeMap<u64, (usize, Kind)>>,
}

impl Shared {
    pub(crate) fn file(&self, node: u64) -> Option<Arc<File>> {
        self.files.lock().get(&node).map(Arc::clone)
    }

    fn all(&self) -> Vec<Arc<File>> {
        self.files.lock().values().map(Arc::clone).collect()
    }

    /// `f`'s vnode went: nothing finds it any more.
    pub(crate) fn gone(&self, f: &Arc<File>) {
        {
            let mut files = self.files.lock();
            if files.get(&f.id).is_some_and(|x| Arc::ptr_eq(x, f)) {
                files.remove(&f.id);
            }
        }
        self.names.lock().forget(f.id);
    }

    /// A directory whose vnode went while one below it stayed is to be loaded again.
    pub(crate) fn expect_directory(&self, node: u64) {
        if self.file(node).is_none() {
            let mut a = self.arrivals.lock();
            a.entry(node).or_insert((0, Kind::Directory));
        }
    }

    /// The daemon may forget `times` lookups of `node`.
    pub(crate) fn forget(&self, node: u64, times: u64) {
        let who = kernel::who(&kernel::cred());
        if let Ok(r) = Request::new(Op::Forget, node, who, 8) {
            self.session.tell(r.u64(times));
        }
    }

    /// The file `e`, the daemon's answer to a lookup made at `asked` or to a creation, whose
    /// directory and name are `at`, unless it was asked for by its number (`fuse_vnode_get`).
    pub(crate) fn arrive(
        &self,
        s: &Sleepable,
        at: Option<(&File, &[u8])>,
        e: &Entry,
        asked: Option<u64>,
    ) -> Result<Found, Errno> {
        if at.is_some_and(|(dir, _)| dir.id == e.node) {
            self.session.warn(Warning::IllegalInode);
            // That lookup counts too, though nothing is found by it.
            self.forget(e.node, 1);
            return Err(Errno::EIO);
        }
        let export = self.exports();
        if e.node != e.attr.ino && export {
            self.session.warn(Warning::InodeMismatch);
        }
        let kind = kind_of(e.attr.format()).ok_or(Errno::EINVAL)?;
        let mount = self.session.mount().ok_or(Errno::ENXIO)?;
        if let Some(old) = self.file(e.node)
            && old.kind != kind
        {
            // Another file has the number now. The root's is the root's for good.
            if e.node == ROOT_ID {
                return Err(Errno::EIO);
            }
            old.disappear();
            // The directory may be locked, and the daemon chooses which file this is: waiting
            // for its lock could be waiting for a thread that waits for the directory's.
            if let Some(v) = mount.cached(e.node)
                && !v.try_reclaim(s)
            {
                self.forget(e.node, 1);
                return Err(Errno::ESTALE);
            }
        }
        {
            let mut a = self.arrivals.lock();
            let here = a.entry(e.node).or_insert((0, kind));
            *here = (here.0 + 1, kind);
        }
        let got = mount.vget(s, e.node);
        {
            let mut a = self.arrivals.lock();
            if let Some(here) = a.get_mut(&e.node) {
                here.0 = here.0.saturating_sub(1);
                if here.0 == 0 {
                    a.remove(&e.node);
                }
            }
        }
        let found = got.and_then(|v| Ok((v, self.file(e.node).ok_or(Errno::ENOENT)?)));
        let (v, f) = match found {
            Ok(x) => x,
            Err(err) => {
                self.forget(e.node, 1);
                return Err(err);
            }
        };
        let now = sched::now_ns();
        let until = asked.map(|_| e.valid.after(now));
        let found_at = at.filter(|(_, name)| *name != b"..");
        f.arrived(found_at.map(|(d, n)| (d.id, n)), e.generation, until);
        if asked.is_none_or(|t| f.changed_before(t)) {
            f.take_attr(e.attr, e.attr_valid, false);
            f.settled(s);
        }
        let Some((dir, name)) = at else {
            return Ok((v, f));
        };
        let mut names = self.names.lock();
        // A name just made is not taken for known: whoever comes next looks for it.
        if e.valid.is_zero() || asked.is_none() {
            names.remove_name(dir.id, name);
        } else {
            let until = e.valid.after(now);
            names.put(dir.id, name, Named::Node(e.node), until);
            if export && kind == Kind::Directory && name != b".." {
                names.put(e.node, b"..", Named::Node(dir.id), until);
            }
        }
        drop(names);
        Ok((v, f))
    }

    /// Asks the daemon what `name` in `dir` is; `None` if there is nothing.
    pub(crate) fn ask_name(
        &self,
        s: &Sleepable,
        dir: &File,
        name: &[u8],
        cred: &Cred,
    ) -> Result<Option<Found>, Errno> {
        let asked = sched::now_ns();
        let r = dir.request(Op::Lookup, cred, name.len() + 1)?.name(name);
        let body = match self.session.ask(s, r) {
            Ok(b) => b,
            Err(Failure::Daemon(Errno::ENOENT)) => return Ok(None),
            Err(f) => return Err(f.into()),
        };
        let (e, _) = Entry::parse(&body, self.session.version());
        if e.node == 0 {
            if !e.valid.is_zero() {
                let until = e.valid.after(sched::now_ns());
                self.names.lock().put(dir.id, name, Named::Absent, until);
            }
            return Ok(None);
        }
        self.arrive(s, Some((dir, name)), &e, Some(asked)).map(Some)
    }

    /// The file `node`, by its number alone (`fuse_vfsop_vget`): the one known, while the
    /// daemon's answer about it is good, or what the daemon says `.` in it is.
    fn by_number(&self, s: &Sleepable, m: &Mount, node: u64) -> Result<Found, Errno> {
        if let Some(f) = self.file(node) {
            if f.is_found(sched::now_ns())
                && let Some(v) = m.cached(node)
            {
                return Ok((v, f));
            }
            self.names.lock().forget(node);
        }
        let asked = sched::now_ns();
        let who = kernel::who(&kernel::cred());
        let r = Request::new(Op::Lookup, node, who, 2)?.name(b".");
        let body = self.session.ask(s, r)?;
        let (e, _) = Entry::parse(&body, self.session.version());
        if e.node == 0 {
            return Err(Errno::ENOENT);
        }
        if e.node != node {
            self.session.warn(Warning::DotLookup);
            self.forget(e.node, 1);
            return Err(Errno::EIO);
        }
        self.arrive(s, None, &e, Some(asked))
    }

    /// Whether files can be found by their numbers (`FUSE_EXPORT_SUPPORT`).
    fn exports(&self) -> bool {
        self.session.agreed().is_some_and(|a| a.lookup_dot)
    }
}

/// The kind a mode's format says (`IFTOVT`).
pub(crate) fn kind_of(format: u32) -> Option<Kind> {
    use Kind::*;
    [
        Regular,
        Directory,
        Symlink,
        CharDevice,
        BlockDevice,
        Fifo,
        Socket,
    ]
    .into_iter()
    .find(|k| u32::from(k.ifmt()) == format)
}

pub(crate) struct Fuse {
    pub(crate) shared: Arc<Shared>,
    subtype: Option<Vec<u8>>,
    /// Who mounted it.
    mounter: Arc<Cred>,
}

impl Fuse {
    pub(crate) fn new(session: Arc<Session>, subtype: Option<Vec<u8>>, mounter: Arc<Cred>) -> Self {
        Self {
            shared: Arc::new(Shared {
                session,
                files: PreemptLock::new(BTreeMap::new()),
                names: PreemptLock::new(Names::new()),
                arrivals: PreemptLock::new(BTreeMap::new()),
            }),
            subtype,
            mounter,
        }
    }

    pub(crate) fn session(&self) -> &Session {
        &self.shared.session
    }
}

/// What a file system says whose daemon cannot be asked (`fuse_vfsop_statfs`): enough for
/// `df` and `umount` to go on.
const UNKNOWN: FsStats = FsStats {
    bsize: 512,
    iosize: BLOCK as u64,
    blocks: 0,
    bfree: 0,
    bavail: 0,
    files: 0,
    ffree: 0,
    type_num: None,
    flags_mask: None,
    namemax: Some(0),
};

impl FileSystem for Fuse {
    fn root(&self) -> u64 {
        ROOT_ID
    }

    fn load(&self, _s: &Sleepable, ino: u64) -> Result<NodeOps, Errno> {
        let kind = if ino == ROOT_ID {
            Kind::Directory
        } else {
            let mut a = self.shared.arrivals.lock();
            let &(threads, kind) = a.get(&ino).ok_or(Errno::ESTALE)?;
            if threads == 0 {
                a.remove(&ino);
            }
            kind
        };
        let f = File::new(ino, kind, Arc::clone(&self.shared));
        self.shared.files.lock().insert(ino, Arc::clone(&f));
        Ok(match kind {
            Kind::Regular => NodeOps::Regular(Box::new(Regular(f))),
            Kind::Directory => NodeOps::Directory(Box::new(Directory(f))),
            Kind::Symlink => NodeOps::Symlink(Box::new(Symlink(f))),
            _ => NodeOps::Other(kind, Box::new(Other(f))),
        })
    }

    /// `fuse_vnop_vptofh`: `struct fuse_fid`.
    fn handle(&self, s: &Sleepable, v: &Arc<Vnode>) -> Result<Fid, Errno> {
        if !self.shared.exports() {
            return Err(Errno::EOPNOTSUPP);
        }
        let f = self.shared.file(v.ino()).ok_or(Errno::ESTALE)?;
        f.getattr(s, &kernel::cred())?;
        let generation = u32::try_from(f.generation()).map_err(|_| Errno::EOVERFLOW)?;
        let mut data = [0; 18];
        data[2..6].copy_from_slice(&generation.to_ne_bytes());
        data[6..14].copy_from_slice(&f.id.to_ne_bytes());
        Ok(Fid { len: 16, data })
    }

    /// `fuse_vfsop_fhtovp`.
    fn by_handle(&self, s: &Sleepable, m: &Arc<Mount>, fid: &Fid) -> Result<Arc<Vnode>, Errno> {
        if !self.shared.exports() {
            return Err(Errno::EOPNOTSUPP);
        }
        let mut b = Fields::new(&fid.data[2..]);
        let (generation, node) = (b.u32(), b.u64());
        let (v, f) = self.shared.by_number(s, m, node)?;
        if f.generation() == u64::from(generation) {
            Ok(v)
        } else {
            Err(Errno::ESTALE)
        }
    }

    fn subtype(&self) -> Option<Vec<u8>> {
        self.subtype.clone()
    }

    fn mounted(&self, m: &Arc<Mount>) {
        self.session().set_mount(m);
    }

    /// Before the daemon has said anything it is not asked: whoever mounts looks at the mount
    /// before it serves.
    fn statfs(&self, s: &Sleepable) -> Result<FsStats, Errno> {
        if !self.session().has_started() {
            return Ok(UNKNOWN);
        }
        let who = kernel::who(&kernel::cred());
        let r = Request::new(Op::Statfs, ROOT_ID, who, 0)?;
        let body = match self.session().ask(s, r) {
            Ok(b) => b,
            Err(Failure::Daemon(Errno::ENOTCONN) | Failure::Lost(Errno::ENOTCONN)) => {
                return Ok(UNKNOWN);
            }
            Err(f) => return Err(f.into()),
        };
        let st = Statfs::parse(&body);
        Ok(FsStats {
            // `f_bsize` is the unit of the counts, which is the protocol's fragment.
            bsize: u64::from(st.frsize),
            iosize: u64::from(BLOCK),
            blocks: st.blocks,
            bfree: st.bfree,
            bavail: st.bavail.cast_signed(),
            files: st.files,
            ffree: st.ffree.cast_signed(),
            type_num: None,
            flags_mask: None,
            namemax: Some(st.namelen),
        })
    }

    fn pathconf(&self, _kind: Kind, name: u32) -> Result<i64, Errno> {
        use abi::fcntl::*;
        match name {
            _PC_FILESIZEBITS => Ok(64),
            _PC_NAME_MAX => Ok(255),
            // `FUSE_LINK_MAX`.
            _PC_LINK_MAX => Ok(i64::from(u32::MAX)),
            _PC_SYMLINK_MAX => Ok(1024),
            _PC_NO_TRUNC => Ok(1),
            _ => vfs::mount::std_pathconf(name),
        }
    }

    fn rename(&self, s: &Sleepable, r: Rename<'_>) -> Result<(), Errno> {
        crate::file::rename(s, r)
    }

    fn decides(&self) -> bool {
        true
    }

    fn name_cache(&self) -> bool {
        false
    }

    /// Names are looked up with the directory unlocked: a daemon that takes its time holds up
    /// nobody else on their way through.
    fn lookup_unlocked(
        &self,
        s: &Sleepable,
        dir: &Arc<Vnode>,
        name: &[u8],
        _carried: &mut Carried,
    ) -> Option<Result<Arc<Vnode>, Errno>> {
        let d = self.shared.file(dir.ino())?;
        Some(self.look_up(s, dir, &d, name))
    }

    fn parent_unlocked(
        &self,
        s: &Sleepable,
        dir: &Arc<Vnode>,
    ) -> Option<Result<Arc<Vnode>, Errno>> {
        let d = self.shared.file(dir.ino())?;
        Some(self.look_up_parent(s, dir, &d))
    }

    fn tracks_opens(&self) -> bool {
        true
    }

    fn sync(&self, s: &Sleepable, _wait: bool) -> Result<(), Errno> {
        let mut result = Ok(());
        for f in self.shared.all() {
            result = result.and(f.sync(s));
        }
        result
    }

    /// Nothing while the daemon is behind: the syncer has other file systems to see to.
    fn sync_aged(&self, s: &Sleepable, before: u64) {
        let writes_back = |a: &agree::Agreed| a.cache != CacheMode::Uncached;
        if !self.session().agreed().is_some_and(writes_back) {
            return;
        }
        for f in self.shared.all() {
            if self.session().owes() {
                return;
            }
            f.sync_aged(s, before);
        }
    }

    fn is_remote(&self) -> bool {
        true
    }

    fn advlock(
        &self,
        s: &Sleepable,
        v: &Arc<Vnode>,
        how: Advlock,
        pid: i32,
        start: u64,
        end: u64,
    ) -> Option<Result<Option<Lock>, Errno>> {
        self.shared.file(v.ino())?.advlock(s, how, pid, start, end)
    }

    fn drop_locks(&self, s: &Sleepable, v: &Arc<Vnode>, pid: i32) {
        if let Some(f) = self.shared.file(v.ino()) {
            f.drop_locks(s, pid);
        }
    }

    fn allocate(
        &self,
        s: &Sleepable,
        v: &Arc<Vnode>,
        offset: u64,
        len: u64,
    ) -> Option<Result<(), Errno>> {
        let f = self.shared.file(v.ino())?;
        let _st = v.write(s);
        Some(f.allocate(s, offset, len, vfs::rlimit_fsize))
    }

    fn punch(&self, s: &Sleepable, v: &Vnode, offset: u64, len: u64) -> Option<Result<(), Errno>> {
        let f = self.shared.file(v.ino())?;
        let _st = v.write(s);
        f.punch(s, offset, len)
    }

    fn block_map(
        &self,
        s: &Sleepable,
        v: &Vnode,
        n: u64,
    ) -> Option<Result<(u64, u32, u32), Errno>> {
        Some(self.shared.file(v.ino())?.block_map(s, n))
    }

    /// The caller has cut `len` to what `RLIMIT_FSIZE` allows.
    fn copy_file_range(
        &self,
        s: &Sleepable,
        inv: &Vnode,
        inoff: u64,
        outv: &Vnode,
        outoff: u64,
        len: u64,
        flags: u32,
        incred: &Cred,
        outcred: &Cred,
    ) -> Option<Result<u64, Errno>> {
        if flags & abi::fcntl::COPY_FILE_RANGE_CLONE != 0
            || inv.mount().id != outv.mount().id
            || (incred.uid, incred.gid) != (outcred.uid, outcred.gid)
        {
            return None;
        }
        let (from, to) = (self.shared.file(inv.ino())?, self.shared.file(outv.ino())?);
        let _st = outv.write(s);
        from.copy_to(s, inoff, &to, outoff, len).transpose()
    }

    /// The files nothing uses went meanwhile (`vflush`).
    fn unmount_aborted(&self, s: &Sleepable) {
        if let Some(m) = self.session().mount() {
            m.prune(s, usize::MAX);
        }
    }

    fn open(&self, s: &Sleepable, v: &Arc<Vnode>, flags: u32, cred: &Cred) -> Result<(), Errno> {
        let f = self.shared.file(v.ino()).ok_or(Errno::ENXIO)?;
        f.open(s, flags, cred)
    }

    fn close(&self, s: &Sleepable, v: &Arc<Vnode>, flags: u32, cred: &Cred) -> Result<(), Errno> {
        match self.shared.file(v.ino()) {
            Some(f) => f.close(s, flags, cred),
            None => Ok(()),
        }
    }

    /// Nothing here depends on it: the generic layer refuses the writes.
    fn set_read_only(&self, _s: &Sleepable, _read_only: bool, _force: bool) -> Result<(), Errno> {
        Ok(())
    }

    /// The user who mounted it may, and one who may manage others' mounts (`vfs_suser`).
    fn user_may_unmount(&self, _s: &Sleepable) -> Result<(), Errno> {
        let cred = kernel::cred();
        if cred.uid == self.mounter.uid {
            return Ok(());
        }
        cred.priv_check(Priv::VfsMountOwner)
    }

    /// The daemon hears of it (`FUSE_DESTROY`), and the session is over.
    fn unmount(&self, s: &Sleepable) -> Result<(), Errno> {
        if !self.session().is_dead()
            && self.session().may_have(Op::Destroy)
            && let Ok(r) = Request::new(Op::Destroy, 0, kernel::who(&kernel::cred()), 0)
        {
            let _ = self.session().ask(s, r);
        }
        self.session().condemn();
        Ok(())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl Fuse {
    /// `..`: asked for like any other name of a daemon that can look it up, and else the
    /// directory this one was last found in.
    fn look_up_parent(
        &self,
        s: &Sleepable,
        dir: &Arc<Vnode>,
        d: &File,
    ) -> Result<Arc<Vnode>, Errno> {
        d.alive()?;
        let cred = kernel::cred();
        if cred.is_root() {
            d.access(s, &cred, VEXEC)?;
        }
        if !self.session().agreed().is_some_and(|a| a.lookup_dot) {
            let up = d.parent().ok_or(Errno::ESTALE)?;
            self.shared.expect_directory(up);
            return dir.mount().vget(s, up);
        }
        let known = self.shared.names.lock().get(d.id, b"..", sched::now_ns());
        if let Some(Named::Node(up)) = known
            && self.shared.file(up).is_some()
            && let Ok(v) = dir.mount().vget(s, up)
        {
            return Ok(v);
        }
        let found = self.shared.ask_name(s, d, b"..", &cred)?;
        found.map(|(v, _)| v).ok_or(Errno::ENOENT)
    }

    fn look_up(
        &self,
        s: &Sleepable,
        dir: &Arc<Vnode>,
        d: &File,
        name: &[u8],
    ) -> Result<Arc<Vnode>, Errno> {
        d.alive()?;
        // What an earlier call missed says nothing to this one.
        d.just_missed(name);
        let cred = kernel::cred();
        // The walk asked for everybody but the superuser, whom a daemon may refuse too.
        if cred.is_root() {
            d.access(s, &cred, VEXEC)?;
        }
        let known = self.shared.names.lock().get(d.id, name, sched::now_ns());
        match known {
            Some(Named::Absent) => return Err(Errno::ENOENT),
            Some(Named::Node(n)) => {
                if let Ok(v) = dir.mount().vget(s, n) {
                    return Ok(v);
                }
            }
            None => {}
        }
        match self.shared.ask_name(s, d, name, &cred)? {
            Some((v, _)) => Ok(v),
            None => {
                // Whoever looked is perhaps about to make it.
                d.set_missed(name);
                Err(Errno::ENOENT)
            }
        }
    }
}
