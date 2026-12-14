/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * kld: loadable modules (AbyssBSD docs/MODULES.md section 9), with the test
 * module for QEMU's `edu` device, /boot/kernel/ktest_edu.ko, and the copies of
 * it that are each broken in one way.  It checks the refusals (another build, a
 * relocation into the text, an import the kernel lacks, a misaligned
 * PT_GNU_RELRO, a missing dependency, an unprivileged caller), what kldstat,
 * kldfind, modfind and the walks show of a loaded file, reads and writes
 * through /dev/edu0, unloading with the node open, and a loop of loads and
 * unloads while other processes do I/O and keep calls in the module's sysctl
 * (each unload has the module's thread to wait for too).  With a graphics card
 * there, that a graphics module stays while anything of the card is open.  Without the module files (on FreeBSD)
 * it does nothing; without the device it checks all but the I/O.
 *
 * With the kenv variable abyss.test.kld_securelevel set, it ends by raising
 * kern.securelevel, which cannot be lowered again, and checks that nothing
 * loads or unloads then.  Only a boot that runs no other program sets it.
 *
 * Exits 0 on success; prints what failed otherwise.
 *
 * Links with: -lthr
 */

#include <sys/param.h>
#include <sys/ioccom.h>
#include <sys/ioctl.h>
#include <sys/linker.h>
#include <sys/module.h>
#include <sys/stat.h>
#include <sys/sysctl.h>
#include <sys/wait.h>

#include <errno.h>
#include <fcntl.h>
#include <kenv.h>
#include <pthread.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define	DIR	"/boot/kernel/"
#define	MODULE	"ktest_edu"
#define	NODE	"/dev/edu0"
#define	SLOW	"dev.edu.0.slow"
#define	GRAPHICS "amdgpu"
#define	CARD	"/dev/dri/card0"

/* Loads and unloads of the stress loop. */
#define	ROUNDS	200

static int failed;

#define	CHECK(cond, ...) do {						\
	if (!(cond)) {							\
		printf("kld: line %d: %s: ", __LINE__, #cond);		\
		printf(__VA_ARGS__);					\
		printf("\n");						\
		failed = 1;						\
	}								\
} while (0)

/* `r` failed with `want`. */
#define	FAILS(r, want) do {						\
	errno = 0;							\
	int got_ = (r);							\
	CHECK(got_ == -1 && errno == (want), "%d, %s", got_,		\
	    strerror(errno));						\
} while (0)

/* 0 if the factorial of `n` came back right, else the errno of what failed. */
static int
factorial(int fd, uint32_t n, uint32_t want)
{
	uint32_t got = 0;

	if (write(fd, &n, sizeof(n)) != sizeof(n))
		return (errno);
	if (pread(fd, &got, sizeof(got), 0) != sizeof(got))
		return (errno);
	/* Another process may have computed in between: any factorial asked. */
	if (got != want && got != 120 && got != 720 && got != 5040)
		return (EDOM);
	return (0);
}

static void
refusals(void)
{
	static const struct {
		const char *file;
		int error;
	} bad[] = {
		{ DIR "ktest_otherbuild.ko", ENOEXEC },
		{ DIR "ktest_badreloc.ko", ENOEXEC },
		{ DIR "ktest_noimport.ko", ENOEXEC },
		{ DIR "ktest_relro.ko", ENOEXEC },
		{ DIR "ktest_nodep.ko", ENOENT },
		{ DIR "no_such_module.ko", ENOENT },
		{ "/dev/null", ENOENT },
		{ "no_such_module", ENOENT },
	};
	size_t i;

	for (i = 0; i < nitems(bad); i++) {
		errno = 0;
		int id = kldload(bad[i].file);
		CHECK(id == -1 && errno == bad[i].error, "%s: %d, %s",
		    bad[i].file, id, strerror(errno));
	}
	/* Nothing of them is left. */
	FAILS(kldfind("ktest_nodep.ko"), ENOENT);
	FAILS(modfind("ktest_nodep"), ENOENT);
	FAILS(modfind(MODULE), ENOENT);
	CHECK(access(NODE, F_OK) != 0, "%s is there", NODE);
}

