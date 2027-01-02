// SPDX-License-Identifier: BSD-2-Clause
//! Mounted file systems (FreeBSD's `struct mount` and `vfsops`), and the
//! table of their in-core vnodes (docs/storage/vfs.md §4.1, §11).
//!
//! Each mount keeps one vnode per inode in use: [`Mount::vget`] returns the
//! existing one or has the file system load the inode. The table holds a
//! strong reference to every vnode, so a vnode is only ever freed on
//! purpose: by [`Mount::prune`] (the vnode reclaimer) or at unmount, both
//! in thread context, where reclaiming may sleep.
//!
//! Behavior reference: sys/kern/vfs_mount.c, sys/kern/vfs_subr.c
//! (`vfs_getnewfsid`, `vget`, `vnlru`).

use alloc::boxed::Box;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::any::Any;
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use abi::errno::Errno;
use abi::mount::Fid;
use sched::lock::{LockClass, Mutex};
use sched::{Sleepable, WaitQueue};
use security::Cred;
use sync::{Once, PreemptLock};

use crate::node::{DirectoryNode, NodeOps};
use crate::vnode::Vnode;

/// A file system's counts for `statfs`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FsStats {
    /// The fundamental block size (`f_bsize`).
    pub bsize: u64,
    /// The preferred I/O size (`f_iosize`).
    pub iosize: u64,
    pub blocks: u64,
    pub bfree: u64,
    /// Free blocks an unprivileged user may use (may be negative).
    pub bavail: i64,
    pub files: u64,
    pub ffree: i64,
    /// The type number `statfs` reports, when it is not the mount's own
    /// (nullfs reports the lower file system's, `nullfs_statfs`).
    pub type_num: Option<u32>,
    /// The `MNT_*` flags `statfs` shows of the mount's, when not all
    /// (fdescfs shows only `MNT_IGNORE`, `fdesc_statfs`).
    pub flags_mask: Option<u64>,
    /// The longest name (`f_namemax`), when not `NAME_MAX` (ZFS's follows its `longname`).
    pub namemax: Option<u32>,
}

/// The nodes a rename involves, locked exclusive (docs/storage/vfs.md §5).
pub struct Rename<'a> {
    pub from_dir: &'a mut dyn DirectoryNode,
    pub from_name: &'a [u8],
    pub from_ino: u64,
    pub from: &'a mut NodeOps,
    /// The target directory, or `None` when it is `from_dir`.
    pub to_dir: Option<&'a mut dyn DirectoryNode>,
    pub to_name: &'a [u8],
    /// What `to_name` names now, replaced by the rename (the generic layer
    /// checked the kinds match and a directory is empty).
    pub to: Option<(u64, &'a mut NodeOps)>,
    /// The caller's credential.
    pub cred: &'a Cred,
}

impl core::fmt::Debug for Rename<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Rename")
            .field("from_ino", &self.from_ino)
            .field("to_ino", &self.to.as_ref().map(|t| t.0))
            .finish_non_exhaustive()
    }
}

/// What is asked of a file system about a record lock ([`FileSystem::advlock`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Advlock {
    /// Which lock is in the way of one of this type (`F_GETLK`).
    Test(crate::lockf::LockType),
    /// Lock (`F_SETLK`), or `wait` until it can (`F_SETLKW`).
    Lock {
        ty: crate::lockf::LockType,
        wait: bool,
    },
    Unlock,
}

/// A file system type's operations on one mounted instance.
pub trait FileSystem: Send + Sync + Any {
    /// The root directory's inode.
    fn root(&self) -> u64;

    /// Builds the in-core node for inode `ino` (a `vget` that missed). The
    /// node comes back in its [`reclaim`](crate::Node::reclaim).
    fn load(&self, s: &Sleepable, ino: u64) -> Result<NodeOps, Errno>;

    /// What a load holds from before the mount's load lock until it ends, taken
    /// by [`Mount::vget`] ahead of that lock: ZFS's hold against its teardown
    /// (`zfs_enter`, which FreeBSD's `zfs_vget` and lookups take before
    /// `zfs_zget`), so that every path takes it before the load lock and none
    /// waits for it while holding that lock. `None` by default.
    fn load_guard(&self, _s: &Sleepable) -> Result<Option<Box<dyn Any>>, Errno> {
        Ok(None)
    }

    /// This file system's name for `v`, one of its files, that finds it again later
    /// (`VOP_VPTOFH`); by default there is none.
    fn handle(&self, _s: &Sleepable, _v: &Arc<Vnode>) -> Result<Fid, Errno> {
        Err(Errno::EOPNOTSUPP)
    }

    /// The file of this file system, which is `m`'s, that [`handle`](Self::handle) named so
    /// (`VFS_FHTOVP`). The caller keeps `m` from being unmounted ([`Mount::try_busy`]); `fid`
    /// is whatever a program passed.
    fn by_handle(&self, _s: &Sleepable, _m: &Arc<Mount>, _fid: &Fid) -> Result<Arc<Vnode>, Errno> {
        Err(Errno::EOPNOTSUPP)
    }

    fn statfs(&self, s: &Sleepable) -> Result<FsStats, Errno>;

    /// What `statfs` shows after the type's name and a dot (`f_fstypename`: FreeBSD's fusefs
    /// says `fusefs.sshfs`); nothing by default. Asked once, at mount.
    fn subtype(&self) -> Option<Vec<u8>> {
        None
    }

    /// Told the mount it is, once that is made (a module's: [`crate::types::mount`]), for what
    /// it changes of the mount itself later, as FreeBSD's ZFS sets its mount's flags from its
    /// property callbacks ([`Mount::set_flags`]). Hold it weakly: the mount holds the file
    /// system.
    fn mounted(&self, _m: &Arc<Mount>) {}

