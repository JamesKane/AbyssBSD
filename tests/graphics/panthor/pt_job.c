/* SPDX-License-Identifier: BSD-2-Clause */
/*
 * pt_job: panthor's render node by its own requests, no Mesa. A VM, two buffers mapped in it, a
 * group of one queue, and a three-instruction user stream that adds 5 to a 64-bit word of the
 * target buffer (MOV48, MOV48, SYNC_ADD64: the encodings of the clean-room spec 07 §7.4.5),
 * submitted with a syncobj signal; the syncobj waited on; the word read back. Then a stream at
 * an address nothing maps: the group must report a fatal fault. Then the group destroyed. Looped.
 *
 * cc -O2 -o pt_job pt_job.c -I/usr/local/include/libdrm -I.   (panthor_drm.h beside it)
 * usage: pt_job [rounds [fault]]   ("fault" adds a stream at an unmapped address)
 *        pt_job rounds idle MS     one group throughout: the first job loads two registers and
 *                                  adds, each later one only adds, by the registers the group
 *                                  kept while it was idle for MS milliseconds. Over 50 the
 *                                  driver has cut the GPU's power in between.
 *        pt_job rounds hang KIND   the firmware stopped (dev.panthor.0.test_hang = KIND, as root)
 *                                  under a job that never ends: the job must fail and its
 *                                  group say why, a group that was suspended in memory must go
 *                                  on with its registers, and a new one must work.
 *        pt_job 1 endless MS       a job that never ends, waited for MS milliseconds; then the
 *                                  program ends with it still running, which must stop it (with
 *                                  MS under the driver's limit of 5 s).
 *        pt_job rounds limit GROUPS
 *                                  GROUPS groups with a job that never ends and one behind it,
 *                                  beside a group that always has work in flight. The driver
 *                                  must end each of the first, with both jobs released and the
 *                                  group timed out, once it has run for 5 s: up to three do
 *                                  so all the time, and more take turns. Nothing else ends: the
 *                                  busy group goes on, and the GPU is not reset.
 *        pt_job rounds share GROUPS [LOW]
 *                                  GROUPS groups of medium priority and LOW of low priority,
 *                                  each adding to a word of its own without end, for 3 s: the
 *                                  equal ones must get equal shares, and each low one some.
 */
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/sysctl.h>
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#include <drm.h>
#include "panthor_drm.h"

#define STREAM_VA 0x1000000ULL
#define TARGET_VA 0x2000000ULL

static int fd;

static int
x(unsigned long req, void *arg, const char *what)
{
	if (ioctl(fd, req, arg) != 0) {
		printf("pt_job: %s: %s\n", what, strerror(errno));
		return (-1);
	}
	return (0);
}

static uint64_t
mov48(int r, uint64_t imm)
{
	return (1ULL << 56 | (uint64_t)r << 48 | (imm & 0xffffffffffffULL));
}

static int
bo(uint32_t vm, uint64_t va, uint32_t *h, volatile uint64_t **cpu)
{
	struct drm_panthor_bo_create c = { .size = 4096 };
	struct drm_panthor_bo_mmap_offset m;
	struct drm_panthor_vm_bind_op op;
	struct drm_panthor_vm_bind b;

	if (x(DRM_IOCTL_PANTHOR_BO_CREATE, &c, "BO_CREATE"))
		return (-1);
	memset(&m, 0, sizeof(m));
	m.handle = c.handle;
	if (x(DRM_IOCTL_PANTHOR_BO_MMAP_OFFSET, &m, "BO_MMAP_OFFSET"))
		return (-1);
	void *p = mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_SHARED, fd, m.offset);
	if (p == MAP_FAILED) {
		printf("pt_job: mmap: %s\n", strerror(errno));
		return (-1);
	}
	memset(&op, 0, sizeof(op));
	op.flags = DRM_PANTHOR_VM_BIND_OP_TYPE_MAP | DRM_PANTHOR_VM_BIND_OP_MAP_UNCACHED;
	op.bo_handle = c.handle;
	op.va = va;
	op.size = 4096;
	memset(&b, 0, sizeof(b));
	b.vm_id = vm;
	b.ops = (struct drm_panthor_obj_array)DRM_PANTHOR_OBJ_ARRAY(1, &op);
	if (x(DRM_IOCTL_PANTHOR_VM_BIND, &b, "VM_BIND"))
		return (-1);
	*h = c.handle;
	*cpu = p;
	return (0);
}

