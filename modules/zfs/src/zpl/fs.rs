// SPDX-License-Identifier: BSD-2-Clause
//! The `zfs` file system type and its mounts: `zfs_mount` and `zfs_domount` (a dataset's
//! `zfsvfs_t` made, owned and set up), `zfs_statfs`, `zfs_root`, and `zfs_umount` through the
//! VFS's unmount (docs/storage/vfs.md §16, K9).
//!
//! Behavior reference: sys/contrib/openzfs/module/os/freebsd/zfs/zfs_vfsops.c.

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use core::ffi::c_int;
use core::sync::atomic::{AtomicUsize, Ordering};

use abi::errno::Errno;
use abi::mount::{Fid, MNT_LOCAL, MNT_NFS4ACLS, MNT_RDONLY};
use sched::Sleepable;
use vfs::node::{Kind, NodeOps};
use vfs::types::{FsType, MountRequest};
use vfs::{FileSystem, FsStats, Mount, MountInfo, Rename};

use super::sys::*;
use super::zfsvfs::{self, Flags, Options, errno};

/// Datasets mounted now (`zfs_active_fs_count`): the module stays while there are any.
pub(crate) static ACTIVE: AtomicUsize = AtomicUsize::new(0);

// SAFETY: os/cred.rs defines it with this signature.
unsafe extern "C" {
    fn zone_dataset_visible(
        dataset: *const core::ffi::c_char,
        write: *mut core::ffi::c_int,
    ) -> core::ffi::c_int;
}

/// The type `nmount` reaches.
pub(crate) struct Type;

impl FsType for Type {
    /// `zfs_mount`: the dataset `from` names, mounted. Privilege is the kernel's `nmount`
    /// check (no delegated mounts: `vfs.usermount` is 0).
    fn mount(
        &self,
        s: &Sleepable,
        req: &MountRequest<'_>,
    ) -> Result<(MountInfo, Box<dyn FileSystem>), Errno> {
        let from = req.get(b"from").ok_or(Errno::EINVAL)?;
        // A pool's checkpoint is rewound to only at import (`!` before the name), which
        // `zfs_mount` does for the root file system alone.
        let name = from.strip_prefix(b"!").unwrap_or(from);
        // A jail mounts only what is attached to it and writable (`zone_dataset_visible`).
        let mut cname = name.to_vec();
        cname.push(0);
        let mut writable: core::ffi::c_int = 0;
        // SAFETY: a C string and a place for the answer; the function is ours (os/cred.rs).
        let visible = unsafe { zone_dataset_visible(cname.as_ptr().cast(), &raw mut writable) };
        let in_ctl = req.covered.is_some_and(|c| super::ctldir::is_ctl(c.ino()));
        if visible == 0 || writable == 0 {
            // Snapshots may be mounted in `.zfs` for datasets that are not the jail's, if the jail
            // parameter `zfs.mount_snapshot` allows it (`zfs_mount`'s `isctlsnap`).
            if !(in_ctl && name.contains(&b'@') && crate::os::cred::jail_mounts_snapshots()) {
                return Err(Errno::EPERM);
            }
        }
        let mut opts = options(req);
        // A user (`vfs.usermount`) mounts what `zfs allow` gave them the `mount` permission on,
        // set-id off; the superuser and the automounts of `.zfs` ask nothing (`zfs_mount`).
        let root_fs = req.flags & abi::mount::MNT_ROOTFS != 0;
        if !in_ctl && !root_fs && !crate::os::cred::current_has(security::Priv::VfsMount) {
            if !crate::os::cred::deleg_allows(name, c"mount") {
                return Err(Errno::EPERM);
            }
            opts.setuid = Some(false);
        }
        // The root: the pool is not imported yet (`zfs_mount`'s `spa_import_rootpool`).
        let root = req.flags & abi::mount::MNT_ROOTFS != 0;
        if root {
            let pool = name.split(|&c| c == b'/').next().unwrap_or(name);
            let pool = core::str::from_utf8(pool).map_err(|_| Errno::EINVAL)?;
            crate::os::root::import(s, pool)?;
        }
        let (mut info, fs) = domount(s, name, &opts, root)?;
        if root {
            info.flags |= abi::mount::MNT_ROOTFS;
        }
        Ok((info, fs))
    }
}

