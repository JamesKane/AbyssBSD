// SPDX-License-Identifier: BSD-2-Clause
//! A dataset's file system state, `zfsvfs_t`: made over an owned objset (`zfsvfs_create`,
//! `zfsvfs_init`), set up for a mount (`zfsvfs_setup`: the intent log, the property callbacks),
//! torn down (`zfsvfs_teardown`) and freed. The control requests make one of their own for a
//! dataset that is not mounted (`zfsvfs_hold`), so the C calls these too.
//!
//! Behavior reference: sys/contrib/openzfs/module/os/freebsd/zfs/zfs_vfsops.c.

use core::ffi::{CStr, c_char, c_int, c_void};
use core::mem::{offset_of, size_of};
use core::ptr::null_mut;

use abi::errno::Errno;
use abi::mount::{MNT_NOATIME, MNT_NOEXEC, MNT_NOSUID, MNT_RDONLY};

use super::sys::*;

/// `MUTEX_DEFAULT`, `RW_DEFAULT`.
const DEFAULT: c_int = 0;
/// `KM_SLEEP | KM_ZERO`.
const KM_ZEROED: c_int = 0x0002 | 0x0100;

/// An error number the C gave, as an `Errno`; one that names none is an I/O error.
pub(crate) fn errno(n: c_int) -> Errno {
    Errno::from_raw(n).unwrap_or(Errno::EIO)
}

/// `n` as the C's result: 0 or an error.
fn check(n: c_int) -> Result<(), Errno> {
    if n == 0 { Ok(()) } else { Err(errno(n)) }
}

/// `zfsvfs_create`: a new `zfsvfs_t` over dataset `osname`, owned (read-only for a snapshot
/// or when asked).
///
/// # Safety
/// `osname` is a C string and `zfvp` writable.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn zfsvfs_create(
    osname: *const c_char,
    readonly: Bool,
    zfvp: *mut *mut Zfsvfs,
) -> c_int {
    // SAFETY: the caller's contract.
    let name = unsafe { CStr::from_ptr(osname) };
    // It must fit `f_mntfromname`, or a mount of it cannot be listed.
    if name.to_bytes().len() >= abi::mount::MNAMELEN {
        return Errno::ENAMETOOLONG.get();
    }
    let ro = readonly != 0 || name.to_bytes().contains(&b'@');
    // SAFETY: a zeroed `zfsvfs_t` is the C's own starting state (`kmem_zalloc`).
    let zfsvfs = unsafe { zfs_kmem_alloc(size_of::<Zfsvfs>(), KM_ZEROED) }.cast::<Zfsvfs>();
    let mut os = null_mut();
    // SAFETY: a dataset name and a tag that lives as long as the ownership: the `zfsvfs_t`.
    let error = unsafe {
        dmu_objset_own(
            osname,
            DMU_OST_ZFS,
            Bool::from(ro),
            1,
            zfsvfs.cast(),
            &raw mut os,
        )
    };
    if error != 0 {
        // SAFETY: allocated above, with this size.
        unsafe { zfs_kmem_free(zfsvfs.cast(), size_of::<Zfsvfs>()) };
        return error;
    }
    // SAFETY: as the C's own call: a zeroed `zfsvfs_t` and the objset it owns.
    unsafe { zfsvfs_create_impl(zfvp, zfsvfs, os) }
}

/// `zfsvfs_create_hold`: a new `zfsvfs_t` over dataset `osname`, held (not owned) for a control
/// request that changes its properties while it is not mounted.
///
/// # Safety
/// `osname` is a C string and `zfvp` writable.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn zfsvfs_create_hold(
    osname: *const c_char,
    zfvp: *mut *mut Zfsvfs,
) -> c_int {
    // SAFETY: a zeroed `zfsvfs_t` is the C's own starting state (`kmem_zalloc`).
    let zfsvfs = unsafe { zfs_kmem_alloc(size_of::<Zfsvfs>(), KM_ZEROED) }.cast::<Zfsvfs>();
    let mut os = null_mut();
    // SAFETY: a dataset name and a tag that lives as long as the hold: the `zfsvfs_t`.
    let error = unsafe { dmu_objset_hold(osname, zfsvfs.cast(), &raw mut os) };
    if error != 0 {
        // SAFETY: allocated above, with this size.
        unsafe { zfs_kmem_free(zfsvfs.cast(), size_of::<Zfsvfs>()) };
        return error;
    }
    // SAFETY: held above.
    if unsafe { dmu_objset_type(os) } != DMU_OST_ZFS {
        // SAFETY: held above, with the same tag.
        unsafe {
            dmu_objset_rele(os, zfsvfs.cast());
            zfs_kmem_free(zfsvfs.cast(), size_of::<Zfsvfs>());
        }
        return Errno::EINVAL.get();
    }
    // SAFETY: allocated above and not yet shared.
    unsafe { (*zfsvfs).z_use_hold = Bool::from(true) };
    // SAFETY: as `zfsvfs_create`'s.
    unsafe { zfsvfs_create_impl(zfvp, zfsvfs, os) }
}

