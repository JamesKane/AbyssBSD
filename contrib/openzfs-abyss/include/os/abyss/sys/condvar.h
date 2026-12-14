/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/mutex.h>
#include <sys/time.h>
typedef struct kcondvar { uint64_t cv_opaque[6]; } kcondvar_t;
typedef enum { CV_DEFAULT, CV_DRIVER } kcv_type_t;
#define CALLOUT_FLAG_ROUNDUP 0x1
#define CALLOUT_FLAG_ABSOLUTE 0x2
void cv_init(kcondvar_t *, const char *, int, void *);
void cv_destroy(kcondvar_t *);
void cv_wait(kcondvar_t *, kmutex_t *);
void cv_wait_io(kcondvar_t *, kmutex_t *);
void cv_wait_idle(kcondvar_t *, kmutex_t *);
int cv_wait_sig(kcondvar_t *, kmutex_t *);
clock_t cv_timedwait(kcondvar_t *, kmutex_t *, clock_t);
clock_t cv_timedwait_io(kcondvar_t *, kmutex_t *, clock_t);
clock_t cv_timedwait_idle(kcondvar_t *, kmutex_t *, clock_t);
clock_t cv_timedwait_sig(kcondvar_t *, kmutex_t *, clock_t);
clock_t cv_timedwait_hires(kcondvar_t *, kmutex_t *, hrtime_t, hrtime_t, int);
clock_t cv_timedwait_idle_hires(kcondvar_t *, kmutex_t *, hrtime_t, hrtime_t, int);
clock_t cv_timedwait_sig_hires(kcondvar_t *, kmutex_t *, hrtime_t, hrtime_t, int);
void cv_signal(kcondvar_t *);
void cv_broadcast(kcondvar_t *);
