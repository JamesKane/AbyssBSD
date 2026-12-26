/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * procstate: checks what wait(2), kqueue(2), setpgid(2) and the reaper see
 * of a process as it goes from running to a zombie to gone.
 *
 * Runs on FreeBSD too. Exits 0 on success; prints what failed otherwise.
 */

#include <sys/types.h>
#include <sys/event.h>
#include <sys/proc.h>
#include <sys/procctl.h>
#include <sys/sysctl.h>
#include <sys/user.h>
#include <sys/wait.h>

#include <err.h>
#include <errno.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define ROUNDS 3000

static int failed;

static void
check(const char *what, long got, long want)
{
	if (got != want) {
		printf("procstate: FAIL: %s: %ld, not %ld\n", what, got, want);
		failed = 1;
	}
}

static void
nothing(int sig __unused)
{
}

static pid_t
forked(void)
{
	pid_t pid;

	fflush(stdout);
	if ((pid = fork()) == -1)
		err(1, "fork");
	return (pid);
}

/* A child that has exited, not collected. */
static pid_t
zombie(void)
{
	siginfo_t si;
	pid_t pid;

	if ((pid = forked()) == 0)
		_exit(3);
	if (waitid(P_PID, pid, &si, WEXITED | WNOWAIT) != 0)
		err(1, "waitid");
	return (pid);
}

static void
waits(void)
{
	sigset_t chld, pending;
	struct sigaction sa, old;
	pid_t pid;
	int status, r;

	/* A wait that does not ask for exits does not select a zombie. */
	pid = zombie();
	r = wait6(P_PID, pid, &status, WSTOPPED | WNOHANG, NULL, NULL);
	check("wait6(WSTOPPED) of a zombie", r, -1);
	if (r == -1)
		check("its errno", errno, ECHILD);
	if (r != pid)
		(void)waitpid(pid, &status, 0);

	pid = zombie();
	r = wait6(P_UID, getuid(), &status, WEXITED | WNOHANG, NULL, NULL);
	check("wait6(P_UID) finds the child", r, pid);
	if (r != pid)
		(void)waitpid(pid, &status, 0);
	pid = zombie();
	r = wait6(P_GID, getegid(), &status, WEXITED | WNOHANG, NULL, NULL);
	check("wait6(P_GID) finds the child", r, pid);
	if (r != pid)
		(void)waitpid(pid, &status, 0);
	pid = zombie();
	r = wait6(P_UID, getuid() + 1, &status, WEXITED | WNOHANG, NULL, NULL);
	check("wait6(P_UID) of another user", r, -1);
	r = wait6(P_SID, getsid(0), &status, WEXITED | WNOHANG, NULL, NULL);
	check("wait6(P_SID) finds the child", r, pid);
	if (r != pid)
		(void)waitpid(pid, &status, 0);

	r = wait6(P_ALL, 0, &status, WNOHANG, NULL, NULL);
	check("wait6 for no kind of event", r, -1);
	if (r == -1)
		check("its errno", errno, EINVAL);

	/* Collecting a child takes its SIGCHLD off the queue. */
	memset(&sa, 0, sizeof(sa));
	sa.sa_handler = nothing;
	sigaction(SIGCHLD, &sa, &old);
	sigemptyset(&chld);
	sigaddset(&chld, SIGCHLD);
	sigprocmask(SIG_BLOCK, &chld, NULL);
	pid = zombie();
	sigpending(&pending);
	check("SIGCHLD is pending for a zombie", sigismember(&pending, SIGCHLD), 1);
	(void)waitpid(pid, &status, 0);
	sigpending(&pending);
	check("SIGCHLD is pending once it is collected",
	    sigismember(&pending, SIGCHLD), 0);
	sigprocmask(SIG_UNBLOCK, &chld, NULL);
	sigaction(SIGCHLD, &old, NULL);
}

static void
groups(void)
{
	int mib[4] = { CTL_KERN, KERN_PROC, KERN_PROC_PATHNAME, -1 };
	char self[1024];
	size_t len = sizeof(self);
	pid_t pid, grand;
	int up[2], hold[2], in[2], status, r;
	char c;

	/* A child that has run execve is out of its parent's reach. */
	if (sysctl(mib, 4, self, &len, NULL, 0) != 0)
		err(1, "its own path");
	if (pipe(hold) != 0 || pipe(up) != 0 || pipe(in) != 0)
		err(1, "pipe");
	if ((pid = forked()) == 0) {
		dup2(in[0], STDIN_FILENO);
		dup2(up[1], STDOUT_FILENO);
		execl(self, "procstate", "wait", NULL);
		_exit(1);
	}
	close(up[1]);
	check("the program runs", read(up[0], &c, 1), 1);
	close(up[0]);
	close(in[0]);
	r = setpgid(pid, 0);
	check("setpgid of a child after execve", r, -1);
	if (r == -1)
		check("its errno", errno, EACCES);
	kill(pid, SIGKILL);
	(void)waitpid(pid, &status, 0);
	close(in[1]);

	/* A grandchild is within it. */
	if (pipe(up) != 0)
		err(1, "pipe");
	if ((pid = forked()) == 0) {
		close(hold[1]);
		if ((grand = forked()) != 0)
			(void)write(up[1], &grand, sizeof(grand));
		(void)read(hold[0], &c, 1);
		_exit(0);
	}
	(void)read(up[0], &grand, sizeof(grand));
	r = setpgid(grand, 0);
	check("setpgid of a grandchild", r, 0);
	close(hold[1]);
	(void)waitpid(pid, &status, 0);
}

