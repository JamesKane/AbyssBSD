/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * confine: what a path, or a descriptor with limits, may reach, where
 * FreeBSD's advisories of 2026 found it could reach more. Runs on a tmpfs
 * on /mnt.
 *
 * SA-26:42: unlinkat and funlinkat stay beneath the directory they start at
 * with AT_RESOLVE_BENEATH. SA-26:81: a lookup that must stay beneath its
 * start does, where that is a mounted file system's root and while a
 * directory on its way is renamed. SA-26:66: a descriptor with
 * FD_RESOLVE_BENEATH moves no directory, is no working or root directory,
 * and keeps the flag when passed or opened through a "nodup" fdescfs, as a
 * descriptor's Capsicum rights stay with it there. SA-26:91: a file open
 * only to read is not truncated by its name in an fdescfs, nor does
 * access(2) say it may be. SA-26:92: O_CREAT with O_DIRECTORY opens a
 * directory only for who may read it, and makes nothing. SA-26:94: a file
 * made on a tmpfs by one outside its group is not set-group-ID.
 *
 * Runs on FreeBSD 15.2 too (as root, with nothing mounted on /mnt), where
 * the expected answers come from; 15.1.0 has the faults.
 *
 * Exits 0 on success; prints what failed otherwise.
 */

#include <sys/param.h>
#include <sys/capsicum.h>
#include <sys/mount.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/uio.h>
#include <sys/wait.h>

#include <errno.h>
#include <fcntl.h>
#include <grp.h>
#include <signal.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define	NOBODY	65534
/* Lookups made while another process renames a directory on their way. */
#define	RACES	10000
/* Times `.` is looked up in it, so that it moves while they are there. */
#define	DOTS	400

static int failed;

#define	CHECK(cond, ...) do {						\
	if (!(cond)) {							\
		printf("confine: line %d: %s: ", __LINE__, #cond);	\
		printf(__VA_ARGS__);					\
		printf("\n");						\
		failed = 1;						\
	}								\
} while (0)

/* `r` failed with `want` (strerror's buffer is shared: copy each). */
#define	FAILS(r, want) do {						\
	errno = 0;							\
	long r_ = (long)(r);						\
	int e_ = errno;							\
	char got_[64], want_[64];					\
	strlcpy(got_, strerror(e_), sizeof(got_));			\
	strlcpy(want_, strerror(want), sizeof(want_));			\
	CHECK(r_ == -1 && e_ == (want), "got %ld (%s), want %s", r_,	\
	    got_, want_);						\
} while (0)

#define	OK(r) do {							\
	errno = 0;							\
	long r_ = (long)(r);						\
	CHECK(r_ != -1, "failed: %s", strerror(errno));			\
} while (0)

/* Mounts `fstype` on `path`, with the flag option `opt` if not NULL. */
static int
mount_on(const char *fstype, const char *path, const char *opt)
{
	struct iovec iov[8];
	int n = 0;

#define	ADD(s) do {							\
	iov[n].iov_base = __DECONST(char *, s);				\
	iov[n++].iov_len = strlen(s) + 1;				\
} while (0)
	ADD("fstype");
	ADD(fstype);
	ADD("fspath");
	ADD(path);
	ADD("from");
	ADD(fstype);
	if (opt != NULL) {
		ADD(opt);
		iov[n].iov_base = NULL;
		iov[n++].iov_len = 0;
	}
#undef ADD
	return (nmount(iov, n, 0));
}

static void
put(const char *path, const char *text)
{
	int fd = open(path, O_WRONLY | O_CREAT | O_TRUNC, 0644);

	CHECK(fd >= 0 && write(fd, text, strlen(text)) ==
	    (ssize_t)strlen(text), "%s: %s", path, strerror(errno));
	close(fd);
}

static int
dir(const char *path)
{
	int fd = open(path, O_RDONLY | O_DIRECTORY);

	CHECK(fd >= 0, "%s: %s", path, strerror(errno));
	return (fd);
}

/* `dir(path)`, with FD_RESOLVE_BENEATH. */
static int
confined(const char *path)
{
	int fd = dir(path);

	OK(fcntl(fd, F_SETFD, FD_RESOLVE_BENEATH));
	return (fd);
}

/* Runs `f` as nobody, in its own process; what it finds wrong counts. */
static void
as_nobody(void (*f)(void))
{
	gid_t gid = NOBODY;
	pid_t pid;
	int status;

	fflush(stdout);
	pid = fork();
	if (pid == 0) {
		failed = 0;
		OK(setgroups(1, &gid));
		OK(setresgid(gid, gid, gid));
		OK(setresuid(NOBODY, NOBODY, NOBODY));
		f();
		fflush(stdout);
		_exit(failed);
	}
	CHECK(waitpid(pid, &status, 0) == pid && status == 0,
	    "as nobody: %#x", status);
}

