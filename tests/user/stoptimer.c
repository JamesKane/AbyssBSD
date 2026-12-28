/* SPDX-License-Identifier: BSD-2-Clause */
/*
 * Timers of a stopped process: setitimer(2), timer_create(2) and EVFILT_TIMER. What comes due is
 * told once and the rest counted; the timers themselves rest until the process continues, and are
 * in step afterwards.
 */

#include <sys/param.h>
#include <sys/event.h>
#include <sys/ptrace.h>
#include <sys/resource.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <sys/sysctl.h>
#include <sys/time.h>
#include <sys/wait.h>

#include <errno.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

/* The system calls themselves: librt is not everywhere the tests are linked. */
#define timer_create(c, e, t)		syscall(SYS_ktimer_create, c, e, t)
#define timer_settime(t, f, n, o)	syscall(SYS_ktimer_settime, t, f, n, o)
#define timer_getoverrun(t)		syscall(SYS_ktimer_getoverrun, t)
#define timer_delete(t)			syscall(SYS_ktimer_delete, t)

static int failed;

static void
check(int ok, const char *what, long a, long b)
{
	if (ok)
		return;
	printf("stoptimer: %s: %ld, %ld\n", what, a, b);
	failed = 1;
}

static struct shared {
	volatile int n;
	volatile long at[256], extra[256];
} *sh;

static long
now_ms(void)
{
	struct timespec ts;

	clock_gettime(CLOCK_MONOTONIC, &ts);
	return (ts.tv_sec * 1000 + ts.tv_nsec / 1000000);
}

static long t0;

static void
note(long extra)
{
	int n = sh->n;

	if (n < 256) {
		sh->at[n] = now_ms() - t0;
		sh->extra[n] = extra;
		sh->n = n + 1;
	}
}

static void
on_alarm(int sig, siginfo_t *si, void *uc)
{
	(void)sig; (void)uc;
	note(si->si_code == SI_TIMER ? si->si_overrun : -1);
}

static void
handler(int sig)
{
	struct sigaction sa = { .sa_sigaction = on_alarm, .sa_flags = SA_SIGINFO };

	sigaction(sig, &sa, NULL);
}

static void
real_child(int ms)
{
	struct itimerval it = { { 0, ms * 1000 }, { 0, ms * 1000 } };

	handler(SIGALRM);
	setitimer(ITIMER_REAL, &it, NULL);
}

static void
posix_child(int ms)
{
	struct itimerspec it = { { 0, ms * 1000000 }, { 0, ms * 1000000 } };
	struct sigevent ev = { .sigev_notify = SIGEV_SIGNAL, .sigev_signo = SIGUSR1 };
	int t;

	handler(SIGUSR1);
	timer_create(CLOCK_MONOTONIC, &ev, &t);
	timer_settime(t, 0, &it, NULL);
}

/* A kqueue with the timer that the child gets a copy of, or -1. */
static int copied = -1;
/* Whether a debugger stops the child. */
static int debugger;

static void
kevent_child(int ms)
{
	struct kevent kev;
	int kq = copied;

	if (kq < 0) {
		kq = kqueue();
		EV_SET(&kev, 1, EVFILT_TIMER, EV_ADD, 0, ms, NULL);
		kevent(kq, &kev, 1, NULL, 0, NULL);
	}
	for (;;)
		if (kevent(kq, NULL, 0, &kev, 1, NULL) == 1)
			note(kev.data);
}

static void
until_ms(long at)
{
	long d;

	while ((d = t0 + at - now_ms()) > 0)
		usleep(d * 1000);
}

/*
 * What the child noted. Nothing while it was stopped; at once afterwards what came due, together;
 * then the timer as before. Every expiry is told or counted, but an alarm's, which are told once.
 */