/* A child whose parent keeps no zombies goes to its reaper. */
static void
reaper(void)
{
	pid_t top, middle, child, got;
	int up[2], status, ok;

	if ((top = forked()) == 0) {
		if (procctl(P_PID, 0, PROC_REAP_ACQUIRE, NULL) != 0)
			_exit(10);
		if (pipe(up) != 0)
			_exit(11);
		if ((middle = forked()) == 0) {
			signal(SIGCHLD, SIG_IGN);
			if ((child = forked()) == 0)
				_exit(5);
			(void)write(up[1], &child, sizeof(child));
			sleep(2);
			_exit(6);
		}
		(void)read(up[0], &child, sizeof(child));
		/* Whichever is first: the middle one goes on for 2 s. */
		got = waitpid(-1, &status, 0);
		ok = got == child && WIFEXITED(status) &&
		    WEXITSTATUS(status) == 5;
		kill(middle, SIGKILL);
		(void)waitpid(middle, &status, 0);
		_exit(ok ? 0 : 1);
	}
	(void)waitpid(top, &status, 0);
	check("the reaper collects it (exit status)", WEXITSTATUS(status), 0);
}

/* NOTE_EXIT comes however soon the child is collected. */
static void
notes(void)
{
	struct timespec soon = { 0, 200000000 };
	struct kevent kev;
	int kq, status, lost = 0;
	pid_t pid;

	for (int i = 0; i < ROUNDS; i++) {
		if ((kq = kqueue()) == -1)
			err(1, "kqueue");
		if ((pid = forked()) == 0) {
			for (volatile int j = 0; j < 20000; j++)
				;
			_exit(0);
		}
		EV_SET(&kev, pid, EVFILT_PROC, EV_ADD, NOTE_EXIT, 0, NULL);
		if (kevent(kq, &kev, 1, NULL, 0, NULL) != 0)
			err(1, "kevent");
		while (waitpid(pid, &status, WNOHANG) == 0)
			;
		if (kevent(kq, NULL, 0, &kev, 1, &soon) != 1)
			lost++;
		close(kq);
	}
	check("NOTE_EXITs lost", lost, 0);
}

/* However soon a child is collected, its SIGCHLD does not come after. */
static void
signals(void)
{
	struct sigaction sa, old;
	sigset_t chld, pending;
	int status, late = 0;
	pid_t pid;

	memset(&sa, 0, sizeof(sa));
	sa.sa_handler = nothing;
	sigaction(SIGCHLD, &sa, &old);
	sigemptyset(&chld);
	sigaddset(&chld, SIGCHLD);
	sigprocmask(SIG_BLOCK, &chld, NULL);
	for (int i = 0; i < ROUNDS; i++) {
		if ((pid = forked()) == 0)
			_exit(0);
		while (waitpid(pid, &status, WNOHANG) == 0)
			;
		/* Long enough for a signal still on its way. */
		for (volatile int j = 0; j < 20000; j++)
			;
		sigpending(&pending);
		if (sigismember(&pending, SIGCHLD)) {
			late++;
			sigwait(&chld, &status);
		}
	}
	sigprocmask(SIG_UNBLOCK, &chld, NULL);
	sigaction(SIGCHLD, &old, NULL);
	check("SIGCHLDs pending after their child was collected", late, 0);
}

/* A fork's child has not called execve, whatever its parent did. */
static void
flags(void)
{
	struct kinfo_proc k;
	size_t len = sizeof(k);
	int mib[4] = { CTL_KERN, KERN_PROC, KERN_PROC_PID, 0 };
	int status;
	pid_t pid;

	mib[3] = getpid();
	if (sysctl(mib, 4, &k, &len, NULL, 0) != 0)
		err(1, "sysctl");
	check("P_EXEC of this program", (k.ki_flag & P_EXEC) != 0, 1);
	mib[3] = pid = zombie();
	len = sizeof(k);
	if (sysctl(mib, 4, &k, &len, NULL, 0) != 0)
		err(1, "sysctl");
	check("P_EXEC of its fork", (k.ki_flag & P_EXEC) != 0, 0);
	(void)waitpid(pid, &status, 0);
}

/* wait6's siginfo has the whole of an exit's code, and whose it was. */
static void
siginfo(void)
{
	siginfo_t si;
	pid_t pid;
	int st;

	if ((pid = fork()) == 0) {
		(void)seteuid(1001);
		_exit(0x5a5a5a5a);
	}
	memset(&si, 0, sizeof(si));
	check("wait6", wait6(P_PID, pid, &st, WEXITED, NULL, &si), pid);
	check("the status", WEXITSTATUS(st), 0x5a);
	check("si_status", si.si_status, 0x5a5a5a5a);
	check("si_uid", si.si_uid, 1001);
	check("si_pid", si.si_pid, pid);
}

int
main(int argc, char **argv)
{
	char c = 0;

	/* What groups() runs: says so, then waits to be killed. */
	if (argc > 1 && strcmp(argv[1], "wait") == 0) {
		(void)write(STDOUT_FILENO, &c, 1);
		(void)read(STDIN_FILENO, &c, 1);
		return (0);
	}
	flags();
	waits();
	groups();
	reaper();
	notes();
	signals();
	siginfo();
	if (!failed)
		printf("procstate: ok\n");
	return (failed);
}
