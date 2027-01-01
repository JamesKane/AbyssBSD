/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * msm: the Adreno's render node (docs/hardware/platforms.md, `msm`). Skips (exits 0) unless a render
 * node's driver is named "msm", which only a machine with that graphics processor has.
 *
 * It asks what Mesa asks first (the chip, the address range), makes two buffers, gives one an
 * address of its own choosing and lets the driver place the other, and submits commands in the
 * first that have the graphics processor store a word in the second: that word arriving shows
 * that the process's own page table was loaded and that a command buffer ran. Then a run of
 * submissions, whose last fence is waited for, and requests that must be refused.
 *
 * The request structures are the driver's own (`drivers/gpu/qualcomm/adreno/hw/src/uapi.rs`).
 *
 * Exits 0 on success; prints what failed otherwise.
 */

#include <sys/types.h>
#include <sys/ioccom.h>
#include <sys/ioctl.h>
#include <sys/mman.h>

#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

struct version {
	int major, minor, patch;
	size_t name_len;
	char *name;
	size_t date_len;
	char *date;
	size_t desc_len;
	char *desc;
};

struct param {
	uint32_t pipe, param;
	uint64_t value;
	uint32_t len, pad;
};

struct gem_new {
	uint64_t size;
	uint32_t flags, handle;
};

struct gem_info {
	uint32_t handle, info;
	uint64_t value;
	uint32_t len, pad;
};

struct submit_cmd {
	uint32_t type, submit_idx, submit_offset, size, pad, nr_relocs;
	uint64_t relocs;
};

struct submit_bo {
	uint32_t flags, handle;
	uint64_t presumed;
};

struct submit {
	uint32_t flags, fence, nr_bos, nr_cmds;
	uint64_t bos, cmds;
	int32_t fence_fd;
	uint32_t queueid;
	uint64_t in_syncobjs, out_syncobjs;
	uint32_t nr_in_syncobjs, nr_out_syncobjs, syncobj_stride, pad;
};

struct wait_fence {
	uint32_t fence, flags;
	int64_t sec, nsec;
	uint32_t queueid, pad;
};

struct queue {
	uint32_t flags, prio, id;
};

struct gem_close {
	uint32_t handle, pad;
};

#define VERSION		_IOWR('d', 0x00, struct version)
#define GEM_CLOSE	_IOW('d', 0x09, struct gem_close)
#define GET_PARAM	_IOWR('d', 0x40, struct param)
#define GEM_NEW		_IOWR('d', 0x42, struct gem_new)
#define GEM_INFO	_IOWR('d', 0x43, struct gem_info)
#define GEM_SUBMIT	_IOWR('d', 0x46, struct submit)
#define WAIT_FENCE	_IOW('d', 0x47, struct wait_fence)
#define QUEUE_NEW	_IOWR('d', 0x4a, struct queue)

#define PIPE_3D0	0x10
#define BO_WC		0x00020000
#define INFO_OFFSET	0
#define INFO_GET_IOVA	1
#define INFO_SET_IOVA	4
#define VA_START	0x100000000ull

#define CP_NOP		0x10
#define CP_MEM_WRITE	0x3d

static int fd;

#define CHECK(cond, ...) do {						\
	if (!(cond)) {							\
		printf("msm: " __VA_ARGS__);				\
		printf(" (errno %d)\n", errno);				\
		exit(1);						\
	}								\
} while (0)

/* A command's header: the opcode and the count, each with a bit that makes its ones odd. */
static uint32_t
command(uint32_t opcode, uint32_t count)
{
	uint32_t odd_op = !(__builtin_popcount(opcode) & 1);
	uint32_t odd_count = !(__builtin_popcount(count) & 1);

	return (0x70000000 | odd_op << 23 | opcode << 16 | odd_count << 15 | count);
}

static uint64_t
get(uint32_t what)
{
	struct param p = { .pipe = PIPE_3D0, .param = what };

	CHECK(ioctl(fd, GET_PARAM, &p) == 0, "parameter %#x", what);
	return (p.value);
}

static uint64_t
info(uint32_t handle, uint32_t what, uint64_t value)
{
	struct gem_info i = { .handle = handle, .info = what, .value = value };

	CHECK(ioctl(fd, GEM_INFO, &i) == 0, "buffer %u: info %u", handle, what);
	return (i.value);
}

static uint32_t *
buffer(uint32_t *handle)
{
	struct gem_new n = { .size = 4096, .flags = BO_WC };
	void *p;

	CHECK(ioctl(fd, GEM_NEW, &n) == 0, "a buffer");
	*handle = n.handle;
	p = mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_SHARED, fd,
	    (off_t)info(n.handle, INFO_OFFSET, 0));
	CHECK(p != MAP_FAILED, "mapping buffer %u", n.handle);
	memset(p, 0, 4096);
	return (p);
}

/* Submits `words` words of buffer 0 of `bos`; the fence's number. */
static int
submit(struct submit_bo *bos, uint32_t words, uint32_t queue, uint32_t relocs, uint32_t *fence)
{
	struct submit_cmd cmd = { .type = 1, .size = 4 * words, .nr_relocs = relocs };
	struct submit s = {
		.flags = PIPE_3D0, .nr_bos = 2, .nr_cmds = 1, .bos = (uintptr_t)bos,
		.cmds = (uintptr_t)&cmd, .queueid = queue,
	};
	int r = ioctl(fd, GEM_SUBMIT, &s);

	*fence = s.fence;
	return (r);
}

