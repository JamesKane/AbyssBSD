/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
#ifndef LITTLE_ENDIAN
#define LITTLE_ENDIAN 1234
#define BIG_ENDIAN 4321
#endif
/* Both architectures are little-endian. */
#ifndef BYTE_ORDER
#define BYTE_ORDER LITTLE_ENDIAN
#endif
static __inline__ uint64_t abyss_le64dec(const void *p) { uint64_t v; __builtin_memcpy(&v, p, 8); return (v); }
static __inline__ void abyss_le64enc(void *p, uint64_t v) { __builtin_memcpy(p, &v, 8); }
#define le64dec(p) abyss_le64dec(p)
#define le64enc(p, v) abyss_le64enc((p), (v))
