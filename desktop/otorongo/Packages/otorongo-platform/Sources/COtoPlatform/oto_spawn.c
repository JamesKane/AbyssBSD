/*
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * See oto_platform.h. **Every fork in Otorongo is in this file.**
 *
 * The rule (ADE HANDOFF §2.25): after fork, the child of a multi-threaded
 * process may call only async-signal-safe functions until it execs. Another
 * thread may have held the allocator's lock, or stdio's, at the instant of
 * the fork, and the child inherits that lock held by a thread that does not
 * exist in it.
 *
 * **And no function may be bound for the first time there.** A call into a
 * shared library is looked up on its first use, under the runtime linker's
 * lock, which another thread may have held at the fork. FreeBSD 15.1's libc,
 * libthr and libsys are not linked to bind at load, so even a call POSIX
 * calls async-signal-safe can hang a child before it execs: seen
 * 2026-11-30, lsd's launch with both children stopped in ld-elf's lock, one
 * at its first syscall() and one at its first write(). So a child calls only
 * _Fork and syscall(2), the latter through the child_* helpers below, and
 * every parent calls bind_for_children() first, which uses syscall() once
 * succeeding and once failing (the failure's way to errno is bound too) and
 * reads errno. memset is not called there: what must be zero is static.
 * _Fork's own way through libc is not ours to bind; the same failures showed
 * both of its uses getting through.
 *
 * argv, envp and the absolute path are built by the Swift caller before the
 * fork.
 *
 * Every child closes every descriptor above 2 before it execs
 * (child_close_from). Otorongo's own descriptors are made close-on-exec in
 * the call that creates them (pipe2, accept4, MSG_CMSG_CLOEXEC, O_CLOEXEC),
 * but a library in the same process may not be so careful.
 *
 * Children are made with _Fork (POSIX.1-2024), not fork. fork runs atfork
 * handlers, and POSIX.1-2024 no longer lists fork as async-signal-safe;
 * _Fork runs none and is listed. A child that only execs needs no handlers.
 * FreeBSD's pdfork(2) is a plain system call, with no handlers either.
 *
 * Imported from ADE's cproc.c and cplatform.c (e329b0c2^) with:
 *  - spawn-as-user removed: setusercontext(3) reads login.conf and
 *    allocates, so it must never run between fork and exec in a threaded
 *    process. loginwindow will exec a single-threaded helper instead;
 *  - run-and-wait removed: Spawn.run (posix_spawn) covers it;
 *  - detached spawning moved here from Swift, where ADE forked in Swift.
 */
#if defined(__linux__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <spawn.h>
#include <stdlib.h>
#include <string.h>
#include <termios.h>
#include <unistd.h>
#include <sys/ioctl.h>
#include <sys/types.h>
#include <sys/wait.h>
#include "oto_platform.h"

#include <sys/syscall.h>
#if defined(__FreeBSD__)
#include <sys/procdesc.h>
#endif

/*
 * Signal state in a child, by raw system call.
 *
 * Found in P1.2: libc's sigaction(2) and sigprocmask(2) wrappers are not
 * safe in a _Fork child even though POSIX lists them as async-signal-safe.
 * glibc's sigaction takes an internal rwlock, and FreeBSD's libthr wraps
 * both calls with its own locking. _Fork runs no atfork handlers to reset
 * those locks, so a child forked while another thread was inside
 * sigaction deadlocks before exec (seen on Linux: the pty child, while a
 * test installed the signal pipe in parallel). Exec already resets caught
 * handlers to SIG_DFL, but SIG_IGN and the blocked mask survive it, so every
 * child resets every signal to SIG_DFL and unblocks all of them through the
 * kernel directly.
 */
#if defined(__linux__)
struct oto_kernel_sigaction {   /* the kernel's struct, not libc's (x86_64, aarch64) */
    void (*handler)(int);
    unsigned long flags;
    void (*restorer)(void);
    unsigned long mask;
};
#endif

