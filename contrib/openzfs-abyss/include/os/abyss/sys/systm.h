/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
#include <sys/libkern.h>
#include <sys/cstring.h>
int printf(const char *, ...);
void *zfs_kmem_alloc(size_t, int);
