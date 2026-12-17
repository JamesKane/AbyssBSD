/* SPDX-License-Identifier: BSD-2-Clause */
/*
 * Watching folders for change (PHASE6 S5): inotify on Linux, kqueue on
 * FreeBSD. One descriptor serves any number of folders; it can be polled, so a
 * run loop wakes when something changes and sleeps otherwise.
 *
 * What is reported is "this folder changed" (entries came, went or were
 * renamed, or its own attributes changed), not what changed: the caller reads
 * the folder again, as it did when it polled the folder's modification time.
 */
#if defined(__linux__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif
#include <errno.h>
#include <fcntl.h>
#include <unistd.h>
#include "oto_platform.h"

#if defined(__linux__)
#include <sys/inotify.h>

int oto_watch_open(void) { return inotify_init1(IN_NONBLOCK | IN_CLOEXEC); }

int oto_watch_add(int fd, const char *path) {
    return inotify_add_watch(fd, path,
        IN_CREATE | IN_DELETE | IN_MOVED_FROM | IN_MOVED_TO | IN_MODIFY | IN_ATTRIB |
        IN_DELETE_SELF | IN_MOVE_SELF | IN_ONLYDIR);
}

int oto_watch_remove(int fd, int id) { return inotify_rm_watch(fd, id); }

long oto_watch_read(int fd, int *ids, size_t max) {
    _Alignas(struct inotify_event) char buf[4096];
    size_t n = 0;
    for (;;) {
        ssize_t r = read(fd, buf, sizeof buf);
        if (r < 0) {
            if (errno == EINTR) continue;
            if (errno == EAGAIN) break;
            return n ? (long)n : -1;
        }
        if (r == 0) break;
        for (char *p = buf; p < buf + r;) {
            struct inotify_event *e = (struct inotify_event *)p;
            p += sizeof *e + e->len;
            if (e->mask & IN_Q_OVERFLOW) continue;
            int seen = 0;
            for (size_t i = 0; i < n; i++) if (ids[i] == e->wd) { seen = 1; break; }
            if (!seen && n < max) ids[n++] = e->wd;
        }
        if (n == max) break;
    }
    return (long)n;
}

#elif defined(__FreeBSD__)
#include <sys/types.h>
#include <sys/event.h>
#include <sys/time.h>

int oto_watch_open(void) { return kqueue(); }

/* The id is the descriptor of the folder, which stays open as long as it is watched. NOTE_ATTRIB is left out on
 * purpose: reading a folder must never be what reports it changed. */
int oto_watch_add(int fd, const char *path) {
    int d = open(path, O_RDONLY | O_DIRECTORY | O_CLOEXEC);
    if (d < 0) return -1;
    struct kevent ev;
    EV_SET(&ev, d, EVFILT_VNODE, EV_ADD | EV_CLEAR,
           NOTE_WRITE | NOTE_EXTEND | NOTE_DELETE | NOTE_RENAME | NOTE_LINK, 0, NULL);
    if (kevent(fd, &ev, 1, NULL, 0, NULL) < 0) { int e = errno; close(d); errno = e; return -1; }
    return d;
}

int oto_watch_remove(int fd, int id) {
    struct kevent ev;
    EV_SET(&ev, id, EVFILT_VNODE, EV_DELETE, 0, 0, NULL);
    (void)kevent(fd, &ev, 1, NULL, 0, NULL);
    return close(id);
}

long oto_watch_read(int fd, int *ids, size_t max) {
    struct kevent evs[64];
    struct timespec none = { 0, 0 };
    size_t n = 0;
    for (;;) {
        int r = kevent(fd, NULL, 0, evs, 64, &none);
        if (r < 0) { if (errno == EINTR) continue; return n ? (long)n : -1; }
        if (r == 0) break;
        for (int i = 0; i < r; i++) {
            int id = (int)evs[i].ident, seen = 0;
            for (size_t j = 0; j < n; j++) if (ids[j] == id) { seen = 1; break; }
            if (!seen && n < max) ids[n++] = id;
        }
        if (r < 64 || n == max) break;
    }
    return (long)n;
}

#else
int oto_watch_open(void) { errno = ENOSYS; return -1; }
int oto_watch_add(int fd, const char *path) { (void)fd; (void)path; errno = ENOSYS; return -1; }
int oto_watch_remove(int fd, int id) { (void)fd; (void)id; errno = ENOSYS; return -1; }
long oto_watch_read(int fd, int *ids, size_t max) { (void)fd; (void)ids; (void)max; errno = ENOSYS; return -1; }
#endif
