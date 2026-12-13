/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
#include <sys/atomic.h>
typedef struct { volatile uint64_t value; } wmsum_t;
static inline void wmsum_init(wmsum_t *s, uint64_t v) { s->value = v; }
static inline void wmsum_fini(wmsum_t *s) { (void)s; }
static inline uint64_t wmsum_value(wmsum_t *s) { return (s->value); }
static inline void wmsum_add(wmsum_t *s, int64_t d) { atomic_add_64(&s->value, d); }
