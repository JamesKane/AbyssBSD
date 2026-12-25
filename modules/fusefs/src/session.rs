// SPDX-License-Identifier: BSD-2-Clause
//! A session: one open of `/dev/fuse`, the queues between the kernel and its daemon
//! (`fusefs_engine::session`), and those who sleep at either end.
//!
//! Behavior reference: sys/fs/fuse/fuse_ipc.c, fuse_device.c and `fuse_internal_init_callback`
//! of fuse_internal.c, release/15.2.0.

use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};

use abi::errno::Errno;
use event::Notify;
use fusefs_engine::agree::{self, Agreed, CacheMode};
use fusefs_engine::options::Options;
use fusefs_engine::session::{Claim, Claimed, Interrupted, Notice, Queue};
use fusefs_engine::wire::{Fields, Op, REPLY_HEADER, ReplyHeader, Request, VERSION, Version, Who};
use sched::{Sleepable, WaitQueue};
use security::Cred;
use sync::{Once, PreemptLock, SpinLock};
use vfs::{Mount, Uio};

use crate::fs::{Fuse, Shared};
use crate::kernel;

/// `vfs.fusefs.data_cache_mode`: how data is cached for a daemon too old to say.
pub(crate) static CACHE_MODE: AtomicU8 = AtomicU8::new(1);

/// The longest body taken where the protocol sets no bound (the extended attributes'): no
/// daemon's answer is larger than what was asked, and nobody may ask for more.
const BODY_MAX: usize = 16 << 20;

/// Why a request came to nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    /// The daemon says so.
    Daemon(Errno),
    /// There was no proper answer: the daemon is gone or late, the wait was interrupted, or
    /// what it said made no sense.
    Lost(Errno),
}

impl From<Failure> for Errno {
    fn from(f: Failure) -> Self {
        match f {
            Failure::Daemon(e) | Failure::Lost(e) => e,
        }
    }
}

type Outcome = Result<Vec<u8>, Failure>;

/// Where one request's answer is put, and who waits for it.
struct Slot {
    wait: WaitQueue,
    answered: AtomicBool,
    answer: PreemptLock<Option<Outcome>>,
}

impl Slot {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            wait: WaitQueue::new(),
            answered: AtomicBool::new(false),
            answer: PreemptLock::new(None),
        })
    }

    fn put(&self, o: Outcome) {
        *self.answer.lock() = Some(o);
        self.answered.store(true, Ordering::Release);
        self.wait.wake_all();
    }

    fn take(&self) -> Option<Outcome> {
        self.answer.lock().take()
    }
}

/// What a daemon may do that the protocol does not allow; each is told of once a session
/// (`FSESS_WARN_*`).
#[derive(Clone, Copy, Debug)]
pub(crate) enum Warning {
    WroteLong,
    ShortWrite,
    CacheIncoherent,
    IllegalInode,
    LinkInode,
    LinkNul,
    InodeMismatch,
    ListLong,
    ListNul,
    WriteBackIncoherent,
    OldWriteBackIncoherent,
    DotLookup,
}

impl Warning {
    const fn text(self) -> &'static str {
        match self {
            Self::WroteLong => "wrote more data than we provided it.",
            Self::ShortWrite => "short writes are only allowed with direct_io.",
            Self::CacheIncoherent => {
                "cache incoherent!  To prevent data corruption, disable the data cache by \
                 mounting with -o direct_io, or as directed otherwise by your FUSE server's \
                 documentation."
            }
            Self::IllegalInode => "Assigned same inode to both parent and child.",
            Self::LinkInode => "Server assigned wrong inode for a hard link.",
            Self::LinkNul => "Server returned an embedded NUL from FUSE_READLINK.",
            Self::InodeMismatch => "file has different inode number and nodeid.",
            Self::DotLookup => {
                "Inconsistent LOOKUP response: \"FILE/.\" has a different inode number than \
                 \"FILE\"."
            }
            Self::ListLong => {
                "server returned more extended attribute data than requested; should've \
                 returned ERANGE instead."
            }
            Self::ListNul => "The FUSE server returned a non nul-terminated LISTXATTR response.",
            Self::WriteBackIncoherent => {
                "writeback cache incoherent!  To prevent data corruption, disable the writeback \
                 cache according to your FUSE server's documentation."
            }
            Self::OldWriteBackIncoherent => {
                "writeback cache incoherent!  To prevent data corruption, disable the writeback \
                 cache by setting vfs.fusefs.data_cache_mode to 0 or 1."
            }
        }
    }
}

