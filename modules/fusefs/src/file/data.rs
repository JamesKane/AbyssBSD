// SPDX-License-Identifier: BSD-2-Clause
//! A regular file's data: straight from the daemon, or through the page cache.
//!
//! The cache is in pages, as every file's here; it is filled in blocks of 64 KiB, as FreeBSD's
//! buffer cache fills it, for the daemon to see the same requests. A file whose size changed
//! behind the kernel's back loses what is cached, but not at once: the change may be noticed
//! where pages cannot be taken away (a page being filled). It is marked, and
//! [`settled`](File::settled) by the next operation.
//!
//! Behavior reference: sys/fs/fuse/fuse_io.c, fuse_vnops.c (`fuse_vnop_read`,
//! `fuse_vnop_write`, `fuse_inval_buf_range`) and fuse_node.c (`fuse_vnode_setsize`,
//! `fuse_vnode_savesize`), release/15.2.0.

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ops::Range;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use abi::errno::Errno;
use fusefs_engine::agree::{BLOCK, CacheMode};
use fusefs_engine::node::{Dirty, Handle, OPEN_DIRECT_IO, Use};
use fusefs_engine::wire::{Fields, Op};
use sched::Sleepable;
use sync::PreemptLock;
use vfs::node::IoFlags;
use vfs::pager::Detachable;
use vfs::{Cred, Uio, pagecache};
use vm::object::{Object, PageIndex, Pager, PagerError};

use super::{File, user};
use crate::kernel;
use crate::session::Warning;

const PAGE: u64 = 4096;
const PAGE_BYTES: usize = 4096;
const BLOCK_BYTES: u64 = BLOCK as u64;
/// The most the kernel moves at once (`maxphys`).
const MOST: u64 = 1 << 20;
/// WRITE's flag for data whose writer is not known for sure (`FUSE_WRITE_CACHE`).
const WRITE_CACHE: u32 = 1;

/// What is cached of a file.
#[derive(Default)]
pub(super) struct Data {
    /// Its pages, from the first open on, and the way to take the pager back.
    object: PreemptLock<Option<(Arc<Object>, Arc<Detachable>)>>,
    /// The vnode went, and the pages with it: none are made again. Changes under `object`'s
    /// lock.
    ended: AtomicBool,
    /// The size known, where no lock may be taken.
    size: AtomicU64,
    /// Moves when what the daemon has may have changed: what was read before is not cached.
    stamp: AtomicU64,
}

/// What a file's [`State`](super::State) has of its cached data.
#[derive(Default)]
pub(super) struct Cached {
    /// The size changed behind it: nothing cached holds.
    pub(super) stale: bool,
    /// A write that waited failed, and who is to be told (`fsync`).
    pub(super) error: Option<Errno>,
    /// The data written in order and not sent yet.
    run: Range<u64>,
    /// How much of it makes a request.
    window: u64,
    /// When the syncer first saw data that waits ([`File::sync_aged`]).
    waits_since: Option<u64>,
    /// Who wrote last, for the daemon.
    writer: Option<Arc<Cred>>,
}

impl Cached {
    fn set_writer(&mut self, cred: &Cred) {
        let same = |c: &Arc<Cred>| {
            [c.uid, c.gid, c.ruid, c.rgid] == [cred.uid, cred.gid, cred.ruid, cred.rgid]
        };
        if !self.writer.as_ref().is_some_and(same) {
            self.writer = Some(Arc::new(cred.clone()));
        }
    }
}

/// The pages of a file, for the VM.
struct DataPager(Arc<File>);

/// Part of a transfer.
struct Part<'a> {
    of: &'a mut dyn Uio,
    left: usize,
}

impl Uio for Part<'_> {
    fn resid(&self) -> usize {
        self.of.resid().min(self.left)
    }

    fn copy_out(&mut self, data: &[u8]) -> Result<usize, Errno> {
        let n = self.of.copy_out(&data[..data.len().min(self.left)])?;
        self.left -= n;
        Ok(n)
    }

    fn copy_in(&mut self, buf: &mut [u8]) -> Result<usize, Errno> {
        let n = buf.len().min(self.left);
        let n = self.of.copy_in(&mut buf[..n])?;
        self.left -= n;
        Ok(n)
    }

    fn copy_out_page(&mut self, page: vm::object::PageBytes<'_>) -> Result<usize, Errno> {
        let n = page.len().min(self.left);
        let n = self.of.copy_out_page(page.sub(0, n))?;
        self.left -= n;
        Ok(n)
    }

    fn copy_in_page(&mut self, page: vm::object::PageBytes<'_>) -> Result<usize, Errno> {
        let n = page.len().min(self.left);
        let n = self.of.copy_in_page(page.sub(0, n))?;
        self.left -= n;
        Ok(n)
    }
}

