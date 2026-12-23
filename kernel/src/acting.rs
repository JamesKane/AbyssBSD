// SPDX-License-Identifier: BSD-2-Clause
//! Kernel threads that act for a process: what they do is allowed what the
//! process was when it asked, not everything (FreeBSD's `aio_process_rw` and
//! `soaio_process_job` put the request's credential in `td_ucred`).

use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use core::sync::atomic::{AtomicUsize, Ordering};

use sched::Sleepable;
use sync::SpinLock;

use crate::cred::Ucred;

/// The credential each such thread acts with.
static ACTING: SpinLock<BTreeMap<sched::Tid, Arc<Ucred>>> = SpinLock::new(BTreeMap::new());
/// How many there are: mostly none, and then no kernel thread needs the lock.
static COUNT: AtomicUsize = AtomicUsize::new(0);

/// Runs `f` on this kernel thread with `cred`; not one inside another.
pub(crate) fn run_as<R>(s: &Sleepable, cred: &Arc<Ucred>, f: impl FnOnce(&Sleepable) -> R) -> R {
    struct Acting(sched::Tid);
    impl Drop for Acting {
        fn drop(&mut self) {
            let old = ACTING.lock().remove(&self.0);
            // Relaxed: this thread's own, as below.
            COUNT.fetch_sub(1, Ordering::Relaxed);
            drop(old);
        }
    }
    let me = sched::current().tid();
    let old = ACTING.lock().insert(me, Arc::clone(cred));
    // Or the rest of the outer one would go on as the superuser.
    assert!(old.is_none(), "acting twice");
    // Relaxed: only this thread looks for its own entry, and it sees its
    // own store.
    COUNT.fetch_add(1, Ordering::Relaxed);
    let _acting = Acting(me);
    f(s)
}

/// What this kernel thread acts with, if it acts for a process.
pub(crate) fn current() -> Option<Arc<Ucred>> {
    if COUNT.load(Ordering::Relaxed) == 0 {
        return None;
    }
    let me = sched::current().tid();
    ACTING.lock().get(&me).cloned()
}

/// The same, borrowed for as long as the caller's token.
pub(crate) fn borrowed(_s: &Sleepable) -> Option<&Ucred> {
    let cred = Arc::as_ptr(&current()?);
    // SAFETY: the count in `ACTING` keeps it until this thread's `run_as`
    // ends. The token is one that `run_as` gave `f`, for any lifetime, so
    // that no borrow made with it can leave `f`: the thread's loop, whose own
    // token lives longer, looks up no credential while it acts.
    Some(unsafe { &*cred })
}