    /// Moves `r.from` from one name to another.
    fn rename(&self, s: &Sleepable, r: Rename<'_>) -> Result<(), Errno>;

    /// Swaps the files `r.from_name` and `r.to_name` name, `r.to` being
    /// there (`AT_RENAME_EXCHANGE`); a file system that cannot says
    /// `EOPNOTSUPP`, as UFS and ZFS do.
    fn exchange(&self, _s: &Sleepable, _r: Rename<'_>) -> Result<(), Errno> {
        Err(Errno::EOPNOTSUPP)
    }

    /// `pathconf`'s answer for `name` about a node of `kind` (FreeBSD's
    /// `VOP_PATHCONF`); by default, `vop_stdpathconf`'s.
    fn pathconf(&self, _kind: crate::Kind, name: u32) -> Result<i64, Errno> {
        std_pathconf(name)
    }

    /// Writes what is dirty; with `wait`, until it is on the disk.
    fn sync(&self, _s: &Sleepable, _wait: bool) -> Result<(), Errno> {
        Ok(())
    }

    /// The syncer's call, once a second: write what was dirtied at or
    /// before `before`, on the kernel's monotonic clock (nanoseconds since
    /// boot), which a file system's buffer cache is given.
    fn sync_aged(&self, _s: &Sleepable, _before: u64) {}

    /// The first step of an unmount, before the check that its files are not in use: may
    /// refuse it, and lets go of what the file system itself holds of its files (ZFS's releases
    /// left to a task, its unlinked set's drain), so they do not keep it; with `force`, also
    /// stops new operations, which then fail (FreeBSD's `zfs_umount` before its `vflush`).
    fn begin_unmount(&self, _s: &Sleepable, _force: bool) -> Result<(), Errno> {
        Ok(())
    }

    /// Whether the calling user, who has no privilege to unmount, may unmount this file system
    /// (a type with delegated administration, `VFCF_DELEGADMIN`, decides itself: ZFS by the
    /// `mount` permission of `zfs allow`). Asked by `unmount(2)` only, not by the unmounts a
    /// file system makes itself.
    fn user_may_unmount(&self, _s: &Sleepable) -> Result<(), Errno> {
        Err(Errno::EPERM)
    }

    /// The unmount that [`begin_unmount`](Self::begin_unmount) began did not happen: its files
    /// were in use.
    fn unmount_aborted(&self, _s: &Sleepable) {}

    /// A lookup crossed `v`, a directory of this file system's that is an automount point
    /// ([`crate::Node::automount`]) with nothing mounted on it: mounts what belongs there with
    /// [`crate::Namespace::mount`] (FreeBSD's `zfsctl_snapdir_lookup` makes the mount with
    /// `mount_snapshot` and the lookup then crosses it). Where several lookups meet, one mounts
    /// and the others find it done. Not mounting is not an error: the lookup then finds `v`.
    fn cross(
        &self,
        _s: &Sleepable,
        _v: &Arc<Vnode>,
        _ns: &crate::namei::Namespace,
    ) -> Result<(), Errno> {
        Ok(())
    }

    /// An unmount of `m` is about to check that nothing is mounted on its files: takes down
    /// what this file system itself mounted there (ZFS's `zfsctl_umount_snapshots`), forced
    /// with `force`, so that the check finds them gone.
    fn before_unmount(
        &self,
        _s: &Sleepable,
        _m: &Arc<Mount>,
        _ns: &crate::namei::Namespace,
        _force: bool,
    ) -> Result<(), Errno> {
        Ok(())
    }

    /// The last step of an unmount, every vnode reclaimed. Its files are gone by then, so this
    /// should not fail: an error leaves the mount in place with none of its files (UFS's final
    /// write can; docs/storage/vfs.md §16.1).
    fn unmount(&self, _s: &Sleepable) -> Result<(), Errno> {
        Ok(())
    }

    /// The file system's own `f_fsid` and the `st_dev` of its files, when it has them (ZFS's
    /// come from the dataset's GUID); otherwise both are the mount's id. Asked once, at mount.
    fn fsid(&self) -> Option<([i32; 2], u64)> {
        None
    }

    /// Goes read-only (written out and marked clean) or read-write, for
    /// `MNT_UPDATE`; `force` lets an unclean file system go read-write.
    /// By default the change is refused.
    fn set_read_only(&self, _s: &Sleepable, _read_only: bool, _force: bool) -> Result<(), Errno> {
        Err(Errno::EOPNOTSUPP)
    }

    /// Reads the file system's metadata from the disk again
    /// (`MNT_RELOAD`), on a read-only mount: a checker changed the disk
    /// under it. By default it is refused.
    fn reload(&self, _s: &Sleepable) -> Result<(), Errno> {
        Err(Errno::EOPNOTSUPP)
    }

    /// Whether a new file's name goes in the name cache. FreeBSD's tmpfs
    /// leaves it out (a later lookup finds it in the directory's hash as
    /// fast); UFS puts it in.
    fn caches_created(&self) -> bool {
        true
    }

    /// Whether the name cache holds this file system's names. nullfs's
    /// lookups go to the layer below each time, whose cache answers
    /// (`null_lookup` enters nothing); fdescfs's names are each process's
    /// own descriptors.
    fn name_cache(&self) -> bool {
        true
    }

    /// [`crate::namei::Namespace::child`]'s lookup in `dir` without the
    /// directory's lock, for a file system whose names are not cached:
    /// `None` takes the lock and asks the node. fdescfs answers here from
    /// the caller's descriptor table, which is locked before vnodes
    /// (FreeBSD's `fdesc_lookup` unlocks its directory likewise).
    /// What goes with the vnode it finds is added to `carried`.
    fn lookup_unlocked(
        &self,
        _s: &Sleepable,
        _dir: &Arc<Vnode>,
        _name: &[u8],
        _carried: &mut Carried,
    ) -> Option<Result<Arc<Vnode>, Errno>> {
        None
    }

    /// `..` of the directory `dir`, not the mount's root, without its lock; `None` asks the
    /// node ([`crate::DirectoryNode::parent`]). Asked only of a file system whose names are
    /// not cached.
    fn parent_unlocked(
        &self,
        _s: &Sleepable,
        _dir: &Arc<Vnode>,
    ) -> Option<Result<Arc<Vnode>, Errno>> {
        None
    }

    /// `readdir` of `dir` without its lock (fdescfs's), or `None`.
    fn readdir_unlocked(
        &self,
        _s: &Sleepable,
        _dir: &Vnode,
        _from: u64,
        _f: &mut dyn FnMut(crate::node::DirEntry<'_>) -> bool,
    ) -> Option<Result<(), Errno>> {
        None
    }

    /// `readlink` of `v` without its lock (fdescfs's), or `None`.
    fn readlink_unlocked(&self, _s: &Sleepable, _v: &Vnode) -> Option<Result<Vec<u8>, Errno>> {
        None
    }

    /// `setattr` of `v` for `cred` in place of the generic layer's, or
    /// `None`: fdescfs passes it to the file the descriptor holds.
    fn setattr_unlocked(
        &self,
        _s: &Sleepable,
        _v: &Vnode,
        _a: &crate::node::SetAttr,
        _cred: &crate::ops::Cred,
    ) -> Option<Result<(), Errno>> {
        None
    }

    /// Whether names can neither be made nor removed here (fdescfs's):
    /// removals and renames are `EROFS`, a new name is what its lookup
    /// says (`EEXIST`, or its error).
    fn fixed_names(&self) -> bool {
        false
    }

    /// Whether the file system makes the namespace and attribute decisions itself (docs/storage/vfs.md
    /// §16, K3), as FreeBSD's ZFS does in its vnode operations: access ([`crate::node::Node::access`]),
    /// the sticky bit and file flags on a removal or rename, the owner, flag and privilege rules
    /// of a `setattr`, a new node's group, set-group-ID bit and inheritance, and the checks of
    /// extended attributes. The generic layer then keeps only the structural rules: a read-only
    /// mount, `.` and `..`, kinds, mount points, `ETXTBSY`.
    fn decides(&self) -> bool {
        false
    }

    /// Whether access is checked against its nodes' modes; one that says
    /// no answers [`FileSystem::access`] itself.
    fn checks_access(&self) -> bool {
        true
    }

    /// `copy_file_range` between two of its files, `inv` and `outv`, both regular and below any
    /// layer (FreeBSD's `VOP_COPY_FILE_RANGE`, asked when both mounts are of this type: ZFS
    /// clones blocks across the datasets of a pool); the bytes copied, `len` at most. Both
    /// ranges are range-locked, and `len` already cut to `RLIMIT_FSIZE`; the file system
    /// clears set-id bits as its `write` does and keeps [`Vnode::cached_size`] (FreeBSD's
    /// clone tells its knotes nothing), the caller sends inotify's events. `incred` and `outcred` are FreeBSD's, the files' (for now both the caller's: the
    /// files keep no credential of their opener). `None` leaves it to the generic copy
    /// (`ENOSYS`), which refuses `COPY_FILE_RANGE_CLONE`.
    #[allow(clippy::too_many_arguments)] // `VOP_COPY_FILE_RANGE`'s
    fn copy_file_range(
        &self,
        _s: &Sleepable,
        _inv: &Vnode,
        _inoff: u64,
        _outv: &Vnode,
        _outoff: u64,
        _len: u64,
        _flags: u32,
        _incred: &Cred,
        _outcred: &Cred,
    ) -> Option<Result<u64, Errno>> {
        None
    }

    /// Whether `read` and `write` must reach it with no page fault possible in their copies
    /// (FreeBSD's `MNTK_NO_IOPF`, which ZFS sets): its own locks, held across the copy, are
    /// the ones its pager takes, so the copies do not fault and the transfer is retried in
    /// pieces with the next page brought in between (`vn_io_fault`).
    fn no_fault_io(&self) -> bool {
        false
    }

    /// Whether its writes apply `RLIMIT_FSIZE` themselves, refusing a write that would
    /// cross it (`vn_rlimit_fsize`, as FreeBSD's ZFS calls it at the offset its append lock
    /// fixes), where the generic layer otherwise cuts the write to it first, as FreeBSD's UFS
    /// and tmpfs do (`vn_rlimit_fsizex`).
    fn limits_writes(&self) -> bool {
        false
    }

    /// Whether it wants to be told of opens and closes ([`Self::open`], [`Self::close`]);
    /// asked once, at mount.
    fn tracks_opens(&self) -> bool {
        false
    }

    /// `v` is being opened by `cred` with `flags` (`FREAD`, `FWRITE`, `O_EXEC`), who may: an
    /// error is the open's (FreeBSD's `VOP_OPEN`). Also for a program about to run. No lock
    /// of `v` is held.
    fn open(
        &self,
        _s: &Sleepable,
        _v: &Arc<Vnode>,
        _flags: u32,
        _cred: &Cred,
    ) -> Result<(), Errno> {
        Ok(())
    }

    /// The last descriptor of an open that [`Self::open`] allowed goes (`VOP_CLOSE`), `flags`
    /// being the open file's now; `close(2)` returns the error. As `open` otherwise.
    fn close(
        &self,
        _s: &Sleepable,
        _v: &Arc<Vnode>,
        _flags: u32,
        _cred: &Cred,
    ) -> Result<(), Errno> {
        Ok(())
    }

    /// Whether what its files are is somebody else's to say, each time anew: a name is asked for
    /// once in a rename, and a hole is looked for without the size being asked first.
    fn is_remote(&self) -> bool {
        false
    }

    /// A process's record lock on `v` (`VOP_ADVLOCK`); `None` leaves it to the kernel's own
    /// ([`crate::lockf`]). A question answers with the lock in the way, if there is one.
    fn advlock(
        &self,
        _s: &Sleepable,
        _v: &Arc<Vnode>,
        _how: Advlock,
        _pid: i32,
        _start: u64,
        _end: u64,
    ) -> Option<Result<Option<crate::lockf::Lock>, Errno>> {
        None
    }

    /// Process `pid` closed a descriptor of `v`, so that its record locks on it go. Asked of
    /// those that track opens.
    fn drop_locks(&self, _s: &Sleepable, _v: &Arc<Vnode>, _pid: i32) {}

    /// `posix_fallocate` of a regular file (`VOP_ALLOCATE`); `None` for the generic one, which
    /// only makes the file long enough.
    fn allocate(
        &self,
        _s: &Sleepable,
        _v: &Arc<Vnode>,
        _offset: u64,
        _len: u64,
    ) -> Option<Result<(), Errno>> {
        None
    }

    /// `fspacectl` of a regular file, the range as the caller gave it, past the end too;
    /// `None` for the generic one, which writes zeros ([`Vnode::deallocate`]).
    fn punch(
        &self,
        _s: &Sleepable,
        _v: &Vnode,
        _offset: u64,
        _len: u64,
    ) -> Option<Result<(), Errno>> {
        None
    }

    /// `FIOBMAP2` (`VOP_BMAP`): where block `n` of the file is on what holds it, and how many
    /// blocks after and before it are there in a row; `None` if it does not say.
    fn block_map(
        &self,
        _s: &Sleepable,
        _v: &Vnode,
        _n: u64,
    ) -> Option<Result<(u64, u32, u32), Errno>> {
        None
    }

    /// Whether `posix_fallocate` of a regular file is supported. FreeBSD's ZFS has no
    /// `VOP_ALLOCATE`: the call answers `EOPNOTSUPP` there.
    fn can_allocate(&self) -> bool {
        true
    }

    /// An `ioctl` request on an open regular file or directory of this file system (FreeBSD's
    /// `VOP_IOCTL`: ZFS's project requests); `None` is not its request. `arg` is the request's
    /// argument, copied in and out by the caller; `fflag` the open file's flags. The caller holds
    /// no lock of the vnode: the file system takes the one its request needs (`VOP_IOCTL`'s
    /// `vn_lock`).
    fn vnode_ioctl(
        &self,
        _s: &Sleepable,
        _v: &Vnode,
        _req: u32,
        _arg: &mut [u8],
        _fflag: u32,
        _cred: &Cred,
    ) -> Option<Result<usize, Errno>> {
        None
    }

    /// Whether `v` may be accessed as `want` (`VREAD`, `VWRITE`, `VEXEC`)
    /// says, for a file system that does not check its nodes' modes:
    /// fdescfs's is what the descriptor is open for (`fdesc_access`). May
    /// be called with `v` locked.
    fn access(&self, _s: &Sleepable, _v: &Vnode, _want: u32) -> Result<(), Errno> {
        Ok(())
    }

    fn as_any(&self) -> &dyn Any;
}

/// What goes with a vnode a lookup found, besides the vnode: the limits
/// of the descriptor it came from (fdescfs's `nodup`, FreeBSD's
/// `ni_filecaps` and `NIRES_BENEATH`), the kernel's own type. One value
/// for a whole lookup, which each file system that has something to add
/// narrows.
pub type Carried = Option<Box<dyn Any>>;

/// `pathconf` answers every file system shares (FreeBSD's
/// `vop_stdpathconf`): `EINVAL` for what a file system must answer itself.
pub fn std_pathconf(name: u32) -> Result<i64, Errno> {
    use abi::fcntl::*;
    match name {
        _PC_ASYNC_IO => Ok(POSIX_ASYNCHRONOUS_IO),
        _PC_PATH_MAX => Ok(PATH_MAX as i64),
        _PC_ACL_EXTENDED
        | _PC_ACL_NFS4
        | _PC_CAP_PRESENT
        | _PC_DEALLOC_PRESENT
        | _PC_INF_PRESENT
        | _PC_MAC_PRESENT
        | _PC_NAMEDATTR_ENABLED
        | _PC_HAS_NAMEDATTR
        | _PC_HAS_HIDDENSYSTEM
        | _PC_CLONE_BLKSIZE
        | _PC_CASE_INSENSITIVE => Ok(0),
        _ => Err(Errno::EINVAL),
    }
}

/// What a mount is called and how (`struct statfs`'s strings and flags).
#[derive(Clone, Debug)]
pub struct MountInfo {
    /// The type's name (`f_fstypename`).
    pub type_name: &'static str,
    /// `MNT_*` flags when mounted ([`Mount::flags`] has them now).
    pub flags: u64,
    /// What it was mounted from (`f_mntfromname`).
    pub from: Vec<u8>,
    /// The preferred I/O size (`st_blksize`, `f_iosize`).
    pub io_size: u32,
}

/// Taken under vnode locks (a lookup's directory), and held while the
/// file system loads an inode, which takes the file system's own locks.
/// A layered file system's load gets the vnode below from its mount, so
/// two nest: always the upper mount's first, as nothing below calls up.
static VGET: LockClass = LockClass::new_dup_ok("vget", 342);
static RENAME: LockClass = LockClass::new("rename", 320);

/// A mounted file system.
pub struct Mount {
    /// Its key, unique among mounts: what makes two files of one file system (cross-device
    /// checks, the name cache's purge, `MNT_BYFSID`), and by default `st_dev` and `fsid`.
    pub id: u64,
    /// `f_fsid` and the `st_dev` of its files ([`FileSystem::fsid`]).
    fsid: [i32; 2],
    dev: u64,
    /// The type's number (`f_type`).
    pub type_num: u32,
    info: MountInfo,
    /// [`FileSystem::subtype`].
    subtype: Option<Vec<u8>>,
    /// What it is mounted from now (`f_mntfromname`): `info`'s until a file system renames it.
    from: PreemptLock<Vec<u8>>,
    /// `MNT_*` flags now.
    flags: AtomicU64,
    /// Where it is mounted (`f_mntonname`).
    on: PreemptLock<Vec<u8>>,
    fs: Fs,
    /// The in-core vnodes by inode.
    table: PreemptLock<intmap::IntMap<u64, Arc<Vnode>>>,
    /// Serializes loads, so an inode is loaded once (docs/storage/vfs.md §4.1).
    loading: Mutex<()>,
    /// Serializes renames between directories (docs/storage/vfs.md §5).
    rename: Mutex<()>,
    /// The directory this file system is mounted on (`None` for the root).
    covered: PreemptLock<Option<Arc<Vnode>>>,
    /// Its root vnode, once looked up, so crossing into the file system
    /// costs no table lookup (FreeBSD's `mnt_rootvnode`).
    root: Once<Weak<Vnode>>,
    /// That vnode, if it was reclaimed before the unmount: the covered directory names it with no
    /// count, so its memory stays until the unmount withdraws the name.
    late_root: PreemptLock<Option<Arc<Vnode>>>,
    /// An unmount is under way (`MNTK_UNMOUNT`).
    unmounting: AtomicBool,
    /// Every vnode is reclaimed for an unmount, and no new one may come ([`Mount::flush`]).
    flushed: AtomicBool,
    /// Those at work on the whole of it ([`Mount::try_busy`], `mnt_lockref`), and the unmount
    /// that waits for them.
    busy: AtomicUsize,
    idle: WaitQueue,
    /// The mounts layered on this one (nullfs's, `mnt_uppers`): told of
    /// files that go, and keeping this one mounted.
    uppers: PreemptLock<Vec<(u64, Weak<Mount>)>>,
    /// Whether `uppers` has any, read without its lock on every removal.
    has_uppers: AtomicBool,
    /// [`FileSystem::name_cache`] and [`FileSystem::checks_access`], asked
    /// once: lookups and access checks read them on every call.
    names_cached: bool,
    access_checked: bool,
    decided: bool,
    no_fault: bool,
    limits: bool,
    /// [`FileSystem::tracks_opens`].
    tracks_opens: bool,
}

/// A mount's file system. A built-in type's stays as long as the mount. A module's goes when
/// the mount ends ([`Mount::end`]), as FreeBSD's `vfs_mount_destroy` frees the mount and lowers
/// its type's count once the references drain, even while a forced unmount leaves files open:
/// then the module may be unloaded, and the mount's later callers meet a dead file system.
enum Fs {
    BuiltIn(Box<dyn FileSystem>),
    /// `None` once ended. [`Mount::fs`] lends a clone of the `Arc`, so its count is FreeBSD's
    /// `mnt_ref`, which the end drains.
    Module {
        live: PreemptLock<Option<Arc<Live>>>,
        ended: AtomicBool,
        drained: WaitQueue,
    },
}

/// A module's file system and the registration of its type (`types::mount`), which it keeps.
pub struct Live {
    /// First, so the file system, whose code is the module's, is dropped before the type.
    fs: Box<dyn FileSystem>,
    _type: crate::types::TypeHold,
}

impl core::fmt::Debug for Live {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Live")
    }
}

/// What [`Mount::fs`] lends: the file system, or after a module's mount ended a dead one
/// (FreeBSD's `dead_vnodeops`, whose calls fail).
pub struct FsRef<'a> {
    lent: Lent<'a>,
}

