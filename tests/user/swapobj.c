/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * swapobj: where vm.swap_reserved keeps what anonymous memory costs. The entry pays until its
 * memory has an object (at the first touch, or when the entry is clipped), and the object from
 * then on, for all of its size: unmapping part of a mapping gives back only what is unmapped
 * from the object's end, a mapping right after another joins its object, memory made writable
 * in part is paid for whole, and shared memory is paid for until its last mapper is gone. A
 * fork pays for the child's copy, and once more for the parent where written memory becomes
 * copy-on-write, which the parent gets back when it next writes there with no child left; a
 * clipped mapping's first piece is paid for again as an object of its own. Exits 0 when every
 * figure is the one FreeBSD 15.2 gives.
 *
 * The count is the whole system's, so a process that starts or exits meanwhile moves it: the
 * figures are taken again, up to ten times, until one pass has them all right.
 */

#include <sys/param.h>
#include <sys/mman.h>
#include <sys/sysctl.h>
#include <sys/wait.h>

#include <err.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define	MIB	(1024L * 1024)

static long base;

static long
reserved(void)
{
	uint64_t v = 0;
	size_t len = sizeof(v);

	sysctlbyname("vm.swap_reserved", &v, &len, NULL, 0);
	return ((long)v);
}

/* Wrong figures, told at the end of the pass: printing allocates, and would move the next. */
static struct {
	const char *what;
	long got, want;
} wrong[128];
static int failed;

/* What the program's own memory adds to the figures of the forks below. */
static long own;

static void
expect(const char *what, long kib)
{
	long got = (reserved() - base) / 1024;

	if (got != own + kib && failed < (int)nitems(wrong)) {
		wrong[failed].what = what;
		wrong[failed].got = got - own;
		wrong[failed].want = kib;
		failed++;
	}
}

/* 8 MiB of anonymous memory between guards, so that it joins no neighbor's object. */
static char *
fenced(void)
{
	char *g = mmap(NULL, 10 * MIB, PROT_NONE, MAP_GUARD, -1, 0);

	if (g == MAP_FAILED)
		err(1, "mmap guard");
	return (g + MIB);
}

static char *
anon(int prot, int flags)
{
	char *p = mmap(fenced(), 8 * MIB, prot, MAP_ANON | MAP_FIXED | flags, -1, 0);

	if (p == MAP_FAILED)
		err(1, "mmap");
	return (p);
}

static void
touch(char *p, long len)
{
	for (long i = 0; i < len; i += 4096)
		p[i] = 1;
}

/* Runs `child` in a forked process that then waits to be told to exit. */
static int to[2], from[2];

static pid_t
spawn(void (*child)(char *), char *p)
{
	pid_t pid;
	char c;

	pipe(to);
	pipe(from);
	pid = fork();
	if (pid < 0)
		err(1, "fork");
	if (pid == 0) {
		close(to[1]);
		close(from[0]);
		if (child != NULL)
			child(p);
		write(from[1], "x", 1);
		read(to[0], &c, 1);
		_exit(0);
	}
	close(to[0]);
	close(from[1]);
	read(from[0], &c, 1);
	return (pid);
}

static void
reap(pid_t pid)
{
	close(to[1]);
	close(from[0]);
	waitpid(pid, NULL, 0);
}

static void
child_unmap_head(char *p)
{
	munmap(p, 4 * MIB);
}

static void
child_touch_ends(char *p)
{
	p[0] = 9;
	p[6 * MIB] = 9;
}

