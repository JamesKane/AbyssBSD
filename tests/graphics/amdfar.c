/* SPDX-License-Identifier: BSD-2-Clause */
/* Video memory past the processor's window, on a Radeon with memory of its own.
 * Buffers there start as zeros, whoever had the memory before, and hold what a DMA engine copies
 * to them; one the program said it would never map is not mapped; another moves when it is, into
 * the window or, that being full, to system memory, with its contents, and the engines find it at
 * the same address; and so with another thread of the program giving the GPU work all the time.
 * One is shared; and one is as large as a buffer can be.
 *
 * cc -O2 -pthread -o amdfar amdfar.c
 * usage: amdfar [node]   (default /dev/dri/renderD128) */
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

struct gem_create { uint64_t size, align, domains, flags; };
struct gem_mmap { uint64_t offset; };
struct gem_close { uint32_t handle, pad; };
struct info { uint64_t ret; uint32_t size, query; uint32_t a0, a1, a2, a3; };
struct ctx { uint32_t op, flags, id, prio; };
struct gem_va { uint32_t handle, pad, op, flags; uint64_t va, off, size; };
struct cs { uint32_t ctx, list, nchunks, flags; uint64_t chunks; };
struct chunk { uint32_t id, len; uint64_t data; };
struct ib { uint32_t pad, flags; uint64_t va; uint32_t bytes, ip, inst, ring; };
struct prime { uint32_t handle, flags; int32_t fd; };
struct wait { uint64_t handle, timeout; uint32_t ip, inst, ring, ctx; };

#define CMD(n, t) _IOWR('d', 0x40 + (n), t)
#define CLOSE _IOW('d', 0x09, struct gem_close)
#define EXPORT _IOWR('d', 0x2d, struct prime)
#define MIB (1ull << 20)
#define SYSTEM 2
#define VIDEO 4
/* What is said of the processor's use of a buffer, and that it is this file's alone. */
#define NEEDED (1u << 0)
#define NEVER (1u << 1)
#define OWN (1u << 6)

#define COMMANDS 0x100000ull
#define THREADS 0x140000ull
#define STAGE 0x10000000ull
#define AT 0x40000000ull
#define SIZE (16 * MIB)
#define WORDS (SIZE / 4)

static int fd, bad;
/* A Southern Islands GPU, whose DMA engines take other commands, and are two. */
static int old;
static uint32_t ctx, stage_handle;
/* A buffer to name in the jobs' lists, or 0. */
static uint32_t listed;
static volatile uint32_t *commands, *stage;

static void
need(int ok, const char *what)
{
	if (ok)
		return;
	perror(what);
	exit(1);
}

static void
check(int ok, const char *what)
{
	printf("%s: %s\n", ok ? "ok" : "FAIL", what);
	bad |= !ok;
}

static double
now(void)
{
	struct timespec t;

	clock_gettime(CLOCK_MONOTONIC, &t);
	return ((double)t.tv_sec * 1e3 + (double)t.tv_nsec / 1e6);
}

static uint32_t
make(uint64_t size, uint64_t domain, uint64_t flags)
{
	struct gem_create g = { .size = size, .align = 65536, .domains = domain, .flags = flags };

	need(ioctl(fd, CMD(0x00, struct gem_create), &g) == 0, "GEM_CREATE");
	return ((uint32_t)g.size); /* the answer is in the first word */
}

/* `op` 1 maps, 2 unmaps. */
static void
address(uint32_t handle, uint32_t op, uint64_t va, uint64_t size)
{
	struct gem_va v = { .handle = handle, .op = op, .flags = 0xe, .va = va, .size = size };

	need(ioctl(fd, CMD(0x08, struct gem_va), &v) == 0, "GEM_VA");
}

static void
drop(uint32_t handle)
{
	struct gem_close c = { .handle = handle };

	need(ioctl(fd, CLOSE, &c) == 0, "GEM_CLOSE");
}

static volatile uint32_t *
map(uint32_t handle, uint64_t size)
{
	struct gem_mmap m = { .offset = handle };

	if (ioctl(fd, CMD(0x01, struct gem_mmap), &m) != 0)
		return (NULL);
	void *p = mmap(0, size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, (off_t)m.offset);
	need(p != MAP_FAILED, "mmap");
	return (p);
}

/* Runs `n` words of commands at `va` on a DMA engine, and waits. */
static void
run(uint64_t va, volatile uint32_t *p, uint32_t n, uint32_t ring)
{
	while (n % 8 != 0)
		p[n++] = old ? 0xf0000000 : 0;
	struct ib ib = { .va = va, .bytes = n * 4, .ip = 2, .ring = ring };
	struct { uint32_t handle, priority; } entry = { listed, 0 };
	struct { uint32_t op, list, count, size; uint64_t at; } bos = { ~0u, ~0u, 1, sizeof entry,
	    (uintptr_t)&entry };
	struct chunk ck[2] = { { 1, sizeof ib / 4, (uintptr_t)&ib },
	    { 6, sizeof bos / 4, (uintptr_t)&bos } };
	uint64_t chunks[2] = { (uintptr_t)&ck[0], (uintptr_t)&ck[1] };
	struct cs cs = { .ctx = ctx, .nchunks = listed != 0 ? 2 : 1, .chunks = (uintptr_t)chunks };
	need(ioctl(fd, CMD(0x04, struct cs), &cs) == 0, "CS");
	struct wait w = { .timeout = INT64_MAX, .ip = 2, .ring = ring, .ctx = ctx };
	memcpy(&w.handle, &cs, sizeof w.handle);
	need(ioctl(fd, CMD(0x09, struct wait), &w) == 0 && w.handle == 0, "WAIT_CS");
}

