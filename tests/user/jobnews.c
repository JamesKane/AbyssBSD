/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Links with: -lthr
 *
 * jobnews: checks what a parent hears of a child's stops and continues,
 * as FreeBSD's kern_sig.c and kern_exit.c have it: a stop once every
 * thread has stopped, one waiting for its vfork child included, and at
 * once if they are asleep, whose sleeps go on afterwards; a
 * continue only of a stop that was complete; neither the continue nor
 * its SIGCHLD once another stop signal was sent; and nothing of the
 * continue that SIGKILL makes. A vfork child does not stop before its
 * parent runs again. And what orphans a process group
 * (kern_proc.c): not its making, so the terminal's stop signal stops the
 * leader of a new session; but its only member with a parent outside
 * leaving it, for another group too. Stopped members are then hung up.
 *
 * Exits 0 when every check holds; prints each one that fails.
 */

#include <sys/param.h>
#include <sys/filio.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/sysctl.h>
#include <sys/uio.h>
#include <sys/user.h>
#include <sys/wait.h>

#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

static int failures;

#define	CHECK(cond) do {						\
	if (!(cond)) {							\
		printf("jobnews: line %d: %s\n", __LINE__, #cond);	\
		failures++;						\
	}								\
} while (0)

static void
on_signal(int sig)
{
	(void)sig;
}

/* Shared with the children. */
static struct {
	atomic_int go;
	atomic_int reads;
	atomic_int pid;
} *shared;

static const struct timespec tick = { 0, 1000000 };

static void
mask(int how, int sig)
{
	sigset_t set;

	sigemptyset(&set);
	sigaddset(&set, sig);
	sigprocmask(how, &set, NULL);
}

/* The SIGCHLD that waits: its code, or 0. */
static int
sigchld(void)
{
	static const struct timespec none;
	sigset_t set;
	siginfo_t si;

	sigemptyset(&set);
	sigaddset(&set, SIGCHLD);
	return (sigtimedwait(&set, &si, &none) == SIGCHLD ? si.si_code : 0);
}

/* The process's flags; how many of its threads run in `running`. */
static long
look(pid_t pid, int *running)
{
	struct kinfo_proc kp[8];
	size_t len = sizeof(kp);
	int mib[] = { CTL_KERN, KERN_PROC, KERN_PROC_PID | KERN_PROC_INC_THREAD,
	    pid };
	size_t i;

	*running = 0;
	if (sysctl(mib, 4, kp, &len, NULL, 0) != 0 || len == 0)
		return (-1);
	for (i = 0; i < len / sizeof(kp[0]); i++)
		*running += kp[i].ki_stat == SRUN;
	return (kp[0].ki_flag);
}

/* Until it is stopping, and all but its reading thread have stopped. */
static void
until_stopping(pid_t pid)
{
	int running;

	while ((look(pid, &running) & P_STOPPED_SIG) == 0 || running > 1)
		nanosleep(&tick, NULL);
}

/* Status of `pid` if a wait with `options` has news of it, or -1. */
static int
news(pid_t pid, int options)
{
	int st;

	return (waitpid(pid, &st, options | WNOHANG) == pid ? st : -1);
}

static void
end(pid_t pid)
{
	int st;

	kill(pid, SIGKILL);
	CHECK(waitpid(pid, &st, 0) == pid && WIFSIGNALED(st));
	while (sigchld() != 0)
		;
}

static pid_t
sleeper(void)
{
	pid_t pid;

	atomic_store(&shared->go, 0);
	pid = fork();
	if (pid == 0) {
		mask(SIG_BLOCK, SIGTSTP);
		atomic_store(&shared->go, 1);
		for (;;)
			pause();
	}
	while (atomic_load(&shared->go) == 0)
		nanosleep(&tick, NULL);
	return (pid);
}

/* Copies zeros for some seconds in all, with no way to stop it midway. */
static void *
reader(void *arg)
{
	static char buf[1 << 20];
	struct iovec iov[1024];
	int fd, i;

	(void)arg;
	mask(SIG_BLOCK, SIGTSTP);
	fd = open("/dev/zero", O_RDONLY);
	for (i = 0; i < 1024; i++) {
		iov[i].iov_base = buf;
		iov[i].iov_len = sizeof(buf);
	}
	atomic_store(&shared->go, 1);
	for (;;) {
		readv(fd, iov, 1024);
		atomic_fetch_add(&shared->reads, 1);
	}
	return (NULL);
}

