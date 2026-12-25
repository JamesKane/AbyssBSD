/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * sigqueues: checks what waits for a process and what its dispositions
 * are, as FreeBSD's kern_sig.c has it: dispositions across exec, SIGCONT,
 * the limit on queued signals and who is exempt from it, who a child's
 * SIGCHLD names, the flags sigaction takes, a stop a debugger hands on,
 * and a terminal's stops in an orphaned process group.
 *
 * Exits 0 when every check holds; prints each one that fails.
 */

#include <sys/param.h>
#include <sys/procctl.h>
#include <sys/ptrace.h>
#include <sys/syscall.h>
#include <sys/sysctl.h>
#include <sys/thr.h>
#include <sys/wait.h>

#include <errno.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

static int failures;

#define	CHECK(cond) do {						\
	if (!(cond)) {							\
		printf("sigqueues: line %d: %s\n", __LINE__, #cond);	\
		failures++;						\
	}								\
} while (0)

static const struct timespec soon = { 0, 10000000 };

static void
on_signal(int sig)
{
	(void)sig;
}

static void
set_handler(int sig, void (*h)(int), int flags)
{
	struct sigaction sa;

	memset(&sa, 0, sizeof(sa));
	sa.sa_handler = h;
	sa.sa_flags = flags;
	CHECK(sigaction(sig, &sa, NULL) == 0);
}

static void
mask(int how, int sig)
{
	sigset_t set;

	sigemptyset(&set);
	sigaddset(&set, sig);
	CHECK(sigprocmask(how, &set, NULL) == 0);
}

static int
pending(int sig)
{
	sigset_t set;

	CHECK(sigpending(&set) == 0);
	return (sigismember(&set, sig));
}

/* Takes a pending `sig`, or returns -1. */
static int
take(int sig, siginfo_t *si)
{
	sigset_t set;

	sigemptyset(&set);
	sigaddset(&set, sig);
	return (sigtimedwait(&set, si, &soon));
}

/* Collects `pid`: whether every check in it held. */
static int
held(pid_t pid)
{
	int st;

	return (waitpid(pid, &st, 0) == pid && WIFEXITED(st) &&
	    WEXITSTATUS(st) == 0);
}

/* What the program finds after exec. */
static void
execed(void)
{
	struct sigaction sa;
	pid_t pid;

	CHECK(sigaction(SIGCHLD, NULL, &sa) == 0 && sa.sa_handler == SIG_DFL);
	CHECK(sigaction(SIGUSR1, NULL, &sa) == 0 && sa.sa_handler == SIG_IGN);
	CHECK(sigaction(SIGUSR2, NULL, &sa) == 0 && sa.sa_handler == SIG_DFL);
	/* The flags stay, but for a handler's kind and SA_NOCLDWAIT. */
	CHECK(sa.sa_flags == SA_NODEFER);
	CHECK(sigaction(SIGCHLD, NULL, &sa) == 0 &&
	    sa.sa_flags == SA_NOCLDSTOP);
	/* Pending, and now ignored by default: gone; the other one waits. */
	CHECK(!pending(SIGURG));
	CHECK(pending(SIGUSR2));
	pid = fork();
	if (pid == 0)
		_exit(0);
	CHECK(held(pid));
}

static void
exec(void)
{
	int mib[4] = { CTL_KERN, KERN_PROC, KERN_PROC_PATHNAME, -1 };
	char self[MAXPATHLEN];
	size_t len = sizeof(self);
	pid_t pid;

	CHECK(sysctl(mib, 4, self, &len, NULL, 0) == 0);
	pid = fork();
	if (pid == 0) {
		set_handler(SIGCHLD, SIG_IGN, SA_NOCLDSTOP | SA_NOCLDWAIT);
		signal(SIGUSR1, SIG_IGN);
		set_handler(SIGUSR2, on_signal, SA_NODEFER | SA_SIGINFO);
		set_handler(SIGURG, on_signal, 0);
		mask(SIG_BLOCK, SIGURG);
		mask(SIG_BLOCK, SIGUSR2);
		raise(SIGURG);
		raise(SIGUSR2);
		execl(self, "sigqueues", "execed", (char *)NULL);
		_exit(99);
	}
	CHECK(held(pid));
}

