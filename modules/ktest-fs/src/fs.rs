// SPDX-License-Identifier: BSD-2-Clause
//! `ktestfs`: a root directory (inode 2) holding a file, `hello` (inode 3), and on a
//! read-write mount a file `flagged` (inode 4) whose flags change and which can be removed.
//! It decides as FreeBSD's ZFS does (docs/storage/vfs.md §16, K3): an append-only file may be
//! removed (pjdfstest's `FreeBSD:ZFS` branch of `unlink/09`), an immutable or no-unlink one
//! may not. A file `data` (inode 5) keeps its contents in the mount's own buffer, beside the
//! pages, as ZFS keeps its in its cache (docs/storage/vfs.md §16, K5): `read` and `write` copy
//! between that buffer and the caller under a lock held across the copy (ZFS's range lock),
//! taking resident pages first and refreshing them (`mappedread`, `update_pages`), and its
//! pager fills and writes back under the same lock (`zfs_getpages`, `zfs_putpages`). The mount
//! option `slow` makes the pager slow, and `failputs` makes its writes fail, as ZFS's do while its
//! file system is torn down.

extern crate alloc;

use alloc::boxed::Box;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::any::Any;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use abi::errno::Errno;
use sched::Sleepable;
use sched::lock::{LockClass, Mutex};
use vfs::node::{
    Attr, Create, DirEntry, DirectoryNode, Kind, Made, NewNode, Node, NodeOps, RegularNode, SetAttr,
};
use vfs::pager::Detachable;
use vfs::types::{FsType, MountRequest};
use vfs::{Cred, FileSystem, FsStats, Mount, MountInfo, Rename, Uio};
use vm::object::{Object, PageIndex, Pager, PagerError};

const NAME: &str = "ktestfs";
const ROOT: u64 = 2;
const HELLO: u64 = 3;
const FLAGGED: u64 = 4;
const DATA: u64 = 5;
const PAGE: u64 = vm::PAGE_SIZE;

/// `data`'s contents, under the vnode lock and above the pages.
static DATA_LOCK: LockClass = LockClass::new("ktestfs data", 350);
const TEXT: &[u8] = b"hello from a module's file system\n";

pub(crate) fn load(_s: &Sleepable) -> Result<(), Errno> {
    vfs::types::register(NAME, 0, Arc::new(Type))
}

pub(crate) fn unload(_s: &Sleepable) -> Result<(), Errno> {
    vfs::types::unregister(NAME)
}

struct Type;

impl FsType for Type {
    fn mount(
        &self,
        _s: &Sleepable,
        req: &MountRequest<'_>,
    ) -> Result<(MountInfo, Box<dyn FileSystem>), Errno> {
        let from = req.get(b"from").unwrap_or(b"ktestfs").to_vec();
        Ok((
            MountInfo {
                type_name: NAME,
                flags: req.flags,
                from,
                io_size: 4096,
            },
            Box::new(TestFs {
                shared: Arc::new(Shared {
                    present: AtomicBool::new(true),
                    flags: AtomicU32::new(0),
                    data: Arc::new(Data {
                        bytes: Mutex::new(&DATA_LOCK, Bytes(Vec::new())),
                        size: Arc::new(AtomicU64::new(0)),
                        object: sync::PreemptLock::new(None),
                        slow: req.get(b"slow").is_some(),
                        failputs: req.get(b"failputs").is_some(),
                    }),
                }),
            }),
        ))
    }

    /// `-o atimeoff` is the file system's to act on, by setting its mount's flag itself, as
    /// ZFS's property callbacks do; anything else is the generic update.
    fn update(
        &self,
        _s: &Sleepable,
        m: &Arc<Mount>,
        req: &MountRequest<'_>,
    ) -> Option<Result<(), Errno>> {
        req.get(b"atimeoff")?;
        m.set_flags(abi::mount::MNT_NOATIME, 0);
        Some(Ok(()))
    }
}