/// `zfsvfs_create_impl`: `zfsvfs`'s locks and lists made and its state read from `os`; on an
/// error the objset is let go and `zfsvfs` freed.
///
/// # Safety
/// `zfsvfs` is a zeroed `zfsvfs_t` from `kmem_zalloc` that owns `os`, and `zfvp` is writable.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn zfsvfs_create_impl(
    zfvp: *mut *mut Zfsvfs,
    zfsvfs: *mut Zfsvfs,
    os: *mut Objset,
) -> c_int {
    // SAFETY: the caller's contract: nobody else has it yet.
    let z = unsafe { &mut *zfsvfs };
    z.z_vfs = null_mut();
    z.z_parent = zfsvfs;
    // SAFETY: the members are the C's types, each made once here.
    unsafe {
        mutex_init(
            &raw mut z.z_znodes_lock,
            core::ptr::null(),
            DEFAULT,
            null_mut(),
        );
        mutex_init(&raw mut z.z_lock, core::ptr::null(), DEFAULT, null_mut());
        list_create(
            &raw mut z.z_all_znodes,
            size_of::<Znode>(),
            offset_of!(Znode, z_link_node),
        );
        rms_init(&raw mut z.z_teardown_lock, c"zfs teardown".as_ptr());
        rms_init(
            &raw mut z.z_teardown_inactive_lock,
            c"zfs teardown inactive".as_ptr(),
        );
        rw_init(
            &raw mut z.z_fuid_lock,
            core::ptr::null(),
            DEFAULT,
            null_mut(),
        );
        for m in &mut z.z_hold_mtx {
            mutex_init(m, core::ptr::null(), DEFAULT, null_mut());
        }
    }
    // SAFETY: `os` is owned by it.
    let error = unsafe { init(z, os) };
    if let Err(e) = error {
        // SAFETY: as FreeBSD's: the objset let go, then the `zfsvfs_t` freed.
        unsafe {
            if z.z_use_hold != 0 {
                dmu_objset_rele(os, zfsvfs.cast());
            } else {
                dmu_objset_disown(os, 1, zfsvfs.cast());
            }
            zfvp.write(null_mut());
            zfsvfs_free(zfsvfs);
        }
        return e.get();
    }
    // SAFETY: the caller's contract.
    unsafe { zfvp.write(zfsvfs) };
    0
}

/// `zfsvfs_free`: what `zfsvfs_create_impl` made, then the `zfsvfs_t`.
///
/// # Safety
/// `zfsvfs` came from `zfsvfs_create_impl` and nothing uses it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn zfsvfs_free(zfsvfs: *mut Zfsvfs) {
    // SAFETY: the caller's contract.
    let z = unsafe { &mut *zfsvfs };
    // SAFETY: each made by `zfsvfs_create_impl` (the statistics only by a mount's setup;
    // FreeBSD's destroy of never-made ones does nothing), each taken down once.
    unsafe {
        zfs_fuid_destroy(zfsvfs);
        mutex_destroy(&raw mut z.z_znodes_lock);
        mutex_destroy(&raw mut z.z_lock);
        list_destroy(&raw mut z.z_all_znodes);
        rms_destroy(&raw mut z.z_teardown_lock);
        rms_destroy(&raw mut z.z_teardown_inactive_lock);
        rw_destroy(&raw mut z.z_fuid_lock);
        for m in &mut z.z_hold_mtx {
            mutex_destroy(m);
        }
        dataset_kstats_destroy(&raw mut z.z_kstat);
        zfs_kmem_free(zfsvfs.cast(), size_of::<Zfsvfs>());
    }
}

/// `zfs_get_zplprop` of `prop`.
///
/// # Safety
/// `os` is held.
unsafe fn zplprop(os: *mut Objset, prop: c_int) -> Result<u64, Errno> {
    let mut v = 0;
    // SAFETY: the caller's contract.
    check(unsafe { zfs_get_zplprop(os, prop, &raw mut v) })?;
    Ok(v)
}

/// The master node's entry `name`; `None` where there is none.
///
/// # Safety
/// `os` is held.
unsafe fn master(os: *mut Objset, name: *const c_char) -> Result<Option<u64>, Errno> {
    let mut v = 0u64;
    // SAFETY: the caller's contract; one 8-byte integer into `v`.
    match unsafe { zap_lookup(os, MASTER_NODE_OBJ, name, 8, 1, (&raw mut v).cast()) } {
        0 => Ok(Some(v)),
        n if n == Errno::ENOENT.get() => Ok(None),
        n => Err(errno(n)),
    }
}