enum Lent<'a> {
    Plain(&'a dyn FileSystem),
    Held(Option<Arc<Live>>, &'a Mount),
    Dead,
}

impl core::fmt::Debug for FsRef<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self.lent {
            Lent::Plain(_) => "FsRef(built in)",
            Lent::Held(..) => "FsRef(a module's)",
            Lent::Dead => "FsRef(dead)",
        })
    }
}

impl core::ops::Deref for FsRef<'_> {
    type Target = dyn FileSystem;

    fn deref(&self) -> &Self::Target {
        match &self.lent {
            Lent::Plain(fs) => *fs,
            Lent::Held(Some(live), _) => &*live.fs,
            Lent::Held(None, _) | Lent::Dead => &DeadFs,
        }
    }
}

impl FsRef<'_> {
    /// What `drop` does, for a module's drop glue to call (a trait's method cannot be named in
    /// a table of exports).
    ///
    /// Done twice it does nothing more: the reference it lent is given back once.
    pub fn release(&mut self) {
        if let Lent::Held(live, m) = &mut self.lent {
            drop(live.take());
            if let Fs::Module { ended, drained, .. } = &m.fs
                && ended.load(Ordering::SeqCst)
            {
                drained.wake_all();
            }
        }
    }
}

impl Drop for FsRef<'_> {
    fn drop(&mut self) {
        self.release();
    }
}

