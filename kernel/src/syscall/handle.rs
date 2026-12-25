// SPDX-License-Identifier: BSD-2-Clause
//! Files by handle, for file servers in user space: `getfh`, `lgetfh`, `getfhat`, `fhopen`,
//! `fhstat`, `fhstatfs`, `fhlink`, `fhlinkat` and `fhreadlink`.
//!
//! A handle goes past every directory on the way to its file, so each call is the superuser's
//! alone, outside jails.
//!
//! Behavior reference: sys/kern/vfs_syscalls.c (`kern_getfhat`, `kern_fhopen`, `kern_fhstat`,
//! ...), release/15.2.0.

use alloc::sync::Arc;

use abi::errno::Errno;
use abi::fcntl::{AT_RESOLVE_BENEATH, AT_SYMLINK_NOFOLLOW, O_CREAT};
use abi::mount::{Fhandle, Fsid, Statfs};
use abi::stat::Stat;
use sched::Sleepable;
use vfs::{Mount, Vnode};

use super::path::{self, Opened, user_path};
use super::{SysResult, process, with_process};
use crate::cred::Priv;
use crate::fs::Walk;
use crate::uaccess::{self, UserPtr};

/// The handle at user address `at`, and the mount it is on (`vfs_busyfs`).
fn read(at: u64) -> Result<(Fhandle, Arc<Mount>), Errno> {
    let mut b = [0; Fhandle::SIZE];
    uaccess::copy_in(&mut b, at)?;
    let h = Fhandle::from_bytes(&b);
    let mounts = crate::fs::namespace().mounts();
    let m = mounts.into_iter().find(|m| m.fsid() == h.fsid.val);
    Ok((h, m.ok_or(Errno::ESTALE)?))
}

/// The file whose handle is at user address `at`.
fn file(s: &Sleepable, at: u64) -> Result<Arc<Vnode>, Errno> {
    let (h, m) = read(at)?;
    let _busy = m.try_busy().ok_or(Errno::ESTALE)?;
    m.fs().by_handle(s, &m, &h.fid)
}

/// `getfhat(fd, path, fhp, flags)`.
pub(super) fn getfhat(s: &Sleepable, fd: u64, path_ptr: u64, fhp: u64, flags: u64) -> SysResult {
    // An `int`.
    let flags = u32::try_from(flags & 0xffff_ffff).unwrap_or(0);
    if flags & !(AT_SYMLINK_NOFOLLOW | AT_RESOLVE_BENEATH) != 0 {
        return Err(Errno::EINVAL);
    }
    crate::fs::priv_check(Priv::VfsGetfh)?;
    let p = process()?;
    user_path!(path = path_ptr);
    let walk = Walk {
        follow: flags & AT_SYMLINK_NOFOLLOW == 0,
        beneath: flags & AT_RESOLVE_BENEATH != 0,
        create: false,
    };
    let v = path::at_vnode(s, &p, fd, path, walk, false, &crate::capsicum::rights::NO)?;
    let h = Fhandle {
        fsid: Fsid {
            val: v.mount().fsid(),
        },
        fid: v.mount().fs().handle(s, &v)?,
    };
    uaccess::copy_out(fhp, &h.to_bytes())?;
    Ok(0)
}

/// `fhopen(fhp, flags)`.
pub(super) fn fhopen(s: &Sleepable, fhp: u64, flags: u64) -> SysResult {
    crate::fs::priv_check(Priv::VfsFhopen)?;
    let flags = u32::try_from(flags & 0xffff_ffff).unwrap_or(0);
    if flags & O_CREAT != 0 {
        return Err(Errno::EINVAL);
    }
    path::check_mode(flags)?;
    let v = file(s, fhp)?;
    with_process(|p| path::open_found(s, p, v, flags, Opened::default()))
}

/// `fhstat(fhp, sb)`.
pub(super) fn fhstat(s: &Sleepable, fhp: u64, sb: u64) -> SysResult {
    crate::fs::priv_check(Priv::VfsFhstat)?;
    let v = file(s, fhp)?;
    let st = v.checked(s, v.stat(s))?;
    UserPtr::<Stat>::new(sb).write(&st)?;
    Ok(0)
}

/// `fhstatfs(fhp, buf)`.
pub(super) fn fhstatfs(s: &Sleepable, fhp: u64, buf: u64) -> SysResult {
    crate::fs::priv_check(Priv::VfsFhstatfs)?;
    let (h, m) = read(fhp)?;
    let st = {
        let _busy = m.try_busy().ok_or(Errno::ESTALE)?;
        m.fs().by_handle(s, &m, &h.fid)?;
        if !path::can_see_mount(&m) {
            return Err(Errno::ENOENT);
        }
        path::statfs_mount(s, &m)?
    };
    UserPtr::<Statfs>::new(buf).write(&st)?;
    Ok(0)
}

/// `fhlinkat(fhp, tofd, to)`.
pub(super) fn fhlinkat(s: &Sleepable, fhp: u64, fd: u64, to: u64) -> SysResult {
    crate::fs::priv_check(Priv::VfsGetfh)?;
    let v = file(s, fhp)?;
    super::fsops::link_of(s, &*process()?, &v, fd, to)
}

/// `fhreadlink(fhp, buf, bufsize)`.
pub(super) fn fhreadlink(s: &Sleepable, fhp: u64, buf: u64, bufsize: u64) -> SysResult {
    crate::fs::priv_check(Priv::VfsGetfh)?;
    if bufsize > i64::MAX as u64 {
        return Err(Errno::EINVAL);
    }
    let v = file(s, fhp)?;
    if v.kind() != vfs::Kind::Symlink {
        return Err(Errno::EINVAL);
    }
    path::readlink_of(s, &v, buf, bufsize)
}