/// `zfsvfs_init`: what the dataset says of itself, cached.
///
/// # Safety
/// `z` is being made and owns `os`.
unsafe fn init(z: &mut Zfsvfs, os: *mut Objset) -> Result<(), Errno> {
    z.z_max_blksz = SPA_OLD_MAXBLOCKSIZE;
    z.z_show_ctldir = SNAPDIR_VISIBLE;
    z.z_os = os;
    // SAFETY: (all through this function) `os` is owned.
    unsafe {
        z.z_version = zplprop(os, PROP_VERSION)?;
        let pool = spa_version(dmu_objset_spa(os));
        let supported = zfs_zpl_version_map(c_int::try_from(pool).unwrap_or(c_int::MAX));
        if z.z_version > u64::try_from(supported).unwrap_or(0) {
            sched::lock::report(format_args!(
                "zfs: can't mount a version {} file system on a version {pool} pool; \
                 the pool must be upgraded to mount this file system",
                z.z_version
            ));
            return Err(Errno::EOPNOTSUPP);
        }
        z.z_norm = c_int::try_from(zplprop(os, PROP_NORMALIZE)?).unwrap_or(0);
        z.z_utf8 = Bool::from(zplprop(os, PROP_UTF8ONLY)? != 0);
        z.z_case = u32::try_from(zplprop(os, PROP_CASE)?).unwrap_or(0);
        z.z_acl_type = u32::try_from(zplprop(os, PROP_ACLTYPE)?).unwrap_or(0);
        // Case is folded on file systems that are always or sometimes insensitive to it.
        if z.z_case == CASE_INSENSITIVE || z.z_case == CASE_MIXED {
            z.z_norm |= TEXTPREP_TOUPPER;
        }
        let spa = spa_version(dmu_objset_spa(os));
        // `USE_FUIDS`, `USE_SA`.
        z.z_use_fuids = Bool::from(z.z_version >= 3 && spa >= 9);
        z.z_use_sa = Bool::from(z.z_version >= ZPL_VERSION_SA && spa >= 24);
        let mut sa_obj = 0;
        if z.z_use_sa != 0 {
            // Both of these objects, or neither.
            sa_obj = master(os, SA_ATTRS.as_ptr().cast())?.ok_or(Errno::ENOENT)?;
            if zplprop(os, PROP_XATTR) == Ok(XATTR_SA) {
                z.z_xattr_sa = 1;
            }
        }
        z.z_defaultuserquota = zplprop(os, PROP_DEFAULTUSERQUOTA)?;
        z.z_defaultgroupquota = zplprop(os, PROP_DEFAULTGROUPQUOTA)?;
        z.z_defaultprojectquota = zplprop(os, PROP_DEFAULTPROJECTQUOTA)?;
        z.z_defaultuserobjquota = zplprop(os, PROP_DEFAULTUSEROBJQUOTA)?;
        z.z_defaultgroupobjquota = zplprop(os, PROP_DEFAULTGROUPOBJQUOTA)?;
        z.z_defaultprojectobjquota = zplprop(os, PROP_DEFAULTPROJECTOBJQUOTA)?;
        check(sa_setup(
            os,
            sa_obj,
            &raw const zfs_attr_table,
            ZPL_END,
            &raw mut z.z_attr_table,
        ))?;
        if z.z_version >= ZPL_VERSION_SA {
            sa_register_update_callback(os, zfs_sa_upgrade as *const c_void);
        }
        z.z_root = master(os, ROOT_OBJ.as_ptr().cast())?.ok_or(Errno::ENOENT)?;
        if z.z_root == 0 {
            return Err(Errno::EIO);
        }
        z.z_unlinkedobj = master(os, UNLINKED_SET.as_ptr().cast())?.ok_or(Errno::ENOENT)?;
        let prefix = |i: usize| zfs_userquota_prop_prefixes[i];
        z.z_userquota_obj = master(os, prefix(USERQUOTA))?.unwrap_or(0);
        z.z_groupquota_obj = master(os, prefix(GROUPQUOTA))?.unwrap_or(0);
        z.z_projectquota_obj = master(os, prefix(PROJECTQUOTA))?.unwrap_or(0);
        z.z_userobjquota_obj = master(os, prefix(USEROBJQUOTA))?.unwrap_or(0);
        z.z_groupobjquota_obj = master(os, prefix(GROUPOBJQUOTA))?.unwrap_or(0);
        z.z_projectobjquota_obj = master(os, prefix(PROJECTOBJQUOTA))?.unwrap_or(0);
        z.z_fuid_obj = master(os, FUID_TABLES.as_ptr().cast())?.unwrap_or(0);
        z.z_shares_dir = master(os, SHARES_DIR.as_ptr().cast())?.unwrap_or(0);
    }
    // The name cache, only where a name needs no normalizing or folding, or on a mixed file
    // system that does not normalize (a lookup on FreeBSD is always of the exact name).
    z.z_use_namecache =
        Bool::from(z.z_norm == 0 || (z.z_case == CASE_MIXED && z.z_norm & !TEXTPREP_TOUPPER == 0));
    Ok(())
}

/// A mount's own state beside its `zfsvfs_t`, which the placeholder mount points to: its flags,
/// from the property callbacks, kept here and given to the mount once it is made and changed on
/// it after; and the control requests' holds on it (`vfs_busy`), which an unmount waits out.
pub(crate) struct Flags {
    pub(crate) flags: core::sync::atomic::AtomicU64,
    pub(crate) mount: sync::Once<alloc::sync::Weak<vfs::Mount>>,
    pub(crate) held: core::sync::atomic::AtomicUsize,
    pub(crate) going: core::sync::atomic::AtomicBool,
    /// The unmount under way is forced (`MNTK_UNMOUNTF`).
    pub(crate) forced: core::sync::atomic::AtomicBool,
    /// The mount options of the request that made the mount ([`Options::pack`]), which a resumed
    /// file system registers its callbacks with again, as FreeBSD's `zfs_register_callbacks`
    /// reads them from the mount again.
    pub(crate) options: core::sync::atomic::AtomicU64,
}

impl Flags {
    pub(crate) const fn new(flags: u64) -> Self {
        Self {
            flags: core::sync::atomic::AtomicU64::new(flags),
            mount: sync::Once::new(),
            held: core::sync::atomic::AtomicUsize::new(0),
            going: core::sync::atomic::AtomicBool::new(false),
            forced: core::sync::atomic::AtomicBool::new(false),
            options: core::sync::atomic::AtomicU64::new(0),
        }
    }

    /// A hold for a control request (`vfs_busy`); `false` once an unmount began.
    pub(crate) fn hold(&self) -> bool {
        use core::sync::atomic::Ordering::SeqCst;
        // Counted before the look, as the unmount marks before it looks at the count.
        self.held.fetch_add(1, SeqCst);
        if self.going.load(SeqCst) {
            self.held.fetch_sub(1, SeqCst);
            return false;
        }
        true
    }

    pub(crate) fn release(&self) {
        self.held.fetch_sub(1, core::sync::atomic::Ordering::SeqCst);
    }

    /// An unmount begins: new holds fail, and those there are waited out (`dounmount`'s
    /// `MNTK_UNMOUNT` and its wait for `mnt_lockref`).
    pub(crate) fn begin_going(&self) {
        use core::sync::atomic::Ordering::SeqCst;
        self.going.store(true, SeqCst);
        let mut tries = 0;
        while self.held.load(SeqCst) != 0 {
            // SAFETY: an unmount may sleep.
            let s = unsafe { sched::Sleepable::assume() };
            sched::let_run(&s, &mut tries);
        }
    }

