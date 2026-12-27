/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * userstate: what the kernel makes of a program's addresses, and which
 * registers a new thread starts with, where that differs from one
 * architecture to the next: a copy of no bytes, a word that is not aligned,
 * an address with a tag in its top byte (arm64), and the thread pointer and
 * floating-point environment that thr_new(2) gives.
 *
 * Runs on FreeBSD too. Links with: -lthr
 *
 * Exits 0 when every check holds; prints what fails.
 */

#include <sys/param.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/sysctl.h>
#include <sys/thr.h>
#include <sys/umtx.h>
#include <sys/wait.h>

#include <errno.h>
#include <fcntl.h>
#include <fenv.h>
#include <poll.h>
#include <pthread.h>
#include <setjmp.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static int failures;

/* `r` is what a call returned; `want` the error it should have, 0 for none. */
static void
expect(const char *what, long r, int want)
{
	int got = r == -1 ? errno : 0;

	if (got != want) {
		printf("userstate: %s: got %d (%s), want %d\n", what, got,
		    strerror(got), want);
		failures++;
	}
}

#define	CHECK(cond, ...) do {						\
	if (!(cond)) {							\
		printf("userstate: " __VA_ARGS__);			\
		printf("\n");						\
		failures++;						\
	}								\
} while (0)

static int __unused
abyss(void)
{
	char v[256];
	size_t n = sizeof(v);

	return (sysctlbyname("kern.ident", v, &n, NULL, 0) == 0 &&
	    strncmp(v, "ABYSSBSD", 8) == 0);
}

/* A copy of nothing from an address outside the user half. */
static void
empty(void)
{
	/* amd64 checks the address first, arm64 the length. */
#ifdef __amd64__
	const int want = EFAULT;
#else
	const int want = 0;
#endif
	void *far = (void *)(uintptr_t)0xffff000000001000;

	expect("poll of nothing", poll(far, 0, 0), want);
	expect("poll of nothing at 0", poll(NULL, 0, 0), 0);
}

/* The calls that name a mapping, and one page of no mapping there can be. */
static void
outside(const char *where, void *p)
{
	const size_t page = getpagesize();
	char v[1];

	printf("userstate: %s\n", where);
	expect("mprotect", mprotect(p, page, PROT_READ), 0);
	expect("munmap", munmap(p, page), EINVAL);
	expect("madvise", madvise(p, page, MADV_FREE), EINVAL);
	expect("msync", msync(p, page, MS_SYNC), ENOMEM);
	expect("mincore", mincore(p, page, v), ENOMEM);
	expect("mlock", mlock(p, page), ENOMEM);
}

/* Single words at every offset in two 16-byte granules. */
static void
words(void)
{
	static _Alignas(64) unsigned char mem[128];
	char what[64];

	for (int off = 0; off < 32; off++) {
		void *p = mem + off;

		memset(mem, 0, sizeof(mem));
		/* A load: the word is 0 and not 1, so the wait ends at once. */
		snprintf(what, sizeof(what), "load at +%d", off);
		expect(what, _umtx_op(p, UMTX_OP_WAIT_UINT_PRIVATE, 1, NULL,
		    NULL), 0);
		snprintf(what, sizeof(what), "64-bit load at +%d", off);
		expect(what, _umtx_op(p, UMTX_OP_WAIT, 1, NULL, NULL), 0);
		/* A compare and swap: arm64's may need it aligned. */
		if (_umtx_op(p, UMTX_OP_MUTEX_TRYLOCK, 0, NULL, NULL) != 0) {
#if defined(__aarch64__) || defined(__riscv)
			if (errno == EFAULT && off % 4 != 0)
				continue;
#endif
			CHECK(0, "lock at +%d: %s", off, strerror(errno));
		} else {
			uint32_t owner;

			memcpy(&owner, p, sizeof(owner));
			CHECK(owner != 0, "lock at +%d: no owner", off);
		}
	}
}

