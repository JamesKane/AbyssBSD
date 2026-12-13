/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
typedef struct kmutex { uint64_t m_opaque[4]; } kmutex_t;
#define MUTEX_DEFAULT 0
#define MUTEX_NOLOCKDEP 1
void mutex_init(kmutex_t *, const char *, int, void *);
void mutex_destroy(kmutex_t *);
void mutex_enter(kmutex_t *);
void mutex_enter_nested(kmutex_t *, int);
int mutex_enter_interruptible(kmutex_t *);
int mutex_tryenter(kmutex_t *);
void mutex_exit(kmutex_t *);
kthread_t *mutex_owner(const kmutex_t *);
int mutex_owned(const kmutex_t *);
#define MUTEX_HELD(m) mutex_owned(m)
#define MUTEX_NOT_HELD(m) (!mutex_owned(m))
