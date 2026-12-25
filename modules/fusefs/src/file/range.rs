// SPDX-License-Identifier: BSD-2-Clause
//! What concerns a part of a file and moves no data through the kernel: record locks, space
//! given and taken back, holes, copies, and where blocks are.
//!
//! Behavior reference: sys/fs/fuse/fuse_vnops.c, release/15.2.0.

use abi::errno::Errno;
use abi::fcntl::FREAD;
use fusefs_engine::agree::BLOCK;
use fusefs_engine::node::{Dirty, Use};
use fusefs_engine::wire::{Fields, Op, Request};
use sched::Sleepable;
use vfs::Advlock;
use vfs::lockf::{Lock, LockType, Owner};

use super::{File, user};
use crate::kernel;
use crate::session::Failure;

/// The end of a lock that runs to the end of the file.
const TO_THE_END: u64 = i64::MAX.cast_unsigned();

/// FALLOCATE's `mode`: the file keeps its size, and a hole takes the data's place
/// (`FUSE_FALLOC_FL_KEEP_SIZE | FUSE_FALLOC_FL_PUNCH_HOLE`).
const HOLE: u32 = 1 | 2;

/// `lseek`'s, the same for the daemon.
const SEEK_DATA: u32 = 3;
const SEEK_HOLE: u32 = 4;

/// The longest run of blocks the kernel moves at once (`maxphys`).
const RUN: u32 = (1 << 20) / BLOCK - 1;

impl File {
    /// `fuse_vnop_advlock`: `None` if the daemon keeps no locks.
    pub(crate) fn advlock(
        &self,
        s: &Sleepable,
        how: Advlock,
        pid: i32,
        start: u64,
        end: u64,
    ) -> Option<Result<Option<Lock>, Errno>> {
        if let Err(e) = self.alive() {
            return Some(Err(e));
        }
        if !self.shared.session.agreed().is_some_and(|a| a.posix_locks) {
            return None;
        }
        Some(self.lock(s, how, pid, start, end))
    }

    fn lock(
        &self,
        s: &Sleepable,
        how: Advlock,
        pid: i32,
        start: u64,
        end: u64,
    ) -> Result<Option<Lock>, Errno> {
        let kind = |ty| match ty {
            LockType::Shared => abi::fcntl::F_RDLCK,
            LockType::Exclusive => abi::fcntl::F_WRLCK,
        };
        let (op, ty) = match how {
            Advlock::Test(ty) => (Op::Getlk, kind(ty)),
            Advlock::Lock { ty, wait: false } => (Op::Setlk, kind(ty)),
            Advlock::Lock { ty, wait: true } => (Op::Setlkw, kind(ty)),
            Advlock::Unlock => (Op::Setlk, abi::fcntl::F_UNLCK),
        };
        let cred = kernel::cred();
        let h = {
            let mut st = self.state.lock();
            if matches!(how, Advlock::Lock { .. }) {
                // Whatever comes of it: closing the file asks for it back.
                st.lockers.insert(pid);
            }
            st.handles.any(Some(user(&cred))).ok_or(Errno::EBADF)?
        };
        let id = pid.cast_unsigned();
        let r = self
            .request(op, &cred, 48)?
            .u64(h.id)
            .u64(u64::from(id))
            .u64(start)
            .u64(end.min(TO_THE_END))
            .u32(i32::from(ty).cast_unsigned())
            .u32(id)
            .u32(0)
            .u32(0);
        let body = self.ask(s, r)?;
        let Advlock::Test(_) = how else {
            return Ok(None);
        };
        let mut f = Fields::new(&body);
        let (start, end) = (f.u64(), f.u64());
        let (found, holder) = (f.u32().cast_signed(), f.u32().cast_signed());
        let ty = if found == i32::from(abi::fcntl::F_UNLCK) {
            return Ok(None);
        } else if found == i32::from(abi::fcntl::F_RDLCK) {
            LockType::Shared
        } else {
            LockType::Exclusive
        };
        Ok(Some(Lock {
            owner: Owner::Process(holder),
            pid: holder,
            ty,
            start,
            // An end before the start is a daemon's nonsense: one byte then.
            end: if end >= TO_THE_END {
                u64::MAX
            } else {
                end.max(start)
            },
        }))
    }

