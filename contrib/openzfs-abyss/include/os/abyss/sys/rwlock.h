/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
typedef struct krwlock { uint64_t rw_opaque[12]; } krwlock_t;
typedef enum { RW_WRITER, RW_READER } krw_t;
#define RW_DEFAULT 0
#define RW_NOLOCKDEP 1
void rw_init(krwlock_t *, const char *, int, void *);
void rw_destroy(krwlock_t *);
void rw_enter(krwlock_t *, krw_t);
int rw_tryenter(krwlock_t *, krw_t);
int rw_tryupgrade(krwlock_t *);
void rw_downgrade(krwlock_t *);
void rw_exit(krwlock_t *);
int rw_read_held(krwlock_t *);
int rw_write_held(krwlock_t *);
int rw_lock_held(krwlock_t *);
kthread_t *rw_owner(krwlock_t *);
#define RW_READ_HELD(l) rw_read_held(l)
#define RW_WRITE_HELD(l) rw_write_held(l)
#define RW_LOCK_HELD(l) rw_lock_held(l)