/* A child with one thread asleep and one in a long read. */
static pid_t
busy(void)
{
	pthread_t t;
	pid_t pid;
	int n;

	atomic_store(&shared->go, 0);
	pid = fork();
	if (pid == 0) {
		setpgid(0, 0);
		if (pthread_create(&t, NULL, reader, NULL) != 0)
			_exit(1);
		for (;;)
			pause();
	}
	while (atomic_load(&shared->go) == 0)
		nanosleep(&tick, NULL);
	/* A read has just begun. */
	n = atomic_load(&shared->reads);
	while (atomic_load(&shared->reads) == n)
		;
	return (pid);
}

/* One of those being stopped, its read not over. */
static pid_t
stopping(void)
{
	pid_t pid;
	int running;

	for (int i = 0; i < 20; i++) {
		pid = busy();
		CHECK(kill(pid, SIGTSTP) == 0);
		until_stopping(pid);
		(void)look(pid, &running);
		if (running == 1)
			return (pid);
		/* The read ended first. */
		end(pid);
	}
	CHECK(!"a read that outlasts the stop signal");
	exit(1);
}

/* A stop is reported once every thread has stopped. */
static void
last_thread(void)
{
	pid_t pid = stopping();
	int running, st;

	CHECK(news(pid, WUNTRACED | WNOWAIT) == -1);
	CHECK(waitpid(pid, &st, WUNTRACED) == pid && WIFSTOPPED(st) &&
	    WSTOPSIG(st) == SIGTSTP);
	CHECK((look(pid, &running) & P_STOPPED_SIG) != 0 && running == 0);
	CHECK(sigchld() == 0);
	end(pid);
}

/* One continued before that is no news at all. */
static void
in_progress(void)
{
	pid_t pid = stopping();
	int n;

	n = atomic_load(&shared->reads);
	CHECK(kill(pid, SIGCONT) == 0);
	CHECK(news(pid, WCONTINUED | WUNTRACED) == -1);
	CHECK(sigchld() == 0);
	while (atomic_load(&shared->reads) < n + 2)
		nanosleep(&tick, NULL);
	CHECK(news(pid, WCONTINUED | WUNTRACED) == -1);
	CHECK(sigchld() == 0);
	end(pid);
}

/* A stop signal takes back an unheard continue, blocked or not. */
static void
withdrawn(void)
{
	pid_t pid = sleeper();
	int st;

	CHECK(kill(pid, SIGSTOP) == 0);
	CHECK(waitpid(pid, &st, WUNTRACED) == pid && WIFSTOPPED(st));
	CHECK(kill(pid, SIGCONT) == 0);
	CHECK(news(pid, WCONTINUED | WNOWAIT) != -1);
	CHECK(kill(pid, SIGTSTP) == 0);
	CHECK(news(pid, WCONTINUED) == -1);
	CHECK(sigchld() == 0);

	/* One the parent waits for is heard. */
	CHECK(kill(pid, SIGSTOP) == 0);
	CHECK(waitpid(pid, &st, WUNTRACED) == pid && WIFSTOPPED(st));
	CHECK(kill(pid, SIGCONT) == 0);
	CHECK(sigchld() == CLD_CONTINUED);
	st = news(pid, WCONTINUED);
	CHECK(st != -1 && WIFCONTINUED(st));
	end(pid);
}

/* The end of a stopped process is not a continue first. */
static void
killed(void)
{
	pid_t pid = sleeper();
	siginfo_t si;
	sigset_t set;
	int st;

	CHECK(kill(pid, SIGSTOP) == 0);
	CHECK(waitpid(pid, &st, WUNTRACED) == pid && WIFSTOPPED(st));
	CHECK(kill(pid, SIGKILL) == 0);
	sigemptyset(&set);
	sigaddset(&set, SIGCHLD);
	CHECK(sigwaitinfo(&set, &si) == SIGCHLD && si.si_code == CLD_KILLED);
	CHECK(waitpid(pid, &st, 0) == pid && WIFSIGNALED(st));
}

static void *
vforker(void *arg)
{
	pid_t pid;

	(void)arg;
	mask(SIG_BLOCK, SIGTSTP);
	pid = vfork();
	if (pid == 0) {
		atomic_store(&shared->go, 1);
		while (atomic_load(&shared->go) == 1)
			nanosleep(&tick, NULL);
		_exit(0);
	}
	waitpid(pid, NULL, 0);
	atomic_store(&shared->go, 3);
	return (NULL);
}

/* A thread waiting for its vfork child stops with the others. */
static void
vforking(void)
{
	pthread_t t;
	pid_t pid;
	int st;

	atomic_store(&shared->go, 0);
	pid = fork();
	if (pid == 0) {
		setpgid(0, 0);
		if (pthread_create(&t, NULL, vforker, NULL) != 0)
			_exit(1);
		for (;;)
			pause();
	}
	while (atomic_load(&shared->go) == 0)
		nanosleep(&tick, NULL);
	CHECK(kill(pid, SIGTSTP) == 0);
	CHECK(waitpid(pid, &st, WUNTRACED) == pid && WIFSTOPPED(st));
	CHECK(atomic_load(&shared->go) == 1);
	CHECK(kill(pid, SIGCONT) == 0);
	CHECK(news(pid, WCONTINUED) != -1);
	atomic_store(&shared->go, 2);
	while (atomic_load(&shared->go) != 3)
		nanosleep(&tick, NULL);
	end(pid);
}

