// SPDX-License-Identifier: BSD-2-Clause
//! Credentials, privilege and jails.
//!
//! A `cred_t *` of the C's is the address of the kernel's credential, which the kernel counts
//! for `crhold` and `crfree`. `CRED()` is the credential of the call into
//! ZFS under way on the thread ([`with_current`]), and the superuser's outside one, on the
//! threads of ZFS's own.
//!
//! No dataset is handed to a jail yet: a jailed process sees none.
//!
//! Behavior reference: OpenZFS's module/os/freebsd/spl/spl_policy.c (which privilege each
//! check asks).

use core::ffi::{c_char, c_int, c_void};
use core::sync::atomic::{AtomicU32, Ordering};

use abi::errno::Errno;
use security::{Cred, Priv};

// SAFETY: the kernel defines these with these signatures (kernel/src/exports.rs), and both
// are of one build. The two that hand out an address are declared safe: what each gives is
// good to read while a count is held on it, or for ever.
unsafe extern "Rust" {
    safe fn abyss_current_cred() -> *const Cred;
    fn abyss_cred_retain(cred: *const Cred);
    fn abyss_cred_release(cred: *const Cred);
    safe fn abyss_root_cred() -> *const Cred;
    safe fn abyss_hostid() -> u64;
    safe fn abyss_jail_find(id: i32) -> Option<alloc::sync::Arc<dyn security::Jail>>;
}

// SAFETY: the porting layer defines these with these signatures.
unsafe extern "C" {
    fn spl_tsd_create(key: *mut u32, destructor: Option<unsafe extern "C" fn(*mut c_void)>);
    fn tsd_destroy(key: *mut u32);
    fn tsd_set(key: u32, value: *mut c_void) -> c_int;
    fn tsd_get(key: u32) -> *mut c_void;
}

/// The thread-specific key of the call's credential.
static KEY: AtomicU32 = AtomicU32::new(0);

/// Makes the key; at load.
pub(super) fn start() {
    let mut key = 0;
    // SAFETY: the porting layer is up, and `key` is writable.
    unsafe { spl_tsd_create(&raw mut key, None) };
    KEY.store(key, Ordering::Release);
}

/// At unload, with no call into ZFS under way.
pub(super) fn stop() {
    let mut key = KEY.swap(0, Ordering::AcqRel);
    // SAFETY: the key `start` made.
    unsafe { tsd_destroy(&raw mut key) };
}

/// Runs `f`, a call into ZFS by the calling process, with `CRED()` its credential.
pub(super) fn with_current<R>(f: impl FnOnce() -> R) -> R {
    let cred = abyss_current_cred();
    let key = KEY.load(Ordering::Acquire);
    // SAFETY: the key is made before any call can come. The pointer is cleared below,
    // while the count on what it points to is still held.
    unsafe { tsd_set(key, cred.cast_mut().cast()) };
    let result = f();
    // SAFETY: as above; the count is `abyss_current_cred`'s, given back once.
    unsafe {
        tsd_set(key, core::ptr::null_mut());
        abyss_cred_release(cred);
    }
    result
}

#[unsafe(no_mangle)]
extern "C" fn zfs_curcred() -> *const Cred {
    // SAFETY: a key that was made; zero, before it is, names no value.
    let set = unsafe { tsd_get(KEY.load(Ordering::Acquire)) };
    if set.is_null() {
        zfs_kcred()
    } else {
        set.cast_const().cast()
    }
}

#[unsafe(no_mangle)]
extern "C" fn zfs_kcred() -> *const Cred {
    abyss_root_cred()
}

/// `kcred`: the superuser's credential, for the kernel's own file operations.
pub(crate) fn kcred() -> *const Cred {
    abyss_root_cred()
}

/// # Safety
/// `cred` is a `cred_t *` of this layer's that is still held.
unsafe fn cred<'a>(cred: *const Cred) -> &'a Cred {
    // SAFETY: the caller's contract.
    unsafe { &*cred }
}

/// # Safety
/// As [`cred`].
#[unsafe(no_mangle)]
unsafe extern "C" fn crhold(cred: *const Cred) {
    // SAFETY: the caller's contract: a credential with a count held.
    unsafe { abyss_cred_retain(cred) };
}

/// # Safety
/// `cred` was held by [`crhold`].
#[unsafe(no_mangle)]
unsafe extern "C" fn crfree(cred: *const Cred) {
    // SAFETY: the caller's contract.
    unsafe { abyss_cred_release(cred) };
}