fn block_of(at: u64) -> u64 {
    at / BLOCK_BYTES * BLOCK_BYTES
}

/// The pages that hold the bytes `r`.
fn pages(r: &Range<u64>) -> Range<PageIndex> {
    r.start / PAGE..r.end.div_ceil(PAGE)
}

/// Whether `o` has every page of the bytes `r`.
fn holds(o: &Object, r: &Range<u64>) -> bool {
    pages(r).all(|i| o.resident_page(i).is_some())
}

impl File {
    /// The file's pages, if it has been opened.
    pub(super) fn cached(&self) -> Option<Arc<Object>> {
        let held = self.data.object.lock();
        held.as_ref().map(|(o, _)| Arc::clone(o))
    }

    /// The file's pages, made at the first need (`fuse_vnode_open`'s `vnode_create_vobject`).
    pub(super) fn object(self: &Arc<Self>, s: &Sleepable) -> Option<Arc<Object>> {
        if let Some(o) = self.cached() {
            return Some(o);
        }
        // For its size, which the object is to have; one unknown is asked for again.
        let _ = self.getattr(s, &kernel::cred());
        let ops = vfs::page_ops()?;
        let made = Detachable::with_object(ops, Arc::new(DataPager(Arc::clone(self))));
        let mut held = self.data.object.lock();
        if let Some((o, _)) = held.as_ref() {
            // Another thread made one meanwhile: this one goes, after the lock.
            let o = Arc::clone(o);
            drop(held);
            drop(made);
            return Some(o);
        }
        if self.data.ended.load(Ordering::Acquire) {
            // An open that waited while the daemon gave the number to another file.
            drop(held);
            drop(made);
            return None;
        }
        let o = Arc::clone(&made.0);
        *held = Some(made);
        Some(o)
    }

    /// The size known is `size` now: for the pager.
    pub(super) fn sized(&self, size: u64) {
        self.data.size.store(size, Ordering::Release);
    }

    fn cache_mode(&self) -> CacheMode {
        let agreed = self.shared.session.agreed();
        agreed.map_or(CacheMode::Uncached, |a| a.cache)
    }

    /// Whether a transfer with these flags goes past the cache.
    fn goes_direct(&self, io: IoFlags) -> bool {
        io.has(IoFlags::DIRECT)
            || self.state.lock().direct
            || self.cache_mode() == CacheMode::Uncached
    }

    /// What was read before now is not to be cached.
    fn moved(&self) {
        self.data.stamp.fetch_add(1, Ordering::AcqRel);
    }

    /// Drops what the daemon changed behind the cache (`fuse_vnode_setsize`). What was written
    /// and not sent yet stays, up to the file's end. Not to be called where a map or a page is
    /// held.
    pub(crate) fn settled(&self, s: &Sleepable) {
        let size = {
            let mut st = self.state.lock();
            if !core::mem::take(&mut st.cached.stale) {
                return;
            }
            st.known.last().size
        };
        self.moved();
        if let Some(o) = self.cached() {
            pagecache::resize(s, &o, u64::MAX, size);
            o.remove_clean(s, 0, PageIndex::MAX);
        }
    }

    /// Writes what waits and drops what is cached (`fuse_io_invalbuf`).
    pub(crate) fn invalidate(&self, s: &Sleepable) {
        self.moved();
        if let Some(o) = self.cached() {
            if o.dirty_pages() > 0 {
                // With an FSYNC, as `bufobj_invalbuf` does it. Not waiting for a write-out under
                // way, whose dirty pages stay: the caller may be the daemon that it waits for.
                let _ = o.sync(0, PageIndex::MAX);
                let _ = self.fsync(s, false);
            }
            o.remove_clean(s, 0, PageIndex::MAX);
        }
    }

    /// Writes what waits (`fuse_io_flushbuf`).
    pub(super) fn write_out(&self, s: &Sleepable) -> Result<(), Errno> {
        match self.cached() {
            Some(o) => o.sync_waiting(s, 0, PageIndex::MAX).map_err(|_| Errno::EIO),
            None => Ok(()),
        }
    }

    /// Writes what waits, if there is any, and has the daemon keep it (`vfs_stdsync`).
    pub(crate) fn sync(&self, s: &Sleepable) -> Result<(), Errno> {
        if self.cached().is_none_or(|o| o.dirty_pages() == 0) {
            return Ok(());
        }
        self.write_out(s)?;
        self.fsync(s, false)
    }