/// The mount's options that override properties (`vfs_optionisset`): `ro` and `rw`, set-id,
/// exec, extended attributes and access times; `MNT_RDONLY` asks `ro`.
fn options(req: &MountRequest<'_>) -> Options {
    let has = |name: &[u8]| req.get(name).is_some();
    let pick = |on: &[u8], off: &[u8]| {
        if has(off) {
            Some(false)
        } else if has(on) {
            Some(true)
        } else {
            None
        }
    };
    let readonly = if req.flags & MNT_RDONLY != 0 || has(b"ro") || has(b"rdonly") {
        Some(true)
    } else if has(b"rw") {
        Some(false)
    } else {
        None
    };
    let xattr = if has(b"noxattr") {
        Some(XATTR_OFF)
    } else if has(b"xattr") || has(b"dirxattr") {
        Some(XATTR_DIR)
    } else if has(b"saxattr") {
        Some(XATTR_SA)
    } else {
        None
    };
    Options {
        readonly,
        setuid: pick(b"setuid", b"nosetuid").or_else(|| pick(b"suid", b"nosuid")),
        exec: pick(b"exec", b"noexec"),
        xattr,
        atime: pick(b"atime", b"noatime"),
    }
}

/// A mounted dataset.
pub(crate) struct Zfs {
    pub(crate) zfsvfs: *mut Zfsvfs,
    /// The placeholder mount the C sees, and the flags the property callbacks set through it.
    cmount: Box<CMount>,
    flags: Box<Flags>,
    fsid: [i32; 2],
    dev: u64,
    namemax: u32,
}

// SAFETY: the `zfsvfs_t` is the C's, made for concurrent use under its own locks; the rest is
// read only, or atomic.
unsafe impl Send for Zfs {}
// SAFETY: as `Send`.
unsafe impl Sync for Zfs {}

/// `zfs_domount`.
fn domount(
    s: &Sleepable,
    name: &[u8],
    opts: &Options,
    root: bool,
) -> Result<(MountInfo, Box<dyn FileSystem>), Errno> {
    let _ = s;
    let mut cname: Vec<u8> = name.to_vec();
    cname.push(0);
    // A root mounted read-only owns its objset for writing: the log replays, and `mount -u -o rw`
    // can make it writable (FreeBSD's root is read-only until `rc` remounts it).
    let readonly = opts.readonly == Some(true) && !root;
    let mut zfsvfs = core::ptr::null_mut();
    // SAFETY: a C string and a place for the result.
    let error = unsafe {
        zfsvfs::zfsvfs_create(cname.as_ptr().cast(), Bool::from(readonly), &raw mut zfsvfs)
    };
    if error != 0 {
        return Err(errno(error));
    }
    // SAFETY: made above, owning its objset.
    let snapshot = unsafe { dmu_objset_is_snapshot((*zfsvfs).z_os) } != 0;
    let flags = Box::new(Flags::new(
        MNT_LOCAL | MNT_NFS4ACLS | if snapshot { abi::mount::MNT_NOSUID } else { 0 },
    ));
    flags.options.store(opts.pack(), Ordering::Release);
    let mut cmount = Box::new(CMount {
        vfs_data: zfsvfs,
        vfs_flag: 0,
        mnt_opaque: [core::ptr::from_ref::<Flags>(&flags) as usize, 0],
    });
    // SAFETY: made above and not shared yet.
    unsafe { (*zfsvfs).z_vfs = &raw mut *cmount };
    let undo = |e: Errno| {
        // SAFETY: as FreeBSD's `out:` path: the objset let go, then the `zfsvfs_t` freed.
        unsafe {
            dmu_objset_disown((*zfsvfs).z_os, 1, zfsvfs.cast());
            zfsvfs::zfsvfs_free(zfsvfs);
        }
        e
    };
    let mut recordsize = 0u64;
    // SAFETY: a C string and a place for the value.
    let error = unsafe {
        dsl_prop_get_integer(
            cname.as_ptr().cast(),
            c"recordsize".as_ptr(),
            &raw mut recordsize,
            core::ptr::null_mut(),
        )
    };
    if error != 0 {
        return Err(undo(errno(error)));
    }
    // SAFETY: owned by `zfsvfs`.
    let os = unsafe { (*zfsvfs).z_os };
    // The 64-bit file system ID: a 56-bit ID of the objset unique among those open, and the
    // type's number in the low byte of the second word.
    // SAFETY: as above.
    let guid = unsafe { dmu_objset_fsid_guid(os) };
    #[allow(
        clippy::cast_possible_truncation,
        reason = "the words of the ID, as FreeBSD's"
    )]
    let fsid = [
        guid as u32 as i32,
        ((((guid >> 32) << 8) as u32) | (vfs::type_num("zfs") & 0xff)) as i32,
    ];
    #[allow(
        clippy::cast_sign_loss,
        reason = "`st_dev` is the ID's words, as FreeBSD's"
    )]
    let dev = u64::from(fsid[0] as u32) | (u64::from(fsid[1] as u32) << 32);
    // SAFETY: as above.
    if unsafe { dmu_objset_is_snapshot(os) } != 0 {
        // A snapshot: read only, with no callbacks to follow, intent log or `.zfs`.
        // SAFETY: made, owning its objset, with its placeholder mount set; `cname` is its name.
        if let Err(e) = unsafe { zfsvfs::setup_snapshot(zfsvfs, cname.as_ptr().cast()) } {
            return Err(undo(e));
        }
    } else {
        // SAFETY: made, owning its objset, with its placeholder mount set.
        if let Err(e) = unsafe { zfsvfs::setup(zfsvfs, opts, true) } {
            return Err(undo(e));
        }
        // SAFETY: as above: its `.zfs` is made.
        unsafe { (*zfsvfs).z_ctldir = super::ctldir::MARK as *mut core::ffi::c_void };
    }
    // SAFETY: set up above.
    let longname = unsafe { (*zfsvfs).z_longname } != 0;
    ACTIVE.fetch_add(1, Ordering::AcqRel);
    let info = MountInfo {
        type_name: "zfs",
        flags: flags.flags.load(Ordering::Acquire),
        from: name.to_vec(),
        io_size: u32::try_from(recordsize).unwrap_or(u32::MAX),
    };
    let namemax = if longname {
        u32::try_from(ZAP_MAXNAMELEN_NEW - 1).unwrap_or(u32::MAX)
    } else {
        u32::try_from(MAXNAMELEN - 1).unwrap_or(255)
    };
    Ok((
        info,
        Box::new(Zfs {
            zfsvfs,
            cmount,
            flags,
            fsid,
            dev,
            namemax,
        }),
    ))
}

