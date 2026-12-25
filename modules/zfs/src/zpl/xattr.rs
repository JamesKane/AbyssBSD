// SPDX-License-Identifier: BSD-2-Clause
//! Extended attributes (docs/storage/zfs.md §8.6): FreeBSD's `zfs_getextattr`,
//! `zfs_setextattr`, `zfs_deleteextattr` and `zfs_listextattr`, in both of ZFS's forms: packed
//! in the file's system attributes (`xattr=sa`: an nvlist of byte arrays, `z_xattr_cached`,
//! which the common C reads and writes, `zfs_sa_get_xattr` and `zfs_sa_set_xattr`), and as
//! files in a hidden attribute directory (`xattr=dir`, `zfs_get_xattrdir`). FreeBSD's
//! namespaces are names' prefixes: `freebsd:system:` for the system namespace, none for the
//! user namespace (`vfs.zfs.xattr_compat=1`, FreeBSD's default; the other form, `user.`, is
//! tried too, as FreeBSD's lookups do).
//!
//! FreeBSD takes the attribute lock (`z_xattr_lock`) as a reader to read and upgrades it to
//! fill the cache; here every call takes it as a writer.
//!
//! Behavior reference: FreeBSD 15.1's sys/contrib/openzfs/module/os/freebsd/zfs/zfs_vnops_os.c
//! (`zfs_check_attrname` to `zfs_listextattr`, `zfs_lookup`'s `LOOKUP_XATTR`) and zfs_dir.c
//! (`zfs_get_xattrdir`).

use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int, c_uint, c_void};
use core::ptr::null_mut;

use abi::errno::Errno;
use security::{Cred, Priv};

use super::sys::*;
use super::zfsvfs::errno;
use super::znode::zfs_zget;

/// `EXTATTR_NAMESPACE_USER` and `EXTATTR_NAMESPACE_SYSTEM`.
const NS_USER: u8 = 1;
const NS_SYSTEM: u8 = 2;
/// `EXTATTR_MAXNAMELEN`.
const EXTATTR_MAXNAMELEN: usize = 255;
/// `DXATTR_MAX_ENTRY_SIZE` and `DXATTR_MAX_SA_SIZE` (`zfs_sa.h`).
const DXATTR_MAX_ENTRY_SIZE: usize = 32768;
const DXATTR_MAX_SA_SIZE: usize = 65536;
/// `DATA_TYPE_BYTE_ARRAY` and `NV_ENCODE_XDR` (`nvpair.h`).
const DATA_TYPE_BYTE_ARRAY: c_int = 10;
const NV_ENCODE_XDR: c_int = 1;
/// `krw_t`'s writer.
const RW_WRITER: c_int = 0;
/// `DT_REG` and `DT_UNKNOWN`: the entry types an attribute directory's listing takes.
const DT_REG: u64 = 8;
const DT_UNKNOWN: u64 = 0;
/// `ACE_EXECUTE`.
const ACE_EXECUTE: u32 = 0x20;
/// `ZFS_XATTR`.
const PF_XATTR: u64 = 0x1;
/// `zfs_xattr_compat`: FreeBSD's default.
const XATTR_COMPAT: bool = true;
/// The prefixes no user-namespace name may start with (`ZFS_XA_NS_PREFIX_FORBIDDEN`).
const FORBIDDEN: &[&[u8]] = &[b"freebsd:", b"security.", b"system.", b"trusted.", b"user."];

fn forbidden(name: &[u8]) -> bool {
    FORBIDDEN.iter().any(|p| name.starts_with(p))
}

/// `zfs_check_attrname`.
fn check_attrname(name: &[u8]) -> Result<(), Errno> {
    if name.contains(&b'/') || forbidden(name) {
        return Err(Errno::EINVAL);
    }
    Ok(())
}