static void
cont(void)
{
	siginfo_t si;

	/* A blocked one waits, though the default is to ignore it. */
	mask(SIG_BLOCK, SIGCONT);
	raise(SIGCONT);
	CHECK(pending(SIGCONT));
	/* sigwait does not see what is ignored, and it goes. */
	errno = 0;
	CHECK(take(SIGCONT, &si) == -1 && errno == EAGAIN);
	CHECK(!pending(SIGCONT));
	/* So does one that waits when the action is set. */
	raise(SIGCONT);
	signal(SIGCONT, SIG_IGN);
	CHECK(!pending(SIGCONT));
	raise(SIGCONT);
	CHECK(pending(SIGCONT));
	signal(SIGCONT, SIG_DFL);
	CHECK(!pending(SIGCONT));
	/* A caught one is there to be waited for. */
	set_handler(SIGCONT, on_signal, 0);
	raise(SIGCONT);
	CHECK(take(SIGCONT, &si) == SIGCONT);
	signal(SIGCONT, SIG_DFL);
	mask(SIG_UNBLOCK, SIGCONT);
	/* One ignored by default does not wait. */
	mask(SIG_BLOCK, SIGURG);
	raise(SIGURG);
	CHECK(!pending(SIGURG));
	mask(SIG_UNBLOCK, SIGURG);
}

/* Ends a child of ours, and leaves its SIGCHLD where it is. */
static pid_t
gone_child(uid_t uid)
{
	siginfo_t si;
	pid_t pid;

	pid = fork();
	if (pid == 0) {
		if (uid != 0 && setuid(uid) != 0)
			_exit(1);
		_exit(0);
	}
	CHECK(waitid(P_PID, pid, &si, WEXITED | WNOWAIT) == 0);
	return (pid);
}

static void
limit(void)
{
	struct itimerspec its = { { 0, 0 }, { 0, 1000000 } };
	struct sigevent ev;
	siginfo_t si;
	int timer;
	pid_t pid, two;
	size_t len = sizeof(int);
	long tid;
	int i, max, sig;
	union sigval v = { .sival_int = 0 };

	CHECK(sysctlbyname("kern.sigqueue.max_pending_per_proc", &max, &len,
	    NULL, 0) == 0);
	CHECK(thr_self(&tid) == 0);
	set_handler(SIGCHLD, on_signal, 0);
	mask(SIG_BLOCK, SIGCHLD);
	mask(SIG_BLOCK, SIGUSR1);
	mask(SIG_BLOCK, SIGUSR2);
	mask(SIG_BLOCK, SIGALRM);

	/* A child's signal takes nobody's place. */
	pid = gone_child(0);
	for (i = 0; i < max; i++) {
		v.sival_int = i;
		/* The limit is over what the process and its threads have. */
		if (i % 2 == 0)
			sig = sigqueue(getpid(), SIGUSR1, v);
		else
			sig = sigqueue((pid_t)tid,
			    (int)(SIGUSR1 | __SIGQUEUE_TID), v);
		if (sig != 0)
			break;
	}
	CHECK(i == max);
	errno = 0;
	CHECK(sigqueue(getpid(), SIGUSR1, v) == -1 && errno == EAGAIN);
	CHECK(sigqueue((pid_t)tid, (int)(SIGUSR1 | __SIGQUEUE_TID), v) == -1 &&
	    errno == EAGAIN);

	/* With the limit met, a child and a timer still say who they are. */
	two = gone_child(0);
	memset(&si, 0, sizeof(si));
	CHECK(take(SIGCHLD, &si) == SIGCHLD && si.si_pid == pid);
	memset(&si, 0, sizeof(si));
	CHECK(take(SIGCHLD, &si) == SIGCHLD && si.si_pid == two);
	CHECK(waitpid(pid, NULL, 0) == pid && waitpid(two, NULL, 0) == two);

	memset(&ev, 0, sizeof(ev));
	ev.sigev_notify = SIGEV_SIGNAL;
	ev.sigev_signo = SIGALRM;
	ev.sigev_value.sival_int = 77;
	CHECK(syscall(SYS_ktimer_create, CLOCK_MONOTONIC, &ev,
	    &timer) == 0);
	CHECK(syscall(SYS_ktimer_settime, timer, 0, &its, NULL) == 0);
	for (i = 0; i < 1000 && !pending(SIGALRM); i++)
		usleep(1000);
	memset(&si, 0, sizeof(si));
	CHECK(take(SIGALRM, &si) == SIGALRM && si.si_code == SI_TIMER &&
	    si.si_value.sival_int == 77);
	CHECK(syscall(SYS_ktimer_delete, timer) == 0);

	/* kill does not fail: its signal waits without saying who sent it. */
	CHECK(kill(getpid(), SIGUSR2) == 0);
	si.si_pid = -1;
	CHECK(take(SIGUSR2, &si) == SIGUSR2 && si.si_pid == 0);

	/* One taken, from either, makes room for one. */
	CHECK(take(SIGUSR1, &si) == SIGUSR1);
	CHECK(sigqueue(getpid(), SIGUSR1, v) == 0);
	CHECK(sigqueue(getpid(), SIGUSR1, v) == -1 && errno == EAGAIN);
	for (i = 0; take(SIGUSR1, &si) == SIGUSR1; i++)
		;
	CHECK(i == max);

	signal(SIGCHLD, SIG_DFL);
	mask(SIG_UNBLOCK, SIGCHLD);
	mask(SIG_UNBLOCK, SIGUSR1);
	mask(SIG_UNBLOCK, SIGUSR2);
	mask(SIG_UNBLOCK, SIGALRM);
}