/// # Safety
/// As [`cred`], for this and the accessors below.
#[unsafe(no_mangle)]
unsafe extern "C" fn crgetuid(c: *const Cred) -> u32 {
    // SAFETY: the caller's contract.
    unsafe { cred(c) }.uid
}

/// # Safety
/// As [`crgetuid`].
#[unsafe(no_mangle)]
unsafe extern "C" fn crgetruid(c: *const Cred) -> u32 {
    // SAFETY: the caller's contract.
    unsafe { cred(c) }.ruid
}

/// # Safety
/// As [`crgetuid`].
#[unsafe(no_mangle)]
unsafe extern "C" fn crgetgid(c: *const Cred) -> u32 {
    // SAFETY: the caller's contract.
    unsafe { cred(c) }.gid
}

/// # Safety
/// As [`crgetuid`].
#[unsafe(no_mangle)]
unsafe extern "C" fn crgetngroups(c: *const Cred) -> c_int {
    // SAFETY: the caller's contract.
    c_int::try_from(unsafe { cred(c) }.groups.len()).unwrap_or(c_int::MAX)
}

/// # Safety
/// As [`crgetuid`]; the array lasts as the credential does.
#[unsafe(no_mangle)]
unsafe extern "C" fn crgetgroups(c: *const Cred) -> *const u32 {
    // SAFETY: the caller's contract.
    unsafe { cred(c) }.groups.as_ptr()
}

/// # Safety
/// As [`crgetuid`].
#[unsafe(no_mangle)]
unsafe extern "C" fn groupmember(gid: u32, c: *const Cred) -> c_int {
    // SAFETY: the caller's contract.
    let c = unsafe { cred(c) };
    (c.gid == gid || c.groups.contains(&gid)).into()
}

/// The jail's number, 0 for the host.
///
/// # Safety
/// As [`crgetuid`].
#[unsafe(no_mangle)]
unsafe extern "C" fn crgetzoneid(c: *const Cred) -> c_int {
    // SAFETY: the caller's contract.
    unsafe { cred(c) }.jail_id()
}

/// Whether the calling process is in no jail.
fn in_host() -> bool {
    let c = abyss_current_cred();
    // SAFETY: a count is held on it until it is given back, here.
    unsafe {
        let host = cred(c).jail.is_none();
        abyss_cred_release(c);
        host
    }
}

// SAFETY: OpenZFS's `dsl_deleg.c`, linked into this module.
unsafe extern "C" {
    fn dsl_deleg_access(dataset: *const c_char, perm: *const c_char, cr: *const c_void) -> c_int;
}

/// Whether the calling process holds privilege `p`.
pub(crate) fn current_has(p: Priv) -> bool {
    let c = abyss_current_cred();
    // SAFETY: a count is held on it until it is given back, here.
    unsafe {
        let has = cred(c).priv_check(p).is_ok();
        abyss_cred_release(c);
        has
    }
}

/// Whether the calling process has the delegated permission `perm` (`zfs allow`) on dataset
/// `name` (`dsl_deleg_access`).
pub(crate) fn deleg_allows(name: &[u8], perm: &core::ffi::CStr) -> bool {
    let mut cname = name.to_vec();
    cname.push(0);
    let c = abyss_current_cred();
    // SAFETY: a C string, a permission name, and the credential, held until given back, here.
    unsafe {
        let ok = dsl_deleg_access(cname.as_ptr().cast(), perm.as_ptr(), c.cast()) == 0;
        abyss_cred_release(c);
        ok
    }
}

/// Whether the calling process's jail has the parameter `zfs.mount_snapshot`: its automounts of
/// the snapshots of `.zfs` may be of datasets that are not attached to it (`zfs_mount`).
pub(crate) fn jail_mounts_snapshots() -> bool {
    let c = abyss_current_cred();
    // SAFETY: a count is held on it until it is given back, here.
    unsafe {
        let allowed = cred(c)
            .jail
            .as_ref()
            .is_some_and(|j| j.zfs_mount_snapshot());
        abyss_cred_release(c);
        allowed
    }
}

#[unsafe(no_mangle)]
extern "C" fn spl_inglobalzone(_process: *const c_void) -> c_int {
    in_host().into()
}

