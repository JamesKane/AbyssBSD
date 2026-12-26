// SPDX-License-Identifier: BSD-2-Clause
//! Which file or POSIX shared memory object a memory object holds the
//! pages of: noted when the object is first handed out for mapping, as
//! FreeBSD's object keeps its `handle`.

use alloc::boxed::Box;
use alloc::sync::{Arc, Weak};

use sched::Sleepable;
use vm::object::Object;

/// What a memory object holds the pages of, its [`Object::handle`].
enum Owner {
    /// A file: its file system and inode (looked up again when asked).
    File { mount: Weak<vfs::Mount>, ino: u64 },
    /// A POSIX shared memory object.
    Shm(Weak<crate::fs::shm::Shm>),
}

fn note(o: &Arc<Object>, owner: Owner) {
    if o.handle().is_none() {
        o.set_handle(Box::new(owner));
    }
}

/// `o` holds file `v`'s pages (its `v_object`).
pub(crate) fn note_file(o: &Arc<Object>, v: &vfs::Vnode) {
    note(
        o,
        Owner::File {
            mount: Arc::downgrade(v.mount()),
            ino: v.id().ino,
        },
    );
}

/// `o` is POSIX shared memory object `shm`'s (`OBJ_POSIXSHM`).
pub(crate) fn note_shm(o: &Arc<Object>, shm: &Arc<crate::fs::shm::Shm>) {
    note(o, Owner::Shm(Arc::downgrade(shm)));
}

/// What `o` is, if it was noted.
pub(crate) enum Found {
    File(Arc<vfs::Vnode>),
    Shm(Arc<crate::fs::shm::Shm>),
}

pub(crate) fn owner_of(s: &Sleepable, o: &Arc<Object>) -> Option<Found> {
    let (mount, ino, shm) = match o.handle()?.downcast_ref::<Owner>()? {
        Owner::File { mount, ino } => (mount.upgrade(), *ino, None),
        Owner::Shm(w) => (None, 0, w.upgrade()),
    };
    if let Some(shm) = shm {
        return Some(Found::Shm(shm));
    }
    mount?.vget(s, ino).ok().map(Found::File)
}
