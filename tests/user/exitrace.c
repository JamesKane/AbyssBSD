/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * exitrace: checks waits whose event comes just as they begin, many times
 * over. pdwait(2) for a child that is exiting; NOTE_REAP (`pwait -r`) for a
 * process being reaped, which is reported or fails with ESRCH; and open(2)
 * of a FIFO whose other side opens it and sends a signal at once: the open
 * succeeded before the signal came, so it does not fail with EINTR. A child
 * whose SIGCHLD came is found with WNOHANG, by the signal's handler and by a
 * wait as sh(1) does it: nothing would tell of it again. And a process waited
 * for is gone at once: no signal reaches it, and neither its
 * pid nor the list of processes shows it.
 *
 * Runs on FreeBSD too. Exits 0 on success; prints what failed otherwise.
 */

#include <sys/param.h>
#include <sys/cpuset.h>
#include <sys/event.h>
#include <sys/procdesc.h>
#include <sys/stat.h>
#include <sys/sysctl.h>
#include <sys/user.h>
#include <sys/wait.h>

#include <err.h>
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define ROUNDS 2000
/* Seconds a wait may take before it counts as lost. */
#define LOST 10

static const char *doing;
static volatile sig_atomic_t round_now;

static void
lost(int sig __unused)
{
	char buf[96];
	int n = snprintf(buf, sizeof(buf),
	    "exitrace: FAIL: %s never ended, round %d\n", doing, (int)round_now);

	(void)write(STDOUT_FILENO, buf, (size_t)n);
	_exit(1);
}

static void
pdwaits(void)
{
	int fd, status;
	pid_t pid;

	doing = "pdwait";
	for (int i = 0; i < ROUNDS; i++) {
		round_now = i;
		if ((pid = pdfork(&fd, PD_CLOEXEC)) == -1)
			err(1, "pdfork");
		if (pid == 0)
			_exit(7);
		alarm(LOST);
		if (pdwait(fd, &status, WEXITED, NULL, NULL) != 0)
			err(1, "pdwait");
		alarm(0);
		if (!WIFEXITED(status) || WEXITSTATUS(status) != 7)
			errx(1, "pdwait: status %#x", status);
		close(fd);
	}
}

static volatile pid_t expected, collected;

static void
collect(int sig __unused)
{
	int status;

	collected = waitpid(expected, &status, WNOHANG);
}

/*
 * SIGCHLD goes with the zombie: its handler finds the child. On one CPU, with
 * the parent asleep, the signal lets the parent run before the child goes on.
 */
static void
handler_waits(void)
{
	sigset_t chld, old;
	cpuset_t cpus, one;
	pid_t pid;

	doing = "SIGCHLD";
	if (cpuset_getaffinity(CPU_LEVEL_WHICH, CPU_WHICH_PID, -1,
	    sizeof(cpus), &cpus) != 0)
		err(1, "cpuset_getaffinity");
	CPU_ZERO(&one);
	CPU_SET(CPU_FFS(&cpus) - 1, &one);
	if (cpuset_setaffinity(CPU_LEVEL_WHICH, CPU_WHICH_PID, -1,
	    sizeof(one), &one) != 0)
		err(1, "cpuset_setaffinity");
	signal(SIGCHLD, collect);
	sigemptyset(&chld);
	sigaddset(&chld, SIGCHLD);
	for (int i = 0; i < ROUNDS; i++) {
		round_now = i;
		collected = -2;
		sigprocmask(SIG_BLOCK, &chld, &old);
		if ((pid = fork()) == -1)
			err(1, "fork");
		if (pid == 0)
			_exit(0);
		expected = pid;
		alarm(LOST);
		while (collected == -2)
			sigsuspend(&old);
		alarm(0);
		sigprocmask(SIG_SETMASK, &old, NULL);
		if (collected != pid)
			errx(1, "SIGCHLD's handler found %d, not child %d, "
			    "round %d", (int)collected, (int)pid, i);
	}
	signal(SIGCHLD, SIG_DFL);
	if (cpuset_setaffinity(CPU_LEVEL_WHICH, CPU_WHICH_PID, -1,
	    sizeof(cpus), &cpus) != 0)
		err(1, "cpuset_setaffinity");
}

/* Watches each pid it is sent until the process is reaped. */
static void
watcher(int in, int out)
{
	struct timespec limit = { LOST, 0 };
	struct kevent kev;
	int kq, n;
	pid_t pid;
	char ok;

	if ((kq = kqueue()) == -1)
		err(1, "kqueue");
	while (read(in, &pid, sizeof(pid)) == (ssize_t)sizeof(pid)) {
		EV_SET(&kev, pid, EVFILT_PROC, EV_ADD, NOTE_REAP, 0, NULL);
		ok = 1;
		if (kevent(kq, &kev, 1, NULL, 0, NULL) == -1) {
			if (errno != ESRCH)
				err(1, "kevent");
		} else {
			do {
				n = kevent(kq, NULL, 0, &kev, 1, &limit);
			} while (n == 1 && (kev.fflags & NOTE_REAP) == 0);
			if (n != 1)
				ok = 0;
		}
		if (write(out, &ok, 1) != 1)
			err(1, "write");
	}
	_exit(0);
}

