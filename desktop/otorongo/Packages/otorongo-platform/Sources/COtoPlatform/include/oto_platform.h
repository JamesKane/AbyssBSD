/*
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * COtoPlatform: what Swift cannot reach on its own. Every function here is
 * here for one of three reasons:
 *
 *  1. the interface is macros (cmsg(3): CMSG_FIRSTHDR, CMSG_DATA, ...), which
 *     Swift's C importer cannot see;
 *  2. FreeBSD and Linux answer the question with different calls (sysctl vs
 *     /proc, getpeereid vs SO_PEERCRED, pdfork vs pidfd_open, rtprio vs
 *     SCHED_FIFO); or
 *  3. **the code runs between fork and exec**, where only async-signal-safe
 *     calls are allowed. Every fork in Otorongo is in this file's .c files,
 *     and every child calls only async-signal-safe functions. argv and envp
 *     are built by the caller, before the fork. Every child closes each
 *     descriptor above 2 before it execs (close_range(2)), so a descriptor
 *     another library opened without close-on-exec never leaks into it.
 *
 * Imported from ADE's cplatform/cproc (AbyssBSD e329b0c2^), relicensed
 * BSD-2-Clause by the owner. The changes are recorded in docs/PHASE1.md P1.2.
 */
#ifndef OTO_PLATFORM_H
#define OTO_PLATFORM_H

#include <stddef.h>
#include <stdint.h>
#include <spawn.h>

/* ------------------------------------------------------------- process */

/* Write the absolute path of this process's executable into `buf` (NUL
 * terminated). Returns the length (> 0), or -1. FreeBSD: KERN_PROC_PATHNAME
 * (procfs is not mounted by default). Linux: /proc/self/exe. */
int oto_self_executable(char *buf, size_t len);
/* The same for process `pid`. -1 with errno when it has gone or its
 * executable may not be read (another user's, on Linux). */
int oto_executable_of(int pid, char *buf, size_t len);

/* Write the processor's model name into `buf` (NUL terminated), where the
 * system answers by a call: FreeBSD's hw.model. Returns the length (> 0), or
 * -1; Linux says it in /proc/cpuinfo, and returns -1 with ENOSYS. */
int oto_hardware_model(char *buf, size_t len);

/* The sound mixer's master volume, 0 to 100 (FreeBSD: /dev/mixer's OSS
 * volume, the channels' mean). Returns it, or -1 with errno: no mixer, or a
 * system without one here (Linux, ENOSYS). */
int oto_mixer_volume(void);

/* Set both channels to `volume` (0 to 100). 0, or -1 with errno. */
int oto_mixer_set_volume(int volume);

/* Virtual terminals (vt(4)). `oto_vt_open` opens a terminal device without
 * making it this process's controlling terminal: the descriptor, or -1 with
 * errno. `oto_vt_activate` is VT_ACTIVATE (the VT numbered from 1) through
 * that descriptor: 0, or -1 with errno. `oto_vt_active` is VT_GETACTIVE: the
 * number of the VT in front, or -1 with errno. Without vt(4) (Linux), the
 * last two fail with ENOTTY. */
int oto_vt_open(const char *path);
int oto_vt_activate(int fd, int vt);
int oto_vt_active(int fd);

/* Ask for real-time scheduling (the WindowServer's present loop). FreeBSD:
 * rtprio(2) RTP_PRIO_REALTIME, `priority` 0 (highest) to 31. Linux:
 * SCHED_FIFO counted down from the maximum. 0, or -1 with errno (EPERM). */
int oto_request_realtime(int priority);

/* A self-pipe carrying signal numbers: installs, for each of `count` signals,
 * a handler whose whole body is one write(2) of the signal number, and
 * returns the read end (close-on-exec). One pipe per process: the first call
 * makes it, and a later call adds its signals to the same pipe and returns
 * the same read end, which belongs to the process and must never be closed.
 * On failure nothing changes: handlers installed by this call are put back.
 * -1 with errno. */
int oto_signal_pipe(const int *sigs, int count);

/* --------------------------------------------------- sockets and fds */

/* pipe(2) with both ends close-on-exec in the same call (pipe2). 0, or -1. */
int oto_pipe_cloexec(int fds[2]);

/* accept(2) with the new socket close-on-exec in the same call (accept4),
 * resuming EINTR. The socket, or -1 with errno. */
int oto_accept_cloexec(int sock);

