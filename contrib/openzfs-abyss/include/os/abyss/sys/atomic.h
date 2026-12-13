/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
#define _ZA(bits, T) \
static inline void atomic_inc_##bits(volatile T *p) { __atomic_add_fetch(p, 1, __ATOMIC_SEQ_CST); } \
static inline void atomic_dec_##bits(volatile T *p) { __atomic_sub_fetch(p, 1, __ATOMIC_SEQ_CST); } \
static inline T atomic_inc_##bits##_nv(volatile T *p) { return (__atomic_add_fetch(p, 1, __ATOMIC_SEQ_CST)); } \
static inline T atomic_dec_##bits##_nv(volatile T *p) { return (__atomic_sub_fetch(p, 1, __ATOMIC_SEQ_CST)); } \
static inline void atomic_add_##bits(volatile T *p, int##bits##_t v) { __atomic_add_fetch(p, v, __ATOMIC_SEQ_CST); } \
static inline void atomic_sub_##bits(volatile T *p, int##bits##_t v) { __atomic_sub_fetch(p, v, __ATOMIC_SEQ_CST); } \
static inline T atomic_add_##bits##_nv(volatile T *p, int##bits##_t v) { return (__atomic_add_fetch(p, v, __ATOMIC_SEQ_CST)); } \
static inline T atomic_sub_##bits##_nv(volatile T *p, int##bits##_t v) { return (__atomic_sub_fetch(p, v, __ATOMIC_SEQ_CST)); } \
static inline void atomic_or_##bits(volatile T *p, T v) { __atomic_or_fetch(p, v, __ATOMIC_SEQ_CST); } \
static inline void atomic_and_##bits(volatile T *p, T v) { __atomic_and_fetch(p, v, __ATOMIC_SEQ_CST); } \
static inline T atomic_cas_##bits(volatile T *p, T cmp, T val) { __atomic_compare_exchange_n(p, &cmp, val, 0, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST); return (cmp); } \
static inline T atomic_swap_##bits(volatile T *p, T v) { return (__atomic_exchange_n(p, v, __ATOMIC_SEQ_CST)); } \
static inline T atomic_load_##bits(volatile T *p) { return (__atomic_load_n(p, __ATOMIC_RELAXED)); } \
static inline void atomic_store_##bits(volatile T *p, T v) { __atomic_store_n(p, v, __ATOMIC_RELAXED); }
_ZA(8, uint8_t)
_ZA(16, uint16_t)
_ZA(32, uint32_t)
_ZA(64, uint64_t)
static inline void atomic_inc_uint(volatile uint_t *p) { __atomic_add_fetch(p, 1, __ATOMIC_SEQ_CST); }
static inline uint_t atomic_cas_uint(volatile uint_t *p, uint_t c, uint_t v) { return (atomic_cas_32((volatile uint32_t *)p, c, v)); }
static inline void *atomic_cas_ptr(volatile void *p, void *c, void *v) { __atomic_compare_exchange_n((void *volatile *)p, &c, v, 0, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST); return (c); }
static inline ulong_t atomic_cas_ulong(volatile ulong_t *p, ulong_t c, ulong_t v) { return (atomic_cas_64((volatile uint64_t *)p, c, v)); }
static inline void atomic_add_long(volatile ulong_t *p, long v) { __atomic_add_fetch(p, v, __ATOMIC_SEQ_CST); }
static inline void membar_consumer(void) { __atomic_thread_fence(__ATOMIC_ACQUIRE); }
static inline void membar_producer(void) { __atomic_thread_fence(__ATOMIC_RELEASE); }
static inline void membar_sync(void) { __atomic_thread_fence(__ATOMIC_SEQ_CST); }
