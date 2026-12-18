/* SPDX-License-Identifier: BSD-2-Clause
 *
 * The process list (PHASE5 T7, Activity Monitor). See oto_platform.h.
 *
 * Linux: /proc/<pid>/stat and status, read as bytes. The command's name is
 * in parentheses in stat and may hold spaces and parentheses itself, so the
 * fields after it are found from the LAST ')'.
 * FreeBSD: sysctl(kern.proc.proc), copying what is wanted out of each
 * kinfo_proc (sys/user.h).
 */
#define _GNU_SOURCE
#include <dirent.h>
#include <errno.h>
#include <stdint.h>
#include <pwd.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include "oto_platform.h"

#if defined(__FreeBSD__)
#include <sys/param.h>
#include <sys/sysctl.h>
#include <sys/user.h>
#include <sys/types.h>
#endif

void oto_user_name(uint32_t uid, char *buf, size_t len) {
    struct passwd pw, *res = NULL;
    char tmp[1024];
    if (len == 0) return;
    if (getpwuid_r((uid_t)uid, &pw, tmp, sizeof tmp, &res) == 0 && res && res->pw_name) {
        snprintf(buf, len, "%s", res->pw_name);
    } else {
        snprintf(buf, len, "%u", (unsigned)uid);
    }
}

/* ---------------------------------------------------------------- Linux */

/* The decimal number at *p, moving it past; sets *ok to 0 when there is none. */
static uint64_t number(const char **p, const char *end, int *ok) {
    while (*p < end && (**p == ' ' || **p == '\t')) (*p)++;
    if (*p < end && **p == '-') (*p)++;   /* tpgid and nice may be negative; none we keep is */
    if (*p >= end || **p < '0' || **p > '9') { *ok = 0; return 0; }
    uint64_t v = 0;
    while (*p < end && **p >= '0' && **p <= '9') { v = v * 10 + (uint64_t)(**p - '0'); (*p)++; }
    return v;
}

int oto_parse_proc(const char *stat, size_t stat_len, const char *status, size_t status_len,
                   uint64_t uptime_ms, long ticks_per_second, long page_size, oto_process *out) {
    if (ticks_per_second <= 0) ticks_per_second = 100;
    memset(out, 0, sizeof *out);
    const char *end = stat + stat_len;
    const char *open = memchr(stat, '(', stat_len);
    const char *close = NULL;
    for (const char *c = end; c > stat; c--) if (c[-1] == ')') { close = c - 1; break; }
    if (!open || !close || close < open) return -1;
    int ok = 1;
    const char *p = stat;
    out->pid = (int32_t)number(&p, open, &ok);
    if (!ok) return -1;
    size_t n = (size_t)(close - open - 1);
    if (n >= sizeof out->name) n = sizeof out->name - 1;
    memcpy(out->name, open + 1, n);
    out->name[n] = 0;
    p = close + 1;
    while (p < end && *p == ' ') p++;
    if (p >= end) return -1;
    out->state = *p++;
    out->ppid = (int32_t)number(&p, end, &ok);
    out->pgid = (int32_t)number(&p, end, &ok);
    /* session, tty_nr, tpgid, flags, minflt, cminflt, majflt, cmajflt */
    for (int i = 0; i < 8; i++) (void)number(&p, end, &ok);
    uint64_t utime = number(&p, end, &ok), stime = number(&p, end, &ok);
    /* cutime, cstime, priority, nice, num_threads, itrealvalue */
    for (int i = 0; i < 6; i++) (void)number(&p, end, &ok);
    uint64_t start = number(&p, end, &ok);
    out->virtual_bytes = number(&p, end, &ok);
    out->resident_bytes = number(&p, end, &ok) * (uint64_t)page_size;
    if (!ok) return -1;
    out->cpu_ms = (utime + stime) * 1000 / (uint64_t)ticks_per_second;
    uint64_t start_ms = start * 1000 / (uint64_t)ticks_per_second;
    if (uptime_ms > start_ms && uptime_ms - start_ms >= 10)
        out->cpu_fraction = (double)out->cpu_ms / (double)(uptime_ms - start_ms);
    /* "Uid:\treal\teffective\tsaved\tfilesystem" */
    out->uid = out->saved_uid = 0;
    const char *s = status, *send = status + status_len;
    while (s < send) {
        const char *nl = memchr(s, '\n', (size_t)(send - s));
        const char *le = nl ? nl : send;
        if (le - s > 4 && memcmp(s, "Uid:", 4) == 0) {
            const char *q = s + 4;
            int good = 1;
            out->uid = (uint32_t)number(&q, le, &good);
            (void)number(&q, le, &good);
            out->saved_uid = (uint32_t)number(&q, le, &good);
            if (!good) return -1;
            break;
        }
        s = nl ? nl + 1 : send;
    }
    return 0;
}