/* The leader of a new session stops as any process does. */
static void
new_session(void)
{
	pid_t pid;
	int status = 0;

	shared->go = 0;
	if ((pid = fork()) == 0) {
		if (setsid() != getpid())
			_exit(1);
		shared->go = 1;
		for (;;)
			nanosleep(&tick, NULL);
	}
	while (shared->go == 0)
		nanosleep(&tick, NULL);
	CHECK(kill(pid, SIGTSTP) == 0);
	for (int i = 0; i < 1000 && status == 0; i++) {
		CHECK(waitpid(pid, &status, WUNTRACED | WNOHANG) != -1);
		nanosleep(&tick, NULL);
	}
	CHECK(WIFSTOPPED(status) && WSTOPSIG(status) == SIGTSTP);
	end(pid);
}

/* Until its one thread is asleep in a sleep a signal ends. */
static void
until_asleep(pid_t pid)
{
	struct kinfo_proc kp;
	size_t len;
	int mib[] = { CTL_KERN, KERN_PROC, KERN_PROC_PID, pid };

	for (;;) {
		len = sizeof(kp);
		if (sysctl(mib, 4, &kp, &len, NULL, 0) == 0 && len != 0 &&
		    kp.ki_stat == SSLEEP && (kp.ki_tdflags & TDF_SINTR) != 0)
			return;
		nanosleep(&tick, NULL);
	}
}

/*
 * A process asleep is stopped when kill() returns, and its parent has been
 * told, so a continue right after it is one.
 */
static void
at_once(void)
{
	pid_t pid = sleeper();
	int st;

	until_asleep(pid);
	for (int i = 0; i < 100 && failures == 0; i++) {
		CHECK(kill(pid, SIGSTOP) == 0);
		CHECK(sigchld() == CLD_STOPPED);
		st = news(pid, WUNTRACED | WNOWAIT);
		CHECK(st != -1 && WIFSTOPPED(st) && WSTOPSIG(st) == SIGSTOP);
		CHECK(kill(pid, SIGCONT) == 0);
		CHECK(sigchld() == CLD_CONTINUED);
		CHECK(news(pid, WUNTRACED) == -1);
		st = news(pid, WCONTINUED);
		CHECK(st != -1 && WIFCONTINUED(st));
	}
	end(pid);
}

/* What ends the sleep of a stopped process has no effect before it goes on. */
static void
woken_stopped(void)
{
	pid_t pid;
	int fds[2], n;
	char c;

	CHECK(pipe(fds) == 0);
	atomic_store(&shared->go, 0);
	if ((pid = fork()) == 0) {
		if (read(fds[0], &c, 1) == 1)
			atomic_store(&shared->go, 1);
		for (;;)
			pause();
	}
	until_asleep(pid);
	/* It sleeps on after a stop. */
	CHECK(kill(pid, SIGSTOP) == 0);
	CHECK(kill(pid, SIGCONT) == 0);
	until_asleep(pid);
	CHECK(kill(pid, SIGSTOP) == 0);
	CHECK(write(fds[1], "x", 1) == 1);
	for (int i = 0; i < 20; i++)
		nanosleep(&tick, NULL);
	CHECK(ioctl(fds[0], FIONREAD, &n) == 0 && n == 1);
	CHECK(atomic_load(&shared->go) == 0);
	CHECK(kill(pid, SIGCONT) == 0);
	while (atomic_load(&shared->go) == 0)
		nanosleep(&tick, NULL);
	end(pid);
	close(fds[0]);
	close(fds[1]);
}

static void
on_usr1(int sig)
{
	(void)sig;
	atomic_store(&shared->go, 1);
}

/* A signal to handle ends the sleep once the process goes on. */
static void
signalled_stopped(void)
{
	pid_t pid;

	atomic_store(&shared->go, 0);
	if ((pid = fork()) == 0) {
		struct sigaction sa = { .sa_handler = on_usr1 };

		sigaction(SIGUSR1, &sa, NULL);
		if (pause() == -1 && errno == EINTR &&
		    atomic_load(&shared->go) == 1)
			atomic_store(&shared->go, 2);
		for (;;)
			pause();
	}
	until_asleep(pid);
	CHECK(kill(pid, SIGSTOP) == 0);
	CHECK(kill(pid, SIGUSR1) == 0);
	for (int i = 0; i < 20; i++)
		nanosleep(&tick, NULL);
	CHECK(atomic_load(&shared->go) == 0);
	CHECK(kill(pid, SIGCONT) == 0);
	while (atomic_load(&shared->go) != 2)
		nanosleep(&tick, NULL);
	end(pid);
}