/// What a mount gave its session.
struct Mounted {
    options: Options,
    mount: Weak<Mount>,
}

pub(crate) struct Session {
    queue: PreemptLock<Queue<Arc<Slot>>>,
    /// The daemon's: messages to read.
    readers: WaitQueue,
    pub(crate) notify: Notify,
    /// Those who wait for INIT to be over.
    starters: WaitQueue,
    started: AtomicBool,
    agreed: Once<Agreed>,
    /// Who opened the device.
    pub(crate) owner: Arc<Cred>,
    mounted: PreemptLock<Option<Mounted>>,
    /// Operations the daemon is known not to have ([`Op::bit`]).
    lacks: AtomicU64,
    /// Those it is known to have, where that matters.
    has: AtomicU64,
    /// The warnings given ([`Warning`]).
    warned: AtomicU32,
}

/// Every session whose device is open, for a mount to find its own by.
static SESSIONS: SpinLock<Vec<Weak<Session>>> = SpinLock::new(Vec::new());

/// The session of the open device named `identity`.
pub(crate) fn find(identity: usize) -> Option<Arc<Session>> {
    let all = SESSIONS.lock();
    all.iter()
        .find(|w| w.as_ptr().addr() == identity)
        .and_then(Weak::upgrade)
}

/// Ends them all, for the module's unload: no reader stays in the device.
pub(crate) fn condemn_all() {
    let all: Vec<_> = SESSIONS.lock().iter().filter_map(Weak::upgrade).collect();
    for s in all {
        s.condemn();
    }
}

impl Session {
    pub(crate) fn open(owner: Arc<Cred>) -> Arc<Self> {
        let s = Arc::new(Self {
            queue: PreemptLock::new(Queue::new()),
            readers: WaitQueue::new(),
            notify: Notify::new(),
            starters: WaitQueue::new(),
            started: AtomicBool::new(false),
            agreed: Once::new(),
            owner,
            mounted: PreemptLock::new(None),
            lacks: AtomicU64::new(0),
            has: AtomicU64::new(0),
            warned: AtomicU32::new(0),
        });
        let mut all = SESSIONS.lock();
        all.retain(|w| w.strong_count() > 0);
        all.push(Arc::downgrade(&s));
        s
    }

    /// What names it, and the open device it is behind.
    pub(crate) fn identity(&self) -> usize {
        core::ptr::from_ref(self).addr()
    }

    pub(crate) fn is_dead(&self) -> bool {
        self.queue.lock().is_dead()
    }

    /// Messages the daemon may read, `None` once it gets no more.
    pub(crate) fn readable(&self) -> Option<usize> {
        let q = self.queue.lock();
        (!q.is_dead()).then(|| q.pending())
    }

    /// Whether INIT is over, well or badly.
    pub(crate) fn has_started(&self) -> bool {
        self.started.load(Ordering::Acquire)
    }

    pub(crate) fn version(&self) -> Version {
        self.agreed.get().map_or(VERSION, |a| a.version)
    }

    pub(crate) fn may_have(&self, op: Op) -> bool {
        self.lacks.load(Ordering::Relaxed) & op.bit() == 0
    }

    pub(crate) fn set_lacks(&self, op: Op) {
        self.lacks.fetch_or(op.bit(), Ordering::Relaxed);
    }

    pub(crate) fn has(&self, op: Op) -> bool {
        self.has.load(Ordering::Relaxed) & op.bit() != 0
    }

    pub(crate) fn set_has(&self, op: Op) {
        self.has.fetch_or(op.bit(), Ordering::Relaxed);
    }

    pub(crate) fn agreed(&self) -> Option<&Agreed> {
        self.agreed.get()
    }

