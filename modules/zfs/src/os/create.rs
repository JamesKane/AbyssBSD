// SPDX-License-Identifier: BSD-2-Clause
//! A new file system's first objects (`zfs_create_fs`, which `zpool create` and `zfs create`
//! run): the master node, the attribute registry, the delete queue, the root directory and the
//! directory of shares. FreeBSD must be able to mount what this writes, so every attribute it
//! writes is written here.
//!
//! FreeBSD builds these with a `znode_t` and a `zfsvfs_t` made for the purpose; nothing portable
//! keeps either, so here the two directories are written straight from what they hold. Their
//! access control lists are the ones a mode alone gives (`zfs_acl_chmod` of an empty list), in
//! the form the file system's version stores.
//!
//! Behavior reference: sys/contrib/openzfs/module/os/freebsd/zfs/zfs_znode_os.c
//! (`zfs_create_fs`, `zfs_mknode`, `zfs_create_share_dir`), zfs_acl.c (`zfs_acl_ids_create`,
//! `zfs_acl_chmod`, `zfs_mode_compute`, `zfs_aclset_common`), and
//! sys/contrib/openzfs/module/os/freebsd/spl/acl_common.c (`acl_trivial_access_masks`).

use core::ffi::{CStr, c_char, c_int, c_void};
use core::mem::MaybeUninit;
use core::ptr::{null, null_mut};

use abi::time::Timespec;

macro_rules! opaque {
    ($($name:ident)*) => {
        $(
            #[repr(C)]
            pub(super) struct $name {
                _opaque: [u8; 0],
            }
        )*
    };
}

opaque!(Objset Tx Spa Nvlist Nvpair DmuBuf SaHandle);

/// `sa_bulk_attr_t`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Bulk {
    data: *const c_void,
    locator: Option<Locator>,
    length: u16,
    attr: u16,
    addr: *mut c_void,
    buftype: u16,
    size: u16,
}

type Locator = unsafe extern "C" fn(*mut *const c_void, *mut u32, u32, c_int, *mut c_void);

// SAFETY: the portable C and the porting layer define these with these signatures; nothing
// checks the declarations against theirs. os_layer.c asserts the layouts and constants.
unsafe extern "C" {
    static zfs_attr_table: u8;

    fn zap_create_claim(
        os: *mut Objset,
        obj: u64,
        ot: c_int,
        bot: c_int,
        blen: c_int,
        tx: *mut Tx,
    ) -> c_int;
    fn zap_create(os: *mut Objset, ot: c_int, bot: c_int, blen: c_int, tx: *mut Tx) -> u64;
    fn zap_create_norm_dnsize(
        os: *mut Objset,
        norm: c_int,
        ot: c_int,
        bot: c_int,
        blen: c_int,
        dnodesize: c_int,
        tx: *mut Tx,
    ) -> u64;
    fn zap_add(
        os: *mut Objset,
        obj: u64,
        name: *const c_char,
        integer_size: c_int,
        integers: u64,
        value: *const c_void,
        tx: *mut Tx,
    ) -> c_int;
    fn zap_update(
        os: *mut Objset,
        obj: u64,
        name: *const c_char,
        integer_size: c_int,
        integers: u64,
        value: *const c_void,
        tx: *mut Tx,
    ) -> c_int;
    fn sa_setup(
        os: *mut Objset,
        sa_obj: u64,
        registry: *const u8,
        count: c_int,
        table: *mut *mut u16,
    ) -> c_int;
    fn sa_buf_hold(os: *mut Objset, obj: u64, tag: *const c_void, db: *mut *mut DmuBuf) -> c_int;
    fn sa_handle_get_from_db(
        os: *mut Objset,
        db: *mut DmuBuf,
        user: *mut c_void,
        share: c_int,
        handle: *mut *mut SaHandle,
    ) -> c_int;
    fn sa_replace_all_by_template(
        handle: *mut SaHandle,
        attrs: *mut Bulk,
        count: c_int,
        tx: *mut Tx,
    ) -> c_int;
    fn sa_handle_destroy(handle: *mut SaHandle);
    fn dmu_tx_get_txg(tx: *mut Tx) -> u64;
    fn dmu_objset_dnodesize(os: *mut Objset) -> u64;
    fn dmu_objset_projectquota_enabled(os: *mut Objset) -> c_int;
    fn dmu_objset_spa(os: *mut Objset) -> *mut Spa;
    fn spa_version(spa: *mut Spa) -> u64;
    fn zfs_zpl_version_map(spa_version: c_int) -> c_int;
    fn nvlist_next_nvpair(list: *mut Nvlist, pair: *mut Nvpair) -> *mut Nvpair;
    fn nvpair_name(pair: *mut Nvpair) -> *const c_char;
    fn fnvpair_value_uint64(pair: *mut Nvpair) -> u64;
    fn gethrestime(now: *mut Timespec);
    fn zfs_kcred() -> *const c_void;
    fn crgetuid(cred: *const c_void) -> u32;
    fn crgetgid(cred: *const c_void) -> u32;
}

