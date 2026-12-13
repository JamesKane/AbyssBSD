/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/libkern.h>
void abort(void) __attribute__((__noreturn__));
void *calloc(size_t, size_t);
void free(void *);
void *malloc(size_t);