    fn change(&self, set: u64, clear: u64) {
        use core::sync::atomic::Ordering;
        let _ = self
            .flags
            .try_update(Ordering::AcqRel, Ordering::Acquire, |f| {
                Some((f & !clear) | set)
            });
        if let Some(m) = self.mount.get().and_then(alloc::sync::Weak::upgrade) {
            m.set_flags(set, clear);
        }
    }
}

/// The flags of `zfsvfs`'s mount, if it has one: the placeholder mount's data.
///
/// # Safety
/// `zfsvfs` is live.
pub(crate) unsafe fn flags_of<'a>(zfsvfs: *mut c_void) -> Option<&'a Flags> {
    // SAFETY: the caller's contract; a mount's placeholder keeps its `Flags` in its first
    // word while the `zfsvfs_t` is mounted (`fs.rs`).
    unsafe {
        let m = (*zfsvfs.cast::<Zfsvfs>()).z_vfs.as_ref()?;
        (m.mnt_opaque[0] as *const Flags).as_ref()
    }
}

/// The placeholder mount's `VFS_*` flags the C reads (`vfs_is_readonly`), by the mount's.
const C_FLAGS: [(u64, u64); 2] = [(MNT_RDONLY, 0x1), (MNT_NOSUID, 0x8)];

/// Sets `flag` on `zfsvfs`'s mount, or clears it, and on its placeholder for the C.
///
/// # Safety
/// `zfsvfs` is live, and its placeholder mount changed only by its property callbacks.
unsafe fn apply(zfsvfs: *mut c_void, flag: u64, on: bool) {
    // SAFETY: the caller's contract.
    let Some(f) = (unsafe { flags_of(zfsvfs) }) else {
        return;
    };
    if on {
        f.change(flag, 0);
    } else {
        f.change(0, flag);
    }
    // SAFETY: as above: mounted, so its placeholder is there.
    let m = unsafe { &mut *(*zfsvfs.cast::<Zfsvfs>()).z_vfs };
    for (ours, c) in C_FLAGS {
        if ours == flag {
            if on {
                m.vfs_flag |= c;
            } else {
                m.vfs_flag &= !c;
            }
        }
    }
}

macro_rules! flag_callback {
    ($name:ident, $flag:expr, $when_set:expr) => {
        /// A property callback that sets or clears a mount flag.
        unsafe extern "C" fn $name(arg: *mut c_void, value: u64) {
            // SAFETY: registered with a mounted `zfsvfs_t` as the argument, and unregistered
            // before it goes.
            unsafe { apply(arg, $flag, (value != 0) == $when_set) };
        }
    };
}

flag_callback!(readonly_changed, MNT_RDONLY, true);
flag_callback!(setuid_changed, MNT_NOSUID, false);
flag_callback!(exec_changed, MNT_NOEXEC, false);

unsafe extern "C" fn atime_changed(arg: *mut c_void, value: u64) {
    let z = arg.cast::<Zfsvfs>();
    // SAFETY: as the callbacks above; a plain store, which the C reads unlocked as on
    // FreeBSD.
    unsafe { (*z).z_atime = Bool::from(value != 0) };
    // SAFETY: as the callbacks above.
    unsafe { apply(arg, MNT_NOATIME, value == 0) };
}

unsafe extern "C" fn xattr_changed(arg: *mut c_void, value: u64) {
    let z = arg.cast::<Zfsvfs>();
    if value == XATTR_OFF {
        // SAFETY: as the callbacks above; a plain store, which the C reads unlocked as on
        // FreeBSD.
        unsafe { (*z).z_flags &= !ZSB_XATTR };
    } else {
        // SAFETY: as the callbacks above; a plain store, which the C reads unlocked as on
        // FreeBSD.
        unsafe { (*z).z_flags |= ZSB_XATTR };
        // SAFETY: as the callbacks above; a plain store, which the C reads unlocked as on
        // FreeBSD.
        unsafe { (*z).z_xattr_sa = Bool::from(value == XATTR_SA) };
    }
}

unsafe extern "C" fn blksz_changed(arg: *mut c_void, value: u64) {
    let z = arg.cast::<Zfsvfs>();
    // SAFETY: as the callbacks above; a plain store, which the C reads unlocked as on
    // FreeBSD.
    unsafe { (*z).z_max_blksz = value };
}

unsafe extern "C" fn snapdir_changed(arg: *mut c_void, value: u64) {
    let z = arg.cast::<Zfsvfs>();
    // SAFETY: as the callbacks above; a plain store, which the C reads unlocked as on
    // FreeBSD.
    unsafe { (*z).z_show_ctldir = u32::try_from(value).unwrap_or(0) };
}

unsafe extern "C" fn acl_mode_changed(arg: *mut c_void, value: u64) {
    let z = arg.cast::<Zfsvfs>();
    // SAFETY: as the callbacks above; a plain store, which the C reads unlocked as on
    // FreeBSD.
    unsafe { (*z).z_acl_mode = u32::try_from(value).unwrap_or(0) };
}

unsafe extern "C" fn acl_inherit_changed(arg: *mut c_void, value: u64) {
    let z = arg.cast::<Zfsvfs>();
    // SAFETY: as the callbacks above; a plain store, which the C reads unlocked as on
    // FreeBSD.
    unsafe { (*z).z_acl_inherit = u32::try_from(value).unwrap_or(0) };
}

