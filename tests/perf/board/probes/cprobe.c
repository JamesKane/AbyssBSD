// SPDX-License-Identifier: BSD-2-Clause
/*
 * cprobe CLIENT PEER [N]: tcp.connect.lo by its parts. N times: socket,
 * connect to a listener on 127.0.0.1 that sends one byte and closes, read
 * that byte, close. CLIENT and PEER are CPUs, or -1 for wherever the
 * scheduler puts that side. Prints each call's median, each side's context
 * switches and CPU time per connection, and each CPU's busy share.
 */
#include <sys/param.h>
#include <sys/cpuset.h>
#include <sys/resource.h>
#include <sys/socket.h>
#include <sys/sysctl.h>
#include <sys/wait.h>
#include <netinet/in.h>
#include <err.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#define	PORT	5315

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

	clock_gettime(CLOCK_MONOTONIC_PRECISE, &ts);
	return ((uint64_t)ts.tv_sec * 1000000000ULL + (uint64_t)ts.tv_nsec);
}

static int
cmp(const void *a, const void *b)
{
	uint64_t x = *(const uint64_t *)a, y = *(const uint64_t *)b;

	return ((x > y) - (x < y));
}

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

static double
ns(const struct timeval *a, const struct timeval *b)
{
	return ((b->tv_sec - a->tv_sec) * 1e9 + (b->tv_usec - a->tv_usec) * 1e3);
}

int
main(int argc, char **argv)
{
	struct sockaddr_in a;
	struct rusage r0, r1, rc;
	uint64_t *t[5];
	static const char *name[5] = { "socket", "connect", "read", "close", "all" };
	long b0[64], i0[64], b1[64], i1[64];
	int n = 20000, l, one = 1, st, ncpu;
	pid_t pid;
	char c = 0;

	if (argc < 3)
		errx(2, "usage: cprobe CLIENT PEER [N]");
	if (argc > 3)
		n = atoi(argv[3]);
	for (int k = 0; k < 5; k++)
		if ((t[k] = calloc(n, sizeof(uint64_t))) == NULL)
			err(1, "calloc");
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
	if (listen(l, 128) != 0)
		err(1, "listen");
	if ((pid = fork()) < 0)
		err(1, "fork");
	if (pid == 0) {
		signal(SIGPIPE, SIG_IGN);
		pin(atoi(argv[2]));
		for (;;) {
			int s = accept(l, NULL, NULL);

			if (s < 0)
				err(1, "accept");
			(void)write(s, &c, 1);
			close(s);
		}
	}
	close(l);
	pin(atoi(argv[1]));
	for (int i = -500; i < n; i++) {
		uint64_t t0, t1, t2, t3, t4;
		int s;

		if (i == 0) {
			ncpu = cptimes(b0, i0);
			getrusage(RUSAGE_SELF, &r0);
		}
		t0 = now();
		if ((s = socket(AF_INET, SOCK_STREAM, 0)) < 0)
			err(1, "socket");
		t1 = now();
		if (connect(s, (struct sockaddr *)&a, sizeof(a)) != 0)
			err(1, "connect");
		t2 = now();
		if (read(s, &c, 1) != 1)
			err(1, "greeting");
		t3 = now();
		close(s);
		t4 = now();
		if (i >= 0) {
			t[0][i] = t1 - t0;
			t[1][i] = t2 - t1;
			t[2][i] = t3 - t2;
			t[3][i] = t4 - t3;
			t[4][i] = t4 - t0;
		}
	}
	getrusage(RUSAGE_SELF, &r1);
	cptimes(b1, i1);
	kill(pid, SIGTERM);
	wait4(pid, &st, 0, &rc);
	printf("connect client=%s peer=%s:", argv[1], argv[2]);
	for (int k = 0; k < 5; k++) {
		qsort(t[k], n, sizeof(uint64_t), cmp);
		printf(" %s %ju", name[k], (uintmax_t)t[k][n / 2]);
	}
	printf(" ns (medians)\n");
	printf("  client per connection: vcsw %.2f ivcsw %.2f user %.0f sys %.0f ns\n",
	    (double)(r1.ru_nvcsw - r0.ru_nvcsw) / n,
	    (double)(r1.ru_nivcsw - r0.ru_nivcsw) / n,
	    ns(&r0.ru_utime, &r1.ru_utime) / n, ns(&r0.ru_stime, &r1.ru_stime) / n);
	printf("  peer whole run (%d): vcsw %.2f ivcsw %.2f user %.0f sys %.0f ns each\n",
	    n + 500, (double)rc.ru_nvcsw / (n + 500),
	    (double)rc.ru_nivcsw / (n + 500),
	    (rc.ru_utime.tv_sec * 1e9 + rc.ru_utime.tv_usec * 1e3) / (n + 500),
	    (rc.ru_stime.tv_sec * 1e9 + rc.ru_stime.tv_usec * 1e3) / (n + 500));
	printf("  busy share of each CPU:");
	for (int i = 0; i < ncpu; i++) {
		long b = b1[i] - b0[i], all = b + i1[i] - i0[i];

		if (b * 20 > all && all > 0)
			printf(" cpu%d=%ld%%", i, b * 100 / all);
	}
	printf("\n");
	return (0);
}