/* An unprivileged process may neither load nor unload `id`. */
static void
unprivileged(int id)
{
	pid_t pid;
	int status;

	pid = fork();
	if (pid == 0) {
		failed = 0;
		if (setuid(65534) != 0)
			_exit(2);
		FAILS(kldload(DIR "ktest_nodep.ko"), EPERM);
		if (id >= 0)
			FAILS(kldunload(id), EPERM);
		fflush(stdout);
		_exit(failed);
	}
	CHECK(pid > 0 && waitpid(pid, &status, 0) == pid && status == 0,
	    "the unprivileged child: %#x", status);
}

/* What the system shows of the loaded file `id`. */
static void
listed(int id)
{
	struct kld_file_stat st = { .version = sizeof(st) };
	struct module_stat mst = { .version = sizeof(mst) };
	int i, mod, found;

	CHECK(kldfind(MODULE ".ko") == id, "%s", strerror(errno));
	CHECK(kldstat(id, &st) == 0, "%s", strerror(errno));
	CHECK(strcmp(st.name, MODULE ".ko") == 0, "%s", st.name);
	CHECK(strcmp(st.pathname, DIR MODULE ".ko") == 0, "%s", st.pathname);
	CHECK(st.id == id && st.address != NULL && st.size >= 4096,
	    "id %d size %zu", st.id, st.size);

	mod = kldfirstmod(id);
	CHECK(mod > 0, "%s", strerror(errno));
	CHECK(modfind(MODULE) == mod, "%s", strerror(errno));
	CHECK(modstat(mod, &mst) == 0 && strcmp(mst.name, MODULE) == 0,
	    "%s", mst.name);
	CHECK(modfnext(mod) == 0, "a second module");

	found = 0;
	for (i = kldnext(0); i > 0; i = kldnext(i))
		found += i == id;
	CHECK(i == 0 && found == 1, "kldnext: %d", found);
	found = 0;
	for (i = modnext(0); i > 0; i = modnext(i))
		found += i == mod;
	CHECK(i == 0 && found == 1, "modnext: %d", found);
}

/* Reads and writes /dev/edu0 until it goes, which must be as a device that is gone. */
static void
user(void)
{
	int fd, e;

	for (;;) {
		fd = open(NODE, O_RDWR);
		if (fd < 0) {
			e = errno;
		} else {
			do
				e = factorial(fd, 6, 720);
			while (e == 0);
			close(fd);
		}
		if (e != ENOENT && e != ENXIO) {
			printf("kld: the reader: %s\n", strerror(e));
			fflush(stdout);
			_exit(1);
		}
		usleep(100);
	}
}

/* Keeps calls in the module's code through its sysctl, which comes and goes. */
static void
writer(void)
{
	int one = 1;

	for (;;) {
		if (sysctlbyname(SLOW, NULL, NULL, &one, sizeof(one)) != 0 &&
		    errno != ENOENT) {
			printf("kld: the writer: %s\n", strerror(errno));
			fflush(stdout);
			_exit(1);
		}
		usleep(100);
	}
}

static void
stress(void)
{
	pid_t users[3];
	size_t i;
	int held, id, round, status;

	for (i = 0; i < nitems(users); i++) {
		users[i] = fork();
		if (users[i] == 0) {
			if (i == 0)
				writer();
			user();
		}
		CHECK(users[i] > 0, "fork: %s", strerror(errno));
	}
	held = -1;
	for (round = 0; round < ROUNDS && !failed; round++) {
		id = kldload(MODULE);
		CHECK(id > 0, "round %d: %s", round, strerror(errno));
		if (id <= 0)
			break;
		/* A file opened before this load stays dead. */
		if (held >= 0) {
			CHECK(factorial(held, 5, 120) == ENXIO, "round %d", round);
			close(held);
		}
		held = open(NODE, O_RDWR);
		CHECK(held >= 0, "round %d: %s", round, strerror(errno));
		CHECK(factorial(held, 5, 120) == 0, "round %d: %s", round,
		    strerror(errno));
		/* Sometimes at once, sometimes in the middle of the others' I/O. */
		usleep(round % 7 * 300);
		CHECK(kldunloadf(id, round % 5 == 0 ? LINKER_UNLOAD_FORCE :
		    LINKER_UNLOAD_NORMAL) == 0, "round %d: %s", round,
		    strerror(errno));
	}
	if (held >= 0)
		close(held);
	for (i = 0; i < nitems(users); i++) {
		if (users[i] <= 0)
			continue;
		/* It ends by itself only if it met something unexpected. */
		CHECK(waitpid(users[i], &status, WNOHANG) == 0,
		    "a reader ended: %#x", status);
		kill(users[i], SIGKILL);
		waitpid(users[i], &status, 0);
	}
}