static int
submit(uint32_t group, uint64_t va, uint32_t size, uint32_t syncobj)
{
	struct drm_panthor_sync_op sop = { .flags = DRM_PANTHOR_SYNC_OP_SIGNAL |
	    DRM_PANTHOR_SYNC_OP_HANDLE_TYPE_SYNCOBJ, .handle = syncobj };
	struct drm_panthor_queue_submit qs;
	struct drm_panthor_group_submit gs;

	memset(&qs, 0, sizeof(qs));
	qs.stream_addr = va;
	qs.stream_size = size;
	qs.syncs = (struct drm_panthor_obj_array)DRM_PANTHOR_OBJ_ARRAY(1, &sop);
	memset(&gs, 0, sizeof(gs));
	gs.group_handle = group;
	gs.queue_submits = (struct drm_panthor_obj_array)DRM_PANTHOR_OBJ_ARRAY(1, &qs);
	return (x(DRM_IOCTL_PANTHOR_GROUP_SUBMIT, &gs, "GROUP_SUBMIT"));
}

static int
wait1(uint32_t syncobj, int64_t ns)
{
	struct drm_syncobj_wait w;
	struct timespec now;

	/* The deadline is absolute, on the monotonic clock. */
	clock_gettime(CLOCK_MONOTONIC, &now);
	memset(&w, 0, sizeof(w));
	w.handles = (uintptr_t)&syncobj;
	w.count_handles = 1;
	w.timeout_nsec = (int64_t)now.tv_sec * 1000000000LL + now.tv_nsec + ns;
	return (ioctl(fd, DRM_IOCTL_SYNCOBJ_WAIT, &w) == 0 ? 0 : -errno);
}

static uint64_t
now_us(void)
{
	struct timespec t;

	clock_gettime(CLOCK_MONOTONIC, &t);
	return ((uint64_t)t.tv_sec * 1000000 + t.tv_nsec / 1000);
}

/* Jobs of one group, idle between them. */
static int
idle_rounds(uint32_t group, volatile uint64_t *stream, volatile uint64_t *target, int rounds,
    int ms)
{
	uint64_t sum = 0, most = 0;
	int failures = 0;

	target[0] = 0;
	stream[0] = mov48(0, TARGET_VA);
	stream[1] = mov48(2, 5);
	stream[2] = 0x33ULL << 56 | 0ULL << 40 | 2ULL << 32 | 1;
	/* The add alone, at the next address a stream may start at. */
	stream[8] = stream[2];
	__sync_synchronize();
	for (int r = 0; r < rounds; r++) {
		struct drm_syncobj_create sc = { 0 };
		struct drm_syncobj_destroy sd = { 0 };

		if (x(DRM_IOCTL_SYNCOBJ_CREATE, &sc, "SYNCOBJ_CREATE"))
			return (failures + 1);
		uint64_t t = now_us();
		if (r == 0 ? submit(group, STREAM_VA, 24, sc.handle) :
		    submit(group, STREAM_VA + 64, 8, sc.handle))
			return (failures + 1);
		int w = wait1(sc.handle, 2000000000LL);
		t = now_us() - t;
		if (w != 0 || target[0] != 5 * (uint64_t)(r + 1)) {
			printf("pt_job: job %d %s, target reads %llu, not %d\n", r,
			    w == 0 ? "signalled" : strerror(-w),
			    (unsigned long long)target[0], 5 * (r + 1));
			failures++;
		}
		if (r > 0) {
			sum += t;
			if (t > most)
				most = t;
		}
		sd.handle = sc.handle;
		x(DRM_IOCTL_SYNCOBJ_DESTROY, &sd, "SYNCOBJ_DESTROY");
		usleep(ms * 1000);
	}
	if (rounds > 1)
		printf("pt_job: idle %d ms: a job took %llu us, at most %llu\n", ms,
		    (unsigned long long)(sum / (rounds - 1)), (unsigned long long)most);
	return (failures);
}