/// The file system of a mount that ended: every call fails, as a dead vnode's do.
struct DeadFs;

impl FileSystem for DeadFs {
    fn root(&self) -> u64 {
        0
    }

    fn load(&self, _s: &Sleepable, _ino: u64) -> Result<NodeOps, Errno> {
        Err(Errno::EBADF)
    }

    fn statfs(&self, _s: &Sleepable) -> Result<FsStats, Errno> {
        Err(Errno::EBADF)
    }

    fn rename(&self, _s: &Sleepable, _r: Rename<'_>) -> Result<(), Errno> {
        Err(Errno::EBADF)
    }

    fn sync(&self, _s: &Sleepable, _wait: bool) -> Result<(), Errno> {
        Ok(())
    }

    fn unmount(&self, _s: &Sleepable) -> Result<(), Errno> {
        Err(Errno::EBADF)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A mount that is not unmounted meanwhile ([`Mount::try_busy`]).
#[derive(Debug)]
pub struct Busy<'a>(&'a Mount);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        if self.0.busy.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.0.idle.wake_all();
        }
    }
}

impl core::fmt::Debug for Mount {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Mount({:#x}, {})", self.id, self.info.type_name)
    }
}

/// Mounts so far, for file system ids.
static MOUNTS: AtomicU64 = AtomicU64::new(0);

/// A file system type's number (`vfc_typenum`): FreeBSD hashes the name
/// (32-bit FNV-1 from its own seed, low 8 bits, 0 made 1). FreeBSD then
/// moves a colliding type to the next free number; the types here do not
/// collide.
#[must_use]
#[inline]
pub const fn type_num(name: &str) -> u32 {
    let b = name.as_bytes();
    let mut h: u32 = 33_554_467; // FreeBSD's `FNV1_32_INIT`
    let mut i = 0;
    while i < b.len() {
        h = h.wrapping_mul(0x0100_0193) ^ b[i] as u32;
        i += 1;
    }
    match h & 0xff {
        0 => 1,
        n => n,
    }
}

/// A new file system id for type `type_num`, as FreeBSD's
/// `vfs_getnewfsid` makes them: `makedev(255, type << 24 | mount)`.
fn new_fsid(type_num: u32) -> u64 {
    let n = MOUNTS.fetch_add(1, Ordering::Relaxed);
    u64::from(type_num & 0xff) << 24 | (n & 0xff00) << 8 | 0xff00 | (n & 0xff)
}

impl Mount {
    /// A mount of `fs`, not yet attached anywhere.
    #[must_use]
    pub fn new(info: MountInfo, fs: Box<dyn FileSystem>) -> Arc<Self> {
        Self::new_held(info, fs, None)
    }

