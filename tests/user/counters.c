/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * counters: the counts vmstat -s and ps read of the kernel, and the CPU times the clocks and
 * interval timers of a process count.
 *
 * - vm.stats.sys.v_syscall, v_trap and v_swtch, and vm.stats.vm's faults, copy-on-write
 *   faults, pages zero-filled and freed, and forks by kind with the pages of the child, each
 *   grow by at least what this program does (the rest of the system may add to them), and
 *   v_swtch does not fall when threads go;
 * - ki_cow counts the pages a child had to copy;
 * - CLOCK_VIRTUAL and ITIMER_VIRTUAL count time in user mode only, CLOCK_PROF and ITIMER_PROF
 *   the kernel's too: a process that spends its time in system calls sees the second pass the
 *   first by far, and one that computes sees both;
 * - a repeating ITIMER_PROF keeps its rate over the time used;
 * - clock_getres says a tick for both clocks and a second for CLOCK_SECOND.
 *
 * Runs on FreeBSD too. Exits 0 on success; prints what failed otherwise.
 */

#include <sys/param.h>
#include <sys/mman.h>
#include <sys/procdesc.h>
#include <sys/resource.h>
#include <sys/sysctl.h>
#include <sys/time.h>
#include <sys/user.h>
#include <sys/wait.h>

#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#define	PAGES	256
#define	CALLS	20000
#define	FORKS	20

static int failed;

#define	CHECK(cond, ...) do {						\
	if (!(cond)) {							\
		printf("counters: line %d: %s: ", __LINE__, #cond);	\
		printf(__VA_ARGS__);					\
		printf("\n");						\
		failed = 1;						\
	}								\
} while (0)

static uint64_t
count(const char *name)
{
	uint64_t v = 0;
	size_t len = sizeof(v);

	if (sysctlbyname(name, &v, &len, NULL, 0) != 0)
		CHECK(0, "%s: %s", name, strerror(errno));
	return (v);
}

static void
grew(const char *name, uint64_t from, uint64_t least)
{
	uint64_t now = count(name);

	CHECK(now >= from + least, "%s: from %ju to %ju, not by %ju", name, (uintmax_t)from,
	    (uintmax_t)now, (uintmax_t)least);
}

static int
cow_of(pid_t pid)
{
	int mib[4] = { CTL_KERN, KERN_PROC, KERN_PROC_PID, pid };
	struct kinfo_proc ki;
	size_t len = sizeof(ki);

	if (sysctl(mib, 4, &ki, &len, NULL, 0) != 0 || len == 0)
		return (-1);
	return ((int)ki.ki_cow);
}

static void
calls(void)
{
	uint64_t was = count("vm.stats.sys.v_syscall");

	for (int i = 0; i < CALLS; i++)
		(void)getppid();
	grew("vm.stats.sys.v_syscall", was, CALLS);
}

static void
faults(void)
{
	uint64_t all = count("vm.stats.vm.v_vm_faults"), zero = count("vm.stats.vm.v_zfod");
	uint64_t cow = count("vm.stats.vm.v_cow_faults"), gone = count("vm.stats.vm.v_tfree");
	uint64_t ended = count("vm.stats.vm.v_pfree"), traps = count("vm.stats.sys.v_trap");
	size_t len = PAGES * (size_t)getpagesize();
	struct rusage a, b;
	volatile char *p;
	int before, status;
	pid_t pid;

	getrusage(RUSAGE_SELF, &a);
	p = mmap(NULL, len, PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE, -1, 0);
	CHECK(p != MAP_FAILED, "mmap: %s", strerror(errno));
	for (size_t i = 0; i < len; i += getpagesize())
		p[i] = 1;
	getrusage(RUSAGE_SELF, &b);
	CHECK(b.ru_minflt - a.ru_minflt >= PAGES, "ru_minflt: %ld", b.ru_minflt - a.ru_minflt);
	grew("vm.stats.vm.v_vm_faults", all, PAGES);
	grew("vm.stats.vm.v_zfod", zero, PAGES);
#ifdef __amd64__
	/* arm64's FreeBSD counts only ast() as a trap. */
	grew("vm.stats.sys.v_trap", traps, PAGES);
#else
	(void)traps;
#endif
	pid = fork();
	if (pid == 0) {
		before = cow_of(getpid());
		for (size_t i = 0; i < len; i += getpagesize())
			p[i] = 2;
		_exit(before >= 0 && cow_of(getpid()) - before >= PAGES ? 0 : 1);
	}
	CHECK(waitpid(pid, &status, 0) == pid && status == 0, "ki_cow: status %#x", status);
	grew("vm.stats.vm.v_cow_faults", cow, PAGES);
	/* The child's copies went with it. */
	grew("vm.stats.vm.v_pfree", ended, PAGES);
	grew("vm.stats.vm.v_tfree", gone, PAGES);
	munmap(__DEVOLATILE(char *, p), len);
}