    /// The syncer came by: what has waited since `before` is written.
    pub(crate) fn sync_aged(&self, s: &Sleepable, before: u64) {
        let dirty = self.cached().is_some_and(|o| o.dirty_pages() > 0);
        let due = {
            let since = &mut self.state.lock().cached.waits_since;
            match *since {
                // Counted from the first time it is seen: a mapping writes unheard.
                None if dirty => {
                    *since = Some(sched::now_ns());
                    false
                }
                Some(t) if dirty && t > before => false,
                _ => {
                    *since = None;
                    dirty
                }
            }
        };
        if due {
            // What fails is told by the next `fsync`.
            let _ = self.sync(s);
        }
    }

    /// Before the daemon itself changes the bytes `r`: no block with any of them stays, and
    /// what was written to the others in the first and last block is sent
    /// (`fuse_inval_buf_range`).
    pub(super) fn evict(&self, s: &Sleepable, r: Range<u64>) -> Result<(), Errno> {
        self.settled(s);
        self.moved();
        let Some(o) = self.cached() else {
            return Ok(());
        };
        let first = block_of(r.start);
        let end = r.end.div_ceil(BLOCK_BYTES).saturating_mul(BLOCK_BYTES);
        let last = block_of(r.end);
        for (partly, block) in [(first != r.start, first), (last != r.end, last)] {
            if partly {
                let p = pages(&(block..block.saturating_add(BLOCK_BYTES)));
                // Waiting for a write-out under way: what is left to it goes from the cache below.
                o.sync_waiting(s, p.start, p.end).map_err(|_| Errno::EIO)?;
            }
        }
        let p = pages(&(first..end));
        o.deallocate(s, p.start, p.end);
        Ok(())
    }

    /// Reads up to `len` bytes at `at` (`fuse_read_directbackend`), giving `out` each answer;
    /// how many came. Fewer than asked for are the last.
    fn receive(
        &self,
        s: &Sleepable,
        cred: &Cred,
        h: Handle,
        at: u64,
        len: usize,
        out: &mut dyn FnMut(Vec<u8>) -> Result<(), Errno>,
    ) -> Result<usize, Errno> {
        let most = self.shared.session.options().map_or(BLOCK, |o| o.max_read);
        // What one answer may be: the kernel holds it whole.
        let most = (most as usize).clamp(1, 1 << 20);
        let mut done = 0;
        while done < len {
            let n = (len - done).min(most);
            // Bounded by `most`.
            #[allow(clippy::cast_possible_truncation)]
            let mut r = self
                .request(Op::Read, cred, 40)?
                .asking(n)
                .u64(h.id)
                .u64(at.saturating_add(done as u64))
                .u32(n as u32)
                .u32(0)
                .u64(0);
            // As long for the versions that do not know the flags, as FreeBSD sends it.
            let known = self.version_has(9);
            r = r.u32(if known { h.usage.flags() } else { 0 }).u32(0);
            let body = self.ask(s, r)?;
            let got = body.len();
            out(body)?;
            done += got;
            if got < n {
                break;
            }
        }
        Ok(done)
    }

    /// Reads the bytes `r`, from the start of a block on, and caches those that are not yet
    /// (`fuse_io_strategy`). Past what the daemon has they are zeros. How many it had: fewer
    /// than asked for mean that the file is shorter now, unless the kernel made it longer
    /// itself.
    fn load(&self, s: &Sleepable, cred: &Cred, r: &Range<u64>) -> Result<(Vec<u8>, u64), Errno> {
        let h = {
            let st = self.state.lock();
            let who = Some(user(cred));
            // To write a part of a block opened for writing only, it is read first: the
            // protocol allows that.
            st.handles
                .serving(Use::Read, who)
                .or_else(|| st.handles.exact(Use::Write, who))
                .or_else(|| st.handles.exact(Use::Execute, who))
                .ok_or(Errno::EBADF)?
        };
        let stamp = self.data.stamp.load(Ordering::Acquire);
        let len = usize::try_from(r.end - r.start).map_err(|_| Errno::EINVAL)?;
        let mut data = Vec::new();
        let got = self.receive(s, cred, h, r.start, len, &mut |b| {
            if data.is_empty() {
                data = b;
            } else {
                data.try_reserve(b.len()).map_err(|_| Errno::ENOMEM)?;
                data.extend_from_slice(&b);
            }
            Ok(())
        })?;
        data.try_reserve_exact(len - got)
            .map_err(|_| Errno::ENOMEM)?;
        data.resize(len, 0);
        let mut valid = r.end;
        if got < len {
            let mut st = self.state.lock();
            if !st.known.dirty.size {
                // The daemon cut it: its size is asked for again.
                st.known.forget();
                valid = r.start + got as u64;
            }
        }
        if let Some(o) = self.cached() {
            for (i, bytes) in pages(r).zip(data.chunks(PAGE_BYTES)) {
                if o.resident_page(i).is_some() {
                    continue;
                }
                let new = o.alloc_filled(&mut |p| {
                    let (head, tail) = p.split_at_mut(bytes.len());
                    head.copy_from_slice(bytes);
                    tail.fill(0);
                });
                match new {
                    Some(p) => o.offer(i, p, stamp),
                    // Read again when it is wanted.
                    None => break,
                }
            }
        }
        Ok((data, valid))
    }

