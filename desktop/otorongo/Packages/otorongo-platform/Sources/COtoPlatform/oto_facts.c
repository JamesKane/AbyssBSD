/* SPDX-License-Identifier: BSD-2-Clause
 *
 * The machine's facts for System Profiler (backlog D42): sysctl values, the
 * kernel environment, the boot time, the volumes with their sizes and the
 * network interfaces with their addresses. See oto_platform.h.
 */
#if defined(__linux__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif
#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/types.h>
#include <sys/socket.h>
#include <netinet/in.h>
#include <arpa/inet.h>
#include <ifaddrs.h>
#include <net/if.h>
#include "oto_platform.h"

#if defined(__FreeBSD__)
#include <kenv.h>
#include <sys/param.h>
#include <sys/ucred.h>
#include <sys/mount.h>
#include <sys/sysctl.h>
#include <sys/time.h>
#include <net/if_dl.h>
#else
#include <mntent.h>
#include <sys/statvfs.h>
#include <linux/if_packet.h>
#endif

/* Append `s` and its NUL; 0 when it doesn't fit (nothing is written). */
static int put(char *buf, size_t len, size_t *used, const char *s) {
    size_t n = strlen(s) + 1;
    if (n > len - *used) return 0;
    memcpy(buf + *used, s, n);
    *used += n;
    return 1;
}

/* Append a record of `count` fields, all or none. */
static void record(char *buf, size_t len, size_t *used, const char *const *fields, int count) {
    size_t start = *used;
    for (int i = 0; i < count; i++) {
        if (!put(buf, len, used, fields[i])) { *used = start; return; }
    }
}

#if defined(__FreeBSD__)

int oto_sysctl_string(const char *name, char *buf, size_t len) {
    if (name == NULL || buf == NULL || len == 0) { errno = EINVAL; return -1; }
    size_t sz = len;
    if (sysctlbyname(name, buf, &sz, NULL, 0) != 0) return -1;
    buf[len - 1] = '\0';
    size_t n = strnlen(buf, len);
    return n > 0 ? (int)n : -1;
}

long oto_sysctl_size(const char *name) {
    if (name == NULL) { errno = EINVAL; return -1; }
    size_t sz = 0;
    if (sysctlbyname(name, NULL, &sz, NULL, 0) != 0) return -1;
    return (long)sz;
}

int oto_sysctl_number(const char *name, int64_t *value) {
    if (name == NULL || value == NULL) { errno = EINVAL; return -1; }
    union { int32_t i32; int64_t i64; } v;
    memset(&v, 0, sizeof v);
    size_t sz = sizeof v;
    if (sysctlbyname(name, &v, &sz, NULL, 0) != 0) return -1;
    if (sz == sizeof(int32_t)) *value = v.i32;
    else if (sz == sizeof(int64_t)) *value = v.i64;
    else { errno = EINVAL; return -1; }
    return 0;
}

int oto_kenv(const char *name, char *buf, size_t len) {
    if (name == NULL || buf == NULL || len == 0) { errno = EINVAL; return -1; }
    int n = kenv(KENV_GET, name, buf, (int)len);
    if (n <= 0) return -1;
    buf[len - 1] = '\0';
    size_t s = strnlen(buf, len);
    return s > 0 ? (int)s : -1;
}

int64_t oto_boot_time(void) {
    struct timeval tv;
    size_t sz = sizeof tv;
    if (sysctlbyname("kern.boottime", &tv, &sz, NULL, 0) != 0 || sz != sizeof tv) return -1;
    return (int64_t)tv.tv_sec;
}

#else

int oto_sysctl_string(const char *name, char *buf, size_t len) {
    (void)name; (void)buf; (void)len;
    errno = ENOSYS;
    return -1;
}

long oto_sysctl_size(const char *name) {
    (void)name;
    errno = ENOSYS;
    return -1;
}

int oto_sysctl_number(const char *name, int64_t *value) {
    (void)name; (void)value;
    errno = ENOSYS;
    return -1;
}

int oto_kenv(const char *name, char *buf, size_t len) {
    (void)name; (void)buf; (void)len;
    errno = ENOSYS;
    return -1;
}

int64_t oto_boot_time(void) {
    errno = ENOSYS;
    return -1;
}

#endif

