/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * pdopen: what FreeBSD 15.2 added around process descriptors and
 * debugging, and two smaller things of the same release.
 *
 * - pdopenpid: a descriptor for a process that exists already, without
 *   CAP_PTRACE unless asked for; one process may have several, and closing
 *   one not opened with PD_DAEMON kills it even while others stay open. A
 *   descriptor that could not be handed out (EMFILE) leaves the process be.
 *   An exiting process is EBUSY. In capability mode only one's own child,
 *   and every refusal is ECAPMODE.
 * - pddupfd: the file open in another process, closed on exec, sharing its
 *   offset; a kqueue cannot be had so, nor passed in a message.
 * - pdptrace: needs CAP_PTRACE, and works in capability mode, where ptrace
 *   by pid does not.
 * - ptrace's PT_SET_SC_RET (a call answered at its entry is not made),
 *   PT_GET_CHILDREN and PT_GET_ABI_NAME.
 * - renameat2's RENAME_EXCHANGE on tmpfs, refused on UFS.
 * - security.bsd.unprivileged_kenv_read.
 *
 * Runs on FreeBSD too. Exits 0 on success; prints what failed otherwise.
 */

#include <sys/param.h>
#include <sys/capsicum.h>
#include <sys/event.h>
#include <sys/mount.h>
#include <sys/procdesc.h>
#include <sys/ptrace.h>
#include <sys/resource.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/sysctl.h>
#include <sys/syscall.h>
#include <sys/uio.h>
#include <sys/wait.h>

#include <errno.h>
#include <fcntl.h>
#include <kenv.h>
#include <signal.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static int failed;

#ifndef SFBSD_MNTPOINT
#define	SFBSD_MNTPOINT	0x0002
#endif

#define	CHECK(cond, ...) do {						\
	if (!(cond)) {							\
		printf("pdopen: line %d: %s: ", __LINE__, #cond);	\
		printf(__VA_ARGS__);					\
		printf("\n");						\
		failed = 1;						\
	}								\
} while (0)

/* A child that waits to be killed. */
static pid_t
sleeper(void)
{
	pid_t pid = fork();

	if (pid == 0) {
		for (;;)
			pause();
	}
	return (pid);
}

static bool
has_ptrace_right(int fd)
{
	cap_rights_t r;

	return (cap_rights_get(fd, &r) == 0 && cap_rights_is_set(&r, CAP_PTRACE));
}

