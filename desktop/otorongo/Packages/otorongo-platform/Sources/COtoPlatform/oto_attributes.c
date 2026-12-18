/* SPDX-License-Identifier: BSD-2-Clause
 *
 * Carrying a file's attributes and access list to a copy of it (PHASE4 S5.6,
 * for a move between volumes). See oto_platform.h.
 */
#define _GNU_SOURCE
#include <errno.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <sys/types.h>
#include "oto_platform.h"

/* The Finder's own say where an icon is in a folder: not the copy's. */
#define OWN_PREFIX "otorongo."
#define LIST_LIMIT (64 * 1024)
#define VALUE_LIMIT (1024 * 1024)

static int unsupported(int error) { return error == ENOTSUP || error == EOPNOTSUPP; }

#if defined(__FreeBSD__)
#include <sys/extattr.h>
#include <sys/acl.h>

int oto_copy_xattrs(const char *from, const char *to) {
    ssize_t size = extattr_list_link(from, EXTATTR_NAMESPACE_USER, NULL, 0);
    if (size < 0) return unsupported(errno) ? 0 : errno;
    if (size == 0) return 0;
    if (size > LIST_LIMIT) return E2BIG;
    unsigned char *list = malloc((size_t)size);
    char *value = malloc(VALUE_LIMIT);
    int result = 0;
    if (!list || !value) result = ENOMEM;
    ssize_t got = result ? 0 : extattr_list_link(from, EXTATTR_NAMESPACE_USER, list, (size_t)size);
    if (got < 0) result = errno;
    /* Each name is its length in a byte, then its bytes. */
    for (ssize_t at = 0; !result && at < got; at += 1 + list[at]) {
        char name[256];
        size_t n = list[at];
        /* A list cut short has names that weren't carried. */
        if (at + 1 + (ssize_t)n > got) {
            result = EIO;
            break;
        }
        memcpy(name, list + at + 1, n);
        name[n] = 0;
        if (strncmp(name, OWN_PREFIX, strlen(OWN_PREFIX)) == 0) continue;
        ssize_t length = extattr_get_link(from, EXTATTR_NAMESPACE_USER, name, NULL, 0);
        if (length < 0) result = errno;
        else if (length > VALUE_LIMIT) result = E2BIG;
        else if (extattr_get_link(from, EXTATTR_NAMESPACE_USER, name, value, (size_t)length) != length) result = EIO;
        else if (extattr_set_link(to, EXTATTR_NAMESPACE_USER, name, value, (size_t)length) != length)
            result = errno ? errno : ENOSPC;
    }
    free(list);
    free(value);
    return result;
}

/* One list of `type`, where it says more than the mode does. */
static int copy_list(const char *from, const char *to, acl_type_t type) {
    acl_t acl = acl_get_link_np(from, type);
    if (!acl) return unsupported(errno) || errno == EINVAL ? 0 : errno;
    int says = 1, result = 0;
    if (type == ACL_TYPE_DEFAULT) {
        acl_entry_t entry;
        says = acl_get_entry(acl, ACL_FIRST_ENTRY, &entry) == 1;
    } else {
        int trivial = 0;
        if (acl_is_trivial_np(acl, &trivial) == 0) says = !trivial;
    }
    if (says && acl_set_link_np(to, type, acl) != 0) result = errno;
    acl_free(acl);
    return result;
}

int oto_copy_acl(const char *from, const char *to, int is_directory) {
    if (lpathconf(from, _PC_ACL_NFS4) > 0) return copy_list(from, to, ACL_TYPE_NFS4);
    if (lpathconf(from, _PC_ACL_EXTENDED) <= 0) return 0;
    int result = copy_list(from, to, ACL_TYPE_ACCESS);
    if (!result && is_directory) result = copy_list(from, to, ACL_TYPE_DEFAULT);
    return result;
}
#else
#include <sys/xattr.h>

/* Copy those of `from`'s attributes whose names `wanted` takes. */
static int copy_named(const char *from, const char *to, int (*wanted)(const char *)) {
    char *list = malloc(LIST_LIMIT);
    char *value = malloc(VALUE_LIMIT);
    int result = 0;
    ssize_t size = 0;
    if (!list || !value) result = ENOMEM;
    else if ((size = llistxattr(from, list, LIST_LIMIT)) < 0) result = unsupported(errno) ? 0 : errno;
    /* Each name ends in a NUL. */
    for (char *name = list; !result && size > 0 && name < list + size; name += strlen(name) + 1) {
        if (!wanted(name)) continue;
        ssize_t length = lgetxattr(from, name, value, VALUE_LIMIT);
        if (length < 0) result = errno;
        else if (lsetxattr(to, name, value, (size_t)length, 0) != 0) {
            /* An NFSv4 client lists its list for every file, whatever it
             * says: where none can be kept, that alone isn't a loss. */
            if (!(strcmp(name, "system.nfs4_acl") == 0 && unsupported(errno))) result = errno;
        }
    }
    free(list);
    free(value);
    return result;
}

static int is_the_users(const char *name) {
    return strncmp(name, "user.", 5) == 0 && strncmp(name + 5, OWN_PREFIX, strlen(OWN_PREFIX)) != 0;
}

/* POSIX's lists, and NFSv4's where Linux shows them. */
static int is_a_list(const char *name) {
    return strncmp(name, "system.posix_acl_", 17) == 0 || strcmp(name, "system.nfs4_acl") == 0;
}

int oto_copy_xattrs(const char *from, const char *to) { return copy_named(from, to, is_the_users); }

int oto_copy_acl(const char *from, const char *to, int is_directory) {
    (void)is_directory;
    return copy_named(from, to, is_a_list);
}
#endif