long oto_volumes(char *buf, size_t len) {
    if (buf == NULL) { errno = EINVAL; return -1; }
    size_t used = 0;
    char total[32], avail[32];
#if defined(__FreeBSD__)
    /* A buffer of this call's own, as oto_mount_points; MNT_NOWAIT keeps a hung
     * file system from hanging the caller (its sizes may be a little old). */
    int count = getfsstat(NULL, 0, MNT_NOWAIT);
    if (count <= 0) return -1;
    size_t room = (size_t)count + 16;
    struct statfs *mounts = malloc(room * sizeof(*mounts));
    if (!mounts) return -1;
    count = getfsstat(mounts, (long)(room * sizeof(*mounts)), MNT_NOWAIT);
    for (int i = 0; i < count; i++) {
        const struct statfs *m = &mounts[i];
        snprintf(total, sizeof total, "%llu", (unsigned long long)m->f_blocks * m->f_bsize);
        snprintf(avail, sizeof avail, "%lld", (long long)m->f_bavail * (long long)m->f_bsize);
        const char *fields[] = { m->f_mntonname, m->f_fstypename, m->f_mntfromname, total, avail };
        record(buf, len, &used, fields, 5);
    }
    free(mounts);
    if (count <= 0) return -1;
#else
    FILE *file = setmntent("/proc/self/mounts", "r");
    if (!file) return -1;
    struct mntent entry;
    char line[8192];
    while (getmntent_r(file, &entry, line, sizeof(line))) {
        struct statvfs s;
        if (statvfs(entry.mnt_dir, &s) != 0) continue;
        snprintf(total, sizeof total, "%llu", (unsigned long long)s.f_blocks * s.f_frsize);
        snprintf(avail, sizeof avail, "%llu", (unsigned long long)s.f_bavail * s.f_frsize);
        const char *fields[] = { entry.mnt_dir, entry.mnt_type, entry.mnt_fsname, total, avail };
        record(buf, len, &used, fields, 5);
    }
    endmntent(file);
#endif
    return (long)used;
}

/* A link-level address as six (or however many) hex pairs, colon separated. */
static void hex_address(const unsigned char *a, int n, char *out, size_t len) {
    out[0] = '\0';
    size_t at = 0;
    for (int i = 0; i < n && at + 4 <= len; i++) {
        at += (size_t)snprintf(out + at, len - at, i ? ":%02x" : "%02x", a[i]);
    }
}

long oto_interfaces(char *buf, size_t len) {
    if (buf == NULL) { errno = EINVAL; return -1; }
    struct ifaddrs *list;
    if (getifaddrs(&list) != 0) return -1;
    size_t used = 0;
    for (struct ifaddrs *i = list; i; i = i->ifa_next) {
        if (i->ifa_addr == NULL || i->ifa_name == NULL) continue;
        char address[INET6_ADDRSTRLEN + 8];
        const char *kind;
        int family = i->ifa_addr->sa_family;
        if (family == AF_INET) {
            kind = "inet";
            if (!inet_ntop(AF_INET, &((struct sockaddr_in *)(void *)i->ifa_addr)->sin_addr, address, sizeof address))
                continue;
        } else if (family == AF_INET6) {
            kind = "inet6";
            if (!inet_ntop(AF_INET6, &((struct sockaddr_in6 *)(void *)i->ifa_addr)->sin6_addr, address,
                           sizeof address))
                continue;
#if defined(__FreeBSD__)
        } else if (family == AF_LINK) {
            const struct sockaddr_dl *dl = (const struct sockaddr_dl *)(void *)i->ifa_addr;
            if (dl->sdl_alen == 0) continue;
            kind = "link";
            hex_address((const unsigned char *)LLADDR(dl), dl->sdl_alen, address, sizeof address);
#else
        } else if (family == AF_PACKET) {
            const struct sockaddr_ll *ll = (const struct sockaddr_ll *)(void *)i->ifa_addr;
            if (ll->sll_halen == 0) continue;
            kind = "link";
            hex_address(ll->sll_addr, ll->sll_halen, address, sizeof address);
#endif
        } else {
            continue;
        }
        const char *fields[] = { i->ifa_name, (i->ifa_flags & IFF_UP) ? "1" : "0", kind, address };
        record(buf, len, &used, fields, 4);
    }
    freeifaddrs(list);
    return (long)used;
}