    /// `fuse_warn`.
    pub(crate) fn warn(&self, w: Warning) {
        let bit = 1 << w as u32;
        if self.warned.fetch_or(bit, Ordering::Relaxed) & bit != 0 {
            return;
        }
        let on = self.mount().map(|m| m.on()).unwrap_or_default();
        let mut line = b"WARNING: FUSE protocol violation for server mounted at ".to_vec();
        for part in [
            &on[..],
            b": ",
            w.text().as_bytes(),
            b"  This warning will not be repeated.\n",
        ] {
            line.extend_from_slice(part);
        }
        kernel::console(&line);
    }

    /// Queues a request that has no answer (FORGET).
    pub(crate) fn tell(&self, r: Request) {
        if self.queue.lock().tell(r).is_ok() {
            self.wake_daemon(false);
        }
    }

    /// The options of its mount.
    pub(crate) fn options(&self) -> Option<Options> {
        self.mounted.lock().as_ref().map(|m| m.options)
    }

    /// A mount takes the session.
    ///
    /// # Errors
    /// `ENOTCONN` if it is dead, `EBUSY` if it has one.
    pub(crate) fn attach(&self, options: Options) -> Result<(), Errno> {
        if self.is_dead() {
            return Err(Errno::ENOTCONN);
        }
        let mut m = self.mounted.lock();
        if m.is_some() {
            return Err(Errno::EBUSY);
        }
        *m = Some(Mounted {
            options,
            mount: Weak::new(),
        });
        Ok(())
    }

    pub(crate) fn set_mount(&self, mount: &Arc<Mount>) {
        if let Some(m) = self.mounted.lock().as_mut() {
            m.mount = Arc::downgrade(mount);
        }
    }

    pub(crate) fn mount(&self) -> Option<Arc<Mount>> {
        self.mounted.lock().as_ref()?.mount.upgrade()
    }

    /// The daemon is given nothing more; everybody who sleeps looks again
    /// (`fdata_set_dead`).
    pub(crate) fn condemn(&self) {
        self.queue.lock().condemn();
        self.starters.wake_all();
        self.wake_daemon(true);
    }

    fn wake_daemon(&self, all: bool) {
        if all {
            self.readers.wake_all();
        } else {
            self.readers.wake_one();
        }
        self.notify.notify(0);
    }

    /// The device closed (`fdata_dtor`).
    pub(crate) fn close(&self) {
        self.condemn();
        let left = self.queue.lock().close();
        for slot in left {
            slot.put(Err(Failure::Lost(Errno::ENOTCONN)));
        }
    }

    /// Sends INIT, whose answer nobody waits for as such.
    pub(crate) fn begin(&self, who: Who) -> Result<(), Errno> {
        let r = agree::request(who)?;
        self.queue.lock().send(r, None)?;
        self.wake_daemon(false);
        Ok(())
    }

    /// Waits until INIT is over. A daemon that does not answer it in time, or a signal, ends the
    /// session (`fuse_vfsop_root`).
    fn wait_start(&self, s: &Sleepable) {
        if self.has_started() {
            return;
        }
        let timeout = self.options().map_or(0, |o| o.timeout);
        let done = &mut || self.has_started() || self.is_dead();
        if kernel::sleep_deferring(s, "fu_ini", &self.starters, done, timeout, false) != Ok(true) {
            self.condemn();
        }
    }

    /// Asks the daemon, and waits for its answer's body.
    pub(crate) fn ask(&self, s: &Sleepable, r: Request) -> Outcome {
        self.wait_start(s);
        let slot = Slot::new();
        let sent = self.queue.lock().send(r, Some(Arc::clone(&slot)));
        let unique = sent.map_err(Failure::Lost)?;
        self.wake_daemon(false);
        let failed = self.await_answer(s, unique, &slot);
        if let Err(e) = failed {
            // Unless it came just now.
            self.queue.lock().abandon(unique);
            return slot.take().unwrap_or(Err(Failure::Lost(e)));
        }
        slot.take().unwrap_or(Err(Failure::Lost(Errno::ENXIO)))
    }