/// `zfs_create_attrname`: `name` with its namespace's prefix, as a C string of at most
/// `EXTATTR_MAXNAMELEN` bytes (`ENAMETOOLONG`).
fn attrname(ns: u8, name: &[u8], compat: bool) -> Result<Vec<u8>, Errno> {
    let prefix: &[u8] = match ns {
        NS_USER if compat => b"",
        NS_USER => b"user.",
        NS_SYSTEM => b"freebsd:system:",
        _ => return Err(Errno::EINVAL),
    };
    if prefix.len() + name.len() > EXTATTR_MAXNAMELEN {
        return Err(Errno::ENAMETOOLONG);
    }
    let mut out = Vec::with_capacity(prefix.len() + name.len() + 1);
    out.extend_from_slice(prefix);
    out.extend_from_slice(name);
    out.push(0);
    Ok(out)
}

/// The prefix alone, without its terminator.
fn prefix(ns: u8, compat: bool) -> Result<Vec<u8>, Errno> {
    let mut p = attrname(ns, b"", compat)?;
    p.pop();
    Ok(p)
}

fn as_cstr(v: &[u8]) -> &CStr {
    // A name made by `attrname`: one terminator, at its end, and none inside (the system
    // call's name is a C string).
    CStr::from_bytes_until_nul(v).unwrap_or(c"")
}

/// The attribute lock, as a writer, for a guard's life.
struct XattrLock(*mut Znode);

impl XattrLock {
    /// # Safety
    /// `zp` is a live znode, for the guard's life.
    unsafe fn take(zp: *mut Znode) -> Self {
        // SAFETY: the caller's contract; the lock is the znode's own, initialized with it.
        unsafe { rw_enter((&raw mut (*zp).z_xattr_lock).cast(), RW_WRITER) };
        Self(zp)
    }
}

impl Drop for XattrLock {
    fn drop(&mut self) {
        // SAFETY: taken by `take`, on a znode that is still live.
        unsafe { rw_exit((&raw mut (*self.0).z_xattr_lock).cast()) };
    }
}

/// What every call starts with: a FIFO has no attribute operations (FreeBSD's `zfs_fifoops`
/// leave them to `fifo_specops`); the `xattr` property must be on; `extattr_check_cred`
/// (the system namespace needs `PRIV_VFS_EXTATTR_SYSTEM`; the user namespace, the access
/// `want` to the file).
///
/// # Safety
/// `zp` is a live znode.
unsafe fn admit(zp: *mut Znode, cred: &Cred, ns: u8, want: u32) -> Result<(), Errno> {
    if rd!(zp, z_mode) & abi::stat::S_IFMT == abi::stat::S_IFIFO {
        return Err(Errno::EOPNOTSUPP);
    }
    let z = rd!(zp, z_zfsvfs);
    if rd!(z, z_flags) & ZSB_XATTR == 0 {
        return Err(Errno::EOPNOTSUPP);
    }
    match ns {
        NS_SYSTEM => cred.priv_check(Priv::VfsExtattrSystem),
        // SAFETY: the caller's contract.
        NS_USER => unsafe { super::acl::access(zp, cred, want) },
        _ => Err(Errno::EPERM),
    }
}

/// Whether the attributes in system attributes are read here (`z_use_sa && z_is_sa`).
fn sa_form(zp: *mut Znode) -> bool {
    let z = rd!(zp, z_zfsvfs);
    rd!(z, z_use_sa) != 0 && rd!(zp, z_is_sa) != 0
}

/// `zfs_ensure_xattr_cached`: `z_xattr_cached` read in, under the writer's lock.
///
/// # Safety
/// `zp` is live and entered, its attribute lock held as a writer.
unsafe fn cached(zp: *mut Znode) -> Result<*mut Nvlist, Errno> {
    if rd!(zp, z_xattr_cached).is_null() {
        // SAFETY: the caller's contract.
        let e = unsafe { zfs_sa_get_xattr(zp) };
        if e != 0 {
            return Err(errno(e));
        }
    }
    let nvl = rd!(zp, z_xattr_cached);
    if nvl.is_null() {
        return Err(Errno::EIO);
    }
    Ok(nvl)
}

