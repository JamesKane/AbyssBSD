/* SPDX-License-Identifier: BSD-2-Clause */
/*
 * What mincore(2) says of pages that were read, written, or neither
 * (vm.mincore_mapped, the default). Runs on FreeBSD too.
 */
#include <sys/param.h>
#include <sys/mman.h>
#include <sys/wait.h>

#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define	NONE	0
#define	READ	(MINCORE_INCORE | MINCORE_REFERENCED | MINCORE_REFERENCED_OTHER)
#define	WRITTEN	(READ | MINCORE_MODIFIED | MINCORE_MODIFIED_OTHER)
#define	BIG	(2UL << 20)

static int failed;
static size_t pg;

static int
bits(const volatile char *p)
{
	char v;

	if (mincore(__DEVOLATILE(void *, p), pg, &v) != 0)
		return (-errno);
	return (v & ~MINCORE_SUPER & 0xff);
}

static void
is(const char *what, const volatile char *p, int want)
{
	int got = bits(p);

	if (got != want) {
		printf("mincore: %s: %#x, not %#x\n", what, got, want);
		failed = 1;
	}
}

static volatile char *
map(size_t len, int prot, int flags, int fd)
{
	void *p = mmap(NULL, len, prot, flags, fd, 0);

	if (p == MAP_FAILED) {
		printf("mincore: mmap: %s\n", strerror(errno));
		exit(1);
	}
	return (p);
}

/* Memory of its own, page by page. */
static void
anonymous(const char *how, int flags)
{
	volatile char *p = map(64 * pg, PROT_READ | PROT_WRITE, MAP_ANON | flags, -1);
	pid_t pid;
	int st;

	printf("mincore: %s\n", how);
	is("untouched", p, NONE);
	(void)p[0];
	is("read", p, READ);
	is("read, its neighbour", p + pg, NONE);
	p[0] = 1;
	is("read, then written", p, WRITTEN);
	p[20 * pg] = 1;
	is("written", p + 20 * pg, WRITTEN);
	(void)p[40 * pg];
	/* The kernel writes it. */
	if (getentropy(__DEVOLATILE(void *, p + 40 * pg), 16) != 0)
		failed = 1;
	is("read, then written by the kernel", p + 40 * pg, WRITTEN);
	(void)p[50 * pg];
	mprotect(__DEVOLATILE(void *, p), 64 * pg, PROT_READ);
	is("written, now read-only", p, READ);
	mprotect(__DEVOLATILE(void *, p), 64 * pg, PROT_READ | PROT_WRITE);
	(void)p[0];
	printf("mincore: writable again: %#x, never written %#x\n", bits(p), bits(p + 50 * pg));
	p[0] = 2;
	p[50 * pg] = 2;
	is("writable again, written", p, WRITTEN);
	is("writable again, first written", p + 50 * pg, WRITTEN);
	if ((pid = fork()) == 0) {
		printf("mincore: child has %#x\n", bits(p));
		(void)p[0];
		printf("mincore: child read it: %#x\n", bits(p));
		p[0] = 3;
		is("child wrote it", p, WRITTEN);
		fflush(stdout);
		_exit(failed);
	}
	waitpid(pid, &st, 0);
	if (st != 0)
		failed = 1;
	printf("mincore: parent after fork: %#x\n", bits(p));
	(void)p[0];
	printf("mincore: parent read it: %#x\n", bits(p));
	munmap(__DEVOLATILE(void *, p), 64 * pg);
}

/* A file's pages, and the ones mapped along with the one touched. */
static void
file(const char *how, int flags, int prot)
{
	char name[] = "/tmp/mincore.XXXXXX";
	char *buf = calloc(32, pg);
	volatile char *p;
	int fd = mkstemp(name);

	printf("mincore: %s\n", how);
	unlink(name);
	if (fd < 0 || write(fd, buf, 32 * pg) != (ssize_t)(32 * pg)) {
		printf("mincore: file: %s\n", strerror(errno));
		exit(1);
	}
	p = map(32 * pg, prot, flags, fd);
#ifdef __amd64__
	/* The hardware says there that it has not been used. */
	is("mapped ahead", p + 5 * pg, MINCORE_INCORE);
#endif
	(void)p[20 * pg];
	is("read", p + 20 * pg, READ);
	(void)p[21 * pg];
	is("next read", p + 21 * pg, READ);
	if (prot & PROT_WRITE) {
		p[20 * pg] = 1;
		is("written", p + 20 * pg, WRITTEN);
		is("next still read", p + 21 * pg, READ);
	}
	munmap(__DEVOLATILE(void *, p), 32 * pg);
	close(fd);
	free(buf);
}

