// SPDX-License-Identifier: BSD-2-Clause
//! A session's queues: requests the daemon has yet to read, and those whose answers it owes.
//!
//! The queues neither sleep nor copy from user memory, so the caller keeps them under a short
//! lock: a daemon's write is first claimed ([`Queue::claim`]), its body then copied with nothing
//! held, and the waiter told by whoever claimed it. `W` is the caller's way to a waiter.
//!
//! Behavior reference: sys/fs/fuse/fuse_ipc.c and `fuse_device_write` of fuse_device.c,
//! release/15.2.0.

use alloc::collections::{BTreeMap, VecDeque};
use alloc::vec::Vec;

use abi::errno::Errno;

use crate::errnos::from_linux;
use crate::wire::{Op, REPLY_HEADER, ReplyHeader, Request, Version, Who};

/// The last error number (`ELAST`).
const ELAST: i32 = 97;

/// What becomes of an answer.
#[derive(Debug)]
enum Purpose<W> {
    /// Someone waits for it.
    Waiter(W),
    /// Nobody does any more, or did.
    Nobody,
    /// It is about interrupting request `.0`.
    Interrupt(u64),
}

#[derive(Debug)]
struct Owed<W> {
    op: Op,
    asked: usize,
    node: u64,
    who: Who,
    purpose: Purpose<W>,
    /// The INTERRUPT sent about it.
    interrupt: Option<u64>,
}

/// An answer that was claimed: what its body may be, and who waits for it.
#[derive(Debug)]
pub struct Claimed<W> {
    pub op: Op,
    asked: usize,
    /// The daemon's error, `EIO` for one that is no error number.
    pub error: Option<Errno>,
    /// What the daemon's write fails with although the answer was taken.
    pub refuse: Option<Errno>,
    pub waiter: Option<W>,
}

impl<W> Claimed<W> {
    /// Whether a body of `len` bytes answers the request, the daemon being of `version`.
    #[must_use]
    pub fn accepts(&self, len: usize, version: Version) -> bool {
        self.error.is_some() || self.op.accepts(len, self.asked, version)
    }
}

/// What a daemon's write turned out to be.
#[derive(Debug)]
pub enum Claim<W> {
    Answer(Claimed<W>),
    /// A notification, by its code.
    Notice(i32),
    /// It asks for nothing more.
    Done,
    /// The daemon does not know INTERRUPT.
    NoInterrupt,
}

/// The notifications a daemon may send that say something here (`enum fuse_notify_code`); the
/// others FreeBSD does not do either.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    /// A file's attributes and data changed.
    Inode,
    /// A name in a directory leads elsewhere.
    Entry,
}

impl Notice {
    /// `struct fuse_notify_inval_inode_out`'s size.
    pub const INODE: usize = 24;
    /// `struct fuse_notify_inval_entry_out`'s; the name follows it.
    pub const ENTRY: usize = 16;

    #[must_use]
    pub const fn of(code: i32) -> Option<Self> {
        match code {
            2 => Some(Self::Inode),
            3 => Some(Self::Entry),
            _ => None,
        }
    }
}

/// What an interruption came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interrupted {
    /// The daemon had not read the request, which is withdrawn.
    Withdrawn,
    /// The daemon was asked to interrupt it.
    Asked,
    /// It is answered, or asked about already, or the daemon cannot be asked.
    Nothing,
}

/// The queues of one session.
#[derive(Debug)]
pub struct Queue<W> {
    dead: bool,
    last: u64,
    outgoing: VecDeque<(u64, Vec<u8>)>,
    owed: BTreeMap<u64, Owed<W>>,
}

impl<W> Default for Queue<W> {
    fn default() -> Self {
        Self::new()
    }
}