static void
unlinks(void)
{
	int fd;

	OK(mkdir("/mnt/u", 0755));
	OK(mkdir("/mnt/u/in", 0755));
	OK(mkdir("/mnt/away", 0755));
	put("/mnt/file", "x");
	fd = dir("/mnt/u");
	FAILS(unlinkat(fd, "../file", AT_RESOLVE_BENEATH), ENOTCAPABLE);
	FAILS(unlinkat(fd, "/mnt/file", AT_RESOLVE_BENEATH), ENOTCAPABLE);
	FAILS(funlinkat(fd, "../file", FD_NONE, AT_RESOLVE_BENEATH),
	    ENOTCAPABLE);
	FAILS(unlinkat(fd, "../away", AT_REMOVEDIR | AT_RESOLVE_BENEATH),
	    ENOTCAPABLE);
	OK(unlinkat(fd, "in/../in", AT_REMOVEDIR | AT_RESOLVE_BENEATH));
	OK(unlinkat(fd, "../file", 0));
	OK(unlinkat(fd, "../away", AT_REMOVEDIR));
	close(fd);
	OK(rmdir("/mnt/u"));
}

static void
mount_root(void)
{
	struct stat st;
	int fd;

	OK(mkdir("/mnt/m", 0755));
	put("/mnt/out", "x");
	OK(mount_on("tmpfs", "/mnt/m", NULL));
	OK(mkdir("/mnt/m/a", 0755));
	OK(symlink("../../out", "/mnt/m/a/up"));
	OK(symlink("../in", "/mnt/m/a/side"));
	put("/mnt/m/in", "x");
	fd = dir("/mnt/m");
	FAILS(openat(fd, "..", O_RDONLY | O_RESOLVE_BENEATH), ENOTCAPABLE);
	FAILS(openat(fd, "../out", O_RDONLY | O_RESOLVE_BENEATH),
	    ENOTCAPABLE);
	FAILS(openat(fd, "a/../../out", O_RDONLY | O_RESOLVE_BENEATH),
	    ENOTCAPABLE);
	FAILS(fstatat(fd, "a/up", &st, AT_RESOLVE_BENEATH), ENOTCAPABLE);
	OK(fstatat(fd, "a/side", &st, AT_RESOLVE_BENEATH));
	OK(fstatat(fd, "a/../a/../in", &st, AT_RESOLVE_BENEATH));
	close(fd);
	/* From above it, its root is a directory like another. */
	fd = dir("/mnt");
	OK(fstatat(fd, "m/../m/a/../../out", &st, AT_RESOLVE_BENEATH));
	FAILS(fstatat(fd, "m/../../mnt", &st, AT_RESOLVE_BENEATH),
	    ENOTCAPABLE);
	close(fd);
	OK(unmount("/mnt/m", 0));
	OK(unlink("/mnt/out"));
	OK(rmdir("/mnt/m"));
}

/*
 * A directory moves up and back while lookups go into it and out again:
 * from /mnt/deep/start, b/c/../../top is /mnt/deep/start/top, which does
 * not exist, and not /mnt/top, two above where c goes. The lookups stay a
 * while in c, looking up `.`.
 */
static void
moving(void)
{
	char path[2 * DOTS + 32] = "b/c/";
	pid_t pid;
	int fd, got, i, status;

	for (i = 0; i < DOTS; i++)
		strlcat(path, "./", sizeof(path));
	strlcat(path, "../../top", sizeof(path));
	OK(mkdir("/mnt/deep", 0755));
	OK(mkdir("/mnt/deep/start", 0755));
	OK(mkdir("/mnt/deep/start/b", 0755));
	OK(mkdir("/mnt/deep/start/b/c", 0755));
	put("/mnt/top", "outside");
	pid = fork();
	if (pid == 0) {
		for (;;) {
			if (rename("/mnt/deep/start/b/c", "/mnt/deep/c") != 0 ||
			    rename("/mnt/deep/c", "/mnt/deep/start/b/c") != 0)
				_exit(1);
		}
	}
	fd = dir("/mnt/deep/start");
	for (i = 0; i < RACES; i++) {
		got = openat(fd, path, O_RDONLY | O_RESOLVE_BENEATH);
		if (got >= 0 || (errno != ENOENT && errno != ENOTCAPABLE))
			break;
	}
	CHECK(i == RACES, "lookup %d: %d, %s", i, got, strerror(errno));
	if (got >= 0)
		close(got);
	close(fd);
	OK(waitpid(pid, &status, WNOHANG));
	OK(kill(pid, SIGKILL));
	OK(waitpid(pid, &status, 0));
	(void)rmdir("/mnt/deep/c");
	(void)rmdir("/mnt/deep/start/b/c");
	OK(rmdir("/mnt/deep/start/b"));
	OK(rmdir("/mnt/deep/start"));
	OK(rmdir("/mnt/deep"));
	OK(unlink("/mnt/top"));
}