    /// A mount, holding its type's registration if it is a module's.
    pub(crate) fn new_held(
        info: MountInfo,
        fs: Box<dyn FileSystem>,
        held: Option<crate::types::TypeHold>,
    ) -> Arc<Self> {
        let type_num = type_num(info.type_name);
        let names_cached = fs.name_cache();
        let access_checked = fs.checks_access();
        let decided = fs.decides();
        let no_fault = fs.no_fault_io();
        let limits = fs.limits_writes();
        let tracks_opens = fs.tracks_opens();
        let subtype = fs.subtype();
        let id = new_fsid(type_num);
        let (fsid, dev) = fs.fsid().unwrap_or((
            [
                i32::from_ne_bytes(u32::try_from(id & 0xffff_ffff).unwrap_or(0).to_ne_bytes()),
                i32::try_from(type_num).unwrap_or(0),
            ],
            id,
        ));
        Arc::new(Self {
            names_cached,
            access_checked,
            decided,
            no_fault,
            limits,
            tracks_opens,
            subtype,
            id,
            fsid,
            dev,
            type_num,
            flags: AtomicU64::new(info.flags),
            from: PreemptLock::new(info.from.clone()),
            info,
            on: PreemptLock::new(Vec::new()),
            fs: match held {
                None => Fs::BuiltIn(fs),
                Some(t) => Fs::Module {
                    live: PreemptLock::new(Some(Arc::new(Live { fs, _type: t }))),
                    ended: AtomicBool::new(false),
                    drained: WaitQueue::new(),
                },
            },
            table: PreemptLock::new(intmap::IntMap::new()),
            loading: Mutex::new(&VGET, ()),
            rename: Mutex::new(&RENAME, ()),
            covered: PreemptLock::new(None),
            root: Once::new(),
            late_root: PreemptLock::new(None),
            unmounting: AtomicBool::new(false),
            flushed: AtomicBool::new(false),
            busy: AtomicUsize::new(0),
            idle: WaitQueue::new(),
            uppers: PreemptLock::new(Vec::new()),
            has_uppers: AtomicBool::new(false),
        })
    }

    /// Records `upper` as layered on this mount (`vfs_register_upper_from_vp`):
    /// until it goes, this one stays mounted. `ENOENT` while this one is
    /// being unmounted.
    pub fn add_upper(&self, upper: &Arc<Mount>) -> Result<(), Errno> {
        if self.unmounting.load(Ordering::Acquire) {
            return Err(Errno::ENOENT);
        }
        let mut u = self.uppers.lock();
        u.push((upper.id, Arc::downgrade(upper)));
        self.has_uppers.store(true, Ordering::Release);
        Ok(())
    }

    /// The mount whose id is `upper` is unmounted
    /// (`vfs_unregister_upper`).
    pub fn remove_upper(&self, upper: u64) {
        let mut u = self.uppers.lock();
        u.retain(|(id, _)| *id != upper);
        self.has_uppers.store(!u.is_empty(), Ordering::Release);
    }

    /// Whether its names go in the name cache ([`FileSystem::name_cache`]).
    #[must_use]
    pub fn names_cached(&self) -> bool {
        self.names_cached
    }

    /// Whether access to its nodes is checked
    /// ([`FileSystem::checks_access`]).
    #[must_use]
    pub fn access_checked(&self) -> bool {
        self.access_checked
    }

    /// [`FileSystem::no_fault_io`], asked once: every `read` and `write` reads it.
    #[must_use]
    pub fn no_fault_io(&self) -> bool {
        self.no_fault
    }

    /// [`FileSystem::tracks_opens`], asked once.
    #[must_use]
    pub fn tracks_opens(&self) -> bool {
        self.tracks_opens
    }

