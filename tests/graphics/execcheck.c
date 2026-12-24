// SPDX-License-Identifier: BSD-2-Clause
/*
 * Checks the requests of an i915 render node with nothing between: jobs by
 * hand-written batches, on a GPU of generation 8 to 11.
 *
 *	cc -o execcheck execcheck.c -I/usr/local/include \
 *	    -I/usr/local/include/libdrm -L/usr/local/lib -ldrm
 *	./execcheck /dev/dri/renderD128
 *
 * It hangs the engine on purpose, once or twice.
 */
#include <sys/mman.h>
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <i915_drm.h>
#include <xf86drm.h>

#define	PAGE	4096u
#define	HIGH	(EXEC_OBJECT_SUPPORTS_48B_ADDRESS | EXEC_OBJECT_PINNED)
#define	END	(0x0a << 23)
/* MI_STORE_DWORD_IMM, through the context's own address space. */
#define	STORE	(0x20 << 23 | 2)
/* MI_BATCH_BUFFER_START, the same. */
#define	JUMP	(0x31 << 23 | 1 << 8 | 1)

static int fd, failed;

#define	CHECK(c, ...) do {						\
	if (!(c)) {							\
		failed++;						\
		printf("line %d: %s; errno %d: ", __LINE__, #c, errno);	\
		printf(__VA_ARGS__);					\
		printf("\n");						\
	}								\
} while (0)

static int
req(unsigned long r, void *a)
{
	return (drmIoctl(fd, r, a) == 0 ? 0 : -errno);
}

static double
now(void)
{
	struct timespec t;

	clock_gettime(CLOCK_MONOTONIC, &t);
	return (t.tv_sec + t.tv_nsec / 1e9);
}

struct buf {
	uint32_t handle;
	uint32_t *map;
	uint64_t at;
};

static struct buf
make(uint32_t bytes, uint64_t at)
{
	struct drm_i915_gem_create c = { .size = bytes };
	struct drm_i915_gem_mmap_offset m = { .flags = I915_MMAP_OFFSET_WB };
	struct buf b = { .at = at };

	if (req(DRM_IOCTL_I915_GEM_CREATE, &c) != 0)
		return (b);
	b.handle = m.handle = c.handle;
	if (req(DRM_IOCTL_I915_GEM_MMAP_OFFSET, &m) == 0)
		b.map = mmap(NULL, bytes, PROT_READ | PROT_WRITE, MAP_SHARED,
		    fd, m.offset);
	return (b);
}

static void
unmake(struct buf *b, uint32_t bytes)
{
	struct drm_gem_close c = { .handle = b->handle };

	munmap(b->map, bytes);
	CHECK(req(DRM_IOCTL_GEM_CLOSE, &c) == 0, "close");
}

static uint32_t
context(int recoverable)
{
	struct drm_i915_gem_context_create c = { 0 };
	struct drm_i915_gem_context_param p = {
		.param = I915_CONTEXT_PARAM_RECOVERABLE, .value = recoverable };

	CHECK(req(DRM_IOCTL_I915_GEM_CONTEXT_CREATE, &c) == 0, "context");
	p.ctx_id = c.ctx_id;
	CHECK(req(DRM_IOCTL_I915_GEM_CONTEXT_SETPARAM, &p) == 0, "param");
	return (c.ctx_id);
}

static void
uncontext(uint32_t id)
{
	struct drm_i915_gem_context_destroy d = { .ctx_id = id };

	CHECK(req(DRM_IOCTL_I915_GEM_CONTEXT_DESTROY, &d) == 0, "destroy");
}

static void
store(struct buf *batch, uint64_t at, uint32_t value)
{
	uint32_t w[] = { STORE, at, at >> 32, value, END, 0 };

	memcpy(batch->map, w, sizeof(w));
}

/* `target` is written, `batch` is last. */
static int
run(uint32_t ctx, struct buf *target, struct buf *batch, uint64_t flags,
    uint64_t *rsvd2, struct drm_i915_gem_exec_fence *f, int nf)
{
	struct drm_i915_gem_exec_object2 o[2] = {
		{ .handle = target->handle, .offset = target->at,
		  .flags = HIGH | EXEC_OBJECT_WRITE },
		{ .handle = batch->handle, .offset = batch->at, .flags = HIGH },
	};
	struct drm_i915_gem_execbuffer2 e = {
		.buffers_ptr = (uintptr_t)o, .buffer_count = 2,
		.flags = flags | I915_EXEC_NO_RELOC, .rsvd1 = ctx,
		.cliprects_ptr = (uintptr_t)f, .num_cliprects = nf,
	};
	int r;

	if (nf != 0)
		e.flags |= I915_EXEC_FENCE_ARRAY;
	if (rsvd2 != NULL)
		e.rsvd2 = *rsvd2;
	r = req(rsvd2 != NULL ? DRM_IOCTL_I915_GEM_EXECBUFFER2_WR :
	    DRM_IOCTL_I915_GEM_EXECBUFFER2, &e);
	if (rsvd2 != NULL)
		*rsvd2 = e.rsvd2;
	return (r);
}

