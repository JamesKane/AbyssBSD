/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
#include <sys/sysmacros.h>
#include <sys/errno.h>
#include <sys/limits.h>
#include <sys/byteorder.h>
#define PAGE_SHIFT 12
#define PAGE_SIZE 4096UL
#define PAGE_MASK (PAGE_SIZE - 1)
#define PAGESHIFT PAGE_SHIFT
#define PAGESIZE PAGE_SIZE
#define MAXBSIZE 65536
#define MAXPHYS (1024 * 1024)
#define maxphys MAXPHYS
#define CACHE_LINE_SIZE 64
#define MAXUID UINT_MAX
#define UID_NOBODY 65534
#define GID_NOBODY 65534
#define NBBY 8
#define hz zfs_hz
extern int zfs_hz;
#define mp_ncpus zfs_ncpus
#define mp_maxid (zfs_ncpus - 1)
extern int zfs_ncpus;
#define NGROUPS_MAX 1023
#define OSRELDATE __FreeBSD_version
