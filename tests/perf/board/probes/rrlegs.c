// SPDX-License-Identifier: BSD-2-Clause
/*
 * rrlegs CLIENT ECHO N MODE: the round trip of rrprobe, each leg timed.
 * MODE 0: the echo blocks in read; 1: it polls with non-blocking reads.
 * a: client's write called -> echo's read returned
 * b: echo's read returned -> echo's write returned
 * c: echo's write returned -> client's read returned
 * w: client's write, call to return
 */
#include <sys/param.h>
#include <sys/cpuset.h>
#include <sys/mman.h>
#include <sys/resource.h>
#include <sys/socket.h>
#include <sys/wait.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <err.h>
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#define	PORT	5312
static uint64_t *er, *ew;
static int mode;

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
	int64_t x = *(const int64_t *)a, y = *(const int64_t *)b;

	return ((x > y) - (x < y));
}

static void
echo(int cpu)
{
	struct sockaddr_in a;
	int l, s, one = 1;
	char c;
	ssize_t r;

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
	if (mode == 1)
		fcntl(s, F_SETFL, O_NONBLOCK);
	for (int i = 0;; i++) {
		while ((r = read(s, &c, 1)) < 0 && errno == EAGAIN)
			;
		if (r != 1)
			break;
		er[i] = now();
		if (write(s, &c, 1) != 1)
			break;
		ew[i] = now();
	}
	_exit(0);
}

static void
show(const char *name, int64_t *v, int n)
{
	qsort(v, n, sizeof(*v), cmp);
	printf("  %s p10 %jd p50 %jd p90 %jd\n", name, (intmax_t)v[n / 10],
	    (intmax_t)v[n / 2], (intmax_t)v[n * 9 / 10]);
}

int
main(int argc, char **argv)
{
	struct sockaddr_in a;
	struct rusage rc;
	uint64_t *cw, *cx, *cr;
	int64_t *v;
	int n, s = -1, one = 1, st, skip = 2000;
	pid_t pid;
	char c = 0;

	if (argc != 5)
		errx(2, "usage: rrlegs CLIENT ECHO N MODE");
	n = atoi(argv[3]) + skip;
	mode = atoi(argv[4]);
	er = mmap(NULL, 2 * n * sizeof(*er), PROT_READ | PROT_WRITE,
	    MAP_ANON | MAP_SHARED, -1, 0);
	if (er == MAP_FAILED)
		err(1, "mmap");
	ew = er + n;
	memset(er, 0, 2 * n * sizeof(*er));
	cw = calloc(3 * n, sizeof(*cw));
	cx = cw + n;
	cr = cx + n;
	v = calloc(n, sizeof(*v));
	if ((pid = fork()) < 0)
		err(1, "fork");
	if (pid == 0)
		echo(atoi(argv[2]));
	pin(atoi(argv[1]));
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
	for (int i = 0; i < n; i++) {
		cw[i] = now();
		if (write(s, &c, 1) != 1)
			err(1, "write");
		cx[i] = now();
		if (read(s, &c, 1) != 1)
			err(1, "read");
		cr[i] = now();
	}
	close(s);
	kill(pid, SIGTERM);
	wait4(pid, &st, 0, &rc);
	printf("legs client=%s echo=%s mode=%d: echo vcsw/trip %.2f\n", argv[1],
	    argv[2], mode, (double)rc.ru_nvcsw / n);
	n -= skip;
#define	LEG(name, e) do {					\
	for (int i = 0; i < n; i++) {				\
		int j = i + skip;				\
		v[i] = (int64_t)(e);				\
	}							\
	show(name, v, n);					\
} while (0)
	LEG("trip", cr[j] - cw[j]);
	LEG("a client write call -> echo read ret ", er[j] - cw[j]);
	LEG("b echo read ret -> echo write ret    ", ew[j] - er[j]);
	LEG("c echo write ret -> client read ret  ", (int64_t)cr[j] - (int64_t)ew[j]);
	LEG("w client write call -> ret           ", cx[j] - cw[j]);
	LEG("x echo write ret -> next client write", (int64_t)cw[j + 1 < n + skip ? j + 1 : j] - (int64_t)ew[j]);
	return (0);
}