    /// `fuse_vnop_read`.
    pub(super) fn read(
        self: &Arc<Self>,
        s: &Sleepable,
        offset: u64,
        uio: &mut dyn Uio,
        io: IoFlags,
    ) -> Result<usize, Errno> {
        self.alive()?;
        self.settled(s);
        let cred = kernel::cred();
        let h = self.handle(Use::Read, &cred)?;
        self.touch(Dirty {
            atime: true,
            ..Dirty::default()
        });
        if !self.goes_direct(io)
            && let Some(o) = self.object(s)
        {
            return self.read_cached(s, &cred, &o, offset, uio, io);
        }
        let len = uio.resid();
        self.receive(s, &cred, h, offset, len, &mut |body| {
            let mut at = 0;
            while at < body.len() {
                match uio.copy_out(&body[at..])? {
                    0 => return Err(Errno::EFAULT),
                    m => at += m,
                }
            }
            Ok(())
        })
    }

    /// `fuse_read_biobackend`.
    fn read_cached(
        &self,
        s: &Sleepable,
        cred: &Cred,
        o: &Arc<Object>,
        offset: u64,
        uio: &mut dyn Uio,
        io: IoFlags,
    ) -> Result<usize, Errno> {
        let size = self.size(s, cred)?;
        // It may be another than the cache was filled with.
        self.settled(s);
        let ahead = self.shared.session.agreed().map_or(0, |a| a.readahead);
        let clusters = !self.mounted_with(abi::mount::MNT_NOCLUSTERR);
        let mut done = 0;
        let mut at = offset;
        while uio.resid() > 0 && at < size {
            self.alive()?;
            let block = block_of(at);
            let mut end = block.saturating_add(BLOCK_BYTES).min(size);
            let stop = end.min(at.saturating_add(uio.resid() as u64));
            let mut short = false;
            if !holds(o, &(at..stop)) {
                if clusters && end == block + BLOCK_BYTES {
                    // `cluster_read`: more whole blocks at once, for one who reads in order.
                    let most = io.sequence().min(ahead.saturating_add(1));
                    let mut most = (u64::from(most) * BLOCK_BYTES).min(MOST);
                    if most > BLOCK_BYTES && self.block_map(s, block / BLOCK_BYTES).is_err() {
                        // "If this failed to map just do the original block."
                        most = BLOCK_BYTES;
                    }
                    let mut next = end;
                    while next - block < most
                        && next + BLOCK_BYTES <= size
                        && !holds(o, &(next..next + 1))
                    {
                        next += BLOCK_BYTES;
                    }
                    end = next;
                }
                let (_, valid) = self.load(s, cred, &(block..end))?;
                short = valid < end;
                end = valid;
            }
            let moved = if at < end {
                pagecache::read(s, o, end, at, uio)?
            } else {
                0
            };
            done += moved;
            at += moved as u64;
            // A short answer is the end of the file.
            if moved == 0 || short {
                break;
            }
        }
        Ok(done)
    }

    fn mounted_with(&self, flag: u64) -> bool {
        let m = self.shared.session.mount();
        m.is_some_and(|m| m.flags() & flag != 0)
    }

    /// `fuse_vnop_write`.
    pub(super) fn write(
        self: &Arc<Self>,
        s: &Sleepable,
        cred: &Cred,
        offset: u64,
        uio: &mut dyn Uio,
        io: IoFlags,
    ) -> Result<usize, Errno> {
        self.alive()?;
        self.settled(s);
        let h = self.handle(Use::Write, cred)?;
        self.touch(Dirty {
            mtime: true,
            ctime: true,
            ..Dirty::default()
        });
        let mut done = 0;
        let result = if uio.resid() == 0 {
            Ok(())
        } else if !self.goes_direct(io)
            && let Some(o) = self.object(s)
        {
            self.write_cached(s, cred, h, &o, offset, uio, io, &mut done)
        } else {
            self.write_direct(s, cred, h, offset, uio, io, &mut done)
        };
        self.clear_suid(s, cred);
        match result {
            // What was copied in cannot be taken back, so the call cannot be made again.
            Err(Errno::ERESTART | Errno::EINTR) if done == 0 => Err(Errno::EINTR),
            Err(Errno::ERESTART | Errno::EINTR) | Ok(()) => Ok(done),
            Err(e) => Err(e),
        }
    }

