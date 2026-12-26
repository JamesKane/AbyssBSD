/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * kinship: what processes are to each other, as FreeBSD's kern_exit.c,
 * kern_fork.c, kern_proc.c and sys_procdesc.c have it: NOTE_EXIT comes with
 * the zombie; no fork escapes a signal to its group; the newest child is
 * waited for first; a zombie has its group, which cannot be changed; a group
 * that goes with its stopped member hangs it up; and a debugger's zombie goes
 * back to the parent, also as the last descriptor of it closes, unless the parent
 * is not to wait for it. And what ps shows of a job and a routing table.
 *
 * Runs on FreeBSD too. Exits 0 when every check holds; prints each one that
 * fails.
 */

#include <sys/param.h>
#include <sys/event.h>
#include <sys/procctl.h>
#include <sys/procdesc.h>
#include <sys/ptrace.h>
#include <sys/resource.h>
#include <sys/socket.h>
#include <sys/sysctl.h>
#include <sys/user.h>
#include <sys/wait.h>

#include <err.h>
#include <errno.h>
#include <signal.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
#include <unistd.h>

static int failures;

#define	CHECK(cond) do {						\
	if (!(cond)) {							\
		printf("kinship: line %d: %s (errno %d)\n", __LINE__,	\
		    #cond, errno);					\
		failures++;						\
	}								\
} while (0)

static const struct timespec tick = { 0, 1000000 };

static pid_t
sleeper(void)
{
	pid_t pid;

	if ((pid = fork()) == 0) {
		for (;;)
			pause();
	}
	if (pid == -1)
		err(1, "fork");
	return (pid);
}

/* A child that is a zombie by now. */
static pid_t
zombie(void)
{
	siginfo_t si;
	pid_t pid;

	if ((pid = fork()) == 0)
		_exit(0);
	CHECK(waitid(P_PID, pid, &si, WEXITED | WNOWAIT) == 0);
	return (pid);
}

/* Who is told of an exit by a kevent finds the zombie. */
static void
note_exit(void)
{
	struct timespec limit = { 10, 0 };
	struct kevent kev;
	int go[2], kq, lost, status;
	pid_t pid;
	char c = 0;

	lost = 0;
	CHECK((kq = kqueue()) != -1);
	for (int i = 0; i < 2000; i++) {
		if (pipe(go) != 0)
			err(1, "pipe");
		if ((pid = fork()) == 0) {
			(void)read(go[0], &c, 1);
			_exit(0);
		}
		EV_SET(&kev, pid, EVFILT_PROC, EV_ADD | EV_ONESHOT, NOTE_EXIT,
		    0, NULL);
		if (kevent(kq, &kev, 1, NULL, 0, NULL) != 0)
			err(1, "kevent");
		(void)write(go[1], &c, 1);
		if (kevent(kq, NULL, 0, &kev, 1, &limit) != 1)
			errx(1, "no NOTE_EXIT");
		if (waitpid(pid, &status, WNOHANG) != pid) {
			lost++;
			waitpid(pid, &status, 0);
		}
		close(go[0]);
		close(go[1]);
	}
	if (lost != 0)
		printf("kinship: %d zombies not found\n", lost);
	CHECK(lost == 0);
	close(kq);
}

/*
 * Processes that each fork the next and exit: a SIGKILL to their group ends
 * the row. A fork that the signal stops may hold its process for half a second
 * more (fork1()'s pause()).
 */
static void
group_kill(void)
{
	pid_t first;
	int i, left;

	CHECK(procctl(P_PID, 0, PROC_REAP_ACQUIRE, NULL) == 0);
	for (int round = 0; round < 100; round++) {
		if ((first = fork()) == 0) {
			setpgid(0, 0);
			for (;;) {
				if (fork() > 0)
					_exit(0);
			}
		}
		if (first == -1)
			err(1, "fork");
		setpgid(first, first);
		nanosleep(&tick, NULL);
		CHECK(kill(-first, SIGKILL) == 0);
		left = 1;
		for (i = 0; i < 3000 && left; i++) {
			while (waitpid(-1, NULL, WNOHANG) > 0)
				;
			left = kill(-first, 0) == 0;
			if (left)
				nanosleep(&tick, NULL);
		}
		CHECK(!left);
		if (left) {
			printf("kinship: round %d\n", round);
			while (kill(-first, SIGKILL) == 0) {
				while (waitpid(-1, NULL, WNOHANG) > 0)
					;
			}
			break;
		}
	}
	CHECK(procctl(P_PID, 0, PROC_REAP_RELEASE, NULL) == 0);
}