// Object types (`dmu_object_type_t`).
const OT_NONE: c_int = 0;
const OT_ZNODE: c_int = 17;
const OT_DIRECTORY: c_int = 20;
const OT_MASTER_NODE: c_int = 21;
const OT_UNLINKED_SET: c_int = 22;
const OT_SA: c_int = 44;
const OT_SA_MASTER_NODE: c_int = 45;

/// The master node's object number.
const MASTER_NODE: u64 = 1;

// The system attributes (`zpl_attr_t`).
const ATIME: usize = 0;
const MTIME: usize = 1;
const CTIME: usize = 2;
const CRTIME: usize = 3;
const GEN: usize = 4;
const MODE: usize = 5;
const SIZE: usize = 6;
const PARENT: usize = 7;
const LINKS: usize = 8;
const XATTR: usize = 9;
const RDEV: usize = 10;
const FLAGS: usize = 11;
const UID: usize = 12;
const GID: usize = 13;
const PAD: usize = 14;
const ZNODE_ACL: usize = 15;
const DACL_COUNT: usize = 16;
const DACL_ACES: usize = 19;
const PROJID: usize = 21;
const ATTRIBUTES: usize = 22;

// A file system's versions, and the pool versions they need.
const ZPL_VERSION_FUID: u64 = 3;
const ZPL_VERSION_SA: u64 = 5;
const SPA_VERSION_FUID: u64 = 9;
const SPA_VERSION_SA: u64 = 24;

// The flags of a file (`z_pflags`).
const ACL_TRIVIAL: u64 = 0x4;
const ACL_AUTO_INHERIT: u64 = 0x40;
const NO_EXECS_DENIED: u64 = 0x100;
const ARCHIVE: u64 = 0x0000_0008_0000_0000;
const AV_MODIFIED: u64 = 0x0000_0400_0000_0000;
const PROJID_FLAG: u64 = 0x0000_8000_0000_0000;

const DIRECTORY: u64 = 0o040_000;
/// `ZFS_OLD_ZNODE_PHYS_SIZE`.
const OLD_ZNODE_SIZE: c_int = 0x108;
/// `DNODE_MIN_SIZE`, and what of a dnode is not bonus (`DN_BONUS_SIZE`).
const DNODE_MIN_SIZE: c_int = 512;
const DNODE_NOT_BONUS: c_int = 192;
const SA_HDL_SHARED: c_int = 0;

// Access control entries (`sys/acl.h`).
const ALLOW: u16 = 0;
const DENY: u16 = 1;
const OWNER: u16 = 0x1000;
/// `OWNING_GROUP`: `ACE_GROUP | ACE_IDENTIFIER_GROUP`.
const OWNING_GROUP: u16 = 0x2040;
const EVERYONE: u16 = 0x4000;
const READ_DATA: u32 = 0x1;
const WRITE_DATA: u32 = 0x2;
const APPEND_DATA: u32 = 0x4;
const EXECUTE: u32 = 0x20;
/// Read the attributes, named attributes and list, and synchronize: what everyone may.
const ALWAYS: u32 = 0x0012_0088;
/// What the owner may besides: write the attributes, named attributes, list and owner.
const ALWAYS_OWNER: u32 = ALWAYS | 0x000c_0110;

/// Six entries of the longest form, the old one.
const ACL_BYTES: usize = 6 * 12;

/// An access control list in the form it is stored in.
struct Acl {
    bytes: [u8; ACL_BYTES],
    len: usize,
    count: u64,
}

/// The entries a mode gives, in order, each its mask, type and whom it names.
fn entries(mode: u64) -> [(u32, u16, u16); 6] {
    let data = |shift: u32| {
        let bits = mode >> shift;
        let mut mask = 0;
        if bits & 4 != 0 {
            mask |= READ_DATA;
        }
        if bits & 2 != 0 {
            mask |= WRITE_DATA | APPEND_DATA;
        }
        if bits & 1 != 0 {
            mask |= EXECUTE;
        }
        mask
    };
    let (user, group, other) = (data(6), data(3), data(0));
    [
        // Allowed to the owner before the group is denied what everyone has.
        (user & other & !group, ALLOW, OWNER),
        // Denied to the owner what only others have, and to the group likewise.
        ((group | other) & !user, DENY, OWNER),
        (other & !group, DENY, OWNING_GROUP),
        (user | ALWAYS_OWNER, ALLOW, OWNER),
        (group | ALWAYS, ALLOW, OWNING_GROUP),
        (other | ALWAYS, ALLOW, EVERYONE),
    ]
}

