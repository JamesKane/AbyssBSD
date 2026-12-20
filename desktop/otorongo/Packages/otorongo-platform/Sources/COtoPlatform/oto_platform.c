/*
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * See oto_platform.h. Process facts, and descriptor passing over unix
 * sockets. Imported from ADE's cplatform.c (e329b0c2^) with:
 *  - flags on oto_sendmsg_fds (MSG_EOR for SOCK_SEQPACKET records);
 *  - MSG_CMSG_CLOEXEC on receive, and truncation reported, not ignored;
 *  - peer credentials as uid + gid + pid (was uid only);
 *  - crypt(3) removed (it served ADE's installer).
 */
#if defined(__linux__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE     /* struct ucred (SO_PEERCRED); must precede every include */
#endif
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>
#include <sys/types.h>
#include <sys/socket.h>
#include <sys/uio.h>
#include "oto_platform.h"

/* ------------------------------------------------------------- process */

#if defined(__FreeBSD__)
#include <sys/sysctl.h>
#include <sys/rtprio.h>
#include <sys/ioctl.h>
#include <sys/soundcard.h>
#include <fcntl.h>

int oto_self_executable(char *buf, size_t len) {
    if (buf == NULL || len == 0) { errno = EINVAL; return -1; }
    int mib[4] = { CTL_KERN, KERN_PROC, KERN_PROC_PATHNAME, -1 };
    size_t sz = len;
    if (sysctl(mib, 4, buf, &sz, NULL, 0) != 0) return -1;
    if (sz == 0 || sz > len) { errno = ERANGE; return -1; }
    buf[len - 1] = '\0';                /* sysctl's string includes its NUL; be sure */
    size_t n = strnlen(buf, len);
    return n > 0 ? (int)n : -1;
}

static int mixer_request(unsigned long request, int *value) {
    int fd = open("/dev/mixer", O_RDWR | O_CLOEXEC);
    if (fd < 0) return -1;
    int r = ioctl(fd, request, value);
    int saved = errno;
    close(fd);
    errno = saved;
    return r < 0 ? -1 : 0;
}

int oto_mixer_volume(void) {
    int v = 0;
    if (mixer_request(SOUND_MIXER_READ_VOLUME, &v) != 0) return -1;
    return ((v & 0xff) + ((v >> 8) & 0xff)) / 2;
}

int oto_mixer_set_volume(int volume) {
    if (volume < 0 || volume > 100) { errno = EINVAL; return -1; }
    int v = volume | (volume << 8);
    return mixer_request(SOUND_MIXER_WRITE_VOLUME, &v);
}

int oto_executable_of(int pid, char *buf, size_t len) {
    if (buf == NULL || len == 0 || pid <= 0) { errno = EINVAL; return -1; }
    int mib[4] = { CTL_KERN, KERN_PROC, KERN_PROC_PATHNAME, pid };
    size_t sz = len;
    if (sysctl(mib, 4, buf, &sz, NULL, 0) != 0) return -1;
    buf[len - 1] = '\0';
    size_t n = strnlen(buf, len);
    if (n == 0) { errno = ENOENT; return -1; }
    return (int)n;
}

int oto_hardware_model(char *buf, size_t len) {
    if (buf == NULL || len == 0) { errno = EINVAL; return -1; }
    size_t sz = len;
    if (sysctlbyname("hw.model", buf, &sz, NULL, 0) != 0) return -1;
    buf[len - 1] = '\0';
    size_t n = strnlen(buf, len);
    return n > 0 ? (int)n : -1;
}

int oto_request_realtime(int priority) {
    if (priority < RTP_PRIO_MIN || priority > RTP_PRIO_MAX) { errno = EINVAL; return -1; }
    struct rtprio rtp;
    rtp.type = RTP_PRIO_REALTIME;
    rtp.prio = (u_short)priority;
    return rtprio(RTP_SET, 0, &rtp);
}

#elif defined(__linux__)
#include <sched.h>

int oto_self_executable(char *buf, size_t len) {
    if (buf == NULL || len == 0) { errno = EINVAL; return -1; }
    ssize_t n = readlink("/proc/self/exe", buf, len - 1);
    if (n <= 0) return -1;
    buf[n] = '\0';
    return (int)n;
}

int oto_executable_of(int pid, char *buf, size_t len) {
    if (buf == NULL || len == 0 || pid <= 0) { errno = EINVAL; return -1; }
    char link[32];
    snprintf(link, sizeof link, "/proc/%d/exe", pid);
    ssize_t n = readlink(link, buf, len - 1);
    if (n <= 0) return -1;
    buf[n] = '\0';
    return (int)n;
}

