// SPDX-License-Identifier: BSD-2-Clause
//! Files opened and used by kernel code, for the modules that keep state in them (docs/storage/zfs.md
//! §3.2: a pool on a file, its configuration cache). A handle is an open file, the same kind a
//! descriptor names, so one can also be taken from the calling process's table.
//!
//! Nothing but the open depends on the calling thread: a path is absolute and looked up from the
//! root of the namespace, with the thread's credential (the superuser's on a kernel thread), and
//! the handle holds its vnode until it is closed. Reading and writing need no working directory,
//! descriptor table or process. A write by a user's thread stays held to that process's
//! `RLIMIT_FSIZE`, as FreeBSD's is.
//!
//! Behavior reference: sys/contrib/openzfs/module/os/freebsd/zfs/zfs_file_os.c, which does the
//! same with `vn_open` and `fo_read`.

use alloc::sync::Arc;

use abi::errno::Errno;
use abi::fcntl::{FREAD, FWRITE, O_ACCMODE, O_CREAT, O_EXCL, O_TRUNC};
use sched::Sleepable;
use vfs::namei::{Found, Lookup};
use vfs::ops::{VREAD, VWRITE};
use vfs::{Kind, NewNode, ReadBuf, SetAttr, WriteBuf};

use super::file::{File, FileKind, VnodeFile};

/// A kernel user's open file: a count on a [`File`].
type Handle = *const File;

/// The file a handle names.
///
/// # Safety
/// `f` is a handle not yet closed.
unsafe fn file<'a>(f: Handle) -> &'a File {
    // SAFETY: the caller's contract: the handle holds a count until it is closed.
    unsafe { &*f }
}

/// Looks `path` up and opens it as `open` would, but only an ordinary file (`EACCES` otherwise),
/// and never through a descriptor.
fn open(s: &Sleepable, path: &[u8], flags: u32, mode: u16) -> Result<Arc<File>, Errno> {
    if path.first() != Some(&b'/') || flags & O_ACCMODE == O_ACCMODE {
        return Err(Errno::EINVAL);
    }
    // `FFLAGS`.
    let fflags = (flags & O_ACCMODE) + 1;
    let writes = fflags & FWRITE != 0 || flags & O_TRUNC != 0;
    let cred = super::cred(s);
    // The root file system being mounted (a ZFS root's pool import) has no namespace to look in.
    if !super::ready() {
        return Err(Errno::ENOENT);
    }
    let root = super::root();
    let lookup = Lookup {
        start: &root,
        root: &root,
        follow: true,
        beneath: false,
        create: flags & O_CREAT != 0,
        cred,
    };
    let mut created = false;
    let v = match super::namespace().resolve(s, &lookup, path)? {
        Found::Vnode(_) if flags & (O_CREAT | O_EXCL) == O_CREAT | O_EXCL => {
            return Err(Errno::EEXIST);
        }
        Found::Vnode(v) => v,
        Found::Missing { dir, name } if flags & O_CREAT != 0 => {
            let c = vfs::Create {
                mode: mode & abi::stat::ALLPERMS & !abi::stat::S_ISVTX,
                uid: cred.uid,
                gid: cred.gid,
                time: super::now(),
            };
            let exclusive = flags & O_EXCL != 0;
            let (v, made) =
                vfs::ops::create(s, &dir, &name, &NewNode::Regular, &c, cred, exclusive)?;
            created = made;
            v
        }
        Found::Missing { .. } => return Err(Errno::ENOENT),
    };
    match v.kind() {
        Kind::Regular => {}
        Kind::Directory if writes => return Err(Errno::EISDIR),
        _ => return Err(Errno::EACCES),
    }
    if writes && v.mount().read_only() {
        return Err(Errno::EROFS);
    }
    if !created {
        let mut want = 0;
        if fflags & FREAD != 0 {
            want |= VREAD;
        }
        if writes {
            want |= VWRITE;
        }
        vfs::acl::access(s, &v, cred, want)?;
        if flags & O_TRUNC != 0 {
            let zero = SetAttr {
                size: Some(0),
                ..SetAttr::default()
            };
            vfs::ops::setattr(s, &v, &zero, cred, false)?;
        }
    }
    let vf = VnodeFile::open(s, &v, fflags & FREAD != 0, fflags & FWRITE != 0, false)?;
    File::new(FileKind::Vnode(vf), fflags)
}

/// Opens the ordinary file at the absolute `path` with `open`'s flags and a new file's `mode`.
#[unsafe(no_mangle)]
pub(crate) fn abyss_file_open(
    s: &Sleepable,
    path: &[u8],
    flags: u32,
    mode: u16,
) -> Result<Handle, Errno> {
    open(s, path, flags, mode).map(Arc::into_raw)
}

/// The file the calling process's descriptor `fd` names (`fget`), as a handle of its own.
#[unsafe(no_mangle)]
pub(crate) fn abyss_file_get(s: &Sleepable, fd: i32) -> Option<Handle> {
    let p = crate::proc::Process::current()?;
    let t = p.files.lock(s);
    let slot = t.slot(fd).ok()?;
    Some(Arc::into_raw(Arc::clone(&slot.file)))
}

/// Gives a handle back.
///
/// # Safety
/// `f` is a handle from [`abyss_file_open`] or [`abyss_file_get`] not yet closed, and is not
/// used again.
#[unsafe(no_mangle)]
pub(crate) unsafe fn abyss_file_close(f: Handle) {
    // SAFETY: the caller's contract: this is the handle's count.
    drop(unsafe { Arc::from_raw(f) });
}

