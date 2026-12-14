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

// `vdev_disk_ops` is `const` in C and becomes a definition of its own with the disk vdev (docs/ZFS.md §8 step 7): while zero, it must not be
// reached, and a pool's configuration with an empty vdev type would reach it.
variables! {
    abd_zero_scatter: usize = 0;
    vdev_disk_ops: [u64; 64] = [0; 64];
    zfs_dbgmsg_enable: c_int = 0;
}

// From FreeBSD's kernel and C library: implement.
unwritten! {
    abd_verify_scatter copyinstr copyout crfree crgetgid crgetgroups crgetngroups crgetruid
    crgetuid crgetzoneid crhold crypto_mech2id groupmember ksid_lookupdomain ksiddomain_rele
    kstat_create kstat_set_raw_ops longjmp sbuf_new_for_sysctl setjmp simd_stat_fini
    simd_stat_init spl_getpid spl_iftovt spl_inglobalzone spl_xcopyout sysctl_handle_string
    vn_flush_cached_data vn_has_cached_data vn_rlimit_fsize vrele
    zfs_blake3_compress_in_place_sse2 zfs_blake3_compress_in_place_sse41
    zfs_blake3_compress_xof_sse2 zfs_blake3_compress_xof_sse41 zfs_blake3_hash_many_sse2
    zfs_blake3_hash_many_sse41 zfs_curcred zfs_kcred zfs_proc_is_caller zfs_sha256_block_armv7
    zfs_sha256_block_armv8 zfs_sha256_block_neon zfs_sha256_transform_x64 zfs_sha512_block_armv7
    zfs_sha512_block_armv8 zfs_sha512_transform_x64 zfs_vn_unlock
}

// spl/spl_kstat.c: implement.
unwritten! {
    kstat_delete kstat_install
}

// spl/spl_misc.c: implement.
unwritten! {
    current_is_reclaim_thread ddi_copyin ddi_copyout
}

// spl/spl_policy.c: implement.
unwritten! {
    secpolicy_sys_config secpolicy_vnode_setid_retain secpolicy_zfs secpolicy_zinject
}

// spl/spl_procfs_list.c: implement.
unwritten! {
    procfs_list_add procfs_list_destroy procfs_list_install procfs_list_uninstall seq_printf
}

// spl/spl_uio.c: implement.
unwritten! {
    zfs_uio_fault_move zfs_uio_free_dio_pages zfs_uio_get_dio_pages_alloc zfs_uio_page_aligned
    zfs_uiocopy zfs_uiomove zfs_uioskip
}

// spl/spl_zlib.c: implement.
unwritten! {
    z_compress_level z_uncompress
}

// spl/spl_zone.c: implement.
unwritten! {
    zone_dataset_visible zone_get_hostid
}

// zfs/abd_os.c: implement.
unwritten! {
    abd_alloc_chunks abd_alloc_for_io abd_alloc_from_pages abd_alloc_struct_impl abd_borrow_buf
    abd_borrow_buf_copy abd_cache_reap_now abd_fini abd_free_chunks abd_free_linear_page
    abd_free_struct_impl abd_get_offset_scatter abd_init abd_iter_advance abd_iter_at_end
    abd_iter_init abd_iter_map abd_iter_unmap abd_return_buf abd_return_buf_copy
    abd_size_alloc_linear abd_update_linear_stats abd_update_scatter_stats
}

// zfs/arc_os.c: implement.
unwritten! {
    arc_all_memory arc_available_memory arc_default_max arc_free_memory arc_lowmem_fini
    arc_lowmem_init arc_memory_throttle arc_register_hotplug arc_unregister_hotplug
}

// zfs/crypto_os.c: refuse.
unwritten! {
    crypto_mac crypto_mac_final crypto_mac_init crypto_mac_update
}

// zfs/kmod_core.c: implement.
unwritten! {
    zfsdev_attach zfsdev_detach zfsdev_private_get_state zfsdev_private_set_state
}

// zfs/spa_os.c: implement.
unwritten! {
    spa_activate_os spa_deactivate_os spa_export_os spa_history_zone spa_import_os
}