/* thr_new(2)'s errors, and what it has stored by then. */
static void
thread_errors(void)
{
	static char stack[65536];
	long child = 0, parent = 0;
	struct thr_param p = {
		.start_func = (void (*)(void *))(uintptr_t)16,
		.stack_base = stack,
		.stack_size = sizeof(stack),
		.child_tid = &child,
		.parent_tid = &parent,
	};

	p.tls_base = (char *)(uintptr_t)0xffff000000001000;
	expect("thread pointer in the kernel", thr_new(&p, sizeof(p)), EINVAL);
	CHECK(child != 0 && parent == child,
	    "the ids are stored before the thread pointer is refused: %ld %ld",
	    child, parent);
	p.child_tid = (long *)(uintptr_t)8;
	expect("no place for the id either", thr_new(&p, sizeof(p)), EFAULT);
}

static void *
rounding(void *arg)
{
	*(int *)arg = fegetround();
	return (NULL);
}

/* amd64 gives a new thread its creator's floating-point environment. */
static void
thread_fp(void)
{
	pthread_t t;
	int got = -1;

	fesetround(FE_UPWARD);
	if (pthread_create(&t, NULL, rounding, &got) != 0)
		abort();
	pthread_join(t, NULL);
	fesetround(FE_TONEAREST);
#ifdef __riscv
	/* FreeBSD gives it what the creator had when that was last saved. */
	CHECK(got == FE_TONEAREST || got == FE_UPWARD, "a new thread rounds %#x",
	    got);
#elif defined(__amd64__)
	CHECK(got == FE_UPWARD, "a new thread rounds %#x", got);
#else
	/*
	 * arm64 means it to start afresh; stock 15.2 gives it what the creator
	 * had when it last left a CPU, so either may be seen there.
	 */
	CHECK(got == FE_TONEAREST || !abyss(), "a new thread rounds %#x", got);
#endif
}

#ifdef __aarch64__
#define	TAG(p, t)							\
	((void *)((uintptr_t)(p) | (uintptr_t)(t) << 56))

static sigjmp_buf jump;
static volatile uintptr_t got_addr;
static volatile int got_sig, got_code;

static void
on_fault(int sig, siginfo_t *si, void *uc)
{
	(void)uc;
	got_sig = sig;
	got_code = si->si_code;
	got_addr = (uintptr_t)si->si_addr;
	siglongjmp(jump, 1);
}

/* Reads and writes through a tagged pointer. */
static int
touch(volatile char *p)
{
	if (sigsetjmp(jump, 1) != 0)
		return (0);
	*p = 42;
	return (*p == 42);
}

/* A write that fills the pipe while its reader is late. */
static void
large(void *p, size_t len)
{
	static char in[65536];
	size_t got = 0;
	ssize_t n;
	int fd[2], st;

	if (len > sizeof(in) || pipe(fd) != 0)
		abort();
	fflush(stdout);
	if (fork() == 0) {
		close(fd[1]);
		while ((n = read(fd[0], in + got, sizeof(in) - got)) > 0)
			got += n;
		_exit(got == len ? 0 : 1);
	}
	close(fd[0]);
	expect("a large tagged write", write(fd[1], p, len), 0);
	close(fd[1]);
	wait(&st);
	CHECK(st == 0, "a large tagged write: the reader's status %#x", st);
}

/* This program's file. */
static const char *
self(void)
{
	static char path[MAXPATHLEN];
	int mib[] = { CTL_KERN, KERN_PROC, KERN_PROC_PATHNAME, -1 };
	size_t n = sizeof(path);

	if (sysctl(mib, 4, path, &n, NULL, 0) != 0)
		abort();
	return (path);
}

/*
 * Runs this program as one linked for FreeBSD 14, whose addresses' top bytes
 * count: a copy with another version in its note (NT_FREEBSD_ABI_TAG).
 */