static int
group_new_at(uint32_t vm, const struct drm_panthor_gpu_info *gi, int priority, uint32_t *handle)
{
	struct drm_panthor_queue_create qc = { .priority = 1, .ringbuf_size = 4096 };
	struct drm_panthor_group_create gc;

	memset(&gc, 0, sizeof(gc));
	gc.queues = (struct drm_panthor_obj_array)DRM_PANTHOR_OBJ_ARRAY(1, &qc);
	gc.max_compute_cores = gc.max_fragment_cores = __builtin_popcountll(gi->shader_present);
	gc.max_tiler_cores = 1;
	gc.priority = priority;
	gc.compute_core_mask = gc.fragment_core_mask = gi->shader_present;
	gc.tiler_core_mask = gi->tiler_present;
	gc.vm_id = vm;
	if (x(DRM_IOCTL_PANTHOR_GROUP_CREATE, &gc, "GROUP_CREATE"))
		return (-1);
	*handle = gc.group_handle;
	return (0);
}

static int
group_new(uint32_t vm, const struct drm_panthor_gpu_info *gi, uint32_t *handle)
{
	return (group_new_at(vm, gi, PANTHOR_GROUP_PRIORITY_MEDIUM, handle));
}

/* One job of `size` bytes at `va`, waited for `ns`: 0, or the wait's error, or 1 if refused. */
static int
run(uint32_t group, uint64_t va, uint32_t size, int64_t ns, uint32_t *syncobj)
{
	struct drm_syncobj_create sc = { 0 };

	if (x(DRM_IOCTL_SYNCOBJ_CREATE, &sc, "SYNCOBJ_CREATE") ||
	    submit(group, va, size, sc.handle))
		return (1);
	if (syncobj != NULL)
		*syncobj = sc.handle;
	return (wait1(sc.handle, ns));
}

static uint32_t
state_of(uint32_t group)
{
	struct drm_panthor_group_get_state st = { .group_handle = group };

	return (x(DRM_IOCTL_PANTHOR_GROUP_GET_STATE, &st, "GROUP_GET_STATE") ? ~0u : st.state);
}

