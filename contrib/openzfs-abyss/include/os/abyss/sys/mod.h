/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
#include <sys/sbuf.h>
typedef int zfs_kernel_param_t;
/*
 * A tunable as the operating-system layer finds it (modules/zfs/src/os/params.rs): where it
 * is under vfs., its variable (none for a virtual one), the handler of one that has one, and
 * the variable's C type, which a handler's record takes from its getter's name.
 */
struct zfs_param { const char *zp_scope, *zp_name, *zp_desc; void *zp_var; void *zp_handler; int zp_type, zp_perm; };
#define ZMOD_RW 1
#define ZMOD_RD 0
#define ZP_INT 1
#define ZP_UINT 2
#define ZP_U64 3
#define ZP_ULONG 4
#define ZP_STRING 5
#define ZP_GET_param_get_uint ZP_UINT
#define ZP_GET_param_get_int ZP_INT
#define ZP_GET_spl_param_get_u64 ZP_U64
#define ZP_GET_param_get_charp ZP_STRING
#define ZP_GET_param_get_raidz_impl ZP_STRING
#define ZFS_PARAM_RECORD(scope, name, var, handler, type, perm, desc) \
	static const struct zfs_param __CONCAT2(zfs_param_, __LINE__) \
	__attribute__((__section__("set_zfs_params"), __used__, __retain__)) = \
	{ #scope, #name, desc, var, handler, type, perm }
#define __CONCAT3(a, b) a##b
#define __CONCAT2(a, b) __CONCAT3(a, b)
#define ZFS_MODULE_PARAM(scope, prefix, name, type, perm, desc) \
	ZFS_PARAM_RECORD(scope, name, (void *)&prefix##name, 0, ZP_##type, perm, desc)
#define ZFS_MODULE_PARAM_CALL(scope, prefix, name, setfunc, getfunc, perm, desc) \
	ZFS_PARAM_RECORD(scope, name, (void *)&prefix##name, (void *)setfunc##_handler, \
	    ZP_GET_##getfunc, perm, desc)
#define ZFS_MODULE_VIRTUAL_PARAM_CALL(scope, prefix, name, setfunc, getfunc, perm, desc) \
	ZFS_PARAM_RECORD(scope, name, 0, (void *)setfunc##_handler, ZP_STRING, perm, desc)
/* The portable parameter handlers are written to FreeBSD's sysctl handlers. */
struct sysctl_oid { int oid_kind_unused; };
struct sysctl_req { const void *newptr; size_t newlen; void *oldptr; size_t oldlen; };
#define SYSCTL_HANDLER_ARGS struct sysctl_oid *oidp, void *arg1, intmax_t arg2, struct sysctl_req *req
#define ZFS_MODULE_PARAM_ARGS SYSCTL_HANDLER_ARGS
int sysctl_handle_string(SYSCTL_HANDLER_ARGS);
int sysctl_handle_int(SYSCTL_HANDLER_ARGS);
int sysctl_handle_long(SYSCTL_HANDLER_ARGS);
int sysctl_handle_64(SYSCTL_HANDLER_ARGS);
struct sbuf *sbuf_new_for_sysctl(struct sbuf *, char *, int, struct sysctl_req *);
#define SYSCTL_OUT(r, p, l) spl_sysctl_out((r), (p), (l))
int spl_sysctl_out(struct sysctl_req *, const void *, size_t);
#define MODULE_AUTHOR(x)
#define MODULE_DESCRIPTION(x)
#define MODULE_LICENSE(x)
#define MODULE_VERSION_UNUSED(x)
#define module_param_call(a, b, c, d, e)
#define module_param(a, b, c)
#define MODULE_PARM_DESC(a, b)
/*
 * A portable file names a parameter's Linux-shaped setter; here the record
 * holds its sysctl handler, which is in the file itself or in the
 * operating-system layer (FreeBSD's sysctl_os.c).
 */
#define blake3_param_set_handler blake3_param
#define fletcher_4_param_set_handler fletcher_4_param
int param_set_active_allocator(SYSCTL_HANDLER_ARGS);
#define param_set_active_allocator_handler param_set_active_allocator
int param_set_arc_int(SYSCTL_HANDLER_ARGS);
#define param_set_arc_int_handler param_set_arc_int
int param_set_arc_max(SYSCTL_HANDLER_ARGS);
#define param_set_arc_max_handler param_set_arc_max
int param_set_arc_min(SYSCTL_HANDLER_ARGS);
#define param_set_arc_min_handler param_set_arc_min
int param_set_arc_u64(SYSCTL_HANDLER_ARGS);
#define param_set_arc_u64_handler param_set_arc_u64
int param_set_deadman_failmode(SYSCTL_HANDLER_ARGS);
#define param_set_deadman_failmode_handler param_set_deadman_failmode
int param_set_deadman_synctime(SYSCTL_HANDLER_ARGS);
#define param_set_deadman_synctime_handler param_set_deadman_synctime
int param_set_deadman_ziotime(SYSCTL_HANDLER_ARGS);
#define param_set_deadman_ziotime_handler param_set_deadman_ziotime
int param_set_max_auto_ashift(SYSCTL_HANDLER_ARGS);
#define param_set_max_auto_ashift_handler param_set_max_auto_ashift
int param_set_min_auto_ashift(SYSCTL_HANDLER_ARGS);
#define param_set_min_auto_ashift_handler param_set_min_auto_ashift
int param_set_multihost_interval(SYSCTL_HANDLER_ARGS);
#define param_set_multihost_interval_handler param_set_multihost_interval
int param_set_raidz_impl(SYSCTL_HANDLER_ARGS);
#define param_set_raidz_impl_handler param_set_raidz_impl
int param_set_slop_shift(SYSCTL_HANDLER_ARGS);
#define param_set_slop_shift_handler param_set_slop_shift
#define sha256_param_set_handler sha256_param
#define sha512_param_set_handler sha512_param
#define spa_taskq_free_param_set_handler spa_taskq_free_param
#define spa_taskq_read_param_set_handler spa_taskq_read_param
#define spa_taskq_write_param_set_handler spa_taskq_write_param
