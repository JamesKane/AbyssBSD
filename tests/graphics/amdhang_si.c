/* SPDX-License-Identifier: BSD-2-Clause */
/* Hangs a Southern Islands GPU on purpose (docs/GRAPHICS.md 18.40): a job on the graphics ring
 * waits for a word of memory that never gets its value. Says after how long the wait for the job
 * came back, and what the context is told of the reset.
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
	struct ctx c = { .op = 1 };
	if (ioctl(fd, CMD(0x02, struct ctx), &c) != 0)
		err(1, "CTX");
	uint32_t ctx = c.op; /* the answer is in the first word */
	struct gem_create g = { .size = 4096, .align = 4096, .domains = 2, .flags = 1 };
	if (ioctl(fd, CMD(0x00, struct gem_create), &g) != 0)
		err(1, "GEM_CREATE");
	uint32_t handle = (uint32_t)g.size;
	struct gem_va v = { .handle = handle, .op = 1, .flags = 0xe, .va = AT, .size = 4096 };
	if (ioctl(fd, CMD(0x08, struct gem_va), &v) != 0)
		err(1, "GEM_VA");
	struct gem_mmap m = { .offset = handle };
	if (ioctl(fd, CMD(0x01, struct gem_mmap), &m) != 0)
		err(1, "GEM_MMAP");
	volatile uint32_t *p = mmap(0, 4096, PROT_READ | PROT_WRITE, MAP_SHARED, fd, (off_t)m.offset);
	if (p == MAP_FAILED)
		err(1, "mmap");
	/* WAIT_REG_MEM: until the word in memory equals the value. It stays 0. */
	const uint64_t word = AT + 0x800;
	const uint32_t packet[8] = { 0xc0053c00, 3 | 1 << 4, (uint32_t)word,
	    (uint32_t)(word >> 32), 0xdeadbeef, 0xffffffff, 0x10, 0x80000000 };
	p[0x200] = 0;
	for (int i = 0; i < 8; i++)
		p[i] = packet[i];
	struct ib ib = { .va = AT, .bytes = sizeof packet };
	struct chunk ck = { .id = 1, .len = sizeof ib / 4, .data = (uintptr_t)&ib };
	uint64_t chunks[1] = { (uintptr_t)&ck };
	struct cs cs = { .ctx = ctx, .nchunks = 1, .chunks = (uintptr_t)chunks };
	if (ioctl(fd, CMD(0x04, struct cs), &cs) != 0)
		err(1, "CS");
	struct wait w = { .timeout = INT64_MAX, .ctx = ctx };
	memcpy(&w.handle, &cs, sizeof w.handle);
	printf("the job that hangs is given; waiting\n");
	double began = now();
	int failed = ioctl(fd, CMD(0x09, struct wait), &w);
	int why = errno;
	printf("the wait came back after %.1f s: %s, status %llu\n", now() - began,
	    failed != 0 ? strerror(why) : "no error", (unsigned long long)w.handle);
	union { struct ctx in; struct ctx_state out; } q = { .in = { .op = 4, .id = ctx } };
	if (ioctl(fd, CMD(0x02, struct ctx), &q) != 0)
		warn("the context's state");
	else
		printf("context: flags %#llx (1: a reset happened, 4: guilty), hangs %u\n",
		    (unsigned long long)q.out.flags, q.out.hangs);
	return (0);
}