static int
waitfor(struct buf *b, int64_t ns)
{
	struct drm_i915_gem_wait w = { .bo_handle = b->handle,
	    .timeout_ns = ns };

	return (req(DRM_IOCTL_I915_GEM_WAIT, &w));
}

static void
stores(void)
{
	static const uint64_t eng[] = { I915_EXEC_RENDER, I915_EXEC_BSD,
	    I915_EXEC_VEBOX };
	struct buf t = make(PAGE, 0x100000), b = make(PAGE, 0xffff800000200000);

	for (unsigned n = 0; n < 3; n++) {
		store(&b, t.at + 4 * n, 0x1000 + n);
		CHECK(run(0, &t, &b, eng[n], NULL, NULL, 0) == 0, "%u", n);
		CHECK(waitfor(&t, 1000000000) == 0, "%u", n);
		CHECK(t.map[n] == 0x1000 + n, "%u: %x", n, t.map[n]);
	}
	/* The same address for another buffer: the first has to leave. */
	for (unsigned n = 0; n < 200; n++) {
		struct buf u = make(PAGE, 0x100000);

		store(&b, u.at, n + 1);
		CHECK(run(0, &u, &b, 0, NULL, NULL, 0) == 0, "%u", n);
		CHECK(waitfor(&u, -1) == 0, "%u", n);
		CHECK(u.map[0] == n + 1, "%u: %x", n, u.map[0]);
		unmake(&u, PAGE);
	}
	CHECK(t.map[0] == 0x1000, "%x", t.map[0]);
	/* Twice at the same place in one job. */
	b.at = t.at;
	CHECK(run(0, &t, &b, 0, NULL, NULL, 0) == -ENOSPC, "overlap");
	unmake(&t, PAGE);
	unmake(&b, PAGE);
}

static void
relocations(void)
{
	struct buf t = make(PAGE, 0), b = make(2 * PAGE, 0);
	struct drm_i915_gem_relocation_entry r = { .target_handle = 0,
	    .delta = 8, .offset = PAGE - 4,
	    .read_domains = I915_GEM_DOMAIN_RENDER,
	    .write_domain = I915_GEM_DOMAIN_RENDER,
	    .presumed_offset = -1 };
	struct drm_i915_gem_exec_object2 o[2] = {
		{ .handle = t.handle },
		{ .handle = b.handle, .relocation_count = 1,
		  .relocs_ptr = (uintptr_t)&r },
	};
	struct drm_i915_gem_execbuffer2 e = { .buffers_ptr = (uintptr_t)o,
	    .buffer_count = 2, .batch_start_offset = PAGE - 8,
	    .flags = I915_EXEC_HANDLE_LUT };
	uint32_t *w = b.map + PAGE / 4 - 2;

	/* The address lies across two pages. */
	w[0] = STORE; w[3] = 0xabcd; w[4] = END; w[5] = 0;
	CHECK(req(DRM_IOCTL_I915_GEM_EXECBUFFER2, &e) == 0, "relocated");
	CHECK(waitfor(&t, -1) == 0, "wait");
	CHECK(t.map[2] == 0xabcd, "%x", t.map[2]);
	CHECK(r.presumed_offset == o[0].offset,
	    "%jx %jx", (uintmax_t)o[0].offset, (uintmax_t)r.presumed_offset);
	CHECK((o[0].offset | o[1].offset) >> 32 == 0, "not low");
	unmake(&t, PAGE);
	unmake(&b, 2 * PAGE);
}

/* A job that goes round in its own page until that is changed. */
static void
endless(struct buf *b)
{
	uint32_t w[] = { 0, JUMP, b->at, b->at >> 32 };

	memcpy(b->map, w, sizeof(w));
}