/// The cache dropped after a failed change, as FreeBSD's does.
///
/// # Safety
/// As [`cached`]; `nvl` is the cache.
unsafe fn drop_cache(zp: *mut Znode, nvl: *mut Nvlist) {
    // SAFETY: the caller's contract.
    unsafe {
        (*zp).z_xattr_cached = null_mut();
        nvlist_free(nvl);
    }
}

/// `zfs_getextattr_sa`.
///
/// # Safety
/// As [`cached`].
unsafe fn get_sa(zp: *mut Znode, name: &[u8]) -> Result<Vec<u8>, Errno> {
    // SAFETY: the caller's contract.
    let nvl = unsafe { cached(zp) }?;
    let mut value: *mut u8 = null_mut();
    let mut size: c_uint = 0;
    // SAFETY: a live nvlist and a C string; two places for the answer.
    let e = unsafe {
        nvlist_lookup_byte_array(nvl, as_cstr(name).as_ptr(), &raw mut value, &raw mut size)
    };
    if e != 0 {
        return Err(errno(e));
    }
    if size == 0 || value.is_null() {
        return Ok(Vec::new());
    }
    // SAFETY: the nvlist's array of `size` bytes, read under the lock.
    Ok(unsafe { core::slice::from_raw_parts(value, size as usize) }.to_vec())
}

/// `zfs_setextattr_sa`.
///
/// # Safety
/// As [`cached`].
unsafe fn set_sa(zp: *mut Znode, name: &[u8], value: &[u8]) -> Result<(), Errno> {
    // SAFETY: the caller's contract.
    let nvl = unsafe { cached(zp) }?;
    if value.len() > DXATTR_MAX_ENTRY_SIZE {
        return Err(Errno::EFBIG);
    }
    let mut sa_size = 0usize;
    // SAFETY: a live nvlist; a place for its size.
    let e = unsafe { nvlist_size(nvl, &raw mut sa_size, NV_ENCODE_XDR) };
    if e != 0 {
        return Err(errno(e));
    }
    if sa_size > DXATTR_MAX_SA_SIZE {
        return Err(Errno::EFBIG);
    }
    let cname = as_cstr(name).as_ptr();
    let len = c_uint::try_from(value.len()).map_err(|_| Errno::EFBIG)?;
    // SAFETY: a live nvlist, a C string, and the caller's bytes, which the nvlist copies.
    let mut e = unsafe { nvlist_add_byte_array(nvl, cname, value.as_ptr(), len) };
    if e == 0 {
        // SAFETY: entered; the name and the value live across the call.
        e = unsafe { zfs_sa_set_xattr(zp, cname, value.as_ptr().cast(), value.len()) };
    }
    if e != 0 {
        // SAFETY: the caller's contract.
        unsafe { drop_cache(zp, nvl) };
        return Err(errno(e));
    }
    Ok(())
}

/// `zfs_deleteextattr_sa`.
///
/// # Safety
/// As [`cached`].
unsafe fn delete_sa(zp: *mut Znode, name: &[u8]) -> Result<(), Errno> {
    // SAFETY: the caller's contract.
    let nvl = unsafe { cached(zp) }?;
    let cname = as_cstr(name).as_ptr();
    // SAFETY: a live nvlist and a C string.
    let mut e = unsafe { nvlist_remove(nvl, cname, DATA_TYPE_BYTE_ARRAY) };
    if e == 0 {
        // SAFETY: entered; the name lives across the call.
        e = unsafe { zfs_sa_set_xattr(zp, cname, core::ptr::null(), 0) };
    }
    if e != 0 {
        // SAFETY: the caller's contract.
        unsafe { drop_cache(zp, nvl) };
        return Err(errno(e));
    }
    Ok(())
}

