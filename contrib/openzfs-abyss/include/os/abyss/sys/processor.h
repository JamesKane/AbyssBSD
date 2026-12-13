/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
#define CPU_SEQID zfs_cpu()
#define CPU_SEQID_UNSTABLE zfs_cpu()
uint_t zfs_cpu(void);
