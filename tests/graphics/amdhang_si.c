/* SPDX-License-Identifier: BSD-2-Clause */
/* Hangs a Southern Islands GPU on purpose (docs/graphics/southern-islands.md §14): a job on the graphics ring
 * waits for a word of memory that never gets its value. Says after how long the wait for the job
 * came back, and what three contexts are told of the reset: its own, one with a job behind it, and
 * one that had no work. Then, with the file and the buffer they had: the first two are refused, the
 * idle one's job writes to memory, and so does a new one's. Exits with 0 if all that is so, and if
 * the reset left a buffer in video memory as it was.
 *
 * cc -O2 -o amdhang_si amdhang_si.c
 * usage: amdhang_si node   (no default: see that it is the right GPU's) */
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <err.h>
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <time.h>

struct gem_create { uint64_t size, align, domains, flags; };
struct gem_mmap { uint64_t offset; };
struct info { uint64_t ret; uint32_t size, query; uint32_t a0, a1, a2, a3; };
struct ctx { uint32_t op, flags, id, prio; };
struct ctx_state { uint64_t flags; uint32_t hangs, reset_status; };
struct gem_va { uint32_t handle, pad, op, flags; uint64_t va, off, size; };
struct cs { uint32_t ctx, list, nchunks, flags; uint64_t chunks; };
struct chunk { uint32_t id, len; uint64_t data; };
struct ib { uint32_t pad, flags; uint64_t va; uint32_t bytes, ip, inst, ring; };
struct wait { uint64_t handle, timeout; uint32_t ip, inst, ring, ctx; };

#define CMD(n, t) _IOWR('d', 0x40 + (n), t)
#define AT 0x100000ull

static double
now(void)
{
	struct timespec t;

	clock_gettime(CLOCK_MONOTONIC, &t);
	return (t.tv_sec + t.tv_nsec / 1e9);
}

static uint32_t
context(int fd)
{
	struct ctx c = { .op = 1 };

	if (ioctl(fd, CMD(0x02, struct ctx), &c) != 0)
		err(1, "CTX");
	return (c.op); /* the answer is in the first word */
}

/* What `ctx` is told: 1 a reset, 2 video memory lost, 4 guilty. */
static unsigned long long
told(int fd, uint32_t ctx)
{
	union { struct ctx in; struct ctx_state out; } q = { .in = { .op = 4, .id = ctx } };

	if (ioctl(fd, CMD(0x02, struct ctx), &q) != 0)
		err(1, "the context's state");
	return (q.out.flags);
}

/* Has `ctx` run the eight dwords at AT on the graphics ring. 0, or the error. */
static int
submit(int fd, uint32_t ctx, uint64_t *job)
{
	struct ib ib = { .va = AT, .bytes = 32 };
	struct chunk ck = { .id = 1, .len = sizeof ib / 4, .data = (uintptr_t)&ib };
	uint64_t chunks[1] = { (uintptr_t)&ck };
	struct cs cs = { .ctx = ctx, .nchunks = 1, .chunks = (uintptr_t)chunks };

	if (ioctl(fd, CMD(0x04, struct cs), &cs) != 0)
		return (errno);
	memcpy(job, &cs, sizeof *job);
	return (0);
}

/* A buffer of `size` bytes in `domain`, 2 system or 4 video memory, for the processor too. */
static volatile uint32_t *
buffer(int fd, uint32_t domain, uint64_t size, uint32_t *handle)
{
	struct gem_create g = { .size = size, .align = 4096, .domains = domain, .flags = 1 };

	if (ioctl(fd, CMD(0x00, struct gem_create), &g) != 0)
		err(1, "GEM_CREATE");
	*handle = (uint32_t)g.size;
	struct gem_mmap m = { .offset = *handle };
	if (ioctl(fd, CMD(0x01, struct gem_mmap), &m) != 0)
		err(1, "GEM_MMAP");
	void *p = mmap(0, size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, (off_t)m.offset);
	if (p == MAP_FAILED)
		err(1, "mmap");
	return (p);
}

/* What is written at every 64th byte of the one in video memory. */
#define VIDEO (16u << 20)
#define PATTERN(at) ((at) * 0x9e3779b1u ^ 0x5a5a1234u)