unsafe extern "C" fn acl_type_changed(arg: *mut c_void, value: u64) {
    let z = arg.cast::<Zfsvfs>();
    // SAFETY: as the callbacks above; a plain store, which the C reads unlocked as on
    // FreeBSD.
    unsafe { (*z).z_acl_type = u32::try_from(value).unwrap_or(0) };
}

unsafe extern "C" fn longname_changed(arg: *mut c_void, value: u64) {
    let z = arg.cast::<Zfsvfs>();
    // SAFETY: as the callbacks above; a plain store, which the C reads unlocked as on
    // FreeBSD.
    unsafe { (*z).z_longname = Bool::from(value != 0) };
}

/// The mount options that override properties for this mount (`vfs_optionisset`'s), each
/// `None` where the mount does not say.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Options {
    pub(crate) readonly: Option<bool>,
    pub(crate) setuid: Option<bool>,
    pub(crate) exec: Option<bool>,
    pub(crate) xattr: Option<u64>,
    pub(crate) atime: Option<bool>,
}

impl Options {
    /// The options in one word: two bits for each switch (0 unset, 1 off, 2 on), then the
    /// extended attribute style, a byte, from bit 8 when set (bit 40).
    pub(crate) fn pack(&self) -> u64 {
        let two = |o: Option<bool>| match o {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        };
        two(self.readonly)
            | two(self.setuid) << 2
            | two(self.exec) << 4
            | two(self.atime) << 6
            | self.xattr.map_or(0, |v| 1 << 40 | (v & 0xff) << 8)
    }

    /// What [`Options::pack`] made.
    pub(crate) fn unpack(word: u64) -> Self {
        let two = |shift: u32| match (word >> shift) & 3 {
            1 => Some(false),
            2 => Some(true),
            _ => None,
        };
        Self {
            readonly: two(0),
            setuid: two(2),
            exec: two(4),
            atime: two(6),
            xattr: (word >> 40 & 1 != 0).then_some((word >> 8) & 0xff),
        }
    }
}

/// `zfs_register_callbacks`: the properties a mount follows, registered, each callback run
/// once at registration with the property's value; then the mount's own options over them.
///
/// # Safety
/// `zfsvfs` is set up for a mount and owns its objset.
unsafe fn register_callbacks(zfsvfs: *mut Zfsvfs, opts: &Options) -> Result<(), Errno> {
    // Once a callback is registered, a property change may run it on another thread, so this
    // makes no reference to the whole structure.
    // SAFETY: (through this function) the caller's contract: the objset is owned.
    unsafe {
        let os = (*zfsvfs).z_os;
        if dmu_objset_is_snapshot(os) != 0 {
            return Err(Errno::EOPNOTSUPP);
        }
        // A pool that cannot be written makes every mount of it read-only.
        let readonly = if opts.readonly == Some(true) || spa_writeable(dmu_objset_spa(os)) == 0 {
            Some(true)
        } else {
            opts.readonly
        };
        let ds = dmu_objset_ds(os);
        let dp = dmu_objset_pool(os);
        let arg = zfsvfs.cast::<c_void>();
        // Under the pool's configuration lock, as `dsl_prop_get_int_ds` asks.
        dsl_pool_config_enter(dp, tag());
        let callbacks: [(c_int, PropCallback); 11] = [
            (PROP_ATIME, atime_changed),
            (PROP_XATTR, xattr_changed),
            (PROP_RECORDSIZE, blksz_changed),
            (PROP_READONLY, readonly_changed),
            (PROP_SETUID, setuid_changed),
            (PROP_EXEC, exec_changed),
            (PROP_SNAPDIR, snapdir_changed),
            (PROP_ACLTYPE, acl_type_changed),
            (PROP_ACLMODE, acl_mode_changed),
            (PROP_ACLINHERIT, acl_inherit_changed),
            (PROP_LONGNAME, longname_changed),
        ];
        let mut error = 0;
        for (prop, cb) in callbacks {
            error = dsl_prop_register(ds, zfs_prop_to_name(prop), cb, arg);
            if error != 0 {
                break;
            }
        }
        dsl_pool_config_exit(dp, tag());
        if error != 0 {
            dsl_prop_unregister_all(ds, arg);
            return Err(errno(error));
        }
        // The mount's own options win over the properties.
        if let Some(r) = readonly {
            readonly_changed(arg, u64::from(r));
        }
        if let Some(v) = opts.setuid {
            setuid_changed(arg, u64::from(v));
        }
        if let Some(v) = opts.exec {
            exec_changed(arg, u64::from(v));
        }
        if let Some(v) = opts.xattr {
            (*zfsvfs).z_xattr = u8::try_from(v).unwrap_or(0);
            xattr_changed(arg, v);
        }
        if let Some(v) = opts.atime {
            atime_changed(arg, u64::from(v));
        }
    }
    Ok(())
}

/// The mount option `ro` taken back (`mount -u -o rw`): the flags of the mount and of its
/// placeholder cleared, as the `readonly` callback does, over the mount's own options.
///
/// # Safety
/// `zfsvfs` is mounted.
pub(crate) unsafe fn make_writable(zfsvfs: *mut Zfsvfs) {
    // SAFETY: the caller's contract.
    unsafe {
        if let Some(f) = flags_of(zfsvfs.cast()) {
            let mut o = Options::unpack(f.options.load(core::sync::atomic::Ordering::Acquire));
            o.readonly = None;
            f.options
                .store(o.pack(), core::sync::atomic::Ordering::Release);
        }
        apply(zfsvfs.cast(), MNT_RDONLY, false);
    }
}

