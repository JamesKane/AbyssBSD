// SPDX-License-Identifier: BSD-2-Clause
//! `ktestfs`: a root directory (inode 2) holding a file, `hello` (inode 3), and on a
//! read-write mount a file `flagged` (inode 4) whose flags change and which can be removed.
//! It decides as FreeBSD's ZFS does (docs/ZFS-Z2.md §4, K3): an append-only file may be
//! removed (pjdfstest's `FreeBSD:ZFS` branch of `unlink/09`), an immutable or no-unlink one
//! may not.

extern crate alloc;

use alloc::boxed::Box;
use alloc::sync::Arc;
use core::any::Any;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use abi::errno::Errno;
use sched::Sleepable;
use vfs::node::{
    Attr, Create, DirEntry, DirectoryNode, Kind, Made, NewNode, Node, NodeOps, RegularNode, SetAttr,
};
use vfs::types::{FsType, MountRequest};
use vfs::{Cred, FileSystem, FsStats, Mount, MountInfo, Rename, Uio};

const NAME: &str = "ktestfs";
const ROOT: u64 = 2;
const HELLO: u64 = 3;
const FLAGGED: u64 = 4;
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

/// What `flagged` is, kept by the mount.
struct Shared {
    present: AtomicBool,
    flags: AtomicU32,
}

/// Its own `f_fsid` and `st_dev`, as ZFS's come from a dataset (docs/ZFS-Z2.md §4, K7).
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
        let all: [(&[u8], u64, Kind); 4] = [
            (b".", ROOT, Kind::Directory),
            (b"..", ROOT, Kind::Directory),
            (b"hello", HELLO, Kind::Regular),
            (b"flagged", FLAGGED, Kind::Regular),
        ];
        let entries = if self.0.present.load(Ordering::Acquire) {
            &all[..]
        } else {
            &all[..3]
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
                kind,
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