static void
judge(const char *what, int ms, int from, int to, int end)
{
	int counts = strcmp(what, "setitimer") != 0, zero = strcmp(what, "timer_create") == 0;
	int bad = 0, first = -1;
	long total = 0, due = to / ms - from / ms;

	for (int i = 0; i < sh->n; i++) {
		total += sh->extra[i] + zero;
		bad |= sh->at[i] > from + ms / 4 && sh->at[i] < to - 5;
		if (first < 0 && sh->at[i] >= to - 5)
			first = i;
	}
	check(first >= 1, "alive before and after", first, sh->n);
	if (first < 0)
		return;
	check(!bad, "told while stopped", from, to);
	if (due > 0)
		check(sh->at[first] <= to + ms / 2, "told at once", sh->at[first], to);
	/* EVFILT_TIMER starts a new period, and forgets one, when it is more than one behind. */
	if (counts && due > 0)
		check(sh->extra[first] + zero == (zero || due == 1 ? due : due - 1),
		    "all that came due, together", sh->extra[first] + zero, due);
	if (counts) {
		check(total <= end / ms && total >= end / ms - 2, "none lost", total, end / ms);
	}
	check(sh->n - first >= (end - to) / ms, "goes on afterwards", sh->n - first, (end - to) / ms);
	if (failed) {
		printf("stoptimer: %s %d ms, stopped %d to %d:", what, ms, from, to);
		for (int i = 0; i < sh->n; i++)
			printf(" %ld(%ld)", sh->at[i], sh->extra[i]);
		printf("\n");
	}
}

/* A child with a timer of `ms`, stopped from `from` to `to`, ended at `end`. */
static void
run(const char *what, void (*child)(int), int ms, int from, int to, int end)
{
	pid_t pid;
	int st;

	memset(sh, 0, sizeof(*sh));
	t0 = now_ms();
	if ((pid = fork()) == 0) {
		child(ms);
		for (;;)
			pause();
	}
	until_ms(from);
	if (debugger)
		check(ptrace(PT_ATTACH, pid, NULL, 0) == 0, "PT_ATTACH", errno, 0);
	else
		kill(pid, SIGSTOP);
	waitpid(pid, &st, WUNTRACED);
	until_ms(to);
	if (debugger)
		check(ptrace(PT_DETACH, pid, (caddr_t)1, 0) == 0, "PT_DETACH", errno, 0);
	else
		kill(pid, SIGCONT);
	until_ms(end);
	kill(pid, SIGKILL);
	waitpid(pid, &st, 0);
	judge(what, ms, from, to, end);
}

/* The same with the timer of a kqueue copied by fork. */
static void
copy(void)
{
	struct kevent kev;

	copied = kqueuex(KQUEUE_CPONFORK);
	EV_SET(&kev, 1, EVFILT_TIMER, EV_ADD, 0, 200, NULL);
	check(copied >= 0 && kevent(copied, &kev, 1, NULL, 0, NULL) == 0, "kqueuex", errno, 0);
	run("kevent", kevent_child, 200, 250, 900, 1700);
	close(copied);
	copied = -1;
}

static void
overrun(void)
{
	struct itimerspec it = { { 0, 20000000 }, { 0, 20000000 } };
	struct sigevent ev = { .sigev_notify = SIGEV_SIGNAL, .sigev_signo = SIGUSR1 };
	siginfo_t si;
	sigset_t set;
	int t;

	sigemptyset(&set);
	sigaddset(&set, SIGUSR1);
	sigprocmask(SIG_BLOCK, &set, NULL);
	timer_create(CLOCK_MONOTONIC, &ev, &t);
	timer_settime(t, 0, &it, NULL);
	usleep(310000);
	for (int i = 0; i < 2; i++) {
		int n;

		sigwaitinfo(&set, &si);
		n = timer_getoverrun(t);
		check(si.si_code == SI_TIMER && si.si_overrun == n, "timer_getoverrun", si.si_overrun, n);
		check(i == 0 ? n >= 10 : n < 10, "the overruns are of the signal they delayed", i, n);
	}
	timer_delete(t);
	sigprocmask(SIG_UNBLOCK, &set, NULL);
}

/* A debugger that passes a timer's signal on leaves its overruns with it. */
static void
passed_on(void)
{
	struct timespec w = { 0, 310000000 };
	sigset_t set;
	pid_t pid;
	int st;

	memset(sh, 0, sizeof(*sh));
	t0 = now_ms();
	if ((pid = fork()) == 0) {
		check(ptrace(PT_TRACE_ME, 0, NULL, 0) == 0, "PT_TRACE_ME", errno, 0);
		sigemptyset(&set);
		sigaddset(&set, SIGUSR1);
		sigprocmask(SIG_BLOCK, &set, NULL);
		posix_child(20);
		nanosleep(&w, NULL);
		sigprocmask(SIG_UNBLOCK, &set, NULL);
		for (;;)
			pause();
	}
	waitpid(pid, &st, 0);
	check(WIFSTOPPED(st) && WSTOPSIG(st) == SIGUSR1, "the debugger sees the signal", st, 0);
	ptrace(PT_CONTINUE, pid, (caddr_t)1, SIGUSR1);
	waitpid(pid, &st, 0);
	check(sh->n == 1 && sh->extra[0] >= 10, "overruns past a debugger", sh->n, sh->extra[0]);
	ptrace(PT_KILL, pid, NULL, 0);
	waitpid(pid, &st, 0);
}