struct TestFs {
    shared: Arc<Shared>,
}

/// What `flagged` and `data` are, kept by the mount.
struct Shared {
    present: AtomicBool,
    flags: AtomicU32,
    data: Arc<Data>,
}

/// `data`: its bytes, its size (which the pager reads without a lock), and its pages' object.
struct Data {
    bytes: Mutex<Bytes>,
    size: Arc<AtomicU64>,
    /// The object, and the kernel's hold on the pager, which reclaim takes back (K5).
    object: sync::PreemptLock<Option<(Arc<Object>, Arc<Detachable>)>>,
    slow: bool,
    /// Every write-back fails (`failputs`): pages dirtied through a mapping stay dirty.
    failputs: bool,
}

/// `data`'s bytes: the module's own type, so the module makes its own code for it (a generic
/// instance over a kernel type would be the kernel's to export: docs/drivers/modules.md §5.3).
struct Bytes(Vec<u8>);

impl core::ops::Deref for Bytes {
    type Target = Vec<u8>;

    fn deref(&self) -> &Vec<u8> {
        &self.0
    }
}

impl core::ops::DerefMut for Bytes {
    fn deref_mut(&mut self) -> &mut Vec<u8> {
        &mut self.0
    }
}

impl Data {
    /// Copies `len` bytes at most from `from` to `to`, within the file, extending it; the
    /// resident pages written are refreshed.
    fn copy(&self, s: &Sleepable, from: u64, to: u64, len: u64) -> Result<u64, Errno> {
        let mut b = self.bytes.lock(s);
        let size = b.len();
        let from = usize::try_from(from).map_err(|_| Errno::EFBIG)?.min(size);
        let n = usize::try_from(len).unwrap_or(usize::MAX).min(size - from);
        let to = usize::try_from(to).map_err(|_| Errno::EFBIG)?;
        let end = to.checked_add(n).ok_or(Errno::EFBIG)?;
        if end > b.len() {
            b.resize(end, 0);
        }
        b.copy_within(from..from + n, to);
        self.size.store(b.len() as u64, Ordering::Release);
        if let Some(o) = self.current() {
            refresh(&o, &b, to, n);
        }
        Ok(n as u64)
    }

    /// The object, if one was made.
    fn current(&self) -> Option<Arc<Object>> {
        self.object.lock().as_ref().map(|(o, _)| Arc::clone(o))
    }

    /// The object, made at the first need: its pager holds the data weakly, so the mount's
    /// end frees both, and goes to the object through the kernel's [`Detachable`].
    fn object(self: &Arc<Self>) -> Option<Arc<Object>> {
        if let Some(o) = self.current() {
            return Some(o);
        }
        let ops = vfs::page_ops()?;
        let made = Detachable::with_object(
            ops,
            Arc::new(DataPager {
                data: Arc::downgrade(self),
                size: Arc::clone(&self.size),
            }),
        );
        let mut slot = self.object.lock();
        Some(Arc::clone(&slot.get_or_insert(made).0))
    }

    /// At reclaim (`vgone`): the pages written back (`vinvalbuf(V_SAVE)`), the pager taken back
    /// from the object and dropped here, in the module, and the clean pages given up
    /// (`OBJPR_CLEANONLY`), so a mapping that stays finds plain memory, as FreeBSD's does, and
    /// a page whose writing failed keeps what was stored in it.
    fn end_object(&self, s: &Sleepable) {
        let Some((o, pager)) = self.object.lock().take() else {
            return;
        };
        let pages = self.size.load(Ordering::Acquire).div_ceil(PAGE);
        o.remove_write(s);
        let _ = o.sync(0, pages);
        drop(pager.detach(s));
        o.remove_clean(s, 0, pages);
    }
}

/// Its own `f_fsid` and `st_dev`, as ZFS's come from a dataset (docs/storage/vfs.md §16, K7).
const FSID: [i32; 2] = [0x6b74_6673, 0x0dd_ba11];
/// The `st_dev` of its files.
const DEV: u64 = 0x6b74_6673_0ddb_a11e;