static int
hang_round(uint32_t vm, const struct drm_panthor_gpu_info *gi, volatile uint64_t *stream,
    volatile uint64_t *target, int kind)
{
	uint32_t kept, hung, after, so;
	uint64_t t;
	int w, bad = 0;

	target[0] = 0;
	stream[0] = mov48(0, TARGET_VA);
	stream[1] = mov48(2, 5);
	stream[2] = 0x33ULL << 56 | 0ULL << 40 | 2ULL << 32 | 1;
	stream[8] = stream[2];
	/* BRANCH, always, to itself: the stream is still running when the firmware is gone. */
	stream[16] = 0x16ULL << 56 | 6ULL << 28 | 0xffff;
	__sync_synchronize();

	/* One group with registers of its own, suspended as the GPU loses its power. */
	if (group_new(vm, gi, &kept) || run(kept, STREAM_VA, 24, 2000000000LL, NULL) != 0)
		return (1);
	usleep(200000);
	/* One with a job that does not end. */
	if (group_new(vm, gi, &hung))
		return (1);
	w = run(hung, STREAM_VA + 128, 8, 300000000LL, &so);
	if (w == 0 || w == 1) {
		printf("pt_job: the endless job %s\n", w == 0 ? "ended" : "was refused");
		return (1);
	}
	t = now_us();
	if (sysctlbyname("dev.panthor.0.test_hang", NULL, NULL, &kind, sizeof(kind)) != 0) {
		printf("pt_job: test_hang: %s\n", strerror(errno));
		return (1);
	}
	w = wait1(so, 30000000000LL);
	t = now_us() - t;
	printf("pt_job: hang %d: the job %s after %llu us, group state %#x\n", kind,
	    w == 0 ? "was released" : strerror(-w), (unsigned long long)t, state_of(hung));
	/* TIMEDOUT and INNOCENT: the firmware's fault, not the group's. */
	bad += w != 0 || state_of(hung) != 5;
	/* It takes no more work. */
	struct drm_syncobj_create sc = { 0 };
	x(DRM_IOCTL_SYNCOBJ_CREATE, &sc, "SYNCOBJ_CREATE");
	bad += submit(hung, STREAM_VA, 24, sc.handle) == 0;
	/* The suspended one adds by the registers it had. */
	w = run(kept, STREAM_VA + 64, 8, 2000000000LL, NULL);
	printf("pt_job: the suspended group: %s, target reads %llu, state %#x\n",
	    w == 0 ? "done" : "failed", (unsigned long long)target[0], state_of(kept));
	bad += w != 0 || target[0] != 10 || state_of(kept) != 0;
	if (group_new(vm, gi, &after))
		return (bad + 1);
	w = run(after, STREAM_VA, 24, 2000000000LL, NULL);
	printf("pt_job: a new group: %s, target reads %llu\n", w == 0 ? "done" : "failed",
	    (unsigned long long)target[0]);
	bad += w != 0 || target[0] != 15;
	uint32_t all[3] = { kept, hung, after };
	for (int k = 0; k < 3; k++) {
		struct drm_panthor_group_destroy gd = { .group_handle = all[k] };
		bad += x(DRM_IOCTL_PANTHOR_GROUP_DESTROY, &gd, "GROUP_DESTROY") != 0;
	}
	return (bad);
}

static long
resets(void)
{
	char s[32] = "";
	size_t n = sizeof(s) - 1;

	return (sysctlbyname("dev.panthor.0.resets", s, &n, NULL, 0) != 0 ? -1 : atol(s));
}