static void
fences(void)
{
	struct buf t = make(PAGE, 0x100000), a = make(PAGE, 0x200000),
	    b = make(PAGE, 0x300000);
	uint32_t slow = context(1), quick = context(1), so = 0;
	struct drm_i915_gem_exec_fence sig = { 0, I915_EXEC_FENCE_SIGNAL },
	    wai = { 0, I915_EXEC_FENCE_WAIT };
	uint64_t out = 0, both = 0;
	struct buf other = make(PAGE, 0x400000);
	struct drm_i915_gem_busy busy = { .handle = t.handle };
	double began;

	CHECK(drmSyncobjCreate(fd, 0, &so) == 0, "syncobj");
	sig.handle = wai.handle = so;
	CHECK(run(quick, &t, &b, 0, NULL, &wai, 1) == -EINVAL, "no fence yet");
	/* The first goes round until its own page is changed. */
	endless(&a);
	store(&b, other.at, 7);
	CHECK(run(slow, &t, &a, I915_EXEC_FENCE_OUT, &out, &sig, 1) == 0,
	    "slow");
	CHECK(req(DRM_IOCTL_I915_GEM_BUSY, &busy) == 0 &&
	    busy.busy == 0x10001, "%x", busy.busy);
	/* Another context, held back by either fence. */
	CHECK(run(quick, &other, &b, 0, NULL, &wai, 1) == 0, "held");
	both = out >> 32;
	CHECK(run(quick, &other, &b, I915_EXEC_FENCE_IN, &both, NULL, 0) == 0,
	    "held by a file");
	began = now();
	CHECK(waitfor(&other, 50000000) == -ETIMEDOUT, "not held");
	CHECK(now() - began >= 0.05, "too early");
	CHECK(other.map[0] == 0, "not held");
	a.map[0] = END;
	CHECK(waitfor(&other, 1000000000) == 0, "let go");
	CHECK(other.map[0] == 7, "%x", other.map[0]);
	/* And by the buffer alone. */
	endless(&a);
	CHECK(run(slow, &t, &a, 0, NULL, NULL, 0) == 0, "slow");
	store(&b, t.at, 9);
	CHECK(run(quick, &t, &b, 0, NULL, NULL, 0) == 0, "after a writer");
	usleep(20000);
	CHECK(t.map[0] == 0, "not held");
	a.map[0] = END;
	CHECK(waitfor(&t, -1) == 0 && t.map[0] == 9, "%x", t.map[0]);
	/* Closed while a job uses them. */
	endless(&a);
	CHECK(run(slow, &t, &a, 0, NULL, NULL, 0) == 0, "slow");
	unmake(&t, PAGE);
	uncontext(slow);
	usleep(1000);
	a.map[0] = END;
	CHECK(waitfor(&a, -1) == 0, "last");
	close(out >> 32);
	unmake(&a, PAGE);
	unmake(&b, PAGE);
	unmake(&other, PAGE);
	uncontext(quick);
	drmSyncobjDestroy(fd, so);
}

static void
hang(int recoverable)
{
	struct buf t = make(PAGE, 0x100000), b = make(PAGE, 0x200000);
	uint32_t ctx = context(recoverable), other = context(1);
	struct drm_i915_reset_stats st = { .ctx_id = ctx };

	b.map[0] = 0xffffffff;
	CHECK(run(ctx, &t, &b, 0, NULL, NULL, 0) == 0, "bad job");
	CHECK(waitfor(&t, 10000000000) == 0, "it does not end");
	CHECK(req(DRM_IOCTL_I915_GET_RESET_STATS, &st) == 0 &&
	    st.batch_active == 1, "%u", st.batch_active);
	store(&b, t.at, 5);
	CHECK(run(ctx, &t, &b, 0, NULL, NULL, 0) == (recoverable ? 0 : -EIO),
	    "afterwards");
	CHECK(run(other, &t, &b, 0, NULL, NULL, 0) == 0, "others");
	CHECK(waitfor(&t, -1) == 0 && t.map[0] == 5, "%x", t.map[0]);
	uncontext(ctx);
	uncontext(other);
	unmake(&t, PAGE);
	unmake(&b, PAGE);
}

static void
many(void)
{
	struct buf t = make(PAGE, 0x100000), b[64];
	double began = now();
	int n;

	for (n = 0; n < 64; n++) {
		b[n] = make(PAGE, 0x200000 + n * PAGE);
		store(&b[n], t.at, n);
	}
	for (n = 0; n < 100000; n++)
		if (run(0, &t, &b[n % 64], 0, NULL, NULL, 0) != 0)
			break;
	CHECK(n == 100000, "%d", n);
	CHECK(waitfor(&t, -1) == 0 && t.map[0] == (n - 1) % 64, "%x",
	    t.map[0]);
	printf("%d small jobs, %.2f us each\n", n, (now() - began) / n * 1e6);
	for (n = 0; n < 64; n++)
		unmake(&b[n], PAGE);
	unmake(&t, PAGE);
}