/* The most descriptors one message carries. A fixed cap keeps the cmsg buffer
 * on the stack and bounds what a peer can make us allocate. */
#define OTO_MAX_FDS 16

/* sendmsg(2) `buf` (non-empty: SCM_RIGHTS needs a byte to ride with) plus
 * `nfds` descriptors, with MSG_NOSIGNAL. Pass `flags` = OTO_MSG_EOR to end a
 * record on a SOCK_SEQPACKET socket. Bytes sent, or -1 with errno (EPIPE when
 * the peer has gone, never SIGPIPE). */
#define OTO_MSG_EOR 1
long oto_sendmsg_fds(int sock, const void *buf, size_t len, const int *fds, int nfds, int flags);

/* recvmsg(2) up to `len` bytes into `buf`, collecting up to `max_fds`
 * (<= OTO_MAX_FDS) descriptors into `fds` (each made close-on-exec) and their
 * count into `*nfds_out`. Descriptors beyond `max_fds` are closed, never
 * leaked. `*truncated_out` is set to 1 when the system reports truncation
 * (MSG_TRUNC, MSG_CTRUNC). Bytes received (0 = peer closed), or -1 with errno.
 *
 * Do not rely on MSG_TRUNC for SOCK_SEQPACKET records: FreeBSD 15.1 does not
 * truncate an oversized record. It returns `len` bytes with no flag and
 * delivers the rest on the next call (measured in P1.2). Receive with a
 * buffer one byte larger than the largest valid record instead; the Swift
 * wrapper does. */
long oto_recvmsg_fds(int sock, void *buf, size_t len, int *fds, int max_fds,
                     int *nfds_out, int *truncated_out);

/* Write all of `buf`, resuming short writes, with MSG_NOSIGNAL. 0, or -1. */
int oto_send_all(int sock, const void *buf, size_t len);

/* SO_NOSIGPIPE where it exists (FreeBSD); a no-op returning 0 elsewhere. */
int oto_socket_nosigpipe(int sock);

/* Who is on the other end of a connected unix socket: effective uid and
 * primary gid, and the pid where the system reports it (FreeBSD 13+
 * LOCAL_PEERCRED cr_pid, Linux SO_PEERCRED); *pid is -1 when unknown.
 * Any out-pointer may be NULL. 0, or -1 with errno. */
int oto_peer_cred(int sock, unsigned int *uid, unsigned int *gid, int *pid);

/* --------------------------------------------------- spawning (C only) */

/* A supervised child: `fd` is pollable and becomes ready when the child
 * exits (FreeBSD: a pdfork process descriptor, POLLHUP; Linux: a pidfd,
 * POLLIN). Collect its status with oto_child_reap, or drop it with
 * oto_child_release. Never close `fd` yourself: on FreeBSD that reaps the
 * child and loses its status. */
typedef struct {
    int fd;
    int pid;
} oto_child;

/* The poll(2) event that means "exited" for this platform's child fds. Treat
 * any of POLLIN|POLLHUP|POLLERR as exit. */
int oto_child_exit_events(void);

/* Start `path` as a supervised child. `argv`/`envp` are NULL-terminated and
 * built by the caller; `path` is absolute (no PATH search after the fork).
 * `stdout_fd` >= 0 becomes the child's stdout and stderr. The `pass_count`
 * descriptors in `pass_fds`, each >= 3, become the child's 3, 4, ... in
 * order (a session leader handing a shell process its connections); every
 * other descriptor above 2 is closed. At most OTO_MAX_PASSED; `pass_fds`
 * may be NULL when the count is 0. 0 with *out filled, or -1 with errno. */
#define OTO_MAX_PASSED 8
int oto_child_spawn(const char *path, char *const argv[], char *const envp[],
                    int stdout_fd, const int *pass_fds, int pass_count,
                    oto_child *out);

/* Send `sig` (pdkill on FreeBSD). 0, or -1 with errno. */
int oto_child_signal(const oto_child *c, int sig);

/* Wait for the child to exit, then release the handle. *status gets the
 * waitpid status when non-NULL. Safe to call twice (the second returns 0).
 * Blocks while the child runs: signal it first to stop it. */
int oto_child_reap(oto_child *c, int *status);

/* Drop the child without its status: a running child is killed, and nothing
 * is left to reap. For destructors. */
void oto_child_release(oto_child *c);

