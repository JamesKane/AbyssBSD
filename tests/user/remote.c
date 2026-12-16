/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * remote: calls a debugger makes in its tracee (PT_SC_REMOTE). Signals
 * that wait, or come while such a call sleeps, start no stop inside it and
 * are not used up: one that comes interrupts the sleep, and all are
 * reported once the process goes on (in FreeBSD 15.1.0 the stop nested in
 * the call, SA-26:103). Those that wait already let it sleep. An exec
 * works with a signal waiting.
 *
 * Runs on FreeBSD 15.2 too, where the expected answers come from.
 *
 * Exits 0 on success; prints what failed otherwise.
 */

#include <sys/param.h>
#include <sys/ptrace.h>
#include <sys/syscall.h>
#include <sys/sysctl.h>
#include <sys/user.h>
#include <sys/wait.h>

#include <errno.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static int failed;

#define	CHECK(cond, ...) do {						\
	if (!(cond)) {							\
		printf("remote: line %d: %s: ", __LINE__, #cond);	\
		printf(__VA_ARGS__);					\
		printf("\n");						\
		failed = 1;						\
	}								\
} while (0)

static void
handler(int sig __unused)
{
}

/* A child stopped for us at its SIGSTOP; let go, it exits with 7. */
static pid_t
tracee(void)
{
	struct sigaction sa;
	pid_t pid;
	int sig, status;

	fflush(stdout);
	pid = fork();
	if (pid == 0) {
		memset(&sa, 0, sizeof(sa));
		sa.sa_handler = handler;
		for (sig = SIGRTMIN; sig < SIGRTMIN + 40; sig++)
			sigaction(sig, &sa, NULL);
		sigaction(SIGUSR1, &sa, NULL);
		sigaction(SIGUSR2, &sa, NULL);
		if (ptrace(PT_TRACE_ME, 0, NULL, 0) != 0)
			_exit(1);
		raise(SIGSTOP);
		_exit(7);
	}
	CHECK(waitpid(pid, &status, 0) == pid && WIFSTOPPED(status) &&
	    WSTOPSIG(status) == SIGSTOP, "%#x", status);
	return (pid);
}

static int
call(pid_t pid, int number, syscallarg_t *args, u_int n, syscallarg_t *ret)
{
	struct ptrace_sc_remote r;

	memset(&r, 0, sizeof(r));
	r.pscr_syscall = number;
	r.pscr_nargs = n;
	r.pscr_args = args;
	CHECK(ptrace(PT_SC_REMOTE, pid, (caddr_t)&r, sizeof(r)) == 0, "%s",
	    strerror(errno));
	if (ret != NULL)
		*ret = r.pscr_ret.sr_retval[0];
	return (r.pscr_ret.sr_error);
}

/* The stop a request leaves the process in is reported again. */
static void
stopped(pid_t pid)
{
	int status = 0;

	CHECK(waitpid(pid, &status, 0) == pid && WIFSTOPPED(status) &&
	    WSTOPSIG(status) == SIGSTOP, "%#x", status);
}

/* Sends `sig` to `pid` once it sleeps in read(2) on a pipe. */
static pid_t
send_when_asleep(pid_t pid, int sig)
{
	int mib[] = { CTL_KERN, KERN_PROC, KERN_PROC_PID, pid };
	struct kinfo_proc kp;
	pid_t helper;
	size_t len;
	int i, slept = 0;

	helper = fork();
	if (helper != 0)
		return (helper);
	for (i = 0; i < 1000 && !slept; i++) {
		len = sizeof(kp);
		if (sysctl(mib, 4, &kp, &len, NULL, 0) != 0)
			break;
		slept = strcmp(kp.ki_wmesg, "piperd") == 0;
		usleep(2000);
	}
	usleep(20000);
	kill(pid, sig);
	_exit(slept ? 0 : 1);
}

static void
reap(pid_t pid, const char *what)
{
	int status;

	CHECK(waitpid(pid, &status, 0) == pid && status == 0, "%s: %#x", what,
	    status);
}

/* Lets `pid` go on, each signal it stops at discarded; how many did. */
static int
let_go(pid_t pid, int expect)
{
	int n = 0, status;

	for (;;) {
		if (ptrace(PT_CONTINUE, pid, (caddr_t)1, 0) != 0) {
			CHECK(0, "PT_CONTINUE: %s", strerror(errno));
			kill(pid, SIGKILL);
		}
		if (waitpid(pid, &status, 0) != pid) {
			CHECK(0, "waitpid: %s", strerror(errno));
			return (n);
		}
		if (!WIFSTOPPED(status))
			break;
		n++;
	}
	CHECK(WIFEXITED(status) && WEXITSTATUS(status) == expect, "%#x",
	    status);
	return (n);
}

static void
signals(void)
{
	syscallarg_t args[3], ret;
	pid_t helper, pid;
	int error, fd[2], n, sig;
	char c;

	CHECK(pipe(fd) == 0, "%s", strerror(errno));
	pid = tracee();
	error = call(pid, SYS_getpid, NULL, 0, &ret);
	CHECK(error == 0 && ret == (syscallarg_t)pid, "%d %ld", error,
	    (long)ret);
	stopped(pid);

	/* Forty wait before the call, which sleeps all the same. */
	for (sig = SIGRTMIN; sig < SIGRTMIN + 40; sig++)
		CHECK(kill(pid, sig) == 0, "%s", strerror(errno));
	helper = send_when_asleep(pid, SIGUSR2);
	args[0] = fd[0];
	args[1] = (syscallarg_t)(uintptr_t)&c;
	args[2] = 1;
	error = call(pid, SYS_read, args, 3, NULL);
	CHECK(error == EINTR, "read: %d", error);
	stopped(pid);
	reap(helper, "it did not sleep");
	n = let_go(pid, 7);
	CHECK(n == 41, "%d signals reported", n);
	close(fd[0]);
	close(fd[1]);
}

static void
exec(void)
{
	int mib[] = { CTL_KERN, KERN_PROC, KERN_PROC_PATHNAME, -1 };
	char path[MAXPATHLEN];
	char *argv[] = { path, __DECONST(char *, "exit9"), NULL };
	char *env[] = { NULL };
	syscallarg_t args[3];
	size_t len = sizeof(path);
	pid_t pid;
	int error;

	CHECK(sysctl(mib, 4, path, &len, NULL, 0) == 0, "%s", strerror(errno));
	pid = tracee();
	CHECK(kill(pid, SIGWINCH) == 0, "%s", strerror(errno));
	args[0] = (syscallarg_t)(uintptr_t)argv[0];
	args[1] = (syscallarg_t)(uintptr_t)argv;
	args[2] = (syscallarg_t)(uintptr_t)env;
	error = call(pid, SYS_execve, args, 3, NULL);
	/* EJUSTRETURN: the program is in. */
	CHECK(error == -2, "execve: %d", error);
	stopped(pid);
	let_go(pid, 9);
}

static void
leave(void)
{
	syscallarg_t args[1] = { 42 };
	pid_t pid = tracee();

	(void)call(pid, SYS_exit, args, 1, NULL);
	stopped(pid);
	let_go(pid, 42);
}

int
main(int argc, char **argv __unused)
{
	int status;

	if (argc > 1)
		return (9);

	/* Process 1's children cannot ask to be traced: not from it. */
	if (getpid() == 1) {
		pid_t pid = fork();

		if (pid != 0)
			return (waitpid(pid, &status, 0) != pid || status != 0);
	}
	signals();
	exec();
	leave();
	if (!failed)
		printf("remote: ok\n");
	return (failed);
}