static void child_default_signals(void) {
#if defined(__linux__)
    /* All zero: SIG_DFL, no flags, an empty mask. */
    static const struct oto_kernel_sigaction ksa;
    for (int sig = 1; sig < 65; sig++) {
        if (sig == SIGKILL || sig == SIGSTOP) continue;
        (void)syscall(SYS_rt_sigaction, sig, &ksa, NULL, sizeof ksa.mask);
    }
    static const unsigned long none;
    (void)syscall(SYS_rt_sigprocmask, SIG_SETMASK, &none, NULL, sizeof none);
#elif defined(__FreeBSD__)
    static const struct sigaction sa;   /* all zero: SIG_DFL, an empty mask */
    for (int sig = 1; sig < _SIG_MAXSIG; sig++) {
        if (sig == SIGKILL || sig == SIGSTOP) continue;
        (void)syscall(SYS_sigaction, sig, &sa, NULL);
    }
    static const sigset_t none;
    (void)syscall(SYS_sigprocmask, SIG_SETMASK, &none, NULL);
#endif
}

/* What a child does, each by system call alone (see the top of the file). */

static void bind_for_children(void) {
    (void)syscall(SYS_getpid);
    volatile long failed = syscall(SYS_close, -1);
    volatile int why = errno;
    (void)failed;
    (void)why;
}

_Noreturn static void child_exit(int code) {
#if defined(__linux__)
    for (;;) (void)syscall(SYS_exit_group, code);
#else
    for (;;) (void)syscall(SYS_exit, code);
#endif
}

/* As dup2(2): the same descriptor twice is left as it is. */
static int child_dup2(int from, int to) {
#if defined(__linux__)
    if (from == to) return to;          /* aarch64 has no dup2, only dup3 */
    return (int)syscall(SYS_dup3, from, to, 0);
#else
    return (int)syscall(SYS_dup2, from, to);
#endif
}

static int child_fcntl(int fd, int command, long argument) {
    return (int)syscall(SYS_fcntl, fd, command, argument);
}

static int child_setsid(void) { return (int)syscall(SYS_setsid); }

static int child_chdir(const char *path) { return (int)syscall(SYS_chdir, path); }

static void child_execve(const char *path, char *const argv[], char *const envp[]) {
    (void)syscall(SYS_execve, path, argv, envp);
}

/*
 * Close every descriptor from `low` up, in a child, by raw system call:
 * close_range(2) on FreeBSD 13+ and Linux 5.9+. On a kernel without it,
 * close them one by one (close is async-signal-safe).
 */
#if defined(__linux__) && !defined(SYS_close_range)
#define SYS_close_range 436     /* the same number on every Linux architecture */
#endif

static void child_close_from(int low) {
    if (syscall(SYS_close_range, (unsigned int)low, ~0U, 0) == 0) return;
    for (int fd = low; fd < 4096; fd++) (void)syscall(SYS_close, fd);
}

/* ------------------------------------------------------------ signal pipe */

/* The write end is read by the handler, so it is a sig_atomic_t. It is set
 * before any handler that reads it is installed, and never changes after. */
static volatile sig_atomic_t g_sig_write = -1;
static int g_sig_read = -1;
static pthread_mutex_t g_sig_lock = PTHREAD_MUTEX_INITIALIZER;

static void oto_signal_handler(int sig) {
    int saved = errno;
    unsigned char b = (unsigned char)sig;
    ssize_t n;
    do {
        n = write((int)g_sig_write, &b, 1);
    } while (n < 0 && errno == EINTR);
    (void)n;
    errno = saved;
}

