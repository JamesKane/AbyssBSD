/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
#include <sys/kmem_cache.h>
#include <sys/vmem.h>
#define KM_SLEEP 0x0002
#define KM_NOSLEEP 0x0001
#define KM_PUSHPAGE KM_SLEEP
#define KM_NORMALPRI 0
#define KM_ZERO 0x0100
#define KM_NODEBUG 0
void *zfs_kmem_alloc(size_t, int);
void zfs_kmem_free(void *, size_t);
#define kmem_alloc(s, f) zfs_kmem_alloc((s), (f))
#define kmem_zalloc(s, f) zfs_kmem_alloc((s), (f) | KM_ZERO)
#define kmem_free(p, s) zfs_kmem_free((p), (s))
uint64_t kmem_size(void);
uint64_t kmem_used(void);
char *kmem_strdup(const char *);
void kmem_strfree(char *);
char *kmem_asprintf(const char *, ...);
char *kmem_vasprintf(const char *, va_list);
int spl_fstrans_check(void);
typedef struct { int unused; } fstrans_cookie_t;
fstrans_cookie_t spl_fstrans_mark(void);
void spl_fstrans_unmark(fstrans_cookie_t);