static void
old_program(void)
{
	static const char owner[12] = "\1\0\0\0FreeBSD";
	static char path[] = "/tmp/userstate.XXXXXX";
	const int old = 1400097;
	char *file = NULL, *note = NULL;
	size_t len = 0;
	ssize_t r;
	int fd, st;

	if ((fd = open(self(), O_RDONLY)) < 0)
		abort();
	do {
		if ((file = realloc(file, len + 65536)) == NULL)
			abort();
		r = read(fd, file + len, 65536);
		len += r > 0 ? r : 0;
	} while (r > 0);
	close(fd);
	/* Its type, 1, then its owner's name, then the version. */
	for (size_t i = 0; i + 16 <= len && note == NULL; i += 4)
		if (memcmp(file + i, owner, sizeof(owner)) == 0)
			note = file + i + sizeof(owner);
	CHECK(note != NULL, "no version note in %s", self());
	if (note == NULL)
		return;
	memcpy(note, &old, sizeof(old));
	if ((fd = mkstemp(path)) < 0 || write(fd, file, len) != (ssize_t)len ||
	    fchmod(fd, 0755) != 0) {
		perror("userstate: the copy");
		failures++;
		return;
	}
	close(fd);
	free(file);
	fflush(stdout);
	if (fork() == 0) {
		execl(path, path, "old", NULL);
		_exit(127);
	}
	wait(&st);
	unlink(path);
	CHECK(st == 0, "as a program of FreeBSD 14: status %#x", st);
}

/* What that copy checks. */
static int
old_checks(void)
{
	static char mem[16];
	struct sigaction sa = { .sa_sigaction = on_fault,
	    .sa_flags = SA_SIGINFO };
	int fd[2];

	sigaction(SIGSEGV, &sa, NULL);
	sigaction(SIGBUS, &sa, NULL);
	if (pipe(fd) != 0)
		abort();
	CHECK(!touch(TAG(mem, 0x5a)) && got_sig == SIGSEGV &&
	    got_addr == (uintptr_t)TAG(mem, 0x5a),
	    "old: a tagged access: signal %d at %#lx", got_sig,
	    (unsigned long)got_addr);
	expect("old: write from a tagged buffer", write(fd[1], TAG(mem, 1), 8),
	    EFAULT);
	expect("old: write from a buffer", write(fd[1], mem, 8), 0);
	return (failures != 0);
}

