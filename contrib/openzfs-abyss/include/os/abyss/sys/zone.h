/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
typedef struct zone zone_t;
#define GLOBAL_ZONEID 0
#define ZONE_NAMELEN 256
boolean_t zone_dataset_visible(const char *, int *);
int zone_dataset_attach(cred_t *, const char *, int);
int zone_dataset_detach(cred_t *, const char *, int);
zoneid_t crgetzoneid(const cred_t *);
boolean_t spl_inglobalzone(proc_t *);
#define INGLOBALZONE(p) spl_inglobalzone(p)
uint32_t zone_get_hostid(void *);