/// `zfs_listextattr_sa`: the names after `prefix`, in the nvlist's order, into `out`.
///
/// # Safety
/// As [`cached`].
unsafe fn list_sa(zp: *mut Znode, prefix: &[u8], out: &mut Vec<Vec<u8>>) -> Result<(), Errno> {
    // SAFETY: the caller's contract.
    let nvl = unsafe { cached(zp) }?;
    let mut nvp: *mut Nvpair = null_mut();
    loop {
        // SAFETY: a live nvlist, walked under the lock.
        nvp = unsafe { nvlist_next_nvpair(nvl, nvp) };
        if nvp.is_null() {
            return Ok(());
        }
        // SAFETY: a pair of the nvlist; its name is a C string.
        let name = unsafe { CStr::from_ptr(nvpair_name(nvp)) }.to_bytes();
        if prefix.is_empty() && forbidden(name) {
            continue;
        }
        if let Some(rest) = name.strip_prefix(prefix) {
            out.push(rest.to_vec());
        }
    }
}

/// `zfs_get_xattrdir` through `zfs_lookup`'s `LOOKUP_XATTR`: the file's attribute directory,
/// held, made if `create` asks and there is none; `ENOATTR` if there is none to find. The
/// caller may search it (`ACE_EXECUTE`).
///
/// # Safety
/// `zp` is live and entered, its vnode locked.
unsafe fn xattr_dir(zp: *mut Znode, cred: &Cred, create: bool) -> Result<*mut Znode, Errno> {
    let z = rd!(zp, z_zfsvfs);
    if rd!(z, z_flags) & ZSB_XATTR == 0 {
        return Err(Errno::EOPNOTSUPP);
    }
    if rd!(zp, z_pflags) & PF_XATTR != 0 {
        return Err(Errno::EINVAL);
    }
    let cr: *const Cred = cred;
    let mut xoid = 0u64;
    // SAFETY: the caller's contract; one 8-byte attribute into `xoid`.
    let e = unsafe {
        sa_lookup(
            rd!(zp, z_sa_hdl),
            *rd!(z, z_attr_table).add(ZPL_XATTR),
            (&raw mut xoid).cast(),
            8,
        )
    };
    if e != 0 && e != Errno::ENOENT as c_int {
        return Err(errno(e));
    }
    let xzp = if e == 0 && xoid != 0 {
        let mut xzp: *mut Znode = null_mut();
        // SAFETY: entered; a place for the held znode.
        let e = unsafe { zfs_zget(z, xoid, &raw mut xzp) };
        if e != 0 {
            return Err(errno(e));
        }
        xzp
    } else if !create {
        return Err(Errno::ENOATTR);
    } else if rd!(rd!(z, z_vfs), vfs_flag) & super::unlink::VFS_RDONLY != 0 {
        return Err(Errno::EROFS);
    } else {
        // `zfs_get_xattrdir`'s: searched and written by all, sticky, the file's owner and
        // group (`zfs_fuid_map_ids`).
        let mut va = super::dir::Vattr {
            va_mask: super::dir::AT_MODE | super::dir::AT_UID | super::dir::AT_GID,
            va_type: super::dir::VDIR,
            va_mode: abi::stat::S_IFDIR | abi::stat::S_ISVTX | 0o777,
            ..super::dir::Vattr::default()
        };
        // SAFETY: entered; places for the answers.
        unsafe {
            zfs_fuid_map_ids(
                zp,
                cr.cast_mut().cast(),
                &raw mut va.va_uid,
                &raw mut va.va_gid,
            )
        };
        // SAFETY: the caller's contract; the attribute lock is held as a writer.
        unsafe { super::dir::make_xattrdir(zp, &va, cr) }?
    };
    // SAFETY: held.
    if let Err(e) = unsafe { super::acl::zaccess(xzp, ACE_EXECUTE, 0, false, cr) } {
        // SAFETY: the reference taken above.
        unsafe { super::znode::zrele(xzp) };
        return Err(e);
    }
    Ok(xzp)
}

/// `.` in an attribute directory: FreeBSD's open of it is the directory's own (`EISDIR`, from
/// the open for a set or from `zfs_read`).
fn dot(name: &[u8]) -> Result<(), Errno> {
    if as_cstr(name).to_bytes() == b"." {
        return Err(Errno::EISDIR);
    }
    Ok(())
}