static void
tags(void)
{
	static _Alignas(16) char mem[256];
	static const char path[] = "/dev/null";
	const size_t page = getpagesize();
	struct sigaction sa = { .sa_sigaction = on_fault,
	    .sa_flags = SA_SIGINFO };
	unsigned int *word = (unsigned int *)mem;
	char buf[8];
	char *map;
	int fd[2], fdf, st;

	sigaction(SIGSEGV, &sa, NULL);
	sigaction(SIGBUS, &sa, NULL);
	mem[0] = 1;
	CHECK(touch(TAG(mem, 0x5a)), "a tagged access: signal %d code %d at %#lx",
	    got_sig, got_code, (unsigned long)got_addr);
	CHECK(mem[0] == 42, "a tagged store went elsewhere");

	/* The kernel's accesses, of each kind. */
	if (pipe(fd) != 0)
		abort();
	memcpy(mem, "tagged!", 8);
	expect("write from a tagged buffer", write(fd[1], TAG(mem, 0xff), 8), 0);
	expect("read into a tagged buffer", read(fd[0], TAG(buf, 1), 8), 0);
	CHECK(memcmp(buf, "tagged!", 8) == 0, "the bytes differ");
	st = open(TAG(path, 0x80), O_RDONLY);
	expect("a tagged path", st, 0);
	close(st);
	*word = 0;
	expect("a tagged word", _umtx_op(TAG(word, 7), UMTX_OP_WAIT_UINT_PRIVATE,
	    1, NULL, NULL), 0);
	{
		static struct umutex m;

		expect("a tagged lock", _umtx_op(TAG(&m, 9),
		    UMTX_OP_MUTEX_TRYLOCK, 0, NULL, NULL), 0);
		CHECK((m.m_owner & ~UMUTEX_CONTESTED) != 0, "nobody has it");
	}
	/* The tag is not looked at, but the rest is. */
	expect("a tag on a hole", write(fd[1],
	    (void *)(uintptr_t)0x5a00000000001000, 8), EFAULT);
	expect("a tag beyond the user half", write(fd[1],
	    (void *)(uintptr_t)0x5a01000000000000, 8), EFAULT);
	expect("the kernel's half", write(fd[1],
	    (void *)(uintptr_t)0xffff000000001000, 8), EFAULT);

	/* A fault keeps the tag in what it reports. */
	map = mmap(NULL, 8 * page, PROT_NONE, MAP_ANON | MAP_PRIVATE, -1, 0);
	if (map == MAP_FAILED)
		abort();
	got_sig = 0;
	touch(TAG(map, 0x33));
	CHECK(got_sig == SIGSEGV && got_addr == (uintptr_t)TAG(map, 0x33),
	    "a fault at a tagged address: signal %d code %d at %#lx, not %p",
	    got_sig, got_code, (unsigned long)got_addr, TAG(map, 0x33));

	/* Pages not there yet, touched first by the program and the kernel. */
	mprotect(map, 8 * page, PROT_READ | PROT_WRITE);
	got_sig = 0;
	if (!touch(TAG(map, 0x44))) {
		printf("userstate: first touch through a tag: signal %d code %d"
		    " at %#lx\n", got_sig, got_code, (unsigned long)got_addr);
		/* 15.2 looks the page up tag and all; fixed after it. */
		if (abyss())
			failures++;
	}
	write(fd[1], "tagged?", 8);
	if (read(fd[0], TAG(map + page, 0x55), 8) != 8) {
		printf("userstate: first touch by the kernel: errno %d\n", errno);
		if (abyss())
			failures++;
	}

	/*
	 * From a file, across two pages that are not there: a file system
	 * that does not take faults has the pages brought in first.
	 */
	fdf = open(self(), O_RDONLY);
	if (fdf < 0 || read(fdf, TAG(map + 2 * page + 64, 0x77), page) !=
	    (ssize_t)page) {
		printf("userstate: a file's first touch: errno %d\n", errno);
		if (abyss())
			failures++;
	}
	close(fdf);

	/* The kernel holds a large write's pages: not there yet, too. */
	if (abyss())
		large(TAG(map + 4 * page, 0x66), 4 * page);

	/* The calls that name a mapping do not take one. */
	outside("a tagged address", TAG(map, 1));
	CHECK(touch(map), "the mapping is as it was");

	/* It goes with the program, and stays so in a child. */
	old_program();
	/* (The page is there and writable first, for 15.2's sake.) */
	mem[0] = 1;
	CHECK(touch(TAG(mem, 0x21)), "a tagged access after an old program's");
	fflush(stdout);
	switch (fork()) {
	case 0:
		mem[0] = 1;
		_exit(touch(TAG(mem, 0x11)) ? 0 : 1);
	case -1:
		abort();
	default:
		wait(&st);
		CHECK(st == 0, "a child's tagged access: status %#x", st);
	}
}
#endif

int
main(int argc, char **argv)
{
	(void)argv;
#ifdef __aarch64__
	if (argc > 1)
		return (old_checks());
#else
	(void)argc;
#endif
	empty();
	outside("an address in no half", (void *)(uintptr_t)0x0100000000000000);
	outside("the kernel's half", (void *)(uintptr_t)0xffff000000000000);
	/* Rounded up to pages, this length is 0; the next wraps around. */
	expect("mprotect of a length that rounds to 0",
	    mprotect((void *)(uintptr_t)getpagesize(), SIZE_MAX, PROT_NONE), 0);
	expect("mprotect past the last address",
	    mprotect((void *)(uintptr_t)getpagesize(),
	    -(size_t)getpagesize(), PROT_NONE), EINVAL);
	words();
	thread_errors();
	thread_fp();
#ifdef __aarch64__
	tags();
#endif
	if (failures == 0)
		printf("userstate: ok\n");
	return (failures != 0);
}
