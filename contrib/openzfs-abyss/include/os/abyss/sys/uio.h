/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
#include <sys/vm.h>
typedef struct iovec { void *iov_base; size_t iov_len; } iovec_t;
typedef enum uio_rw { UIO_READ, UIO_WRITE } zfs_uio_rw_t;
typedef enum uio_seg { UIO_USERSPACE, UIO_SYSSPACE, UIO_NOCOPY } zfs_uio_seg_t;
struct uio { iovec_t *uio_iov; int uio_iovcnt; off_t uio_offset; ssize_t uio_resid; enum uio_seg uio_segflg; enum uio_rw uio_rw; kthread_t *uio_td;
	/* UIO_USERSPACE: the file system layer's transfer (modules/zfs/src/zpl/znode.rs). */
	void *uio_abyss; };
typedef struct zfs_uio { struct uio *uio; offset_t uio_soffset; uint32_t uio_extflg; struct { vm_page_t *pages; long npages; } uio_dio; } zfs_uio_t;
#define GET_UIO_STRUCT(u) (u)->uio
#define zfs_uio_segflg(u) GET_UIO_STRUCT(u)->uio_segflg
#define zfs_uio_offset(u) GET_UIO_STRUCT(u)->uio_offset
#define zfs_uio_resid(u) GET_UIO_STRUCT(u)->uio_resid
#define zfs_uio_iovcnt(u) GET_UIO_STRUCT(u)->uio_iovcnt
#define zfs_uio_iovlen(u, i) GET_UIO_STRUCT(u)->uio_iov[(i)].iov_len
#define zfs_uio_iovbase(u, i) GET_UIO_STRUCT(u)->uio_iov[(i)].iov_base
#define zfs_uio_td(u) GET_UIO_STRUCT(u)->uio_td
#define zfs_uio_rw(u) GET_UIO_STRUCT(u)->uio_rw
#define zfs_uio_soffset(u) (u)->uio_soffset
#define zfs_uio_fault_disable(u, set) ((void)0)
#define zfs_uio_prefaultpages(size, u) (0)
static inline void zfs_uio_setoffset(zfs_uio_t *u, offset_t off) { zfs_uio_offset(u) = off; }
static inline void zfs_uio_setsoffset(zfs_uio_t *u, offset_t off) { zfs_uio_soffset(u) = off; }
static inline void zfs_uio_advance(zfs_uio_t *u, ssize_t size) { zfs_uio_resid(u) -= size; zfs_uio_offset(u) += size; }
static inline void zfs_uio_init(zfs_uio_t *u, struct uio *s) { u->uio = s; u->uio_soffset = 0; u->uio_extflg = 0; u->uio_dio.pages = 0; u->uio_dio.npages = 0; }
static inline offset_t zfs_uio_index_at_offset_unused(void) { return (0); }
int zfs_uiomove(void *, size_t, enum uio_rw, zfs_uio_t *);
int zfs_uiocopy(void *, size_t, enum uio_rw, zfs_uio_t *, size_t *);
void zfs_uioskip(zfs_uio_t *, size_t);
void zfs_uio_free_dio_pages(zfs_uio_t *, enum uio_rw);
int zfs_uio_get_dio_pages_alloc(zfs_uio_t *, enum uio_rw);
#define UIO_DIRECT 0x0001