static void
who(void)
{
	siginfo_t si;
	pid_t pid;

	set_handler(SIGCHLD, on_signal, 0);
	mask(SIG_BLOCK, SIGCHLD);
	pid = gone_child(1234);
	memset(&si, 0, sizeof(si));
	CHECK(take(SIGCHLD, &si) == SIGCHLD && si.si_pid == pid);
	CHECK(si.si_code == CLD_EXITED && si.si_uid == 1234);
	CHECK(held(pid));

	/* A stop says so too. */
	pid = fork();
	if (pid == 0) {
		if (setuid(1234) != 0)
			_exit(1);
		raise(SIGSTOP);
		_exit(0);
	}
	CHECK(waitpid(pid, NULL, WUNTRACED) == pid);
	/* (waitpid took the SIGCHLD of the stop.) */
	CHECK(kill(pid, SIGCONT) == 0);
	CHECK(held(pid));
	while (take(SIGCHLD, &si) == SIGCHLD)
		CHECK(si.si_uid == 1234);
	signal(SIGCHLD, SIG_DFL);
	mask(SIG_UNBLOCK, SIGCHLD);
}

static int
flags_of(int sig)
{
	struct sigaction sa;

	CHECK(sigaction(sig, NULL, &sa) == 0);
	return (sa.sa_flags);
}

static void
flags(void)
{
	struct sigaction sa;

	/* A handler's flags must be known ones; no handler, any. */
	memset(&sa, 0, sizeof(sa));
	sa.sa_handler = on_signal;
	sa.sa_flags = 0x100;
	errno = 0;
	CHECK(sigaction(SIGUSR1, &sa, NULL) == -1 && errno == EINVAL);
	sa.sa_handler = SIG_DFL;
	CHECK(sigaction(SIGUSR1, &sa, NULL) == 0);
	CHECK(flags_of(SIGUSR1) == 0);

	/* Nobody has set this one: it restarts calls. */
	CHECK(flags_of(SIGRTMIN + 7) == SA_RESTART);

	/* SA_SIGINFO is a handler's, the SA_NOCLD ones SIGCHLD's. */
	set_handler(SIGUSR1, SIG_IGN, SA_SIGINFO | SA_NODEFER);
	CHECK(flags_of(SIGUSR1) == SA_NODEFER);
	set_handler(SIGUSR1, on_signal, SA_SIGINFO | SA_NOCLDSTOP |
	    SA_NOCLDWAIT | SA_ONSTACK);
	CHECK(flags_of(SIGUSR1) == (SA_SIGINFO | SA_ONSTACK));
	set_handler(SIGCHLD, on_signal, SA_NOCLDSTOP | SA_NOCLDWAIT);
	CHECK(flags_of(SIGCHLD) == (SA_NOCLDSTOP |
	    (getpid() == 1 ? 0 : SA_NOCLDWAIT)));

	/* SA_RESETHAND puts back the action, and leaves its flags and mask. */
	memset(&sa, 0, sizeof(sa));
	sa.sa_handler = on_signal;
	sa.sa_flags = SA_RESETHAND | SA_NODEFER;
	sigaddset(&sa.sa_mask, SIGTERM);
	CHECK(sigaction(SIGUSR1, &sa, NULL) == 0);
	raise(SIGUSR1);
	CHECK(sigaction(SIGUSR1, NULL, &sa) == 0);
	CHECK(sa.sa_handler == SIG_DFL);
	CHECK(sa.sa_flags == (SA_RESETHAND | SA_NODEFER));
	CHECK(sigismember(&sa.sa_mask, SIGTERM));

	set_handler(SIGUSR1, SIG_DFL, 0);
	set_handler(SIGCHLD, SIG_DFL, 0);
}