/// Reads into `buf` from `offset`, or from the file's own offset, which then advances. Returns
/// how much was read: less than asked at the end of the file.
///
/// # Safety
/// `f` is a handle not yet closed, and `buf` is not null, writable for `len` bytes (at most
/// `isize::MAX`), with no reference to them live meanwhile.
#[unsafe(no_mangle)]
pub(crate) unsafe fn abyss_file_read(
    s: &Sleepable,
    f: Handle,
    buf: *mut u8,
    len: usize,
    offset: Option<i64>,
) -> Result<usize, Errno> {
    // SAFETY: the caller's contract.
    let (f, buf) = unsafe { (file(f), core::slice::from_raw_parts_mut(buf, len)) };
    let mut uio = ReadBuf::new(buf);
    match offset {
        Some(at) => f.pread(s, &mut uio, at),
        None => f.read(s, &mut uio),
    }
}

/// Writes `buf` at `offset`, or at the file's own offset, which then advances. Returns how much
/// was written.
///
/// # Safety
/// `f` is a handle not yet closed, and `buf` is not null, readable for `len` bytes (at most
/// `isize::MAX`), unchanged meanwhile.
#[unsafe(no_mangle)]
pub(crate) unsafe fn abyss_file_write(
    s: &Sleepable,
    f: Handle,
    buf: *const u8,
    len: usize,
    offset: Option<i64>,
) -> Result<usize, Errno> {
    // SAFETY: the caller's contract.
    let (f, buf) = unsafe { (file(f), core::slice::from_raw_parts(buf, len)) };
    let mut uio = WriteBuf::new(buf);
    match offset {
        Some(at) => f.pwrite(s, &mut uio, at),
        None => f.write(s, &mut uio),
    }
}

/// The file's own offset.
///
/// # Safety
/// `f` is a handle not yet closed.
#[unsafe(no_mangle)]
pub(crate) unsafe fn abyss_file_offset(s: &Sleepable, f: Handle) -> i64 {
    // SAFETY: the caller's contract.
    let f = unsafe { file(f) };
    i64::try_from(*f.offset(s)).unwrap_or(i64::MAX)
}

/// The file's size and mode.
///
/// # Safety
/// `f` is a handle not yet closed.
#[unsafe(no_mangle)]
pub(crate) unsafe fn abyss_file_stat(s: &Sleepable, f: Handle) -> Result<(i64, u16), Errno> {
    // SAFETY: the caller's contract.
    let st = unsafe { file(f) }.stat(s)?;
    Ok((st.st_size, st.st_mode))
}

/// Which device's open `f` is: the address of the driver object behind it (`Open`, for a
/// driver that gives each open its own), or 0 for a file that is no device. Names an open for
/// the driver's own table, as `devfs_get_cdevpriv` finds the private data of a file.
///
/// # Safety
/// `f` is a handle not yet closed.
#[unsafe(no_mangle)]
pub(crate) unsafe fn abyss_file_device(f: Handle) -> usize {
    // SAFETY: the caller's contract.
    match unsafe { file(f) }.kind() {
        super::file::FileKind::Vnode(v) => v.device.as_ref().map_or(0, |d| d.ops.identity()),
        _ => 0,
    }
}

/// Puts the file's data on stable storage. `EINVAL` for one that is no vnode.
///
/// # Safety
/// `f` is a handle not yet closed.
#[unsafe(no_mangle)]
pub(crate) unsafe fn abyss_file_sync(s: &Sleepable, f: Handle) -> Result<(), Errno> {
    // SAFETY: the caller's contract.
    unsafe { file(f) }.vnode().ok_or(Errno::EINVAL)?.fsync(s)
}

/// Makes `len` bytes at `offset` of the file read as zeros (`fo_fspacectl`): a regular file
/// (`vn_fspacectl`) or shared memory (`shm_fspacectl`); `ENODEV` for any other, as
/// `vn_fspacectl` answers and `fo_fspacectl` does for a file with no such operation. Like
/// them, and unlike the system call's `fget_write`, it does not ask for `FWRITE`.
///
/// # Safety
/// `f` is a handle not yet closed.
#[unsafe(no_mangle)]
pub(crate) unsafe fn abyss_file_deallocate(
    s: &Sleepable,
    f: Handle,
    offset: u64,
    len: u64,
) -> Result<(), Errno> {
    // SAFETY: the caller's contract.
    let f = unsafe { file(f) };
    if let FileKind::Shm(m) = f.kind() {
        return m.deallocate(s, offset, len).map(drop);
    }
    let v = f.vnode().ok_or(Errno::ENODEV)?;
    if v.kind() != Kind::Regular {
        return Err(Errno::ENODEV);
    }
    v.deallocate(s, offset, len).map(drop)
}

/// Removes the file at the absolute `path`.
#[unsafe(no_mangle)]
pub(crate) fn abyss_file_unlink(s: &Sleepable, path: &[u8]) -> Result<(), Errno> {
    if path.first() != Some(&b'/') {
        return Err(Errno::EINVAL);
    }
    let cred = super::cred(s);
    // The root file system being mounted (a ZFS root's pool import) has no namespace to look in.
    if !super::ready() {
        return Err(Errno::ENOENT);
    }
    let root = super::root();
    let lookup = Lookup {
        start: &root,
        root: &root,
        follow: false,
        beneath: false,
        create: false,
        cred,
    };
    let parent = super::namespace().parent_of(s, &lookup, path)?;
    vfs::ops::remove(s, &parent.dir, &parent.name, cred, false)
}
