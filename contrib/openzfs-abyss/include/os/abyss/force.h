/* SPDX-License-Identifier: BSD-2-Clause */
/* What FreeBSD's build force-includes: the compiler shims and configuration. */
#include <sys/types.h>
#include <sys/cdefs.h>
#include <sys/debug.h>
#define ZFS_DEBUG_UNUSED
#define HAVE_UIO_ZEROCOPY 1
#define ZFS_META_VERSION "2.4.2"
#define ZFS_META_RELEASE "FreeBSD_gAbyss"
#define ZFS_META_NAME "zfs"
#define ZFS_META_ALIAS "zfs-2.4.2"
#define SYSCONFDIR "/etc"
#define PKGDATADIR "/usr/share/zfs"
#include <sys/stddef.h>
#include <sys/limits.h>
#include <sys/cstring.h>
#include <sys/libkern.h>
#define ____cacheline_aligned __attribute__((__aligned__(64)))
#define likely(x) __builtin_expect(!!(x), 1)
#define unlikely(x) __builtin_expect(!!(x), 0)
#define zfs_fallthrough __attribute__((__fallthrough__))
#define noinline __attribute__((__noinline__))
#define noinline_for_stack noinline
#define __exit
#define __init
#define _INT64_TYPE 1
#define boot_ncpus zfs_ncpus
void panic(const char *, ...) __attribute__((__noreturn__));
#include <sys/kmem.h>
#include <sys/fcntl.h>
#include <sys/processor.h>
#define max_ncpus zfs_ncpus
#define EXPORT_SYMBOL(x)
static __inline__ int highbit64(uint64_t i) { return (i ? 64 - __builtin_clzll(i) : 0); }
static __inline__ int highbit(uint64_t i) { return (highbit64(i)); }
#ifndef FALSE
#define FALSE 0
#define TRUE 1
#endif
#define __must_check __attribute__((__warn_unused_result__))
#include <sys/u8_textprep.h>
/* Non-local exit, for Lua: assembly of ours in arch/ (docs/storage/zfs.md §4.1). */
typedef struct _jmp_buf { long jb_opaque[22]; } jmp_buf[1];
int setjmp(jmp_buf) __attribute__((__returns_twice__));
void longjmp(jmp_buf, int) __attribute__((__noreturn__));
int sscanf(const char *, const char *, ...);
#define getcpuid() zfs_cpu()
#define POINTER_INVALIDATE(pp) (*(pp) = (void *)((uintptr_t)(*(pp)) | 0x1))
#define POINTER_IS_VALID(p) (!((uintptr_t)(p) & 0x3))
uint64_t spl_kmem_cache_inuse(void *);
boolean_t kmem_cache_reap_active(void);
hrtime_t getlrtime(void);
int cv_wait_io_sig(void *, void *);
int current_is_reclaim_thread(void);
boolean_t kmem_debugging(void);
int sprintf(char *, const char *, ...);
#define NESTED_SINGLE 1
#include <sys/uio.h>
int zfs_uio_fault_move(void *, size_t, enum uio_rw, zfs_uio_t *);
void simd_stat_init(void);
void simd_stat_fini(void);
#define KUID_TO_SUID(x) (x)
#define KGID_TO_SGID(x) (x)
#define SUID_TO_KUID(x) (x)
#define SGID_TO_KGID(x) (x)
#define hlist_for_each(p, h) for ((p) = (h)->first; (p) != NULL; (p) = (p)->next)
#define hlist_entry(p, t, m) __containerof((p), t, m)
void critical_enter(void);
void critical_exit(void);
int copyinstr(const void *, void *, size_t, size_t *);
#define EREMOTEIO 121
#define FIGNORECASE 0x80000
#define RW_NONE 2
#define is_system_labeled() 0
int vn_rlimit_fsize(void *, void *, void *);
#define module_init_early(f) void spl_module_init_##f(void); void spl_module_init_##f(void) { (void)f(); }
#define module_fini(f) void spl_module_fini_##f(void); void spl_module_fini_##f(void) { f(); }
#define module_init(f) module_init_early(f)
#define module_exit(f) module_fini(f)
typedef struct flock { off_t l_start; off_t l_len; pid_t l_pid; short l_type; short l_whence; int l_sysid; } flock64_t;
typedef int64_t rlim64_t;
#define F_WRLCK 3
#define F_RDLCK 1
#define F_UNLCK 2
static __inline__ void hlist_add_head(struct hlist_node *n, struct hlist_head *h) { n->next = h->first; if (h->first) h->first->pprev = &n->next; h->first = n; n->pprev = &h->first; }
static __inline__ void hlist_del(struct hlist_node *n) { *n->pprev = n->next; if (n->next) n->next->pprev = n->pprev; }
#define INIT_HLIST_HEAD(h) ((h)->first = NULL)
#define HLIST_HEAD_INIT { NULL }
static __inline__ void atomic_inc(atomic_t *a) { __atomic_add_fetch(&a->counter, 1, __ATOMIC_SEQ_CST); }
static __inline__ void atomic_dec(atomic_t *a) { __atomic_sub_fetch(&a->counter, 1, __ATOMIC_SEQ_CST); }
static __inline__ int atomic_read(const atomic_t *a) { return (__atomic_load_n(&a->counter, __ATOMIC_RELAXED)); }
static __inline__ void atomic_set(atomic_t *a, int v) { __atomic_store_n(&a->counter, v, __ATOMIC_RELAXED); }