/*
 * Starts a traced child that sends itself `sig`, and hands on SIGSTOP for
 * it: a SIGSTOP the debugger saw does not come back to it.
 */
static void
hand_on(int sig)
{
	pid_t pid;
	int st;

	pid = fork();
	if (pid == 0) {
		if (ptrace(PT_TRACE_ME, 0, NULL, 0) != 0)
			_exit(1);
		raise(sig);
		_exit(3);
	}
	CHECK(waitpid(pid, &st, 0) == pid && WIFSTOPPED(st) &&
	    WSTOPSIG(st) == sig);
	CHECK(ptrace(PT_CONTINUE, pid, (caddr_t)1, SIGSTOP) == 0);
	CHECK(waitpid(pid, &st, 0) == pid);
	if (sig != SIGSTOP) {
		/* In another's place, it is a signal of its own. */
		CHECK(WIFSTOPPED(st) && WSTOPSIG(st) == SIGSTOP);
		CHECK(ptrace(PT_CONTINUE, pid, (caddr_t)1, SIGSTOP) == 0);
		CHECK(waitpid(pid, &st, 0) == pid);
	}
	CHECK(WIFEXITED(st) && WEXITSTATUS(st) == 3);
	if (!WIFEXITED(st)) {
		ptrace(PT_KILL, pid, NULL, 0);
		waitpid(pid, &st, 0);
	}
}

static void
debugger(void)
{
	hand_on(SIGUSR1);
	hand_on(SIGSTOP);
}

static void
orphan(void)
{
	pid_t me = getpid(), pid, leader;
	int st;

	/* The grandchild comes to us. */
	CHECK(procctl(P_PID, me, PROC_REAP_ACQUIRE, NULL) == 0 ||
	    errno == EBUSY);
	leader = fork();
	if (leader == 0) {
		/*
		 * A session of two groups: the second is orphaned once the
		 * leader, its member's parent, is gone.
		 */
		setsid();
		pid = fork();
		if (pid != 0) {
			setpgid(pid, pid);
			_exit(0);
		}
		while (getppid() != me)
			usleep(1000);
		alarm(20);
		failures = 0;
		mask(SIG_BLOCK, SIGCONT);

		/* Dropped, it leaves SIGCONT alone. */
		raise(SIGCONT);
		raise(SIGTSTP);
		CHECK(pending(SIGCONT));
		signal(SIGTTIN, SIG_IGN);
		raise(SIGTTIN);
		CHECK(pending(SIGCONT));

		/* Blocked, it waits, and cancels it. */
		mask(SIG_BLOCK, SIGTSTP);
		raise(SIGTSTP);
		CHECK(pending(SIGTSTP));
		CHECK(!pending(SIGCONT));

		/* Unblocked, it does nothing. */
		mask(SIG_UNBLOCK, SIGTSTP);
		CHECK(!pending(SIGTSTP));
		_exit(failures != 0);
	}
	CHECK(held(leader));
	pid = waitpid(-1, &st, WUNTRACED);
	CHECK(pid > 0 && WIFEXITED(st) && WEXITSTATUS(st) == 0);
	if (pid > 0 && WIFSTOPPED(st)) {
		kill(pid, SIGKILL);
		waitpid(pid, &st, 0);
	}
	(void)procctl(P_PID, me, PROC_REAP_RELEASE, NULL);
}

#define	RUN(f) do {							\
	printf("sigqueues: %s\n", #f);					\
	f;								\
} while (0)

int
main(int argc, char **argv)
{
	pid_t pid;

	setvbuf(stdout, NULL, _IONBF, 0);
	if (argc > 1 && strcmp(argv[1], "execed") == 0) {
		execed();
		return (failures != 0);
	}
	/* Run alone it is pid 1, which cannot be a debugger. */
	pid = fork();
	if (pid != 0) {
		CHECK(held(pid));
		return (failures != 0);
	}
	alarm(60);
	RUN(exec());
	RUN(cont());
	RUN(limit());
	RUN(who());
	RUN(flags());
	RUN(debugger());
	RUN(orphan());
	if (failures != 0) {
		printf("sigqueues: %d failed\n", failures);
		return (1);
	}
	printf("sigqueues: ok\n");
	return (0);
}