/* Start `path` detached: in a new session, reparented to init, never ours to
 * reap, starting in `cwd` when not NULL. Returns once it has exec'd: 0, with
 * its pid in *pid_out when non-NULL; -1 with errno when the fork, the chdir or
 * the exec failed. The middle child is waited for here. */
int oto_spawn_detached(const char *path, char *const argv[], char *const envp[], const char *cwd,
                       int *pid_out);

/* Start `path` on a new pseudo-terminal as its controlling terminal, at
 * `rows`×`cols`, starting in `cwd` when not NULL. All signals are reset to
 * their defaults and unblocked in the child. The master is returned
 * close-on-exec and non-blocking; the child is a supervised child (*out),
 * reaped like any other. 0, or -1 with errno. */
int oto_pty_spawn(const char *path, char *const argv[], char *const envp[], const char *cwd,
                  unsigned short rows, unsigned short cols, int *master_out, oto_child *out);

/* Have a posix_spawn child close every descriptor from `lowfd` up, after its
 * dup2s (posix_spawn_file_actions_addclosefrom_np: glibc 2.34+, FreeBSD
 * 13.1+). 0, or an errno value (ENOSYS where there is no such action). */
int oto_spawn_file_actions_closefrom(posix_spawn_file_actions_t *fa, int lowfd);

/* The name of the slave side of `master` ("/dev/pts/3"), copied into buf.
 * 0, or -1 with errno. */
int oto_pty_name(int master, char *buf, size_t len);

/* TIOCSWINSZ; the kernel sends SIGWINCH to the foreground group. */
int oto_pty_resize(int master, unsigned short rows, unsigned short cols);

/* ---- sealed memory (oto_sealed.c) ---- */

/* A new anonymous memory object that can be sealed, close-on-exec. The
 * descriptor, or -1 with errno. */
int oto_memory_create(const char *name);
/* Seal it: no more writes, no change of size, and no change of seals.
 * Fails while the object is mapped writable. 0, or -1 with errno. */
int oto_memory_seal(int fd);
/* 1 when `fd` is memory whose bytes and size can no longer change, else 0. */
int oto_memory_is_sealed(int fd);

/* ------------------------------------------------------------- volumes */

/* Where the volumes are mounted: each path with its NUL, one after another,
 * in `buf`. Returns the bytes used (0 for none), or -1. Paths that don't fit
 * are left out. Linux: /proc/self/mounts (getmntent undoes its escapes).
 * FreeBSD: getfsstat(2), without asking the file systems (MNT_NOWAIT). Safe
 * from any thread. */
long oto_mount_points(char *buf, size_t len);

/* ------------------------------------------------- the machine's facts */

/* System Profiler's facts (oto_facts.c). Linux answers the first four with
 * -1 and ENOSYS: it has no sysctl names, kernel environment or boot time
 * asked this way. */

/* The string sysctl `name` (FreeBSD sysctlbyname) into `buf`, NUL
 * terminated: its length (> 0), or -1. */
int oto_sysctl_string(const char *name, char *buf, size_t len);
/* How many bytes sysctl `name` holds now (a string's with its NUL), or -1. */
long oto_sysctl_size(const char *name);
/* The integer sysctl `name`, of 32 or 64 bits: 0, or -1. */
int oto_sysctl_number(const char *name, int64_t *value);
/* The kernel environment's `name` (FreeBSD kenv(2), such as
 * smbios.system.product): its length (> 0), or -1 when unset. */
int oto_kenv(const char *name, char *buf, size_t len);
/* When the system started, in seconds since 1970 (kern.boottime), or -1. */
int64_t oto_boot_time(void);

/* Every mounted file system as five NUL-terminated fields one after another:
 * where it is mounted, its type, what it was mounted from, its size and the
 * bytes free to an ordinary user (both in decimal). A record that doesn't fit
 * is left out whole. The bytes used, or -1. FreeBSD: getfsstat(2) with
 * MNT_NOWAIT; Linux: /proc/self/mounts and statvfs. */
long oto_volumes(char *buf, size_t len);

/* Every address of every network interface (getifaddrs) as four
 * NUL-terminated fields: the interface's name, "1" if it is up or "0", the
 * kind ("link", "inet" or "inet6") and the address (link: hex pairs with
 * colons). Interfaces without a link address give no link record. Records
 * that don't fit are left out whole. The bytes used, or -1. */
long oto_interfaces(char *buf, size_t len);

/* ----------------------------------------------- extended attributes */