int oto_signal_pipe(const int *sigs, int count) {
    enum { MAX_SIGNALS = 64 };
    if (sigs == NULL || count <= 0 || count > MAX_SIGNALS) { errno = EINVAL; return -1; }
    pthread_mutex_lock(&g_sig_lock);
    int made = 0;
    if (g_sig_read < 0) {
        int p[2];
        if (pipe2(p, O_CLOEXEC) != 0) { pthread_mutex_unlock(&g_sig_lock); return -1; }
        /* Drop a signal rather than block inside a handler if the reader is far behind. */
        int fl = fcntl(p[1], F_GETFL);
        if (fl < 0 || fcntl(p[1], F_SETFL, fl | O_NONBLOCK) != 0) {
            int e = errno;
            close(p[0]);
            close(p[1]);
            pthread_mutex_unlock(&g_sig_lock);
            errno = e;
            return -1;
        }
        g_sig_read = p[0];
        g_sig_write = p[1];
        made = 1;
    }
    struct sigaction old[MAX_SIGNALS];
    for (int i = 0; i < count; i++) {
        struct sigaction sa;
        memset(&sa, 0, sizeof sa);
        sigemptyset(&sa.sa_mask);
        sa.sa_flags = SA_RESTART;
        sa.sa_handler = oto_signal_handler;
        if (sigaction(sigs[i], &sa, &old[i]) != 0) {
            /* Put back what this call changed, and leave nothing half made. */
            int e = errno;
            for (int j = i - 1; j >= 0; j--) (void)sigaction(sigs[j], &old[j], NULL);
            if (made) {
                close(g_sig_read);
                close((int)g_sig_write);
                g_sig_read = -1;
                g_sig_write = -1;
            }
            pthread_mutex_unlock(&g_sig_lock);
            errno = e;
            return -1;
        }
    }
    int fd = g_sig_read;
    pthread_mutex_unlock(&g_sig_lock);
    return fd;
}

/* ---------------------------------------------------------- supervised */

int oto_child_exit_events(void) {
#if defined(__FreeBSD__)
    return POLLHUP;
#else
    return POLLIN;
#endif
}

static int valid(const char *path, char *const argv[], char *const envp[]) {
    if (path == NULL || path[0] != '/' || argv == NULL || argv[0] == NULL || envp == NULL) {
        errno = EINVAL;
        return 0;
    }
    return 1;
}

/* Fill *out for a child just forked: FreeBSD's pdfork descriptor `pd`, or on
 * Linux a pidfd opened now (the pid stays valid, a zombie at worst, until it
 * is reaped). On failure the child is killed and reaped, and -1 returned. */
static int child_handle(pid_t pid, int pd, oto_child *out) {
#if defined(__FreeBSD__)
    out->fd = pd;
#else
    (void)pd;
    int pidfd = (int)syscall(SYS_pidfd_open, pid, 0);
    if (pidfd < 0) {
        int e = errno;
        kill(pid, SIGKILL);
        while (waitpid(pid, NULL, 0) < 0 && errno == EINTR) {}
        errno = e;
        return -1;
    }
    (void)fcntl(pidfd, F_SETFD, FD_CLOEXEC);
    out->fd = pidfd;
#endif
    out->pid = (int)pid;
    return 0;
}

int oto_child_spawn(const char *path, char *const argv[], char *const envp[],
                    int stdout_fd, const int *pass_fds, int pass_count,
                    oto_child *out) {
    if (out == NULL || !valid(path, argv, envp) || pass_count < 0 ||
        pass_count > OTO_MAX_PASSED || (pass_count > 0 && pass_fds == NULL)) {
        errno = EINVAL;
        return -1;
    }
    for (int i = 0; i < pass_count; i++) {
        if (pass_fds[i] < 3) {
            errno = EINVAL;
            return -1;
        }
    }
    out->fd = -1;
    out->pid = -1;
    bind_for_children();
#if defined(__FreeBSD__)
    int pd = -1;
    pid_t pid = pdfork(&pd, PD_CLOEXEC);
#else
    pid_t pid = _Fork();
#endif
    if (pid < 0) return -1;
    if (pid == 0) {
        /* CHILD: async-signal-safe calls only. A clean signal state: exec
         * keeps the mask and SIG_IGN, and the spawning thread may block
         * SIGTERM (found in P1.2: such a child could not be terminated). */
        child_default_signals();
        if (stdout_fd >= 0) {
            /* dup2(fd, fd) leaves close-on-exec set: clear it by hand. */
            if (stdout_fd != 1) (void)child_dup2(stdout_fd, 1); else (void)child_fcntl(1, F_SETFD, 0);
            if (stdout_fd != 2) (void)child_dup2(stdout_fd, 2); else (void)child_fcntl(2, F_SETFD, 0);
        }
        /* The passed descriptors become 3, 4, ..., without close-on-exec.
         * A source may sit where an earlier one is about to go, so first
         * copy every source above the whole target range (fcntl is
         * async-signal-safe, and the array is on the stack), then dup2 each
         * copy into place: a copy never equals its target, so dup2 always
         * clears close-on-exec. The copies go with child_close_from. A
         * child that cannot arrange them must not run with wrong ones. */
        int above = 3 + pass_count;
        int copy[OTO_MAX_PASSED];
        for (int i = 0; i < pass_count; i++) {
            copy[i] = child_fcntl(pass_fds[i], F_DUPFD, above);
            if (copy[i] < 0) child_exit(126);
        }
        for (int i = 0; i < pass_count; i++) {
            if (child_dup2(copy[i], 3 + i) < 0) child_exit(126);
        }
        child_close_from(above);
        child_execve(path, argv, envp);
        child_exit(127);
    }
#if defined(__FreeBSD__)
    return child_handle(pid, pd, out);
#else
    return child_handle(pid, -1, out);
#endif
}

