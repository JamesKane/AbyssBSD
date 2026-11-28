/*
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * See oto_platform.h. **Every fork in Otorongo is in this file.**
 *
 * The rule (ADE HANDOFF §2.25): after fork, the child of a multi-threaded
 * process may call only async-signal-safe functions until it execs. Another
 * thread may have held the allocator's lock, or stdio's, at the instant of
 * the fork, and the child inherits that lock held by a thread that does not
 * exist in it. So each child below calls only: _Fork, setsid, dup2, close,
 * chdir, ioctl, execve, _exit, and the raw sigaction/sigprocmask system
 * calls (child_default_signals explains why not libc's wrappers). argv, envp and the
 * absolute path are built by the Swift caller before the fork.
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
#include <signal.h>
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
    struct oto_kernel_sigaction ksa;
    memset(&ksa, 0, sizeof ksa);
    ksa.handler = SIG_DFL;
    for (int sig = 1; sig < 65; sig++) {
        if (sig == SIGKILL || sig == SIGSTOP) continue;
        (void)syscall(SYS_rt_sigaction, sig, &ksa, NULL, sizeof ksa.mask);
    }
    unsigned long none = 0;
    (void)syscall(SYS_rt_sigprocmask, SIG_SETMASK, &none, NULL, sizeof none);
#elif defined(__FreeBSD__)
    struct sigaction sa;
    memset(&sa, 0, sizeof sa);
    sa.sa_handler = SIG_DFL;
    for (int sig = 1; sig < _SIG_MAXSIG; sig++) {
        if (sig == SIGKILL || sig == SIGSTOP) continue;
        (void)syscall(SYS_sigaction, sig, &sa, NULL);
    }
    sigset_t none;
    memset(&none, 0, sizeof none);
    (void)syscall(SYS_sigprocmask, SIG_SETMASK, &none, NULL);
#endif
}

/* ------------------------------------------------------------ signal pipe */

static int g_sig_pipe[2] = { -1, -1 };

static void oto_signal_handler(int sig) {
    int saved = errno;
    unsigned char b = (unsigned char)sig;
    ssize_t n;
    do {
        n = write(g_sig_pipe[1], &b, 1);
    } while (n < 0 && errno == EINTR);
    (void)n;
    errno = saved;
}

int oto_signal_pipe(const int *sigs, int count) {
    if (sigs == NULL || count <= 0) { errno = EINVAL; return -1; }
    if (g_sig_pipe[0] >= 0) {
        close(g_sig_pipe[0]);
        close(g_sig_pipe[1]);
        g_sig_pipe[0] = g_sig_pipe[1] = -1;
    }
    if (pipe(g_sig_pipe) != 0) return -1;
    for (int i = 0; i < 2; i++) (void)fcntl(g_sig_pipe[i], F_SETFD, FD_CLOEXEC);
    /* Drop a signal rather than block inside a handler if the reader is far behind. */
    (void)fcntl(g_sig_pipe[1], F_SETFL, O_NONBLOCK);
    for (int i = 0; i < count; i++) {
        struct sigaction sa;
        memset(&sa, 0, sizeof sa);
        sigemptyset(&sa.sa_mask);
        sa.sa_flags = SA_RESTART;
        sa.sa_handler = oto_signal_handler;
        if (sigaction(sigs[i], &sa, NULL) != 0) return -1;
    }
    return g_sig_pipe[0];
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

int oto_child_spawn(const char *path, char *const argv[], char *const envp[],
                    int stdout_fd, oto_child *out) {
    if (out == NULL || !valid(path, argv, envp)) { errno = EINVAL; return -1; }
    out->fd = -1;
    out->pid = -1;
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
            dup2(stdout_fd, 1);
            dup2(stdout_fd, 2);
        }
        execve(path, argv, envp);
        _exit(127);
    }
#if defined(__FreeBSD__)
    out->fd = pd;
#else
    /* The pid stays valid (a zombie at worst) until oto_child_reap. */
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
#if defined(__FreeBSD__)
    /* The kernel kills a running child and reaps it when its last process
     * descriptor closes: nothing to wait for. */
    close(c->fd);
#else
    /* A pidfd's close does neither: end the child, then wait for it. */
    (void)kill((pid_t)c->pid, SIGKILL);
    while (waitpid((pid_t)c->pid, NULL, 0) < 0 && errno == EINTR) {}
    close(c->fd);
#endif
    c->fd = -1;
    c->pid = -1;
}

/* -------------------------------------------------------------- detached */

int oto_spawn_detached(const char *path, char *const argv[], char *const envp[]) {
    if (!valid(path, argv, envp)) return -1;
    pid_t middle = _Fork();
    if (middle < 0) return -1;
    if (middle == 0) {
        /* MIDDLE CHILD: fork once more and leave, so the grandchild is
         * reparented to init and nobody has to wait for it. */
        pid_t g = _Fork();
        if (g == 0) {
            child_default_signals();
            (void)setsid();
            execve(path, argv, envp);
            _exit(127);
        }
        _exit(g < 0 ? 1 : 0);
    }
    int st = 0;
    while (waitpid(middle, &st, 0) < 0) {
        if (errno != EINTR) return -1;
    }
    if (!WIFEXITED(st) || WEXITSTATUS(st) != 0) { errno = EAGAIN; return -1; }
    return 0;
}

/* -------------------------------------------------------- pseudo-terminal */

int oto_pty_resize(int master, unsigned short rows, unsigned short cols) {
    struct winsize ws;
    memset(&ws, 0, sizeof ws);
    ws.ws_row = rows;
    ws.ws_col = cols;
    return ioctl(master, TIOCSWINSZ, &ws);
}

int oto_pty_spawn(const char *path, char *const argv[], char *const envp[], const char *cwd,
                  unsigned short rows, unsigned short cols, int *master_out) {
    if (master_out == NULL || !valid(path, argv, envp)) { errno = EINVAL; return -1; }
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
    int s = open(slave, O_RDWR | O_NOCTTY);
    if (s < 0) { int e = errno; close(master); errno = e; return -1; }

    pid_t pid = _Fork();
    if (pid < 0) { int e = errno; close(s); close(master); errno = e; return -1; }
    if (pid == 0) {
        /* CHILD: async-signal-safe calls only. Signals back to their
         * defaults and unblocked: an ignored disposition survives exec, and
         * a shell that inherits SIGINT ignored cannot un-ignore it. */
        child_default_signals();
        if (setsid() < 0) _exit(126);
        if (ioctl(s, TIOCSCTTY, 0) < 0) _exit(126);
        if (dup2(s, 0) < 0 || dup2(s, 1) < 0 || dup2(s, 2) < 0) _exit(126);
        if (s > 2) close(s);
        if (cwd != NULL) (void)chdir(cwd);
        execve(path, argv, envp);
        _exit(127);
    }
    close(s);
    int fl = fcntl(master, F_GETFL);
    if (fl >= 0) (void)fcntl(master, F_SETFL, fl | O_NONBLOCK);
    *master_out = master;
    return (int)pid;
}
