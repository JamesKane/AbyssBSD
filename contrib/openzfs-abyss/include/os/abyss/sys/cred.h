/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
uid_t crgetuid(cred_t *);
uid_t crgetruid(cred_t *);
gid_t crgetgid(cred_t *);
gid_t crgetrgid_unused(cred_t *);
int crgetngroups(cred_t *);
gid_t *crgetgroups(cred_t *);
zoneid_t crgetzoneid(const cred_t *);
int groupmember(gid_t, cred_t *);
void crhold(cred_t *);
void crfree(cred_t *);
extern cred_t *zfs_kcred(void);
#define kcred zfs_kcred()
cred_t *zfs_curcred(void);
#define CRED() zfs_curcred()
#define KSID_USER 0
#define KSID_GROUP 1
typedef struct ksid ksid_t;
typedef struct ksiddomain { char *kd_name; } ksiddomain_t;
uint_t ksid_getid_unused(void);
ksiddomain_t *ksid_lookupdomain(const char *);
void ksiddomain_rele(ksiddomain_t *);
