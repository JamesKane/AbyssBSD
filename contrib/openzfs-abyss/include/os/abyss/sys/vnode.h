/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
#include <sys/file.h>
#include <sys/cred.h>
#include <sys/fcntl.h>
/* What FreeBSD's platform headers and the portable code name of a vnode. */
typedef enum vtype { VNON, VREG, VDIR, VBLK, VCHR, VLNK, VSOCK, VFIFO, VBAD, VMARKER } vtype_t;
struct vnode { void *v_data; vtype_t v_type; unsigned long v_opaque[4]; };
typedef struct vattr {
	uint_t va_mask; vtype_t va_type; mode_t va_mode; uid_t va_uid; gid_t va_gid;
	dev_t va_fsid; uint64_t va_nodeid; nlink_t va_nlink; uint64_t va_size;
	timestruc_t va_atime, va_mtime, va_ctime, va_birthtime; dev_t va_rdev;
	uint64_t va_nblocks; uint_t va_blksize; uint32_t va_seq; uint64_t va_fsflags;
} vattr_t;
#define AT_MODE 0x00002
#define AT_UID 0x00004
#define AT_GID 0x00008
#define AT_FSID 0x00010
#define AT_NODEID 0x00020
#define AT_NLINK 0x00040
#define AT_SIZE 0x00080
#define AT_ATIME 0x00100
#define AT_MTIME 0x00200
#define AT_CTIME 0x00400
#define AT_RDEV 0x00800
#define AT_BLKSIZE 0x01000
#define AT_NBLOCKS 0x02000
#define AT_SEQ 0x08000
#define AT_XVATTR 0x10000
#define ATTR_MODE AT_MODE
#define ATTR_UID AT_UID
#define ATTR_GID AT_GID
#define ATTR_SIZE AT_SIZE
#define ATTR_ATIME AT_ATIME
#define ATTR_MTIME AT_MTIME
#define ATTR_CTIME AT_CTIME
vtype_t spl_iftovt(mode_t);
mode_t spl_vttoif(vtype_t);
#define IFTOVT(m) spl_iftovt(m)
#define VTTOIF(t) spl_vttoif(t)
#define AT_TYPE 0x00001
#define AT_ALL 0x1ffff
#define AT_NOSET (AT_NLINK|AT_RDEV|AT_FSID|AT_NODEID|AT_TYPE|AT_BLKSIZE|AT_NBLOCKS|AT_SEQ)
#define ATTR_UTIME 0x01
#define ATTR_EXEC 0x02
#define ATTR_COMM 0x04
#define ATTR_NOACLCHECK 0x20
#define V_ACE_MASK 0x1
#define V_APPEND 0x2
#define LK_EXCLUSIVE 1
#define LK_SHARED 2
#define LK_RETRY 4
typedef int enum_uio_rw_unused;
void vhold(struct vnode *);
void vrele(struct vnode *);
void vput(struct vnode *);
void vref(struct vnode *);
int zfs_vn_lock(struct vnode *, int);
void zfs_vn_unlock(struct vnode *);
#define vn_lock(vp, f) zfs_vn_lock((vp), (f))
#define VOP_UNLOCK(vp) zfs_vn_unlock(vp)
#define VN_HOLD(v) vref(v)
#define VN_RELE(v) vrele(v)
#define VN_RELE_ASYNC(v, tq) vn_rele_async((v), (tq))
void vn_rele_async(struct vnode *, struct taskq *);
int vn_has_cached_data(struct vnode *);
void vn_flush_cached_data(struct vnode *, boolean_t);
void vn_pages_remove(struct vnode *, unsigned long, unsigned long);
boolean_t vn_is_readonly(struct vnode *);
int vn_rdwr(int, struct vnode *, void *, int, off_t, int, int, cred_t *, cred_t *, ssize_t *, kthread_t *);
#define IO_APPEND 0x2
#define IO_SYNC 0x80
#define IO_DSYNC IO_SYNC
int VOP_SETATTR(struct vnode *, vattr_t *, cred_t *);
int zfs_vop_setsecattr(struct vnode *, void *, int, cred_t *);
void *vn_load_v_data_smr(struct vnode *);
#define ATTR_XVATTR 0x10000000
