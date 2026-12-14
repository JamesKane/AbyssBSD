// SPDX-License-Identifier: BSD-2-Clause
//! The names the porting layer does not have yet: each panics with its own name. This is also the
//! table of what each is to become (docs/ZFS.md §5.7), grouped by the FreeBSD file that defines
//! it: **implement** it, **refuse** (answer an error until a later stage), or **nothing** to do.
//! The link fails on a name the C needs and nothing here or elsewhere in the module defines, so
//! a name cannot go unclassed.
//!
//! Kept by hand: whoever writes a name takes it out of here.

use core::ffi::c_int;

/// A name called before it is written.
fn unwritten(name: &str) -> ! {
    panic!("zfs: {name} is not written");
}

macro_rules! unwritten {
    ($($name:ident)*) => {
        $(
            #[unsafe(no_mangle)]
            extern "C" fn $name() -> ! {
                unwritten(stringify!($name))
            }
        )*
    };
}

/// Variables, zero until the layer sets them.
macro_rules! variables {
    ($($name:ident: $ty:ty = $zero:expr;)*) => {
        $(
            #[unsafe(no_mangle)]
            static mut $name: $ty = $zero;
        )*
    };
}

variables! {
    zfs_dbgmsg_enable: c_int = 0;
}

// From FreeBSD's kernel and C library: implement.
unwritten! {
    ksid_lookupdomain ksiddomain_rele spl_iftovt
    vn_flush_cached_data vn_has_cached_data vn_rlimit_fsize vrele
    zfs_blake3_compress_in_place_sse2 zfs_blake3_compress_in_place_sse41
    zfs_blake3_compress_xof_sse2 zfs_blake3_compress_xof_sse41 zfs_blake3_hash_many_sse2
    zfs_blake3_hash_many_sse41 zfs_sha256_block_armv8 zfs_sha256_block_neon
    zfs_sha512_block_armv8 zfs_vn_unlock
}

// spl/spl_procfs_list.c: implement.
unwritten! {
    seq_printf
}

// spl/spl_uio.c: implement.
unwritten! {
    zfs_uio_fault_move zfs_uio_free_dio_pages zfs_uio_get_dio_pages_alloc zfs_uio_page_aligned
    zfs_uiocopy zfs_uiomove zfs_uioskip
}

// zfs/abd_os.c: implement.
unwritten! {
    abd_alloc_from_pages abd_free_linear_page
}

// zfs/zfs_acl.c: implement file system creation, refuse the rest.
unwritten! {
    zfs_acl_data_locator zfs_acl_node_read zfs_acl_xform zfs_external_acl zfs_getacl zfs_setacl
    zfs_zaccess zfs_zaccess_rwx
}

// zfs/zfs_dir.c: refuse.
unwritten! {
    zfs_make_xattrdir
}

// zfs/zfs_vfsops.c: implement init and fini, refuse the rest.
unwritten! {
    zfs_is_readonly


}

// zfs/zfs_vnops_os.c: refuse.
unwritten! {
    mappedread update_pages zfs_create zfs_link zfs_mkdir zfs_remove zfs_rename zfs_rmdir
    zfs_setattr zfs_space zfs_symlink zfs_write_simple zfs_zrele_async
}

// zfs/zfs_znode_os.c: implement file system creation, refuse the rest.
unwritten! {
    zfs_cmpldev zfs_grow_blocksize zfs_rlimit_fsize zfs_tstamp_update_setup
    zfs_tstamp_update_setup_ext zfs_zget zfs_znode_update_vfs
}