    /// Process `pid` closes the file: its locks go (`closef`).
    pub(crate) fn drop_locks(&self, s: &Sleepable, pid: i32) {
        if self.state.lock().lockers.remove(&pid) {
            let _ = self.advlock(s, Advlock::Unlock, pid, 0, u64::MAX);
        }
    }

    /// One FALLOCATE; `false` if the daemon does not do it, here or anywhere.
    fn fallocate(&self, s: &Sleepable, offset: u64, len: u64, mode: u32) -> Result<bool, Errno> {
        if !self.may_have(Op::Fallocate) {
            return Ok(false);
        }
        let cred = kernel::cred();
        let h = self.handle(Use::Write, &cred)?;
        self.touch(Dirty {
            mtime: true,
            ctime: true,
            ..Dirty::default()
        });
        self.size(s, &cred)?;
        self.evict(s, offset..offset.saturating_add(len))?;
        let r = self
            .request(Op::Fallocate, &cred, 32)?
            .u64(h.id)
            .u64(offset)
            .u64(len)
            .u32(mode)
            .u32(0);
        match self.ask(s, r) {
            Ok(_) => {}
            Err(Failure::Daemon(Errno::ENOSYS)) => {
                self.shared.session.set_lacks(Op::Fallocate);
                return Ok(false);
            }
            // Not this way, or not with this file.
            Err(Failure::Daemon(Errno::EOPNOTSUPP)) => return Ok(false),
            Err(f) => return Err(f.into()),
        }
        self.state.lock().known.told(false);
        self.clear_suid(s, &cred);
        Ok(true)
    }

    /// `fuse_vnop_allocate`; `limit` is `RLIMIT_FSIZE`'s word on where it ends.
    pub(crate) fn allocate(
        &self,
        s: &Sleepable,
        offset: u64,
        len: u64,
        limit: impl FnOnce(u64) -> Result<(), Errno>,
    ) -> Result<(), Errno> {
        self.alive()?;
        if self.read_only() {
            return Err(Errno::EROFS);
        }
        if !self.may_have(Op::Fallocate) {
            return Err(Errno::EINVAL);
        }
        let end = offset.saturating_add(len);
        limit(end)?;
        if !self.fallocate(s, offset, len, 0)? {
            return Err(Errno::EINVAL);
        }
        self.reach(end);
        Ok(())
    }

    /// `fuse_vnop_deallocate`: `None` if the daemon makes no holes, and zeros must do.
    pub(crate) fn punch(&self, s: &Sleepable, offset: u64, len: u64) -> Option<Result<(), Errno>> {
        if let Err(e) = self.alive() {
            return Some(Err(e));
        }
        match self.fallocate(s, offset, len, HOLE) {
            Ok(true) => Some(Ok(())),
            Ok(false) => None,
            Err(e) => Some(Err(e)),
        }
    }

    /// `fuse_vnop_copy_file_range`, to `to`, of the same mount: `Ok(None)` if the daemon copies
    /// nothing.
    pub(crate) fn copy_to(
        &self,
        s: &Sleepable,
        from: u64,
        to: &Self,
        at: u64,
        len: u64,
    ) -> Result<Option<u64>, Errno> {
        if !self.may_have(Op::CopyFileRange) {
            return Ok(None);
        }
        self.alive()?;
        let cred = kernel::cred();
        let h = self.handle(Use::Read, &cred)?;
        let out = to.handle(Use::Write, &cred)?;
        to.size(s, &cred)?;
        // What the kernel holds of what is copied, the daemon must have.
        self.write_out(s)?;
        to.evict(s, at..at.saturating_add(len))?;
        let r = self
            .request(Op::CopyFileRange, &cred, 56)?
            .u64(h.id)
            .u64(from)
            .u64(to.id)
            .u64(out.id)
            .u64(at)
            .u64(len)
            .u64(0);
        let Some(body) = self.ask_if_there(s, Op::CopyFileRange, r)? else {
            return Ok(None);
        };
        // No more than was asked for, whatever the daemon says.
        let done = u64::from(Fields::new(&body).u32()).min(len);
        to.clear_suid(s, &cred);
        to.reach(at.saturating_add(done));
        self.touch(Dirty {
            atime: true,
            ..Dirty::default()
        });
        to.touch(Dirty {
            mtime: true,
            ctime: true,
            ..Dirty::default()
        });
        Ok(Some(done))
    }