    /// Straight from the writer to the daemon.
    #[allow(clippy::too_many_arguments)] // one transfer's
    fn write_direct(
        &self,
        s: &Sleepable,
        cred: &Cred,
        h: Handle,
        offset: u64,
        uio: &mut dyn Uio,
        io: IoFlags,
        done: &mut usize,
    ) -> Result<(), Errno> {
        let once = io.has(IoFlags::DIRECT) || self.state.lock().direct;
        self.size(s, cred)?;
        let end = offset.saturating_add(uio.resid() as u64);
        self.evict(s, offset..end)?;
        while uio.resid() > 0 {
            let n = uio.resid().min(self.most());
            let data = copied(uio, n)?;
            let sent = self.send(s, cred, h, offset + *done as u64, &data, 0, once);
            *done += sent.0;
            if sent.0 > 0 {
                self.grown(offset + *done as u64);
            }
            self.moved();
            sent.1?;
            if sent.0 < data.len() {
                break;
            }
        }
        Ok(())
    }

    /// The most data in one WRITE.
    fn most(&self) -> usize {
        let most = self.shared.session.agreed().map_or(4096, |a| a.max_write);
        (most as usize).clamp(1, 1 << 20)
    }

    /// The daemon has the file up to `end` at least.
    fn grown(&self, end: u64) {
        let mut st = self.state.lock();
        if end > st.known.last().size {
            st.known.resize(end);
            self.sized(end);
            st.known.changed = sched::now_ns();
        }
        if end >= st.known.last().size {
            st.known.dirty.size = false;
        }
    }

    /// Sends `data` for `at` (`fuse_write_directbackend`); how much the daemon took, and what
    /// went wrong. The rest of what it took a part of is sent again, unless `once`.
    #[allow(clippy::too_many_arguments)] // one transfer's
    fn send(
        &self,
        s: &Sleepable,
        cred: &Cred,
        h: Handle,
        at: u64,
        data: &[u8],
        flags: u32,
        once: bool,
    ) -> (usize, Result<(), Errno>) {
        let most = self.most();
        let mut done = 0;
        let mut result = Ok(());
        while done < data.len() {
            let piece = &data[done..data.len().min(done + most)];
            // What a part of was taken goes in the rest of its piece, not a whole one.
            let mut left = piece;
            while !left.is_empty() && result.is_ok() {
                match self.write_one(s, cred, h, at + done as u64, left, flags) {
                    Ok(n) => {
                        done += n;
                        left = &left[n..];
                    }
                    Err(e) => result = Err(e),
                }
                if !left.is_empty() && result.is_ok() {
                    if h.flags & OPEN_DIRECT_IO == 0 {
                        self.shared.session.warn(Warning::ShortWrite);
                    }
                    if once {
                        self.state.lock().known.told(false);
                        return (done, Ok(()));
                    }
                }
            }
            if result.is_err() {
                break;
            }
        }
        if done > 0 {
            self.state.lock().known.told(false);
        }
        (done, result)
    }

    /// One WRITE; how much of `data` the daemon took.
    fn write_one(
        &self,
        s: &Sleepable,
        cred: &Cred,
        h: Handle,
        at: u64,
        data: &[u8],
        flags: u32,
    ) -> Result<usize, Errno> {
        // Bounded by the caller.
        #[allow(clippy::cast_possible_truncation)]
        let mut r = self
            .request(Op::Write, cred, 40 + data.len())?
            .u64(h.id)
            .u64(at)
            .u32(data.len() as u32)
            .u32(flags);
        if self.version_has(9) {
            r = r.u64(0).u32(h.usage.flags()).u32(0);
        }
        let r = r.data(data.len(), |b| {
            b.copy_from_slice(data);
            Ok(())
        })?;
        let body = self.ask(s, r)?;
        let n = Fields::new(&body).u32() as usize;
        if n > data.len() {
            self.shared.session.warn(Warning::WroteLong);
            let mut st = self.state.lock();
            st.known.dirty.size = false;
            st.known.forget();
            return Err(Errno::EINVAL);
        }
        // Nothing taken is no way forward.
        if n == 0 { Err(Errno::EIO) } else { Ok(n) }
    }