static int
limit_round(uint32_t vm, const struct drm_panthor_gpu_info *gi, volatile uint64_t *stream,
    volatile uint64_t *target, int groups)
{
	uint32_t busy, after, stuck[8], first[8], behind[8];
	uint32_t ahead[2] = { 0, 0 };
	uint64_t start, ended[8] = { 0 }, jobs = 0, longest = 0;
	long before = resets();
	int bad = 0, left = groups;

	if (groups < 1 || groups > 6)
		return (printf("pt_job: 1 to 6 groups\n"), 1);
	target[0] = 0;
	stream[0] = mov48(0, TARGET_VA);
	stream[1] = mov48(2, 5);
	stream[2] = 0x33ULL << 56 | 0ULL << 40 | 2ULL << 32 | 1;
	stream[16] = 0x16ULL << 56 | 6ULL << 28 | 0xffff;
	__sync_synchronize();
	if (group_new(vm, gi, &busy))
		return (1);
	start = now_us();
	for (int k = 0; k < groups; k++) {
		struct drm_syncobj_create a = { 0 }, b = { 0 };

		if (group_new(vm, gi, &stuck[k]) ||
		    x(DRM_IOCTL_SYNCOBJ_CREATE, &a, "SYNCOBJ_CREATE") ||
		    x(DRM_IOCTL_SYNCOBJ_CREATE, &b, "SYNCOBJ_CREATE") ||
		    submit(stuck[k], STREAM_VA + 128, 8, a.handle) ||
		    submit(stuck[k], STREAM_VA, 24, b.handle))
			return (1);
		first[k] = a.handle;
		behind[k] = b.handle;
	}
	/* The busy group: a job is submitted before the one ahead of it is waited for. */
	while (left > 0 && now_us() - start < 60000000) {
		struct drm_syncobj_create sc = { 0 };

		if (x(DRM_IOCTL_SYNCOBJ_CREATE, &sc, "SYNCOBJ_CREATE") ||
		    submit(busy, STREAM_VA, 24, sc.handle))
			return (1);
		jobs++;
		if (ahead[0] != 0) {
			struct drm_syncobj_destroy sd = { .handle = ahead[0] };
			uint64_t t = now_us();
			/* It may be kept waiting by the endless ones, but not for good. */
			if (wait1(ahead[0], 60000000000LL) != 0 || state_of(busy) != 0) {
				printf("pt_job: the busy group was lost after %llu ms, state %#x\n",
				    (unsigned long long)((now_us() - start) / 1000), state_of(busy));
				return (bad + 1);
			}
			if (now_us() - t > longest)
				longest = now_us() - t;
			x(DRM_IOCTL_SYNCOBJ_DESTROY, &sd, "SYNCOBJ_DESTROY");
		}
		ahead[0] = ahead[1];
		ahead[1] = sc.handle;
		for (int k = 0; k < groups; k++)
			if (ended[k] == 0 && wait1(first[k], 0) == 0) {
				ended[k] = now_us() - start;
				left--;
			}
	}
	for (int k = 0; k < 2; k++)
		bad += ahead[k] != 0 && wait1(ahead[k], 2000000000LL) != 0;
	for (int k = 0; k < groups; k++) {
		struct drm_syncobj_create sc = { 0 };
		uint32_t state = state_of(stuck[k]);
		int w = wait1(behind[k], 0);

		printf("pt_job: endless job %d: %s after %llu ms, the one behind it %s, state %#x\n",
		    k, ended[k] != 0 ? "released" : "still running",
		    (unsigned long long)(ended[k] / 1000), w == 0 ? "released" : strerror(-w),
		    state);
		/* TIMEDOUT alone: neither a fault, nor innocent. */
		bad += ended[k] < 4900000 || ended[k] > (groups > 3 ? 12500000 : 6500000) || w != 0 || state != 1;
		x(DRM_IOCTL_SYNCOBJ_CREATE, &sc, "SYNCOBJ_CREATE");
		bad += submit(stuck[k], STREAM_VA, 24, sc.handle) == 0;
	}
	printf("pt_job: the busy group: %llu jobs, the longest %llu ms, target reads %llu, "
	    "state %#x; resets %ld to %ld\n", (unsigned long long)jobs,
	    (unsigned long long)(longest / 1000), (unsigned long long)target[0], state_of(busy), before,
	    resets());
	/* A job behind an endless one never ran, so only the busy group added. */
	bad += target[0] != 5 * jobs || state_of(busy) != 0 || resets() != before;
	/* The address space is still good. */
	target[0] = 0;
	bad += group_new(vm, gi, &after) != 0 ||
	    run(after, STREAM_VA, 24, 2000000000LL, NULL) != 0 || target[0] != 5;
	for (int k = 0; k < groups + 2; k++) {
		struct drm_panthor_group_destroy gd = { .group_handle =
		    k < groups ? stuck[k] : k == groups ? busy : after };
		bad += x(DRM_IOCTL_PANTHOR_GROUP_DESTROY, &gd, "GROUP_DESTROY") != 0;
	}
	return (bad);
}