int oto_mixer_volume(void) {
    errno = ENOSYS;
    return -1;
}

int oto_mixer_set_volume(int volume) {
    (void)volume;
    errno = ENOSYS;
    return -1;
}

int oto_hardware_model(char *buf, size_t len) {
    (void)buf; (void)len;
    errno = ENOSYS;
    return -1;
}

int oto_request_realtime(int priority) {
    int max = sched_get_priority_max(SCHED_FIFO);
    if (priority < 0 || priority > 31 || max - priority < 1) { errno = EINVAL; return -1; }
    struct sched_param sp;
    memset(&sp, 0, sizeof sp);
    sp.sched_priority = max - priority;
    return sched_setscheduler(0, SCHED_FIFO, &sp);
}

#else
#error "COtoPlatform: unsupported platform"
#endif

/* ------------------------------------------------------ virtual terminals */

#if defined(__FreeBSD__)
#include <sys/consio.h>
#endif

int oto_vt_open(const char *path) {
    if (path == NULL) { errno = EINVAL; return -1; }
    /* No controlling terminal: opening a VT must not attach this process to it. */
    return open(path, O_RDWR | O_NOCTTY | O_CLOEXEC);
}

int oto_vt_activate(int fd, int vt) {
#if defined(__FreeBSD__)
    return ioctl(fd, VT_ACTIVATE, vt);
#else
    (void)fd; (void)vt;
    errno = ENOTTY;
    return -1;
#endif
}

int oto_vt_active(int fd) {
#if defined(__FreeBSD__)
    int vt = 0;
    if (ioctl(fd, VT_GETACTIVE, &vt) != 0) return -1;
    return vt;
#else
    (void)fd;
    errno = ENOTTY;
    return -1;
#endif
}

/* ------------------------------------------------- close-on-exec, at once */

/* pipe2 and accept4 set the flag in the same system call that makes the
 * descriptor: a fork on another thread between pipe() and fcntl() would
 * otherwise carry it into a child. Both exist on FreeBSD and Linux. */
int oto_pipe_cloexec(int fds[2]) {
    return pipe2(fds, O_CLOEXEC);
}

int oto_accept_cloexec(int sock) {
    int c;
    do {
        c = accept4(sock, NULL, NULL, SOCK_CLOEXEC);
    } while (c < 0 && errno == EINTR);
    return c;
}

/* --------------------------------------------------------------- sockets */

#ifdef MSG_NOSIGNAL
#define OTO_NOSIGNAL MSG_NOSIGNAL
#else
#define OTO_NOSIGNAL 0
#endif

long oto_sendmsg_fds(int sock, const void *buf, size_t len, const int *fds, int nfds, int flags) {
    if (buf == NULL || len == 0 || nfds < 0 || nfds > OTO_MAX_FDS || (nfds > 0 && fds == NULL)) {
        errno = EINVAL;
        return -1;
    }
    struct iovec iov = { .iov_base = (void *)buf, .iov_len = len };
    struct msghdr msg;
    memset(&msg, 0, sizeof msg);
    msg.msg_iov = &iov;
    msg.msg_iovlen = 1;

    union {
        struct cmsghdr align;
        char buf[CMSG_SPACE(sizeof(int) * OTO_MAX_FDS)];
    } control;

    if (nfds > 0) {
        memset(&control, 0, sizeof control);
        msg.msg_control = control.buf;
        msg.msg_controllen = CMSG_SPACE(sizeof(int) * (size_t)nfds);
        struct cmsghdr *c = CMSG_FIRSTHDR(&msg);
        c->cmsg_level = SOL_SOCKET;
        c->cmsg_type = SCM_RIGHTS;
        c->cmsg_len = CMSG_LEN(sizeof(int) * (size_t)nfds);
        memcpy(CMSG_DATA(c), fds, sizeof(int) * (size_t)nfds);
    }

    int f = OTO_NOSIGNAL | ((flags & OTO_MSG_EOR) ? MSG_EOR : 0);
    ssize_t n;
    do {
        n = sendmsg(sock, &msg, f);
    } while (n < 0 && errno == EINTR);
    return (long)n;
}

