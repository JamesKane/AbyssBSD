/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
#include <sys/proc.h>
#define TS_RUN 0x02
#define TS_STOPPED 0x10
typedef struct kpreempt_disabled_unused kpreempt_unused_t;
kthread_t *zfs_curthread(void);
#define curthread zfs_curthread()
#define getcomm() (spl_getcomm())
const char *spl_getcomm(void);
#define getpid() spl_getpid()
pid_t spl_getpid(void);
#define thread_create(stk, stksize, func, arg, len, pp, state, pri) spl_thread_create(__func__, (func), (arg), (len), (pp), (pri))
#define thread_create_named(name, stk, stksize, func, arg, len, pp, state, pri) spl_thread_create((name), (func), (arg), (len), (pp), (pri))
kthread_t *spl_thread_create(const char *, void (*)(void *), void *, size_t, proc_t *, pri_t);
void spl_thread_exit(void) __attribute__((__noreturn__));
#define thread_exit() spl_thread_exit()
void spl_thread_join(uintptr_t);
#define thread_join(t) spl_thread_join((uintptr_t)(t))
#define current_thread() curthread
#define KPREEMPT_SYNC 1
void kpreempt(int);
void kpreempt_disable(void);
void kpreempt_enable(void);
int issig(void);
#define tsd_create(k, d) spl_tsd_create((k), (d))
void spl_tsd_create(uint_t *, void (*)(void *));
void tsd_destroy(uint_t *);
void *tsd_get(uint_t);
int tsd_set(uint_t, void *);
/* What Lua asks of the current thread: where its stack is. */
struct thread { char *td_kstack; uint64_t td_opaque[8]; };