/* The requests of the graphics interface a mode set takes (base has no headers for them). */
struct card_res {
	uint64_t fb_ids, crtc_ids, connector_ids, encoder_ids;
	uint32_t count_fbs, count_crtcs, count_connectors, count_encoders;
	uint32_t min_width, max_width, min_height, max_height;
};
struct mode_info {
	uint32_t clock;
	uint16_t hdisplay, hsync_start, hsync_end, htotal, hskew;
	uint16_t vdisplay, vsync_start, vsync_end, vtotal, vscan;
	uint32_t vrefresh, flags, type;
	char name[32];
};
struct get_connector {
	uint64_t encoders, modes, props, prop_values;
	uint32_t count_modes, count_props, count_encoders;
	uint32_t encoder_id, connector_id, connector_type, connector_type_id;
	uint32_t connection, mm_width, mm_height, subpixel, pad;
};
struct create_dumb {
	uint32_t height, width, bpp, flags, handle, pitch;
	uint64_t size;
};
struct add_fb {
	uint32_t fb_id, width, height, pitch, bpp, depth, handle;
};
struct set_crtc {
	uint64_t connectors;
	uint32_t count_connectors, crtc_id, fb_id, x, y, gamma_size, mode_valid;
	struct mode_info mode;
};
#define	GET_RESOURCES	_IOWR('d', 0xa0, struct card_res)
#define	SET_CRTC	_IOWR('d', 0xa2, struct set_crtc)
#define	GET_CONNECTOR	_IOWR('d', 0xa7, struct get_connector)
#define	ADD_FB		_IOWR('d', 0xae, struct add_fb)
#define	CREATE_DUMB	_IOWR('d', 0xb2, struct create_dumb)

/* Shows a buffer of its own on `fd`'s card, as a compositor does.  0 if it did. */
static int
show(int fd)
{
	uint32_t crtcs[8], connector_ids[8], connector;
	struct mode_info modes[64];
	struct card_res res = { 0 };
	struct get_connector conn = { 0 };
	struct create_dumb dumb = { .bpp = 32 };
	struct add_fb fb = { .bpp = 32, .depth = 24 };
	struct set_crtc crtc = { .count_connectors = 1, .mode_valid = 1 };

	if (ioctl(fd, GET_RESOURCES, &res) != 0 || res.count_crtcs == 0 ||
	    res.count_crtcs > nitems(crtcs) || res.count_connectors == 0 ||
	    res.count_connectors > nitems(connector_ids))
		return (-1);
	res.count_fbs = res.count_encoders = 0;
	res.crtc_ids = (uintptr_t)crtcs;
	res.connector_ids = (uintptr_t)connector_ids;
	if (ioctl(fd, GET_RESOURCES, &res) != 0)
		return (-1);
	connector = connector_ids[0];
	conn.connector_id = connector;
	if (ioctl(fd, GET_CONNECTOR, &conn) != 0 || conn.count_modes == 0 ||
	    conn.count_modes > nitems(modes))
		return (-1);
	conn.count_props = conn.count_encoders = 0;
	conn.modes = (uintptr_t)modes;
	if (ioctl(fd, GET_CONNECTOR, &conn) != 0)
		return (-1);
	dumb.width = fb.width = modes[0].hdisplay;
	dumb.height = fb.height = modes[0].vdisplay;
	if (ioctl(fd, CREATE_DUMB, &dumb) != 0)
		return (-1);
	fb.pitch = dumb.pitch;
	fb.handle = dumb.handle;
	if (ioctl(fd, ADD_FB, &fb) != 0)
		return (-1);
	crtc.connectors = (uintptr_t)&connector;
	crtc.crtc_id = crtcs[0];
	crtc.fb_id = fb.fb_id;
	crtc.mode = modes[0];
	return (ioctl(fd, SET_CRTC, &crtc));
}