/// `SHORT_FID_LEN`: what follows the length in a `zfid_short_t`, six bytes of object number and
/// four of generation, each with the low byte first.
const SHORT_FID_LEN: u16 = 10;
/// `LONG_FID_LEN`: a `zfid_long_t`, of a file in a mounted snapshot: the short one, then six
/// bytes of the snapshot's object number and two that are zero.
const LONG_FID_LEN: u16 = 18;
/// `ZFSCTL_INO_ROOT` and `ZFSCTL_INO_SNAPDIR`, as a handle has them.
const FID_CTL_ROOT: u64 = 1;
const FID_CTL_SNAPDIR: u64 = 2;

/// The `len` bytes at `at` of a handle's data as a number, the low byte first.
fn fid_number(fid: &Fid, at: usize, len: usize) -> u64 {
    let mut b = [0; 8];
    b[..len].copy_from_slice(&fid.data[at..at + len]);
    u64::from_le_bytes(b)
}

impl Zfs {
    /// The rest of `zfs_fhtovp`, in the file system the handle is of, which is `m`'s: the
    /// file of object number `object` and generation `generation`.
    fn by_object(
        &self,
        s: &Sleepable,
        m: &Arc<Mount>,
        object: u64,
        generation: u64,
    ) -> Result<Arc<vfs::Vnode>, Errno> {
        // No file's handle has generation 0: these are `.zfs` and `.zfs/snapshot`.
        if generation == 0 && (object == FID_CTL_ROOT || object == FID_CTL_SNAPDIR) {
            return m.vget(
                s,
                if object == FID_CTL_ROOT {
                    super::ctldir::ROOT
                } else {
                    super::ctldir::SNAPDIR
                },
            );
        }
        // `zfs_zget`'s errors as they are: no such object, or one that is not a file.
        let v = m.vget(s, object)?;
        {
            let st = v.read(s);
            let n = st
                .live()
                .map_err(|_| Errno::ENOENT)?
                .node()
                .as_any()
                .downcast_ref::<super::znode::ZNode>()
                .ok_or(Errno::EINVAL)?;
            let zp = n.zp();
            let mut now = rd!(zp, z_gen) & 0xffff_ffff;
            if now == 0 {
                now = 1;
            }
            if rd!(zp, z_unlinked) != 0 || now != generation {
                return Err(Errno::EINVAL);
            }
        }
        Ok(v)
    }
}