// zfs/sysctl_os.c: implement.
unwritten! {
    param_set_active_allocator param_set_arc_int param_set_arc_max param_set_arc_min
    param_set_arc_u64 param_set_deadman_failmode param_set_deadman_synctime
    param_set_deadman_ziotime param_set_max_auto_ashift param_set_min_auto_ashift
    param_set_multihost_interval param_set_raidz_impl param_set_slop_shift
}

// zfs/vdev_label_os.c: implement.
unwritten! {
    vdev_check_boot_reserve
}

// zfs/zfs_acl.c: implement file system creation, refuse the rest.
unwritten! {
    zfs_acl_data_locator zfs_acl_node_read zfs_acl_xform zfs_external_acl zfs_getacl zfs_setacl
    zfs_zaccess zfs_zaccess_rwx
}

// zfs/zfs_ctldir.c: nothing to do.
unwritten! {
    zfsctl_snapshot_unmount
}

// zfs/zfs_debug.c: implement.
unwritten! {
    zfs_dbgmsg_fini zfs_dbgmsg_init
}

// zfs/zfs_dir.c: refuse.
unwritten! {
    zfs_make_xattrdir
}

// zfs/zfs_file_os.c: implement.
unwritten! {
    zfs_file_close zfs_file_deallocate zfs_file_fsync zfs_file_get zfs_file_getattr zfs_file_off
    zfs_file_open zfs_file_pread zfs_file_private zfs_file_put zfs_file_pwrite zfs_file_read
    zfs_file_unlink zfs_file_write
}

// zfs/zfs_ioctl_os.c: implement.
unwritten! {
    zfs_ioctl_init_os zfs_ioctl_update_mount_cache zfs_max_nvlist_src_size_os zfs_vfs_held
    zfs_vfs_ref zfs_vfs_rele
}

// zfs/zfs_racct.c: nothing to do.
unwritten! {
    zfs_racct_read zfs_racct_write
}

// zfs/zfs_vfsops.c: implement init and fini, refuse the rest.
unwritten! {
    zfs_end_fs zfs_fini zfs_get_temporary_prop zfs_get_vfs_flag_unmounted zfs_init
    zfs_is_readonly zfs_resume_fs zfs_set_default_quota zfs_set_version zfs_suspend_fs
    zfsvfs_create zfsvfs_create_impl zfsvfs_free zfsvfs_update_fromname
}

// zfs/zfs_vnops_os.c: refuse.
unwritten! {
    mappedread update_pages zfs_create zfs_link zfs_mkdir zfs_remove zfs_rename zfs_rmdir
    zfs_setattr zfs_space zfs_symlink zfs_write_simple zfs_zrele_async
}

// zfs/zfs_znode_os.c: implement file system creation, refuse the rest.
unwritten! {
    zfs_cmpldev zfs_create_fs zfs_grow_blocksize zfs_rlimit_fsize zfs_tstamp_update_setup
    zfs_tstamp_update_setup_ext zfs_zget zfs_znode_update_vfs
}

// zfs/zio_crypt.c: refuse.
unwritten! {
    zio_crypt_copy_dnode_bonus zio_crypt_decode_mac_bp zio_crypt_decode_mac_zil
    zio_crypt_decode_params_bp zio_crypt_do_hmac zio_crypt_do_indirect_mac_checksum_abd
    zio_crypt_do_objset_hmacs zio_crypt_encode_mac_bp zio_crypt_encode_mac_zil
    zio_crypt_encode_params_bp zio_crypt_generate_iv zio_crypt_generate_iv_salt_dedup
    zio_crypt_key_destroy zio_crypt_key_get_salt zio_crypt_key_init zio_crypt_key_unwrap
    zio_crypt_key_wrap zio_do_crypt_abd zio_do_crypt_data
}

// zfs/zvol_os.c: implement init and fini; a volume gets no device node.
unwritten! {
    zvol_fini zvol_init zvol_os_create_minor zvol_os_free zvol_os_is_zvol zvol_os_remove_minor
    zvol_os_rename_minor zvol_os_set_capacity zvol_os_set_disk_ro zvol_os_update_volsize
    zvol_wait_close
}