/*
 * A graphics module stays while userland holds anything of a card, forced or
 * not, and goes once it holds nothing, whatever the display showed last.
 */
static void
graphics(void)
{
	int fd, id;

	if (access(DIR GRAPHICS ".ko", F_OK) != 0)
		return;
	id = kldload(GRAPHICS);
	CHECK(id > 0, "%s", strerror(errno));
	if (id <= 0)
		return;
	/* The framework the module depends on is part of the kernel. */
	CHECK(modfind("drmn") > 0, "%s", strerror(errno));
	fd = open(CARD, O_RDWR);
	if (fd >= 0) {
		FAILS(kldunload(id), EBUSY);
		FAILS(kldunloadf(id, LINKER_UNLOAD_FORCE), EBUSY);
		CHECK(show(fd) == 0, "%s", strerror(errno));
		CHECK(close(fd) == 0, "%s", strerror(errno));
	} else {
		CHECK(errno == ENOENT, "%s", strerror(errno));
	}
	CHECK(kldunload(id) == 0, "%s", strerror(errno));
	/* And the card can be opened again. */
	if (fd >= 0) {
		fd = open(CARD, O_RDWR);
		CHECK(fd >= 0 && close(fd) == 0, "%s", strerror(errno));
		if (!failed)
			printf("kld: graphics held\n");
	}
}

/* A count of the kernel heap's: vm.heap_live's objects, or vm.heap_pages' pages. */
static long
heap_count(const char *name)
{
	long count = 0;
	size_t len = sizeof(count);

	CHECK(sysctlbyname(name, &count, &len, NULL, 0) == 0, "%s",
	    strerror(errno));
	return (count);
}

/* Loads and unloads zfs.ko; false if the load failed. */
static int
zfs_once(void)
{
	int id;

	id = kldload(DIR "zfs.ko");
	CHECK(id > 0, "%s", strerror(errno));
	if (id <= 0)
		return (0);
	CHECK(modfind("zfs") > 0, "%s", strerror(errno));
	FAILS(kldload(DIR "zfs.ko"), EEXIST);
	CHECK(kldunload(id) == 0, "%s", strerror(errno));
	FAILS(modfind("zfs"), ENOENT);
	return (1);
}

/*
 * zfs.ko, which has no driver (docs/MODULES.md §5.4): OpenZFS starts and stops, with no
 * device yet (docs/ZFS.md §8 step 4), in a loop that leaves nothing behind.  An unload
 * with anything of the porting layer's still out fails; what the layer does not count, the
 * kernel heap's own count shows.
 */
static void
zfs(void)
{
	long before, after, pages, pages_after;
	int i, id, spl;

	if (access(DIR "zfs.ko", F_OK) != 0)
		return;
	for (i = 0; i < 2; i++) {
		if (!zfs_once())
			return;
	}
	sleep(1);
	before = heap_count("vm.heap_live");
	pages = heap_count("vm.heap_pages");
	for (i = 0; i < 8; i++) {
		if (!zfs_once())
			return;
	}
	sleep(1);
	after = heap_count("vm.heap_live");
	pages_after = heap_count("vm.heap_pages");
	printf("kld: heap %ld before 8 loads of zfs, %ld after\n", before, after);
	printf("kld: and %ld pages before, %ld after\n", pages, pages_after);
	/* Eight loads that each left one thing would show eight. */
	CHECK(after - before < 8, "%ld allocations more", after - before);
	CHECK(pages_after - pages < 8, "%ld pages more", pages_after - pages);

	/* With the cache up, the porting test has the page daemon run its hook. */
	id = kldload(DIR "zfs.ko");
	CHECK(id > 0, "%s", strerror(errno));
	if (id > 0 && access(DIR "ktest_spl.ko", F_OK) == 0) {
		spl = kldload(DIR "ktest_spl.ko");
		CHECK(spl > 0 && kldunload(spl) == 0, "%s", strerror(errno));
	}
	CHECK(id > 0 && kldunload(id) == 0, "%s", strerror(errno));
	printf("kld: zfs loads and unloads\n");
}