static void
opened(void)
{
	struct rlimit rl, old;
	pid_t pid, got;
	int fd1, fd2, fd3, st, lowest;

	pid = sleeper();
	fd1 = pdopenpid(pid, PD_DAEMON);
	fd2 = pdopenpid(pid, PD_CLOEXEC);
	fd3 = pdopenpid(pid, PD_PTRACE_CAP);
	CHECK(fd1 >= 0 && fd2 >= 0 && fd3 >= 0, "%s", strerror(errno));
	CHECK(pdgetpid(fd2, &got) == 0 && got == pid, "%d", got);
	CHECK((fcntl(fd2, F_GETFD) & FD_CLOEXEC) != 0, "no close on exec");
	CHECK(!has_ptrace_right(fd1) && has_ptrace_right(fd3),
	    "CAP_PTRACE only with PD_PTRACE_CAP");
	/* A daemon's descriptor closes quietly. */
	close(fd1);
	CHECK(waitpid(pid, &st, WNOHANG) == 0, "killed by a daemon's close");
	/* Another's kills it, though one stays open. */
	close(fd3);
	CHECK(waitpid(pid, &st, 0) == pid && WIFSIGNALED(st) &&
	    WTERMSIG(st) == SIGKILL, "status %#x", st);
	close(fd2);

	/* Closing one keeps the others' knotes; wait(-1) still finds it. */
	pid = sleeper();
	fd1 = pdopenpid(pid, PD_DAEMON);
	fd2 = pdopenpid(pid, PD_DAEMON);
	{
		struct kevent ev;
		struct timespec ts = { 5, 0 };
		int kq = kqueue();

		EV_SET(&ev, fd2, EVFILT_PROCDESC, EV_ADD, NOTE_EXIT, 0, NULL);
		CHECK(kevent(kq, &ev, 1, NULL, 0, NULL) == 0, "%s",
		    strerror(errno));
		close(fd1);
		/* Signal 0 asks only whether one could be sent. */
		CHECK(pdkill(fd2, 0) == 0, "pdkill 0: %s", strerror(errno));
		errno = 0;
		CHECK(pdkill(fd2, _SIG_MAXSIG + 1) == -1 && errno == EINVAL,
		    "pdkill past the last signal: %s", strerror(errno));
		pdkill(fd2, SIGKILL);
		CHECK(kevent(kq, NULL, 0, &ev, 1, &ts) == 1 &&
		    (ev.fflags & NOTE_EXIT) != 0, "no exit event");
		close(kq);
	}
	CHECK(wait(&st) == pid && WIFSIGNALED(st), "wait: %#x", st);
	close(fd2);

	/* No room for the descriptor: the process is left as it was. */
	pid = sleeper();
	lowest = dup(0);
	close(lowest);
	getrlimit(RLIMIT_NOFILE, &old);
	rl = old;
	rl.rlim_cur = lowest;
	setrlimit(RLIMIT_NOFILE, &rl);
	errno = 0;
	CHECK(pdopenpid(pid, 0) == -1 && errno == EMFILE, "%s",
	    strerror(errno));
	setrlimit(RLIMIT_NOFILE, &old);
	CHECK(kill(pid, 0) == 0 && waitpid(pid, &st, WNOHANG) == 0,
	    "killed or moved");
	kill(pid, SIGKILL);
	waitpid(pid, &st, 0);

	/* Bad flags, no such process, one that has exited. */
	errno = 0;
	CHECK(pdopenpid(getpid(), PD_NOWAITPID) == -1 && errno == EINVAL,
	    "%s", strerror(errno));
	errno = 0;
	CHECK(pdopenpid(99999, 0) == -1 && errno == ESRCH, "%s",
	    strerror(errno));
	pid = fork();
	if (pid == 0)
		_exit(0);
	while (kill(pid, 0) == 0 && waitpid(pid, &st, WNOHANG | WNOWAIT) == 0)
		usleep(1000);
	errno = 0;
	CHECK(pdopenpid(pid, 0) == -1 && errno == EBUSY, "%s",
	    strerror(errno));
	waitpid(pid, &st, 0);

	/* In capability mode: one's own child only, else ECAPMODE. */
	pid = fork();
	if (pid == 0) {
		pid_t kid = sleeper();
		int fd, ok = 1;

		cap_enter();
		fd = pdopenpid(kid, 0);
		if (fd < 0)
			ok = 0;
		if (pdopenpid(getppid(), 0) != -1 || errno != ECAPMODE)
			ok = 0;
		if (pdopenpid(99999, 0) != -1 || errno != ECAPMODE)
			ok = 0;
		close(fd);
		_exit(ok ? 0 : 1);
	}
	CHECK(waitpid(pid, &st, 0) == pid && WIFEXITED(st) &&
	    WEXITSTATUS(st) == 0, "in capability mode: %#x", st);
}

