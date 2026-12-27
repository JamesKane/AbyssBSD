// SPDX-License-Identifier: BSD-2-Clause
//! The processes and process groups that own an object's `SIGIO` ([`event::sigio`]): found for
//! `fcntl(F_SETOWN)` (`fsetown`) and signalled (`pgsigio`), with the credential the owner was set
//! with deciding whom it may reach (`CANSIGIO`).
//!
//! Neither is kept alive, nor its number reserved: once it has gone, the object has no owner
//! (`funsetownlst`).
//!
//! Behavior reference: sys/kern/kern_descrip.c (`fsetown`, `fgetown`, `funsetownlst`),
//! sys/kern/kern_sig.c (`pgsigio`, `CANSIGIO`).

use alloc::sync::{Arc, Weak};

use abi::errno::Errno;
use abi::signal::code;
use event::sigio::{Owner, Owners};

use crate::cred::Ucred;
use crate::proc::Process;

/// `CANSIGIO`: the superuser, or a real or effective uid in common.
fn may(cred: &Ucred, p: &Process) -> bool {
    let c = p.cred();
    cred.uid == 0
        || cred.ruid == c.ruid
        || cred.uid == c.ruid
        || cred.ruid == c.uid
        || cred.uid == c.uid
}

fn send(p: &Arc<Process>, sig: u32) {
    let _ = super::post(p, super::user_info(sig, 0, code::SI_KERNEL));
}

/// A process, and the credential it was named with; `None` for one that asked for itself.
struct One(Weak<Process>, Option<Arc<Ucred>>);

impl One {
    fn get(&self) -> Option<Arc<Process>> {
        self.0.upgrade().filter(|p| !p.is_leaving())
    }
}

impl Owner for One {
    fn id(&self) -> i32 {
        self.get().map_or(0, |p| p.pid())
    }

    fn group(&self) -> i32 {
        self.get().map_or(0, |p| p.pgid())
    }

    fn signal(&self, sig: u32, _ctty: bool) {
        if let Some(p) = self.get()
            && self.1.as_ref().is_none_or(|c| may(c, &p))
        {
            send(&p, sig);
        }
    }
}

/// A process group.
struct Group {
    id: i32,
    life: Weak<()>,
    cred: Arc<Ucred>,
}

impl Owner for Group {
    fn id(&self) -> i32 {
        -self.group()
    }

    fn group(&self) -> i32 {
        if self.life.strong_count() == 0 {
            0
        } else {
            self.id
        }
    }

    fn signal(&self, sig: u32, ctty: bool) {
        for p in crate::proc::group_living(self.id, &self.life) {
            if !p.has_exited()
                && may(&self.cred, &p)
                && (!ctty || crate::tty::of_session(p.sid()).is_some())
            {
                send(&p, sig);
            }
        }
    }
}

struct Kernel;

impl Owners for Kernel {
    /// `fsetown`'s checks: no owner in another session.
    fn find(&self, id: i32) -> Result<Arc<dyn Owner>, Errno> {
        let me = Process::current().ok_or(Errno::ESRCH)?;
        if id > 0 {
            let p = crate::proc::find(id)
                .filter(|p| !p.is_leaving())
                .ok_or(Errno::ESRCH)?;
            if p.sid() != me.sid() {
                return Err(Errno::EPERM);
            }
            return Ok(Arc::new(One(Arc::downgrade(&p), Some(me.cred()))));
        }
        let id = id.checked_neg().ok_or(Errno::ESRCH)?;
        let (session, life) = crate::proc::group_life(id).ok_or(Errno::ESRCH)?;
        if session != me.sid() {
            return Err(Errno::EPERM);
        }
        Ok(Arc::new(Group {
            id,
            life,
            cred: me.cred(),
        }))
    }

    fn caller(&self) -> Option<Arc<dyn Owner>> {
        let me = Process::current()?;
        Some(Arc::new(One(Arc::downgrade(&me), None)))
    }
}

/// Gives the objects their owners.
pub(crate) fn init() {
    event::sigio::set_owners(&Kernel);
}
