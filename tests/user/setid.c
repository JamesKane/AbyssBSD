/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * setid: what a user reaches of a set-user-ID program. Runs on a tmpfs on
 * /mnt, with copies of itself.
 *
 * Run by a user, the program has its owner's id and is tainted; run by a
 * process that is traced, it has neither. A process that runs one again and
 * again, and between them a program of its own, never shows another of its
 * user's processes the set-id program (its auxiliary vector here), which
 * FreeBSD 15.1.0 could (SA-26:39): asked, it is refused or answers for the
 * other program. Nor can one be attached to so that the
 * set-id program then runs, with its ids, traced.
 *
 * Runs on FreeBSD 15.2 too (as root, with nothing mounted on /mnt), where
 * the expected answers come from.
 *
 * Exits 0 on success; prints what failed otherwise.
 */

#include <sys/param.h>
#include <sys/mount.h>
#include <sys/ptrace.h>
#include <sys/stat.h>
#include <sys/sysctl.h>
#include <sys/uio.h>
#include <sys/user.h>
#include <sys/wait.h>

#include <elf.h>
#include <errno.h>
#include <fcntl.h>
#include <grp.h>
#include <sched.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#define	NOBODY	65534
#define	PLAIN	"/mnt/plain"
#define	SETID	"/mnt/setid"
/* How long each race runs. */
#define	RACE_NS	400000000L

static int failed;

#define	CHECK(cond, ...) do {						\
	if (!(cond)) {							\
		printf("setid: line %d: %s: ", __LINE__, #cond);	\
		printf(__VA_ARGS__);					\
		printf("\n");						\
		failed = 1;						\
	}								\
} while (0)

#define	OK(r) do {							\
	errno = 0;							\
	long r_ = (long)(r);						\
	CHECK(r_ != -1, "failed: %s", strerror(errno));			\
} while (0)

static void
copy_self(const char *to, mode_t mode)
{
	static char buf[65536];
	char self[PATH_MAX];
	int mib[] = { CTL_KERN, KERN_PROC, KERN_PROC_PATHNAME, -1 };
	size_t len = sizeof(self);
	ssize_t n;
	int in, out;

	OK(sysctl(mib, 4, self, &len, NULL, 0));
	in = open(self, O_RDONLY);
	out = open(to, O_WRONLY | O_CREAT | O_EXCL, 0755);
	CHECK(in >= 0 && out >= 0, "%s: %s", self, strerror(errno));
	while ((n = read(in, buf, sizeof(buf))) > 0)
		CHECK(write(out, buf, n) == n, "%s", strerror(errno));
	close(in);
	close(out);
	OK(chmod(to, mode));
}

static void
become_nobody(void)
{
	gid_t gid = NOBODY;

	OK(setgroups(1, &gid));
	OK(setresgid(gid, gid, gid));
	OK(setresuid(NOBODY, NOBODY, NOBODY));
}

/* Runs `f` as nobody in its own process; what it finds wrong counts. */
static void
as_nobody(void (*f)(void))
{
	pid_t pid;
	int status;

	fflush(stdout);
	pid = fork();
	if (pid == 0) {
		failed = 0;
		become_nobody();
		f();
		fflush(stdout);
		_exit(failed);
	}
	CHECK(waitpid(pid, &status, 0) == pid && status == 0,
	    "as nobody: %#x", status);
}

/* `report`: the exit status says who the program runs as. */
static int
report(void)
{
	return ((geteuid() == 0 ? 1 : 0) | (issetugid() ? 2 : 0) |
	    (getuid() == NOBODY ? 4 : 0));
}

static int
run_report(const char *path, int traced)
{
	char *argv[] = { __DECONST(char *, path),
	    __DECONST(char *, "report"), NULL };
	char *env[] = { NULL };
	pid_t pid;
	int status;

	pid = fork();
	if (pid == 0) {
		if (traced && ptrace(PT_TRACE_ME, 0, NULL, 0) != 0)
			_exit(100);
		execve(path, argv, env);
		_exit(101);
	}
	while (waitpid(pid, &status, 0) == pid && WIFSTOPPED(status)) {
		if (ptrace(PT_CONTINUE, pid, (caddr_t)1, 0) != 0) {
			CHECK(0, "PT_CONTINUE: %s", strerror(errno));
			kill(pid, SIGKILL);
		}
	}
	return (WIFEXITED(status) ? WEXITSTATUS(status) : -1);
}

static void
traced(void)
{
	int r;

	r = run_report(PLAIN, 0);
	CHECK(r == 4, "plain: %d", r);
	r = run_report(SETID, 0);
	CHECK(r == 7, "set-id: %d", r);
	r = run_report(PLAIN, 1);
	CHECK(r == 4, "plain, traced: %d", r);
	r = run_report(SETID, 1);
	CHECK(r == 4, "set-id, traced: %d", r);
}

/*
 * `turn`: run as the set-id program, whose environment has two strings,
 * gives its ids up and runs the plain one; run as that, the set-id one again.
 */
