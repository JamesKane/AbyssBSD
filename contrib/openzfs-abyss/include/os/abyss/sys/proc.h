/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
extern proc_t p0;
#define minclsyspri 120
#define maxclsyspri 100
#define defclsyspri 120
#define minsyspri 120
#define syscid 1
#define curproc spl_curproc()
proc_t *spl_curproc(void);
boolean_t zfs_proc_is_caller(proc_t *);
uid_t crgetzfs_unused(void);
#define wtqclsyspri (minclsyspri)
