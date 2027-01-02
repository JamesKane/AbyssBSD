// SPDX-License-Identifier: BSD-2-Clause
//! The virtual file system (docs/storage/vfs.md): vnodes, the mounts they belong
//! to, the name cache, path lookup across mounts, and the generic layer's
//! operations, plus the file systems that need nothing from the kernel
//! (tmpfs, and the fixed trees of tarfs and the boot devfs).
//!
//! - [`Vnode`]: one in-core file, its node behind a shared/exclusive lock
//!   ([`vnode`]); [`VnodeUse`] marks it in use.
//! - [`Mount`] and [`FileSystem`]: a mounted instance and its type's
//!   operations, with the table of in-core vnodes ([`mount`]).
//! - [`node`]: what a file system implements, by kind.
//! - [`cache`]: the name cache; [`namei`]: path lookup.
//! - [`ops`]: create, remove, link, rename, and setattr with FreeBSD's
//!   rules, and `getdirentries` packing.
//!
//! Data moves through a [`Uio`], FreeBSD's `struct uio`: the caller's
//! buffers, which the kernel backs with user memory and tests with slices.
//!
//! Behavior reference: sys/kern/vfs_*.c.

#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]
#![deny(unsafe_code)]

extern crate alloc;

pub mod acl;
pub mod acl_nfs4;
pub mod cache;
pub mod devfsrule;
pub mod devices;
pub mod inotify;
pub mod lockf;
pub mod mount;
pub mod namei;
pub mod node;
pub mod nullfs;
pub mod ops;
pub mod pagecache;
pub mod pager;
pub mod rangelock;
pub mod tarfs;
pub mod tmpfs;
pub mod tree;
pub mod types;
pub mod vnode;

use abi::errno::Errno;
use abi::time::Timespec;

pub use event;
pub use mount::{
    Advlock, Busy, Carried, FileSystem, FsStats, Mount, MountInfo, Opening, Rename, type_num,
};
pub use node::{
    Attr, CharDevice, Create, D_DISK, D_TTY, Device, DeviceNode, DirEntry, DirectoryNode, IoFlags,
    Kind, Made, NewNode, Node, NodeOps, RegularNode, SetAttr, SymlinkNode,
};
pub use ops::Cred;
pub use vnode::{State, Vnode, VnodeUse};

/// A vnode's identity: its file system and inode number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId {
    pub fs: u64,
    pub ino: u64,
}

/// Ownership, permissions, and the modification time, for building fixed
/// trees ([`tree`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Meta {
    /// Permission bits (`ALLPERMS`).
    pub perm: u16,
    pub uid: u32,
    pub gid: u32,
    pub mtime: Timespec,
}

impl Meta {
    /// Owned by root with permissions `perm`, modified at `mtime`.
    #[must_use]
    pub const fn root(perm: u16, mtime: Timespec) -> Self {
        Self {
            perm,
            uid: 0,
            gid: 0,
            mtime,
        }
    }
}

/// The clock file systems stamp times with; the kernel sets it at boot
/// (host tests leave it: times are 0).
static CLOCK: sync::Once<fn() -> Timespec> = sync::Once::new();

/// Sets the clock [`now`] reads (once).
pub fn set_clock(f: fn() -> Timespec) {
    let _ = CLOCK.set(f);
}

/// The kernel's check of a write's end against the writer's `RLIMIT_FSIZE`.
static FSIZE: sync::Once<fn(u64) -> Result<(), Errno>> = sync::Once::new();

/// Sets what [`rlimit_fsize`] checks with (once).
pub fn set_rlimit_fsize(f: fn(u64) -> Result<(), Errno>) {
    let _ = FSIZE.set(f);
}

/// `vn_rlimit_fsize` for a write by the running thread ending at `end`: `EFBIG`, with
/// `SIGXFSZ` sent, if it would cross the writer's `RLIMIT_FSIZE`
/// ([`FileSystem::limits_writes`](crate::mount::FileSystem::limits_writes)).
///
/// # Errors
/// `EFBIG` past the limit.
pub fn rlimit_fsize(end: u64) -> Result<(), Errno> {
    FSIZE.get().map_or(Ok(()), |f| f(end))
}

/// The page operations of the kernel's memory, which a file system's VM objects need; the
/// kernel sets them at boot, for file systems in modules (docs/storage/vfs.md §16, K2).
static PAGE_OPS: sync::Once<&'static dyn vm::object::PageOps> = sync::Once::new();

/// Sets what [`page_ops`] gives (once).
pub fn set_page_ops(ops: &'static dyn vm::object::PageOps) {
    let _ = PAGE_OPS.set(ops);
}