/* 8 MiB unmapped in parts, untouched or touched: only the object's end gives anything back. */
static void
parts(int touched, int order)
{
	char *p = anon(PROT_READ | PROT_WRITE, MAP_PRIVATE);

	if (touched)
		touch(p, 8 * MIB);
	expect("mapped", 8192);
	switch (order) {
	case 0:
		munmap(p, 4 * MIB);
		expect("head first: head unmapped", 8192);
		munmap(p + 4 * MIB, 4 * MIB);
		expect("head first: tail unmapped", 0);
		break;
	case 1:
		munmap(p + 4 * MIB, 4 * MIB);
		expect("tail first: tail unmapped", 4096);
		munmap(p, 4 * MIB);
		expect("tail first: head unmapped", 0);
		break;
	case 2:
		munmap(p + 2 * MIB, 2 * MIB);
		expect("middle first: second 2M unmapped", 8192);
		munmap(p + 6 * MIB, 2 * MIB);
		expect("middle first: last 2M unmapped", 6144);
		munmap(p + 4 * MIB, 2 * MIB);
		expect("middle first: third 2M unmapped", 4096);
		munmap(p, 2 * MIB);
		expect("middle first: first 2M unmapped", 0);
		break;
	case 3:
		mprotect(p, 4 * MIB, PROT_READ);
		expect("mprotect: head read-only", 8192);
		mprotect(p, 4 * MIB, PROT_NONE);
		expect("mprotect: head no access", 8192);
		munmap(p + 4 * MIB, 4 * MIB);
		expect("mprotect: tail unmapped", 4096);
		munmap(p, 4 * MIB);
		expect("mprotect: head unmapped", 0);
		break;
	}
}

/* What a fork of the program as it is adds while the child lives, and leaves behind. */
static long kid, left;

/* A fork: the figures that follow are with a child alive. */
static pid_t
forked(void (*child)(char *), char *p)
{
	pid_t pid = spawn(child, p);

	own = left + kid;
	return (pid);
}

static void
gone(pid_t pid)
{
	reap(pid);
	own = left;
}

/* Private memory across forks: `pieces` 1, or 2 with a page unmapped in the middle. */
static void
copied(int touched, int pieces)
{
	char *p = anon(PROT_READ | PROT_WRITE, MAP_PRIVATE);
	/* With the page gone: what the pieces cost, and the first piece alone. */
	long all = pieces == 2 ? 8188 : 8192, split = pieces == 2 ? 4096 : 0;
	pid_t pid;

	if (touched)
		touch(p, 8 * MIB);
	if (pieces == 2)
		munmap(p + 4 * MIB, 4096);
	expect("private: mapped", 8192);
	pid = forked(NULL, p);
	/* The child's copy; for written memory one for the parent too, and the split. */
	expect("private: forked", 8192 + all + (touched ? all + split : 0));
	gone(pid);
	expect("private: child gone", 8192 + (touched ? all + split : 0));
	p[0] = 2;
	p[6 * MIB] = 2;
	/* Nobody else holds it: the parent's second payment goes back. */
	expect("private: parent wrote", 8192 + split);
	pid = forked(child_touch_ends, p);
	expect("private: forked, child wrote", 8192 + split + 2 * all);
	p[0] = 3;
	p[6 * MIB] = 3;
	expect("private: parent wrote beside the child", 8192 + split + 2 * all);
	gone(pid);
	/* The parent's copies take in what they were copied from. */
	expect("private: child gone", all);
	p[0] = 4;
	p[6 * MIB] = 4;
	expect("private: parent wrote", all);
	pid = forked(child_unmap_head, p);
	expect("private: forked, child unmapped head", 3 * all - 4096);
	gone(pid);
	expect("private: child gone", 2 * all);
	munmap(p, 8 * MIB);
	expect("private: parent unmapped", 0);
}