int oto_child_signal(const oto_child *c, int sig) {
    if (c == NULL || c->fd < 0) { errno = EINVAL; return -1; }
#if defined(__FreeBSD__)
    return pdkill(c->fd, sig);
#else
    if (c->pid <= 0) { errno = ESRCH; return -1; }
    return kill((pid_t)c->pid, sig);
#endif
}

int oto_child_reap(oto_child *c, int *status) {
    if (c == NULL) { errno = EINVAL; return -1; }
    if (status != NULL) *status = 0;
    if (c->fd < 0) return 0;            /* already reaped */
    pid_t pid = (pid_t)c->pid;
    /* Wait first, then close. FreeBSD 15.1: closing a pdfork descriptor
     * makes the kernel reap the child (and SIGKILL it if it is running), so
     * a waitpid after the close finds no child and the status is lost
     * (measured in P1.2; ADE's HANDOFF §2.108 said a zombie was left). */
    int st = 0;
    pid_t r;
    do {
        r = waitpid(pid, &st, 0);
    } while (r < 0 && errno == EINTR);
    int e = errno;
    close(c->fd);
    c->fd = -1;
    c->pid = -1;
    if (r < 0) { errno = e; return -1; }
    if (status != NULL) *status = st;
    return 0;
}

void oto_child_release(oto_child *c) {
    if (c == NULL || c->fd < 0) return;
    /* End the child, then wait for it, on both systems. A pidfd's close does
     * neither; and FreeBSD's pdfork descriptor did both when it closed on 15.1
     * (P1.2) but does not on 15.2 (the zombie stays, a running child lives on:
     * found by T5's jail run, where closing a Terminal window must end its
     * shell). Doing it ourselves is right on either. */
    (void)kill((pid_t)c->pid, SIGKILL);
    while (waitpid((pid_t)c->pid, NULL, 0) < 0 && errno == EINTR) {}
    close(c->fd);
    c->fd = -1;
    c->pid = -1;
}

/* -------------------------------------------------------------- detached */

/* Read exactly `n` bytes: n, fewer at end of file, or -1. */
static ssize_t read_whole(int fd, void *buf, size_t n) {
    size_t got = 0;
    while (got < n) {
        ssize_t r = read(fd, (char *)buf + got, n - got);
        if (r < 0 && errno == EINTR) continue;
        if (r < 0) return -1;
        if (r == 0) break;
        got += (size_t)r;
    }
    return (ssize_t)got;
}

/* What the grandchild and the middle child say down the report pipe: each in
 * one write, far below PIPE_BUF, so they never mix. */
struct oto_report {
    int kind;       /* 0: the grandchild's pid; 1: why it did not exec */
    int value;
};