    /// [`FileSystem::limits_writes`], asked once.
    #[must_use]
    pub fn limits_writes(&self) -> bool {
        self.limits
    }

    /// Whether its file system decides ([`FileSystem::decides`]), asked once.
    #[must_use]
    pub fn decides(&self) -> bool {
        self.decided
    }

    /// Whether mounts are layered on this one.
    #[must_use]
    pub fn has_uppers(&self) -> bool {
        self.has_uppers.load(Ordering::Acquire)
    }

    /// Inode `ino` was removed or replaced: the mounts layered on this one
    /// let their idle vnodes of it go, top first, so the file is freed
    /// once nothing uses it (`vfs_notify_upper` with
    /// `VFS_NOTIFY_UPPER_UNLINK`).
    pub fn notify_unlinked(&self, s: &Sleepable, ino: u64) {
        if !self.has_uppers() {
            return;
        }
        let uppers: Vec<Arc<Mount>> = self
            .uppers
            .lock()
            .iter()
            .filter_map(|(_, w)| w.upgrade())
            .collect();
        for u in uppers {
            u.notify_unlinked(s, ino);
            u.reclaim_if_idle(s, ino);
        }
    }

    /// Reclaims the vnode of `ino` if nothing but the table refers to it
    /// and it is not in use; returns whether it went.
    pub fn reclaim_if_idle(&self, s: &Sleepable, ino: u64) -> bool {
        let v = {
            let mut t = self.table.lock();
            let Some(v) = t.get(&ino) else {
                return false;
            };
            if v.uses() != 0 || v.is_mount_root() {
                return false;
            }
            // Marked dying first, as `prune` claims: a name-cache hit
            // meanwhile misses, or its reference is counted here.
            v.set_dying(true);
            if Arc::strong_count(v) != 1 || v.uses() != 0 {
                v.set_dying(false);
                return false;
            }
            let v = Arc::clone(v);
            t.remove(&ino);
            v
        };
        v.reclaim(s);
        true
    }

    /// Whether an unmount is under way: nothing new may be mounted on its files.
    pub(crate) fn is_unmounting(&self) -> bool {
        self.unmounting.load(Ordering::Acquire)
    }

    /// Keeps it from being unmounted while the caller works on all of it, such as writing out what
    /// is dirty: `None` if an unmount is under way, which does that itself (`vfs_busy` with
    /// `MBF_NOWAIT`). An unmount waits for the guard to go, so its holder does not unmount.
    #[must_use]
    pub fn try_busy(&self) -> Option<Busy<'_>> {
        // Counted before the flag is read, as the unmount sets the flag before it reads the
        // count: one of the two sees the other.
        self.busy.fetch_add(1, Ordering::SeqCst);
        let held = Busy(self);
        (!self.unmounting.load(Ordering::SeqCst)).then_some(held)
    }

    /// Marks an unmount under way, once nobody works on the whole mount any more: `false` if one
    /// already is.
    pub(crate) fn begin_unmount(&self, s: &Sleepable) -> bool {
        if self.unmounting.swap(true, Ordering::SeqCst) {
            return false;
        }
        self.idle
            .wait_until(s, || self.busy.load(Ordering::SeqCst) == 0);
        true
    }

    /// An unmount failed: another may try.
    pub(crate) fn end_unmount(&self) {
        self.flushed.store(false, Ordering::Release);
        self.unmounting.store(false, Ordering::Release);
    }

    /// What it is mounted from now (`f_mntfromname`).
    #[must_use]
    pub fn from_name(&self) -> Vec<u8> {
        self.from.lock().clone()
    }

    /// Changes what it is mounted from (a file system's rename of the dataset it shows,
    /// `zfsvfs_update_fromname`).
    pub fn set_from_name(&self, from: Vec<u8>) {
        *self.from.lock() = from;
    }

    #[must_use]
    pub fn info(&self) -> &MountInfo {
        &self.info
    }

    /// `f_fsid`.
    #[must_use]
    pub fn fsid(&self) -> [i32; 2] {
        self.fsid
    }

    /// The `st_dev` of its files.
    #[must_use]
    pub fn dev(&self) -> u64 {
        self.dev
    }