/// `zfs_enter`'s hold on a `zfsvfs_t` against its teardown: `EIO` once it is unmounted.
pub(crate) struct Entered(*mut Zfsvfs);

impl Entered {
    pub(crate) fn new(zfsvfs: *mut Zfsvfs) -> Result<Self, Errno> {
        // SAFETY: the `zfsvfs_t` lives as long as its mount, and the caller holds the mount.
        unsafe {
            rms_rlock(&raw mut (*zfsvfs).z_teardown_lock);
            if (*zfsvfs).z_unmounted != 0 {
                rms_runlock(&raw mut (*zfsvfs).z_teardown_lock);
                return Err(Errno::EIO);
            }
        }
        Ok(Self(zfsvfs))
    }
}

impl Drop for Entered {
    fn drop(&mut self) {
        // SAFETY: taken in `new`.
        unsafe { rms_runlock(&raw mut (*self.0).z_teardown_lock) };
    }
}

impl FileSystem for Zfs {
    /// FreeBSD's ZFS answers `posix_fallocate` with `EOPNOTSUPP`.
    fn can_allocate(&self) -> bool {
        false
    }

    /// `mount -u -o rw` of a read-only mount (a root owns its objset for writing; others are
    /// refused when it is not writable): the mount's flags are cleared and the unlinked set
    /// drained, which a read-only mount does not (FreeBSD's remount drains nothing; the
    /// statistics of a read-write mount's setup are not redone, which is harmless). Going back to read-only is not supported (as for FreeBSD's ZFS).
    fn set_read_only(&self, _s: &Sleepable, read_only: bool, _force: bool) -> Result<(), Errno> {
        if read_only {
            return Err(Errno::EOPNOTSUPP);
        }
        let z = self.zfsvfs;
        // SAFETY: mounted, so its objset is owned and its placeholder set.
        unsafe {
            let os = (*z).z_os;
            if (*z).z_issnap != 0 || spa_writeable(dmu_objset_spa(os)) == 0 {
                return Err(Errno::EROFS);
            }
            // As `setup` refuses a read-write mount of a dataset encrypted with a version this
            // code cannot write.
            if dmu_objset_incompatible_encryption_version(os) != 0 {
                return Err(Errno::EROFS);
            }
            super::zfsvfs::make_writable(z);
            super::unlink::unlinked_drain(z);
        }
        Ok(())
    }

    fn root(&self) -> u64 {
        rd!(self.zfsvfs, z_root)
    }

    /// Loads run entered, as FreeBSD's `zfs_vget` and lookups enter before `zfs_zget`;
    /// the C's own `zfs_zget` calls come entered already (`Mount::vget_entered`).
    fn load(&self, s: &Sleepable, ino: u64) -> Result<NodeOps, Errno> {
        if super::ctldir::is_ctl(ino) {
            return super::ctldir::load(self.zfsvfs, ino);
        }
        super::znode::load(s, self.zfsvfs, ino)
    }

