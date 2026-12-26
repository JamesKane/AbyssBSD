/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * cpusets: a new numbered set (cpuset(2)) narrowed to CPU 0 at
 * CPU_LEVEL_CPUSET, as ptrace_test pins its children; a CPU that does not
 * exist refused with EINVAL; and a child setting its parent's affinity,
 * as ktrace_test's cap_cpuset does. Before that, with three CPUs or more,
 * a set of several: more busy processes than it has CPUs run on those only,
 * while the others idle; and they move when another process changes their
 * set as they run.
 *
 * Exits 0 on success; prints what failed otherwise.
 */

#include <sys/param.h>
#include <sys/cpuset.h>
#include <sys/mman.h>
#include <sys/wait.h>

#include <errno.h>
#include <sched.h>
#include <stdatomic.h>
#include <stdio.h>
#include <unistd.h>

#define	HOGS	5
#define	LOOKS	20000

/* What the parent tells the hogs, and how many have done it. */
struct shared {
	atomic_int step;
	atomic_int done;
};

/* The CPUs from `first` on, `n` of them. */
static void
range(cpuset_t *mask, int first, int n)
{
	CPU_ZERO(mask);
	for (int i = first; i < first + n; i++)
		CPU_SET(i, mask);
}

/*
 * Runs until it is on a CPU of `mask`, then looks LOOKS times that it stays
 * there: busy, giving way, and asleep now and then.  Returns the CPU it was
 * found on outside the set, or -1.
 */
static int
stays(const cpuset_t *mask)
{
	int cpu;

	while (!CPU_ISSET(sched_getcpu(), mask))
		;
	for (int i = 0; i < LOOKS; i++) {
		cpu = sched_getcpu();
		if (!CPU_ISSET(cpu, mask))
			return (cpu);
		if (i % 64 == 0)
			sched_yield();
		if (i % 1024 == 0)
			usleep(100);
	}
	return (-1);
}

static void
hog(struct shared *sh, const cpuset_t *first, const cpuset_t *second)
{
	int cpu;

	/* A set that is ignored must not leave it here for ever. */
	alarm(60);
	if ((cpu = stays(first)) != -1) {
		printf("cpusets: ran on CPU %d, not in its set\n", cpu);
		fflush(stdout);
		_exit(1);
	}
	atomic_fetch_add(&sh->done, 1);
	/* Running, not asleep, when its set is changed. */
	while (atomic_load(&sh->step) == 0)
		;
	if ((cpu = stays(second)) != -1) {
		printf("cpusets: ran on CPU %d, not in its new set\n", cpu);
		fflush(stdout);
		_exit(1);
	}
	_exit(0);
}

/* Sets of two CPUs, of `n`: 0 if they hold. */
static int
several(int n)
{
	cpuset_t all, first, second;
	struct shared *sh;
	pid_t pids[HOGS];
	int bad, status;

	sh = mmap(NULL, sizeof(*sh), PROT_READ | PROT_WRITE,
	    MAP_ANON | MAP_SHARED, -1, 0);
	if (sh == MAP_FAILED) {
		printf("cpusets: mmap: errno %d\n", errno);
		return (1);
	}
	range(&first, n - 2, 2);
	range(&second, 0, 2);
	/* Not the set it began with, which may lack the CPU 0 used next. */
	range(&all, 0, n);
	/* Inherited by the hogs. */
	if (cpuset_setaffinity(CPU_LEVEL_WHICH, CPU_WHICH_PID, -1,
	    sizeof(first), &first) != 0) {
		printf("cpusets: two CPUs: errno %d\n", errno);
		return (1);
	}
	for (int i = 0; i < HOGS; i++) {
		pids[i] = fork();
		if (pids[i] == 0)
			hog(sh, &first, &second);
		if (pids[i] == -1) {
			printf("cpusets: fork: errno %d\n", errno);
			return (1);
		}
	}
	/* Or one failed, which its status says. */
	for (int i = 0; atomic_load(&sh->done) < HOGS && i < 3000; i++)
		usleep(10000);
	for (int i = 0; i < HOGS; i++)
		(void)cpuset_setaffinity(CPU_LEVEL_WHICH, CPU_WHICH_PID,
		    pids[i], sizeof(second), &second);
	atomic_store(&sh->step, 1);
	bad = 0;
	for (int i = 0; i < HOGS; i++) {
		if (waitpid(pids[i], &status, 0) != pids[i] || status != 0) {
			printf("cpusets: hog %d: status %#x\n", i, status);
			bad = 1;
		}
	}
	(void)munmap(sh, sizeof(*sh));
	if (cpuset_setaffinity(CPU_LEVEL_WHICH, CPU_WHICH_PID, -1,
	    sizeof(all), &all) != 0) {
		printf("cpusets: every CPU again: errno %d\n", errno);
		return (1);
	}
	return (bad);
}

int
main(void)
{
	cpuset_t mask;
	cpusetid_t setid;
	pid_t pid;
	int n, status;

	n = (int)sysconf(_SC_NPROCESSORS_ONLN);
	if (n >= 3 && several(n) != 0)
		return (1);
	if (cpuset(&setid) != 0) {
		printf("cpusets: cpuset: errno %d\n", errno);
		return (1);
	}
	CPU_ZERO(&mask);
	CPU_SET(0, &mask);
	if (cpuset_setaffinity(CPU_LEVEL_CPUSET, CPU_WHICH_CPUSET, setid,
	    sizeof(mask), &mask) != 0) {
		printf("cpusets: narrowing set %d: errno %d\n", setid, errno);
		return (1);
	}
	CPU_ZERO(&mask);
	CPU_SET(CPU_SETSIZE - 1, &mask);
	if (cpuset_setaffinity(CPU_LEVEL_WHICH, CPU_WHICH_PID, -1,
	    sizeof(mask), &mask) != -1 || errno != EINVAL) {
		printf("cpusets: an absent CPU: errno %d, not EINVAL\n", errno);
		return (1);
	}

	pid = fork();
	if (pid == -1) {
		printf("cpusets: fork: errno %d\n", errno);
		return (1);
	}
	if (pid == 0) {
		CPU_ZERO(&mask);
		CPU_SET(0, &mask);
		_exit(cpuset_setaffinity(CPU_LEVEL_WHICH, CPU_WHICH_PID,
		    getppid(), sizeof(mask), &mask) == 0 ? 0 : errno);
	}
	if (waitpid(pid, &status, 0) != pid || !WIFEXITED(status) ||
	    WEXITSTATUS(status) != 0) {
		printf("cpusets: the parent's affinity: status %#x\n", status);
		return (1);
	}
	return (0);
}