    /// `fticket_wait_answer`.
    fn await_answer(&self, s: &Sleepable, unique: u64, slot: &Slot) -> Result<(), Errno> {
        /// How long a thread of the kernel's own waits, in seconds. Whoever mounts may ask for
        /// no limit, but the laundry and the syncer serve every file system.
        const KERNEL_PATIENCE: u32 = 10;
        let (mut timeout, intr) = self.options().map_or((0, false), |o| (o.timeout, o.intr));
        if kernel::is_kernel_thread() && !(1..KERNEL_PATIENCE).contains(&timeout) {
            timeout = KERNEL_PATIENCE;
        }
        let mut killed_only = !(intr && self.may_have(Op::Interrupt));
        let mut interrupted = false;
        let done = &mut || slot.answered.load(Ordering::Acquire);
        loop {
            let e = match kernel::sleep_deferring(
                s,
                "fu_ans",
                &slot.wait,
                done,
                timeout,
                killed_only,
            ) {
                Ok(true) => return Ok(()),
                Ok(false) => return Err(Errno::ETIMEDOUT),
                Err(e) => e,
            };
            // A bit cannot say which signal it was; a killed thread does not wait again.
            let asked = {
                let mut q = self.queue.lock();
                q.interrupt(unique, self.may_have(Op::Interrupt))
            };
            match asked {
                Interrupted::Withdrawn => return Err(e),
                Interrupted::Asked => self.wake_daemon(false),
                Interrupted::Nothing => {}
            }
            if interrupted || killed_only {
                return Err(e);
            }
            // The protocol does not tell signals apart: one interruption is all there is.
            interrupted = true;
            killed_only = true;
        }
    }

    /// The daemon reads: one message (`fuse_device_read`).
    pub(crate) fn read(
        &self,
        s: &Sleepable,
        uio: &mut dyn Uio,
        nonblock: bool,
    ) -> Result<usize, Errno> {
        let message = loop {
            {
                let mut q = self.queue.lock();
                if q.is_dead() {
                    return Err(Errno::ENODEV);
                }
                if let Some(m) = q.take_next() {
                    break m;
                }
            }
            if nonblock {
                return Err(Errno::EAGAIN);
            }
            let done = &mut || self.readable().is_none_or(|n| n > 0);
            if let Err(e) = kernel::sleep(s, "fu_msg", &self.readers, done) {
                return Err(if self.is_dead() { Errno::ENODEV } else { e });
            }
        };
        // Half a message is no use to anybody.
        if uio.resid() < message.len() {
            self.condemn();
            return Err(Errno::ENODEV);
        }
        uio.copy_out(&message)
    }

    /// Whether the daemon has yet to answer something.
    pub(crate) fn owes(&self) -> bool {
        self.queue.lock().owes()
    }

    /// The daemon writes: one answer or notification (`fuse_device_write`).
    pub(crate) fn write(&self, s: &Sleepable, uio: &mut dyn Uio) -> Result<usize, Errno> {
        let whole = uio.resid();
        if whole < REPLY_HEADER {
            self.condemn();
            return Err(Errno::EINVAL);
        }
        let mut h = [0; REPLY_HEADER];
        copy_in(uio, &mut h)?;
        let h = ReplyHeader::parse(&h);
        let linux = self.options().is_some_and(|o| o.linux_errnos);
        let body = uio.resid();
        let claim = self.queue.lock().claim(&h, body, linux);
        let claim = match claim {
            Ok(c) => c,
            Err(e) => {
                if self.is_dead() {
                    // Tell the sleepers, if it has just come to that.
                    self.condemn();
                }
                return Err(e);
            }
        };
        match claim {
            Claim::Answer(c) if c.op == Op::Init => {
                self.start(&c, uio);
                Ok(whole)
            }
            Claim::Answer(c) => {
                let got = self.take_body(&c, uio);
                let (outcome, told) = match (c.error, got) {
                    (Some(e), _) => (Err(Failure::Daemon(e)), c.refuse.map_or(Ok(whole), Err)),
                    (None, Ok(b)) => (Ok(b), Ok(whole)),
                    (None, Err(e)) => (Err(Failure::Lost(Errno::EIO)), Err(e)),
                };
                if let Some(slot) = c.waiter {
                    slot.put(outcome);
                }
                told
            }
            Claim::Notice(code) => {
                let m = self.mount().ok_or(Errno::ENODEV)?;
                let fs = m.fs();
                let fuse = fs.as_any().downcast_ref::<Fuse>();
                notice(s, &fuse.ok_or(Errno::ENODEV)?.shared, code, uio)?;
                Ok(whole)
            }
            Claim::NoInterrupt => {
                self.set_lacks(Op::Interrupt);
                Ok(whole)
            }
            Claim::Done => {
                // A repeated INTERRUPT may be waiting to be read.
                self.wake_daemon(false);
                Ok(whole)
            }
        }
    }