static int
share_round(uint32_t vm, const struct drm_panthor_gpu_info *gi, volatile uint64_t *stream,
    volatile uint64_t *target, int medium, int low)
{
	uint32_t group[24], so[24];
	uint64_t t, least = ~0ULL, most = 0, slowest;
	int n = medium + low, bad = 0;
	long before = resets();

	if (medium < 1 || low < 0 || n > 24)
		return (printf("pt_job: 1 to 24 groups\n"), 1);
	for (int k = 0; k < n; k++) {
		volatile uint64_t *p = stream + 32 + 8 * k;

		target[8 * k] = 0;
		p[0] = mov48(0, TARGET_VA + 64 * k);
		p[1] = mov48(2, 1);
		p[2] = 0x33ULL << 56 | 0ULL << 40 | 2ULL << 32 | 1;
		/* Back to the addition, always. */
		p[3] = 0x16ULL << 56 | 6ULL << 28 | 0xfffe;
	}
	__sync_synchronize();
	for (int k = 0; k < n; k++) {
		struct drm_syncobj_create sc = { 0 };

		if (group_new_at(vm, gi, k < medium ? PANTHOR_GROUP_PRIORITY_MEDIUM :
		    PANTHOR_GROUP_PRIORITY_LOW, &group[k]) ||
		    x(DRM_IOCTL_SYNCOBJ_CREATE, &sc, "SYNCOBJ_CREATE"))
			return (1);
		so[k] = sc.handle;
	}
	for (int k = 0; k < n; k++)
		if (submit(group[k], STREAM_VA + 256 + 64 * k, 32, so[k]))
			return (1);
	usleep(3000000);
	for (int k = 0; k < n; k++) {
		uint64_t v = target[8 * k];
		uint32_t state = state_of(group[k]);

		printf("pt_job: %s group %d: %llu additions, state %#x\n",
		    k < medium ? "medium" : "low", k, (unsigned long long)v, state);
		bad += v == 0 || state != 0;
		if (k < medium) {
			least = v < least ? v : least;
			most = v > most ? v : most;
		}
	}
	slowest = 0;
	for (int k = 0; k < n; k++) {
		struct drm_panthor_group_destroy gd = { .group_handle = group[k] };

		t = now_us();
		bad += x(DRM_IOCTL_PANTHOR_GROUP_DESTROY, &gd, "GROUP_DESTROY") != 0;
		t = now_us() - t;
		slowest = t > slowest ? t : slowest;
		bad += wait1(so[k], 0) != 0;
	}
	printf("pt_job: the least is %llu%% of the most; a group went in %llu us at most; "
	    "resets %ld to %ld\n", (unsigned long long)(most ? least * 100 / most : 0),
	    (unsigned long long)slowest, before, resets());
	bad += least * 10 < most * 7 || resets() != before;
	return (bad);
}

