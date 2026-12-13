/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/cstring.h>
#include <sys/libkern.h>
char *kmem_asprintf(const char *, ...);
char *kmem_vasprintf(const char *, va_list);
void kmem_strfree(char *);
char *kmem_strdup(const char *);
int kmem_scnprintf(char *restrict, size_t, const char *restrict, ...);
char *strpbrk(const char *, const char *);
void strident_canon(char *, size_t);
int ddi_strtoul(const char *, char **, int, unsigned long *);
int ddi_strtol(const char *, char **, int, long *);
int ddi_strtoull(const char *, char **, int, unsigned long long *);
int ddi_strtoll(const char *, char **, int, long long *);