impl<W> Queue<W> {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            dead: false,
            last: 0,
            outgoing: VecDeque::new(),
            owed: BTreeMap::new(),
        }
    }

    #[must_use]
    pub const fn is_dead(&self) -> bool {
        self.dead
    }

    /// Whether the daemon has yet to answer something, but for a lock that somebody waits for.
    #[must_use]
    pub fn owes(&self) -> bool {
        self.owed.values().any(|o| o.op != Op::Setlkw)
    }

    /// Requests to be read.
    #[must_use]
    pub fn pending(&self) -> usize {
        self.outgoing.len()
    }

    /// Queues `r` for the daemon, for `waiter` to have the answer; returns its number.
    ///
    /// # Errors
    /// `ENOTCONN` once the session is dead.
    pub fn send(&mut self, r: Request, waiter: Option<W>) -> Result<u64, Errno> {
        let purpose = waiter.map_or(Purpose::Nobody, Purpose::Waiter);
        self.push(r, Some(purpose), false)
    }

    /// Queues `r`, which has no answer (FORGET).
    ///
    /// # Errors
    /// As [`send`](Self::send).
    pub fn tell(&mut self, r: Request) -> Result<(), Errno> {
        self.push(r, None, false).map(|_| ())
    }

    fn push(
        &mut self,
        r: Request,
        purpose: Option<Purpose<W>>,
        urgent: bool,
    ) -> Result<u64, Errno> {
        if self.dead {
            return Err(Errno::ENOTCONN);
        }
        self.last += 1;
        let unique = self.last;
        if let Some(purpose) = purpose {
            let owed = Owed {
                op: r.op,
                asked: r.asked,
                node: r.node,
                who: r.who,
                purpose,
                interrupt: None,
            };
            self.owed.insert(unique, owed);
        }
        let m = (unique, r.finish(unique));
        if urgent {
            self.outgoing.push_front(m);
        } else {
            self.outgoing.push_back(m);
        }
        Ok(unique)
    }

    /// The next message for the daemon.
    pub fn take_next(&mut self) -> Option<Vec<u8>> {
        self.outgoing.pop_front().map(|(_, m)| m)
    }

    /// The daemon wrote a header `h` and `body` bytes after it; `linux` if its error numbers are
    /// Linux's.
    ///
    /// # Errors
    /// What its write fails with. A message that contradicts itself ends the session
    /// ([`condemn`](Self::condemn)), and answers nothing.
    pub fn claim(&mut self, h: &ReplyHeader, body: usize, linux: bool) -> Result<Claim<W>, Errno> {
        let mut error = h.error;
        if linux && h.unique != 0 && error != 0 {
            let bsd = error.checked_neg().and_then(from_linux);
            error = -bsd.ok_or(Errno::EINVAL)?.get();
        }
        if usize::try_from(h.len) != Ok(REPLY_HEADER + body)
            || (body != 0 && h.unique != 0 && error != 0)
        {
            self.dead = true;
            return Err(Errno::EINVAL);
        }
        if h.unique == 0 {
            return Ok(Claim::Notice(error));
        }
        let Some(o) = self.owed.remove(&h.unique) else {
            // Likely to an INTERRUPT whose request was answered meanwhile.
            return if error == -Errno::EAGAIN.get() {
                Ok(Claim::Done)
            } else {
                Err(Errno::EINVAL)
            };
        };
        // An INTERRUPT about it needs no answer any more.
        if let Some(i) = o.interrupt {
            self.owed.remove(&i);
        }
        let (error, refuse) = match error.checked_neg() {
            Some(0) => (None, None),
            Some(n @ 1..=ELAST) => (Some(Errno::from_raw(n).unwrap_or(Errno::EIO)), None),
            _ => (Some(Errno::EIO), Some(Errno::EINVAL)),
        };
        match o.purpose {
            Purpose::Interrupt(of) => self.interrupt_answered(of, error),
            p => Ok(Claim::Answer(Claimed {
                op: o.op,
                asked: o.asked,
                error,
                refuse,
                waiter: match p {
                    Purpose::Waiter(w) => Some(w),
                    _ => None,
                },
            })),
        }
    }

    /// The daemon answered the INTERRUPT about request `of`: `ENOSYS` says it knows none,
    /// `EAGAIN` that it has not seen the request yet, or has done with it.
    fn interrupt_answered(&mut self, of: u64, error: Option<Errno>) -> Result<Claim<W>, Errno> {
        let Some(o) = self.owed.get_mut(&of) else {
            return Ok(Claim::Done);
        };
        o.interrupt = None;
        match error {
            Some(Errno::ENOSYS) => Ok(Claim::NoInterrupt),
            Some(Errno::EAGAIN) => {
                self.interrupt(of, true);
                Ok(Claim::Done)
            }
            _ => Err(Errno::EINVAL),
        }
    }

    /// The waiter of request `unique` was interrupted; `known` if the daemon may know INTERRUPT.
    pub fn interrupt(&mut self, unique: u64, known: bool) -> Interrupted {
        let Some(o) = self.owed.get(&unique) else {
            return Interrupted::Nothing;
        };
        if o.interrupt.is_some() {
            return Interrupted::Nothing;
        }
        if let Some(i) = self.outgoing.iter().position(|(u, _)| *u == unique) {
            self.outgoing.remove(i);
            self.owed.remove(&unique);
            return Interrupted::Withdrawn;
        }
        if !known {
            return Interrupted::Nothing;
        }
        let sent = Request::new(Op::Interrupt, o.node, o.who, 8)
            .and_then(|r| self.push(r.u64(unique), Some(Purpose::Interrupt(unique)), true));
        match (sent, self.owed.get_mut(&unique)) {
            (Ok(i), Some(o)) => {
                o.interrupt = Some(i);
                Interrupted::Asked
            }
            _ => Interrupted::Nothing,
        }
    }

    /// The waiter of request `unique` gives up; an answer that still comes is taken and dropped.
    pub fn abandon(&mut self, unique: u64) {
        if let Some(o) = self.owed.get_mut(&unique) {
            o.purpose = Purpose::Nobody;
        }
    }

    /// Ends the session: the daemon is given nothing more. What it owes it may still answer,
    /// until it closes the device.
    pub fn condemn(&mut self) {
        self.dead = true;
    }

    /// The daemon closed the device: nothing more is answered. Returns those who wait, to be told
    /// `ENOTCONN`.
    pub fn close(&mut self) -> Vec<W> {
        self.dead = true;
        self.outgoing.clear();
        core::mem::take(&mut self.owed)
            .into_values()
            .filter_map(|o| match o.purpose {
                Purpose::Waiter(w) => Some(w),
                _ => None,
            })
            .collect()
    }
}