static void
copy(uint64_t from, uint64_t to, uint64_t bytes)
{
	uint32_t n = 0;

	for (uint64_t part; bytes > 0; from += part, to += part, bytes -= part) {
		part = bytes < 0xffff8 ? bytes : 0xffff8;
		if (old) {
			commands[n++] = 3u << 28 | 1u << 26 | (uint32_t)part;
			commands[n++] = (uint32_t)to;
			commands[n++] = (uint32_t)from;
			commands[n++] = (uint32_t)(to >> 32);
			commands[n++] = (uint32_t)(from >> 32);
			continue;
		}
		commands[n++] = 1;
		commands[n++] = (uint32_t)part - 1;
		commands[n++] = 0;
		commands[n++] = (uint32_t)from;
		commands[n++] = (uint32_t)(from >> 32);
		commands[n++] = (uint32_t)to;
		commands[n++] = (uint32_t)(to >> 32);
	}
	run(COMMANDS, commands, n, old);
}

static uint32_t
pattern(uint64_t i, uint32_t salt)
{
	return ((uint32_t)i * 0x9e3779b1u ^ salt);
}

/* How many of the words are not the pattern of `salt`, or zero if there is none. */
static uint64_t
wrong(volatile uint32_t *p, uint32_t salt)
{
	uint64_t n = 0;

	for (uint64_t i = 0; i < WORDS; i++)
		n += p[i] != (salt == 0 ? 0 : pattern(i, salt));
	return (n);
}

/* Has the GPU write the pattern to `va`. */
static void
fill(uint64_t va, uint32_t salt)
{
	for (uint64_t i = 0; i < WORDS; i++)
		stage[i] = pattern(i, salt);
	copy(STAGE, va, SIZE);
}

/* And what is there. */
static uint64_t
wrong_at(uint64_t va, uint32_t salt)
{
	memset((void *)(uintptr_t)stage, 0x5a, SIZE);
	copy(va, STAGE, SIZE);
	return (wrong(stage, salt));
}

/* A buffer nothing is said of, which is far for its size: written by the GPU, mapped, and then
 * written by both. */
static int
moved(uint32_t salt)
{
	uint32_t h = make(SIZE, VIDEO, OWN);

	address(h, 1, AT, SIZE);
	fill(AT, salt);
	double start = now();
	volatile uint32_t *p = map(h, SIZE);
	need(p != NULL, "GEM_MMAP of a buffer to be moved");
	double took = now() - start;
	uint64_t held = wrong(p, salt);
	/* The engines are at the same memory as the processor, by the address they had. */
	fill(AT, ~salt);
	uint64_t by_gpu = wrong(p, ~salt);
	p[WORDS - 1] = 0x600d;
	(void)p[WORDS - 1];
	copy(AT + SIZE - 4096, STAGE, 4096);
	int ok = held == 0 && by_gpu == 0 && stage[1023] == 0x600d;
	if (!ok || salt < 16)
		printf("  moved in %.1f ms; wrong words: %llu held, %llu by the GPU, last %#x\n", took,
		    (unsigned long long)held, (unsigned long long)by_gpu, stage[1023]);
	munmap((void *)(uintptr_t)p, SIZE);
	address(h, 2, AT, SIZE);
	drop(h);
	return (ok);
}

static atomic_int enough;
static atomic_ullong jobs;

/* Gives the GPU work until told not to: words of its own. */
static void *
busy(void *arg)
{
	volatile uint32_t *p = arg;

	for (uint32_t n = 1; !atomic_load(&enough); n++) {
		p[0] = old ? 2u << 28 | 1 : 2;
		p[1] = (uint32_t)THREADS + 4096 - 4;
		p[2] = 0;
		p[3] = old ? n : 0;
		p[4] = n;
		run(THREADS, p, old ? 4 : 5, 0);
		if (p[1023] != n) {
			printf("FAIL: the other thread's word is %#x, not %#x\n", p[1023], n);
			bad = 1;
			break;
		}
		atomic_fetch_add(&jobs, 1);
	}
	return (NULL);
}