static void
reaps(void)
{
	int to[2], from[2], status;
	pid_t pid, w;
	char ok;

	doing = "NOTE_REAP";
	if (pipe(to) == -1 || pipe(from) == -1)
		err(1, "pipe");
	if ((w = fork()) == -1)
		err(1, "fork");
	if (w == 0) {
		close(to[1]);
		close(from[0]);
		watcher(to[0], from[1]);
	}
	close(to[0]);
	close(from[1]);
	for (int i = 0; i < ROUNDS; i++) {
		round_now = i;
		if ((pid = fork()) == -1)
			err(1, "fork");
		if (pid == 0)
			_exit(0);
		if (write(to[1], &pid, sizeof(pid)) != (ssize_t)sizeof(pid))
			err(1, "write");
		/* Moves the reap over the time the watch takes to be set. */
		for (volatile int spin = (i % 64) * 200; spin > 0; spin--)
			;
		if (waitpid(pid, &status, 0) != pid)
			err(1, "waitpid");
		if (read(from[0], &ok, 1) != 1)
			errx(1, "the watcher is gone");
		if (!ok) {
			printf("exitrace: FAIL: NOTE_REAP never came, round %d\n", i);
			exit(1);
		}
	}
	close(to[1]);
	waitpid(w, &status, 0);
}

static void
caught(int sig __unused)
{
}

static void
fifos(void)
{
	struct sigaction sa;
	char path[] = "/tmp/exitrace.XXXXXX", fifo[64];
	int fd, status;
	pid_t parent = getpid(), pid;

	doing = "open of a FIFO";
	memset(&sa, 0, sizeof(sa));
	sa.sa_handler = caught;
	sigaction(SIGUSR1, &sa, NULL);
	if (mkdtemp(path) == NULL)
		err(1, "mkdtemp");
	snprintf(fifo, sizeof(fifo), "%s/fifo", path);
	if (mkfifo(fifo, 0600) == -1)
		err(1, "mkfifo");
	for (int i = 0; i < ROUNDS; i++) {
		round_now = i;
		if ((pid = fork()) == -1)
			err(1, "fork");
		if (pid == 0) {
			if ((fd = open(fifo, O_WRONLY)) == -1)
				err(1, "open for writing");
			kill(parent, SIGUSR1);
			_exit(0);
		}
		alarm(LOST);
		if ((fd = open(fifo, O_RDONLY)) == -1) {
			printf("exitrace: FAIL: open for reading: %s, round %d\n",
			    strerror(errno), i);
			kill(pid, SIGKILL);
			unlink(fifo);
			rmdir(path);
			exit(1);
		}
		while (waitpid(pid, &status, 0) == -1 && errno == EINTR)
			;
		alarm(0);
		close(fd);
	}
	unlink(fifo);
	rmdir(path);
}

/*
 * Waits for each of two children at a time as sh(1) does: with SIGCHLD
 * blocked, WNOHANG, then sigsuspend.
 */
static void
signalled(void)
{
	struct sigaction sa;
	sigset_t all, old;
	pid_t pid;
	int left, status;

	doing = "sigsuspend for SIGCHLD";
	memset(&sa, 0, sizeof(sa));
	sa.sa_handler = caught;
	sigaction(SIGCHLD, &sa, NULL);
	sigfillset(&all);
	sigdelset(&all, SIGALRM);
	for (int i = 0; i < ROUNDS * 2; i++) {
		round_now = i;
		sigprocmask(SIG_BLOCK, &all, &old);
		for (left = 0; left < 2; left++) {
			if ((pid = fork()) == -1)
				err(1, "fork");
			if (pid == 0)
				_exit(0);
		}
		alarm(LOST);
		while (left > 0) {
			if ((pid = waitpid(-1, &status, WNOHANG)) == -1)
				err(1, "waitpid");
			if (pid > 0)
				left--;
			else
				sigsuspend(&old);
		}
		alarm(0);
		sigprocmask(SIG_SETMASK, &old, NULL);
	}
	signal(SIGCHLD, SIG_DFL);
}

static void
gone(void)
{
	static struct kinfo_proc kp[4096];
	int mib[4] = { CTL_KERN, KERN_PROC, KERN_PROC_PROC, 0 };
	size_t len;
	pid_t pid;

	for (int i = 0; i < ROUNDS; i++) {
		if ((pid = fork()) == -1)
			err(1, "fork");
		if (pid == 0)
			_exit(0);
		if (waitpid(pid, NULL, 0) != pid)
			err(1, "waitpid");
		if (i % 2 == 0) {
			if (kill(pid, 0) == 0 || errno != ESRCH) {
				printf("exitrace: FAIL: kill found a reaped process, round %d\n", i);
				exit(1);
			}
			continue;
		}
		len = sizeof(kp);
		if (sysctl(mib, 3, kp, &len, NULL, 0) != 0)
			err(1, "kern.proc.proc");
		for (size_t n = 0; n < len / sizeof(kp[0]); n++)
			if (kp[n].ki_pid == pid) {
				printf("exitrace: FAIL: a reaped process is listed, round %d\n", i);
				exit(1);
			}
	}
}

int
main(int argc, char *argv[])
{
	const char *only = argc > 1 ? argv[1] : NULL;

	signal(SIGALRM, lost);
	setvbuf(stdout, NULL, _IONBF, 0);
	if (only == NULL || strcmp(only, "pdwait") == 0)
		pdwaits();
	if (only == NULL || strcmp(only, "handler") == 0)
		handler_waits();
	if (only == NULL || strcmp(only, "reap") == 0)
		reaps();
	if (only == NULL || strcmp(only, "fifo") == 0)
		fifos();
	if (only == NULL || strcmp(only, "signal") == 0)
		signalled();
	if (only == NULL || strcmp(only, "gone") == 0)
		gone();
	printf("exitrace: ok\n");
	return (0);
}