/// The kernel's page operations, for [`vm::object::Object::with_pager`]; `None` before boot sets
/// them (and in host tests).
#[must_use]
pub fn page_ops() -> Option<&'static dyn vm::object::PageOps> {
    PAGE_OPS.get().copied()
}

/// The time now, for file times (FreeBSD's `vfs_timestamp`).
#[must_use]
pub fn now() -> Timespec {
    CLOCK.get().map_or(Timespec::default(), |f| f())
}

/// The caller's side of a transfer (FreeBSD's `struct uio`).
pub trait Uio {
    /// Bytes still to move.
    fn resid(&self) -> usize;
    /// Moves the start of `data` to the caller (a read); returns how much
    /// went, at most [`resid`](Self::resid).
    fn copy_out(&mut self, data: &[u8]) -> Result<usize, Errno>;
    /// Fills the start of `buf` from the caller (a write); returns how
    /// much came, at most [`resid`](Self::resid).
    fn copy_in(&mut self, buf: &mut [u8]) -> Result<usize, Errno>;
    /// [`copy_out`](Self::copy_out) of a page's bytes, which may be
    /// changing meanwhile and so are not a slice.
    fn copy_out_page(&mut self, page: vm::object::PageBytes<'_>) -> Result<usize, Errno>;
    /// [`copy_in`](Self::copy_in) to a page's bytes.
    fn copy_in_page(&mut self, page: vm::object::PageBytes<'_>) -> Result<usize, Errno>;
    /// Copies that do not fault (docs/storage/vfs.md §16, K6; FreeBSD's `vm_fault_disable_pagefaults`
    /// around `vn_io_fault`'s first try): a copy that would stops short, what moved kept, and
    /// [`stopped`](Self::stopped) says so. A buffer in kernel memory never faults: the default
    /// does nothing.
    fn set_no_fault(&mut self, _on: bool) {}
    /// Whether a copy without faults stopped at a page that was not there; cleared by reading.
    fn stopped(&mut self) -> bool {
        false
    }
    /// Remembers the position, for [`restore`](Self::restore): a copy that must leave the
    /// transfer where it was (FreeBSD's `zfs_uiocopy`, which copies from a clone of the
    /// `uio`). False if this transfer cannot, which leaves nothing remembered.
    fn mark(&mut self) -> bool {
        false
    }
    /// Goes back to where [`mark`](Self::mark) was, forgetting it.
    fn restore(&mut self) {}
    /// Forgets what [`mark`](Self::mark) remembered, staying where it is.
    fn unmark(&mut self) {}
    /// Brings in the pages of the transfer's next piece: what is left of the buffer it is in,
    /// `max` bytes at most, for writing when `write` (a read's buffer); its length, or
    /// `EFAULT` where a page cannot be had (`vm_fault_quick_hold_pages`). A buffer in kernel
    /// memory is all there: the default gives the piece without looking.
    fn prefault(
        &mut self,
        _s: &sched::Sleepable,
        _write: bool,
        max: usize,
    ) -> Result<usize, Errno> {
        Ok(self.resid().min(max))
    }
    /// Where the transfer's next piece lies, if that is memory of the
    /// program running now: its address and length. `None` (a buffer in
    /// kernel memory, or a transfer something watches) is copied.
    fn user_piece(&self) -> Option<(u64, usize)> {
        None
    }
    /// Goes past `n` bytes of the piece [`user_piece`](Self::user_piece)
    /// gave, moved without this transfer's copies.
    fn advance(&mut self, _n: usize) {}
}

/// A [`Uio`] cut to its first `left` bytes.
pub struct Limited<'a> {
    pub uio: &'a mut dyn Uio,
    pub left: usize,
    /// `left` at [`Uio::mark`].
    pub marked: usize,
}

impl core::fmt::Debug for Limited<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Limited")
            .field("left", &self.left)
            .finish_non_exhaustive()
    }
}

