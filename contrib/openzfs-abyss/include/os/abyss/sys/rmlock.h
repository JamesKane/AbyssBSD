/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
/* FreeBSD's read-mostly sleepable lock, which the mount's teardown uses. */
#include <sys/types.h>
struct rmslock { uint64_t rms_opaque[12]; };
void rms_init(struct rmslock *, const char *);
void rms_destroy(struct rmslock *);
void rms_rlock(struct rmslock *);
void rms_runlock(struct rmslock *);
int rms_try_rlock(struct rmslock *);
void rms_wlock(struct rmslock *);
void rms_wunlock(struct rmslock *);
void rms_unlock(struct rmslock *);
int rms_rowned(struct rmslock *);
int rms_wowned(struct rmslock *);
int rms_owned_any(struct rmslock *);