static void
heaps(void)
{
	uint64_t h[3] = { 0 };
	struct info in = { .ret = (uintptr_t)h, .size = sizeof h, .query = 0x14 };

	need(ioctl(fd, CMD(0x05, struct info), &in) == 0, "INFO");
	printf("video memory %llu MiB, %llu of it in the window; system %llu MiB\n",
	    (unsigned long long)(h[0] / MIB), (unsigned long long)(h[1] / MIB),
	    (unsigned long long)(h[2] / MIB));
	uint32_t device[110];
	in = (struct info){ .ret = (uintptr_t)device, .size = sizeof device, .query = 0x16 };
	need(ioctl(fd, CMD(0x05, struct info), &in) == 0, "INFO");
	old = device[4] == 110; /* the family */
	check(h[0] > 4096 * MIB && h[1] < 256 * MIB, "most video memory is past the window");
}

static void
shared(void)
{
	uint32_t h = make(SIZE, VIDEO, NEVER);
	struct prime p = { .handle = h, .flags = 2 /* DRM_RDWR */, .fd = -1 };

	address(h, 1, AT, SIZE);
	/* A buffer that can be shared is used by the jobs that list it. */
	listed = h;
	fill(AT, 0x5a4ed);
	need(ioctl(fd, EXPORT, &p) == 0, "PRIME_HANDLE_TO_FD");
	volatile uint32_t *seen = mmap(0, SIZE, PROT_READ, MAP_SHARED, p.fd, 0);
	if (seen == MAP_FAILED)
		check(errno == EPERM && wrong_at(AT, 0x5a4ed) == 0,
		    "shared where it is, and not to be mapped");
	else {
		uint64_t held = wrong(seen, 0x5a4ed);
		fill(AT, 0x5a4ee);
		check(held == 0 && wrong(seen, 0x5a4ee) == 0, "shared from system memory");
		munmap((void *)(uintptr_t)seen, SIZE);
	}
	listed = 0;
	close(p.fd);
	address(h, 2, AT, SIZE);
	drop(h);
}

int
main(int argc, char **argv)
{
	const char *node = argc > 1 ? argv[1] : "/dev/dri/renderD128";
	uint32_t h, window[16];
	pthread_t thread;

	setvbuf(stdout, NULL, _IOLBF, 0);
	fd = open(node, O_RDWR);
	need(fd >= 0, node);
	heaps();
	struct ctx c = { .op = 1 };
	need(ioctl(fd, CMD(0x02, struct ctx), &c) == 0, "CTX");
	ctx = c.op;
	h = make(4096, SYSTEM, NEEDED);
	address(h, 1, COMMANDS, 4096);
	commands = map(h, 4096);
	h = make(4096, SYSTEM, NEEDED);
	address(h, 1, THREADS, 4096);
	volatile uint32_t *words = map(h, 4096);
	stage_handle = make(SIZE, SYSTEM, NEEDED);
	address(stage_handle, 1, STAGE, SIZE);
	stage = map(stage_handle, SIZE);
	need(commands != NULL && words != NULL && stage != NULL, "GEM_MMAP");

	/* Twice: the second is likely where the first was. */
	for (int i = 0; i < 2; i++) {
		h = make(SIZE, VIDEO, OWN | NEVER);
		address(h, 1, AT, SIZE);
		check(wrong_at(AT, 0) == 0, "starts as zeros");
		fill(AT, 0xfa4);
		check(wrong_at(AT, 0xfa4) == 0, "holds what the GPU wrote");
		check(map(h, SIZE) == NULL && errno == EPERM, "is not mapped");
		address(h, 2, AT, SIZE);
		drop(h);
	}
	check(moved(1), "moves into the window");
	shared();

	atomic_store(&enough, 0);
	need(pthread_create(&thread, NULL, busy, (void *)(uintptr_t)words) == 0, "pthread_create");
	int ok = 1;
	double start = now();
	for (uint32_t i = 0; i < 20; i++)
		ok &= moved(0x100 + i);
	double took = now() - start;
	atomic_store(&enough, 1);
	pthread_join(thread, NULL);
	printf("  20 moves in %.0f ms beside %llu jobs\n", took, (unsigned long long)atomic_load(&jobs));
	check(ok, "moves beside another thread's jobs");

	/* What does not fit in the window goes to system memory at once. */
	for (int i = 0; i < 16; i++)
		window[i] = make(SIZE, VIDEO, OWN | NEEDED);
	check(moved(2), "moves to system memory, the window being full");
	shared();
	for (int i = 0; i < 16; i++)
		drop(window[i]);

	start = now();
	h = make(1024 * MIB, VIDEO, OWN | NEVER);
	printf("  1 GiB made and cleared in %.1f ms\n", now() - start);
	address(h, 1, AT, 1024 * MIB);
	check(wrong_at(AT + 1008 * MIB, 0) == 0, "the end of 1 GiB starts as zeros");
	fill(AT, 3);
	fill(AT + 1008 * MIB, 4);
	check(wrong_at(AT, 3) == 0 && wrong_at(AT + 1008 * MIB, 4) == 0, "1 GiB holds both its ends");
	address(h, 2, AT, 1024 * MIB);
	drop(h);
	printf("amdfar: %s\n", bad ? "FAIL" : "PASS");
	return (bad);
}