    /// The body of the answer `c`, checked against what was asked (`fticket_pull`).
    fn take_body(&self, c: &Claimed<Arc<Slot>>, uio: &mut dyn Uio) -> Result<Vec<u8>, Errno> {
        let len = uio.resid();
        if !c.accepts(len, self.version()) || len > BODY_MAX {
            return Err(Errno::EINVAL);
        }
        let mut b = Vec::new();
        b.try_reserve_exact(len).map_err(|_| Errno::ENOMEM)?;
        b.resize(len, 0);
        copy_in(uio, &mut b)?;
        Ok(b)
    }

    /// INIT's answer: the session starts, or is over.
    fn start(&self, c: &Claimed<Arc<Slot>>, uio: &mut dyn Uio) {
        let default = match CACHE_MODE.load(Ordering::Relaxed) {
            0 => CacheMode::Uncached,
            2 => CacheMode::WriteBack,
            _ => CacheMode::WriteThrough,
        };
        let agreed = match c.error {
            Some(e) => Err(e),
            None => self
                .take_body(c, uio)
                .and_then(|b| Agreed::parse(&b, default)),
        };
        match agreed {
            Ok(a) => {
                self.lacks.fetch_or(a.unknown, Ordering::Relaxed);
                let _ = self.agreed.set(a);
            }
            Err(_) => self.condemn(),
        }
        self.started.store(true, Ordering::Release);
        self.starters.wake_all();
    }
}

/// The daemon says that something changed behind the kernel's back
/// (`fuse_internal_invalidate_entry`, `fuse_internal_invalidate_inode`). What the kernel does
/// not know of is no error. No vnode is locked for it, as FreeBSD does: whoever has the lock may
/// be waiting for this very thread.
fn notice(s: &Sleepable, fs: &Shared, code: i32, uio: &mut dyn Uio) -> Result<(), Errno> {
    match Notice::of(code) {
        Some(Notice::Inode) => {
            let mut b = [0; Notice::INODE];
            copy_in(uio, &mut b)?;
            let mut f = Fields::new(&b);
            let (node, offset) = (f.u64(), f.u64().cast_signed());
            if let Some(f) = fs.file(node) {
                // The whole of its data, wherever the change is; none for an offset below 0.
                if offset >= 0 {
                    f.invalidate(s);
                }
                f.forget_attr();
            }
            Ok(())
        }
        Some(Notice::Entry) => {
            let mut b = [0; Notice::ENTRY];
            copy_in(uio, &mut b)?;
            let mut f = Fields::new(&b);
            let (parent, len) = (f.u64(), f.u32() as usize);
            // `PATH_MAX`, with its NUL.
            let mut name = [0; 1024];
            if len >= name.len() {
                return Err(Errno::EINVAL);
            }
            let name = &mut name[..len];
            copy_in(uio, name)?;
            let end = name.iter().position(|&c| c == 0).unwrap_or(len);
            let name = &name[..end];
            if name == b"." || name == b".." {
                return Ok(());
            }
            if let Some(dir) = fs.file(parent) {
                fs.names.lock().remove_name(parent, name);
                dir.forget_attr();
            }
            Ok(())
        }
        None => Err(Errno::ENOSYS),
    }
}

/// Fills all of `b`; the caller checked that there is as much.
pub(crate) fn copy_in(uio: &mut dyn Uio, b: &mut [u8]) -> Result<(), Errno> {
    let mut at = 0;
    while at < b.len() {
        match uio.copy_in(&mut b[at..])? {
            0 => return Err(Errno::EFAULT),
            n => at += n,
        }
    }
    Ok(())
}