static void
nonsense(void)
{
	struct buf t = make(PAGE, 0x100000), b = make(PAGE, 0x200000);
	struct drm_i915_gem_create none = { 0 }, big = { .size = 1ull << 60 };
	struct drm_i915_gem_userptr u = { .user_size = PAGE };
	struct drm_i915_reg_read r = { .offset = 0x2358 | 1 };
	uint64_t ts;
	char data[100] = "through the kernel";
	struct drm_i915_gem_pwrite w = { .handle = t.handle, .offset = 4090,
	    .size = 6, .data_ptr = (uintptr_t)data };
	struct drm_i915_gem_pread p = { .handle = t.handle, .offset = 4090,
	    .size = 6, .data_ptr = (uintptr_t)data + 50 };

	store(&b, t.at, 1);
	CHECK(req(DRM_IOCTL_I915_GEM_CREATE, &none) == -EINVAL, "size 0");
	CHECK(req(DRM_IOCTL_I915_GEM_CREATE, &big) != 0, "too big");
	CHECK(req(DRM_IOCTL_I915_GEM_USERPTR, &u) == -ENODEV, "userptr");
	CHECK(run(77, &t, &b, 0, NULL, NULL, 0) == -ENOENT, "context 77");
	CHECK(run(0, &t, &b, 9, NULL, NULL, 0) == -EINVAL, "engine 9");
	CHECK(run(0, &t, &b, I915_EXEC_SECURE, NULL, NULL, 0) == -EPERM,
	    "secure");
	b.at = 0x800000000000;
	CHECK(run(0, &t, &b, 0, NULL, NULL, 0) == -EINVAL, "not canonical");
	b.at = 0x200010;
	CHECK(run(0, &t, &b, 0, NULL, NULL, 0) == -EINVAL, "not a page's");
	CHECK(req(DRM_IOCTL_I915_REG_READ, &r) == 0 && r.val != 0, "clock");
	ts = r.val;
	usleep(10000);
	CHECK(req(DRM_IOCTL_I915_REG_READ, &r) == 0, "clock");
	printf("the clock counts %.2f MHz\n", (r.val - ts) / 10000.0);
	CHECK(req(DRM_IOCTL_I915_GEM_PWRITE, &w) == 0, "pwrite");
	CHECK(req(DRM_IOCTL_I915_GEM_PREAD, &p) == 0 &&
	    memcmp(data, data + 50, 6) == 0, "pread");
	w.offset = 4091;
	CHECK(req(DRM_IOCTL_I915_GEM_PWRITE, &w) == -EINVAL, "past the end");
	unmake(&t, PAGE);
	unmake(&b, PAGE);
}