/// Whether changes can reach the pool: on one imported read-only, FreeBSD's would dirty a
/// transaction group that never syncs, and assert at its intent log's commit (`EROFS` here).
/// A writable pool's dataset mounted read-only takes them, as FreeBSD's does.
fn writable(zp: *mut Znode) -> Result<(), Errno> {
    let os = rd!(rd!(zp, z_zfsvfs), z_os);
    // SAFETY: the file system is entered, its objset and pool live.
    if unsafe { spa_writeable(dmu_objset_spa(os)) } == 0 {
        return Err(Errno::EROFS);
    }
    Ok(())
}

/// A znode held for a guard's life.
struct Held(*mut Znode);

impl Drop for Held {
    fn drop(&mut self) {
        // SAFETY: a reference the guard's maker took.
        unsafe { super::znode::zrele(self.0) };
    }
}

/// An attribute's file, and the reference that keeps it: none for the file itself.
struct Found(
    *mut Znode,
    #[allow(dead_code, reason = "held for its drop")] Option<Held>,
);

/// The file `name` in the attribute directory `xzp` of `zp`, or `ENOENT`. `..` is `zp`
/// itself, as on FreeBSD, whose lookup goes to the directory's parent: reading that attribute
/// reads the file's data, and setting it replaces them. The caller's vnode, locked, holds it: no
/// reference is taken, whose drop, if it were the last use, would lock the vnode again.
///
/// # Safety
/// `zp` and `xzp` are live and entered.
unsafe fn dir_file(zp: *mut Znode, xzp: *mut Znode, name: &[u8]) -> Result<Found, Errno> {
    let mut oid = 0u64;
    if as_cstr(name).to_bytes() == b".." {
        if rd!(zp, z_unlinked) != 0 {
            return Err(Errno::ENOENT);
        }
        return Ok(Found(zp, None));
    }
    // SAFETY: the caller's contract; a C string and a place for the answer.
    let e = unsafe { zfs_abyss_dirlook(xzp, as_cstr(name).as_ptr(), &raw mut oid) };
    if e != 0 {
        return Err(errno(e));
    }
    let mut zp: *mut Znode = null_mut();
    // SAFETY: entered; a place for the held znode.
    let e = unsafe { zfs_zget(rd!(xzp, z_zfsvfs), oid, &raw mut zp) };
    if e != 0 {
        return Err(errno(e));
    }
    Ok(Found(zp, Some(Held(zp))))
}

/// `zfs_getextattr_dir`: the attribute's file opened for reading (`vn_open_cred`, `FREAD`),
/// its whole contents.
///
/// # Safety
/// As [`xattr_dir`].
unsafe fn get_dir(zp: *mut Znode, cred: &Cred, name: &[u8]) -> Result<Vec<u8>, Errno> {
    // SAFETY: the caller's contract.
    let xdir = Held(unsafe { xattr_dir(zp, cred, false) }?);
    dot(name)?;
    // SAFETY: held.
    let f = unsafe { dir_file(zp, xdir.0, name) }?;
    // SAFETY: held; `vn_open_cred`'s access check, which an attribute's file answers itself.
    unsafe { super::acl::access(f.0, cred, vfs::ops::VREAD) }?;
    // The size is the pool's: a buffer that cannot be had is `ENOMEM`, not an abort.
    let size = usize::try_from(rd!(f.0, z_size)).map_err(|_| Errno::EFBIG)?;
    let mut buf = Vec::new();
    buf.try_reserve_exact(size).map_err(|_| Errno::ENOMEM)?;
    buf.resize(size, 0);
    let cr: *const Cred = cred;
    // SAFETY: held; the buffer lives across the call.
    let left = unsafe {
        super::znode::kernel_io(
            f.0,
            buf.as_mut_ptr(),
            size,
            0,
            UIO_READ,
            0,
            cr.cast_mut().cast(),
        )
    }?;
    buf.truncate(size - left.min(size));
    Ok(buf)
}