    /// `zfs_fid`, and `zfsctl_common_fid` for `.zfs` and `.zfs/snapshot`: the object number
    /// and the low half of the generation, which is 1 where the file's is 0 so that only the
    /// control directories have 0. A file of a mounted snapshot has the snapshot's object
    /// number after them. A snapshot's own directory, with nothing mounted on it, has none.
    fn handle(&self, s: &Sleepable, v: &Arc<vfs::Vnode>) -> Result<Fid, Errno> {
        let z = self.zfsvfs;
        let mut fid = Fid {
            len: SHORT_FID_LEN,
            data: [0; 18],
        };
        let ino = v.ino();
        if super::ctldir::is_ctl(ino) {
            let object = match ino {
                super::ctldir::ROOT => FID_CTL_ROOT,
                super::ctldir::SNAPDIR => FID_CTL_SNAPDIR,
                _ => return Err(Errno::EOPNOTSUPP),
            };
            fid.data[..6].copy_from_slice(&object.to_le_bytes()[..6]);
            return Ok(fid);
        }
        let st = v.read(s);
        let n = st
            .live()?
            .node()
            .as_any()
            .downcast_ref::<super::znode::ZNode>()
            .ok_or(Errno::EINVAL)?;
        let zp = n.zp();
        let _in = Entered::new(z)?;
        // `zfs_enter_verify_zp`: a znode a rollback left with no handle.
        if rd!(zp, z_sa_hdl).is_null() {
            return Err(Errno::EIO);
        }
        #[allow(clippy::cast_possible_truncation, reason = "the low half, as the C's")]
        let mut generation = rd!(zp, z_gen) as u32;
        if generation == 0 {
            generation = 1;
        }
        fid.data[..6].copy_from_slice(&ino.to_le_bytes()[..6]);
        fid.data[6..10].copy_from_slice(&generation.to_le_bytes());
        if rd!(z, z_parent) != z {
            // SAFETY: the objset is owned while mounted, and entered.
            let set = unsafe { dmu_objset_id(rd!(z, z_os)) };
            fid.len = LONG_FID_LEN;
            fid.data[10..16].copy_from_slice(&set.to_le_bytes()[..6]);
        }
        Ok(fid)
    }

    /// `zfs_fhtovp`: a handle of neither length, a generation that is not the file's, or a
    /// file with no links left is `EINVAL`. A long handle given to the dataset a snapshot is
    /// of names a file of that snapshot, which must be mounted (`zfsctl_lookup_objset`).
    fn by_handle(
        &self,
        s: &Sleepable,
        m: &Arc<Mount>,
        fid: &Fid,
    ) -> Result<Arc<vfs::Vnode>, Errno> {
        let long = match fid.len {
            SHORT_FID_LEN => false,
            LONG_FID_LEN => true,
            _ => return Err(Errno::EINVAL),
        };
        let (object, generation) = (fid_number(fid, 0, 6), fid_number(fid, 6, 4));
        if long {
            let (set, set_generation) = (fid_number(fid, 10, 6), fid_number(fid, 16, 2));
            if rd!(self.zfsvfs, z_parent) == self.zfsvfs {
                let dir = m
                    .vget(s, super::ctldir::snapshot_ino(set))
                    .map_err(|_| Errno::EINVAL)?;
                let snapshot = dir.mounted().ok_or(Errno::EINVAL)?;
                // Not unmounted under this: its `zfsvfs_t` lives as long as it is mounted.
                let _busy = snapshot.try_busy().ok_or(Errno::EINVAL)?;
                let fs = snapshot.fs();
                let zfs = fs.as_any().downcast_ref::<Self>().ok_or(Errno::EINVAL)?;
                if set_generation != 0 {
                    return Err(Errno::EINVAL);
                }
                return zfs.by_object(s, &snapshot, object, generation);
            }
            if set_generation != 0 {
                return Err(Errno::EINVAL);
            }
        }
        self.by_object(s, m, object, generation)
    }

    /// `zfsctl_snapdir_lookup`'s `mount_snapshot`.
    fn cross(
        &self,
        s: &Sleepable,
        v: &Arc<vfs::Vnode>,
        ns: &vfs::namei::Namespace,
    ) -> Result<(), Errno> {
        super::ctldir::cross(self, s, v, ns)
    }

    /// `zfs_umount`'s check for a user without the privilege: the `mount` permission of `zfs allow`.
    fn user_may_unmount(&self, _s: &Sleepable) -> Result<(), Errno> {
        let name = {
            let _in = Entered::new(self.zfsvfs)?;
            super::ctldir::dataset_name(self.zfsvfs)
        };
        if crate::os::cred::deleg_allows(&name, c"mount") {
            Ok(())
        } else {
            Err(Errno::EPERM)
        }
    }

    /// `zfs_umount`'s `zfsctl_umount_snapshots`.
    fn before_unmount(
        &self,
        s: &Sleepable,
        _m: &Arc<Mount>,
        ns: &vfs::namei::Namespace,
        force: bool,
    ) -> Result<(), Errno> {
        super::ctldir::unmount_snapshots(self, s, ns, force)
    }

    fn load_guard(&self, _s: &Sleepable) -> Result<Option<Box<dyn Any>>, Errno> {
        Ok(Some(Box::new(Entered::new(self.zfsvfs)?)))
    }