/// `zfs_unregister_callbacks`.
///
/// # Safety
/// `zfsvfs` owns its objset.
pub(crate) unsafe fn unregister_callbacks(zfsvfs: *mut Zfsvfs) {
    // SAFETY: the caller's contract.
    unsafe {
        let os = (*zfsvfs).z_os;
        if dmu_objset_is_snapshot(os) == 0 {
            dsl_prop_unregister_all(dmu_objset_ds(os), zfsvfs.cast());
        }
    }
}

/// `zfs_domount`'s branch for a snapshot: read only, without access times, the extended
/// attribute and list types of the dataset it came from, never synced, and no callbacks, log or
/// statistics.
///
/// # Safety
/// `zfsvfs` is made and owns the snapshot's objset, its placeholder mount is set, and `osname`
/// is the snapshot's name, a C string.
pub(crate) unsafe fn setup_snapshot(
    zfsvfs: *mut Zfsvfs,
    osname: *const c_char,
) -> Result<(), Errno> {
    let arg = zfsvfs.cast::<c_void>();
    // SAFETY: the caller's contract.
    unsafe {
        atime_changed(arg, 0);
        readonly_changed(arg, 1);
        let mut value = 0u64;
        check(dsl_prop_get_integer(
            osname,
            c"xattr".as_ptr(),
            &raw mut value,
            null_mut(),
        ))?;
        xattr_changed(arg, value);
        check(dsl_prop_get_integer(
            osname,
            c"acltype".as_ptr(),
            &raw mut value,
            null_mut(),
        ))?;
        acl_type_changed(arg, value);
        (*zfsvfs).z_issnap = 1;
        zfs_abyss_objset_nosync((*zfsvfs).z_os);
        zfs_abyss_objset_set_user((*zfsvfs).z_os, zfsvfs.cast());
    }
    Ok(())
}

/// `zfsvfs_setup`: the callbacks, the statistics, the intent log, and on a read-write mount the
/// unlinked set's count (its drain runs once the mount is reachable from `zfs_zget`:
/// `Zfs::mounted`). A log to replay is refused until replay (step 7.6). Not `mounting` (a
/// resumed file system, whose statistics are kept and whose operations were all blocked since
/// its log was closed), only the callbacks and the log are set up again.
///
/// # Safety
/// `zfsvfs` is made and owns its objset, and its placeholder mount is set.
pub(crate) unsafe fn setup(
    zfsvfs: *mut Zfsvfs,
    opts: &Options,
    mounting: bool,
) -> Result<(), Errno> {
    // SAFETY: the caller's contract.
    unsafe { register_callbacks(zfsvfs, opts)? };
    // A dataset encrypted with a version this code cannot write is mounted read-only only.
    // SAFETY: as above; the callbacks set the placeholder's flags.
    let readonly = unsafe { (*(*zfsvfs).z_vfs).vfs_flag } & 0x1 != 0;
    // SAFETY: as above.
    if !readonly && unsafe { dmu_objset_incompatible_encryption_version((*zfsvfs).z_os) } != 0 {
        // SAFETY: registered above.
        unsafe { unregister_callbacks(zfsvfs) };
        return Err(Errno::EROFS);
    }
    if !mounting {
        // SAFETY: the caller's contract; the statistics were made by the mount.
        unsafe {
            let sums = (&raw mut (*zfsvfs).z_kstat)
                .cast::<u8>()
                .add(DK_ZIL_SUMS)
                .cast();
            (*zfsvfs).z_log = zil_open((*zfsvfs).z_os, zfs_get_data, sums);
            zfs_abyss_objset_set_user((*zfsvfs).z_os, zfsvfs.cast());
        }
        return Ok(());
    }
    // The callbacks may run on other threads while they are registered: no reference to the
    // whole structure is made, only its members are read and written.
    // SAFETY: (through this function) the caller's contract: the objset is owned.
    unsafe {
        check(dataset_kstats_create(
            &raw mut (*zfsvfs).z_kstat,
            (*zfsvfs).z_os,
        ))
        .inspect_err(|_| {
            unregister_callbacks(zfsvfs);
        })?;
        let sums = (&raw mut (*zfsvfs).z_kstat)
            .cast::<u8>()
            .add(DK_ZIL_SUMS)
            .cast();
        (*zfsvfs).z_log = zil_open((*zfsvfs).z_os, zfs_get_data, sums);
        let writable = spa_writeable(dmu_objset_spa((*zfsvfs).z_os)) != 0;
        let refused = if writable && zil_replay_disable == 0 {
            zfs_abyss_zil_unreplayable((*zfsvfs).z_log)
        } else {
            0
        };
        if refused != 0 {
            sched::lock::report(format_args!(
                "zfs: an intent log with a record of type {refused} is not replayed yet; not mounted"
            ));
            zil_close((*zfsvfs).z_log);
            (*zfsvfs).z_log = null_mut();
            unregister_callbacks(zfsvfs);
            return Err(Errno::EOPNOTSUPP);
        }
        if !readonly {
            zfs_abyss_setup_rw(zfsvfs);
        }
        // The unlinked set's drain and the log's replay come once the mount can reach its
        // files (`Zfs::mounted`, [`replay`]).
        zfs_abyss_objset_set_user((*zfsvfs).z_os, zfsvfs.cast());
    }
    Ok(())
}

