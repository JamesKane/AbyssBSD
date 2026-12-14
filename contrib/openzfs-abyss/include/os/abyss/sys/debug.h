/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
void spl_panic(const char *, const char *, int, const char *, ...) __attribute__((__noreturn__));
void spl_assert(const char *, const char *, const char *, int) __attribute__((__noreturn__));
#define PANIC(fmt, ...) spl_panic(__FILE__, __func__, __LINE__, fmt, ##__VA_ARGS__)
#define VERIFY(c) ((void)(__predict_true(!!(c)) || (spl_assert(#c, __FILE__, __func__, __LINE__), 0)))
#define VERIFYF(c, ...) ((void)(__predict_true(!!(c)) || (spl_panic(__FILE__, __func__, __LINE__, __VA_ARGS__), 0)))
#define VERIFY3B(l, o, r) VERIFY((boolean_t)(l) o (boolean_t)(r))
#define VERIFY3S(l, o, r) VERIFY((int64_t)(l) o (int64_t)(r))
#define VERIFY3U(l, o, r) VERIFY((uint64_t)(l) o (uint64_t)(r))
#define VERIFY3P(l, o, r) VERIFY((uintptr_t)(l) o (uintptr_t)(r))
#define VERIFY0(c) VERIFY3S((c), ==, 0)
#define VERIFY0P(c) VERIFY3P((c), ==, NULL)
#define VERIFY3BF(l, o, r, ...) VERIFY3B(l, o, r)
#define VERIFY3SF(l, o, r, ...) VERIFY3S(l, o, r)
#define VERIFY3UF(l, o, r, ...) VERIFY3U(l, o, r)
#define VERIFY3PF(l, o, r, ...) VERIFY3P(l, o, r)
#define VERIFY0F(c, ...) VERIFY0(c)
#define VERIFY0PF(c, ...) VERIFY0P(c)
#define VERIFY_IMPLY(a, b) VERIFY(!(a) || (b))
#define VERIFY_EQUIV(a, b) VERIFY(!(a) == !(b))
#if defined(DEBUG) || defined(ZFS_DEBUG)
/* A debug build: the assertions are checked, as `VERIFY`'s are. */
#define ASSERT(c) VERIFY(c)
#define ASSERTF(c, ...) VERIFYF(c, __VA_ARGS__)
#define ASSERT3B(l, o, r) VERIFY3B(l, o, r)
#define ASSERT3S(l, o, r) VERIFY3S(l, o, r)
#define ASSERT3U(l, o, r) VERIFY3U(l, o, r)
#define ASSERT3P(l, o, r) VERIFY3P(l, o, r)
#define ASSERT0(c) VERIFY0(c)
#define ASSERT0P(c) VERIFY0P(c)
#define ASSERT3BF(l, o, r, ...) VERIFY3B(l, o, r)
#define ASSERT3SF(l, o, r, ...) VERIFY3S(l, o, r)
#define ASSERT3UF(l, o, r, ...) VERIFY3U(l, o, r)
#define ASSERT3PF(l, o, r, ...) VERIFY3P(l, o, r)
#define ASSERT0F(c, ...) VERIFY0(c)
#define ASSERT0PF(c, ...) VERIFY0P(c)
#define IMPLY(a, b) VERIFY_IMPLY(a, b)
#define EQUIV(a, b) VERIFY_EQUIV(a, b)
#else
/* A release build: the assertions are compiled but not evaluated. */
#define ASSERT(c) ((void)sizeof (!!(c)))
#define ASSERTF(c, ...) ((void)sizeof (!!(c)))
#define ASSERT3B(l, o, r) ((void)sizeof ((l) o (r)))
#define ASSERT3S ASSERT3B
#define ASSERT3U ASSERT3B
#define ASSERT3P ASSERT3B
#define ASSERT0(c) ((void)sizeof (!(c)))
#define ASSERT0P ASSERT0
#define ASSERT3BF(l, o, r, ...) ASSERT3B(l, o, r)
#define ASSERT3SF ASSERT3BF
#define ASSERT3UF ASSERT3BF
#define ASSERT3PF ASSERT3BF
#define ASSERT0F(c, ...) ASSERT0(c)
#define ASSERT0PF ASSERT0F
#define IMPLY(a, b) ((void)sizeof (!(a) || (b)))
#define EQUIV(a, b) ((void)sizeof (!(a) == !(b)))
#endif
#define CTASSERT(c) _Static_assert(c, #c)
#define CTASSERT_GLOBAL(c) _Static_assert(c, #c)