static int
turn(void)
{
	char *argv[] = { NULL, __DECONST(char *, "turn"), NULL };
	char *plain[] = { __DECONST(char *, "OPEN=1"), NULL };
	char *secret[] = { __DECONST(char *, "ONE=1"),
	    __DECONST(char *, "TWO=2"), NULL };
	int is_setid = geteuid() == 0;

	if (is_setid && setresuid(NOBODY, NOBODY, NOBODY) != 0)
		return (1);
	/*
	 * The plain program is what the others can reach. Where they all
	 * share one CPU (the boot tier runs each program on one), they would
	 * otherwise get it only when it is preempted there.
	 */
	if (!is_setid)
		sched_yield();
	argv[0] = __DECONST(char *, is_setid ? PLAIN : SETID);
	execve(argv[0], argv, is_setid ? plain : secret);
	return (1);
}

static pid_t
start_turning(void)
{
	char *argv[] = { __DECONST(char *, PLAIN),
	    __DECONST(char *, "turn"), NULL };
	char *env[] = { __DECONST(char *, "OPEN=1"), NULL };
	pid_t pid = fork();

	if (pid == 0) {
		execve(PLAIN, argv, env);
		_exit(1);
	}
	CHECK(pid > 0, "fork: %s", strerror(errno));
	return (pid);
}

static long
since(const struct timespec *t0)
{
	struct timespec t;

	clock_gettime(CLOCK_MONOTONIC, &t);
	return ((t.tv_sec - t0->tv_sec) * 1000000000L +
	    (t.tv_nsec - t0->tv_nsec));
}

static void
looking(void)
{
	Elf_Auxinfo aux[64];
	struct timespec t0;
	pid_t pid = start_turning();
	int mib[] = { CTL_KERN, KERN_PROC, KERN_PROC_AUXV, pid };
	long answers = 0, leaks = 0, odd = 0, tries = 0;
	int error = 0, status;
	size_t i, len;

	clock_gettime(CLOCK_MONOTONIC, &t0);
	while (since(&t0) < RACE_NS) {
		tries++;
		len = sizeof(aux);
		if (sysctl(mib, 4, aux, &len, NULL, 0) != 0) {
			if (errno != EPERM && errno != EBUSY &&
			    errno != ESRCH) {
				odd++;
				error = errno;
			}
			continue;
		}
		answers++;
		for (i = 0; i < len / sizeof(aux[0]); i++)
			if (aux[i].a_type == AT_ENVC &&
			    aux[i].a_un.a_val != 1)
				leaks++;
	}
	CHECK(leaks == 0, "%ld of %ld answers were the set-id program's",
	    leaks, answers);
	CHECK(answers > 0, "no answer in %ld tries", tries);
	/* Its stack being built, or torn down, is FreeBSD's ENOMEM. */
	CHECK(odd == 0 || error == ENOMEM || error == EFAULT,
	    "%ld failures: %s", odd, strerror(error));
	kill(pid, SIGKILL);
	OK(waitpid(pid, &status, 0));
	/* It lived until now, whatever was done to it. */
	CHECK(WIFSIGNALED(status) && WTERMSIG(status) == SIGKILL,
	    "ended on its own: %#x", status);
}

static void
attaching(void)
{
	struct timespec t0;
	struct kinfo_proc kp;
	pid_t pid = start_turning();
	int mib[] = { CTL_KERN, KERN_PROC, KERN_PROC_PID, pid };
	long attached = 0, wrong = 0;
	int status;
	size_t len;

	clock_gettime(CLOCK_MONOTONIC, &t0);
	while (since(&t0) < RACE_NS) {
		if (ptrace(PT_ATTACH, pid, NULL, 0) != 0)
			continue;
		attached++;
		if (waitpid(pid, &status, 0) != pid || !WIFSTOPPED(status)) {
			wrong++;
			break;
		}
		len = sizeof(kp);
		if (sysctl(mib, 4, &kp, &len, NULL, 0) != 0 ||
		    kp.ki_uid != NOBODY || kp.ki_svuid != NOBODY)
			wrong++;
		if (ptrace(PT_DETACH, pid, (caddr_t)1, 0) != 0) {
			wrong++;
			break;
		}
	}
	CHECK(wrong == 0, "%ld of %ld", wrong, attached);
	CHECK(attached > 0, "never attached");
	kill(pid, SIGKILL);
	OK(waitpid(pid, &status, 0));
	/* It lived until now, whatever was done to it. */
	CHECK(WIFSIGNALED(status) && WTERMSIG(status) == SIGKILL,
	    "ended on its own: %#x", status);
}

int
main(int argc, char **argv)
{
	struct iovec iov[6];
	const char *opts[] = { "fstype", "tmpfs", "fspath", "/mnt", "from",
	    "tmpfs" };
	int i;

	if (argc > 1 && strcmp(argv[1], "report") == 0)
		return (report());
	if (argc > 1 && strcmp(argv[1], "turn") == 0)
		return (turn());
	for (i = 0; i < 6; i++) {
		iov[i].iov_base = __DECONST(char *, opts[i]);
		iov[i].iov_len = strlen(opts[i]) + 1;
	}
	if (nmount(iov, 6, 0) != 0) {
		printf("setid: tmpfs on /mnt: %s\n", strerror(errno));
		return (1);
	}
	OK(chmod("/mnt", 0755));
	copy_self(PLAIN, 0755);
	copy_self(SETID, 04755);
	as_nobody(traced);
	as_nobody(looking);
	as_nobody(attaching);
	OK(unlink(PLAIN));
	OK(unlink(SETID));
	OK(unmount("/mnt", 0));
	if (!failed)
		printf("setid: ok\n");
	return (failed);
}
