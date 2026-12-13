/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/kstat.h>
#include <sys/mutex.h>
#include <sys/list.h>
struct seq_file;
void seq_printf(struct seq_file *, const char *, ...);
typedef struct procfs_list { void *pl_private; kmutex_t pl_lock; list_t pl_list; uint64_t pl_next_id; size_t pl_node_offset; } procfs_list_t;
typedef struct procfs_list_node { list_node_t pln_link; uint64_t pln_id; } procfs_list_node_t;
void procfs_list_install(const char *, const char *, const char *, mode_t, procfs_list_t *, int (*)(struct seq_file *, void *), int (*)(struct seq_file *), int (*)(procfs_list_t *), size_t);
void procfs_list_uninstall(procfs_list_t *);
void procfs_list_destroy(procfs_list_t *);
void procfs_list_add(procfs_list_t *, void *);