/// The list of `mode`: in the form with file identifiers (`zfs_ace_hdr_t`, which names nobody
/// for the owner, the group and everyone), or the one before it (`ace_t`, whose name is zero
/// for them).
fn acl(mode: u64, fuids: bool) -> Acl {
    let mut acl = Acl {
        bytes: [0; ACL_BYTES],
        len: 0,
        count: 0,
    };
    for (at, (mask, kind, whom)) in entries(mode).into_iter().enumerate() {
        // The first three are left out when they say nothing.
        if at < 3 && mask == 0 {
            continue;
        }
        let mut entry = [0u8; 12];
        let size = if fuids {
            entry[0..2].copy_from_slice(&kind.to_ne_bytes());
            entry[2..4].copy_from_slice(&whom.to_ne_bytes());
            entry[4..8].copy_from_slice(&mask.to_ne_bytes());
            8
        } else {
            entry[4..8].copy_from_slice(&mask.to_ne_bytes());
            entry[8..10].copy_from_slice(&whom.to_ne_bytes());
            entry[10..12].copy_from_slice(&kind.to_ne_bytes());
            12
        };
        acl.bytes[acl.len..acl.len + size].copy_from_slice(&entry[..size]);
        acl.len += size;
        acl.count += 1;
    }
    acl
}

/// Hands the attribute layer the list's bytes (`zfs_acl_data_locator`): there is one piece.
///
/// # Safety
/// `data` and `len` are writable, and `acl` is the [`Acl`] the attribute was added with.
unsafe extern "C" fn locate(
    data: *mut *const c_void,
    len: *mut u32,
    _total: u32,
    _start: c_int,
    acl: *mut c_void,
) {
    // SAFETY: the caller's contract.
    unsafe {
        let acl = &*acl.cast::<Acl>();
        data.write(acl.bytes.as_ptr().cast());
        len.write(u32::try_from(acl.len).unwrap_or(0));
    }
}

/// The attributes of an object being written, in order. It holds their values' addresses, so
/// it lives no longer than they do.
struct Template<'a> {
    /// The number of each attribute in this pool (`z_attr_table`).
    table: *const u16,
    attrs: [Bulk; ATTRIBUTES],
    count: usize,
    values: core::marker::PhantomData<&'a ()>,
}

impl<'a> Template<'a> {
    /// # Safety
    /// `table` is the pool's table of attribute numbers, one for each attribute.
    unsafe fn new(table: *const u16) -> Self {
        let none = Bulk {
            data: null(),
            locator: None,
            length: 0,
            attr: 0,
            addr: null_mut(),
            buftype: 0,
            size: 0,
        };
        Self {
            table,
            attrs: [none; ATTRIBUTES],
            count: 0,
            values: core::marker::PhantomData,
        }
    }

    fn number(&self, attr: usize) -> u16 {
        assert!(attr < ATTRIBUTES);
        // SAFETY: the table has an entry for every attribute (`new`'s contract).
        unsafe { self.table.add(attr).read() }
    }

    /// Adds an attribute whose value is `value`, of the registered length.
    fn add<T>(&mut self, attr: usize, value: &'a T) {
        let number = self.number(attr);
        self.attrs[self.count] = Bulk {
            data: core::ptr::from_ref(value).cast(),
            locator: None,
            length: u16::try_from(size_of::<T>()).unwrap_or(0),
            attr: number,
            ..self.attrs[self.count]
        };
        self.count += 1;
    }

    fn add_list(&mut self, attr: usize, acl: &'a Acl) {
        let number = self.number(attr);
        self.attrs[self.count] = Bulk {
            data: core::ptr::from_ref(acl).cast(),
            locator: Some(locate),
            length: u16::try_from(acl.len).unwrap_or(0),
            attr: number,
            ..self.attrs[self.count]
        };
        self.count += 1;
    }
}

/// `zfs_acl_phys_t`, the list inside an old znode.
#[repr(C)]
struct OldAcl {
    external: u64,
    size: u32,
    version: u16,
    count: u16,
    entries: [u8; ACL_BYTES],
}