/// `zfs_setextattr_dir`: the attribute directory made if need be, the attribute's file opened
/// for writing and made if need be (`O_WRONLY | O_CREAT`, mode 0600), emptied, then written.
/// FreeBSD does not look at the write's error; neither does this.
///
/// # Safety
/// As [`xattr_dir`].
unsafe fn set_dir(zp: *mut Znode, cred: &Cred, name: &[u8], value: &[u8]) -> Result<(), Errno> {
    // SAFETY: the caller's contract.
    let xdir = Held(unsafe { xattr_dir(zp, cred, true) }?);
    dot(name)?;
    // SAFETY: held.
    let f = match unsafe { dir_file(zp, xdir.0, name) } {
        Ok(f) => {
            if rd!(f.0, z_mode) & abi::stat::S_IFMT == abi::stat::S_IFDIR {
                return Err(Errno::EISDIR);
            }
            // SAFETY: held; `vn_open_cred`'s check.
            unsafe { super::acl::access(f.0, cred, vfs::ops::VWRITE) }?;
            f
        }
        Err(Errno::ENOENT) => {
            // `vn_open_cred`'s `VOP_CREATE`: a regular file, mode 0600.
            let mut va = super::dir::Vattr {
                va_mask: super::dir::AT_TYPE | super::dir::AT_MODE,
                va_type: super::dir::VREG,
                va_mode: 0o600,
                ..super::dir::Vattr::default()
            };
            // SAFETY: held, entered; the attribute lock, held as a writer, is what keeps the
            // directory's other callers out (nothing else names it).
            let made = unsafe {
                super::dir::create(
                    xdir.0,
                    as_cstr(name),
                    &mut va,
                    None,
                    cred,
                    null_mut(),
                    null_mut(),
                )
            }?;
            Found(made, Some(Held(made)))
        }
        Err(e) => return Err(e),
    };
    let empty = vfs::SetAttr {
        size: Some(0),
        ..vfs::SetAttr::default()
    };
    // SAFETY: held; as above for its lock.
    unsafe { super::setattr::vop(f.0, &empty, cred) }?;
    let cr: *const Cred = cred;
    // SAFETY: held; the value lives across the call.
    let _ = unsafe {
        super::znode::kernel_io(
            f.0,
            value.as_ptr().cast_mut(),
            value.len(),
            0,
            UIO_WRITE,
            0,
            cr.cast_mut().cast(),
        )
    };
    Ok(())
}

/// `zfs_deleteextattr_dir`: the attribute's file removed from the attribute directory
/// (`VOP_REMOVE`).
///
/// # Safety
/// As [`xattr_dir`].
unsafe fn delete_dir(zp: *mut Znode, cred: &Cred, name: &[u8]) -> Result<(), Errno> {
    // SAFETY: the caller's contract.
    let xdir = Held(unsafe { xattr_dir(zp, cred, false) }?);
    // `vfs_lookup`'s answer to a delete of either.
    if matches!(as_cstr(name).to_bytes(), b"." | b"..") {
        return Err(Errno::EINVAL);
    }
    // SAFETY: held.
    let f = unsafe { dir_file(zp, xdir.0, name) }?;
    // SAFETY: both held, entered; as in [`set_dir`] for their locks.
    unsafe { super::unlink::remove(xdir.0, f.0, as_cstr(name), cred) }
}

/// What [`list_dir`]'s walk keeps.
struct Walk<'a> {
    prefix: &'a [u8],
    out: &'a mut Vec<Vec<u8>>,
}

unsafe extern "C" fn walk_one(arg: *mut c_void, name: *const c_char, value: u64) {
    // SAFETY: `list_dir`'s walk, for this call only; the name is the cursor's, a string.
    let (w, name) = unsafe {
        (
            &mut *arg.cast::<Walk<'_>>(),
            CStr::from_ptr(name).to_bytes(),
        )
    };
    // `ZFS_DIRENT_TYPE`: a regular file, or no type (an attribute Solaris made).
    let kind = value >> 60;
    if kind != DT_REG && kind != DT_UNKNOWN {
        return;
    }
    if w.prefix.is_empty() && forbidden(name) {
        return;
    }
    if let Some(rest) = name.strip_prefix(w.prefix) {
        w.out.push(rest.to_vec());
    }
}