static void child_report(int fd, int kind, int value) {
    struct oto_report r = { kind, value };
    while (syscall(SYS_write, fd, &r, sizeof r) < 0 && errno == EINTR) {}
}

int oto_spawn_detached(const char *path, char *const argv[], char *const envp[], const char *cwd,
                       int *pid_out) {
    if (!valid(path, argv, envp)) return -1;
    /* Close-on-exec: the end of the file is the news that the exec worked. */
    int report[2];
    if (pipe2(report, O_CLOEXEC) < 0) return -1;
    bind_for_children();
    pid_t middle = _Fork();
    if (middle < 0) {
        int e = errno;
        close(report[0]);
        close(report[1]);
        errno = e;
        return -1;
    }
    if (middle == 0) {
        /* MIDDLE CHILD: fork once more and leave, so the grandchild is
         * reparented to init and nobody has to wait for it. */
        pid_t g = _Fork();
        if (g == 0) {
            child_default_signals();
            (void)child_setsid();
            /* The report keeps one descriptor, 3, still close-on-exec. */
            int fd = report[1];
            if (fd != 3) {
                if (child_dup2(fd, 3) < 0) child_exit(127);
                fd = 3;
            }
            (void)child_fcntl(fd, F_SETFD, FD_CLOEXEC);
            child_close_from(4);
            if (cwd != NULL && child_chdir(cwd) < 0) {
                child_report(fd, 1, errno);
                child_exit(127);
            }
            child_execve(path, argv, envp);
            child_report(fd, 1, errno);
            child_exit(127);
        }
        if (g > 0) child_report(report[1], 0, (int)g);
        child_exit(g < 0 ? 1 : 0);
    }
    close(report[1]);
    int pid = -1, failure = 0;
    struct oto_report r;
    /* To the end: the grandchild's copy closes when it execs or exits. */
    while (read_whole(report[0], &r, sizeof r) == (ssize_t)sizeof r) {
        if (r.kind == 0) pid = r.value;
        else failure = r.value;
    }
    close(report[0]);
    int st = 0;
    while (waitpid(middle, &st, 0) < 0) {
        if (errno != EINTR) return -1;
    }
    if (!WIFEXITED(st) || WEXITSTATUS(st) != 0 || pid < 0) { errno = EAGAIN; return -1; }
    if (failure != 0) { errno = failure; return -1; }
    if (pid_out != NULL) *pid_out = pid;
    return 0;
}

/* -------------------------------------------------------- pseudo-terminal */

/* The slave's name. ptsname's buffer is static, so this is for one thread at
 * a time (Terminal's main thread); the spawner above copies at once. */
int oto_pty_name(int master, char *buf, size_t len) {
    const char *name = ptsname(master);
    if (name == NULL) return -1;
    if (buf == NULL || strlen(name) >= len) { errno = ENAMETOOLONG; return -1; }
    memcpy(buf, name, strlen(name) + 1);
    return 0;
}

int oto_pty_resize(int master, unsigned short rows, unsigned short cols) {
    struct winsize ws;
    memset(&ws, 0, sizeof ws);
    ws.ws_row = rows;
    ws.ws_col = cols;
    return ioctl(master, TIOCSWINSZ, &ws);
}