impl Uio for Limited<'_> {
    fn resid(&self) -> usize {
        self.uio.resid().min(self.left)
    }

    fn copy_out(&mut self, data: &[u8]) -> Result<usize, Errno> {
        let n = data.len().min(self.left);
        let n = self.uio.copy_out(&data[..n])?;
        self.left -= n;
        Ok(n)
    }

    fn copy_in(&mut self, buf: &mut [u8]) -> Result<usize, Errno> {
        let n = buf.len().min(self.left);
        let n = self.uio.copy_in(&mut buf[..n])?;
        self.left -= n;
        Ok(n)
    }

    fn copy_out_page(&mut self, page: vm::object::PageBytes<'_>) -> Result<usize, Errno> {
        let n = page.len().min(self.left);
        let n = self.uio.copy_out_page(page.sub(0, n))?;
        self.left -= n;
        Ok(n)
    }

    fn copy_in_page(&mut self, page: vm::object::PageBytes<'_>) -> Result<usize, Errno> {
        let n = page.len().min(self.left);
        let n = self.uio.copy_in_page(page.sub(0, n))?;
        self.left -= n;
        Ok(n)
    }

    fn set_no_fault(&mut self, on: bool) {
        self.uio.set_no_fault(on);
    }

    fn stopped(&mut self) -> bool {
        self.uio.stopped()
    }

    fn prefault(&mut self, s: &sched::Sleepable, write: bool, max: usize) -> Result<usize, Errno> {
        self.uio.prefault(s, write, max.min(self.left))
    }

    fn mark(&mut self) -> bool {
        self.marked = self.left;
        self.uio.mark()
    }

    fn restore(&mut self) {
        self.left = self.marked;
        self.uio.restore();
    }

    fn unmark(&mut self) {
        self.uio.unmark();
    }
}

/// A [`Uio`] over a kernel buffer, for reads (`copy_out` fills it).
#[derive(Debug)]
pub struct ReadBuf<'a> {
    buf: &'a mut [u8],
    done: usize,
}

impl<'a> ReadBuf<'a> {
    #[must_use]
    pub const fn new(buf: &'a mut [u8]) -> Self {
        Self { buf, done: 0 }
    }

    /// The bytes read so far.
    #[must_use]
    pub fn filled(&self) -> &[u8] {
        &self.buf[..self.done]
    }
}

impl Uio for ReadBuf<'_> {
    fn resid(&self) -> usize {
        self.buf.len() - self.done
    }

    fn copy_out(&mut self, data: &[u8]) -> Result<usize, Errno> {
        let n = data.len().min(self.resid());
        self.buf[self.done..self.done + n].copy_from_slice(&data[..n]);
        self.done += n;
        Ok(n)
    }

    fn copy_in(&mut self, _: &mut [u8]) -> Result<usize, Errno> {
        Err(Errno::EINVAL)
    }

    fn copy_out_page(&mut self, page: vm::object::PageBytes<'_>) -> Result<usize, Errno> {
        let n = page.len().min(self.resid());
        page.sub(0, n).read(&mut self.buf[self.done..self.done + n]);
        self.done += n;
        Ok(n)
    }

    fn copy_in_page(&mut self, _: vm::object::PageBytes<'_>) -> Result<usize, Errno> {
        Err(Errno::EINVAL)
    }
}

/// A [`Uio`] over a kernel buffer, for writes (`copy_in` drains it).
#[derive(Debug)]
pub struct WriteBuf<'a> {
    buf: &'a [u8],
    done: usize,
    marked: usize,
}

impl<'a> WriteBuf<'a> {
    #[must_use]
    pub const fn new(buf: &'a [u8]) -> Self {
        Self {
            buf,
            done: 0,
            marked: 0,
        }
    }
}

impl Uio for WriteBuf<'_> {
    fn resid(&self) -> usize {
        self.buf.len() - self.done
    }

    fn copy_out(&mut self, _: &[u8]) -> Result<usize, Errno> {
        Err(Errno::EINVAL)
    }

    fn copy_in(&mut self, buf: &mut [u8]) -> Result<usize, Errno> {
        let n = buf.len().min(self.resid());
        buf[..n].copy_from_slice(&self.buf[self.done..self.done + n]);
        self.done += n;
        Ok(n)
    }

    fn copy_out_page(&mut self, _: vm::object::PageBytes<'_>) -> Result<usize, Errno> {
        Err(Errno::EINVAL)
    }

    fn copy_in_page(&mut self, page: vm::object::PageBytes<'_>) -> Result<usize, Errno> {
        let n = page.len().min(self.resid());
        page.write(&self.buf[self.done..self.done + n]);
        self.done += n;
        Ok(n)
    }

    fn mark(&mut self) -> bool {
        self.marked = self.done;
        true
    }

    fn restore(&mut self) {
        self.done = self.marked;
    }
}

/// What modules import from this crate that only it can name (docs/drivers/modules.md §5.3).
pub fn exports() {
    export::keep!(
        crate::mount::std_pathconf,
        crate::mount::Mount::try_busy,
        <crate::mount::FsRef as core::ops::Deref>::deref,
        crate::mount::Mount::fs,
        crate::mount::Mount::flags,
        crate::mount::Mount::on,
        crate::mount::Mount::read_only,
        crate::node::Kind::ifmt,
        crate::ops::access_perm,
    );
}

#[cfg(test)]
mod tests;
