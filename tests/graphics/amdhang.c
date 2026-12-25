/* SPDX-License-Identifier: BSD-2-Clause */
/* Hangs each engine of the Radeon render node on purpose: a job waits for a word of memory that
 * never gets its value. Three contexts are there: the one that hangs, one with a job behind it on
 * the same ring, and one with no work. The kernel resets the ring after two seconds. Then the first
 * two are refused, having lost a job, and the idle one's job writes to memory, as does a new one's.
 *
 * With `chip` and the name of the driver's sysctl, the whole chip is reset under a hung graphics
 * job and a hung DMA job instead, while another program's compute jobs keep coming, a millisecond
 * apart. One of them waits for the chip. All of them write, unless one was on the ring when the reset
 * began: then its context is refused from then on, and the program makes a new one.
 *
 * cc -O2 -o amdhang amdhang.c
 * usage: amdhang node gfx|dma|compute|all
 *        amdhang node chip dev.drmn.0.chip_reset */
#include <sys/types.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/sysctl.h>
#include <err.h>
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

struct gem_create { uint64_t size, align, domains, flags; };
struct gem_mmap { uint64_t offset; };
struct ctx { uint32_t op, flags, id, prio; };
struct ctx_state { uint64_t flags; uint32_t hangs, reset_status; };
struct gem_va { uint32_t handle, pad, op, flags; uint64_t va, off, size; };
struct cs { uint32_t ctx, list, nchunks, flags; uint64_t chunks; };
struct chunk { uint32_t id, len; uint64_t data; };
struct ib { uint32_t pad, flags; uint64_t va; uint32_t bytes, ip, inst, ring; };
struct wait { uint64_t handle, timeout; uint32_t ip, inst, ring, ctx; };

#define CMD(n, t) _IOWR('d', 0x40 + (n), t)
#define GFX 0u
#define COMPUTE 1u
#define DMA 2u
#define VA_IB 0x100000ull
#define VA_DATA 0x200000ull
#define NEVER 64 /* the word that stays 0 */

static int fd;
static volatile uint32_t *data;
static uint8_t *ibs;

static double
now(void)
{
	struct timespec t;

	clock_gettime(CLOCK_MONOTONIC, &t);
	return (t.tv_sec + t.tv_nsec / 1e9);
}

static uint32_t
context(void)
{
	struct ctx c = { .op = 1 };

	if (ioctl(fd, CMD(0x02, struct ctx), &c) != 0)
		err(1, "CTX");
	return (c.op); /* the answer is in the first word */
}

/* What `ctx` is told: 1 a reset, 2 video memory lost, 4 guilty. */
static unsigned long long
told(uint32_t ctx)
{
	union { struct ctx in; struct ctx_state out; } q = { .in = { .op = 4, .id = ctx } };

	if (ioctl(fd, CMD(0x02, struct ctx), &q) != 0)
		err(1, "the context's state");
	return (q.out.flags);
}

/* Has `ctx` run `dwords` at `at` in the buffer of commands. 0, or the error. */
static int
submit(uint32_t ctx, uint32_t ip, uint32_t at, uint32_t dwords, uint64_t *job)
{
	struct ib ib = { .va = VA_IB + at, .bytes = dwords * 4, .ip = ip };
	struct chunk ck = { .id = 1, .len = sizeof ib / 4, .data = (uintptr_t)&ib };
	uint64_t chunks[1] = { (uintptr_t)&ck };
	struct cs cs = { .ctx = ctx, .nchunks = 1, .chunks = (uintptr_t)chunks };

	if (ioctl(fd, CMD(0x04, struct cs), &cs) != 0)
		return (errno);
	memcpy(job, &cs, sizeof *job);
	return (0);
}

/* Whether the job finished within ten seconds. */
static int
finished(uint32_t ctx, uint32_t ip, uint64_t job)
{
	struct wait w = { .handle = job, .timeout = 10000000000ull, .ip = ip, .ctx = ctx };

	if (ioctl(fd, CMD(0x09, struct wait), &w) != 0)
		err(1, "WAIT_CS");
	return (w.handle == 0);
}