    /// The mount reachable from the C's `zfs_zget`; then, on a read-write mount,
    /// `zfsvfs_setup`'s drain of the unlinked set, which FreeBSD runs before the mount is
    /// attached, as this is (before a replay, when it comes: docs/storage/zfs.md §8.2).
    fn mounted(&self, m: &Arc<Mount>) {
        let _ = self.flags.mount.set(Arc::downgrade(m));
        super::prune::add(m);
        // SAFETY: set up and owning its objset; nothing else reaches the mount yet.
        unsafe {
            let z = self.zfsvfs;
            // A snapshot has neither a file to drain nor a log to replay.
            if (*z).z_issnap == 0 {
                if (*(*z).z_vfs).vfs_flag & super::unlink::VFS_RDONLY == 0 {
                    super::unlink::unlinked_drain(z);
                }
                super::zfsvfs::replay(z);
            }
        }
        // What a callback changed between the mount's making and now.
        let now = self.flags.flags.load(Ordering::Acquire);
        m.set_flags(
            now,
            !now & (abi::mount::MNT_NOATIME
                | abi::mount::MNT_NOEXEC
                | abi::mount::MNT_NOSUID
                | MNT_RDONLY),
        );
    }

    /// `zfs_statfs`.
    fn statfs(&self, _s: &Sleepable) -> Result<FsStats, Errno> {
        let _in = Entered::new(self.zfsvfs)?;
        let (mut refd, mut avail, mut usedobjs, mut availobjs) = (0, 0, 0, 0);
        // SAFETY: the objset is owned while mounted, and entered.
        unsafe {
            dmu_objset_space(
                rd!(self.zfsvfs, z_os),
                &raw mut refd,
                &raw mut avail,
                &raw mut usedobjs,
                &raw mut availobjs,
            );
        }
        // The pool uses many block sizes: the fragment is the smallest, and the counts are in
        // it; the preferred I/O size is the record size.
        let bfree = avail / SPA_MINBLOCKSIZE;
        // Each object takes a block at least, and none is made ahead.
        let ffree = availobjs.min(bfree);
        Ok(FsStats {
            bsize: SPA_MINBLOCKSIZE,
            iosize: rd!(self.zfsvfs, z_max_blksz),
            blocks: (refd + avail) >> SPA_MINBLOCKSHIFT,
            bfree,
            bavail: i64::try_from(bfree).unwrap_or(i64::MAX),
            files: ffree + usedobjs,
            ffree: i64::try_from(ffree).unwrap_or(i64::MAX),
            namemax: Some(self.namemax),
            ..FsStats::default()
        })
    }

    /// `zfs_freebsd_rename`, the VFS having found and locked both ends.
    fn rename(&self, _s: &Sleepable, r: Rename<'_>) -> Result<(), Errno> {
        super::znode::rename(self.zfsvfs, r)
    }

    fn fsid(&self) -> Option<([i32; 2], u64)> {
        Some((self.fsid, self.dev))
    }

    /// `zfs_domount`'s `MNTK_NO_IOPF`: `zfs_read` and `zfs_write` copy under the range lock
    /// and the cache's buffers, which a fault on the file's own mapping would take again.
    fn no_fault_io(&self) -> bool {
        true
    }

    /// `zfs_write` checks `RLIMIT_FSIZE` itself (`vn_rlimit_fsize`), at the offset its
    /// append lock fixes, refusing a write that would cross it.
    fn limits_writes(&self) -> bool {
        true
    }

    /// FreeBSD's ZFS makes the access, ownership and flag decisions in its own vnode
    /// operations (docs/storage/vfs.md §16, K3).
    fn decides(&self) -> bool {
        true
    }

    /// FreeBSD's ZFS uses the name cache unless names are normalized or folded.
    fn name_cache(&self) -> bool {
        rd!(self.zfsvfs, z_use_namecache) != 0
    }