    /// The daemon made the file reach `end`.
    fn reach(&self, end: u64) {
        let mut st = self.state.lock();
        if end > st.known.last().size {
            st.known.resize(end);
            self.sized(end);
            st.known.changed = sched::now_ns();
            st.known.dirty.size = false;
        }
    }

    /// `fuse_vnop_do_lseek`: `None` if the daemon does not know its holes.
    pub(super) fn seek(
        &self,
        s: &Sleepable,
        offset: u64,
        data: bool,
    ) -> Result<Option<u64>, Errno> {
        self.alive()?;
        let session = &self.shared.session;
        if !session.may_have(Op::Lseek) {
            return Ok(None);
        }
        let cred = kernel::cred();
        let h = self.handle(Use::Read, &cred)?;
        let r = self
            .request(Op::Lseek, &cred, 24)?
            .u64(h.id)
            .u64(offset)
            .u32(if data { SEEK_DATA } else { SEEK_HOLE })
            .u32(0);
        let r = self.ask_if_there(s, Op::Lseek, r);
        // `ENXIO`: it looked, and there is none before the end.
        if matches!(r, Ok(Some(_)) | Err(Errno::ENXIO)) {
            session.set_has(Op::Lseek);
        }
        match r?.map(|b| Fields::new(&b).u64()) {
            // An `off_t`.
            Some(at) if i64::try_from(at).is_err() => Err(Errno::EOVERFLOW),
            at => Ok(at),
        }
    }

    /// `_PC_MIN_HOLE_SIZE`: 1 if the daemon tells holes, for want of a way to ask how small
    /// they may be; `EINVAL` if it does not.
    pub(super) fn least_hole(&self, s: &Sleepable) -> Result<i64, Errno> {
        let session = &self.shared.session;
        let known = || session.has(Op::Lseek) || !session.may_have(Op::Lseek);
        let mut said = Ok(None);
        if !known() {
            said = self.seek(s, 0, true);
            if said == Err(Errno::EBADF) {
                // Nobody has it open for reading: for this once.
                let cred = kernel::cred();
                let before = self.state.lock().handles.all().len();
                self.open_handle(s, FREAD, &cred)?;
                said = self.seek(s, 0, true);
                let mine = {
                    let mut st = self.state.lock();
                    (st.handles.all().len() > before)
                        .then(|| st.handles.take_one(Use::Read, user(&cred)))
                        .flatten()
                };
                if let Some(h) = mine {
                    self.release(s, h);
                }
            }
        }
        if session.has(Op::Lseek) {
            Ok(1)
        } else if !session.may_have(Op::Lseek) {
            Err(Errno::EINVAL)
        } else {
            said.and(Err(Errno::EINVAL))
        }
    }

    /// `fuse_vnop_bmap`: the runs are guesses, as the protocol has none.
    pub(crate) fn block_map(&self, s: &Sleepable, n: u64) -> Result<(u64, u32, u32), Errno> {
        self.alive()?;
        let session = &self.shared.session;
        let cred = kernel::cred();
        let most = session.agreed().map_or(0, |a| a.readahead).min(RUN);
        let run = |n: u64| u32::try_from(n).unwrap_or(u32::MAX).min(most);
        let size = {
            let st = self.state.lock();
            st.known.sized().then_some(st.known.last().size)
        };
        let after = match size {
            _ if most == 0 => 0,
            Some(z) => run((z / u64::from(BLOCK)).saturating_sub(n).saturating_sub(1)),
            None => self.size(s, &cred).map_or(0, |z| {
                run((z / u64::from(BLOCK)).saturating_sub(n).saturating_sub(1))
            }),
        };
        let made_up = n.wrapping_mul(u64::from(BLOCK) / 512);
        let mut at = made_up;
        if session.may_have(Op::Bmap) {
            let r: Request = self.request(Op::Bmap, &cred, 16)?.u64(n).u32(BLOCK).u32(0);
            if let Some(b) = self.ask_if_there(s, Op::Bmap, r)? {
                at = Fields::new(&b).u64();
            }
        }
        Ok((at, after, run(n)))
    }
}