static void
duplicated(void)
{
	struct msghdr mh;
	struct iovec iov;
	char c = 0, cbuf[CMSG_SPACE(sizeof(int))];
	struct cmsghdr *cm;
	char path[] = "/tmp/pdopen.XXXXXX", junk[200];
	int sync[2], back[2], sv[2], pd, fd, kq, st, theirs[2];
	pid_t pid;

	fd = mkstemp(path);
	memset(junk, 'x', sizeof(junk));
	write(fd, junk, sizeof(junk));
	close(fd);
	pipe(sync);
	pipe(back);
	pid = fork();
	if (pid == 0) {
		theirs[0] = open(path, O_RDONLY);
		theirs[1] = kqueue();
		write(back[1], theirs, sizeof(theirs));
		read(sync[0], &c, 1);
		lseek(theirs[0], 123, SEEK_SET);
		write(back[1], &c, 1);
		read(sync[0], &c, 1);
		_exit(0);
	}
	read(back[0], theirs, sizeof(theirs));
	pd = pdopenpid(pid, 0);
	CHECK(pd >= 0, "%s", strerror(errno));
	fd = pddupfd(pd, theirs[0], 0);
	CHECK(fd >= 0, "%s", strerror(errno));
	CHECK((fcntl(fd, F_GETFD) & FD_CLOEXEC) != 0, "no close on exec");
	CHECK(lseek(fd, 0, SEEK_CUR) == 0, "offset");
	write(sync[1], &c, 1);
	read(back[0], &c, 1);
	CHECK(lseek(fd, 0, SEEK_CUR) == 123, "not the same file");
	errno = 0;
	CHECK(pddupfd(pd, theirs[1], 0) == -1 && errno == EOPNOTSUPP,
	    "kqueue: %s", strerror(errno));
	errno = 0;
	CHECK(pddupfd(pd, theirs[0], 1) == -1 && errno == EINVAL, "%s",
	    strerror(errno));
	errno = 0;
	CHECK(pddupfd(fd, theirs[0], 0) == -1 && errno == EINVAL,
	    "not a process descriptor: %s", strerror(errno));
	errno = 0;
	CHECK(pddupfd(pd, 1000, 0) == -1 && errno == EBADF, "%s",
	    strerror(errno));
	write(sync[1], &c, 1);
	CHECK(pdwait(pd, &st, WEXITED, NULL, NULL) == 0, "%s",
	    strerror(errno));
	close(fd);
	close(pd);
	waitpid(pid, &st, 0);
	unlink(path);

	/* Nor does a kqueue travel in a message. */
	socketpair(AF_UNIX, SOCK_STREAM, 0, sv);
	kq = kqueue();
	memset(&mh, 0, sizeof(mh));
	iov.iov_base = &c;
	iov.iov_len = 1;
	mh.msg_iov = &iov;
	mh.msg_iovlen = 1;
	mh.msg_control = cbuf;
	mh.msg_controllen = sizeof(cbuf);
	cm = CMSG_FIRSTHDR(&mh);
	cm->cmsg_level = SOL_SOCKET;
	cm->cmsg_type = SCM_RIGHTS;
	cm->cmsg_len = CMSG_LEN(sizeof(int));
	memcpy(CMSG_DATA(cm), &kq, sizeof(int));
	errno = 0;
	CHECK(sendmsg(sv[0], &mh, 0) == -1 && errno == EOPNOTSUPP,
	    "kqueue sent: %s", strerror(errno));
	close(kq);
	close(sv[0]);
	close(sv[1]);
	close(sync[0]);
	close(sync[1]);
	close(back[0]);
	close(back[1]);
}