    #[must_use]
    pub fn type_name(&self) -> &'static str {
        self.info.type_name
    }

    /// The type's name as `statfs` shows it, with the mount's own part
    /// ([`FileSystem::subtype`]).
    #[must_use]
    pub fn shown_type(&self) -> Vec<u8> {
        let mut name = self.info.type_name.as_bytes().to_vec();
        if let Some(sub) = &self.subtype {
            name.push(b'.');
            name.extend_from_slice(sub);
        }
        name
    }

    #[must_use]
    pub fn read_only(&self) -> bool {
        self.flags() & abi::mount::MNT_RDONLY != 0
    }

    /// Its `MNT_*` flags (`f_flags`).
    #[must_use]
    pub fn flags(&self) -> u64 {
        self.flags.load(Ordering::Acquire)
    }

    /// Changes the flags in `mask` to those in `flags` (`MNT_UPDATE`); a
    /// change of `MNT_RDONLY` goes through the file system first. A mount
    /// going read-only stops taking writes before it is written out.
    pub fn update(&self, s: &Sleepable, mask: u64, flags: u64, force: bool) -> Result<(), Errno> {
        use abi::mount::MNT_RDONLY;
        let old = self.flags();
        let new = (old & !mask) | (flags & mask);
        if (old ^ new) & MNT_RDONLY != 0 {
            if new & MNT_RDONLY != 0 {
                self.flags.fetch_or(MNT_RDONLY, Ordering::AcqRel);
                if let Err(e) = self.fs().set_read_only(s, true, force) {
                    self.flags.fetch_and(!MNT_RDONLY, Ordering::AcqRel);
                    return Err(e);
                }
            } else {
                self.fs().set_read_only(s, false, force)?;
            }
        }
        self.flags.store(new, Ordering::Release);
        Ok(())
    }

    /// Sets the flags in `set` and clears those in `clear`, from the file system itself (FreeBSD's
    /// ZFS does from its property callbacks: `readonly`, `exec`, `setuid`, `atime`), not through
    /// [`FileSystem::set_read_only`].
    pub fn set_flags(&self, set: u64, clear: u64) {
        let _ = self
            .flags
            .try_update(Ordering::AcqRel, Ordering::Acquire, |f| {
                Some((f & !clear) | set)
            });
    }

    #[must_use]
    pub fn fs(&self) -> FsRef<'_> {
        FsRef {
            lent: match &self.fs {
                Fs::BuiltIn(fs) => Lent::Plain(&**fs),
                Fs::Module { live, .. } => match live.lock().clone() {
                    Some(l) => Lent::Held(Some(l), self),
                    None => Lent::Dead,
                },
            },
        }
    }

    /// Whether its file system is a module's, and goes when the mount ends.
    #[must_use]
    pub fn from_module(&self) -> bool {
        matches!(self.fs, Fs::Module { .. })
    }

    /// Ends a mount after its unmount (FreeBSD's `vfs_mount_destroy`): a module's file system
    /// waits until nothing borrows it, then goes with its type's registration, so the module may
    /// be unloaded though files of a forced unmount stay open. A built-in one stays.
    pub(crate) fn end(&self, s: &Sleepable) {
        let late = self.late_root.lock().take();
        drop(late);
        let Fs::Module {
            live,
            ended,
            drained,
        } = &self.fs
        else {
            return;
        };
        let Some(l) = live.lock().take() else {
            return;
        };
        ended.store(true, Ordering::SeqCst);
        drained.wait_until(s, || Arc::strong_count(&l) == 1);
        drop(l);
    }

    /// Where it is mounted (`f_mntonname`).
    #[must_use]
    pub fn on(&self) -> Vec<u8> {
        self.on.lock().clone()
    }

    pub(crate) fn set_on(&self, path: &[u8]) {
        *self.on.lock() = path.to_vec();
    }

    /// The directory it is mounted on.
    #[must_use]
    pub fn covered(&self) -> Option<Arc<Vnode>> {
        self.covered.lock().clone()
    }

    /// `v` is being reclaimed. If it is the root that lookups cross to without a reference, they
    /// are sent the slow way, and it is kept as long as they may come by.
    pub(crate) fn going(&self, v: &Arc<Vnode>) {
        let root = self
            .root
            .get()
            .is_some_and(|r| r.as_ptr() == Arc::as_ptr(v));
        if !root {
            return;
        }
        // During an unmount too: that may yet fail, and the name is withdrawn late in it. Not
        // once it is ([`Self::end`] comes after `covered` goes): nobody would let go of it.
        let mut late = self.late_root.lock();
        if self.covered().is_some() {
            v.set_dying(true);
            *late = Some(Arc::clone(v));
        }
    }

    pub(crate) fn set_covered(&self, v: Option<Arc<Vnode>>) {
        *self.covered.lock() = v;
    }

    pub(crate) fn rename_lock(&self) -> &Mutex<()> {
        &self.rename
    }

    /// The root directory's vnode.
    pub fn root(self: &Arc<Self>, s: &Sleepable) -> Result<Arc<Vnode>, Errno> {
        if let Some(v) = self.root.get().and_then(Weak::upgrade)
            && !v.is_dying()
            && !v.gone()
        {
            return Ok(v);
        }
        let v = self.vget(s, self.fs().root())?;
        let _ = self.root.set(Arc::downgrade(&v));
        Ok(v)
    }

    /// The vnode for inode `ino`: the one in core, or a new one the file
    /// system loads.
    pub fn vget(self: &Arc<Self>, s: &Sleepable, ino: u64) -> Result<Arc<Vnode>, Errno> {
        if let Some(v) = self.table.lock().get(&ino) {
            v.touch();
            return Ok(Arc::clone(v));
        }
        let _guard = self.fs().load_guard(s)?;
        self.vget_loading(s, ino)
    }

    /// [`Self::vget`] from inside the file system, which holds what its
    /// [`FileSystem::load_guard`] would take (ZFS's `zfs_zget`, which its
    /// callers have entered for).
    pub fn vget_entered(self: &Arc<Self>, s: &Sleepable, ino: u64) -> Result<Arc<Vnode>, Errno> {
        if let Some(v) = self.table.lock().get(&ino) {
            v.touch();
            return Ok(Arc::clone(v));
        }
        self.vget_loading(s, ino)
    }

    /// The rest of a `vget` that missed: the load, under the load lock.
    fn vget_loading(self: &Arc<Self>, s: &Sleepable, ino: u64) -> Result<Arc<Vnode>, Errno> {
        let _loading = self.loading.lock(s);
        // Someone else's load may have finished meanwhile.
        if let Some(v) = self.table.lock().get(&ino) {
            return Ok(Arc::clone(v));
        }
        if self.is_flushed() {
            return Err(Errno::EBUSY);
        }
        let ops = self.fs().load(s, ino)?;
        let v = Arc::new(Vnode::new(Arc::clone(self), ino, ops));
        self.table.lock().insert(ino, Arc::clone(&v));
        Ok(v)
    }

    /// The vnode for `ino`, just made as `ops` (no load). Nothing else can
    /// reach the new node until its name is let go, so it is in no vnode
    /// yet. The number's last file may have been freed a moment ago, its
    /// vnode reclaimed but not yet out of the table ([`Vnode::reclaim`]
    /// gives the node back first, which may free the inode): that one is
    /// doomed, and its own leaving finds the table holds another.
    pub fn adopt(self: &Arc<Self>, s: &Sleepable, ino: u64, ops: NodeOps) -> Arc<Vnode> {
        let _loading = self.loading.lock(s);
        let v = Arc::new(Vnode::new(Arc::clone(self), ino, ops));
        let old = self.table.lock().insert(ino, Arc::clone(&v));
        debug_assert!(
            old.as_ref().is_none_or(|o| o.gone()),
            "a new node's inode {ino} has a vnode"
        );
        drop(old);
        v
    }

    /// The vnode for `ino` if it is in core.
    #[must_use]
    pub fn cached(&self, ino: u64) -> Option<Arc<Vnode>> {
        self.table.lock().get(&ino).cloned()
    }

    /// How many vnodes are in core.
    #[must_use]
    pub fn vnodes(&self) -> usize {
        self.table.lock().len()
    }

    /// [`Self::reclaim_if_idle`] for `v`, which the caller holds a
    /// reference to (its last use going): reclaimed if nothing else does.
    pub(crate) fn reclaim_if_idle_held(&self, s: &Sleepable, v: &Arc<Vnode>) {
        let claimed = {
            let mut t = self.table.lock();
            let ours = t.get(&v.ino()).is_some_and(|x| Arc::ptr_eq(x, v));
            if !ours || v.uses() != 0 || v.is_mount_root() {
                return;
            }
            v.set_dying(true);
            if Arc::strong_count(v) == 2 && v.uses() == 0 {
                t.remove(&v.ino());
                true
            } else {
                v.set_dying(false);
                false
            }
        };
        if claimed {
            v.reclaim(s);
        }
    }

    /// Takes `v` out of the table (it was doomed or reclaimed).
    pub(crate) fn forget(&self, v: &Vnode) {
        let mut t = self.table.lock();
        if t.get(&v.ino()).is_some_and(|x| core::ptr::eq(&**x, v)) {
            t.remove(&v.ino());
        }
    }

    /// Reclaims up to `max` of the vnodes nothing but the table refers to,
    /// longest unused first (FreeBSD's `vnlru`); returns how many went.
    pub fn prune(&self, s: &Sleepable, max: usize) -> usize {
        // What is used from now on is newer than all this pass may take.
        crate::vnode::next_generation();
        let mut idle: Vec<Arc<Vnode>> = self
            .table
            .lock()
            .values()
            .filter(|v| Arc::strong_count(v) == 1 && v.uses() == 0 && !v.is_mount_root())
            .cloned()
            .collect();
        // Each read once: lookups move `last_used` while this sorts, and a
        // key that changes mid-sort breaks the order the sort relies on.
        idle.sort_by_cached_key(|v| v.last_used());
        idle.truncate(max);
        let mut n = 0;
        for v in idle {
            // Claimed under the table lock, so the table hands it out no
            // more: with two references (the table's and ours) and no use,
            // nobody else has it. A name-cache hit meanwhile upgrades its
            // weak reference: marked dying first, the vnode is a miss for
            // it, or else its reference is counted here.
            let claimed = {
                let mut t = self.table.lock();
                v.set_dying(true);
                let ours = t.get(&v.ino()).is_some_and(|x| Arc::ptr_eq(x, &v));
                if ours && Arc::strong_count(&v) == 2 && v.uses() == 0 {
                    t.remove(&v.ino());
                    true
                } else {
                    v.set_dying(false);
                    false
                }
            };
            if claimed {
                v.reclaim(s);
                n += 1;
            }
        }
        n
    }

    /// Reclaims every vnode, for an unmount, after the file system wrote out what is dirty: that
    /// may load files (ZFS's intent log does, to log a write to a file whose vnode was recycled),
    /// and so may a reclaim. Then a load finds the mount going (`EBUSY`): nobody would reclaim
    /// what it brought. FreeBSD's `vflush`, and `insmntque`'s refusal.
    pub(crate) fn flush(&self, s: &Sleepable) {
        loop {
            for v in self.all_vnodes() {
                v.reclaim(s);
            }
            // A load is wholly before this, and what it brought is in the table, or after.
            let _loading = self.loading.lock(s);
            if self.table.lock().is_empty() {
                self.flushed.store(true, Ordering::Release);
                return;
            }
        }
    }

    /// Whether an unmount has reclaimed every vnode.
    pub(crate) fn is_flushed(&self) -> bool {
        self.flushed.load(Ordering::Acquire)
    }

    /// Every vnode in core, for unmount.
    pub(crate) fn all_vnodes(&self) -> Vec<Arc<Vnode>> {
        self.table.lock().values().cloned().collect()
    }

    pub fn statfs(&self, s: &Sleepable) -> Result<FsStats, Errno> {
        self.fs().statfs(s)
    }
}

