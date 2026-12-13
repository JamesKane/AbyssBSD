/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/condvar.h>
#include <sys/rwlock.h>
#include <sys/sig.h>
#include <sys/sdt.h>
#include <sys/misc.h>
#include <sys/kdb.h>
#include <sys/pathname.h>
#include <sys/types.h>
#define HAVE_LARGE_STACKS 1
#define taskq_create_sysdc(a, b, d, e, p, dc, f) ((void)sizeof (dc), taskq_create(a, b, maxclsyspri, d, e, f))
#define fm_panic PANIC
#define ZFS_LOG(lvl, ...) do { (void)sizeof (lvl); } while (0)
#define signal_pending(x) SIGPENDING(x)
#define current curthread
typedef struct opensolaris_utsname utsname_t;
utsname_t *utsname(void);
int spa_import_rootpool(const char *, boolean_t);
