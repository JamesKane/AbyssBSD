/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/stdint.h>
#include <sys/stddef.h>
#include <stdarg.h>
typedef unsigned char uchar_t, u_char, u_int8_t;
typedef unsigned short ushort_t, u_short;
typedef unsigned int uint_t, u_int;
typedef unsigned long ulong_t, u_long;
typedef long long longlong_t, quad_t;
typedef unsigned long long u_longlong_t, u_quad_t;
typedef char *caddr_t;
typedef long ssize_t, off_t, loff_t, offset_t, time_t, clock_t, daddr_t, sbintime_t, register_t;
typedef unsigned long u_offset_t, uoff_t, dev_t, ino_t, fsblkcnt_t, rlim_t, vm_paddr_t, vm_offset_t, vm_size_t;
typedef long vm_ooffset_t; typedef unsigned long vm_pindex_t;
typedef int pid_t, clockid_t, id_t, zoneid_t, major_t, minor_t, processorid_t, pri_t, o_uid_t, o_gid_t, projid_t, ksiddomain_t_unused, key_t, suseconds_t, blksize_t;
typedef unsigned int uid_t, gid_t, fixpt_t, useconds_t;
typedef unsigned short mode_t;
typedef uint64_t nlink_t;
typedef long blkcnt_t;
#include <sys/stddef.h>
typedef uintptr_t uintptr;
typedef long long hrtime_t;
typedef unsigned long taskqid_t;
typedef enum { B_FALSE, B_TRUE } boolean_t;
typedef struct timespec { time_t tv_sec; long tv_nsec; } timespec_t, timestruc_t, inode_timespec_t;
struct timeval { time_t tv_sec; suseconds_t tv_usec; };
typedef struct thread kthread_t;
typedef struct proc proc_t;
typedef struct ksiginfo { int si_signo; int si_code; void *si_addr; } siginfo_t;
typedef struct ucred cred_t;
typedef struct ucred kcred_t_unused;
typedef struct vnode vnode_t;
typedef struct mount vfs_t;
typedef struct vattr vattr_t;
#define MAXNAMELEN 256
#define MAXPATHLEN 1024
#define MAXOFFSET_T 0x7fffffffffffffffLL
#ifndef NULL
#define NULL ((void *)0)
#endif
#define __unused __attribute__((__unused__))
#define __maybe_unused __attribute__((__unused__))
#define __used __attribute__((__used__))
#define __packed __attribute__((__packed__))
#define __aligned(x) __attribute__((__aligned__(x)))
#define __always_inline __inline__ __attribute__((__always_inline__))
#define __always_unused __unused
#define __dead2 __attribute__((__noreturn__))
#define __printflike(a, b) __attribute__((__format__(__printf__, a, b)))
#define __predict_true(x) __builtin_expect((x), 1)
#define __predict_false(x) __builtin_expect((x), 0)
#define __noinline __attribute__((__noinline__))
#define __exported
#define __FBSDID(x)
#define __DECONST(t, v) ((t)(uintptr_t)(const volatile void *)(v))
#define __containerof(p, t, m) ((t *)((char *)(p) - offsetof(t, m)))
#define __STRING(x) #x
#define __CONCAT(a, b) a##b
typedef struct zidmap zidmap_t;
struct hlist_node { struct hlist_node *next, **pprev; };
struct hlist_head { struct hlist_node *first; };
typedef mode_t umode_t;
typedef struct { volatile int counter; } atomic_t;
/* BSD's older spellings, which FreeBSD's sources use. */
typedef uint8_t u_int8_t;
typedef uint16_t u_int16_t;
typedef uint32_t u_int32_t;
typedef uint64_t u_int64_t;
/* FreeBSD's <sys/_types.h> names, which its <sys/types.h> brings (zlib's zconf.h uses them). */
typedef uint8_t __uint8_t;
typedef uint16_t __uint16_t;
typedef uint32_t __uint32_t;
typedef uint64_t __uint64_t;