    /// `fuse_write_biobackend`: into the cache, a block at a time, and to the daemon at once
    /// unless it agreed to wait for it.
    #[allow(clippy::too_many_arguments)] // one transfer's
    fn write_cached(
        &self,
        s: &Sleepable,
        cred: &Cred,
        h: Handle,
        o: &Arc<Object>,
        offset: u64,
        uio: &mut dyn Uio,
        io: IoFlags,
        done: &mut usize,
    ) -> Result<(), Errno> {
        let waits = self.cache_mode() == CacheMode::WriteBack && !io.has(IoFlags::SYNC);
        let keeps = self.mounted_with(abi::mount::MNT_ASYNC)
            || self.mounted_with(abi::mount::MNT_NOCLUSTERW);
        self.size(s, cred)?;
        self.settled(s);
        if waits {
            self.state.lock().cached.set_writer(cred);
            self.send_run(o, offset, false);
        }
        while uio.resid() > 0 {
            self.alive()?;
            let at = offset + *done as u64;
            let block = block_of(at);
            let n = (uio.resid() as u64).min(block + BLOCK_BYTES - at);
            let part = at..at + n;
            // Sent at once, it is copied before anything changes.
            let data = if waits {
                None
            } else {
                Some(copied(uio, usize::try_from(n).unwrap_or(0))?)
            };
            let before = self.make_whole(s, cred, o, &part)?;
            let moved = if let Some(data) = data {
                let (taken, sent) = self.send(s, cred, h, at, &data, 0, false);
                self.moved();
                if taken > 0 {
                    self.grown(at + taken as u64);
                }
                if let Err(e) = sent {
                    // The block goes, as nobody knows what the daemon has of it now.
                    self.shrunk(before.max(at + taken as u64));
                    self.moved();
                    let p = pages(&(block..block + BLOCK_BYTES));
                    o.remove_clean(s, p.start, p.end);
                    *done += taken;
                    return Err(e);
                }
                put(o, at, &data, self.data.stamp.load(Ordering::Acquire));
                data.len()
            } else {
                let mut from = Part {
                    of: uio,
                    left: usize::try_from(n).unwrap_or(0),
                };
                let old_end = before.div_ceil(PAGE);
                let r = pagecache::write_fresh(s, o, at, &mut from, &|i| i >= old_end);
                let moved = *r.as_ref().unwrap_or(&0);
                if (moved as u64) < n {
                    self.shrunk(before.max(at + moved as u64));
                }
                r?;
                let end = at + moved as u64;
                let first = self.ran(at..end);
                if first && at == block && end < block + BLOCK_BYTES && !keeps {
                    // All of the file's last block, and nothing before it waits: more blocks
                    // are not to be expected (`cluster_write` with no run ahead).
                    if end >= self.data.size.load(Ordering::Acquire) {
                        let p = pages(&(at..end));
                        // What fails is told by `fsync`.
                        let _ = o.sync(p.start, p.end);
                    }
                }
                self.send_run(o, end, true);
                moved
            };
            *done += moved;
            if (moved as u64) < n {
                break;
            }
        }
        Ok(())
    }

    /// Prepares the cache for a write of `part`, which is within one block: the file reaches
    /// its end, and what else the block has is read. The file's size before.
    fn make_whole(
        &self,
        s: &Sleepable,
        cred: &Cred,
        o: &Object,
        part: &Range<u64>,
    ) -> Result<u64, Errno> {
        /// How often a file may shrink while it is looked at before that is an error.
        const TRIES: usize = 16;
        let block = block_of(part.start);
        for _ in 0..TRIES {
            let size = self.size(s, cred)?;
            self.settled(s);
            let longer = part.end >= size;
            let end = if longer {
                part.end
            } else {
                (block + BLOCK_BYTES).min(size)
            };
            // What must be there: at the end of the file, only what is before it.
            let need = if part.start == size { size } else { end };
            let whole = part.start == block && part.end == end;
            if longer {
                let mut st = self.state.lock();
                st.known.resize(part.end);
                self.sized(part.end);
                st.known.changed = sched::now_ns();
                st.known.dirty.size = true;
            }
            if whole || holds(o, &(block..need)) {
                return Ok(size);
            }
            match self.load(s, cred, &(block..end)) {
                Ok((_, valid)) if valid == end => return Ok(size),
                // Shorter than thought: look again.
                Ok(_) => {}
                Err(e) => {
                    if longer {
                        self.shrunk(size);
                    }
                    return Err(e);
                }
            }
        }
        Err(Errno::EIO)
    }

