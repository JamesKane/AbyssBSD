/* SPDX-License-Identifier: BSD-2-Clause
 *
 * A file's extended attributes in the user's namespace (PHASE4 S5.6, for the
 * Finder's metadata). See oto_platform.h.
 */
#define _GNU_SOURCE
#include <errno.h>
#include <stdio.h>
#include <sys/types.h>
#include "oto_platform.h"

#if defined(__FreeBSD__)
#include <sys/extattr.h>

long oto_xattr_get(const char *path, const char *name, void *buf, size_t len) {
    /* extattr_get cuts a long value short without saying: ask its size. */
    ssize_t size = extattr_get_link(path, EXTATTR_NAMESPACE_USER, name, NULL, 0);
    if (size < 0) return -(long)errno;
    if ((size_t)size > len) return -(long)ERANGE;
    ssize_t got = extattr_get_link(path, EXTATTR_NAMESPACE_USER, name, buf, len);
    return got < 0 ? -(long)errno : (long)got;
}

int oto_xattr_set(const char *path, const char *name, const void *buf, size_t len) {
    ssize_t put = extattr_set_link(path, EXTATTR_NAMESPACE_USER, name, buf, len);
    if (put < 0) return errno;
    return (size_t)put == len ? 0 : ENOSPC;
}
#else
#include <sys/xattr.h>

static int full_name(char *out, size_t len, const char *name) {
    int n = snprintf(out, len, "user.%s", name);
    return n > 0 && (size_t)n < len;
}

long oto_xattr_get(const char *path, const char *name, void *buf, size_t len) {
    char full[256];
    if (!full_name(full, sizeof(full), name)) return -(long)EINVAL;
    ssize_t got = lgetxattr(path, full, buf, len);
    return got < 0 ? -(long)errno : (long)got;
}

int oto_xattr_set(const char *path, const char *name, const void *buf, size_t len) {
    char full[256];
    if (!full_name(full, sizeof(full), name)) return EINVAL;
    return lsetxattr(path, full, buf, len, 0) == 0 ? 0 : errno;
}
#endif