/// `zfs_listextattr_dir`: the attribute directory's files after `prefix`, in its order; none
/// without one.
///
/// # Safety
/// As [`xattr_dir`].
unsafe fn list_dir(
    zp: *mut Znode,
    cred: &Cred,
    prefix: &[u8],
    out: &mut Vec<Vec<u8>>,
) -> Result<(), Errno> {
    // SAFETY: the caller's contract.
    let xdir = match unsafe { xattr_dir(zp, cred, false) } {
        Ok(x) => Held(x),
        Err(Errno::ENOATTR) => return Ok(()),
        Err(e) => return Err(e),
    };
    let z = rd!(zp, z_zfsvfs);
    let mut w = Walk { prefix, out };
    // SAFETY: held, entered; the walk's state lives across the call.
    let e = unsafe {
        zfs_abyss_zap_each(
            rd!(z, z_os),
            rd!(xdir.0, z_id),
            walk_one,
            (&raw mut w).cast(),
            1,
        )
    };
    // The cursor's end.
    if e != 0 && e != Errno::ENOENT as c_int {
        return Err(errno(e));
    }
    Ok(())
}

/// `zfs_getextattr`: the attribute `name` of namespace `ns`, or `ENOATTR`; a user attribute is
/// looked for under the other name form too.
///
/// # Safety
/// `zp` is a live znode held by the caller's vnode.
pub(crate) unsafe fn get(
    zp: *mut Znode,
    cred: &Cred,
    ns: u8,
    name: &[u8],
) -> Result<Vec<u8>, Errno> {
    // SAFETY: the caller's contract.
    unsafe { admit(zp, cred, ns, vfs::ops::VREAD) }?;
    check_attrname(name)?;
    // SAFETY: the caller's contract.
    let _in = unsafe { super::dir::enter_verify(zp) }?;
    // SAFETY: as above.
    let _lock = unsafe { XattrLock::take(zp) };
    let one = |compat| -> Result<Vec<u8>, Errno> {
        let full = attrname(ns, name, compat)?;
        let mut r = Err(Errno::ENOENT);
        if sa_form(zp) {
            // SAFETY: entered and locked.
            r = unsafe { get_sa(zp, &full) };
        }
        if r == Err(Errno::ENOENT) {
            // SAFETY: entered and locked.
            r = unsafe { get_dir(zp, cred, &full) };
        }
        r
    };
    let mut r = one(XATTR_COMPAT);
    if matches!(r, Err(Errno::ENOENT | Errno::ENOATTR)) && ns == NS_USER {
        r = one(!XATTR_COMPAT);
    }
    r.map_err(|e| {
        if e == Errno::ENOENT {
            Errno::ENOATTR
        } else {
            e
        }
    })
}

/// `zfs_deleteextattr_impl`.
///
/// # Safety
/// As [`get`], entered and locked.
unsafe fn delete_one(
    zp: *mut Znode,
    cred: &Cred,
    ns: u8,
    name: &[u8],
    compat: bool,
) -> Result<(), Errno> {
    let full = attrname(ns, name, compat)?;
    let mut r = Err(Errno::ENOENT);
    if sa_form(zp) {
        // SAFETY: the caller's contract.
        r = unsafe { delete_sa(zp, &full) };
    }
    if r == Err(Errno::ENOENT) {
        // SAFETY: the caller's contract.
        r = unsafe { delete_dir(zp, cred, &full) };
    }
    r
}