/// `zfsvfs_setup`'s replay of the intent log, after the unlinked set's drain (ziltest's order,
/// which FreeBSD's comment gives): on a writable pool only, a read-only mount's flag lifted
/// meanwhile, as FreeBSD's is, so the replayed operations may write. A record that fails is
/// reported by `zil_replay` and ends the replay, and the log goes all the same (FreeBSD's
/// does too); a log with a record this layer cannot replay yet was refused before the mount
/// ([`setup`]'s `zfs_abyss_zil_unreplayable`).
///
/// # Safety
/// `zfsvfs` is set up and mounted, its files reachable through `zfs_zget`, and no one else
/// reaches the mount yet.
pub(crate) unsafe fn replay(zfsvfs: *mut Zfsvfs) {
    // SAFETY: the caller's contract: the objset is owned, the log open, the mount the
    // caller's alone.
    unsafe {
        let os = (*zfsvfs).z_os;
        if spa_writeable(dmu_objset_spa(os)) == 0 {
            return;
        }
        if zil_replay_disable != 0 {
            zil_destroy((*zfsvfs).z_log, 0);
            return;
        }
        let vfs = (*zfsvfs).z_vfs;
        let readonly = (*vfs).vfs_flag & super::unlink::VFS_RDONLY;
        (*vfs).vfs_flag &= !super::unlink::VFS_RDONLY;
        let namecache = (*zfsvfs).z_use_namecache;
        (*zfsvfs).z_use_namecache = 0;
        (*zfsvfs).z_replay = 1;
        let _ = zfs_abyss_zil_replay(os, zfsvfs);
        (*zfsvfs).z_replay = 0;
        (*zfsvfs).z_use_namecache = namecache;
        (*vfs).vfs_flag |= readonly;
    }
}

/// `dk_zil_sums`' offset in `dataset_kstats_t`.
const DK_ZIL_SUMS: usize = 48;

/// Reports the znodes an unmount still waits for: how many, and the first.
///
/// # Safety
/// `zfsvfs` is mounted.
unsafe fn report_left(zfsvfs: *mut Zfsvfs) {
    let (mut left, mut first) = (0usize, None);
    // SAFETY: the caller's contract; a znode on the list is live while the list's lock is held.
    unsafe {
        mutex_enter(&raw mut (*zfsvfs).z_znodes_lock);
        let mut zp = list_head(&raw mut (*zfsvfs).z_all_znodes).cast::<Znode>();
        while !zp.is_null() {
            left += 1;
            if first.is_none() {
                first = Some(((*zp).z_id, (*zp).z_mode, (*zp).z_links, (*zp).z_unlinked));
            }
            zp = list_next(&raw mut (*zfsvfs).z_all_znodes, zp.cast()).cast();
        }
        mutex_exit(&raw mut (*zfsvfs).z_znodes_lock);
    }
    if let Some((id, mode, links, unlinked)) = first {
        sched::lock::report(format_args!(
            "zfs: an unmount waits for {left} files nobody lets go; the first is object {id}, \
             mode {mode:o}, links {links}, unlinked {unlinked}"
        ));
    }
}

/// `zfsvfs_teardown`: every znode's attribute handle let go (a suspension only: an unmount's
/// vnodes are reclaimed), the intent log closed, the callbacks unregistered and the cache's
/// buffers of the dataset evicted. An unmount returns with the file system marked unmounted
/// and its locks let go; a suspension (`unmounting` false, an online rollback or receive) returns
/// with both teardown locks held for writing, which [`resume`] or [`end_fs`] lets go, and
/// fails with `EIO` if the file system was unmounted meanwhile.
///
/// # Safety
/// `zfsvfs` is mounted, and for an unmount the VFS has reclaimed every vnode of it.
pub(crate) unsafe fn teardown(zfsvfs: *mut Zfsvfs, unmounting: bool) -> Result<(), Errno> {
    // The callbacks may run on other threads while they are registered: no reference to the
    // whole structure is made, only its members are read and written.
    // SAFETY: (through this function) the caller's contract: the objset is owned.
    unsafe {
        // Releases a last reference may have queued run first, and a drain a freed file's
        // extended attribute directory queued (FreeBSD's unmount waits for its task too).
        // A suspension cannot wait for the list to empty, as its vnodes live: once more is
        // enough for the release queue's own additions.
        if !(*zfsvfs).z_os.is_null() {
            let tq = dsl_pool_zrele_taskq(dmu_objset_pool((*zfsvfs).z_os));
            let mut round = 0u32;
            loop {
                taskq_wait_outstanding(tq, 0);
                if list_is_empty(&raw mut (*zfsvfs).z_all_znodes) != 0 {
                    break;
                }
                round = round.saturating_add(1);
                if round > 1 && !unmounting {
                    break;
                }
                // A znode nobody lets go is a defect; the log names it, and the thread sleeps.
                if round > 100 {
                    if round == 1000 {
                        report_left(zfsvfs);
                    }
                    spl_usleep_range(10_000, 10_000);
                }
            }
        }
        rms_wlock(&raw mut (*zfsvfs).z_teardown_lock);
        if !unmounting {
            // FreeBSD's `cache_purgevfs` here is compiled out (`FREEBSD_NAMECACHE`); the names
            // cached are the old dataset's, so they go, as an unmount's do.
            if let Some(m) = flags_of(zfsvfs.cast())
                .and_then(|f| f.mount.get())
                .and_then(alloc::sync::Weak::upgrade)
            {
                vfs::cache::purge_fs(m.id);
            }
        }
        // Under the teardown lock, as FreeBSD's; not under `z_teardown_inactive_lock`, which a
        // znode's release `zil_close` may call takes.
        if !(*zfsvfs).z_log.is_null() {
            zil_close((*zfsvfs).z_log);
            (*zfsvfs).z_log = null_mut();
        }
        rms_wlock(&raw mut (*zfsvfs).z_teardown_inactive_lock);
        // Unmounted meanwhile, or the objset could not be reopened: nothing to suspend.
        if !unmounting && ((*zfsvfs).z_unmounted != 0 || (*zfsvfs).z_os.is_null()) {
            rms_wunlock(&raw mut (*zfsvfs).z_teardown_inactive_lock);
            rms_wunlock(&raw mut (*zfsvfs).z_teardown_lock);
            return Err(Errno::EIO);
        }
        // No operation is under way, and any new one waits (a suspension) or fails (an
        // unmount): release every hold on the objects' buffers.
        mutex_enter(&raw mut (*zfsvfs).z_znodes_lock);
        let mut zp = list_head(&raw mut (*zfsvfs).z_all_znodes).cast::<Znode>();
        while !zp.is_null() {
            if !(*zp).z_sa_hdl.is_null() {
                sa_handle_destroy((*zp).z_sa_hdl);
                (*zp).z_sa_hdl = null_mut();
            }
            zp = list_next(&raw mut (*zfsvfs).z_all_znodes, zp.cast()).cast();
        }
        mutex_exit(&raw mut (*zfsvfs).z_znodes_lock);
        if unmounting {
            (*zfsvfs).z_unmounted = 1;
            rms_wunlock(&raw mut (*zfsvfs).z_teardown_inactive_lock);
            rms_wunlock(&raw mut (*zfsvfs).z_teardown_lock);
        }
        if (*zfsvfs).z_os.is_null() {
            return Ok(());
        }
        unregister_callbacks(zfsvfs);
        // What is dirty is written before the dataset is let go.
        let os = (*zfsvfs).z_os;
        let txgs = u64::try_from(TXG_SIZE).unwrap_or(0);
        let dirty = (0..txgs).any(|t| dmu_objset_is_dirty(os, t) != 0);
        let readonly = flags_of(zfsvfs.cast())
            .is_some_and(|f| f.flags.load(core::sync::atomic::Ordering::Acquire) & MNT_RDONLY != 0);
        if !readonly && dirty {
            txg_wait_synced(dmu_objset_pool(os), 0);
        }
        dmu_objset_evict_dbufs(os);
        dsl_dir_cancel_waiters(zfs_abyss_objset_dir(os));
    }
    Ok(())
}