/* `fd` sent over a socket and received. */
static int
passed(int fd)
{
	union {
		struct cmsghdr h;
		char b[CMSG_SPACE(sizeof(int))];
	} u;
	char byte = 'x';
	struct iovec iov = { .iov_base = &byte, .iov_len = 1 };
	struct msghdr m = { .msg_iov = &iov, .msg_iovlen = 1,
	    .msg_control = &u, .msg_controllen = sizeof(u) };
	int got = -1, sv[2];

	memset(&u, 0, sizeof(u));
	u.h.cmsg_len = CMSG_LEN(sizeof(int));
	u.h.cmsg_level = SOL_SOCKET;
	u.h.cmsg_type = SCM_RIGHTS;
	memcpy(CMSG_DATA(&u.h), &fd, sizeof(fd));
	OK(socketpair(AF_UNIX, SOCK_STREAM, 0, sv));
	OK(sendmsg(sv[0], &m, 0));
	memset(&u, 0, sizeof(u));
	m.msg_controllen = sizeof(u);
	OK(recvmsg(sv[1], &m, 0));
	memcpy(&got, CMSG_DATA(&u.h), sizeof(got));
	close(sv[0]);
	close(sv[1]);
	return (got);
}

static void
descriptors(void)
{
	int free_fd, fd, got;

	OK(mkdir("/mnt/d", 0755));
	OK(mkdir("/mnt/d/sub", 0755));
	put("/mnt/d/file", "x");
	fd = confined("/mnt/d");
	free_fd = dir("/mnt");

	FAILS(renameat(fd, "sub", fd, "sub2"), ENOTCAPABLE);
	FAILS(renameat(fd, "sub", free_fd, "sub2"), ENOTCAPABLE);
	OK(mkdir("/mnt/other", 0755));
	FAILS(renameat(free_fd, "other", fd, "other"), ENOTCAPABLE);
	OK(rmdir("/mnt/other"));
	OK(renameat(fd, "file", fd, "file2"));
	OK(renameat(fd, "file2", free_fd, "file"));
	OK(renameat(free_fd, "file", fd, "file"));
	OK(renameat(free_fd, "d/sub", free_fd, "d/sub2"));
	OK(renameat(free_fd, "d/sub2", free_fd, "d/sub"));

	FAILS(fchdir(fd), ENOTCAPABLE);
	FAILS(fchroot(fd), ENOTCAPABLE);

	got = passed(fd);
	CHECK(got >= 0 && fcntl(got, F_GETFD) == FD_RESOLVE_BENEATH,
	    "passed: %d, flags %#x", got, fcntl(got, F_GETFD));
	FAILS(openat(got, "..", O_RDONLY), ENOTCAPABLE);
	close(got);
	got = passed(free_fd);
	CHECK(got >= 0 && fcntl(got, F_GETFD) == 0, "passed: %d, flags %#x",
	    got, fcntl(got, F_GETFD));
	close(got);

	got = openat(fd, "sub", O_RDONLY | O_DIRECTORY);
	CHECK(got >= 0 && fcntl(got, F_GETFD) == FD_RESOLVE_BENEATH,
	    "opened: %d, flags %#x", got, fcntl(got, F_GETFD));
	close(got);

	close(fd);
	close(free_fd);
	OK(unlink("/mnt/d/file"));
	OK(rmdir("/mnt/d/sub"));
	OK(rmdir("/mnt/d"));
}

static off_t
size_of(const char *path)
{
	struct stat st;

	OK(stat(path, &st));
	return (st.st_size);
}

static char by_fd[32];

static void
truncate_as_nobody(void)
{
	OK(truncate(by_fd, 7));
	FAILS(truncate("/mnt/x", 0), EACCES);
}