int oto_pty_spawn(const char *path, char *const argv[], char *const envp[], const char *cwd,
                  unsigned short rows, unsigned short cols, int *master_out, oto_child *out) {
    if (master_out == NULL || out == NULL || !valid(path, argv, envp)) { errno = EINVAL; return -1; }
    out->fd = -1;
    out->pid = -1;
    int master = posix_openpt(O_RDWR | O_NOCTTY | O_CLOEXEC);
    if (master < 0) return -1;
    if (grantpt(master) < 0 || unlockpt(master) < 0) { int e = errno; close(master); errno = e; return -1; }
    /* ptsname's buffer is static and the child may not call it: copy now. */
    char slave[128];
    const char *name = ptsname(master);
    if (name == NULL || strlen(name) >= sizeof slave) { close(master); errno = ENAMETOOLONG; return -1; }
    memcpy(slave, name, strlen(name) + 1);
    if (oto_pty_resize(master, rows, cols) < 0) { int e = errno; close(master); errno = e; return -1; }
    /* Open the slave before the fork, and the child keeps this descriptor.
     * FreeBSD discards what reaches the master while nobody has the slave
     * open, so a child opening its own lost early input (ADE, P15.4a). */
    int s = open(slave, O_RDWR | O_NOCTTY | O_CLOEXEC);
    if (s < 0) { int e = errno; close(master); errno = e; return -1; }

    /* The child waits until we have closed our slave. A session leader that
     * exits revokes its terminal, and a revoke throws away output the master
     * has not read, however many descriptors still have the slave open: a
     * program that ends before this process closes `s` (a few milliseconds
     * on a busy machine) would lose what it printed. Stock FreeBSD does the
     * same. The child holds the read end, we close the write end after `s`,
     * and it sees the end of the pipe. */
    int gate[2];
    if (pipe2(gate, O_CLOEXEC) < 0) { int e = errno; close(s); close(master); errno = e; return -1; }
    /* Out of the way of descriptors 0 to 2, which the child fills in. */
    for (int i = 0; i < 2; i++) {
        if (gate[i] >= 3) continue;
        int moved = fcntl(gate[i], F_DUPFD_CLOEXEC, 3);
        if (moved < 0) { int e = errno; close(gate[0]); close(gate[1]); close(s); close(master); errno = e; return -1; }
        close(gate[i]);
        gate[i] = moved;
    }

    int pd = -1;
    bind_for_children();
#if defined(__FreeBSD__)
    pid_t pid = pdfork(&pd, PD_CLOEXEC);
#else
    pid_t pid = _Fork();
#endif
    if (pid < 0) { int e = errno; close(gate[0]); close(gate[1]); close(s); close(master); errno = e; return -1; }
    if (pid == 0) {
        /* CHILD: async-signal-safe calls only. Signals back to their
         * defaults and unblocked: an ignored disposition survives exec, and
         * a shell that inherits SIGINT ignored cannot un-ignore it. */
        (void)syscall(SYS_close, gate[1]);
        child_default_signals();
        if (child_setsid() < 0) child_exit(126);
        if (syscall(SYS_ioctl, s, (unsigned long)TIOCSCTTY, 0) < 0) child_exit(126);
        /* dup2 clears close-on-exec on the copy, but dup2(s, s) does nothing
         * and leaves it set: a slave that is already 0, 1 or 2 is cleared by
         * hand. */
        for (int i = 0; i <= 2; i++) {
            if (s == i) {
                if (child_fcntl(i, F_SETFD, 0) < 0) child_exit(126);
            } else if (child_dup2(s, i) < 0) {
                child_exit(126);
            }
        }
        {
            /* Until the parent closes its end: the read returns 0 then. */
            char byte;
            long r;
            do { r = syscall(SYS_read, gate[0], &byte, 1); } while (r < 0 && errno == EINTR);
        }
        child_close_from(3);
        if (cwd != NULL) (void)child_chdir(cwd);
        child_execve(path, argv, envp);
        child_exit(127);
    }
    close(s);
    close(gate[0]);
    close(gate[1]);
    if (child_handle(pid, pd, out) != 0) { int e = errno; close(master); errno = e; return -1; }
    int fl = fcntl(master, F_GETFL);
    if (fl >= 0) (void)fcntl(master, F_SETFL, fl | O_NONBLOCK);
    *master_out = master;
    return 0;
}

/* ------------------------------------------------------------ posix_spawn */

int oto_spawn_file_actions_closefrom(posix_spawn_file_actions_t *fa, int lowfd) {
#if defined(__FreeBSD__) || \
    (defined(__GLIBC__) && (__GLIBC__ > 2 || (__GLIBC__ == 2 && __GLIBC_MINOR__ >= 34)))
    return posix_spawn_file_actions_addclosefrom_np(fa, lowfd);
#else
    (void)fa;
    (void)lowfd;
    return ENOSYS;
#endif
}