/// How sequential the reads of an open file are (`sequential_heuristic`).
#[derive(Debug)]
pub struct Reads {
    /// Where the last one ended (`f_nextoff`).
    next: core::sync::atomic::AtomicU64,
    /// How much was read in order until there, in blocks of 16 KiB (`f_seqcount`).
    count: core::sync::atomic::AtomicU32,
    /// `F_READAHEAD` set the count (`FRDAHEAD`).
    fixed: core::sync::atomic::AtomicBool,
}

impl Default for Reads {
    /// Starting at 0 is a little sequential.
    fn default() -> Self {
        Self {
            next: 0.into(),
            count: 1.into(),
            fixed: false.into(),
        }
    }
}

impl Reads {
    /// `IO_SEQMAX`.
    const MOST: u32 = 0x7f;

    /// How sequential a read of `len` bytes at `offset` is.
    pub fn next(&self, offset: u64, len: usize) -> u32 {
        use core::sync::atomic::Ordering::Relaxed;
        let before = self.count.load(Relaxed);
        if self.fixed.load(Relaxed) {
            return before;
        }
        if (offset == 0 && before > 0) || offset == self.next.load(Relaxed) {
            let blocks = u32::try_from(len.div_ceil(16384)).unwrap_or(Self::MOST);
            let n = before.saturating_add(blocks).min(Self::MOST);
            self.count.store(n, Relaxed);
            n
        } else {
            self.count.store(u32::from(before > 1), Relaxed);
            0
        }
    }

    /// The read ended at `offset`.
    pub fn ended(&self, offset: u64) {
        self.next
            .store(offset, core::sync::atomic::Ordering::Relaxed);
    }

    /// `F_READAHEAD`: as if `bytes` had been read in order, or as the reads go again.
    pub fn set_ahead(&self, bytes: Option<u64>) {
        /// The blocks of the file systems that are told (`maxbcachebuf`).
        const BLOCK: u64 = 65536;
        use core::sync::atomic::Ordering::Relaxed;
        if let Some(n) = bytes {
            let n = u32::try_from(n.div_ceil(BLOCK)).map_or(Self::MOST, |n| n.min(Self::MOST));
            self.count.store(n, Relaxed);
        }
        self.fixed.store(bytes.is_some(), Relaxed);
    }
}

/// An open that a file system was told of ([`FileSystem::open`]); it hears of the close once,
/// from [`close`](Self::close) or as this goes.
pub struct Opening {
    vnode: crate::VnodeUse,
    /// The open file's flags.
    flags: core::sync::atomic::AtomicU32,
    /// The opener's, which the close is made with.
    cred: Arc<Cred>,
    closed: core::sync::atomic::AtomicBool,
    pub reads: Reads,
}

impl core::fmt::Debug for Opening {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Opening").finish_non_exhaustive()
    }
}

impl Opening {
    /// Tells `v`'s file system of an open with `flags`; `None` if it does not care. `cred` is
    /// asked for only then.
    ///
    /// # Errors
    /// The file system's.
    #[inline]
    pub fn new(
        s: &Sleepable,
        v: &Arc<Vnode>,
        flags: u32,
        cred: impl FnOnce() -> Arc<Cred>,
    ) -> Result<Option<Self>, Errno> {
        if !v.mount().tracks_opens {
            return Ok(None);
        }
        let cred = cred();
        let vnode = v.use_ref();
        v.mount().fs().open(s, v, flags, &cred)?;
        Ok(Some(Self {
            vnode,
            flags: flags.into(),
            cred,
            closed: false.into(),
            reads: Reads::default(),
        }))
    }

    /// The open file's flags are these now.
    pub fn set_flags(&self, flags: u32) {
        self.flags
            .store(flags, core::sync::atomic::Ordering::Relaxed);
    }

    /// The close, the first time.
    ///
    /// # Errors
    /// The file system's.
    pub fn close(&self, s: &Sleepable) -> Result<(), Errno> {
        use core::sync::atomic::Ordering;
        if self.closed.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        let v = self.vnode.vnode();
        let flags = self.flags.load(Ordering::Relaxed);
        v.mount().fs().close(s, v, flags, &self.cred)
    }
}

impl Drop for Opening {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: an open file, or an open under way, is dropped only in thread context, with
        // no spin lock or preemption-disabling lock held: `VnodeUse::release`, whose drop
        // follows this one, needs the same. This one always sleeps, as the close may wait for
        // the file system's server.
        let s = unsafe { Sleepable::assume() };
        let _ = self.close(&s);
    }
}