static void
traced(void)
{
	struct ptrace_lwpinfo pl;
	struct ptrace_sc_ret sr;
	struct ptrace_child kids[4];
	char name[32];
	pid_t pid;
	int fd, st, i, n;

	/* pdptrace needs the right. */
	pid = pdfork(&fd, 0);
	if (pid == 0) {
		for (;;)
			pause();
	}
	errno = 0;
	CHECK(pdptrace(PT_ATTACH, fd, -1, NULL, 0) == -1 &&
	    errno == ENOTCAPABLE, "%s", strerror(errno));
	close(fd);
	waitpid(pid, &st, 0);

	/* With it, also in capability mode, where ptrace by pid is not. */
	pid = fork();
	if (pid == 0) {
		pid_t kid;
		int ok = 1;

		kid = pdfork(&fd, PD_PTRACE_CAP);
		if (kid == 0) {
			for (;;)
				pause();
		}
		cap_enter();
		if (ptrace(PT_ATTACH, kid, NULL, 0) != -1 || errno != ECAPMODE)
			ok = 0;
		if (pdptrace(PT_ATTACH, fd, -1, NULL, 0) != 0)
			ok = 0;
		else if (waitpid(kid, &st, 0) != kid || !WIFSTOPPED(st))
			ok = 0;
		else if (pdptrace(PT_DETACH, fd, -1, (caddr_t)1, 0) != 0)
			ok = 0;
		close(fd);
		_exit(ok ? 0 : 1);
	}
	CHECK(waitpid(pid, &st, 0) == pid && WIFEXITED(st) &&
	    WEXITSTATUS(st) == 0, "pdptrace in capability mode: %#x", st);

	/* A call answered at its entry. */
	pid = fork();
	if (pid == 0) {
		ptrace(PT_TRACE_ME, 0, NULL, 0);
		raise(SIGSTOP);
		_exit(syscall(SYS_getpid) == 4242 ? 0 : 1);
	}
	CHECK(waitpid(pid, &st, 0) == pid && WIFSTOPPED(st), "%#x", st);

	/* The children, and what this process is to each. */
	n = ptrace(PT_GET_CHILDREN, getpid(), NULL, 0);
	CHECK(n == 1, "%d children", n);
	n = ptrace(PT_GET_CHILDREN, getpid(), (caddr_t)kids, sizeof(kids));
	CHECK(n == 1 && kids[0].pid == pid &&
	    kids[0].flags == (PTCHLD_TRACED | PTCHLD_TRACED_BY_ME),
	    "%d: %d %#x", n, kids[0].pid, kids[0].flags);
	errno = 0;
	CHECK(ptrace(PT_GET_CHILDREN, getpid(), (caddr_t)kids, 1) == -1 &&
	    errno == ENOMEM, "%s", strerror(errno));
	CHECK(ptrace(PT_GET_ABI_NAME, pid, name, sizeof(name)) == 0 &&
	    strcmp(name, "FreeBSD ELF64") == 0, "%s", name);
	errno = 0;
	CHECK(ptrace(PT_GET_ABI_NAME, pid, name, 5) == -1 && errno == ENOMEM,
	    "%s", strerror(errno));

	/* Not at a call's entry: refused. */
	memset(&sr, 0, sizeof(sr));
	errno = 0;
	CHECK(ptrace(PT_SET_SC_RET, pid, (caddr_t)&sr, sizeof(sr)) == -1 &&
	    errno == EINVAL, "%s", strerror(errno));
	for (i = 0; i < 20; i++) {
		ptrace(PT_TO_SCE, pid, (caddr_t)1, 0);
		if (waitpid(pid, &st, 0) != pid || !WIFSTOPPED(st))
			break;
		if (ptrace(PT_LWPINFO, pid, (caddr_t)&pl, sizeof(pl)) == 0 &&
		    (pl.pl_flags & PL_FLAG_SCE) != 0 &&
		    pl.pl_syscall_code == SYS_getpid)
			break;
	}
	CHECK(i < 20, "no entry to getpid");
	errno = 0;
	CHECK(ptrace(PT_SET_SC_RET, pid, (caddr_t)&sr, 3) == -1 &&
	    errno == EINVAL, "size: %s", strerror(errno));
	sr.sr_retval[0] = 4242;
	CHECK(ptrace(PT_SET_SC_RET, pid, (caddr_t)&sr, sizeof(sr)) == 0,
	    "%s", strerror(errno));
	/* Detached: no more stops at calls. */
	ptrace(PT_DETACH, pid, (caddr_t)1, 0);
	CHECK(waitpid(pid, &st, 0) == pid && WIFEXITED(st) &&
	    WEXITSTATUS(st) == 0, "getpid was made: %#x", st);
}