static void
newest_first(void)
{
	pid_t old, new, stopped;
	int status;

	old = zombie();
	new = zombie();
	stopped = sleeper();
	kill(stopped, SIGSTOP);
	CHECK(waitid(P_PID, stopped, &(siginfo_t){ 0 },
	    WSTOPPED | WNOWAIT) == 0);
	CHECK(waitpid(-1, &status, WUNTRACED) == stopped);
	CHECK(waitpid(-1, &status, 0) == new);
	CHECK(waitpid(-1, &status, 0) == old);
	kill(stopped, SIGKILL);
	CHECK(waitpid(-1, &status, 0) == stopped);
}

#define	NOBODY(call) do {						\
	errno = 0;							\
	CHECK((call) == -1 && errno == ESRCH);				\
} while (0)

static void
zombie_ids(void)
{
	pid_t pid = zombie();

	CHECK(getpgid(pid) == getpgrp());
	CHECK(getsid(pid) == getsid(0));
	NOBODY(setpgid(pid, pid));
	NOBODY(getpriority(PRIO_PROCESS, pid));
	NOBODY(ptrace(PT_ATTACH, pid, NULL, 0));
	CHECK(kill(pid, 0) == 0);
	CHECK(waitpid(pid, NULL, 0) == pid);
}

/* The only member of a group leaves it, stopped: its parent moves it. */
static void
moved(void)
{
	int status;
	pid_t pid;

	pid = sleeper();
	CHECK(setpgid(pid, pid) == 0);
	kill(pid, SIGSTOP);
	CHECK(waitpid(pid, &status, WUNTRACED) == pid && WIFSTOPPED(status));
	CHECK(setpgid(pid, getpgrp()) == 0);
	for (int i = 0; i < 2000; i++) {
		if (waitpid(pid, &status, WNOHANG) == pid) {
			CHECK(WIFSIGNALED(status) &&
			    WTERMSIG(status) == SIGHUP);
			return;
		}
		nanosleep(&tick, NULL);
	}
	CHECK(!"the stopped process was hung up");
	kill(pid, SIGKILL);
	waitpid(pid, &status, 0);
}

/*
 * A child that traces `pid`, waits for its end, writes to `out` once it
 * traces it and once the wait is over, and stays. It does not get one its
 * parent may not collect: an exiting process is traced no more.
 */
static pid_t
debugger(pid_t pid, int fd, int out)
{
	pid_t dbg;
	int status;
	char c = 0;

	if ((dbg = fork()) != 0)
		return (dbg);
	close(fd);
	if (ptrace(PT_ATTACH, pid, NULL, 0) != 0 ||
	    waitpid(pid, &status, 0) != pid || !WIFSTOPPED(status) ||
	    ptrace(PT_CONTINUE, pid, (caddr_t)1, 0) != 0)
		_exit(1);
	(void)write(out, &c, 1);
	/* The debugger sees the signal first. */
	while (waitpid(pid, &status, 0) == pid && WIFSTOPPED(status)) {
		if (ptrace(PT_CONTINUE, pid, (caddr_t)1, WSTOPSIG(status)) != 0)
			_exit(2);
	}
	if (!WIFSIGNALED(status) && errno != ECHILD)
		_exit(3);
	(void)write(out, &c, 1);
	for (;;)
		pause();
}

static bool
report(pid_t pid, struct kinfo_proc *kp)
{
	int mib[4] = { CTL_KERN, KERN_PROC, KERN_PROC_PID, pid };
	size_t len = sizeof(*kp);

	return (sysctl(mib, 4, kp, &len, NULL, 0) == 0 && len != 0);
}

