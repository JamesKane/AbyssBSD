/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
typedef struct vmem vmem_t;
void *zfs_kmem_alloc(size_t, int);
void zfs_kmem_free(void *, size_t);
#define vmem_alloc(s, f) zfs_kmem_alloc((s), (f))
#define vmem_zalloc(s, f) zfs_kmem_alloc((s), (f) | 0x0100)
#define vmem_free(p, s) zfs_kmem_free((p), (s))