    /// `zfs_freebsd_pathconf` for what does not depend on the file.
    fn pathconf(&self, kind: Kind, name: u32) -> Result<i64, Errno> {
        use abi::fcntl::*;
        match name {
            _PC_LINK_MAX => Ok(i64::MAX),
            _PC_FILESIZEBITS => Ok(64),
            _PC_ACL_EXTENDED => Ok(0),
            // `ZFS_ACLTYPE_NFSV4`.
            _PC_ACL_NFS4 => Ok(i64::from(rd!(self.zfsvfs, z_acl_type) == 2)),
            // `ACL_MAX_ENTRIES`.
            _PC_ACL_PATH_MAX => Ok(254),
            _PC_NAME_MAX => Ok(255),
            // Where names carry FUIDs (FreeBSD 15.2: `z_use_fuids`).
            _PC_HAS_HIDDENSYSTEM => Ok(i64::from(rd!(self.zfsvfs, z_use_fuids) != 0)),
            _PC_CLONE_BLKSIZE => {
                // Entered: a forced unmount may be letting the dataset go.
                let _in = Entered::new(self.zfsvfs)?;
                // SAFETY: entered, so the objset is owned.
                let size = unsafe { zfs_abyss_clone_blksize(self.zfsvfs) };
                Ok(i64::try_from(size).unwrap_or(i64::MAX))
            }
            _PC_CASE_INSENSITIVE => Ok(i64::from(rd!(self.zfsvfs, z_case) == CASE_INSENSITIVE)),
            _PC_DEALLOC_PRESENT => Ok(1),
            _PC_PIPE_BUF if matches!(kind, Kind::Directory | Kind::Fifo) => Ok(512),
            _PC_PIPE_BUF => Err(Errno::EINVAL),
            _ => vfs::mount::std_pathconf(name),
        }
    }

    /// `zfs_freebsd_copy_file_range`: the blocks cloned, between any two datasets of a pool.
    #[allow(clippy::too_many_arguments, reason = "the trait's")]
    fn copy_file_range(
        &self,
        s: &Sleepable,
        inv: &vfs::Vnode,
        inoff: u64,
        outv: &vfs::Vnode,
        outoff: u64,
        len: u64,
        _flags: u32,
        _incred: &vfs::Cred,
        outcred: &vfs::Cred,
    ) -> Option<Result<u64, Errno>> {
        // Whether this pool clones; the destination's is the same one, or `zfs_clone_range`
        // refuses.
        if !matches!(
            self.pathconf(Kind::Regular, abi::fcntl::_PC_CLONE_BLKSIZE),
            Ok(1..)
        ) {
            return None;
        }
        super::znode::clone_range(s, inv, inoff, outv, outoff, len, outcred)
    }

    /// `zfs_ioctl`'s project requests (`ZFS_IOC_FSGETXATTR`, `ZFS_IOC_FSSETXATTR`).
    fn vnode_ioctl(
        &self,
        s: &Sleepable,
        v: &vfs::Vnode,
        req: u32,
        arg: &mut [u8],
        _fflag: u32,
        cred: &vfs::Cred,
    ) -> Option<Result<usize, Errno>> {
        // A set changes the file, a get does not: the vnode locked as FreeBSD's `vn_lock`.
        if req == super::setattr::FSSETXATTR_REQ {
            let st = v.write(s);
            let n = st
                .live()
                .ok()?
                .node()
                .as_any()
                .downcast_ref::<super::znode::ZNode>()?;
            // SAFETY: the vnode is locked and live.
            return unsafe { super::setattr::project_ioctl(n.zp(), req, arg, cred) };
        }
        let st = v.read(s);
        let n = st
            .live()
            .ok()?
            .node()
            .as_any()
            .downcast_ref::<super::znode::ZNode>()?;
        // SAFETY: the vnode is locked and live.
        unsafe { super::setattr::project_ioctl(n.zp(), req, arg, cred) }
    }

    /// The first step of `zfs_umount`: with `force`, the file system is marked unmounted
    /// before the vnodes go, so no new operation reaches a doomed one.
    fn begin_unmount(&self, _s: &Sleepable, force: bool) -> Result<(), Errno> {
        self.flags
            .forced
            .store(force, core::sync::atomic::Ordering::SeqCst);
        self.flags.begin_going();
        if force {
            // SAFETY: the `zfsvfs_t` lives as long as the mount.
            unsafe {
                rms_wlock(&raw mut (*self.zfsvfs).z_teardown_lock);
                (*self.zfsvfs).z_unmounted = 1;
                rms_wunlock(&raw mut (*self.zfsvfs).z_teardown_lock);
            }
        }
        Ok(())
    }