/* A job that waits for a word that never gets its value. */
static uint32_t
hang_packets(uint32_t ip, uint32_t at)
{
	const uint64_t word = VA_DATA + NEVER * 4;
	const uint32_t dma[8] = { 8 | 3u << 28 | 1u << 31, (uint32_t)word, (uint32_t)(word >> 32),
	    0xdeadbeef, 0xffffffff, 10 | 0xfff << 16, 0, 0 };
	const uint32_t cp[7] = { 0xc0053c00 | (ip == COMPUTE ? 2 : 0), 3 | 1 << 4, (uint32_t)word,
	    (uint32_t)(word >> 32), 0xdeadbeef, 0xffffffff, 0x10 };

	memcpy(ibs + at, ip == DMA ? dma : cp, ip == DMA ? sizeof dma : sizeof cp);
	return (ip == DMA ? 8 : 7);
}

/* A job that writes `value` to word `n`. */
static uint32_t
write_packets(uint32_t ip, uint32_t at, uint32_t n, uint32_t value)
{
	const uint64_t word = VA_DATA + n * 4;
	const uint32_t dma[8] = { 2, (uint32_t)word, (uint32_t)(word >> 32), 0, value, 0, 0, 0 };
	const uint32_t cp[5] = { 0xc0033700 | (ip == COMPUTE ? 2 : 0), 5 << 8 | 1 << 20,
	    (uint32_t)word, (uint32_t)(word >> 32), value };

	memcpy(ibs + at, ip == DMA ? dma : cp, ip == DMA ? sizeof dma : sizeof cp);
	return (ip == DMA ? 8 : 5);
}

/* A job of `ctx` that writes: is it refused, or does it write, as it should? */
static int
writes(const char *whose, uint32_t ctx, uint32_t ip, int refused)
{
	static uint32_t count;
	const uint32_t value = 0x600d0000 | ++count, n = 128 + count;
	/* A place of its own: the engine may have kept the commands that were at another's. */
	const uint32_t at = 0x400 + count * 0x40;
	uint64_t job;
	double began = now();

	int e = submit(ctx, ip, at, write_packets(ip, at, n, value), &job);
	int done = e == 0 && finished(ctx, ip, job);
	int right = refused ? e == ECANCELED : done && data[n] == value;
	printf("  a job of %s, engine %u: %s, memory %#x, after %.1f s: %s\n", whose, ip,
	    e != 0 ? strerror(e) : done ? "finished" : "NOT finished", data[n], now() - began,
	    right ? "right" : "WRONG");
	return (!right);
}

static int
state(const char *whose, uint32_t ctx, unsigned long long want)
{
	unsigned long long flags = told(ctx);

	printf("  %s is told %#llx: %s\n", whose, flags, flags == want ? "right" : "WRONG");
	return (flags != want);
}

/* `ip`'s ring is reset. */
static int
ring(const char *name, uint32_t ip)
{
	const uint32_t hung = context(), behind = context(), idle = context();
	uint64_t job, next;
	int bad = 0;

	const uint32_t at = ip * 0x100;
	uint32_t n = hang_packets(ip, at);
	uint32_t m = write_packets(ip, at + 0x80, 100, 0xbad);
	if ((errno = submit(hung, ip, at, n, &job)) != 0 ||
	    (errno = submit(behind, ip, at + 0x80, m, &next)) != 0)
		err(1, "CS");
	double began = now();
	int came = finished(hung, ip, job);
	double took = now() - began;
	printf("%s: the wait for the hung job %s after %.1f s\n", name,
	    came ? "came back" : "ran out", took);
	bad |= !came || took < 1.5 || took > 9;
	bad |= state("the one that hung", hung, 5);
	bad |= state("the one behind it", behind, 1);
	bad |= state("the idle one", idle, 1);
	bad |= writes("the one that hung", hung, ip, 1);
	bad |= writes("the one behind it", behind, ip, 1);
	bad |= writes("the idle one", idle, ip, 0);
	bad |= writes("a new one", context(), ip, 0);
	return (bad);
}

/* Compute jobs of `ctx` for `seconds`, across a reset of the chip. Nothing else is asked meanwhile: every
 * request waits for the chip, and the reset would be over. */
