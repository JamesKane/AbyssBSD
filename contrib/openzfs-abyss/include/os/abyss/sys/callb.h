/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/mutex.h>
#include <sys/condvar.h>
typedef struct callb_cpr { kmutex_t *cc_lockp; } callb_cpr_t;
#define CALLB_CPR_INIT(cp, lockp, func, name) ((cp)->cc_lockp = (lockp), (void)(func), (void)(name))
#define CALLB_CPR_SAFE_BEGIN(cp) ASSERT(MUTEX_HELD((cp)->cc_lockp))
#define CALLB_CPR_SAFE_END(cp, lockp) ASSERT(MUTEX_HELD((cp)->cc_lockp))
#define CALLB_CPR_EXIT(cp) mutex_exit((cp)->cc_lockp)
void callb_generic_cpr(void *, int);