static void
forks(void)
{
	uint64_t f = count("vm.stats.vm.v_forks"), fp = count("vm.stats.vm.v_forkpages");
	uint64_t v = count("vm.stats.vm.v_vforks"), vp = count("vm.stats.vm.v_vforkpages");
	uint64_t r = count("vm.stats.vm.v_rforks"), rp = count("vm.stats.vm.v_rforkpages");
	uint64_t sw = count("vm.stats.sys.v_swtch"), now;
	pid_t pid;
	int fd;

	for (int i = 0; i < FORKS; i++) {
		if ((pid = fork()) == 0)
			_exit(0);
		waitpid(pid, NULL, 0);
		now = count("vm.stats.sys.v_swtch");
		CHECK(now > sw, "v_swtch fell from %ju to %ju", (uintmax_t)sw, (uintmax_t)now);
		sw = now;
		if ((pid = vfork()) == 0)
			_exit(0);
		waitpid(pid, NULL, 0);
		if ((pid = pdfork(&fd, 0)) == 0)
			_exit(0);
		close(fd);
	}
	grew("vm.stats.vm.v_forks", f, FORKS);
	grew("vm.stats.vm.v_vforks", v, FORKS);
	grew("vm.stats.vm.v_rforks", r, FORKS);
	/* Each child had a page of data and one of stack at least. */
	grew("vm.stats.vm.v_forkpages", fp, 2 * FORKS);
	grew("vm.stats.vm.v_vforkpages", vp, 2 * FORKS);
	grew("vm.stats.vm.v_rforkpages", rp, 2 * FORKS);
}

static volatile sig_atomic_t alarms[2];

static void
alarmed(int sig)
{
	alarms[sig == SIGPROF]++;
}

static double
clock_s(clockid_t id)
{
	struct timespec ts;

	CHECK(clock_gettime(id, &ts) == 0, "clock_gettime %d: %s", id, strerror(errno));
	return (ts.tv_sec + ts.tv_nsec / 1e9);
}

/* Uses a second of CPU time in user mode, or as nearly as can be in the kernel. */
static void
spend(int kernel)
{
	static char buf[1 << 20];
	double end = clock_s(CLOCK_PROF) + 1;
	volatile unsigned n = 0;
	int zero = open("/dev/zero", O_RDONLY);

	do {
		if (kernel) {
			/* Long copies in the kernel, nothing in user mode. */
			for (int i = 0; i < 20; i++)
				CHECK(pread(zero, buf, sizeof(buf), 0) == sizeof(buf), "read: %s",
				    strerror(errno));
		} else {
			for (int i = 0; i < 2000000; i++)
				n += i;
		}
	} while (clock_s(CLOCK_PROF) < end);
	close(zero);
}

static void
times(int kernel)
{
	struct itimerval it = { { 0, 50000 }, { 0, 50000 } }, off = { 0 }, was;
	double v = clock_s(CLOCK_VIRTUAL), p = clock_s(CLOCK_PROF);

	alarms[0] = alarms[1] = 0;
	CHECK(setitimer(ITIMER_VIRTUAL, &it, NULL) == 0, "ITIMER_VIRTUAL: %s", strerror(errno));
	CHECK(setitimer(ITIMER_PROF, &it, NULL) == 0, "ITIMER_PROF: %s", strerror(errno));
	spend(kernel);
	CHECK(setitimer(ITIMER_VIRTUAL, &off, &was) == 0, "off: %s", strerror(errno));
	CHECK(setitimer(ITIMER_PROF, &off, &was) == 0, "off: %s", strerror(errno));
	CHECK(was.it_interval.tv_usec == 50000 && timerisset(&was.it_value) &&
	    timercmp(&was.it_value, &was.it_interval, <=), "left %ld.%06ld", (long)was.it_value.tv_sec,
	    (long)was.it_value.tv_usec);
	v = clock_s(CLOCK_VIRTUAL) - v;
	p = clock_s(CLOCK_PROF) - p;
	printf("counters: %s: user %.3f of %.3f s, %d SIGVTALRM, %d SIGPROF\n",
	    kernel ? "kernel" : "user", v, p, (int)alarms[0], (int)alarms[1]);
	/* 20 each second: some may be merged or late, none may be early. */
	CHECK(alarms[1] >= 12 && alarms[1] <= p * 20 + 1, "%d SIGPROF in %.3f s", (int)alarms[1], p);
	if (kernel) {
		CHECK(v < p / 2, "user %.3f of %.3f s in the kernel", v, p);
		CHECK(alarms[0] <= 10, "%d SIGVTALRM in the kernel", (int)alarms[0]);
	} else {
		CHECK(v > p / 2, "user %.3f of %.3f s in user mode", v, p);
		CHECK(alarms[0] >= 6, "%d SIGVTALRM in user mode", (int)alarms[0]);
	}
}

static void
resolution(void)
{
	struct timespec ts;

	CHECK(clock_getres(CLOCK_VIRTUAL, &ts) == 0 && ts.tv_sec == 0 && ts.tv_nsec >= 1000000,
	    "CLOCK_VIRTUAL: %ld", ts.tv_nsec);
	CHECK(clock_getres(CLOCK_PROF, &ts) == 0 && ts.tv_sec == 0 && ts.tv_nsec >= 1000000,
	    "CLOCK_PROF: %ld", ts.tv_nsec);
	CHECK(clock_getres(CLOCK_SECOND, &ts) == 0 && ts.tv_sec == 1 && ts.tv_nsec == 0,
	    "CLOCK_SECOND: %ld.%09ld", (long)ts.tv_sec, ts.tv_nsec);
	CHECK(clock_getres(CLOCK_MONOTONIC, &ts) == 0 && ts.tv_sec == 0 && ts.tv_nsec >= 1,
	    "CLOCK_MONOTONIC: %ld", ts.tv_nsec);
}

int
main(void)
{
	signal(SIGVTALRM, alarmed);
	signal(SIGPROF, alarmed);
	calls();
	faults();
	forks();
	times(0);
	times(1);
	resolution();
	if (failed == 0)
		printf("counters: ok\n");
	return (failed);
}
