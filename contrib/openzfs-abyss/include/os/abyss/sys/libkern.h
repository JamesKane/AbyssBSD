/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
#include <sys/cstring.h>
static inline int imax(int a, int b) { return (a > b ? a : b); }
static inline int imin(int a, int b) { return (a < b ? a : b); }
static inline u_int min(u_int a, u_int b) { return (a < b ? a : b); }
static inline u_int max(u_int a, u_int b) { return (a > b ? a : b); }
static inline int abs(int a) { return (a < 0 ? -a : a); }
static inline int flsll(long long x) { return (x ? 64 - __builtin_clzll(x) : 0); }
static inline int ffsll(long long x) { return (__builtin_ffsll(x)); }
static inline int fls(int x) { return (x ? 32 - __builtin_clz(x) : 0); }
uint32_t arc4random(void);
void arc4rand(void *, u_int, int);
void qsort(void *, size_t, size_t, int (*)(const void *, const void *));
void *bsearch(const void *, const void *, size_t, size_t, int (*)(const void *, const void *));