static int
count(const volatile char *p, int want)
{
	char *v = malloc(BIG / pg);
	int n = 0;

	if (mincore(__DEVOLATILE(void *, p), BIG, v) != 0)
		return (-errno);
	for (size_t i = 0; i < BIG / pg; i++)
		n += (v[i] & want) == want;
	free(v);
	return (n);
}

/* 2 MiB, which one large page may map. */
static void
large(void)
{
	volatile char *m, *p;
	size_t i;

	m = map(3 * BIG, PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE, -1);
	p = (volatile char *)roundup2((uintptr_t)m, BIG);
	for (i = 0; i < BIG; i += pg)
		(void)p[i];
	printf("mincore: 2 MiB read: in core %d, modified %d, large %d\n", count(p, MINCORE_INCORE),
	    count(p, MINCORE_MODIFIED), count(p, MINCORE_PSIND(1)));
	if (count(p, READ) != (int)(BIG / pg) || count(p, MINCORE_MODIFIED) != 0) {
		printf("mincore: 2 MiB read\n");
		failed = 1;
	}
	p[5 * pg] = 1;
	is("one of 2 MiB written", p + 5 * pg, WRITTEN);
	printf("mincore: one written: modified %d, large %d\n", count(p, MINCORE_MODIFIED),
	    count(p, MINCORE_PSIND(1)));
	for (i = 0; i < BIG; i += pg)
		p[i] = 1;
	printf("mincore: all written: modified %d, large %d\n", count(p, MINCORE_MODIFIED),
	    count(p, MINCORE_PSIND(1)));
	if (count(p, WRITTEN) != (int)(BIG / pg)) {
		printf("mincore: 2 MiB written\n");
		failed = 1;
	}
}

static int
resident(const volatile char *p, size_t n)
{
	int in = 0;

	for (size_t i = 0; i < n; i++)
		in += (bits(p + i * pg) & MINCORE_INCORE) != 0;
	return (in);
}

/* Locked memory is there. */
static void
locked(void)
{
	char name[] = "/tmp/mincore.XXXXXX";
	volatile char *p, *q;
	int fd, n;

	p = map(64 * pg, PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE, -1);
	p[3 * pg] = 7;
	if (mlock(__DEVOLATILE(void *, p + pg), 40 * pg) != 0) {
		printf("mincore: mlock: %s\n", strerror(errno));
		failed = 1;
	}
	n = resident(p, 64);
	if (n != 40 || p[3 * pg] != 7) {
		printf("mincore: mlock of 40 pages left %d\n", n);
		failed = 1;
	}
	is("locked", p + 10 * pg, WRITTEN);
	munlock(__DEVOLATILE(void *, p + pg), 40 * pg);

	/* A page past the end of the file cannot be had; what was locked before stays so. */
	fd = mkstemp(name);
	unlink(name);
	if (ftruncate(fd, 4 * pg) != 0)
		failed = 1;
	q = map(8 * pg, PROT_READ, MAP_SHARED, fd);
	if (mlock(__DEVOLATILE(void *, q), 4 * pg) != 0 || resident(q, 4) != 4) {
		printf("mincore: mlock of a file: %d there\n", resident(q, 4));
		failed = 1;
	}
	if (mlock(__DEVOLATILE(void *, q), 8 * pg) != -1 || errno != ENOMEM) {
		printf("mincore: mlock past the end of a file\n");
		failed = 1;
	}
	munmap(__DEVOLATILE(void *, q), 8 * pg);

	if (mlockall(MCL_CURRENT) != 0) {
		printf("mincore: mlockall: %s\n", strerror(errno));
		failed = 1;
	}
	if ((n = resident(p, 64)) != 64) {
		printf("mincore: mlockall left %d of 64\n", n);
		failed = 1;
	}
	if (mlockall(MCL_FUTURE) != 0)
		failed = 1;
	q = map(16 * pg, PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE, -1);
	if ((n = resident(q, 16)) != 16) {
		printf("mincore: MCL_FUTURE: %d of 16\n", n);
		failed = 1;
	}
	q = map(16 * pg, PROT_NONE, MAP_ANON | MAP_PRIVATE, -1);
	if ((n = resident(q, 16)) != 0) {
		printf("mincore: MCL_FUTURE, no access: %d\n", n);
		failed = 1;
	}
	munlockall();
	close(fd);
}

int
main(void)
{
	setvbuf(stdout, NULL, _IOLBF, 0);
	pg = getpagesize();
	anonymous("private", MAP_PRIVATE);
	anonymous("shared", MAP_SHARED);
	file("file, shared", MAP_SHARED, PROT_READ | PROT_WRITE);
	file("file, private", MAP_PRIVATE, PROT_READ | PROT_WRITE);
	file("file, read-only", MAP_SHARED, PROT_READ);
	large();
	locked();
	printf("mincore: %s\n", failed ? "FAILED" : "ok");
	return (failed);
}
