/* SPDX-License-Identifier: BSD-2-Clause
 *
 * The mounted volumes (PHASE4 S5.6, for the Finder's Trash). See
 * oto_platform.h.
 */
#define _GNU_SOURCE
#include <stdlib.h>
#include <string.h>
#include <stddef.h>
#include "oto_platform.h"

#if defined(__FreeBSD__)
#include <sys/param.h>
#include <sys/ucred.h>
#include <sys/mount.h>
#else
#include <mntent.h>
#include <stdio.h>
#endif

static long append(char *buf, size_t len, long used, const char *path) {
    size_t n = strlen(path) + 1;
    if (n > len - (size_t)used) return used;
    memcpy(buf + used, path, n);
    return used + (long)n;
}

long oto_mount_points(char *buf, size_t len) {
    long used = 0;
#if defined(__FreeBSD__)
    /* Into a buffer of this call's own: getmntinfo(3) has one for the whole
     * process, which it writes again and moves, and the Finder asks from two
     * threads. No lock is needed here, and none is taken. Room is left for
     * what is mounted between the two calls; more than that is left out. */
    int count = getfsstat(NULL, 0, MNT_NOWAIT);
    if (count <= 0) return -1;
    size_t room = (size_t)count + 16;
    struct statfs *mounts = malloc(room * sizeof(*mounts));
    if (!mounts) return -1;
    count = getfsstat(mounts, (long)(room * sizeof(*mounts)), MNT_NOWAIT);
    for (int i = 0; i < count; i++) used = append(buf, len, used, mounts[i].f_mntonname);
    free(mounts);
    if (count <= 0) return -1;
#else
    FILE *file = setmntent("/proc/self/mounts", "r");
    if (!file) return -1;
    struct mntent entry;
    char line[8192];
    while (getmntent_r(file, &entry, line, sizeof(line))) used = append(buf, len, used, entry.mnt_dir);
    endmntent(file);
#endif
    return used;
}
