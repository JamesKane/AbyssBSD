// SPDX-License-Identifier: BSD-2-Clause
//! `ktestfs`: a root directory (inode 2) holding one file, `hello` (inode 3).

extern crate alloc;

use alloc::boxed::Box;
use alloc::sync::Arc;
use core::any::Any;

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
            Box::new(TestFs),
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

struct TestFs;

/// Its own `f_fsid` and `st_dev`, as ZFS's come from a dataset (docs/ZFS-Z2.md §4, K7).
const FSID: [i32; 2] = [0x6b74_6673, 0x0dd_ba11];
/// The `st_dev` of its files.
const DEV: u64 = 0x6b74_6673_0ddb_a11e;

impl FileSystem for TestFs {
    fn fsid(&self) -> Option<([i32; 2], u64)> {
        Some((FSID, DEV))
    }

    fn root(&self) -> u64 {
        ROOT
    }

    fn load(&self, _s: &Sleepable, ino: u64) -> Result<NodeOps, Errno> {
        match ino {
            ROOT => Ok(NodeOps::Directory(Box::new(Root))),
            HELLO => Ok(NodeOps::Regular(Box::new(Hello))),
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

struct Root;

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

    fn remove(
        &mut self,
        _s: &Sleepable,
        _cred: &Cred,
        _name: &[u8],
        _child: &mut dyn Node,
    ) -> Result<(), Errno> {
        Err(Errno::EROFS)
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
        let entries: [(&[u8], u64, Kind); 3] = [
            (b".", ROOT, Kind::Directory),
            (b"..", ROOT, Kind::Directory),
            (b"hello", HELLO, Kind::Regular),
        ];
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
