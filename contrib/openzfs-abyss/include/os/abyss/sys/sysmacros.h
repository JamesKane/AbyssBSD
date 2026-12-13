/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
#include <sys/isa_defs.h>
#define MIN(a, b) ((a) < (b) ? (a) : (b))
#define MAX(a, b) ((a) < (b) ? (b) : (a))
#define ABS(a) ((a) < 0 ? -(a) : (a))
#define SIGNOF(a) ((a) < 0 ? -1 : (a) > 0)
#define ISP2(x) (((x) & ((x) - 1)) == 0)
#define IS_P2ALIGNED(v, a) ((((uintptr_t)(v)) & ((uintptr_t)(a) - 1)) == 0)
#define P2ALIGN_TYPED(x, a, t) ((t)(x) & -(t)(a))
#define P2PHASE_TYPED(x, a, t) ((t)(x) & ((t)(a) - 1))
#define P2NPHASE_TYPED(x, a, t) (-(t)(x) & ((t)(a) - 1))
#define P2ROUNDUP_TYPED(x, a, t) (-(-(t)(x) & -(t)(a)))
#define P2END_TYPED(x, a, t) (-(~(t)(x) & -(t)(a)))
#define P2PHASEUP_TYPED(x, a, p, t) ((t)(p) - (((t)(p) - (t)(x)) & -(t)(a)))
#define P2CROSS_TYPED(x, y, a, t) (((t)(x) ^ (t)(y)) > (t)(a) - 1)
#define P2SAMEHIGHBIT_TYPED(x, y, t) (((t)(x) ^ (t)(y)) < ((t)(x) & (t)(y)))
#define P2PHASE(x, a) ((x) & ((a) - 1))
#define P2NPHASE(x, a) (-(x) & ((a) - 1))
#define P2ROUNDUP(x, a) (-(-(x) & -(a)))
#define P2END(x, a) (-(~(x) & -(a)))
#define howmany(x, y) (((x) + ((y) - 1)) / (y))
#define roundup(x, y) ((((x) + ((y) - 1)) / (y)) * (y))
#define rounddown(x, y) (((x) / (y)) * (y))
#define roundup2(x, m) (((x) + (m) - 1) & ~((__typeof__(x))(m) - 1))
#define rounddown2(x, y) ((x) & ~((__typeof__(x))(y) - 1))
#define powerof2(x) ((((x) - 1) & (x)) == 0)
#define ARRAY_SIZE(a) (sizeof (a) / sizeof ((a)[0]))
#define nitems(a) ARRAY_SIZE(a)
#define DIV_ROUND_UP(n, d) howmany(n, d)
#define DEV_BSIZE 512
#define DEV_BSHIFT 9