    /// The unmount did not happen. A forced one leaves the file system marked unmounted, its
    /// operations failing, as FreeBSD's `zfs_umount` does when its `vflush` fails.
    fn unmount_aborted(&self, _s: &Sleepable) {
        self.flags
            .going
            .store(false, core::sync::atomic::Ordering::SeqCst);
    }

    /// The rest of `zfs_umount`, every vnode reclaimed: torn down, the objset let go.
    fn unmount(&self, _s: &Sleepable) -> Result<(), Errno> {
        // SAFETY: mounted, every vnode reclaimed.
        unsafe { end(self.zfsvfs) };
        Ok(())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// The end of a mounted `zfsvfs_t`'s use of its dataset: torn down, the objset's pointer to it
/// cleared and the objset let go; once.
///
/// # Safety
/// `zfsvfs` was mounted and every vnode of it is reclaimed.
unsafe fn end(zfsvfs: *mut Zfsvfs) {
    // SAFETY: the caller's contract.
    unsafe {
        let os = (*zfsvfs).z_os;
        if os.is_null() {
            return;
        }
        (*zfsvfs).z_ctldir = core::ptr::null_mut();
        // The vnodes are reclaimed, so this cannot be refused.
        let _ = zfsvfs::teardown(zfsvfs, true);
        zfs_abyss_objset_set_user(os, core::ptr::null_mut());
        dmu_objset_disown(os, 1, zfsvfs.cast());
        (*zfsvfs).z_os = core::ptr::null_mut();
        // The dataset directories' pool references the let-go buffers queued for eviction go
        // before the unmount returns: `spa_export_common` waits for them only on a pool that
        // syncs, so an export of a read-only pool just after could find it busy (FreeBSD's
        // `zfs_umount` has the same race; `zpool export` there is as likely to answer `EBUSY`).
        dmu_buf_user_evict_wait();
    }
}

impl Drop for Zfs {
    /// `zfs_freevfs`: the `zfsvfs_t` freed once the mount is ended, after its unmount. The VFS
    /// unmounts a mount it did not attach too (`Namespace::abandon`), so the end here finds
    /// nothing left to do; it is there so that no path frees a `zfsvfs_t` that still owns its
    /// dataset and has callbacks registered.
    fn drop(&mut self) {
        // SAFETY: nothing reaches the `zfsvfs_t` once its mount is gone, and its vnodes went
        // with the mount.
        unsafe {
            end(self.zfsvfs);
            (*self.zfsvfs).z_vfs = core::ptr::null_mut();
            zfsvfs::zfsvfs_free(self.zfsvfs);
        }
        let _ = &self.cmount;
        ACTIVE.fetch_sub(1, Ordering::AcqRel);
    }
}

/// `zfs_vfs_held`: whether `zfsvfs` is a mounted one's.
#[unsafe(no_mangle)]
extern "C" fn zfs_vfs_held(zfsvfs: *const Zfsvfs) -> c_int {
    // SAFETY: the C passes a live `zfsvfs_t`.
    c_int::from(!unsafe { (*zfsvfs).z_vfs }.is_null())
}

/// `zfs_vfs_ref`: a hold on a mounted file system for a control request, which the C finds
/// through the objset's user pointer under that pointer's lock; `ESRCH` when it is not
/// mounted, or going.
///
/// # Safety
/// `zfvp` points at a `zfsvfs_t` pointer, null or live.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_vfs_ref(zfvp: *mut *mut Zfsvfs) -> c_int {
    // SAFETY: the caller's contract.
    let z = unsafe { *zfvp };
    // SAFETY: a mounted `zfsvfs_t`'s placeholder mount keeps its state while the objset's
    // user pointer names it, which the C reads under that pointer's lock, as the unmount
    // clears it.
    let held = !z.is_null() && unsafe { zfsvfs::flags_of(z.cast()) }.is_some_and(Flags::hold);
    if !held {
        // SAFETY: as above.
        unsafe { zfvp.write(core::ptr::null_mut()) };
        return Errno::ESRCH.get();
    }
    0
}

/// `zfs_vfs_rele`.
///
/// # Safety
/// `zfsvfs` was held by `zfs_vfs_ref`.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_vfs_rele(zfsvfs: *mut Zfsvfs) {
    // SAFETY: the caller's contract: held, so still mounted.
    if let Some(f) = unsafe { zfsvfs::flags_of(zfsvfs.cast()) } {
        f.release();
    }
}