/* The copy engine, whose batches the driver reads before they run. */
static void
copies(void)
{
	enum { W = 1024, H = 256, BYTES = 4 * W * H, N = 2000 };
	const uint32_t numbers = 0x22600, forbidden = 0x2209c;
	struct buf t = make(BYTES, 0x1000000), f = make(BYTES, 0x2000000),
	    b = make(4 * PAGE, 0x300000);
	double t0;

	for (unsigned n = 0; n < W * H; n++)
		f.map[n] = n * 2654435761u;
	for (unsigned where = 0; where < 4 * PAGE; where += 2 * PAGE + 4072) {
		uint32_t *w = b.map + where / 4;
		uint32_t blit[] = { 2 << 29 | 0x53 << 22 | 3 << 20 | 8,
		    3 << 24 | 0xcc << 16 | 4 * W, 0, H << 16 | W,
		    t.at, t.at >> 32, 0, 4 * W, f.at, f.at >> 32, END, 0 };

		/* Skips to the place: over the end of a page, too. */
		memset(b.map, 0, 4 * PAGE);
		memcpy(w, blit, sizeof(blit));
		memset(t.map, 0, BYTES);
		struct drm_i915_gem_exec_object2 o[] = {
			{ .handle = t.handle, .offset = t.at,
			  .flags = HIGH | EXEC_OBJECT_WRITE },
			{ .handle = f.handle, .offset = f.at, .flags = HIGH },
			{ .handle = b.handle, .offset = b.at, .flags = HIGH },
		};
		struct drm_i915_gem_execbuffer2 e = {
			.buffers_ptr = (uintptr_t)o, .buffer_count = 3,
			.flags = I915_EXEC_BLT | I915_EXEC_NO_RELOC };
		CHECK(req(DRM_IOCTL_I915_GEM_EXECBUFFER2, &e) == 0, "copy");
		CHECK(waitfor(&t, 1000000000) == 0, "copy");
		CHECK(memcmp(t.map, f.map, BYTES) == 0, "copied at %u", where);
	}
	uint32_t load[] = { 0x22 << 23 | 1, numbers, 0x1234, 0x24 << 23 | 2,
	    numbers, t.at + 8, t.at >> 32, END };
	memcpy(b.map, load, sizeof(load));
	CHECK(run(0, &t, &b, I915_EXEC_BLT, NULL, NULL, 0) == 0, "numbers");
	CHECK(waitfor(&t, 1000000000) == 0 && t.map[2] == 0x1234, "%x",
	    t.map[2]);
	b.map[1] = forbidden;
	CHECK(run(0, &t, &b, I915_EXEC_BLT, NULL, NULL, 0) == -EACCES,
	    "a register of the ring's");
	b.map[0] = JUMP;
	b.map[1] = 0;
	CHECK(run(0, &t, &b, I915_EXEC_BLT, NULL, NULL, 0) == -EINVAL,
	    "a jump away");
	b.map[0] = 3u << 29;
	CHECK(run(0, &t, &b, I915_EXEC_BLT, NULL, NULL, 0) == -EINVAL,
	    "another engine's");
	memset(b.map, 0, 4 * PAGE);
	CHECK(run(0, &t, &b, I915_EXEC_BLT, NULL, NULL, 0) == -EINVAL,
	    "no end");
	/* Changed as soon as it was handed in: the copy is what runs. */
	for (unsigned n = 1; n <= N; n++) {
		store(&b, t.at, n);
		if (n == 1)
			t0 = now();
		CHECK(run(0, &t, &b, I915_EXEC_BLT, NULL, NULL, 0) == 0, "%u", n);
		b.map[3] = 0xdead;
		if (n % 64 == 0 || n == N) {
			CHECK(waitfor(&t, -1) == 0, "%u", n);
			CHECK(t.map[0] == n, "%u: %x", n, t.map[0]);
		}
	}
	printf("%d checked jobs, %.2f us each\n", N, (now() - t0) / N * 1e6);
	unmake(&t, BYTES);
	unmake(&f, BYTES);
	unmake(&b, 4 * PAGE);
}

/* The older request that maps by itself, as libdrm_intel's users do. */
static void
mappings(void)
{
	struct buf t = make(4 * PAGE, 0x100000), b = make(PAGE, 0x200000);
	struct drm_i915_gem_mmap m = { .handle = t.handle, .offset = PAGE,
	    .size = 2 * PAGE }, bad;
	uint32_t *w;

	CHECK(req(DRM_IOCTL_I915_GEM_MMAP, &m) == 0, "mapped");
	w = (uint32_t *)(uintptr_t)m.addr_ptr;
	store(&b, t.at + 2 * PAGE + 4, 77);
	CHECK(run(0, &t, &b, 0, NULL, NULL, 0) == 0, "run");
	CHECK(waitfor(&t, -1) == 0, "wait");
	CHECK(w[PAGE / 4 + 1] == 77, "%u", w[PAGE / 4 + 1]);
	w[0] = 5;
	CHECK(t.map[PAGE / 4] == 5, "%u", t.map[PAGE / 4]);
	bad = m; bad.offset = 3 * PAGE;
	CHECK(req(DRM_IOCTL_I915_GEM_MMAP, &bad) == -EINVAL, "past the end");
	bad = m; bad.offset = 8;
	CHECK(req(DRM_IOCTL_I915_GEM_MMAP, &bad) == -EINVAL, "in a page");
	bad = m; bad.offset = -(uint64_t)PAGE;
	CHECK(req(DRM_IOCTL_I915_GEM_MMAP, &bad) == -EINVAL, "around");
	bad = m; bad.flags = 2;
	CHECK(req(DRM_IOCTL_I915_GEM_MMAP, &bad) == -EINVAL, "flags");
	bad = m; bad.handle = 0x7777;
	CHECK(req(DRM_IOCTL_I915_GEM_MMAP, &bad) == -ENOENT, "handle");
	munmap(w, 2 * PAGE);
	CHECK(t.map[PAGE / 4] == 5, "gone with it");
	unmake(&t, 4 * PAGE);
	unmake(&b, PAGE);
}

int
main(int argc, char **argv)
{
	fd = open(argc > 1 ? argv[1] : "/dev/dri/renderD128", O_RDWR);
	if (fd < 0) {
		perror("open");
		return (1);
	}
	nonsense();
	stores();
	copies();
	mappings();
	relocations();
	fences();
	many();
	hang(1);
	hang(0);
	printf(failed != 0 ? "%d checks failed\n" : "all good\n", failed);
	return (failed != 0);
}