static void
fdescfs(void)
{
	cap_rights_t rights;
	char path[32], sub[64];
	struct stat st;
	int dfd, fd, got, lim;

	OK(mkdir("/mnt/fd", 0755));
	OK(mkdir("/mnt/d", 0755));
	OK(mkdir("/mnt/d/sub", 0755));
	put("/mnt/x", "0123456789");
	OK(mount_on("fdescfs", "/mnt/fd", NULL));

	fd = open("/mnt/x", O_RDONLY);
	snprintf(path, sizeof(path), "/mnt/fd/%d", fd);
	FAILS(truncate(path, 0), EACCES);
	CHECK(size_of("/mnt/x") == 10, "truncated");
	OK(access(path, R_OK));
	OK(access(path, F_OK));
	FAILS(access(path, W_OK), EACCES);
	FAILS(access(path, X_OK), EACCES);
	FAILS(open(path, O_RDWR), EACCES);
	OK(chmod(path, 0600));
	OK(stat("/mnt/x", &st));
	CHECK((st.st_mode & ALLPERMS) == 0600, "mode %o", st.st_mode);
	OK(access("/mnt/fd", R_OK | X_OK));
	close(fd);
	FAILS(access(path, R_OK), EBADF);

	fd = open("/mnt/x", O_WRONLY);
	snprintf(path, sizeof(path), "/mnt/fd/%d", fd);
	FAILS(access(path, R_OK), EACCES);
	OK(access(path, W_OK));
	OK(chmod("/mnt/x", 0600));
	strlcpy(by_fd, path, sizeof(by_fd));
	as_nobody(truncate_as_nobody);
	CHECK(size_of("/mnt/x") == 7, "not truncated");
	OK(truncate(path, 4));
	CHECK(size_of("/mnt/x") == 4, "not truncated");
	OK(cap_rights_limit(fd, cap_rights_init(&rights, CAP_WRITE,
	    CAP_FCHMOD)));
	FAILS(truncate(path, 0), ENOTCAPABLE);
	FAILS(chmod(path, 0644), ENOTCAPABLE);
	CHECK(size_of("/mnt/x") == 4, "truncated");
	close(fd);

	fd = open("/mnt/x", O_PATH);
	snprintf(path, sizeof(path), "/mnt/fd/%d", fd);
	FAILS(truncate(path, 0), EACCES);
	CHECK(size_of("/mnt/x") == 4, "truncated");
	close(fd);

	/* Not through a limited directory (`NIRES_STRICTREL`). */
	fd = open("/mnt/x", O_RDONLY);
	snprintf(path, sizeof(path), "%d", fd);
	dfd = dir("/mnt/fd");
	got = openat(dfd, path, O_RDONLY);
	CHECK(got >= 0, "shared: %s", strerror(errno));
	close(got);
	OK(cap_rights_limit(dfd, cap_rights_init(&rights, CAP_LOOKUP,
	    CAP_READ)));
	FAILS(openat(dfd, path, O_RDONLY), ENODEV);
	close(dfd);
	close(fd);
	OK(unmount("/mnt/fd", 0));

	/* "nodup": new opens of the file, with the descriptor's limits. */
	OK(mount_on("fdescfs", "/mnt/fd", "nodup"));
	lim = open("/mnt/x", O_RDWR);
	OK(cap_rights_limit(lim, cap_rights_init(&rights, CAP_READ,
	    CAP_SEEK, CAP_FSTAT)));
	snprintf(path, sizeof(path), "/mnt/fd/%d", lim);
	got = open(path, O_RDWR);
	CHECK(got >= 0, "reopened: %s", strerror(errno));
	FAILS(write(got, "y", 1), ENOTCAPABLE);
	CHECK(read(got, sub, 4) == 4, "read: %s", strerror(errno));
	close(got);
	close(lim);

	fd = confined("/mnt/d");
	snprintf(path, sizeof(path), "/mnt/fd/%d", fd);
	got = open(path, O_RDONLY | O_DIRECTORY);
	CHECK(got >= 0 && fcntl(got, F_GETFD) == FD_RESOLVE_BENEATH,
	    "reopened: %d, flags %#x", got, fcntl(got, F_GETFD));
	FAILS(openat(got, "..", O_RDONLY), ENOTCAPABLE);
	close(got);
	snprintf(sub, sizeof(sub), "/mnt/fd/%d/sub", fd);
	got = open(sub, O_RDONLY | O_DIRECTORY);
	CHECK(got >= 0 && fcntl(got, F_GETFD) == FD_RESOLVE_BENEATH,
	    "opened below: %d, flags %#x", got, fcntl(got, F_GETFD));
	close(got);
	FAILS(rename(sub, "/mnt/sub"), ENOTCAPABLE);
	close(fd);

	fd = dir("/mnt/d");
	snprintf(path, sizeof(path), "/mnt/fd/%d", fd);
	got = open(path, O_RDONLY | O_DIRECTORY);
	CHECK(got >= 0 && fcntl(got, F_GETFD) == 0,
	    "reopened: %d, flags %#x", got, fcntl(got, F_GETFD));
	close(got);
	close(fd);
	OK(unmount("/mnt/fd", 0));
	OK(unlink("/mnt/x"));
	OK(rmdir("/mnt/d/sub"));
	OK(rmdir("/mnt/d"));
	OK(rmdir("/mnt/fd"));
}