/// `zfs_deleteextattr`: the attribute `name` removed, or `ENOATTR`.
///
/// # Safety
/// As [`get`], the vnode locked for writing.
pub(crate) unsafe fn delete(zp: *mut Znode, cred: &Cred, ns: u8, name: &[u8]) -> Result<(), Errno> {
    // SAFETY: the caller's contract.
    unsafe { admit(zp, cred, ns, vfs::ops::VWRITE) }?;
    check_attrname(name)?;
    // SAFETY: the caller's contract.
    let _in = unsafe { super::dir::enter_verify(zp) }?;
    writable(zp)?;
    // SAFETY: as above.
    let _lock = unsafe { XattrLock::take(zp) };
    // SAFETY: entered and locked.
    let mut r = unsafe { delete_one(zp, cred, ns, name, XATTR_COMPAT) };
    if matches!(r, Err(Errno::ENOENT | Errno::ENOATTR)) && ns == NS_USER {
        // SAFETY: as above.
        r = unsafe { delete_one(zp, cred, ns, name, !XATTR_COMPAT) };
    }
    r.map_err(|e| {
        if e == Errno::ENOENT {
            Errno::ENOATTR
        } else {
            e
        }
    })
}

/// `zfs_setextattr`: the attribute `name` set to `value`: in the system attributes where the
/// file keeps them and `xattr=sa` (then any copy in the directory goes), else in the attribute
/// directory (then any copy in the system attributes goes); a user attribute's other name
/// form goes too.
///
/// # Safety
/// As [`delete`].
pub(crate) unsafe fn set(
    zp: *mut Znode,
    cred: &Cred,
    ns: u8,
    name: &[u8],
    value: &[u8],
) -> Result<(), Errno> {
    // SAFETY: the caller's contract.
    unsafe { admit(zp, cred, ns, vfs::ops::VWRITE) }?;
    check_attrname(name)?;
    // SAFETY: the caller's contract.
    let _in = unsafe { super::dir::enter_verify(zp) }?;
    writable(zp)?;
    // SAFETY: as above.
    let _lock = unsafe { XattrLock::take(zp) };
    let full = attrname(ns, name, XATTR_COMPAT)?;
    let z = rd!(zp, z_zfsvfs);
    let mut r = Err(Errno::ENOENT);
    if sa_form(zp) && rd!(z, z_xattr_sa) != 0 {
        // SAFETY: entered and locked.
        r = unsafe { set_sa(zp, &full, value) };
        if r.is_ok() {
            // SAFETY: as above.
            let _ = unsafe { delete_dir(zp, cred, &full) };
        }
    }
    if r.is_err() {
        // SAFETY: as above.
        r = unsafe { set_dir(zp, cred, &full, value) };
        if r.is_ok() && rd!(zp, z_is_sa) != 0 {
            // SAFETY: as above.
            let _ = unsafe { delete_sa(zp, &full) };
        }
    }
    if r.is_ok() && ns == NS_USER {
        // SAFETY: as above.
        let _ = unsafe { delete_one(zp, cred, ns, name, !XATTR_COMPAT) };
    }
    r
}

/// `zfs_listextattr`: the names of namespace `ns`, the system attributes' first, then the
/// attribute directory's; a user namespace's in both name forms.
///
/// # Safety
/// As [`get`].
pub(crate) unsafe fn list(zp: *mut Znode, cred: &Cred, ns: u8) -> Result<Vec<Vec<u8>>, Errno> {
    // SAFETY: the caller's contract.
    unsafe { admit(zp, cred, ns, vfs::ops::VREAD) }?;
    // SAFETY: the caller's contract.
    let _in = unsafe { super::dir::enter_verify(zp) }?;
    // SAFETY: as above.
    let _lock = unsafe { XattrLock::take(zp) };
    let mut out = Vec::new();
    let mut one = |compat| -> Result<(), Errno> {
        let p = prefix(ns, compat)?;
        if sa_form(zp) {
            // SAFETY: entered and locked.
            unsafe { list_sa(zp, &p, &mut out) }?;
        }
        // SAFETY: entered and locked.
        unsafe { list_dir(zp, cred, &p, &mut out) }
    };
    one(XATTR_COMPAT)?;
    if ns == NS_USER {
        one(!XATTR_COMPAT)?;
    }
    Ok(out)
}