static int
stream(uint32_t ctx, double seconds)
{
	/* The same commands each time, so that it does not matter if the engine kept them. */
	const uint32_t n = write_packets(COMPUTE, 0x300, 101, 0x600dbeef);
	uint32_t jobs = 0, renewed = 0, unsaid = 0, refused = 0;
	double slowest = 0;
	int missing = 0; /* the last job did not write */

	for (double until = now() + seconds; now() < until; usleep(1000)) {
		uint64_t job;
		double began = now();
		data[101] = 0;
		int e = submit(ctx, COMPUTE, 0x300, n, &job);
		if (e == ECANCELED && missing) {
			ctx = context();
			renewed++;
			missing = 0;
			e = submit(ctx, COMPUTE, 0x300, n, &job);
		}
		refused += e != 0;
		/* The one before did not write, and its context was not told. */
		unsaid += missing;
		missing = e == 0 && (!finished(ctx, COMPUTE, job) || data[101] != 0x600dbeef);
		jobs++;
		double took = now() - began;
		slowest = took > slowest ? took : slowest;
	}
	unsaid += missing;
	printf("  %u jobs, the slowest took %.3f s; %u cut short and told of it, %u cut short and not "
	    "told, %u refused wrongly\n", jobs, slowest, renewed, unsaid, refused);
	return (unsaid != 0 || refused != 0 || renewed > 1 || slowest < 0.02);
}

/* The whole chip is reset, which `sysctl` starts. */
static int
chip(const char *sysctl)
{
	const uint32_t gfx = context(), dma = context(), idle = context();
	const uint32_t busy = context();
	uint64_t job;
	int one = 1, bad = 0;

	uint32_t n = hang_packets(GFX, 0x100);
	if ((errno = submit(gfx, GFX, 0x100, n, &job)) != 0)
		err(1, "CS");
	n = hang_packets(DMA, 0x200);
	if ((errno = submit(dma, DMA, 0x200, n, &job)) != 0)
		err(1, "CS");
	/* Well within the two seconds after which their rings are reset. */
	usleep(200000);
	if (sysctlbyname(sysctl, NULL, NULL, &one, sizeof one) != 0)
		err(1, "%s", sysctl);
	bad |= stream(busy, 4);
	bad |= writes("the idle one", idle, COMPUTE, 0);
	bad |= writes("the idle one", idle, DMA, 0);
	bad |= writes("the idle one", idle, GFX, 0);
	bad |= state("the one on graphics", gfx, 1);
	bad |= state("the one on DMA", dma, 1);
	bad |= state("the idle one", idle, 1);
	bad |= writes("the one on graphics", gfx, GFX, 1);
	bad |= writes("the one on DMA", dma, DMA, 1);
	bad |= writes("a new one", context(), GFX, 0);
	return (bad);
}

static void *
buffer(uint64_t va, uint32_t flags)
{
	struct gem_create g = { .size = 4096, .align = 4096, .domains = 2 };

	if (ioctl(fd, CMD(0x00, struct gem_create), &g) != 0)
		err(1, "GEM_CREATE");
	uint32_t handle = (uint32_t)g.size;
	struct gem_mmap m = { .offset = handle };
	if (ioctl(fd, CMD(0x01, struct gem_mmap), &m) != 0)
		err(1, "GEM_MMAP");
	void *p = mmap(0, 4096, PROT_READ | PROT_WRITE, MAP_SHARED, fd, (off_t)m.offset);
	if (p == MAP_FAILED)
		err(1, "mmap");
	memset(p, 0, 4096);
	struct gem_va v = { .handle = handle, .op = 1, .flags = flags, .va = va, .size = 4096 };
	if (ioctl(fd, CMD(0x08, struct gem_va), &v) != 0)
		err(1, "GEM_VA");
	return (p);
}

int
main(int argc, char **argv)
{
	setvbuf(stdout, NULL, _IOLBF, 0);
	if (argc < 3 || (strcmp(argv[2], "chip") == 0) != (argc == 4))
		errx(1, "usage: amdhang node gfx|dma|compute|all, or amdhang node chip sysctl");
	const char *which = argv[2];
	if ((fd = open(argv[1], O_RDWR)) < 0)
		err(1, "%s", argv[1]);
	ibs = buffer(VA_IB, 0xe);
	data = buffer(VA_DATA, 0x6);
	int all = strcmp(which, "all") == 0, ran = 0, bad = 0;
	if (all || strcmp(which, "dma") == 0)
		ran++, bad |= ring("dma", DMA);
	if (all || strcmp(which, "compute") == 0)
		ran++, bad |= ring("compute", COMPUTE);
	if (all || strcmp(which, "gfx") == 0)
		ran++, bad |= ring("gfx", GFX);
	if (argc == 4)
		ran++, bad |= chip(argv[3]);
	if (ran == 0)
		errx(1, "no engine %s", which);
	printf("%s\n", bad ? "FAILED" : "OK");
	return (bad);
}
