/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
#include <sys/uio.h>
uint64_t zfs_physmem(void);
uint64_t zfs_freemem(void);
#define physmem zfs_physmem()
#define freemem zfs_freemem()
#define xcopyin(k, u, l) spl_xcopyin((k), (u), (l))
#define xcopyout(k, u, l) spl_xcopyout((k), (u), (l))
int spl_xcopyin(const void *, void *, size_t);
int spl_xcopyout(const void *, void *, size_t);
int copyin(const void *, void *, size_t);
int copyout(const void *, void *, size_t);
int ddi_copyin(const void *, void *, size_t, int);
int ddi_copyout(const void *, void *, size_t, int);
