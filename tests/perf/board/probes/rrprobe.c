// SPDX-License-Identifier: BSD-2-Clause
/*
 * rrprobe CLIENT ECHO [N]: one byte to an echo on 127.0.0.1 and back, N times.
 * CLIENT and ECHO are CPUs, or -1 to leave that side where the scheduler
 * puts it. Prints the round trip's median, each side's context switches per
 * round trip, the CPUs the client was on, and where the netisr thread was
 * seen and how much CPU time it took.
 */
#include <sys/param.h>
#include <sys/cpuset.h>
#include <sys/resource.h>
#include <sys/socket.h>
#include <sys/sysctl.h>
#include <sys/user.h>
#include <sys/wait.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <arpa/inet.h>
#include <err.h>
#include <sched.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#define	PORT	5311

static void
pin(int cpu)
{
	cpuset_t set;

	if (cpu < 0)
		return;
	CPU_ZERO(&set);
	CPU_SET(cpu, &set);
	if (cpuset_setaffinity(CPU_LEVEL_WHICH, CPU_WHICH_PID, -1, sizeof(set),
	    &set) != 0)
		err(1, "cpuset_setaffinity");
}

static uint64_t
now(void)
{
	struct timespec ts;

	clock_gettime(CLOCK_MONOTONIC, &ts);
	return ((uint64_t)ts.tv_sec * 1000000000ULL + (uint64_t)ts.tv_nsec);
}

static int
cmp(const void *a, const void *b)
{
	uint64_t x = *(const uint64_t *)a, y = *(const uint64_t *)b;

	return ((x > y) - (x < y));
}

/* The netisr thread: its last CPU and run time in microseconds. */
static int
netisr(int *cpu, uint64_t *us)
{
	int mib[3] = { CTL_KERN, KERN_PROC, KERN_PROC_ALL };
	size_t len = 0;
	struct kinfo_proc *kp;
	int found = 0;

	if (sysctl(mib, 3, NULL, &len, NULL, 0) != 0)
		return (0);
	len += len / 4;
	if ((kp = malloc(len)) == NULL)
		return (0);
	if (sysctl(mib, 3, kp, &len, NULL, 0) != 0) {
		free(kp);
		return (0);
	}
	for (size_t i = 0; i < len / sizeof(*kp); i++) {
		if (strstr(kp[i].ki_tdname, "netisr") == NULL &&
		    strcmp(kp[i].ki_comm, "netisr") != 0)
			continue;
		*cpu = kp[i].ki_lastcpu;
		*us = kp[i].ki_runtime;
		found = 1;
		break;
	}
	free(kp);
	return (found);
}

/* Each CPU's ticks not idle, and idle (kern.cp_times). */
static int
cptimes(long *busy, long *idle)
{
	long v[64 * 5];
	size_t len = sizeof(v);

	if (sysctlbyname("kern.cp_times", v, &len, NULL, 0) != 0)
		return (0);
	for (size_t i = 0; i < len / sizeof(long) / 5; i++) {
		busy[i] = v[i * 5] + v[i * 5 + 1] + v[i * 5 + 2] + v[i * 5 + 3];
		idle[i] = v[i * 5 + 4];
	}
	return ((int)(len / sizeof(long) / 5));
}

static void
echo(int cpu)
{
	struct sockaddr_in a;
	int l, s, one = 1;
	char c;

	pin(cpu);
	memset(&a, 0, sizeof(a));
	a.sin_len = sizeof(a);
	a.sin_family = AF_INET;
	a.sin_port = htons(PORT);
	a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
	if ((l = socket(AF_INET, SOCK_STREAM, 0)) < 0)
		err(1, "socket");
	setsockopt(l, SOL_SOCKET, SO_REUSEADDR, &one, sizeof(one));
	if (bind(l, (struct sockaddr *)&a, sizeof(a)) != 0)
		err(1, "bind");
	if (listen(l, 8) != 0)
		err(1, "listen");
	if ((s = accept(l, NULL, NULL)) < 0)
		err(1, "accept");
	setsockopt(s, IPPROTO_TCP, TCP_NODELAY, &one, sizeof(one));
	while (read(s, &c, 1) == 1 && write(s, &c, 1) == 1)
		;
	_exit(0);
}