/* One pass over every figure. */
static void
pass(void)
{
	char *p, *q;
	pid_t pid;

	own = 0;
	base = reserved();
	for (int t = 0; t < 2; t++)
		for (int o = 0; o < 4; o++)
			parts(t, o);

	/* Memory costs nothing until it may be written, and stays paid for after. */
	p = anon(PROT_READ, MAP_PRIVATE);
	expect("anon PROT_READ", 0);
	mprotect(p, 8 * MIB, PROT_READ | PROT_WRITE);
	expect("anon PROT_READ: mprotect rw", 8192);
	mprotect(p, 8 * MIB, PROT_READ);
	expect("anon PROT_READ: mprotect r", 8192);
	munmap(p, 8 * MIB);
	expect("anon PROT_READ: unmapped", 0);

	/* Made writable in part, it is clipped, and its object is paid for whole. */
	p = anon(PROT_NONE, MAP_PRIVATE);
	mprotect(p, 4 * MIB, PROT_READ | PROT_WRITE);
	expect("anon PROT_NONE: head rw", 8192);
	mprotect(p + 4 * MIB, 4 * MIB, PROT_READ | PROT_WRITE);
	expect("anon PROT_NONE: tail rw", 8192);
	munmap(p, 8 * MIB);
	expect("anon PROT_NONE: unmapped", 0);

	/* A mapping right after another joins its object. */
	for (int t = 0; t < 2; t++) {
		p = fenced();
		p = mmap(p, 4 * MIB, PROT_READ | PROT_WRITE,
		    MAP_ANON | MAP_PRIVATE | MAP_FIXED, -1, 0);
		if (t)
			touch(p, 4 * MIB);
		expect("side by side: first", 4096);
		q = mmap(p + 4 * MIB, 4 * MIB, PROT_READ | PROT_WRITE,
		    MAP_ANON | MAP_PRIVATE | MAP_FIXED, -1, 0);
		expect("side by side: second", 8192);
		munmap(p, 4 * MIB);
		expect("side by side: first unmapped", 8192);
		munmap(q, 4 * MIB);
		expect("side by side: second unmapped", 0);
	}
	p = fenced();
	p = mmap(p, 4 * MIB, PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE | MAP_FIXED, -1, 0);
	touch(p, 4 * MIB);
	q = mmap(p + 4 * MIB, 4 * MIB, PROT_READ, MAP_ANON | MAP_PRIVATE | MAP_FIXED, -1, 0);
	expect("side by side: second read-only", 8192);
	munmap(q, 4 * MIB);
	expect("side by side: read-only unmapped", 4096);
	munmap(p, 4 * MIB);
	expect("side by side: first unmapped", 0);

	/*
	 * A fork with nothing of ours mapped: what the program itself costs. The first one
	 * leaves the parent's second payments behind; the next shows what a child adds.
	 */
	left = kid = 0;
	for (int i = 0; i < 2; i++) {
		pid = forked(NULL, NULL);
		gone(pid);
	}
	left = (reserved() - base) / 1024;
	pid = forked(NULL, NULL);
	kid = (reserved() - base) / 1024 - left;
	gone(pid);
	expect("plain fork: child gone", 0);
	pid = forked(NULL, NULL);
	expect("plain fork", 0);
	gone(pid);
	expect("plain fork: child gone", 0);

	/* Shared memory: a fork adds nothing, and it is paid for until both have let go. */
	for (int t = 0; t < 2; t++) {
		p = anon(PROT_READ | PROT_WRITE, t ? MAP_PRIVATE : MAP_SHARED);
		if (t)
			minherit(p, 8 * MIB, INHERIT_SHARE);
		expect("shared: mapped", 8192);
		pid = forked(NULL, p);
		expect("shared: forked", 8192);
		munmap(p, 8 * MIB);
		expect("shared: parent unmapped", 8192);
		gone(pid);
		expect("shared: child gone", 0);
	}
	p = anon(PROT_READ | PROT_WRITE, MAP_SHARED);
	touch(p, 8 * MIB);
	munmap(p, 4 * MIB);
	expect("shared touched: head unmapped", 8192);
	pid = forked(NULL, p);
	expect("shared touched: forked", 8192);
	gone(pid);
	expect("shared touched: child gone", 8192);
	munmap(p + 4 * MIB, 4 * MIB);
	expect("shared touched: tail unmapped", 0);

	copied(0, 1);
	copied(1, 1);
	copied(1, 2);
	pid = forked(NULL, NULL);
	expect("plain fork, at the end", 0);
	gone(pid);
	expect("end", 0);
}

int
main(void)
{
	for (int i = 1; i <= 10; i++) {
		failed = 0;
		pass();
		if (!failed) {
			printf("swapobj: ok (pass %d)\n", i);
			return (0);
		}
		for (int k = 0; k < failed; k++)
			printf("swapobj: %s: %ld KiB, expected %ld\n", wrong[k].what,
			    wrong[k].got, wrong[k].want);
		printf("swapobj: pass %d had wrong figures\n", i);
		sleep(1);
	}
	return (1);
}