/// Whether `dataset` is visible to the calling process's jail, and writable (`zone_dataset_visible`):
/// everything to the host; to a jail, what is attached to it and what is below that (writable),
/// and the parents of what is attached (read only).
///
/// # Safety
/// `dataset` is a C string, and `write` null or writable.
#[unsafe(no_mangle)]
unsafe extern "C" fn zone_dataset_visible(dataset: *const c_char, write: *mut c_int) -> c_int {
    // SAFETY: the caller's contract.
    let name = unsafe { core::ffi::CStr::from_ptr(dataset) }.to_bytes();
    if name.is_empty() {
        return 0;
    }
    let set = |w: bool| {
        if !write.is_null() {
            // SAFETY: the caller's contract.
            unsafe { write.write(w.into()) };
        }
    };
    let c = abyss_current_cred();
    // SAFETY: a count is held on it until it is given back, here.
    let jail = unsafe { cred(c).jail.clone() };
    // SAFETY: as above.
    unsafe { abyss_cred_release(c) };
    let Some(jail) = jail else {
        set(true);
        return 1;
    };
    let attached = jail.zone_datasets();
    // What is attached, or below it: a name, a child's `/`, or a snapshot's `@`.
    for d in &attached {
        if name.starts_with(d) && matches!(name.get(d.len()), None | Some(b'/' | b'@')) {
            set(true);
            return 1;
        }
    }
    // The parents of what is attached, with or without a trailing slash.
    let name = name.strip_suffix(b"/").unwrap_or(name);
    for d in &attached {
        if name.len() < d.len() && d.starts_with(name) && d[name.len()] == b'/' {
            set(false);
            return 1;
        }
    }
    0
}

/// `zone_dataset_attach` (`zfs jail`): `dataset` attached to the jail `jailid`, which `cred` may
/// ask by `PRIV_ZFS_JAIL`.
///
/// # Safety
/// `c` is a credential held by the caller, and `dataset` a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn zone_dataset_attach(
    c: *const Cred,
    dataset: *const c_char,
    jailid: c_int,
) -> c_int {
    // SAFETY: the caller's contract.
    let (c, name) = unsafe { (cred(c), core::ffi::CStr::from_ptr(dataset).to_bytes()) };
    if let Err(e) = c.priv_check(Priv::ZfsJail) {
        return e.get();
    }
    let Some(jail) = abyss_jail_find(jailid) else {
        return Errno::ENOENT.get();
    };
    jail.zone_attach(name).map_or_else(Errno::get, |()| 0)
}

/// `zone_dataset_detach`.
///
/// # Safety
/// As [`zone_dataset_attach`].
#[unsafe(no_mangle)]
unsafe extern "C" fn zone_dataset_detach(
    c: *const Cred,
    dataset: *const c_char,
    jailid: c_int,
) -> c_int {
    // SAFETY: the caller's contract.
    let (c, name) = unsafe { (cred(c), core::ffi::CStr::from_ptr(dataset).to_bytes()) };
    if let Err(e) = c.priv_check(Priv::ZfsJail) {
        return e.get();
    }
    let Some(jail) = abyss_jail_find(jailid) else {
        return Errno::ENOENT.get();
    };
    jail.zone_detach(name).map_or_else(Errno::get, |()| 0)
}

#[unsafe(no_mangle)]
extern "C" fn zone_get_hostid(_zone: *const c_void) -> u32 {
    u32::try_from(abyss_hostid()).unwrap_or(0)
}

/// # Safety
/// As [`crgetuid`].
unsafe fn check(c: *const Cred, privilege: Priv) -> c_int {
    // SAFETY: the caller's contract.
    match unsafe { cred(c) }.priv_check(privilege) {
        Ok(()) => 0,
        Err(e) => e.get(),
    }
}

/// # Safety
/// As [`crgetuid`], for this and the checks below.
#[unsafe(no_mangle)]
unsafe extern "C" fn secpolicy_zfs(c: *const Cred) -> c_int {
    // SAFETY: the caller's contract.
    unsafe { check(c, Priv::VfsMount) }
}

/// # Safety
/// As [`secpolicy_zfs`].
#[unsafe(no_mangle)]
unsafe extern "C" fn secpolicy_sys_config(c: *const Cred, _check_only: c_int) -> c_int {
    // SAFETY: the caller's contract.
    unsafe { check(c, Priv::ZfsPoolConfig) }
}

/// # Safety
/// As [`secpolicy_zfs`].
#[unsafe(no_mangle)]
unsafe extern "C" fn secpolicy_zinject(c: *const Cred) -> c_int {
    // SAFETY: the caller's contract.
    unsafe { check(c, Priv::ZfsInject) }
}

/// Keeping set-id bits is a matter for a mounted file system (docs/storage/zfs.md §8): refused.
#[unsafe(no_mangle)]
extern "C" fn secpolicy_vnode_setid_retain(
    _znode: *const c_void,
    _cred: *const Cred,
    _is_set_uid_root: c_int,
) -> c_int {
    Errno::EPERM.get()
}