/// The new file system, as `zfs_mknode` sees it through `zfsvfs_t`.
struct FileSystem {
    os: *mut Objset,
    tx: *mut Tx,
    version: u64,
    norm: c_int,
    table: *mut u16,
    fuids: bool,
    sa: bool,
}

/// What the C's `VERIFY0` does: these writes are into an object set with nothing to read.
fn verify(error: c_int, what: &str) {
    assert!(error == 0, "zfs: creating a file system: {what}: {error}");
}

impl FileSystem {
    /// # Safety
    /// `name` is a string, in a transaction that may write `obj`.
    unsafe fn set(&self, obj: u64, name: *const c_char, value: u64) {
        // SAFETY: the caller's contract; the value is read before the call returns.
        let error =
            unsafe { zap_update(self.os, obj, name, 8, 1, (&raw const value).cast(), self.tx) };
        verify(error, "zap_update");
    }

    /// # Safety
    /// As [`Self::set`].
    unsafe fn add(&self, name: &CStr, value: u64) {
        // SAFETY: the caller's contract.
        let error = unsafe {
            zap_add(
                self.os,
                MASTER_NODE,
                name.as_ptr(),
                8,
                1,
                (&raw const value).cast(),
                self.tx,
            )
        };
        verify(error, "zap_add");
    }

    /// Writes an empty directory that is its own parent, as the root and the shares' are
    /// (`zfs_mknode` with `IS_ROOT_NODE`), and returns its object number.
    ///
    /// # Safety
    /// The file system's object set and transaction are live.
    unsafe fn directory(&self, mode: u64, uid: u32, gid: u32) -> u64 {
        // SAFETY: the object set and transaction are live throughout; every attribute's value
        // is a local that lives until the template has been written.
        unsafe {
            let dnodesize = match c_int::try_from(dmu_objset_dnodesize(self.os)) {
                Ok(0) | Err(_) => DNODE_MIN_SIZE,
                Ok(n) => n,
            };
            let (kind, bonus) = if self.sa {
                (OT_SA, dnodesize - DNODE_NOT_BONUS)
            } else {
                (OT_ZNODE, OLD_ZNODE_SIZE)
            };
            let obj = zap_create_norm_dnsize(
                self.os,
                self.norm,
                OT_DIRECTORY,
                kind,
                bonus,
                dnodesize,
                self.tx,
            );
            let mut db = null_mut();
            verify(
                sa_buf_hold(self.os, obj, null(), &raw mut db),
                "sa_buf_hold",
            );

            let mut now = MaybeUninit::<Timespec>::uninit();
            gethrestime(now.as_mut_ptr());
            let now = now.assume_init();
            let time = [now.tv_sec.cast_unsigned(), now.tv_nsec.cast_unsigned()];

            let generation = dmu_tx_get_txg(self.tx);
            let mode = DIRECTORY | mode;
            let size = 2u64;
            let links = 2u64;
            let parent = obj;
            let uid = u64::from(uid);
            let gid = u64::from(gid);
            let projid = 0u64;
            let zero = 0u64;
            let pad = [0u64; 4];
            let projects = kind != OT_ZNODE && dmu_objset_projectquota_enabled(self.os) != 0;
            let mut flags = ACL_TRIVIAL | ACL_AUTO_INHERIT;
            if self.fuids {
                flags |= ARCHIVE | AV_MODIFIED;
            }
            if projects {
                flags |= PROJID_FLAG;
            }
            // Nothing denies execution: everyone the mode gives it to is everyone.
            if mode & 0o111 == 0o111 {
                flags |= NO_EXECS_DENIED;
            }
            let acl = acl(mode, self.version >= ZPL_VERSION_FUID);
            let count = acl.count;
            let old_acl = OldAcl {
                external: 0,
                // The old form's two fields are the other way round.
                size: u32::try_from(if self.version >= ZPL_VERSION_FUID {
                    acl.len as u64
                } else {
                    count
                })
                .unwrap_or(0),
                version: u16::from(self.version >= ZPL_VERSION_FUID),
                count: u16::try_from(if self.version >= ZPL_VERSION_FUID {
                    count
                } else {
                    acl.len as u64
                })
                .unwrap_or(0),
                entries: acl.bytes,
            };

            let mut handle = null_mut();
            verify(
                sa_handle_get_from_db(self.os, db, null_mut(), SA_HDL_SHARED, &raw mut handle),
                "sa_handle_get_from_db",
            );

            // The order an old znode's fields are laid out in is the order they are added in.
            let mut t = Template::new(self.table);
            if kind == OT_ZNODE {
                t.add(ATIME, &time);
                t.add(MTIME, &time);
                t.add(CTIME, &time);
                t.add(CRTIME, &time);
                t.add(GEN, &generation);
                t.add(MODE, &mode);
                t.add(SIZE, &size);
                t.add(PARENT, &parent);
                t.add(LINKS, &links);
                t.add(XATTR, &zero);
                t.add(RDEV, &zero);
                t.add(FLAGS, &flags);
                t.add(UID, &uid);
                t.add(GID, &gid);
                t.add(PAD, &pad);
                t.add(ZNODE_ACL, &old_acl);
            } else {
                t.add(MODE, &mode);
                t.add(SIZE, &size);
                t.add(GEN, &generation);
                t.add(UID, &uid);
                t.add(GID, &gid);
                t.add(PARENT, &parent);
                t.add(FLAGS, &flags);
                t.add(ATIME, &time);
                t.add(MTIME, &time);
                t.add(CTIME, &time);
                t.add(CRTIME, &time);
                // `zpl_get_file_info` reads the project by its offset, so the links and it
                // come before the list, whose length varies.
                t.add(LINKS, &links);
                if projects {
                    t.add(PROJID, &projid);
                }
                t.add(DACL_COUNT, &count);
                t.add_list(DACL_ACES, &acl);
            }
            verify(
                sa_replace_all_by_template(
                    handle,
                    t.attrs.as_mut_ptr(),
                    c_int::try_from(t.count).unwrap_or(0),
                    self.tx,
                ),
                "sa_replace_all_by_template",
            );
            sa_handle_destroy(handle);
            obj
        }
    }
}