int
main(int argc, char **argv)
{
	int rounds = argc > 1 ? atoi(argv[1]) : 3;
	struct drm_panthor_gpu_info gi;
	struct drm_panthor_dev_query q;

	fd = open("/dev/dri/renderD128", O_RDWR | O_CLOEXEC);
	if (fd < 0)
		return (printf("pt_job: open: %s\n", strerror(errno)), 1);
	memset(&gi, 0, sizeof(gi));
	q = (struct drm_panthor_dev_query){ .type = DRM_PANTHOR_DEV_QUERY_GPU_INFO,
	    .size = sizeof(gi), .pointer = (uintptr_t)&gi };
	if (x(DRM_IOCTL_PANTHOR_DEV_QUERY, &q, "GPU_INFO"))
		return (1);
	printf("pt_job: gpu_id %#x shader_present %#llx\n", gi.gpu_id,
	    (unsigned long long)gi.shader_present);

	struct drm_panthor_vm_create vc = { 0 };
	if (x(DRM_IOCTL_PANTHOR_VM_CREATE, &vc, "VM_CREATE"))
		return (1);
	printf("pt_job: VM %u, user range %#llx\n", vc.id,
	    (unsigned long long)vc.user_va_range);
	uint32_t sh, th;
	volatile uint64_t *stream, *target;
	if (bo(vc.id, STREAM_VA, &sh, &stream) || bo(vc.id, TARGET_VA, &th, &target))
		return (1);

	int failures = 0;
	for (int r = 0; r < rounds; r++) {
		if (argc > 3 && strcmp(argv[2], "endless") == 0) {
			uint32_t g;
			stream[16] = 0x16ULL << 56 | 6ULL << 28 | 0xffff;
			__sync_synchronize();
			if (group_new(vc.id, &gi, &g))
				return (1);
			uint64_t t = now_us();
			int w = run(g, STREAM_VA + 128, 8, atoi(argv[3]) * 1000000LL, NULL);
			printf("pt_job: the endless job: %s after %llu us, group state %#x\n",
			    w == 0 ? "released" : strerror(-w),
			    (unsigned long long)(now_us() - t), state_of(g));
			break;
		}
		if (argc > 3 && strcmp(argv[2], "limit") == 0) {
			failures += limit_round(vc.id, &gi, stream, target, atoi(argv[3]));
			continue;
		}
		if (argc > 3 && strcmp(argv[2], "share") == 0) {
			failures += share_round(vc.id, &gi, stream, target, atoi(argv[3]),
			    argc > 4 ? atoi(argv[4]) : 0);
			continue;
		}
		if (argc > 3 && strcmp(argv[2], "hang") == 0) {
			failures += hang_round(vc.id, &gi, stream, target, atoi(argv[3]));
			continue;
		}
		struct drm_syncobj_create sc = { 0 };
		if (x(DRM_IOCTL_SYNCOBJ_CREATE, &sc, "SYNCOBJ_CREATE"))
			return (1);
		struct drm_panthor_queue_create qc = { .priority = 1, .ringbuf_size = 4096 };
		struct drm_panthor_group_create gc;
		memset(&gc, 0, sizeof(gc));
		gc.queues = (struct drm_panthor_obj_array)DRM_PANTHOR_OBJ_ARRAY(1, &qc);
		gc.max_compute_cores = gc.max_fragment_cores =
		    __builtin_popcountll(gi.shader_present);
		gc.max_tiler_cores = 1;
		gc.priority = PANTHOR_GROUP_PRIORITY_MEDIUM;
		gc.compute_core_mask = gc.fragment_core_mask = gi.shader_present;
		gc.tiler_core_mask = gi.tiler_present;
		gc.vm_id = vc.id;
		if (x(DRM_IOCTL_PANTHOR_GROUP_CREATE, &gc, "GROUP_CREATE"))
			return (1);

		if (argc > 3 && strcmp(argv[2], "idle") == 0) {
			failures = idle_rounds(gc.group_handle, stream, target, rounds,
			    atoi(argv[3]));
			break;
		}

		/* The job: [TARGET] += 5. */
		target[0] = 0;
		stream[0] = mov48(0, TARGET_VA);
		stream[1] = mov48(2, 5);
		stream[2] = 0x33ULL << 56 | 0ULL << 40 | 2ULL << 32 | 1;
		__sync_synchronize();
		if (submit(gc.group_handle, STREAM_VA, 24, sc.handle))
			return (1);
		int w = wait1(sc.handle, 2000000000LL);
		printf("pt_job: round %d: job %s, target reads %llu\n", r,
		    w == 0 ? "signalled" : strerror(-w),
		    (unsigned long long)target[0]);
		if (w != 0 || target[0] != 5)
			failures++;

		/* A stream nothing maps: the group faults. */
		struct drm_syncobj_create sc2 = { 0 };
		x(DRM_IOCTL_SYNCOBJ_CREATE, &sc2, "SYNCOBJ_CREATE");
		if (argc > 2 && strcmp(argv[2], "fault") == 0 &&
		    submit(gc.group_handle, 0x7000000ULL, 8, sc2.handle) == 0) {
			int w2 = wait1(sc2.handle, 1000000000LL);
			struct drm_panthor_group_get_state st = { .group_handle = gc.group_handle };
			x(DRM_IOCTL_PANTHOR_GROUP_GET_STATE, &st, "GROUP_GET_STATE");
			printf("pt_job: round %d: bad stream %s, group state %#x fatal %#x\n",
			    r, w2 == 0 ? "signalled" : strerror(-w2), st.state,
			    st.fatal_queues);
			if (st.state == 0)
				failures++;
		}
		struct drm_panthor_group_destroy gd = { .group_handle = gc.group_handle };
		if (x(DRM_IOCTL_PANTHOR_GROUP_DESTROY, &gd, "GROUP_DESTROY"))
			failures++;
	}
	close(fd);
	printf("pt_job: %s (%d failures in %d rounds)\n", failures ? "FAIL" : "PASS",
	    failures, rounds);
	return (failures != 0);
}
