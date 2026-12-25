// SPDX-License-Identifier: BSD-2-Clause
//! File system types (FreeBSD's `vfsconf` list, `vfs_register` and `vfs_unregister`): the kernel's
//! own, which `nmount` mounts itself, and those a module registers with a [`FsType`] to mount
//! them (docs/storage/vfs.md §16, K1).
//!
//! A module's type keeps the module while anything of a mount of it is left: every [`Mount`] made
//! through [`mount`] holds its type, so do the vnodes, which hold their mount, and
//! [`unregister`], which the module's unload calls, refuses while any is (`EBUSY`), as FreeBSD's
//! `vfs_unregister` refuses a type with a reference count. A type is found by a name copied into
//! the kernel's memory, never by the module's.
//!
//! Behavior reference: FreeBSD 15.1's `sys/kern/vfs_init.c`.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering};

use abi::errno::Errno;
use sched::Sleepable;
use sync::PreemptLock;

use crate::mount::{FileSystem, Mount, MountInfo};
use crate::vnode::Vnode;

/// What `nmount` asks of a type: its options as given (name and value, a value's trailing NUL
/// kept as `nmount` passes it), the `MNT_*` flags they and the call make, and the directory to
/// be covered, already checked to be one (none for the root).
#[derive(Debug)]
pub struct MountRequest<'a> {
    pub options: &'a [(Vec<u8>, Vec<u8>)],
    pub flags: u64,
    pub covered: Option<&'a Arc<Vnode>>,
}

impl MountRequest<'_> {
    /// Option `name`'s value, without a trailing NUL (`vfs_getopt`).
    #[must_use]
    pub fn get(&self, name: &[u8]) -> Option<&[u8]> {
        self.options
            .iter()
            .find(|(n, _)| n.strip_suffix(b"\0").unwrap_or(n) == name)
            .map(|(_, v)| v.strip_suffix(b"\0").unwrap_or(v))
    }
}

/// A file system type a module provides (FreeBSD's `vfsops`' `vfs_mount`).
pub trait FsType: Send + Sync {
    /// A new mount for `req`: its information (the type's name is the registered one, whatever
    /// this gives) and its file system.
    fn mount(
        &self,
        s: &Sleepable,
        req: &MountRequest<'_>,
    ) -> Result<(MountInfo, Box<dyn FileSystem>), Errno>;

    /// Whether users outside any jail may mount this type under `vfs.usermount`, because it
    /// guards itself, although it does not delegate its administration (`VFCF_DELEGADMIN`,
    /// which `lsvfs` shows). FreeBSD's knob lets users mount every type.
    fn users_may_mount(&self) -> bool {
        false
    }

    /// `MNT_UPDATE` of `m`, with what `req` asks; `None` leaves it to the generic update of
    /// flags and of `MNT_RDONLY` through [`FileSystem::set_read_only`].
    fn update(
        &self,
        _s: &Sleepable,
        _m: &Arc<Mount>,
        _req: &MountRequest<'_>,
    ) -> Option<Result<(), Errno>> {
        None
    }
}

/// A registered type.
pub struct Entry {
    name: &'static str,
    /// `VFCF_*`.
    flags: i32,
    /// `None` for the kernel's own, which `nmount` mounts itself.
    ops: Option<Arc<dyn FsType>>,
    /// Mounts made through [`mount`] that are not dropped yet, and mounts under way.
    mounts: AtomicUsize,
}

impl core::fmt::Debug for Entry {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Entry({})", self.name)
    }
}

impl Entry {
    #[must_use]
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// Its `VFCF_*` flags.
    #[must_use]
    pub fn flags(&self) -> i32 {
        self.flags
    }

    /// Whether users may mount it under `vfs.usermount`.
    #[must_use]
    pub fn users_may_mount(&self) -> bool {
        self.flags & abi::mount::VFCF_DELEGADMIN != 0
            || self.ops.as_ref().is_some_and(|o| o.users_may_mount())
    }

    /// Whether a module provides it.
    #[must_use]
    pub fn is_module(&self) -> bool {
        self.ops.is_some()
    }
}

/// What keeps a type registered: held by each mount of it, and by a mount under way.
pub(crate) struct TypeHold(Arc<Entry>);

impl Drop for TypeHold {
    fn drop(&mut self) {
        self.0.mounts.fetch_sub(1, Ordering::AcqRel);
    }
}

