/* SPDX-License-Identifier: BSD-2-Clause */
/* What amdrender does, for a Southern Islands GPU (docs/GRAPHICS.md 18.31): each of its five
 * rings writes a word for a program, in system memory and in video memory, and the program waits
 * for the job and looks. Two processes do so at once, at the same addresses in their own address
 * spaces, and each must find only its own words.
 *
 * cc -O2 -o amdrender_si amdrender_si.c
 * usage: amdrender_si [node [rounds]]   (default /dev/dri/renderD128, 1) */
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/wait.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

struct gem_create { uint64_t size, align, domains, flags; };
struct gem_mmap { uint64_t offset; };
struct info { uint64_t ret; uint32_t size, query; uint32_t a0, a1, a2, a3; };
struct ctx { uint32_t op, flags, id, prio; };
struct gem_va { uint32_t handle, pad, op, flags; uint64_t va, off, size; };
struct cs { uint32_t ctx, list, nchunks, flags; uint64_t chunks; };
struct chunk { uint32_t id, len; uint64_t data; };
struct ib { uint32_t pad, flags; uint64_t va; uint32_t bytes, ip, inst, ring; };
struct wait { uint64_t handle, timeout; uint32_t ip, inst, ring, ctx; };

#define CMD(n, t) _IOWR('d', 0x40 + (n), t)
#define COMMANDS 0x100000ull
#define SYSTEM 0x200000ull
#define VIDEO 0x300000ull

static const struct { const char *name; uint32_t ip, ring; } rings[] = {
	{ "graphics", 0, 0 }, { "compute 0", 1, 0 }, { "compute 1", 1, 1 },
	{ "DMA 0", 2, 0 }, { "DMA 1", 2, 1 },
};

static void
need(int ok, const char *what)
{
	if (ok)
		return;
	perror(what);
	exit(1);
}

static volatile uint32_t *
buffer(int fd, uint64_t va, uint64_t domain, uint32_t flags)
{
	struct gem_create g = { .size = 4096, .align = 4096, .domains = domain, .flags = 1 };

	need(ioctl(fd, CMD(0x00, struct gem_create), &g) == 0, "GEM_CREATE");
	uint32_t handle = (uint32_t)g.size; /* the answer is in the first word */
	struct gem_mmap m = { .offset = handle };
	need(ioctl(fd, CMD(0x01, struct gem_mmap), &m) == 0, "GEM_MMAP");
	void *p = mmap(0, 4096, PROT_READ | PROT_WRITE, MAP_SHARED, fd, (off_t)m.offset);
	need(p != MAP_FAILED, "mmap");
	memset(p, 0, 4096);
	struct gem_va v = { .handle = handle, .op = 1, .flags = flags, .va = va, .size = 4096 };
	need(ioctl(fd, CMD(0x08, struct gem_va), &v) == 0, "GEM_VA");
	return (p);
}

static uint32_t
write_word(volatile uint32_t *p, uint32_t ip, uint64_t to, uint32_t value)
{
	uint32_t n = 0;

	if (ip == 2) {
		p[n++] = 2u << 28 | 1;
		p[n++] = (uint32_t)to;
		p[n++] = (uint32_t)(to >> 32);
		p[n++] = value;
	} else {
		p[n++] = 0xc0033700;
		p[n++] = 1 << 8 | 1 << 20;
		p[n++] = (uint32_t)to;
		p[n++] = (uint32_t)(to >> 32);
		p[n++] = value;
	}
	return (n);
}

static int
client(const char *node, uint32_t who, int rounds)
{
	int fd = open(node, O_RDWR), bad = 0;

	need(fd >= 0, node);
	struct ctx c = { .op = 1 };
	need(ioctl(fd, CMD(0x02, struct ctx), &c) == 0, "CTX");
	uint32_t ctx = c.op; /* the answer is in the first word */
	volatile uint32_t *commands = buffer(fd, COMMANDS, 2, 0xa);
	volatile uint32_t *seen[2] = { buffer(fd, SYSTEM, 2, 0x6), buffer(fd, VIDEO, 4, 0x6) };

	for (int round = 0; round < rounds; round++)
		for (uint32_t r = 0; r < 5; r++) {
			uint32_t value = who << 28 | (uint32_t)(round & 0xffff) << 8 | (r + 1);
			volatile uint32_t *p = commands + r * 64;
			uint32_t n = write_word(p, rings[r].ip, SYSTEM + r * 4, value);
			n += write_word(p + n, rings[r].ip, VIDEO + r * 4, ~value);
			while (n % 8 != 0)
				p[n++] = rings[r].ip == 2 ? 0xf0000000 : 0x80000000;
			struct ib ib = { .va = COMMANDS + r * 256, .bytes = n * 4,
			    .ip = rings[r].ip, .ring = rings[r].ring };
			struct chunk ck = { .id = 1, .len = sizeof ib / 4, .data = (uintptr_t)&ib };
			uint64_t chunks[1] = { (uintptr_t)&ck };
			struct cs cs = { .ctx = ctx, .nchunks = 1, .chunks = (uintptr_t)chunks };
			need(ioctl(fd, CMD(0x04, struct cs), &cs) == 0, "CS");
			uint64_t job;
			memcpy(&job, &cs, sizeof job);
			/* No limit but the driver's own: the time is an absolute one. */
			struct wait w = { .handle = job, .timeout = INT64_MAX, .ip = rings[r].ip,
			    .ring = rings[r].ring, .ctx = ctx };
			need(ioctl(fd, CMD(0x09, struct wait), &w) == 0, "WAIT_CS");
			uint32_t system = seen[0][r], video = seen[1][r];
			int ok = w.handle == 0 && system == value && video == ~value;
			bad |= !ok;
			if (!ok || round == 0)
				printf("%s: program %u, %s: job %llu, system %#x, video %#x, want %#x %#x\n",
				    ok ? "ok" : "FAIL", who, rings[r].name, (unsigned long long)job,
				    system, video, value, ~value);
			if (!ok)
				return (2);
		}
	return (bad);
}

int
main(int argc, char **argv)
{
	const char *node = argc > 1 ? argv[1] : "/dev/dri/renderD128";
	int rounds = argc > 2 ? atoi(argv[2]) : 1, bad = 0, status;
	int fd = open(node, O_RDWR);
	uint32_t dev[128] = { 0 };

	setvbuf(stdout, NULL, _IOLBF, 0);
	need(fd >= 0, node);
	struct info in = { .ret = (uintptr_t)dev, .size = sizeof dev, .query = 0x16 };
	need(ioctl(fd, CMD(0x05, struct info), &in) == 0, "INFO");
	close(fd);
	/* The device, its three revisions, then the family: 110 is Southern Islands. */
	printf("device %#x, family %u\n", dev[0], dev[4]);
	if (dev[4] != 110)
		return (printf("FAIL: not a Southern Islands GPU\n"), 1);
	for (uint32_t who = 1; who <= 2; who++) {
		pid_t child = fork();
		need(child >= 0, "fork");
		if (child == 0)
			exit(client(node, who, rounds));
	}
	while (wait(&status) > 0)
		bad |= status;
	printf("amdrender_si: %s\n", bad ? "FAIL" : "PASS");
	return (bad != 0);
}
