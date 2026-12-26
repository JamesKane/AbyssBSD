/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Links with: -lthr
 *
 * jobnews: checks what a parent hears of a child's stops and continues,
 * as FreeBSD's kern_sig.c and kern_exit.c have it: a stop once every
 * thread has stopped, one waiting for its vfork child included; a
 * continue only of a stop that was complete; neither the continue nor
 * its SIGCHLD once another stop signal was sent; and nothing of the
 * continue that SIGKILL makes.
 *
 * Exits 0 when every check holds; prints each one that fails.
 */

#include <sys/param.h>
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

static void
until_stopping(pid_t pid)
{
	int running;

	while ((look(pid, &running) & P_STOPPED_SIG) == 0)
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

/* A stop is reported once every thread has stopped. */
static void
last_thread(void)
{
	pid_t pid = busy();
	int running, st;

	CHECK(kill(pid, SIGTSTP) == 0);
	until_stopping(pid);
	st = news(pid, WUNTRACED | WNOWAIT);
	(void)look(pid, &running);
	CHECK(running == 1 && st == -1);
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
	pid_t pid = busy();
	int n, running;

	CHECK(kill(pid, SIGTSTP) == 0);
	until_stopping(pid);
	n = atomic_load(&shared->reads);
	(void)look(pid, &running);
	CHECK(running == 1);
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

#define	RUN(f) do {							\
	printf("jobnews: %s\n", #f);					\
	f;								\
} while (0)

int
main(void)
{

	setvbuf(stdout, NULL, _IONBF, 0);
	shared = mmap(NULL, PAGE_SIZE, PROT_READ | PROT_WRITE,
	    MAP_ANON | MAP_SHARED, -1, 0);
	if (shared == MAP_FAILED)
		return (1);
	alarm(120);
	/* Ignored, it would not wait. */
	mask(SIG_BLOCK, SIGCHLD);
	signal(SIGCHLD, on_signal);
	RUN(withdrawn());
	RUN(killed());
	RUN(last_thread());
	RUN(in_progress());
	RUN(vforking());
	if (failures != 0) {
		printf("jobnews: %d failed\n", failures);
		return (1);
	}
	printf("jobnews: ok\n");
	return (0);
}