static int
wait_for(uint32_t fence, uint32_t queue, int seconds)
{
	struct timespec now;
	struct wait_fence w = { .fence = fence, .queueid = queue };

	clock_gettime(CLOCK_MONOTONIC, &now);
	w.sec = now.tv_sec + seconds;
	w.nsec = now.tv_nsec;
	return (ioctl(fd, WAIT_FENCE, &w));
}

static int
open_node(void)
{
	char path[32], name[16];

	for (int i = 128; i < 136; i++) {
		struct version v = { .name_len = sizeof(name) - 1, .name = name };

		snprintf(path, sizeof(path), "/dev/dri/renderD%d", i);
		fd = open(path, O_RDWR | O_CLOEXEC);
		if (fd < 0)
			continue;
		memset(name, 0, sizeof(name));
		if (ioctl(fd, VERSION, &v) == 0 && strcmp(name, "msm") == 0) {
			CHECK(v.major == 1, "version %d.%d", v.major, v.minor);
			return (1);
		}
		close(fd);
	}
	return (0);
}

int
main(void)
{
	struct submit_bo bos[2] = { { .flags = 1 }, { .flags = 2 } };
	struct queue q = { .prio = 0 };
	struct gem_close gone = { 0 };
	uint32_t *code, *data, fence, first;
	uint64_t at, faults, t0;

	if (!open_node()) {
		printf("msm: no such render node, skipped\n");
		return (0);
	}
	CHECK(get(3) == 0xffff06090000ull, "chip %#jx", (uintmax_t)get(3));
	CHECK(get(2) == 0x400000, "tile memory");
	CHECK(get(0x0e) == VA_START, "address range");
	faults = get(9);

	code = buffer(&bos[0].handle);
	data = buffer(&bos[1].handle);
	/* One address is the program's own choice, the other the driver's. */
	CHECK(info(bos[0].handle, INFO_SET_IOVA, VA_START + 0x40000) == VA_START + 0x40000,
	    "own address");
	at = info(bos[1].handle, INFO_GET_IOVA, 0);
	CHECK(at >= VA_START && at != VA_START + 0x40000, "address %#jx", (uintmax_t)at);
	CHECK(info(bos[1].handle, INFO_GET_IOVA, 0) == at, "address kept");
	{
		/* Where the first buffer is, nothing else goes. */
		struct gem_info i = {
			.handle = bos[1].handle, .info = INFO_SET_IOVA,
			.value = VA_START + 0x40000,
		};
		CHECK(ioctl(fd, GEM_INFO, &i) != 0 && errno == EBUSY, "two buffers at one address");
	}

	CHECK(ioctl(fd, QUEUE_NEW, &q) == 0 && q.id != 0, "a queue");
	code[0] = command(CP_NOP, 2);
	code[1] = 0xdead;
	code[2] = 0xbeef;
	code[3] = command(CP_MEM_WRITE, 3);
	code[4] = (uint32_t)at;
	code[5] = (uint32_t)(at >> 32);
	code[6] = 0x600dcafe;

	/* Relocations are not taken, nor another pipe. */
	CHECK(submit(bos, 7, q.id, 1, &fence) != 0 && errno == EINVAL, "relocations taken");
	CHECK(submit(bos, 7, q.id + 7, 0, &fence) != 0 && errno == ENOENT, "a queue not made");

	t0 = get(5);
	CHECK(submit(bos, 7, q.id, 0, &first) == 0, "the submission");
	CHECK(wait_for(first, q.id, 5) == 0, "fence %u", first);
	CHECK(data[0] == 0x600dcafe, "the graphics processor stored %#x", data[0]);
	CHECK(get(5) > t0, "the counter stands");

	for (int i = 1; i <= 200; i++) {
		code[6] = 0x1000 + i;
		/* The word is read by the command processor later: each run waits for its own. */
		CHECK(submit(bos, 7, q.id, 0, &fence) == 0, "submission %d", i);
		CHECK(wait_for(fence, q.id, 5) == 0, "fence %u", fence);
		CHECK(data[0] == 0x1000u + i, "run %d stored %#x", i, data[0]);
	}
	CHECK(fence - first == 200, "fences %u to %u", first, fence);
	/* A fence not given out yet is no one's to wait for. */
	CHECK(wait_for(fence + 1000, q.id, 1) != 0 && errno == EINVAL, "a fence from the future");
	CHECK(get(9) == faults, "%ju faults", (uintmax_t)(get(9) - faults));

	/* The handles go; the addresses with them. */
	gone.handle = bos[0].handle;
	CHECK(ioctl(fd, GEM_CLOSE, &gone) == 0, "closing");
	code = buffer(&bos[0].handle);
	CHECK(info(bos[0].handle, INFO_SET_IOVA, VA_START + 0x40000) == VA_START + 0x40000,
	    "the address again");
	code[0] = command(CP_NOP, 0);
	CHECK(submit(bos, 1, 0, 0, &fence) == 0, "on the file's own queue");
	CHECK(wait_for(fence, 0, 5) == 0, "fence %u", fence);

	/* A submission of no commands (Turnip's way to a fence after all before it). */
	{
		struct submit none = { .flags = PIPE_3D0 };
		uint32_t before = fence;

		CHECK(ioctl(fd, GEM_SUBMIT, &none) == 0, "a submission of nothing");
		fence = none.fence;
		CHECK(fence == before + 1, "its fence %u after %u", fence, before);
		CHECK(wait_for(fence, 0, 5) == 0, "fence %u", fence);
	}

	printf("msm: ok, %u submissions\n", fence - first + 1);
	return (0);
}