    /// The write that made the file longer came to less: it ends at `size`.
    fn shrunk(&self, size: u64) {
        let mut st = self.state.lock();
        if st.known.dirty.size && size < st.known.last().size {
            st.known.resize(size);
            self.sized(size);
            st.cached.stale = true;
        }
    }

    /// The bytes `r` were written to the cache; whether they go on from none before them.
    fn ran(&self, r: Range<u64>) -> bool {
        let mut st = self.state.lock();
        let c = &mut st.cached;
        if c.run.end == r.start && !c.run.is_empty() {
            c.run.end = r.end;
            false
        } else {
            c.run = r;
            c.window = 0;
            true
        }
    }

    /// Sends the whole blocks written in order so far, once there are enough of them
    /// (`cluster_write`), for a writer who goes on at `next`: two at first, then more. `now`
    /// is in the midst of a write, which only the most at once ends.
    fn send_run(&self, o: &Object, next: u64, now: bool) {
        if self.mounted_with(abi::mount::MNT_NOCLUSTERW) && !now {
            return;
        }
        let run = {
            let mut st = self.state.lock();
            let c = &mut st.cached;
            let window = c.window.clamp(2 * BLOCK_BYTES, MOST);
            let enough = if now { MOST } else { window };
            if c.run.end != next || c.run.end - c.run.start < enough {
                return;
            }
            let run = c.run.start..block_of(c.run.end);
            if run.is_empty() {
                return;
            }
            c.run.start = run.end;
            c.window = window * 2;
            run
        };
        let p = pages(&run);
        // What fails is told by `fsync`.
        let _ = o.sync(p.start, p.end);
    }

    /// The daemon is told of a size it does not know (`fuse_vnode_savesize`).
    pub(super) fn save_size(&self, s: &Sleepable) {
        let size = {
            let st = self.state.lock();
            st.known.dirty.size.then_some(st.known.last().size)
        };
        let Some(size) = size else {
            return;
        };
        if self.alive().is_err() || self.read_only() {
            return;
        }
        let cred = kernel::cred();
        let h = {
            let st = self.state.lock();
            st.handles.serving(Use::Write, Some(user(&cred)))
        };
        /// `FATTR_SIZE` and `FATTR_FH`.
        const SIZE: u32 = 1 << 3;
        const HANDLE: u32 = 1 << 6;
        let Ok(r) = self.request(Op::Setattr, &cred, 88) else {
            return;
        };
        let r = r
            .u32(SIZE | if h.is_some() { HANDLE } else { 0 })
            .u32(0)
            .u64(h.map_or(0, |h| h.id))
            .u64(size);
        let r = (0..8).fold(r, |r, _| r.u64(0));
        if self.ask(s, r).is_ok() {
            let mut st = self.state.lock();
            st.known.changed = sched::now_ns();
            st.known.dirty.size = false;
        }
    }

    /// Sends the pages from `index` on, whose bytes are `data` (`fuse_io_strategy`). An
    /// interrupted write is tried again later; on any other error the data is lost, and
    /// whoever asks next is told.
    fn page_out(&self, index: PageIndex, data: &[u8]) -> Result<(), PagerError> {
        // SAFETY: a pager is asked to write only in thread context, with no spin lock,
        // preemption-disabling lock or map lock held (`Pager::write_back` may sleep; its callers
        // are `Object::sync` and the walks built on it, which take a page of memory the same way).
        let s = unsafe { Sleepable::assume() };
        if kernel::is_kernel_thread() && self.shared.session.owes() {
            // The laundry and the syncer have others to see to.
            return Err(PagerError);
        }
        let at = index * PAGE;
        let size = self.data.size.load(Ordering::Acquire);
        let len =
            usize::try_from(size.saturating_sub(at)).map_or(data.len(), |n| n.min(data.len()));
        if len == 0 {
            return Ok(());
        }
        let (cred, h) = {
            let st = self.state.lock();
            let cred = st.cached.writer.clone().unwrap_or_else(kernel::cred);
            let h = st.handles.serving(Use::Write, Some(user(&cred)));
            (cred, h)
        };
        let sent = match h {
            Some(h) => self.send(&s, &cred, h, at, &data[..len], WRITE_CACHE, false),
            None => (0, Err(Errno::EBADF)),
        };
        self.moved();
        match sent.1 {
            Ok(()) => {
                self.grown(at + len as u64);
                Ok(())
            }
            // Without memory too: writing pages out is how there comes to be some.
            Err(Errno::EINTR | Errno::ERESTART | Errno::ETIMEDOUT | Errno::ENOMEM) => {
                Err(PagerError)
            }
            Err(e) => {
                let mut st = self.state.lock();
                st.cached.error = Some(e);
                // The daemon's data is what counts now.
                st.cached.stale = true;
                Ok(())
            }
        }
    }