static pid_t
parent_of(pid_t pid)
{
	struct kinfo_proc kp;

	return (report(pid, &kp) ? kp.ki_ppid : -1);
}

/* What ps shows of a job, and of a routing table. */
static void
reported(void)
{
	struct kinfo_proc kp;
	int fibs = 2, status;
	pid_t in, job, shell;

	if ((shell = fork()) == 0) {
		failures = 0;
		setsid();
		job = sleeper();
		CHECK(setpgid(job, job) == 0);
		CHECK(report(getpid(), &kp) && kp.ki_jobc == 0);
		CHECK(report(job, &kp) && kp.ki_jobc == 1);
		in = sleeper();
		CHECK(setpgid(in, job) == 0);
		CHECK(report(job, &kp) && kp.ki_jobc == 2);
		CHECK(report(in, &kp) && kp.ki_jobc == 2);
		CHECK(kp.ki_fibnum == 0);
		CHECK(sysctlbyname("net.fibs", NULL, NULL, &fibs,
		    sizeof(fibs)) == 0);
		CHECK(setfib(1) == 0);
		CHECK(report(getpid(), &kp) && kp.ki_fibnum == 1);
		kill(-job, SIGKILL);
		waitpid(in, NULL, 0);
		CHECK(report(job, &kp) && kp.ki_jobc == 0);
		waitpid(job, NULL, 0);
		_exit(failures != 0);
	}
	CHECK(waitpid(shell, &status, 0) == shell && status == 0);
}

static void
described(int flags)
{
	int fd, news[2], status;
	pid_t dbg, pid;
	char c;

	if (pipe(news) != 0)
		err(1, "pipe");
	if ((pid = pdfork(&fd, PD_CLOEXEC | flags)) == 0) {
		for (;;)
			pause();
	}
	if (pid == -1)
		err(1, "pdfork");
	dbg = debugger(pid, fd, news[1]);
	/* So that the reads end if it does. */
	close(news[1]);
	CHECK(read(news[0], &c, 1) == 1);
	errno = 0;
	if (flags & PD_NOWAITPID)
		CHECK(waitpid(pid, &status, WNOHANG) == -1 && errno == ECHILD);
	else
		CHECK(waitpid(pid, &status, WNOHANG) == 0);
	kill(pid, SIGKILL);
	CHECK(read(news[0], &c, 1) == 1);
	/* The descriptor holds it still, and it is the parent's child. */
	CHECK(parent_of(pid) == getpid());
	if (!(flags & PD_NOWAITPID)) {
		errno = 0;
		CHECK(waitpid(pid, &status, WNOHANG) == -1 && errno == ECHILD);
		close(fd);
		CHECK(waitpid(pid, &status, WNOHANG) == pid &&
		    WIFSIGNALED(status));
	}
	kill(dbg, SIGKILL);
	CHECK(waitpid(dbg, &status, 0) == dbg);
	if (!WIFSIGNALED(status))
		printf("kinship: debugger: %#x\n", status);
	CHECK(WIFSIGNALED(status));
	if (flags & PD_NOWAITPID)
		close(fd);
	close(news[0]);
}

#define	RUN(f) do {							\
	printf("kinship: %s\n", #f);					\
	f;								\
} while (0)

int
main(void)
{
	int status;
	pid_t pid;

	setvbuf(stdout, NULL, _IONBF, 0);
	/* Not as init, which it may be. */
	if ((pid = fork()) != 0) {
		if (waitpid(pid, &status, 0) != pid || status != 0) {
			printf("kinship: FAIL: %#x\n", status);
			return (1);
		}
		printf("kinship: ok\n");
		return (0);
	}
	alarm(120);
	RUN(note_exit());
	RUN(group_kill());
	RUN(newest_first());
	RUN(zombie_ids());
	RUN(moved());
	RUN(reported());
	RUN(described(0));
	RUN(described(PD_NOWAITPID));
	return (failures != 0);
}