long oto_recvmsg_fds(int sock, void *buf, size_t len, int *fds, int max_fds,
                     int *nfds_out, int *truncated_out) {
    if (nfds_out != NULL) *nfds_out = 0;
    if (truncated_out != NULL) *truncated_out = 0;
    if (buf == NULL || len == 0 || max_fds < 0 || max_fds > OTO_MAX_FDS ||
        (max_fds > 0 && fds == NULL)) {
        errno = EINVAL;
        return -1;
    }
    struct iovec iov = { .iov_base = buf, .iov_len = len };
    /* Room for descriptors, and for other control data a peer may send with
     * them: on FreeBSD a D-Bus client sends SCM_CREDS (a struct cmsgcred, over
     * 80 bytes) with its first byte, and a buffer with room for descriptors
     * only comes back MSG_CTRUNC, which would end the connection. Those
     * messages are skipped below; only SCM_RIGHTS is kept. */
    union {
        struct cmsghdr align;
        char buf[CMSG_SPACE(sizeof(int) * OTO_MAX_FDS) + 1024];
    } control;
    memset(&control, 0, sizeof control);

    struct msghdr msg;
    memset(&msg, 0, sizeof msg);
    msg.msg_iov = &iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control.buf;
    msg.msg_controllen = sizeof control.buf;

    ssize_t n;
    do {
        n = recvmsg(sock, &msg, MSG_CMSG_CLOEXEC);
    } while (n < 0 && errno == EINTR);
    if (n < 0) return -1;

    int got = 0;
    for (struct cmsghdr *c = CMSG_FIRSTHDR(&msg); c != NULL; c = CMSG_NXTHDR(&msg, c)) {
        if (c->cmsg_level != SOL_SOCKET || c->cmsg_type != SCM_RIGHTS) continue;
        size_t payload = c->cmsg_len - CMSG_LEN(0);
        size_t count = payload / sizeof(int);
        for (size_t i = 0; i < count; i++) {
            int fd;
            memcpy(&fd, CMSG_DATA(c) + i * sizeof(int), sizeof(int));
            if (got < max_fds) fds[got++] = fd;
            else close(fd);         /* never leak a descriptor we will not hand back */
        }
    }
    if (nfds_out != NULL) *nfds_out = got;
    if (truncated_out != NULL && (msg.msg_flags & (MSG_TRUNC | MSG_CTRUNC)) != 0) *truncated_out = 1;
    return (long)n;
}

int oto_send_all(int sock, const void *buf, size_t len) {
    if (buf == NULL && len > 0) { errno = EINVAL; return -1; }
    const char *p = (const char *)buf;
    size_t off = 0;
    while (off < len) {
        ssize_t n = send(sock, p + off, len - off, OTO_NOSIGNAL);
        if (n < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        if (n == 0) { errno = EPIPE; return -1; }
        off += (size_t)n;
    }
    return 0;
}

int oto_socket_nosigpipe(int sock) {
#ifdef SO_NOSIGPIPE
    int on = 1;
    return setsockopt(sock, SOL_SOCKET, SO_NOSIGPIPE, &on, sizeof on);
#else
    (void)sock;
    return 0;
#endif
}

/* ------------------------------------------------------ peer credentials */

#if defined(__FreeBSD__)
#include <sys/ucred.h>
#include <sys/un.h>

int oto_peer_cred(int sock, unsigned int *uid, unsigned int *gid, int *pid) {
    struct xucred xu;
    socklen_t len = sizeof xu;
    memset(&xu, 0, sizeof xu);
    if (getsockopt(sock, SOL_LOCAL, LOCAL_PEERCRED, &xu, &len) != 0) return -1;
    if (len != sizeof xu || xu.cr_version != XUCRED_VERSION) { errno = EINVAL; return -1; }
    if (uid != NULL) *uid = (unsigned int)xu.cr_uid;
    if (gid != NULL) *gid = xu.cr_ngroups > 0 ? (unsigned int)xu.cr_groups[0] : 0;
    if (pid != NULL) *pid = xu.cr_pid > 0 ? (int)xu.cr_pid : -1;
    return 0;
}

#else

int oto_peer_cred(int sock, unsigned int *uid, unsigned int *gid, int *pid) {
    struct ucred cred;
    socklen_t len = sizeof cred;
    if (getsockopt(sock, SOL_SOCKET, SO_PEERCRED, &cred, &len) != 0) return -1;
    if (len != sizeof cred) { errno = EINVAL; return -1; }
    if (uid != NULL) *uid = (unsigned int)cred.uid;
    if (gid != NULL) *gid = (unsigned int)cred.gid;
    if (pid != NULL) *pid = cred.pid > 0 ? (int)cred.pid : -1;
    return 0;
}

#endif