/// # Safety
/// An empty object set of type ZFS, the creating credential, the properties the portable code
/// chose (all numbers), and the transaction that creates it.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_create_fs(
    os: *mut Objset,
    cr: *const c_void,
    props: *mut Nvlist,
    tx: *mut Tx,
) {
    // SAFETY: the caller's contract, for every call below.
    unsafe {
        verify(
            zap_create_claim(os, MASTER_NODE, OT_MASTER_NODE, OT_NONE, 0, tx),
            "the master node",
        );
        let pool = spa_version(dmu_objset_spa(os));
        let newest = zfs_zpl_version_map(c_int::try_from(pool).unwrap_or(c_int::MAX));
        let mut fs = FileSystem {
            os,
            tx,
            version: u64::from(newest.cast_unsigned()),
            norm: 0,
            table: null_mut(),
            fuids: false,
            sa: false,
        };
        let (mut norm, mut case) = (0, 0);
        let mut pair = nvlist_next_nvpair(props, null_mut());
        while !pair.is_null() {
            let name = nvpair_name(pair);
            let value = fnvpair_value_uint64(pair);
            match CStr::from_ptr(name).to_bytes() {
                b"version" => fs.version = fs.version.min(value),
                other => {
                    fs.set(MASTER_NODE, name, value);
                    match other {
                        b"normalization" => norm = value,
                        b"casesensitivity" => case = value,
                        _ => {}
                    }
                }
            }
            pair = nvlist_next_nvpair(props, pair);
        }
        fs.set(MASTER_NODE, c"VERSION".as_ptr(), fs.version);
        fs.fuids = fs.version >= ZPL_VERSION_FUID && pool >= SPA_VERSION_FUID;
        fs.sa = fs.version >= ZPL_VERSION_SA && pool >= SPA_VERSION_SA;

        let registry = if fs.version >= ZPL_VERSION_SA {
            let registry = zap_create(os, OT_SA_MASTER_NODE, OT_NONE, 0, tx);
            fs.add(c"SA_ATTRS", registry);
            registry
        } else {
            0
        };
        let unlinked = zap_create(os, OT_UNLINKED_SET, OT_NONE, 0, tx);
        fs.add(c"DELETE_QUEUE", unlinked);

        verify(
            sa_setup(
                os,
                registry,
                &raw const zfs_attr_table,
                c_int::try_from(ATTRIBUTES).unwrap_or(0),
                &raw mut fs.table,
            ),
            "sa_setup",
        );
        // Names that differ only in case are one where the file system is not wholly
        // case-sensitive: `U8_TEXTPREP_TOUPPER`.
        fs.norm = c_int::try_from(norm).unwrap_or(0) | if case != 0 { 0x02 } else { 0 };

        let root = fs.directory(0o755, crgetuid(cr), crgetgid(cr));
        fs.add(c"ROOT", root);
        let kernel = zfs_kcred();
        let shares = fs.directory(0o555, crgetuid(kernel), crgetgid(kernel));
        fs.add(c"SHARES", shares);
    }
}