static void
swapped(void)
{
	char dir[] = "/tmp/pdopen.XXXXXX", a[64], b[64], ufs[] = "/pdopen.XXXXXX";
	struct iovec iov[4];
	struct stat sa, sb;
	int fd;

	if (mkdtemp(dir) == NULL)
		return;
	iov[0].iov_base = __DECONST(char *, "fstype");
	iov[0].iov_len = sizeof("fstype");
	iov[1].iov_base = __DECONST(char *, "tmpfs");
	iov[1].iov_len = sizeof("tmpfs");
	iov[2].iov_base = __DECONST(char *, "fspath");
	iov[2].iov_len = sizeof("fspath");
	iov[3].iov_base = dir;
	iov[3].iov_len = strlen(dir) + 1;
	CHECK(nmount(iov, 4, 0) == 0, "tmpfs: %s", strerror(errno));

	/* A file system's root says it is a mount point (15.2). */
	CHECK(stat(dir, &sa) == 0 && (sa.st_bsdflags & SFBSD_MNTPOINT) != 0,
	    "mount point not marked: %#x", sa.st_bsdflags);
	fd = open(dir, O_RDONLY | O_DIRECTORY);
	CHECK(fstat(fd, &sa) == 0 && (sa.st_bsdflags & SFBSD_MNTPOINT) != 0,
	    "fstat: mount point not marked");
	close(fd);
	CHECK(stat("/", &sa) == 0 && (sa.st_bsdflags & SFBSD_MNTPOINT) != 0,
	    "/ not marked");
	CHECK(stat("/etc", &sa) == 0 && (sa.st_bsdflags & SFBSD_MNTPOINT) == 0,
	    "/etc marked");

	snprintf(a, sizeof(a), "%s/a", dir);
	snprintf(b, sizeof(b), "%s/b", dir);
	close(open(a, O_CREAT | O_WRONLY, 0600));
	mkdir(b, 0700);
	snprintf(b, sizeof(b), "%s/b/inside", dir);
	close(open(b, O_CREAT | O_WRONLY, 0600));
	snprintf(b, sizeof(b), "%s/b", dir);
	CHECK(renameat2(AT_FDCWD, a, AT_FDCWD, b, RENAME_EXCHANGE) == 0,
	    "%s", strerror(errno));
	CHECK(stat(a, &sa) == 0 && S_ISDIR(sa.st_mode) && stat(b, &sb) == 0 &&
	    S_ISREG(sb.st_mode), "not swapped");
	errno = 0;
	CHECK(renameat2(AT_FDCWD, a, AT_FDCWD, b,
	    RENAME_EXCHANGE | RENAME_NOREPLACE) == -1 && errno == EINVAL,
	    "%s", strerror(errno));
	snprintf(b, sizeof(b), "%s/none", dir);
	errno = 0;
	CHECK(renameat2(AT_FDCWD, a, AT_FDCWD, b, RENAME_EXCHANGE) == -1 &&
	    errno == ENOENT, "%s", strerror(errno));
	snprintf(b, sizeof(b), "%s/a/inside", dir);
	unlink(b);
	snprintf(b, sizeof(b), "%s/b", dir);
	rmdir(a);
	unlink(b);
	CHECK(unmount(dir, 0) == 0, "%s", strerror(errno));
	rmdir(dir);

	/* UFS cannot. */
	fd = mkstemp(ufs);
	if (fd < 0)
		return;
	close(fd);
	snprintf(a, sizeof(a), "%s.2", ufs);
	close(open(a, O_CREAT | O_WRONLY, 0600));
	errno = 0;
	CHECK(renameat2(AT_FDCWD, ufs, AT_FDCWD, a, RENAME_EXCHANGE) == -1 &&
	    errno == EOPNOTSUPP, "on UFS: %s", strerror(errno));
	unlink(ufs);
	unlink(a);
}

static void
kenv_read(void)
{
	char name[128], value[KENV_MVALLEN + 1], *eq;
	int off = 0, on = 1, st;
	pid_t pid;

	if (kenv(KENV_DUMP, NULL, name, sizeof(name)) < 0)
		return;
	name[sizeof(name) - 1] = 0;
	if ((eq = strchr(name, '=')) == NULL)
		return;
	*eq = 0;
	CHECK(sysctlbyname("security.bsd.unprivileged_kenv_read", NULL, NULL,
	    &off, sizeof(off)) == 0, "%s", strerror(errno));
	pid = fork();
	if (pid == 0) {
		int ok = 1;

		setuid(65534);
		if (kenv(KENV_GET, name, value, sizeof(value)) != -1 ||
		    errno != EPERM)
			ok = 0;
		if (kenv(KENV_DUMP, NULL, NULL, 0) != -1 || errno != EPERM)
			ok = 0;
		_exit(ok ? 0 : 1);
	}
	CHECK(waitpid(pid, &st, 0) == pid && WIFEXITED(st) &&
	    WEXITSTATUS(st) == 0, "read without the privilege: %#x", st);
	CHECK(kenv(KENV_GET, name, value, sizeof(value)) > 0,
	    "root: %s", strerror(errno));
	sysctlbyname("security.bsd.unprivileged_kenv_read", NULL, NULL, &on,
	    sizeof(on));
	pid = fork();
	if (pid == 0) {
		setuid(65534);
		_exit(kenv(KENV_GET, name, value, sizeof(value)) > 0 ? 0 : 1);
	}
	CHECK(waitpid(pid, &st, 0) == pid && WIFEXITED(st) &&
	    WEXITSTATUS(st) == 0, "read with the setting on: %#x", st);
}

int
main(void)
{
	pid_t pid;
	int st;

	/* Below process 1, whose children cannot ask to be traced. */
	pid = fork();
	if (pid == 0) {
		opened();
		duplicated();
		traced();
		swapped();
		kenv_read();
		_exit(failed);
	}
	if (waitpid(pid, &st, 0) != pid || !WIFEXITED(st) ||
	    WEXITSTATUS(st) != 0)
		failed = 1;
	if (!failed)
		printf("pdopen: ok\n");
	return (failed);
}