    /// What was cached, at reclaim: written, and the VM's way here ended.
    pub(super) fn drop_cached(&self, s: &Sleepable) {
        let held = {
            let mut held = self.data.object.lock();
            self.data.ended.store(true, Ordering::Release);
            held.take()
        };
        if let Some((o, d)) = held {
            let _ = o.sync_waiting(s, 0, PageIndex::MAX);
            drop(d.detach(s));
            o.remove_clean(s, 0, PageIndex::MAX);
        }
    }
}

/// `n` bytes of a write, copied.
fn copied(uio: &mut dyn Uio, n: usize) -> Result<Vec<u8>, Errno> {
    let mut data = Vec::new();
    data.try_reserve_exact(n).map_err(|_| Errno::ENOMEM)?;
    data.resize(n, 0);
    crate::session::copy_in(uio, &mut data)?;
    Ok(data)
}

/// Puts `data`, which the daemon has, at `at` in the cache: into the pages there, and in new
/// ones where it covers all of a page that counts.
fn put(o: &Arc<Object>, at: u64, data: &[u8], stamp: u64) {
    // The pages stay in place while they are written to.
    let _io = o.io();
    let mut done = 0;
    while done < data.len() {
        let here = at + done as u64;
        // Below a page.
        #[allow(clippy::cast_possible_truncation)]
        let within = (here % PAGE) as usize;
        let n = (PAGE_BYTES - within).min(data.len() - done);
        let bytes = &data[done..done + n];
        let index = here / PAGE;
        if let Some(pfn) = o.resident_page(index) {
            o.access(pfn, &mut |p| p.sub(within, n).write(bytes));
        } else if within == 0 {
            // After it is the file's end, or the block would have been read.
            let new = o.alloc_filled(&mut |p| {
                let (head, tail) = p.split_at_mut(n);
                head.copy_from_slice(bytes);
                tail.fill(0);
            });
            if let Some(new) = new {
                o.offer(index, new, stamp);
            }
        }
        done += n;
    }
}

impl DataPager {
    /// The bytes from page `index` on into `buf`, whole blocks read.
    fn fetch(&self, index: PageIndex, buf: &mut [u8]) -> Result<(), PagerError> {
        // SAFETY: a pager is asked to fill only in thread context, with no spin lock,
        // preemption-disabling lock or map lock held (`Pager::fill` may sleep; its callers are the
        // page fault, which let go of the map, and the page cache).
        let s = unsafe { Sleepable::assume() };
        let f = &self.0;
        let cred = kernel::cred();
        buf.fill(0);
        let start = index * PAGE;
        let end = start + buf.len() as u64;
        // `fuse_gbp_getblksz`: asked again if it is not known for sure any more.
        let size = f.size(&s, &cred).map_err(|_| PagerError)?;
        let mut at = start;
        while at < end.min(size) {
            let block = block_of(at);
            let r = block..(block + BLOCK_BYTES).min(size);
            let (data, _) = f.load(&s, &cred, &r).map_err(|_| PagerError)?;
            let stop = r.end.min(end);
            let place = |a: u64, from: u64| usize::try_from(a - from).map_err(|_| PagerError);
            buf[place(at, start)?..place(stop, start)?]
                .copy_from_slice(&data[place(at, block)?..place(stop, block)?]);
            at = stop;
        }
        Ok(())
    }
}

impl Pager for DataPager {
    fn size(&self) -> PageIndex {
        self.0.data.size.load(Ordering::Acquire).div_ceil(PAGE)
    }

    fn stamp(&self) -> u64 {
        self.0.data.stamp.load(Ordering::Acquire)
    }

    fn fill(&self, index: PageIndex, page: &mut [u8]) -> Result<(), PagerError> {
        self.fetch(index, page)
    }

    fn max_run(&self) -> PageIndex {
        MOST / PAGE
    }

    fn fill_run(&self, index: PageIndex, buf: &mut [u8]) -> Result<(), PagerError> {
        self.fetch(index, buf)
    }

    fn writes_back(&self) -> bool {
        true
    }

    fn is_behind(&self) -> bool {
        self.0.shared.session.owes()
    }

    fn write_back(&self, index: PageIndex, page: &[u8]) -> Result<(), PagerError> {
        self.0.page_out(index, page)
    }

    fn write_back_run(&self, index: PageIndex, buf: &[u8]) -> Result<(), PagerError> {
        self.0.page_out(index, buf)
    }
}