/* The attribute `name` in the user's namespace of `path` itself, a symbolic
 * link not followed. The bytes read into `buf`, or minus an errno value (a
 * value longer than `len` is -ERANGE). Linux calls it "user.<name>". */
long oto_xattr_get(const char *path, const char *name, void *buf, size_t len);
/* Set it. 0, or an errno value: ENOTSUP or EOPNOTSUPP where the file system
 * keeps none, and on Linux EPERM for a link or a special file. */
int oto_xattr_set(const char *path, const char *name, const void *buf, size_t len);
/* Give `to` the user's attributes of `from` (not the Finder's own, which
 * begin "otorongo."), links not followed. 0 when all were carried, none
 * included; else the errno value of the first that wasn't. */
int oto_copy_xattrs(const char *from, const char *to);
/* Give `to` the access list of `from` where it says more than the mode does:
 * after the mode is set. Not for a link. 0, or an errno value. */
int oto_copy_acl(const char *from, const char *to, int is_directory);

/* ----------------------------------------------------------- processes */

/* What Activity Monitor shows of one process (PHASE5 T7). */
typedef struct {
    int32_t pid, ppid, pgid;
    uint32_t uid, saved_uid;
    char state;                 /* 'R' running, 'S' sleeping, 'D' disk wait, 'T' stopped, 'Z' zombie, 'I' idle */
    char name[64];              /* the command's name, NUL-ended */
    uint64_t cpu_ms;            /* CPU time used so far, in milliseconds */
    uint64_t virtual_bytes;
    uint64_t resident_bytes;
    double cpu_fraction;        /* the system's own figure for recent use, 0...ncpu: top's WCPU on FreeBSD,
                                   the lifetime average on Linux */
} oto_process;

/* The processes there are, up to `max`: how many were stored, or -1. Linux
 * reads /proc; FreeBSD asks sysctl(kern.proc.proc). */
long oto_process_list(oto_process *out, size_t max);
/* Physical memory in bytes, or 0. */
uint64_t oto_physical_memory(void);
/* The name of user `uid`, or its number when it has none. */
void oto_user_name(uint32_t uid, char *buf, size_t len);
/* Linux's /proc/<pid>/stat and status read as bytes (the parser alone, so
 * that fixtures test it on every system): 0 when stored, -1 when they are
 * not what they should be. `uptime_ms` and `ticks_per_second` turn the
 * start time into a lifetime average of CPU use. */
int oto_parse_proc(const char *stat, size_t stat_len, const char *status, size_t status_len,
                   uint64_t uptime_ms, long ticks_per_second, long page_size, oto_process *out);

/* ----------------------------------------------------------------- PAM */

/* Check a user's password through PAM (PHASE6 S3). The library is opened at run
 * time (`library`, or its usual names when NULL), so that nothing here needs
 * PAM's headers or links against it; its few entry points and structures are
 * the same in Linux-PAM and OpenPAM. Returns 0 when `service` accepts the
 * user (authentication and account), 1 when it refuses, and 2 when PAM is not
 * there or cannot be started (`why`, if not NULL, says so). The password is
 * wiped from this function's copy before it returns. */
int oto_pam_authenticate(const char *library, const char *service, const char *user,
                         const char *password, char *why, size_t why_len);

/* A close-on-exec, non-blocking SOCK_SEQPACKET socket of the Unix domain (-1 with errno), and a connected pair of them
 * (0, or -1 with errno): the constants are an enum in Linux's Swift import and plain integers on FreeBSD's. */
int oto_seqpacket_socket(void);
int oto_seqpacket_pair(int fds[2]);

/* Overwrite `len` bytes at `p` with zeros; the compiler may not drop it (secrets: passwords). */
void oto_wipe(void *p, size_t len);

/* -------------------------------------------------------------- watching */

/* A descriptor that tells of change in folders (inotify; kqueue on FreeBSD):
 * pollable, non-blocking, close-on-exec. -1 with errno on failure. */
int oto_watch_open(void);
/* Watch folder `path`: an id (not negative) for it, or -1. Not a folder: -1. */
int oto_watch_add(int fd, const char *path);
int oto_watch_remove(int fd, int id);
/* The ids of the folders that changed since the last call, each once, up to
 * `max`: how many, 0 when none, -1 on failure. Never blocks. */
long oto_watch_read(int fd, int *ids, size_t max);

#endif /* OTO_PLATFORM_H */