/// The types, in the order registered (`vfsconf`'s list, which `lsvfs` shows in that order), and
/// the names ever registered, which stay: a module's type is registered again by name when it
/// is loaded again.
struct Types {
    list: Vec<Arc<Entry>>,
    names: Vec<&'static str>,
}

static TYPES: PreemptLock<Types> = PreemptLock::new(Types {
    list: Vec::new(),
    names: Vec::new(),
});

/// `name` in the kernel's memory, made once.
fn kernel_name(t: &mut Types, name: &str) -> &'static str {
    if let Some(&n) = t.names.iter().find(|&&n| n == name) {
        return n;
    }
    let n: &'static str = Box::leak(String::from(name).into_boxed_str());
    t.names.push(n);
    n
}

/// Registers the kernel's own type `name`, which `nmount` mounts itself.
pub fn register_builtin(name: &'static str, flags: i32) {
    let mut t = TYPES.lock();
    if t.list.iter().any(|e| e.name == name) {
        return;
    }
    t.names.push(name);
    t.list.push(Arc::new(Entry {
        name,
        flags,
        ops: None,
        mounts: AtomicUsize::new(0),
    }));
}

/// Registers type `name` of a module (`vfs_register`); `EEXIST` if a type has the name.
pub fn register(name: &str, flags: i32, ops: Arc<dyn FsType>) -> Result<(), Errno> {
    if name.is_empty() || name.len() >= abi::mount::MFSNAMELEN {
        return Err(Errno::EINVAL);
    }
    let mut t = TYPES.lock();
    if t.list.iter().any(|e| e.name == name) {
        return Err(Errno::EEXIST);
    }
    let name = kernel_name(&mut t, name);
    t.list.push(Arc::new(Entry {
        name,
        flags,
        ops: Some(ops),
        mounts: AtomicUsize::new(0),
    }));
    Ok(())
}

/// Removes a module's type `name` (`vfs_unregister`): `EBUSY` while anything of a mount of it is
/// left, `ENOENT` if there is none of that name or it is the kernel's. After it, nothing of the
/// module's type is called again.
pub fn unregister(name: &str) -> Result<(), Errno> {
    let mut t = TYPES.lock();
    let i = t
        .list
        .iter()
        .position(|e| e.name == name && e.is_module())
        .ok_or(Errno::ENOENT)?;
    // Holds are taken under this lock, so none is being taken now.
    if t.list[i].mounts.load(Ordering::Acquire) != 0 {
        return Err(Errno::EBUSY);
    }
    t.list.remove(i);
    Ok(())
}

/// The type of that name (`vfs_byname`).
#[must_use]
pub fn find(name: &[u8]) -> Option<Arc<Entry>> {
    let name = name.strip_suffix(b"\0").unwrap_or(name);
    TYPES
        .lock()
        .list
        .iter()
        .find(|e| e.name.as_bytes() == name)
        .cloned()
}

/// Every type, in the order registered.
#[must_use]
pub fn list() -> Vec<Arc<Entry>> {
    TYPES.lock().list.clone()
}

/// A hold on `e`, if it is still registered.
fn hold(e: &Arc<Entry>) -> Option<TypeHold> {
    let t = TYPES.lock();
    if !t.list.iter().any(|x| Arc::ptr_eq(x, e)) {
        return None;
    }
    e.mounts.fetch_add(1, Ordering::AcqRel);
    Some(TypeHold(Arc::clone(e)))
}

/// A new mount of a module's type `e` for `req`, not yet attached anywhere: `ENODEV` if the type
/// is the kernel's or has gone.
pub fn mount(s: &Sleepable, e: &Arc<Entry>, req: &MountRequest<'_>) -> Result<Arc<Mount>, Errno> {
    let ops = e.ops.as_ref().ok_or(Errno::ENODEV)?;
    let held = hold(e).ok_or(Errno::ENODEV)?;
    let (mut info, fs) = ops.mount(s, req)?;
    info.type_name = e.name;
    let m = Mount::new_held(info, fs, Some(held));
    m.fs().mounted(&m);
    Ok(m)
}

/// `MNT_UPDATE` of `m`, a mount of a module's type: the type's own, or `None` for the generic.
pub fn update(s: &Sleepable, m: &Arc<Mount>, req: &MountRequest<'_>) -> Option<Result<(), Errno>> {
    let ops = find(m.type_name().as_bytes())?.ops.clone()?;
    ops.update(s, m, req)
}