int
main(int argc, char **argv)
{
	uint32_t dev[128] = { 0 };
	int fd;

	setvbuf(stdout, NULL, _IOLBF, 0);
	if (argc != 2)
		errx(1, "usage: amdhang_si node");
	if ((fd = open(argv[1], O_RDWR)) < 0)
		err(1, "%s", argv[1]);
	struct info in = { .ret = (uintptr_t)dev, .size = sizeof dev, .query = 0x16 };
	if (ioctl(fd, CMD(0x05, struct info), &in) != 0)
		err(1, "INFO");
	if (dev[4] != 110)
		errx(1, "family %u is not Southern Islands", dev[4]);
	const uint32_t ctx = context(fd), behind = context(fd), idle = context(fd);
	uint32_t handle, video_handle;
	volatile uint32_t *p = buffer(fd, 2, 4096, &handle);
	volatile uint32_t *video = buffer(fd, 4, VIDEO, &video_handle);
	uint32_t before = 0, kept = 0;
	for (uint32_t at = 0; at < VIDEO / 4; at += 16)
		video[at] = PATTERN(at);
	for (uint32_t at = 0; at < VIDEO / 4; at += 16)
		before += video[at] == PATTERN(at);
	struct gem_va v = { .handle = handle, .op = 1, .flags = 0xe, .va = AT, .size = 4096 };
	if (ioctl(fd, CMD(0x08, struct gem_va), &v) != 0)
		err(1, "GEM_VA");
	/* WAIT_REG_MEM: until the word in memory equals the value. It stays 0. */
	const uint64_t word = AT + 0x800;
	const uint32_t packet[8] = { 0xc0053c00, 3 | 1 << 4, (uint32_t)word,
	    (uint32_t)(word >> 32), 0xdeadbeef, 0xffffffff, 0x10, 0x80000000 };
	p[0x200] = 0;
	for (int i = 0; i < 8; i++)
		p[i] = packet[i];
	uint64_t job, next;
	if ((errno = submit(fd, ctx, &job)) != 0 || (errno = submit(fd, behind, &next)) != 0)
		err(1, "CS");
	struct wait w = { .handle = job, .timeout = INT64_MAX, .ctx = ctx };
	printf("the job that hangs is given; waiting\n");
	double began = now();
	int failed = ioctl(fd, CMD(0x09, struct wait), &w);
	int why = errno;
	printf("the wait came back after %.1f s: %s, status %llu\n", now() - began,
	    failed != 0 ? strerror(why) : "no error", (unsigned long long)w.handle);
	began = now();
	/* 1: there was a reset, 2: video memory was lost, 4: it was to blame. */
	const unsigned long long hung = told(fd, ctx), cut = told(fd, behind), other = told(fd, idle);
	printf("contexts, after %.1f s more: the one that hung %#llx, the one behind it %#llx, "
	    "the idle one %#llx\n", now() - began, hung, cut, other);
	int bad = hung != 5 || cut != 1 || other != 1;
	for (uint32_t at = 0; at < VIDEO / 4; at += 16)
		kept += video[at] == PATTERN(at);
	printf("video memory: of %u words written, %u were there before the reset and %u after it\n",
	    VIDEO / 64, before, kept);
	bad |= kept != before;
	/* WRITE_DATA: a word of memory, by the command processor. */
	const uint32_t write[8] = { 0xc0033700, 1 << 8 | 1 << 20, (uint32_t)word,
	    (uint32_t)(word >> 32), 0x600dcafe, 0x80000000, 0x80000000, 0x80000000 };
	for (int i = 0; i < 8; i++)
		p[i] = write[i];
	const uint32_t all[4] = { ctx, behind, idle, context(fd) };
	const char *names[4] = { "the one that hung", "the one behind it", "the idle one", "a new one" };
	for (int i = 0; i < 4; i++) {
		p[0x200] = 0;
		int e = submit(fd, all[i], &job);
		printf("a job of %s: %s", names[i], e != 0 ? strerror(e) : "taken");
		if (e == 0) {
			w = (struct wait){ .handle = job, .timeout = INT64_MAX, .ctx = all[i] };
			if (ioctl(fd, CMD(0x09, struct wait), &w) != 0)
				err(1, "WAIT_CS");
			printf(", memory: %#x", p[0x200]);
		}
		printf("\n");
		bad |= e != (i < 2 ? ECANCELED : 0) || p[0x200] != (i < 2 ? 0 : 0x600dcafe);
	}
	bad |= told(fd, all[3]) != 0;
	printf("%s\n", bad ? "FAILED" : "OK");
	return (bad);
}