impl FileSystem for TestFs {
    fn decides(&self) -> bool {
        true
    }

    fn fsid(&self) -> Option<([i32; 2], u64)> {
        Some((FSID, DEV))
    }

    /// `data` holds its lock across the copy, and its pager takes it (K6).
    fn no_fault_io(&self) -> bool {
        true
    }

    /// A clone's block (K8), as ZFS gives its record size.
    fn pathconf(&self, _kind: Kind, name: u32) -> Result<i64, Errno> {
        if name == abi::fcntl::_PC_CLONE_BLKSIZE {
            return Ok(4096);
        }
        vfs::mount::std_pathconf(name)
    }

    /// Its own copy within `data` (K8), under the file's lock, as ZFS clones blocks; the
    /// generic copy for anything else.
    fn copy_file_range(
        &self,
        s: &Sleepable,
        inv: &vfs::Vnode,
        inoff: u64,
        outv: &vfs::Vnode,
        outoff: u64,
        len: u64,
        _flags: u32,
        _incred: &Cred,
        _outcred: &Cred,
    ) -> Option<Result<u64, Errno>> {
        if inv.id().ino != DATA || outv.id().ino != DATA {
            return None;
        }
        Some(self.shared.data.copy(s, inoff, outoff, len))
    }

    fn root(&self) -> u64 {
        ROOT
    }

    fn load(&self, _s: &Sleepable, ino: u64) -> Result<NodeOps, Errno> {
        match ino {
            ROOT => Ok(NodeOps::Directory(Box::new(Root(Arc::clone(&self.shared))))),
            HELLO => Ok(NodeOps::Regular(Box::new(Hello))),
            FLAGGED if self.shared.present.load(Ordering::Acquire) => Ok(NodeOps::Regular(
                Box::new(Flagged(Arc::clone(&self.shared))),
            )),
            DATA => Ok(NodeOps::Regular(Box::new(DataFile(Arc::clone(
                &self.shared.data,
            ))))),
            _ => Err(Errno::ENOENT),
        }
    }

    fn statfs(&self, _s: &Sleepable) -> Result<FsStats, Errno> {
        Ok(FsStats {
            bsize: 4096,
            iosize: 4096,
            blocks: 1,
            files: 2,
            ..FsStats::default()
        })
    }