int
main(int argc, char **argv)
{
	struct sockaddr_in a;
	struct rusage r0, r1, rc;
	uint64_t *t, sum = 0, us0 = 0, us1 = 0, us;
	int ccpu, ecpu, n = 60000, s = -1, one = 1, st, cpu;
	int at[64] = { 0 }, nat[64] = { 0 }, have, ncpu;
	long b0[64], i0[64], b1[64], i1[64];
	pid_t pid;
	char c = 0;

	if (argc < 3)
		errx(2, "usage: rrprobe CLIENT ECHO [N]");
	ccpu = atoi(argv[1]);
	ecpu = atoi(argv[2]);
	if (argc > 3)
		n = atoi(argv[3]);
	if ((t = calloc(n, sizeof(*t))) == NULL)
		err(1, "calloc");
	if ((pid = fork()) < 0)
		err(1, "fork");
	if (pid == 0)
		echo(ecpu);
	pin(ccpu);
	memset(&a, 0, sizeof(a));
	a.sin_len = sizeof(a);
	a.sin_family = AF_INET;
	a.sin_port = htons(PORT);
	a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
	for (int i = 0; i < 500; i++) {
		if ((s = socket(AF_INET, SOCK_STREAM, 0)) < 0)
			err(1, "socket");
		if (connect(s, (struct sockaddr *)&a, sizeof(a)) == 0)
			break;
		close(s);
		s = -1;
		usleep(10000);
	}
	if (s < 0)
		errx(1, "no echo");
	setsockopt(s, IPPROTO_TCP, TCP_NODELAY, &one, sizeof(one));
	for (int i = 0; i < 2000; i++)
		if (write(s, &c, 1) != 1 || read(s, &c, 1) != 1)
			err(1, "round trip");
	have = netisr(&cpu, &us0);
	ncpu = cptimes(b0, i0);
	getrusage(RUSAGE_SELF, &r0);
	for (int i = 0; i < n; i++) {
		uint64_t t0 = now();

		if (write(s, &c, 1) != 1 || read(s, &c, 1) != 1)
			err(1, "round trip");
		t[i] = now() - t0;
		sum += t[i];
		if ((i & 127) == 0) {
			int here = sched_getcpu();

			if (here >= 0 && here < 64)
				at[here]++;
		}
		/* Outside the timed part: where the netisr thread is. */
		if (have && (i & 1023) == 0 && netisr(&cpu, &us) &&
		    cpu >= 0 && cpu < 64)
			nat[cpu]++;
	}
	getrusage(RUSAGE_SELF, &r1);
	cptimes(b1, i1);
	if (have)
		netisr(&cpu, &us1);
	close(s);
	kill(pid, SIGTERM);
	wait4(pid, &st, 0, &rc);
	qsort(t, n, sizeof(*t), cmp);
	printf("rr client=%d echo=%d p10 %ju p50 %ju p90 %ju p99 %ju mean %ju ns\n",
	    ccpu, ecpu, (uintmax_t)t[n / 10], (uintmax_t)t[n / 2],
	    (uintmax_t)t[n * 9 / 10], (uintmax_t)t[n * 99 / 100],
	    (uintmax_t)(sum / n));
	printf("  client per trip: vcsw %.2f ivcsw %.2f user %.0f sys %.0f ns\n",
	    (double)(r1.ru_nvcsw - r0.ru_nvcsw) / n,
	    (double)(r1.ru_nivcsw - r0.ru_nivcsw) / n,
	    ((r1.ru_utime.tv_sec - r0.ru_utime.tv_sec) * 1e9 +
	    (r1.ru_utime.tv_usec - r0.ru_utime.tv_usec) * 1e3) / n,
	    ((r1.ru_stime.tv_sec - r0.ru_stime.tv_sec) * 1e9 +
	    (r1.ru_stime.tv_usec - r0.ru_stime.tv_usec) * 1e3) / n);
	printf("  echo whole run (%d trips): vcsw %ld ivcsw %ld user %.0f sys %.0f ns/trip\n",
	    n + 2000, rc.ru_nvcsw, rc.ru_nivcsw,
	    (rc.ru_utime.tv_sec * 1e9 + rc.ru_utime.tv_usec * 1e3) / (n + 2000),
	    (rc.ru_stime.tv_sec * 1e9 + rc.ru_stime.tv_usec * 1e3) / (n + 2000));
	printf("  client on:");
	for (int i = 0; i < 64; i++)
		if (at[i] != 0)
			printf(" cpu%d=%d", i, at[i]);
	printf("\n  netisr");
	if (!have)
		printf(" not found");
	else {
		printf(" %.0f ns/trip, on:", (double)(us1 - us0) * 1e3 / n);
		for (int i = 0; i < 64; i++)
			if (nat[i] != 0)
				printf(" cpu%d=%d", i, nat[i]);
	}
	printf("\n  busy share of each CPU:");
	for (int i = 0; i < ncpu; i++) {
		long b = b1[i] - b0[i], t2 = b + i1[i] - i0[i];

		if (b * 20 > t2 && t2 > 0)
			printf(" cpu%d=%ld%%", i, b * 100 / t2);
	}
	printf("\n");
	return (0);
}