/* As many timers as may be, each of which continues the process, due when it is let go. */
static void
continuing(void)
{
	struct itimerspec it = { { 0, 20000000 }, { 0, 20000000 } };
	struct sigevent ev = { .sigev_notify = SIGEV_SIGNAL, .sigev_signo = SIGCONT };
	pid_t pid;
	int st, t;

	memset(sh, 0, sizeof(*sh));
	if ((pid = fork()) == 0) {
		while (timer_create(CLOCK_MONOTONIC, &ev, &t) == 0)
			timer_settime(t, 0, &it, NULL);
		for (;;) {
			usleep(1000);
			sh->n++;
		}
	}
	usleep(100000);
	check(ptrace(PT_ATTACH, pid, NULL, 0) == 0, "PT_ATTACH", errno, 0);
	waitpid(pid, &st, 0);
	usleep(100000);
	kill(pid, SIGSTOP);
	usleep(100000);
	check(ptrace(PT_DETACH, pid, (caddr_t)1, 0) == 0, "PT_DETACH", errno, 0);
	t = sh->n;
	usleep(200000);
	check(sh->n > t, "it goes on", sh->n, t);
	kill(pid, SIGKILL);
	waitpid(pid, &st, 0);
}

/* The clock ticks in which a CPU was busy, so far. */
static long
busy(void)
{
	long t[CPUSTATES];
	size_t len = sizeof(t);

	check(sysctlbyname("kern.cp_time", t, &len, NULL, 0) == 0, "kern.cp_time", errno, 0);
	return (t[CP_USER] + t[CP_NICE] + t[CP_SYS] + t[CP_INTR]);
}

/* 200 timers of 0.5 ms keep the kernel busy, but not while their process is stopped. */
static void
cost(void)
{
	long a, b, c;
	pid_t pid;
	int st;

	if ((pid = fork()) == 0) {
		struct kevent kev;
		int kq = kqueue();

		for (int i = 0; i < 200; i++) {
			EV_SET(&kev, i, EVFILT_TIMER, EV_ADD, NOTE_USECONDS, 500, NULL);
			kevent(kq, &kev, 1, NULL, 0, NULL);
		}
		for (;;)
			pause();
	}
	usleep(100000);
	a = busy();
	sleep(1);
	b = busy();
	kill(pid, SIGSTOP);
	waitpid(pid, &st, WUNTRACED);
	usleep(20000);
	c = busy();
	sleep(1);
	c = busy() - c;
	check(b - a > 10 && c < (b - a) / 2, "timers of a stopped process run", b - a, c);
	printf("stoptimer: busy ticks: running %ld, stopped %ld\n", b - a, c);
	kill(pid, SIGKILL);
	waitpid(pid, &st, 0);
}

int
main(void)
{
	pid_t pid;
	int st;

	setvbuf(stdout, NULL, _IOLBF, 0);
	sh = mmap(NULL, sizeof(*sh), PROT_READ | PROT_WRITE, MAP_ANON | MAP_SHARED, -1, 0);
	overrun();
	run("setitimer", real_child, 200, 250, 450, 1300);
	run("setitimer", real_child, 200, 250, 900, 1700);
	run("timer_create", posix_child, 200, 250, 450, 1300);
	run("timer_create", posix_child, 200, 250, 900, 1700);
	run("timer_create", posix_child, 200, 250, 300, 900);
	run("kevent", kevent_child, 200, 250, 450, 1300);
	run("kevent", kevent_child, 200, 250, 900, 1700);
	debugger = 1;
	run("setitimer", real_child, 200, 250, 900, 1700);
	run("timer_create", posix_child, 200, 250, 900, 1700);
	run("kevent", kevent_child, 200, 250, 900, 1700);
	debugger = 0;
	copy();
	/* Nobody traces a child of init, which this may be. */
	if ((pid = fork()) == 0) {
		failed = 0;
		passed_on();
		_exit(failed);
	}
	waitpid(pid, &st, 0);
	check(st == 0, "a debugger that passes on", st, 0);
	continuing();
	cost();
	printf("stoptimer: %s\n", failed ? "FAILED" : "ok");
	return (failed);
}
