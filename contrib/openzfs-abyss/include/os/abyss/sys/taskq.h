/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
#include <sys/proc.h>
typedef struct taskq taskq_t;
typedef void (task_func_t)(void *);
typedef struct taskq_ent {
	struct taskq_ent *tqent_next, *tqent_prev;
	task_func_t *tqent_func;
	void *tqent_arg;
	uint64_t tqent_opaque[4];
} taskq_ent_t;
#define TASKQ_NAMELEN 31
#define TASKQ_PREPOPULATE 0x0001
#define TASKQ_CPR_SAFE 0x0002
#define TASKQ_DYNAMIC 0x0004
#define TASKQ_THREADS_CPU_PCT 0x0008
#define TASKQ_DC_BATCH 0x0010
#define TQ_SLEEP 0x00
#define TQ_NOSLEEP 0x01
#define TQ_NOQUEUE 0x02
#define TQ_NOALLOC 0x04
#define TQ_FRONT 0x08
#define TASKQID_INVALID ((taskqid_t)0)
extern taskq_t *system_taskq, *system_delay_taskq;
taskq_t *taskq_create(const char *, int, pri_t, int, int, uint_t);
taskq_t *taskq_create_synced(const char *, int, pri_t, int, int, uint_t, kthread_t ***);
taskq_t *taskq_create_proc(const char *, int, pri_t, int, int, proc_t *, uint_t);
void taskq_destroy(taskq_t *);
taskqid_t taskq_dispatch(taskq_t *, task_func_t, void *, uint_t);
taskqid_t taskq_dispatch_delay(taskq_t *, task_func_t, void *, uint_t, clock_t);
void taskq_dispatch_ent(taskq_t *, task_func_t, void *, uint_t, taskq_ent_t *);
void taskq_init_ent(taskq_ent_t *);
boolean_t taskq_empty_ent(taskq_ent_t *);
void taskq_wait(taskq_t *);
void taskq_wait_id(taskq_t *, taskqid_t);
void taskq_wait_outstanding(taskq_t *, taskqid_t);
int taskq_member(taskq_t *, kthread_t *);
taskq_t *taskq_of_curthread(void);
int taskq_cancel_id(taskq_t *, taskqid_t, boolean_t);
/* FreeBSD task queue entry, which the mount structure holds. */
struct task { uint64_t ta_opaque[4]; };