/// `zfs_suspend_fs`: operations blocked out and the objset closed, for a rollback or a receive
/// that replaces what the file system has. On success it returns with the teardown locks held
/// for writing, as FreeBSD's does, and the dataset still owned.
///
/// # Safety
/// `zfsvfs` is mounted, and held by the control request.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_suspend_fs(zfsvfs: *mut Zfsvfs) -> c_int {
    // SAFETY: the caller's contract.
    match unsafe { teardown(zfsvfs, false) } {
        Ok(()) => 0,
        Err(e) => e.get(),
    }
}

/// `zfs_resume_fs`: the file system's state built again over the dataset's objset, the log
/// opened, every znode read anew (`zfs_rezget`), and the operations let go. A znode that cannot
/// be read again (its file gone or replaced) is doomed once they are, so no lookup finds it.
/// Where FreeBSD forces an unmount for a file system that cannot be set up, this one is marked
/// unmounted, every operation failing, until it is unmounted.
///
/// # Safety
/// `zfsvfs` was suspended by [`zfs_suspend_fs`], and `ds` is its dataset, owned by it.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_resume_fs(zfsvfs: *mut Zfsvfs, ds: *mut DslDataset) -> c_int {
    // SAFETY: the caller's contract, throughout the block: both teardown locks are held by this
    // thread, and the dataset is owned.
    let failed = unsafe {
        let os = zfs_abyss_owned_objset(zfsvfs, ds);
        let mut result = init(&mut *zfsvfs, os);
        if result.is_ok() {
            zfs_abyss_activity_resumed(zfsvfs);
            // The mount's own options stay over the properties, as before the suspension.
            let opts = flags_of(zfsvfs.cast()).map_or_else(Options::default, |f| {
                Options::unpack(f.options.load(core::sync::atomic::Ordering::Acquire))
            });
            result = setup(zfsvfs, &opts, false);
        }
        let mut doomed = alloc::vec::Vec::new();
        if result.is_ok() {
            // A znode that cannot be read again is found by whoever uses it (`EIO`).
            mutex_enter(&raw mut (*zfsvfs).z_znodes_lock);
            let mut zp = list_head(&raw mut (*zfsvfs).z_all_znodes).cast::<Znode>();
            while !zp.is_null() {
                if super::znode::rezget(zp).is_err() || (*zp).z_sa_hdl.is_null() {
                    doomed.push((*zp).z_id);
                }
                zp = list_next(&raw mut (*zfsvfs).z_all_znodes, zp.cast()).cast();
            }
            mutex_exit(&raw mut (*zfsvfs).z_znodes_lock);
        } else {
            (*zfsvfs).z_unmounted = 1;
        }
        rms_wunlock(&raw mut (*zfsvfs).z_teardown_inactive_lock);
        rms_wunlock(&raw mut (*zfsvfs).z_teardown_lock);
        (result, doomed)
    };
    // SAFETY: the locks are let go; the file system is live.
    unsafe { super::znode::doom(zfsvfs, &failed.1) };
    failed.0.err().map_or(0, Errno::get)
}

/// `zfs_end_fs`: a suspended file system that cannot be resumed (its dataset replaced by one it
/// cannot show) has the operations let go, failing, and is unmounted when nothing uses it.
///
/// # Safety
/// As [`zfs_resume_fs`].
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_end_fs(zfsvfs: *mut Zfsvfs, ds: *mut DslDataset) -> c_int {
    // SAFETY: the caller's contract.
    unsafe {
        (*zfsvfs).z_os = zfs_abyss_owned_objset(zfsvfs, ds);
        (*zfsvfs).z_unmounted = 1;
        rms_wunlock(&raw mut (*zfsvfs).z_teardown_inactive_lock);
        rms_wunlock(&raw mut (*zfsvfs).z_teardown_lock);
    }
    0
}