#if !defined(__FreeBSD__)

static long slurp(const char *path, char *buf, size_t len) {
    FILE *f = fopen(path, "r");
    if (!f) return -1;
    size_t n = fread(buf, 1, len, f);
    fclose(f);
    return (long)n;
}

uint64_t oto_physical_memory(void) {
    char buf[4096];
    long n = slurp("/proc/meminfo", buf, sizeof buf - 1);
    if (n <= 0) return 0;
    buf[n] = 0;
    const char *m = strstr(buf, "MemTotal:");
    if (!m) return 0;
    return strtoull(m + 9, NULL, 10) * 1024;
}

long oto_process_list(oto_process *out, size_t max) {
    char buf[4096];
    long n = slurp("/proc/uptime", buf, sizeof buf - 1);
    if (n <= 0) return -1;
    buf[n] = 0;
    uint64_t uptime_ms = (uint64_t)(strtod(buf, NULL) * 1000);
    long ticks = sysconf(_SC_CLK_TCK), page = sysconf(_SC_PAGESIZE);
    DIR *d = opendir("/proc");
    if (!d) return -1;
    static char stat[4096], status[8192];   /* one thread at a time: the sampler's */
    char path[64];
    size_t count = 0;
    struct dirent *e;
    while (count < max && (e = readdir(d)) != NULL) {
        if (e->d_name[0] < '1' || e->d_name[0] > '9') continue;
        if (strlen(e->d_name) > 10) continue;
        snprintf(path, sizeof path, "/proc/%s/stat", e->d_name);
        long a = slurp(path, stat, sizeof stat);
        snprintf(path, sizeof path, "/proc/%s/status", e->d_name);
        long b = slurp(path, status, sizeof status);
        if (a <= 0 || b <= 0) continue;   /* gone since the directory was read */
        if (oto_parse_proc(stat, (size_t)a, status, (size_t)b, uptime_ms, ticks, page, &out[count]) == 0) count++;
    }
    closedir(d);
    return (long)count;
}

#else

uint64_t oto_physical_memory(void) {
    unsigned long mem = 0;
    size_t len = sizeof mem;
    if (sysctlbyname("hw.physmem", &mem, &len, NULL, 0) != 0) return 0;
    return mem;
}

long oto_process_list(oto_process *out, size_t max) {
    int mib[3] = { CTL_KERN, KERN_PROC, KERN_PROC_PROC };
    size_t len = 0;
    if (sysctl(mib, 3, NULL, &len, NULL, 0) != 0) return -1;
    len += len / 4 + 4096;   /* processes that start between the two calls */
    struct kinfo_proc *procs = malloc(len);
    if (!procs) return -1;
    if (sysctl(mib, 3, procs, &len, NULL, 0) != 0) { free(procs); return -1; }
    int fscale = 2048;
    size_t fl = sizeof fscale;
    (void)sysctlbyname("kern.fscale", &fscale, &fl, NULL, 0);
    long page = sysconf(_SC_PAGESIZE);
    size_t count = 0, total = len / sizeof *procs;
    for (size_t i = 0; i < total && count < max; i++) {
        const struct kinfo_proc *k = &procs[i];
        if (k->ki_structsize != sizeof *k) continue;
        oto_process *o = &out[count++];
        memset(o, 0, sizeof *o);
        o->pid = k->ki_pid; o->ppid = k->ki_ppid; o->pgid = k->ki_pgid;
        o->uid = k->ki_ruid; o->saved_uid = k->ki_svuid;
        switch (k->ki_stat) {
        case SRUN: o->state = 'R'; break;
        case SSLEEP: o->state = 'S'; break;
        case SSTOP: o->state = 'T'; break;
        case SZOMB: o->state = 'Z'; break;
        case SIDL: o->state = 'I'; break;
        default: o->state = 'D'; break;
        }
        snprintf(o->name, sizeof o->name, "%s", k->ki_comm);
        o->cpu_ms = k->ki_runtime / 1000;
        o->virtual_bytes = k->ki_size;
        o->resident_bytes = (uint64_t)k->ki_rssize * (uint64_t)page;
        o->cpu_fraction = (double)k->ki_pctcpu / (double)fscale;
    }
    free(procs);
    return (long)count;
}

#endif