static void *
ends(void *arg)
{
	return (arg);
}

/*
 * ktest_spl.ko: zfs.ko's porting layer with a test of it in C (docs/ZFS.md §8 step 3). The
 * load runs the test, the unload fails if anything of it is still out, and a second round
 * finds that the first left nothing behind.
 */
static void
porting_layer(void)
{
	int i, id, status;
	pid_t pid;
	pthread_t thread;

	if (access(DIR "ktest_spl.ko", F_OK) != 0)
		return;
	for (i = 0; i < 2; i++) {
		id = kldload(DIR "ktest_spl.ko");
		CHECK(id > 0, "%s", strerror(errno));
		if (id <= 0)
			return;
		/* The layer's exit hook runs on every exit, a user process's too. */
		pid = fork();
		if (pid == 0)
			_exit(0);
		CHECK(pid > 0 && waitpid(pid, &status, 0) == pid && status == 0,
		    "%s", strerror(errno));
		CHECK(pthread_create(&thread, NULL, ends, NULL) == 0 &&
		    pthread_join(thread, NULL) == 0, "pthread");
		CHECK(kldunload(id) == 0, "%s", strerror(errno));
		FAILS(modfind("ktest_spl"), ENOENT);
	}
	printf("kld: zfs porting layer passes\n");
}

static void
securelevel(void)
{
	char value[8];
	int id, level = 1;

	if (kenv(KENV_GET, "abyss.test.kld_securelevel", value, sizeof(value)) < 0)
		return;
	id = kldload(MODULE);
	CHECK(id > 0, "%s", strerror(errno));
	CHECK(sysctlbyname("kern.securelevel", NULL, NULL, &level,
	    sizeof(level)) == 0, "%s", strerror(errno));
	FAILS(kldload(DIR "ktest_nodep.ko"), EPERM);
	FAILS(kldunload(id), EPERM);
	printf("kld: securelevel refused\n");
}

int
main(void)
{
	uint32_t n;
	int fd, id;

	if (access(DIR MODULE ".ko", F_OK) != 0)
		return (0);

	refusals();
	unprivileged(-1);

	id = kldload(MODULE);
	CHECK(id > 0, "%s", strerror(errno));
	if (id <= 0)
		return (1);
	listed(id);
	FAILS(kldload(MODULE), EEXIST);
	FAILS(kldload(DIR MODULE ".ko"), EEXIST);
	FAILS(kldunloadf(id, 7), EINVAL);
	FAILS(kldunload(1), EBUSY);
	unprivileged(id);

	fd = open(NODE, O_RDWR);
	if (fd >= 0) {
		CHECK(factorial(fd, 5, 120) == 0, "%s", strerror(errno));
		n = 10;
		CHECK(write(fd, &n, sizeof(n)) == sizeof(n), "%s",
		    strerror(errno));
		CHECK(pread(fd, &n, sizeof(n), 0) == sizeof(n) && n == 3628800,
		    "10! = %u", n);
		FAILS((int)write(fd, &n, 2), EINVAL);
	} else {
		CHECK(errno == ENOENT, "%s", strerror(errno));
		printf("kld: no edu device\n");
	}

	/* Unloaded with the node open. */
	CHECK(kldunload(id) == 0, "%s", strerror(errno));
	CHECK(access(NODE, F_OK) != 0, "%s is still there", NODE);
	if (fd >= 0) {
		n = 3;
		FAILS((int)write(fd, &n, sizeof(n)), ENXIO);
		FAILS((int)pread(fd, &n, sizeof(n), 0), ENXIO);
		CHECK(close(fd) == 0, "%s", strerror(errno));
	}
	FAILS(kldfind(MODULE ".ko"), ENOENT);
	FAILS(modfind(MODULE), ENOENT);
	FAILS(kldunload(id), ENOENT);

	if (fd >= 0)
		stress();
	graphics();
	zfs();
	porting_layer();

	securelevel();
	if (!failed)
		printf("kld: passed\n");
	return (failed);
}