/* A vfork child stops once it no longer borrows its parent's memory. */
static void
vfork_child(void)
{
	int mib[] = { CTL_KERN, KERN_PROC, KERN_PROC_PATHNAME, -1 };
	char self[MAXPATHLEN];
	size_t len = sizeof(self);
	pid_t pid, child;
	int running;

	CHECK(sysctl(mib, 4, self, &len, NULL, 0) == 0);

	atomic_store(&shared->go, 0);
	if ((pid = fork()) == 0) {
		if (vfork() == 0) {
			atomic_store(&shared->pid, getpid());
			atomic_store(&shared->go, 1);
			while (atomic_load(&shared->go) == 1)
				nanosleep(&tick, NULL);
			execl(self, self, "wait", NULL);
			atomic_store(&shared->go, 3);
			_exit(1);
		}
		for (;;)
			pause();
	}
	while (atomic_load(&shared->go) == 0)
		nanosleep(&tick, NULL);
	child = atomic_load(&shared->pid);
	CHECK(kill(child, SIGSTOP) == 0);
	for (int i = 0; i < 20; i++)
		nanosleep(&tick, NULL);
	CHECK((look(child, &running) & P_STOPPED_SIG) == 0);
	atomic_store(&shared->go, 2);
	for (int i = 0; i < 5000 &&
	    (look(child, &running) & P_STOPPED_SIG) == 0; i++)
		nanosleep(&tick, NULL);
	CHECK((look(child, &running) & P_STOPPED_SIG) != 0);
	CHECK(atomic_load(&shared->go) == 2);
	CHECK(kill(child, SIGKILL) == 0);
	end(pid);
}

static volatile sig_atomic_t hangups;

static void
on_hangup(int sig)
{
	(void)sig;
	hangups++;
}

/*
 * A leader leaves its group, with a stopped child in it. It is hung up with
 * the child, as it is moved only after (doenterpgrp).
 */
static void
left_behind(void)
{
	pid_t leader, pid;
	int status;

	if ((leader = fork()) == 0) {
		alarm(20);
		if (setpgid(0, 0) != 0)
			_exit(1);
		if ((pid = fork()) == 0) {
			for (;;)
				nanosleep(&tick, NULL);
		}
		/* The child, forked before, has the default. */
		signal(SIGHUP, on_hangup);
		if (kill(pid, SIGSTOP) != 0 ||
		    waitpid(pid, &status, WUNTRACED) != pid ||
		    !WIFSTOPPED(status))
			_exit(2);
		if (setpgid(0, getpgid(getppid())) != 0)
			_exit(3);
		if (hangups != 1)
			_exit(6);
		for (int i = 0; i < 1000; i++) {
			if (waitpid(pid, &status, WNOHANG) == pid)
				_exit(WIFSIGNALED(status) &&
				    WTERMSIG(status) == SIGHUP ? 0 : 4);
			nanosleep(&tick, NULL);
		}
		kill(pid, SIGKILL);
		_exit(5);
	}
	CHECK(waitpid(leader, &status, 0) == leader);
	if (status != 0)
		printf("jobnews: left_behind: %#x\n", status);
	CHECK(status == 0);
}

#define	RUN(f) do {							\
	printf("jobnews: %s\n", #f);					\
	f;								\
} while (0)

int
main(int argc, char *argv[] __unused)
{

	if (argc > 1) {
		alarm(60);
		for (;;)
			pause();
	}
	setvbuf(stdout, NULL, _IONBF, 0);
	shared = mmap(NULL, PAGE_SIZE, PROT_READ | PROT_WRITE,
	    MAP_ANON | MAP_SHARED, -1, 0);
	if (shared == MAP_FAILED)
		return (1);
	alarm(120);
	/* Ignored, it would not wait. */
	mask(SIG_BLOCK, SIGCHLD);
	signal(SIGCHLD, on_signal);
	RUN(at_once());
	RUN(woken_stopped());
	RUN(signalled_stopped());
	RUN(vfork_child());
	RUN(withdrawn());
	RUN(killed());
	RUN(last_thread());
	RUN(in_progress());
	RUN(vforking());
	RUN(new_session());
	RUN(left_behind());
	if (failures != 0) {
		printf("jobnews: %d failed\n", failures);
		return (1);
	}
	printf("jobnews: ok\n");
	return (0);
}