    fn rename(&self, _s: &Sleepable, _r: Rename<'_>) -> Result<(), Errno> {
        Err(Errno::EROFS)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn attr(ino: u64, kind: Kind, mode: u16, size: u64) -> Attr {
    Attr {
        mode,
        nlink: if kind == Kind::Directory { 2 } else { 1 },
        size,
        blksize: 4096,
        fileid: ino,
        kind: Some(kind),
        ..Attr::default()
    }
}

struct Root(Arc<Shared>);

impl Node for Root {
    fn attr(&self, _s: &Sleepable) -> Attr {
        attr(ROOT, Kind::Directory, 0o555, 0)
    }

    fn setattr(&mut self, _s: &Sleepable, _cred: &Cred, _a: &SetAttr) -> Result<(), Errno> {
        Err(Errno::EROFS)
    }

    fn reclaim(self: Box<Self>, _s: &Sleepable) {}

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

impl DirectoryNode for Root {
    fn lookup(&self, _s: &Sleepable, name: &[u8]) -> Result<u64, Errno> {
        match name {
            b"." | b".." => Ok(ROOT),
            b"hello" => Ok(HELLO),
            b"flagged" if self.0.present.load(Ordering::Acquire) => Ok(FLAGGED),
            b"data" => Ok(DATA),
            _ => Err(Errno::ENOENT),
        }
    }

    fn parent(&self, _s: &Sleepable) -> u64 {
        ROOT
    }

    fn create(
        &mut self,
        _s: &Sleepable,
        _cred: &Cred,
        _name: &[u8],
        _node: &NewNode,
        _c: &Create,
    ) -> Result<Made, Errno> {
        Err(Errno::EROFS)
    }

    fn link(
        &mut self,
        _s: &Sleepable,
        _cred: &Cred,
        _name: &[u8],
        _ino: u64,
        _target: &mut dyn Node,
    ) -> Result<(), Errno> {
        Err(Errno::EROFS)
    }

    /// Only `flagged` goes; the generic layer checked nothing but the mount (K3), so the rule
    /// is this file system's: ZFS's, which lets an append-only file go.
    fn remove(
        &mut self,
        s: &Sleepable,
        _cred: &Cred,
        name: &[u8],
        child: &mut dyn Node,
    ) -> Result<(), Errno> {
        use abi::stat::{SF_IMMUTABLE, SF_NOUNLINK, UF_IMMUTABLE, UF_NOUNLINK};
        if name != b"flagged" {
            return Err(Errno::EPERM);
        }
        if child.attr(s).flags & (SF_IMMUTABLE | SF_NOUNLINK | UF_IMMUTABLE | UF_NOUNLINK) != 0 {
            return Err(Errno::EPERM);
        }
        self.0.present.store(false, Ordering::Release);
        Ok(())
    }

    fn rmdir(
        &mut self,
        _s: &Sleepable,
        _cred: &Cred,
        _name: &[u8],
        _child: &mut dyn DirectoryNode,
    ) -> Result<(), Errno> {
        Err(Errno::EROFS)
    }

    fn readdir(
        &self,
        _s: &Sleepable,
        from: u64,
        f: &mut dyn FnMut(DirEntry<'_>) -> bool,
    ) -> Result<(), Errno> {
        let all: [(&[u8], u64, Kind); 5] = [
            (b".", ROOT, Kind::Directory),
            (b"..", ROOT, Kind::Directory),
            (b"hello", HELLO, Kind::Regular),
            (b"data", DATA, Kind::Regular),
            (b"flagged", FLAGGED, Kind::Regular),
        ];
        let entries = if self.0.present.load(Ordering::Acquire) {
            &all[..]
        } else {
            &all[..4]
        };
        for (i, &(name, ino, kind)) in entries
            .iter()
            .enumerate()
            .skip(usize::try_from(from).unwrap_or(usize::MAX))
        {
            let next = u64::try_from(i + 1).unwrap_or(u64::MAX);
            if !f(DirEntry {
                name,
                ino,
                kind: Some(kind),
                next,
            }) {
                break;
            }
        }
        Ok(())
    }
}

struct Hello;

impl Node for Hello {
    fn attr(&self, _s: &Sleepable) -> Attr {
        attr(HELLO, Kind::Regular, 0o444, TEXT.len() as u64)
    }

    fn setattr(&mut self, _s: &Sleepable, _cred: &Cred, _a: &SetAttr) -> Result<(), Errno> {
        Err(Errno::EROFS)
    }

    fn reclaim(self: Box<Self>, _s: &Sleepable) {}

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

impl RegularNode for Hello {
    fn read(&self, _s: &Sleepable, offset: u64, uio: &mut dyn Uio) -> Result<usize, Errno> {
        let start = usize::try_from(offset)
            .unwrap_or(usize::MAX)
            .min(TEXT.len());
        uio.copy_out(&TEXT[start..])
    }

    fn write(&mut self, _s: &Sleepable, _offset: u64, _uio: &mut dyn Uio) -> Result<usize, Errno> {
        Err(Errno::EROFS)
    }
}

/// A file whose flags change: only by the superuser, the file system's own rule.
struct Flagged(Arc<Shared>);

impl Node for Flagged {
    fn attr(&self, _s: &Sleepable) -> Attr {
        Attr {
            flags: self.0.flags.load(Ordering::Acquire),
            ..attr(FLAGGED, Kind::Regular, 0o644, 0)
        }
    }

    fn setattr(&mut self, _s: &Sleepable, cred: &Cred, a: &SetAttr) -> Result<(), Errno> {
        let Some(flags) = a.flags else {
            return Err(Errno::EOPNOTSUPP);
        };
        if !cred.is_root() {
            return Err(Errno::EPERM);
        }
        self.0.flags.store(flags, Ordering::Release);
        Ok(())
    }

    fn reclaim(self: Box<Self>, _s: &Sleepable) {}

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

impl RegularNode for Flagged {
    fn read(&self, _s: &Sleepable, _offset: u64, _uio: &mut dyn Uio) -> Result<usize, Errno> {
        Ok(0)
    }

    fn write(&mut self, _s: &Sleepable, _offset: u64, _uio: &mut dyn Uio) -> Result<usize, Errno> {
        Err(Errno::EPERM)
    }
}

/// `data` (see the module's comment).
struct DataFile(Arc<Data>);

impl Node for DataFile {
    fn attr(&self, _s: &Sleepable) -> Attr {
        attr(
            DATA,
            Kind::Regular,
            0o666,
            self.0.size.load(Ordering::Acquire),
        )
    }

    /// Only the size changes: as `zfs_freesp`, the bytes under the lock, then the pages past
    /// the end go and the last one's tail is zeroed (`vnode_pager_setsize`).
    fn setattr(&mut self, s: &Sleepable, _cred: &Cred, a: &SetAttr) -> Result<(), Errno> {
        let Some(size) = a.size else {
            return Ok(());
        };
        let len = usize::try_from(size).map_err(|_| Errno::EFBIG)?;
        {
            let mut b = self.0.bytes.lock(s);
            b.resize(len, 0);
            self.0.size.store(size, Ordering::Release);
        }
        if let Some(o) = self.0.current() {
            o.truncate(s, size.div_ceil(PAGE));
            zero_tail(&o, size);
        }
        Ok(())
    }

    fn reclaim(self: Box<Self>, s: &Sleepable) {
        self.0.end_object(s);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// The resident pages over `[start, start + n)` take those bytes of `b` (`update_pages`).
fn refresh(o: &Object, b: &[u8], start: usize, n: usize) {
    let _io = o.io();
    let page = usize::try_from(PAGE).unwrap_or(1);
    let mut at = start;
    while at < start + n {
        let within = at % page;
        let piece = (page - within).min(start + n - at);
        if let Some(pfn) = o.resident_page(at as u64 / PAGE) {
            let src = &b[at..at + piece];
            o.access(pfn, &mut |p| p.sub(within, piece).write(src));
        }
        at += piece;
    }
}

/// Zeros what lies past `size` in its page, if that page is resident.
fn zero_tail(o: &Object, size: u64) {
    let within = usize::try_from(size % PAGE).unwrap_or(0);
    if within == 0 {
        return;
    }
    let _io = o.io();
    if let Some(pfn) = o.resident_page(size / PAGE) {
        o.access(pfn, &mut |p| p.from(within).fill(0));
    }
}

impl RegularNode for DataFile {
    /// `zfs_read`: under the lock, each piece from its resident page if there is one, which
    /// may hold what a mapping wrote (`mappedread`), else from the bytes.
    fn read(&self, s: &Sleepable, offset: u64, uio: &mut dyn Uio) -> Result<usize, Errno> {
        let b = self.0.bytes.lock(s);
        let held = self.0.current();
        let object = held.as_ref();
        let _io = object.map(|o| o.io());
        let size = b.len() as u64;
        let mut at = offset;
        let mut done = 0;
        while at < size && uio.resid() > 0 {
            let within = usize::try_from(at % PAGE).unwrap_or(0);
            let n = (usize::try_from(PAGE).unwrap_or(0) - within)
                .min(uio.resid())
                .min(usize::try_from(size - at).unwrap_or(usize::MAX));
            let page = object.and_then(|o| o.resident_page(at / PAGE).map(|p| (o, p)));
            let moved = match page {
                Some((o, pfn)) => {
                    let mut r = Ok(0);
                    o.access(pfn, &mut |p| r = uio.copy_out_page(p.sub(within, n)));
                    r?
                }
                None => {
                    let from = usize::try_from(at).unwrap_or(usize::MAX);
                    uio.copy_out(&b[from..from + n])?
                }
            };
            done += moved;
            at += moved as u64;
            if moved < n {
                break;
            }
        }
        Ok(done)
    }

    /// `zfs_write`: under the lock, from the caller into the bytes, then the resident pages
    /// it covers are refreshed (`update_pages`).
    fn write(&mut self, s: &Sleepable, offset: u64, uio: &mut dyn Uio) -> Result<usize, Errno> {
        let mut b = self.0.bytes.lock(s);
        let start = usize::try_from(offset).map_err(|_| Errno::EFBIG)?;
        let end = start.checked_add(uio.resid()).ok_or(Errno::EFBIG)?;
        if end > b.len() {
            b.resize(end, 0);
        }
        let n = uio.copy_in(&mut b[start..end]);
        let n = match n {
            Ok(n) => n,
            Err(e) => {
                b.truncate(usize::try_from(self.0.size.load(Ordering::Acquire)).unwrap_or(0));
                return Err(e);
            }
        };
        let size = self.0.size.load(Ordering::Acquire).max((start + n) as u64);
        b.truncate(usize::try_from(size).unwrap_or(usize::MAX));
        self.0.size.store(size, Ordering::Release);
        if let Some(o) = self.0.current() {
            refresh(&o, &b, start, n);
        }
        Ok(n)
    }

    fn object(&self, _s: &Sleepable) -> Option<Arc<Object>> {
        self.0.object()
    }
}

/// `data`'s pager: fills and writes back under the file's lock (`zfs_getpages`,
/// `zfs_putpages`, which take the range lock).
struct DataPager {
    data: Weak<Data>,
    size: Arc<AtomicU64>,
}

/// A pager runs where it may sleep: a fault fills with no map lock held, the page cache and
/// the laundry write back in thread context.
fn sleepable() -> Sleepable {
    // SAFETY: `Pager::fill` and `write_back` may sleep by the trait's contract, and the VM
    // calls them only in a thread: a fault after dropping the map lock, `Object::sync` holding
    // only its transfer count, never under a spin lock, with interrupts masked or from an
    // interrupt. The token is used only within the call.
    unsafe { Sleepable::assume() }
}

impl Pager for DataPager {
    fn size(&self) -> PageIndex {
        self.size.load(Ordering::Acquire).div_ceil(PAGE)
    }

    fn fill(&self, index: PageIndex, page: &mut [u8]) -> Result<(), PagerError> {
        let d = self.data.upgrade().ok_or(PagerError)?;
        if d.slow {
            for _ in 0..64 {
                sched::yield_now();
            }
        }
        let s = sleepable();
        let b = d.bytes.lock(&s);
        let from = usize::try_from(index * PAGE).unwrap_or(usize::MAX);
        let src = b.get(from..).unwrap_or(&[]);
        let n = src.len().min(page.len());
        page[..n].copy_from_slice(&src[..n]);
        page[n..].fill(0);
        Ok(())
    }

    fn writes_back(&self) -> bool {
        true
    }

    /// Into the bytes, never past the end: a page's tail beyond it is not the file's.
    fn write_back(&self, index: PageIndex, page: &[u8]) -> Result<(), PagerError> {
        let d = self.data.upgrade().ok_or(PagerError)?;
        if d.failputs {
            return Err(PagerError);
        }
        let s = sleepable();
        let mut b = d.bytes.lock(&s);
        let from = usize::try_from(index * PAGE).unwrap_or(usize::MAX);
        if let Some(dst) = b.get_mut(from..) {
            let n = dst.len().min(page.len());
            dst[..n].copy_from_slice(&page[..n]);
        }
        Ok(())
    }
}
