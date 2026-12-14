// SPDX-License-Identifier: BSD-2-Clause
//! What a command can reach that is not written yet answers an error, rather than stopping the
//! machine: what needs a file system's in-memory state (mounting is stage Z2's), encryption
//! (Z3's) and `gzip` (Z2's). A decompressor that fails is an I/O error and a compressor that
//! fails stores the block as it is (ZFS.md §5.7).
//!
//! Behavior reference: sys/contrib/openzfs/module/os/freebsd/zfs/zfs_vfsops.c, zfs_ctldir.c
//! and zio_crypt.c.

use core::ffi::{c_char, c_int, c_void};

use abi::errno::Errno;

/// Each answers that it is not supported.
macro_rules! refused {
    ($($name:ident)*) => {
        $(
            #[unsafe(no_mangle)]
            extern "C" fn $name() -> c_int {
                Errno::EOPNOTSUPP.get()
            }
        )*
    };
}

/// Each does nothing: what it would act on cannot be made.
macro_rules! nothing {
    ($($name:ident)*) => {
        $(
            #[unsafe(no_mangle)]
            extern "C" fn $name() {}
        )*
    };
}

// The C calls these with arguments these do not read: in the C calling convention of both
// architectures the caller places and removes them, so a definition may take fewer.

// A file system's state, for properties such as `userused@`, `userquota@` and `version`.
refused! {
    zfsvfs_create zfsvfs_create_impl zfs_set_version zfs_set_default_quota zfs_suspend_fs
    zfs_resume_fs zfs_end_fs
}
nothing! { zfsvfs_free zfsvfs_update_fromname }

// Encryption: a key cannot be made or unwrapped, so nothing encrypted is read or written.
refused! {
    crypto_mac crypto_mac_final crypto_mac_init crypto_mac_update zio_crypt_do_hmac
    zio_crypt_do_indirect_mac_checksum_abd zio_crypt_do_objset_hmacs zio_crypt_generate_iv
    zio_crypt_generate_iv_salt_dedup zio_crypt_key_get_salt zio_crypt_key_init
    zio_crypt_key_unwrap zio_crypt_key_wrap zio_do_crypt_abd zio_do_crypt_data
}
nothing! {
    zio_crypt_copy_dnode_bonus zio_crypt_decode_mac_bp zio_crypt_decode_mac_zil
    zio_crypt_decode_params_bp zio_crypt_encode_mac_bp zio_crypt_encode_mac_zil
    zio_crypt_encode_params_bp zio_crypt_key_destroy
}

// `gzip`.
refused! { z_compress_level z_uncompress }

/// `CRYPTO_MECH_INVALID`: no mechanism is known by any name.
#[unsafe(no_mangle)]
extern "C" fn crypto_mech2id(_name: *const c_char) -> u64 {
    u64::MAX
}

/// No snapshot is mounted, so there is none to unmount before it goes.
#[unsafe(no_mangle)]
extern "C" fn zfsctl_snapshot_unmount(_name: *const c_void, _flags: c_int) -> c_int {
    0
}
