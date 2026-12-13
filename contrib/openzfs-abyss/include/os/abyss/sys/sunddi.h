/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
#include <sys/cred.h>
#include <sys/uio.h>
typedef struct dev_info dev_info_t;
typedef int ddi_devid_t_unused;
#define DDI_SUCCESS 0
#define DDI_FAILURE -1
#define FKIOCTL 0x80000000
int ddi_strtoul(const char *, char **, int, unsigned long *);
int ddi_strtol(const char *, char **, int, long *);
int ddi_strtoull(const char *, char **, int, unsigned long long *);
int ddi_strtoll(const char *, char **, int, long long *);
int ddi_copyin(const void *, void *, size_t, int);
int ddi_copyout(const void *, void *, size_t, int);
