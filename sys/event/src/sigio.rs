// SPDX-License-Identifier: BSD-2-Clause
//! `SIGIO` and `SIGURG`: whom an object signals when it has something to say (FreeBSD's `struct
//! sigio`), and whether it was asked to (`FIOASYNC`).
//!
//! An object holds a [`Sigio`]: its own, or through [`crate::Notify`], which then signals at each
//! notification. The kernel supplies the owners ([`set_owners`]): processes and process groups,
//! which this crate knows nothing of.
//!
//! Behavior reference: sys/kern/kern_descrip.c (`fsetown`, `fgetown`, `funsetown`),
//! sys/kern/kern_sig.c (`pgsigio`).

use alloc::sync::Arc;
use core::sync::atomic::{AtomicBool, Ordering};

use abi::errno::Errno;
use abi::ioctl::{FIOASYNC, FIOGETOWN, FIOSETOWN};
use abi::signal::SIGIO;
use sync::{Once, SpinLock};

/// A process or a process group that is signalled. It does not keep either alive.
pub trait Owner: Send + Sync {
    /// The process's number, the group's negated, or 0 once it has gone: another that is given
    /// the number later is not it.
    fn id(&self) -> i32;

    /// The process group: a process's own, or itself. 0 once it has gone.
    fn group(&self) -> i32;

    /// Sends `sig` (`pgsigio`); with `ctty`, to those of a group that have a controlling terminal.
    /// Called with spin locks held.
    fn signal(&self, sig: u32, ctty: bool);
}

/// Where owners come from: the kernel.
pub trait Owners: Sync {
    /// The process `id`, or the group `-id`, as the calling thread may name it: `ESRCH` without
    /// one, `EPERM` for one in another session.
    fn find(&self, id: i32) -> Result<Arc<dyn Owner>, Errno>;

    /// The calling process, whoever may signal it.
    fn caller(&self) -> Option<Arc<dyn Owner>>;
}

static OWNERS: Once<&'static dyn Owners> = Once::new();

/// Gives the kernel's owners; the first call counts.
pub fn set_owners(o: &'static dyn Owners) {
    let _ = OWNERS.set(o);
}

/// The calling process as an owner.
#[must_use]
pub fn caller() -> Option<Arc<dyn Owner>> {
    OWNERS.get().and_then(|o| o.caller())
}

/// An object's owner (`struct sigio *`), and whether it sends `SIGIO`.
pub struct Sigio {
    owner: SpinLock<Option<Arc<dyn Owner>>>,
    on: AtomicBool,
}

impl Default for Sigio {
    fn default() -> Self {
        Self::new()
    }
}

impl core::fmt::Debug for Sigio {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Sigio")
            .field("owner", &self.get())
            .field("on", &self.is_on())
            .finish()
    }
}

/// The requests by which the older names set and get the owner, a group's number positive and a
/// process's negative: `SIOCSPGRP` and `SIOCGPGRP`, or `TIOCSPGRP` and `TIOCGPGRP`.
pub type OldNames = Option<(u32, u32)>;

fn int(arg: &[u8]) -> i32 {
    arg.first_chunk().map_or(0, |b| i32::from_ne_bytes(*b))
}

fn put(arg: &mut [u8], v: i32) {
    if let Some(b) = arg.first_chunk_mut() {
        *b = v.to_ne_bytes();
    }
}

/// What a request asks of an owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Request {
    Async(bool),
    Set(i32),
    /// Get, negated for an older name.
    Get {
        negated: bool,
    },
}

impl Request {
    pub(crate) fn of(req: u32, arg: &[u8], old: OldNames) -> Option<Self> {
        Some(match req {
            FIOASYNC => Self::Async(int(arg) != 0),
            FIOSETOWN => Self::Set(int(arg)),
            FIOGETOWN => Self::Get { negated: false },
            _ if old.is_some_and(|o| o.0 == req) => Self::Set(int(arg).wrapping_neg()),
            _ if old.is_some_and(|o| o.1 == req) => Self::Get { negated: true },
            _ => return None,
        })
    }
}

impl Sigio {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            owner: SpinLock::new(None),
            on: AtomicBool::new(false),
        }
    }

    /// `fsetown`: the process `id`, the group `-id`, or nobody for 0.
    ///
    /// # Errors
    ///
    /// `ESRCH` and `EPERM`, as [`Owners::find`]; the owner before is gone all the same.
    pub fn set(&self, id: i32) -> Result<(), Errno> {
        let new = if id == 0 {
            Ok(None)
        } else {
            OWNERS.get().ok_or(Errno::ESRCH)?.find(id).map(Some)
        };
        let (new, r) = match new {
            Ok(o) => (o, Ok(())),
            Err(e) => (None, Err(e)),
        };
        let old = core::mem::replace(&mut *self.owner.lock(), new);
        drop(old);
        r
    }

    /// `fgetown`: the owner's number, a group's negated, or 0.
    pub fn get(&self) -> i32 {
        let o = self.owner.lock().clone();
        o.map_or(0, |o| o.id())
    }

    /// `funsetown`.
    pub fn clear(&self) {
        let old = self.owner.lock().take();
        drop(old);
    }

    /// `FIOASYNC`: whether [`Sigio::io`] sends.
    pub fn set_on(&self, on: bool) {
        self.on.store(on, Ordering::Relaxed);
    }

    pub fn is_on(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    /// `pgsigio(sig)`, asked to or not; 0 sends none.
    pub fn signal(&self, sig: u32, ctty: bool) {
        if sig == 0 {
            return;
        }
        let o = self.owner.lock().clone();
        if let Some(o) = o {
            o.signal(sig, ctty);
        }
    }

    /// The object has something to say: `SIGIO`, if it was asked to.
    pub fn io(&self, ctty: bool) {
        if self.is_on() {
            self.signal(SIGIO, ctty);
        }
    }

    pub(crate) fn request(&self, r: Request, arg: &mut [u8]) -> Result<(), Errno> {
        match r {
            Request::Async(on) => self.set_on(on),
            Request::Set(id) => return self.set(id),
            Request::Get { negated } => {
                let id = self.get();
                put(arg, if negated { -id } else { id });
            }
        }
        Ok(())
    }

    /// `FIOASYNC`, `FIOSETOWN`, `FIOGETOWN` and the `old` names; `None` for another request.
    pub fn ioctl(&self, req: u32, arg: &mut [u8], old: OldNames) -> Option<Result<(), Errno>> {
        Request::of(req, arg, old).map(|r| self.request(r, arg))
    }
}