static void
directory_as_nobody(void)
{
	int fd;

	FAILS(open("/mnt/private", O_RDONLY | O_DIRECTORY), EACCES);
	FAILS(open("/mnt/private", O_RDONLY | O_DIRECTORY | O_CREAT, 0644),
	    EACCES);
	fd = open("/mnt/public", O_RDONLY | O_DIRECTORY | O_CREAT, 0644);
	CHECK(fd >= 0, "public: %s", strerror(errno));
	close(fd);
}

static void
creates(void)
{
	OK(mkdir("/mnt/private", 0700));
	OK(mkdir("/mnt/public", 0755));
	put("/mnt/file", "x");
	as_nobody(directory_as_nobody);
	FAILS(open("/mnt/public", O_RDONLY | O_CREAT, 0644), EISDIR);
	FAILS(open("/mnt/file", O_RDONLY | O_DIRECTORY | O_CREAT, 0644),
	    ENOTDIR);
	FAILS(open("/mnt/new", O_RDONLY | O_DIRECTORY | O_CREAT, 0644),
	    ENOENT);
	FAILS(access("/mnt/new", F_OK), ENOENT);
	FAILS(open("/mnt/new", O_RDONLY | O_DIRECTORY | O_CREAT | O_EXCL,
	    0644), EINVAL);
	FAILS(openat(AT_FDCWD, "/mnt/new", O_RDONLY | O_CREAT | O_EMPTY_PATH,
	    0644), EINVAL);
	OK(unlink("/mnt/file"));
	OK(rmdir("/mnt/private"));
	OK(rmdir("/mnt/public"));
}

static void
setgid_as_nobody(void)
{
	struct stat st;
	int fd;

	(void)umask(0);
	fd = open("/mnt/shared/file", O_RDWR | O_CREAT | O_EXCL, 02755);
	CHECK(fd >= 0 && fstat(fd, &st) == 0, "file: %s", strerror(errno));
	CHECK(st.st_gid == 0 && (st.st_mode & ALLPERMS) == 0755,
	    "file: group %d, mode %o", st.st_gid, st.st_mode);
	close(fd);
	OK(mkfifo("/mnt/shared/fifo", 02777));
	OK(stat("/mnt/shared/fifo", &st));
	CHECK((st.st_mode & S_ISGID) == 0, "fifo: mode %o", st.st_mode);
	fd = open("/mnt/mine/file", O_RDWR | O_CREAT | O_EXCL, 02755);
	CHECK(fd >= 0 && fstat(fd, &st) == 0, "file: %s", strerror(errno));
	CHECK(st.st_gid == NOBODY && (st.st_mode & ALLPERMS) == 02755,
	    "own group's file: group %d, mode %o", st.st_gid, st.st_mode);
	close(fd);
}

static void
setgid_files(void)
{
	OK(mkdir("/mnt/shared", 0755));
	OK(chmod("/mnt/shared", 0777));
	OK(mkdir("/mnt/mine", 0755));
	OK(chown("/mnt/mine", NOBODY, NOBODY));
	as_nobody(setgid_as_nobody);
	(void)unlink("/mnt/shared/file");
	(void)unlink("/mnt/shared/fifo");
	(void)unlink("/mnt/mine/file");
	OK(rmdir("/mnt/shared"));
	OK(rmdir("/mnt/mine"));
}

int
main(void)
{
	if (mount_on("tmpfs", "/mnt", NULL) != 0) {
		printf("confine: tmpfs on /mnt: %s\n", strerror(errno));
		return (1);
	}
	OK(chmod("/mnt", 0755));
	unlinks();
	mount_root();
	moving();
	descriptors();
	fdescfs();
	creates();
	setgid_files();
	OK(unmount("/mnt", 0));
	if (!failed)
		printf("confine: ok\n");
	return (failed);
}
