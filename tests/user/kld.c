/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * kld: loadable modules (AbyssBSD docs/drivers/modules.md §9), with the test
 * module for QEMU's `edu` device, ktest_edu.ko beside the kernel, and the copies of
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

#include <sys/acl.h>
#include <sys/disk.h>
#include <sys/extattr.h>
#include <sys/param.h>
#include <sys/mman.h>
#include <sys/mount.h>
#include <sys/ioccom.h>
#include <sys/ioctl.h>
#include <sys/linker.h>
#include <sys/module.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <sys/uio.h>
#include <sys/jail.h>
#include <sys/socket.h>
#include <sys/sysctl.h>
#include <sys/user.h>
#include <sys/resource.h>
#include <sys/wait.h>

#include <netinet/in.h>
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <inttypes.h>
#include <kenv.h>
#include <pthread.h>
#include <signal.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <sys/reboot.h>

/* SHA-256 (libmd), for files read from ZFS pools: the sysroot has no libmd. */
#include "lib/sha256c.c"
#include "../zfs/speed.h"

#define	DIR	"/boot/kernel.ABYSSBSD/"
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

/* Runs a command of FreeBSD's, /rescue's, and gives what it said and how it ended. */
static int
run(char *const argv[], char *out, size_t size)
{
	int p[2], status;
	size_t have = 0;
	ssize_t n;
	pid_t pid;

	CHECK(pipe(p) == 0, "%s", strerror(errno));
	pid = fork();
	if (pid == 0) {
		dup2(p[1], 1);
		dup2(p[1], 2);
		close(p[0]);
		close(p[1]);
		execv(argv[0], argv);
		_exit(127);
	}
	close(p[1]);
	while (have < size - 1 &&
	    (n = read(p[0], out + have, size - 1 - have)) > 0)
		have += n;
	out[have] = '\0';
	close(p[0]);
	CHECK(waitpid(pid, &status, 0) == pid, "%s", strerror(errno));
	return (WIFEXITED(status) ? WEXITSTATUS(status) : -1);
}

/* FreeBSD's ioctl of /dev/zfs: the command is elsewhere, at cmd. */
struct iocparm {
	uint32_t version;
	uint64_t cmd;
	uint64_t cmd_size;
};
#define ZFS_IOC_POOL_CONFIGS_REQUEST	_IOWR('Z', 0x04, struct iocparm)

/* Asks for the pools' configurations; answers the ioctl's errno. */
static void *
ask(void *arg)
{
	static char cmd[32768], configs[4096];
	struct iocparm parm = { .version = 15, .cmd = (uintptr_t)cmd };
	int fd = (int)(intptr_t)arg;

	memset(cmd, 0, sizeof(cmd));
	/*
	 * zc_nvlist_dst and zc_nvlist_dst_size, after zc_name and the source
	 * list's address and size.
	 */
	*(uint64_t *)(void *)(cmd + 1040) = (uintptr_t)configs;
	*(uint64_t *)(void *)(cmd + 1048) = sizeof(configs);
	return ((void *)(intptr_t)(ioctl(fd, ZFS_IOC_POOL_CONFIGS_REQUEST,
	    &parm) == 0 ? 0 : errno));
}

static uint64_t
number(const char *name)
{
	uint64_t v = 0;
	size_t len = sizeof(v);

	CHECK(sysctlbyname(name, &v, &len, NULL, 0) == 0, "%s: %s", name,
	    strerror(errno));
	return (v);
}

/* The boot cases for little memory say so. */
static int
small_guest(void)
{
	char v[8];

	return (kenv(KENV_GET, "abyss.test.kld_small", v, sizeof(v)) > 0);
}

/* vfs.zfs.* and kstat.zfs.*: the values libzfs asks for, writes, a tunable. */
static void
zfs_sysctls(void)
{
	char *all[] = { __DECONST(char *, "/rescue/sysctl"),
	    __DECONST(char *, "-a"), __DECONST(char *, "vfs.zfs"),
	    __DECONST(char *, "kstat.zfs"), NULL };
	static char out[65536];
	char s[32];
	uint64_t max;
	u_int u;
	size_t len;

	CHECK(number("vfs.zfs.version.ioctl") == 15, "version");
	/* The kernel environment set it before the load. */
	CHECK(number("vfs.zfs.txg.timeout") == 7, "the tunable");
	/* In a small guest 256M is more than there is, and is not applied. */
	CHECK((small_guest() ?
	    number("kstat.zfs.misc.arcstats.c_max") <= 256 << 20 :
	    number("kstat.zfs.misc.arcstats.c_max") == 256 << 20) &&
	    number("kstat.zfs.misc.arcstats.c_min") == 64 << 20,
	    "the cache's tunables: %ju, %ju",
	    (uintmax_t)number("kstat.zfs.misc.arcstats.c_max"),
	    (uintmax_t)number("kstat.zfs.misc.arcstats.c_min"));
	u = 9;
	CHECK(sysctlbyname("vfs.zfs.txg.timeout", NULL, NULL, &u,
	    sizeof(u)) == 0, "%s", strerror(errno));
	CHECK(number("vfs.zfs.txg.timeout") == 9, "a written value");

	max = 1;
	FAILS(sysctlbyname("vfs.zfs.arc.max", NULL, NULL, &max, sizeof(max)),
	    EINVAL);
	max = 128 << 20;
	CHECK(sysctlbyname("vfs.zfs.arc_max", NULL, NULL, &max,
	    sizeof(max)) == 0, "%s", strerror(errno));
	CHECK(number("vfs.zfs.arc.max") == max, "both names");
	CHECK(number("kstat.zfs.misc.arcstats.c_max") == max, "the statistic");

	CHECK(sysctlbyname("vfs.zfs.deadman.failmode", NULL, NULL, "continue",
	    9) == 0, "%s", strerror(errno));
	len = sizeof(s);
	CHECK(sysctlbyname("vfs.zfs.deadman.failmode", s, &len, NULL, 0) == 0 &&
	    strcmp(s, "continue") == 0, "failmode");
	CHECK(sysctlbyname("vfs.zfs.vdev.raidz_impl", NULL, NULL, "scalar",
	    7) == 0, "%s", strerror(errno));
	CHECK(sysctlbyname("vfs.zfs.vdev.raidz_impl", NULL, NULL, "none", 5) ==
	    -1, "an implementation there is not");

	/* Every node reads. */
	CHECK(run(all, out, sizeof(out)) == 0, "%s", out);
	CHECK(strstr(out, "vfs.zfs.version.module: 2.4.2") != NULL, "listed");
}

/*
 * Every ioctl with an empty command, as one with no privilege and as the
 * superuser: each answers.  One that waits, as the next event's does, is
 * ended by a signal.
 */
static void
rang(int sig __unused)
{
}

static void
zfs_every_ioctl(int unprivileged)
{
	static char cmd[32768];
	struct sigaction sa = { .sa_handler = rang };
	struct iocparm parm = { .version = 15, .cmd = (uintptr_t)cmd };
	int fd, n, status, interrupted = 0;
	pid_t pid;

	pid = fork();
	if (pid == 0) {
		if (unprivileged && setuid(65534) != 0)
			_exit(1);
		fd = open("/dev/zfs", O_RDWR);
		if (fd < 0)
			_exit(2);
		sigaction(SIGALRM, &sa, NULL);
		for (n = 0; n < 0x100; n++) {
			memset(cmd, 0, sizeof(cmd));
			alarm(1);
			if (ioctl(fd, _IOWR('Z', n, struct iocparm), &parm) !=
			    0 && errno == EINTR)
				interrupted++;
			alarm(0);
		}
		_exit(10 + interrupted);
	}
	CHECK(waitpid(pid, &status, 0) == pid && WIFEXITED(status) &&
	    WEXITSTATUS(status) >= 10, "status %#x", status);
	if (!(WIFEXITED(status) && WEXITSTATUS(status) >= 10))
		return;
	printf("kld: zfs ioctls answer %s, %d after a signal\n",
	    unprivileged ? "a user" : "root", WEXITSTATUS(status) - 10);
}

static void drain_devctl(void);

static void *
ask_pools(void *arg)
{
	static char cmd[32768];
	struct iocparm parm = { .version = 15, .cmd = (uintptr_t)cmd };

	(void)ioctl(*(int *)arg, _IOWR('Z', 4, struct iocparm), &parm);
	return (NULL);
}

/*
 * A process of its own, with a credential of its own, opens the node, asks from
 * the main thread and from one that exits, and ends.
 */
static void
zfs_round(void)
{
	pthread_t thread;
	int fd, status;
	pid_t pid;

	pid = fork();
	if (pid == 0) {
		if (setuid(65534) != 0 ||
		    (fd = open("/dev/zfs", O_RDWR)) < 0)
			_exit(1);
		ask_pools(&fd);
		if (pthread_create(&thread, NULL, ask_pools, &fd) != 0 ||
		    pthread_join(thread, NULL) != 0)
			_exit(2);
		_exit(0);
	}
	CHECK(waitpid(pid, &status, 0) == pid && status == 0, "status %#x",
	    status);
}

/*
 * The opens, their states, the credentials held and the threads' data leave
 * nothing: anything left by each of 512 rounds would show 512 times, far above
 * how the kernel heap's count drifts (by a little over 100 at most, seen on
 * aarch64).
 */
static void
zfs_rounds_leave_nothing(void)
{
	long before, after;
	int i;

	for (i = 0; i < 16; i++)
		zfs_round();
	sleep(1);
	drain_devctl();
	before = heap_count("vm.heap_live");
	for (i = 0; i < 512; i++)
		zfs_round();
	sleep(1);
	drain_devctl();
	after = heap_count("vm.heap_live");
	printf("kld: heap %ld before 512 opens of /dev/zfs, %ld after\n", before,
	    after);
	CHECK(after - before < 256, "%ld allocations more", after - before);
}

/* What the last command of zfs_run's said. */
static char zfs_out[16384];

#define SAYS(what) \
	CHECK(strstr(zfs_out, what) != NULL, "no \"%s\" in the output", what)

/* A command of zpool's or zfs's on the test pool, which must succeed. */
static int
zfs_run(const char *prog, const char *a, const char *b, const char *c,
    const char *d, const char *e, const char *f)
{
	char *argv[] = { __DECONST(char *, prog), __DECONST(char *, a),
	    __DECONST(char *, b), __DECONST(char *, c),
	    __DECONST(char *, d), __DECONST(char *, e),
	    __DECONST(char *, f), NULL };
	int status;

	status = run(argv, zfs_out, sizeof(zfs_out));
	printf("kld: %s %s %s -> %d\n%.2000s", prog, a, b != NULL ? b : "",
	    status, zfs_out);
	return (status);
}

#define ZPOOL(...) CHECK(zfs_run("/rescue/zpool", __VA_ARGS__) == 0, "zpool")
#define ZFS(...) CHECK(zfs_run("/rescue/zfs", __VA_ARGS__) == 0, "zfs")

/* Destroys the pool while another process reads its statistics. */
static void
zfs_destroy_while_read(void)
{
	static char out[32768];
	char *argv[] = { __DECONST(char *, "/rescue/sysctl"),
	    __DECONST(char *, "kstat.zfs"), NULL };
	size_t len = 0;
	int status, i;
	pid_t reader;

	reader = fork();
	if (reader == 0) {
		for (;;)
			(void)run(argv, out, sizeof(out));
	}
	sleep(1);
	ZPOOL("destroy", "tank", NULL, NULL, NULL, NULL);
	for (i = 0; i < 4; i++)
		(void)run(argv, out, sizeof(out));
	CHECK(kill(reader, SIGKILL) == 0 &&
	    waitpid(reader, &status, 0) == reader, "%s", strerror(errno));
	FAILS(sysctlbyname("kstat.zfs.tank.misc.iostats.trim_extents_written",
	    NULL, &len, NULL, 0), ENOENT);
}

static int
shell(const char *command)
{
	static char out[512];
	char *argv[] = { __DECONST(char *, "/rescue/sh"),
	    __DECONST(char *, "-c"), __DECONST(char *, command), NULL };
	int status = run(argv, out, sizeof(out));

	printf("kld: %s -> %d %s\n", command, status, out);
	return (status);
}

/*
 * A stream to a file and back, and a raw one (of a dataset that is not encrypted, which sends
 * its blocks as they are).
 */
static void
zfs_send_receive(void)
{
	struct stat whole, piped;

	CHECK(shell("/rescue/zfs send -v tank/a@one >/tmp/stream") == 0,
	    "send");
	CHECK(shell("/rescue/zfs receive -u tank/copy </tmp/stream") == 0,
	    "receive");
	ZFS("destroy", "-r", "tank/copy", NULL, NULL, NULL);
	CHECK(shell("/rescue/zfs send -w tank/a@one >/tmp/raw") == 0, "a raw send");
	CHECK(shell("/rescue/zfs receive -u tank/copy </tmp/raw") == 0, "a raw receive");
	ZFS("destroy", "-r", "tank/copy", NULL, NULL, NULL);
	/* The same through pipes, both ways. */
	CHECK(shell("/rescue/zfs send tank/a@one | /rescue/cat >/tmp/piped") == 0 &&
	    stat("/tmp/stream", &whole) == 0 && stat("/tmp/piped", &piped) == 0 &&
	    piped.st_size == whole.st_size, "a send to a pipe");
	CHECK(shell("/rescue/cat /tmp/piped | /rescue/zfs receive -u tank/copy") ==
	    0, "a receive from a pipe");
	ZFS("destroy", "-r", "tank/copy", NULL, NULL, NULL);
	CHECK(unlink("/tmp/piped") == 0, "%s", strerror(errno));
	CHECK(unlink("/tmp/stream") == 0, "%s", strerror(errno));
	(void)unlink("/tmp/raw");
}

/*
 * A logged command leaves the pool's name in the thread's data for the history
 * record that follows. A process that exits instead leaves it to the destructor,
 * and the unload's ledger sees it if that did not run.
 */
static void
zfs_exit_before_logging(void)
{
	static char cmd[32768];
	struct iocparm parm = { .version = 15, .cmd = (uintptr_t)cmd };
	int fd, status;
	pid_t pid;

	pid = fork();
	if (pid == 0) {
		strcpy(cmd, "tank");
		fd = open("/dev/zfs", O_RDWR);
		if (fd < 0 || ioctl(fd, _IOWR('Z', 0x3c /* POOL_REGUID */,
		    struct iocparm), &parm) != 0)
			_exit(1);
		_exit(0);
	}
	CHECK(waitpid(pid, &status, 0) == pid && WIFEXITED(status) &&
	    WEXITSTATUS(status) == 0, "reguid: status %#x", status);
}

/* The checksum code offered is the portable kind: the kernel has no vectors. */
static void
zfs_no_vectors(void)
{
	char impls[256] = "";
	size_t len = sizeof(impls) - 1;

	CHECK(sysctlbyname("vfs.zfs.fletcher_4_impl", impls, &len, NULL, 0) == 0,
	    "%s", strerror(errno));
	CHECK(strstr(impls, "superscalar") != NULL &&
	    strstr(impls, "sse") == NULL && strstr(impls, "avx") == NULL &&
	    strstr(impls, "neon") == NULL, "fletcher 4: %s", impls);
}

static void
arc_floor(unsigned long bytes)
{
	CHECK(sysctlbyname("vfs.zfs.arc.min", NULL, NULL, &bytes,
	    sizeof(bytes)) == 0, "%s", strerror(errno));
}

/*
 * A send stream's record (dmu_replay_record_t) is 312 bytes: its type, its
 * payload's length, and fields that depend on the type. The last record holds
 * the Fletcher checksum of every byte before it.
 */
#define	RECORD	312
#define	BIG	(48u << 20)
#define	BLOCK	(128u << 10)

struct fletcher {
	uint64_t a, b, c, d;
};

static void
put(int fd, struct fletcher *f, const void *data, size_t len)
{
	const uint32_t *w = data;
	size_t i;

	for (i = 0; i < len / sizeof(*w); i++) {
		f->a += w[i];
		f->b += f->a;
		f->c += f->b;
		f->d += f->c;
	}
	CHECK(write(fd, data, len) == (ssize_t)len, "%s", strerror(errno));
}

static void
set32(uint8_t *record, size_t at, uint32_t v)
{
	memcpy(record + at, &v, sizeof(v));
}

static void
set64(uint8_t *record, size_t at, uint64_t v)
{
	memcpy(record + at, &v, sizeof(v));
}

/*
 * Writes the stream at `from` to `out`, adding before its end an object of BIG
 * bytes that do not compress. No directory names it; its blocks are the point.
 */
static void
enlarge(const char *from, int out)
{
	static uint8_t stream[1 << 20];
	static uint64_t block[BLOCK / sizeof(uint64_t)];
	uint8_t record[RECORD];
	struct fletcher f = { 0 };
	uint64_t guid, x = 1;
	uint32_t at, i;
	ssize_t len;
	int in;

	in = open(from, O_RDONLY);
	len = read(in, stream, sizeof(stream));
	CHECK(in >= 0 && len >= 2 * RECORD &&
	    len < (ssize_t)sizeof(stream), "stream of %zd bytes", len);
	close(in);
	/* The first record holds the snapshot's guid; the last is the end. */
	memcpy(&guid, stream + 40, sizeof(guid));
	put(out, &f, stream, len - RECORD);

	memset(record, 0, sizeof(record));
	set32(record, 0, 1);		/* DRR_OBJECT */
	set64(record, 8, 200);		/* a number nothing has */
	set32(record, 16, 19);		/* DMU_OT_PLAIN_FILE_CONTENTS */
	set32(record, 24, BLOCK);
	set64(record, 40, guid);
	put(out, &f, record, sizeof(record));
	for (at = 0; at < BIG; at += BLOCK) {
		memset(record, 0, sizeof(record));
		set32(record, 0, 3);	/* DRR_WRITE */
		set32(record, 4, BLOCK);
		set64(record, 8, 200);
		set32(record, 16, 19);
		set64(record, 24, at);
		set64(record, 32, BLOCK);
		set64(record, 40, guid);
		put(out, &f, record, sizeof(record));
		for (i = 0; i < nitems(block); i++) {
			x ^= x << 13;
			x ^= x >> 7;
			x ^= x << 17;
			block[i] = x;
		}
		put(out, &f, block, sizeof(block));
	}

	memset(record, 0, sizeof(record));
	set32(record, 0, 5);		/* DRR_END */
	memcpy(record + 8, &f, sizeof(f));
	set64(record, 40, guid);
	CHECK(write(out, record, sizeof(record)) == sizeof(record), "%s",
	    strerror(errno));
}

/*
 * Receives the enlarged stream through a pipe: a copy of it in tmpfs beside the
 * pool would not fit in a small guest.
 */
static void
receive_enlarged(const char *from)
{
	int to[2], status;
	pid_t pid;

	CHECK(pipe(to) == 0, "%s", strerror(errno));
	pid = fork();
	if (pid == 0) {
		if (dup2(to[0], 0) == 0 && close(to[0]) == 0 &&
		    close(to[1]) == 0)
			execl("/rescue/zfs", "zfs", "receive", "-u", "tank/big",
			    (char *)NULL);
		_exit(127);
	}
	close(to[0]);
	signal(SIGPIPE, SIG_IGN);
	enlarge(from, to[1]);
	close(to[1]);
	signal(SIGPIPE, SIG_DFL);
	CHECK(waitpid(pid, &status, 0) == pid && WIFEXITED(status) &&
	    WEXITSTATUS(status) == 0, "receive: status %#x", status);
}

/*
 * In a small guest: takes memory until the kernel, with no swap, kills the
 * process taking it, and checks that the page daemon had the cache give up its
 * target and that the pool still works.
 */
static void
zfs_under_pressure(void)
{
	const size_t chunk = 4 << 20;
	uint64_t before, after;
	int status;
	pid_t pid;

	if (!small_guest())
		return;
	/*
	 * The target starts at the floor and grows with use, of which this test
	 * makes little. Raising the floor raises it, and it stays there. It may
	 * be raised as far as arc.max, which zfs_sysctls() left at 128M.
	 */
	arc_floor(96ul << 20);
	arc_floor(40ul << 20);
	before = number("kstat.zfs.misc.arcstats.c");
	CHECK(before >= (96u << 20), "target %ju", (uintmax_t)before);
	/*
	 * Data for the scrub below to read: more, with the hog, than the guest
	 * has. (A receive does not cache it, and nothing here reads file data
	 * through the cache.)
	 */
	ZFS("snapshot", "tank/a@big", NULL, NULL, NULL, NULL);
	CHECK(shell("/rescue/zfs send tank/a@big >/tmp/small") == 0, "send");
	receive_enlarged("/tmp/small");
	CHECK(unlink("/tmp/small") == 0, "%s", strerror(errno));
	CHECK(shell("/rescue/zpool sync tank") == 0, "sync");
	pid = fork();
	if (pid == 0) {
		for (;;) {
			char *p = mmap(NULL, chunk, PROT_READ | PROT_WRITE,
			    MAP_ANON | MAP_PRIVATE, -1, 0);

			if (p == MAP_FAILED)
				_exit(1);
			memset(p, 1, chunk);
		}
	}
	CHECK(waitpid(pid, &status, 0) == pid && WIFSIGNALED(status) &&
	    WTERMSIG(status) == SIGKILL, "the hog: status %#x", status);
	after = number("kstat.zfs.misc.arcstats.c");
	printf("kld: zfs cache target %ju, after pressure %ju\n",
	    (uintmax_t)before, (uintmax_t)after);
	CHECK(after < before, "the target did not fall");
	ZPOOL("scrub", "-w", "tank", NULL, NULL, NULL);
	ZFS("create", "tank/pressed", NULL, NULL, NULL, NULL);
	ZFS("destroy", "tank/pressed", NULL, NULL, NULL, NULL);
	ZFS("destroy", "-r", "tank/big", NULL, NULL, NULL);
	ZFS("destroy", "tank/a@big", NULL, NULL, NULL, NULL);
}

/*
 * A file system's state, which a user asking after their own space reaches, and
 * a quota set on a dataset that is not mounted, through a zfsvfs_t the request
 * makes of its own (zfsvfs_hold), as on FreeBSD; and what is not written yet,
 * encryption, answers an error.
 */
static void
zfs_refusals(void)
{
	pid_t pid;
	int status;

	pid = fork();
	if (pid == 0) {
		CHECK(setuid(65534) == 0, "%s", strerror(errno));
		_exit(zfs_run("/rescue/zfs", "get", "userused@65534",
		    "tank", NULL, NULL, NULL) < 0);
	}
	CHECK(waitpid(pid, &status, 0) == pid && status == 0, "status %#x",
	    status);
	ZFS("set", "userquota@0=1G", "tank", NULL, NULL, NULL);
	ZFS("get", "-Hovalue", "userquota@0", "tank", NULL, NULL);
	SAYS("1G");
	ZFS("set", "userquota@0=none", "tank", NULL, NULL, NULL);
	ZFS("get", "-Hovalue", "userquota@0", "tank", NULL, NULL);
	SAYS("none");
}

/*
 * A pool on a file (docs/storage/zfs.md §5.3): made, used, scrubbed and
 * destroyed.
 */
/*
 * In a small guest the pool's file is on a disk, not in memory with the cache:
 * a new file system on the case's scratch disk, known by its size.
 */
/* The case's virtio disk of this size, which each has one of: "vtbdN". */
static int
find_disk(off_t wanted, char *name, size_t len)
{
	char path[32];
	off_t size;
	int fd, i;

	for (i = 0; i < 16; i++) {
		snprintf(path, sizeof(path), "/dev/vtbd%d", i);
		fd = open(path, O_RDONLY);
		if (fd < 0)
			continue;
		if (ioctl(fd, DIOCGMEDIASIZE, &size) != 0)
			size = 0;
		close(fd);
		if (size == wanted) {
			snprintf(name, len, "vtbd%d", i);
			return (1);
		}
	}
	return (0);
}

static void
mount_scratch_disk(void)
{
	char command[128], disk[16];

	CHECK(find_disk(1536 << 20, disk, sizeof(disk)), "no scratch disk");
	snprintf(command, sizeof(command),
	    "/rescue/newfs -U /dev/%s >/dev/null && "
	    "/rescue/mount /dev/%s /tmp", disk, disk);
	CHECK(shell(command) == 0, "the scratch disk");
}

/* How much of the file is data, not holes. */
static off_t
data_bytes(const char *path)
{
	off_t at = 0, data, hole, total = 0;
	int fd;

	fd = open(path, O_RDONLY);
	CHECK(fd >= 0, "%s", strerror(errno));
	while (fd >= 0 && (data = lseek(fd, at, SEEK_DATA)) >= 0 &&
	    (hole = lseek(fd, data, SEEK_HOLE)) > data) {
		total += hole - data;
		at = hole;
	}
	close(fd);
	return (total);
}

static void
zfs_pool(void)
{
	static char out[512];
	char *mount[] = { __DECONST(char *, "/rescue/mount"),
	    __DECONST(char *, "-t"), __DECONST(char *, "tmpfs"),
	    __DECONST(char *, "tmpfs"), __DECONST(char *, "/tmp"), NULL };
	int fd, status;

	if (small_guest()) {
		mount_scratch_disk();
	} else {
		status = run(mount, out, sizeof(out));
		CHECK(status == 0, "mount: %s", out);
	}
	fd = open("/tmp/pool", O_RDWR | O_CREAT, 0600);
	CHECK(fd >= 0 && ftruncate(fd, small_guest() ? 512 << 20 : 128 << 20) == 0, "%s", strerror(errno));
	close(fd);
	fd = open("/tmp/key", O_WRONLY | O_CREAT, 0600);
	CHECK(fd >= 0 && write(fd, "passphrase\n", 11) == 11, "%s",
	    strerror(errno));
	close(fd);
	ZPOOL("create", "-m", "none", "tank", "/tmp/pool", NULL);
	ZPOOL("list", NULL, NULL, NULL, NULL, NULL);
	ZPOOL("status", NULL, NULL, NULL, NULL, NULL);
	SAYS("state: ONLINE");
	/* A pool's statistics are under its own name (kstat.zfs.<pool>). */
	(void)number("kstat.zfs.tank.misc.iostats.trim_extents_written");
	ZFS("create", "tank/a", NULL, NULL, NULL, NULL);
	ZFS("set", "compression=lz4", "tank/a", NULL, NULL, NULL);
	ZFS("get", "-Hovalue", "compression", "tank/a", NULL, NULL);
	CHECK(strcmp(zfs_out, "lz4\n") == 0, "compression %s", zfs_out);
	ZFS("list", NULL, NULL, NULL, NULL, NULL);
	ZPOOL("scrub", "-w", "tank", NULL, NULL, NULL);
	ZPOOL("status", NULL, NULL, NULL, NULL, NULL);
	SAYS("scrub repaired 0B");
	SAYS("with 0 errors");
	/* A file vdev gives the range back to its file system (`vn_deallocate`). */
	{
		off_t was = data_bytes("/tmp/pool"), is;

		ZPOOL("trim", "-w", "tank", NULL, NULL, NULL);
		is = data_bytes("/tmp/pool");
		printf("kld: zfs file pool %jd bytes of data, %jd after a trim\n",
		    (intmax_t)was, (intmax_t)is);
		/* What was never written stays a hole; the trim writes its own state. */
		CHECK(is <= was + (8 << 20), "the trim filled the file");
	}
	ZPOOL("status", "-t", "tank", NULL, NULL, NULL);
	SAYS("100% trimmed");
	ZPOOL("scrub", "-w", "tank", NULL, NULL, NULL);
	ZPOOL("status", "tank", NULL, NULL, NULL, NULL);
	SAYS("with 0 errors");
	zfs_no_vectors();
	zfs_exit_before_logging();
	zfs_under_pressure();
	ZPOOL("history", "-il", "tank", NULL, NULL, NULL);
	SAYS("zpool create -m none tank /tmp/pool");
	ZPOOL("export", "tank", NULL, NULL, NULL, NULL);
	ZPOOL("import", "-d", "/tmp", "tank", NULL, NULL);
	ZFS("list", "-Honame", NULL, NULL, NULL, NULL);
	CHECK(strcmp(zfs_out, "tank\ntank/a\n") == 0, "datasets %s", zfs_out);
	zfs_refusals();
	/* A snapshot goes by a channel program: Lua, with its setjmp. */
	ZFS("snapshot", "tank/a@one", NULL, NULL, NULL, NULL);
	zfs_send_receive();
	ZFS("destroy", "tank/a@one", NULL, NULL, NULL, NULL);
	ZFS("destroy", "tank/a", NULL, NULL, NULL, NULL);
	zfs_destroy_while_read();
	CHECK(unlink("/tmp/pool") == 0, "%s", strerror(errno));
	CHECK(unmount("/tmp", 0) == 0, "%s", strerror(errno));
	printf("kld: zfs pool on a file\n");
}

/* A command that must fail, saying why. */
static void
zfs_fails_saying(const char *command, const char *why)
{
	static char out[512];
	char *argv[] = { __DECONST(char *, "/rescue/sh"),
	    __DECONST(char *, "-c"), __DECONST(char *, command), NULL };
	int status = run(argv, out, sizeof(out));

	printf("kld: %s -> %d %s", command, status, out);
	CHECK(status != 0 && strstr(out, why) != NULL, "%s: %d %s", command,
	    status, out);
}

static int
geom_has(const char *what)
{
	static char xml[65536];
	size_t len = sizeof(xml) - 1;

	CHECK(sysctlbyname("kern.geom.confxml", xml, &len, NULL, 0) == 0,
	    "%s", strerror(errno));
	xml[len < sizeof(xml) - 1 ? len : sizeof(xml) - 1] = '\0';
	return (strstr(xml, what) != NULL);
}

/*
 * `fspacectl` on tmpfs gives whole pages back (`tmpfs_deallocate`) and zeroes
 * what it covers of the others.
 */
static void
tmpfs_punch(void)
{
	static char data[5 * 4096], back[5 * 4096];
	struct spacectl_range range = { .r_offset = 100, .r_len = 3 * 4096 };
	int fd;

	fd = open("/tmp/holes", O_RDWR | O_CREAT, 0600);
	CHECK(fd >= 0, "%s", strerror(errno));
	memset(data, 0xa5, sizeof(data));
	CHECK(write(fd, data, sizeof(data)) == sizeof(data), "%s",
	    strerror(errno));
	CHECK(fspacectl(fd, SPACECTL_DEALLOC, &range, 0, NULL) == 0, "%s",
	    strerror(errno));
	CHECK(pread(fd, back, sizeof(back), 0) == sizeof(back), "%s",
	    strerror(errno));
	memset(data + 100, 0, 3 * 4096);
	CHECK(memcmp(back, data, sizeof(data)) == 0, "what a punch leaves");
	/* Pages 1 and 2 lie wholly inside, and are holes. */
	CHECK(lseek(fd, 0, SEEK_HOLE) == 4096, "no hole");
	CHECK(lseek(fd, 4096, SEEK_DATA) == 3 * 4096, "no data after it");
	close(fd);
	CHECK(unlink("/tmp/holes") == 0, "%s", strerror(errno));
}

/*
 * Trim from a program (`DIOCGDELETE`), on a memory disk: the range reads zeros, and
 * it takes a descriptor open for writing and whole sectors.
 */
static void
disk_trim(void)
{
	static char data[8192], back[8192], zeros[4096];
	off_t range[2] = { 4096, 4096 };
	int fd, ro;

	CHECK(shell("/rescue/mdconfig -a -t swap -s 1m -u 20") == 0, "mdconfig");
	fd = open("/dev/md20", O_RDWR);
	CHECK(fd >= 0, "%s", strerror(errno));
	memset(data, 0xa5, sizeof(data));
	CHECK(pwrite(fd, data, sizeof(data), 0) == sizeof(data), "%s",
	    strerror(errno));
	ro = open("/dev/md20", O_RDONLY);
	CHECK(ro >= 0, "%s", strerror(errno));
	FAILS(ioctl(ro, DIOCGDELETE, range), EPERM);
	close(ro);
	range[0] = 1;
	FAILS(ioctl(fd, DIOCGDELETE, range), EINVAL);
	range[0] = 4096;
	CHECK(ioctl(fd, DIOCGDELETE, range) == 0, "%s", strerror(errno));
	CHECK(pread(fd, back, sizeof(back), 0) == sizeof(back), "%s",
	    strerror(errno));
	CHECK(memcmp(back, data, 4096) == 0, "a trim before its range");
	CHECK(memcmp(back + 4096, zeros, 4096) == 0, "a trim left data");
	close(fd);
	CHECK(shell("/rescue/mdconfig -d -u 20") == 0, "mdconfig");
	printf("kld: disk trim\n");
}

static unsigned long long
zfs_grow_size(void)
{

	ZPOOL("list", "-Hp", "-o", "size", "abzgrow", NULL);
	return (strtoull(zfs_out, NULL, 10));
}

/*
 * A disk that grows under a pool: `zpool online -e` takes the space up, and with
 * autoexpand the resize itself does.
 */
static void
zfs_disk_grown(void)
{
	unsigned long long before, after;
	int i;

	CHECK(shell("/rescue/mdconfig -a -t swap -s 128m -u 21") == 0,
	    "mdconfig");
	ZPOOL("create", "-m", "none", "abzgrow", "md21", NULL);
	before = zfs_grow_size();
	CHECK(before != 0, "no size");
	CHECK(shell("/rescue/mdconfig -r -u 21 -s 256m") == 0, "mdconfig -r");
	CHECK(zfs_grow_size() == before, "grown without being asked");
	ZPOOL("online", "-e", "abzgrow", "md21", NULL, NULL);
	after = zfs_grow_size();
	CHECK(after > before, "online -e: %llu, then %llu", before, after);

	ZPOOL("set", "autoexpand=on", "abzgrow", NULL, NULL, NULL);
	before = after;
	CHECK(shell("/rescue/mdconfig -r -u 21 -s 512m") == 0, "mdconfig -r");
	for (i = 0; i < 300 && (after = zfs_grow_size()) <= before; i++)
		usleep(100000);
	CHECK(after > before, "autoexpand: still %llu", after);

	ZPOOL("scrub", "-w", "abzgrow", NULL, NULL, NULL);
	ZPOOL("status", "abzgrow", NULL, NULL, NULL, NULL);
	SAYS("with 0 errors");
	ZPOOL("destroy", "abzgrow", NULL, NULL, NULL, NULL);
	CHECK(shell("/rescue/mdconfig -d -u 21") == 0, "mdconfig -d");
	printf("kld: zfs disk grown\n");
}

/*
 * A pool on a disk (docs/storage/zfs.md §5.2), which nothing else may write or mount while
 * the pool holds it, found again by looking through the disks.  With the kenv variable
 * abyss.test.zfs_keep set, a pool is left exported on the case's blank disk for FreeBSD to
 * import (tests/zfs/exchange.sh): this one, "abzdisk", or, set to "file", one made on a file
 * and copied there, "abzfile".
 */
static void
zfs_disk_pool(void)
{
	char command[256], disk[16], node[32], value[8];
	int keep;

	keep = kenv(KENV_GET, "abyss.test.zfs_keep", value, sizeof(value)) > 0 &&
	    (strcmp(value, "disk") == 0 || strcmp(value, "file") == 0);
	CHECK(find_disk(192 << 20, disk, sizeof(disk)), "no blank disk");
	snprintf(node, sizeof(node), "/dev/%s", disk);
	ZPOOL("create", "-m", "none", "abzdisk", node, NULL);
	ZPOOL("status", "abzdisk", NULL, NULL, NULL, NULL);
	SAYS("state: ONLINE");
	CHECK(geom_has("ZFS::VDEV"), "no class of ZFS's consumers");
	FAILS(open(node, O_WRONLY), EPERM);
	snprintf(command, sizeof(command),
	    "/rescue/mount -t ufs %s /mnt 2>&1", node);
	zfs_fails_saying(command, "not permitted");
	ZFS("create", "-ocompression=lz4", "abzdisk/a", NULL, NULL, NULL);
	/*
	 * Data for the scrub to read, in neighbouring blocks that are written
	 * together: the disk is given requests larger than the vdev's buffers.
	 */
	CHECK(shell("/rescue/dd if=/dev/random of=/tmp/blob bs=64k count=64 "
	    "status=none") == 0, "dd");
	ZFS("create", "-V16M", "abzdisk/vol", NULL, NULL, NULL);
	ZPOOL("sync", "abzdisk", NULL, NULL, NULL, NULL);
	ZPOOL("export", "abzdisk", NULL, NULL, NULL, NULL);
	CHECK(!geom_has("ZFS::VDEV"), "a disk is still claimed");
	/* Found by the labels, the disks looked through. */
	ZPOOL("import", "-N", "-o", "cachefile=none", "abzdisk", NULL);
	ZFS("list", "-Honame", "-r", "abzdisk", NULL, NULL);
	CHECK(strcmp(zfs_out, "abzdisk\nabzdisk/a\nabzdisk/vol\n") == 0,
	    "datasets %s", zfs_out);
	ZFS("destroy", "abzdisk/vol", NULL, NULL, NULL, NULL);
	ZPOOL("scrub", "-w", "abzdisk", NULL, NULL, NULL);
	ZPOOL("status", "abzdisk", NULL, NULL, NULL, NULL);
	SAYS("with 0 errors");
	/* The disk discards, so a trim of the pool's free space finishes. */
	ZPOOL("trim", "-w", "abzdisk", NULL, NULL, NULL);
	ZPOOL("status", "-t", "abzdisk", NULL, NULL, NULL);
	SAYS("100% trimmed");
	ZPOOL("scrub", "-w", "abzdisk", NULL, NULL, NULL);
	ZPOOL("status", "abzdisk", NULL, NULL, NULL, NULL);
	SAYS("with 0 errors");
	ZPOOL("clear", "abzdisk", NULL, NULL, NULL, NULL);
	ZPOOL("reopen", "abzdisk", NULL, NULL, NULL, NULL);
	ZPOOL("status", "abzdisk", NULL, NULL, NULL, NULL);
	SAYS("state: ONLINE");
	if (keep && strcmp(value, "file") == 0) {
		int fd;

		ZPOOL("destroy", "abzdisk", NULL, NULL, NULL, NULL);
		fd = open("/tmp/vfile", O_RDWR | O_CREAT, 0600);
		CHECK(fd >= 0 && ftruncate(fd, 96 << 20) == 0 &&
		    close(fd) == 0, "%s", strerror(errno));
		ZPOOL("create", "-m", "none", "abzfile", "/tmp/vfile", NULL);
		ZFS("create", "-ocompression=lz4", "abzfile/a", NULL, NULL,
		    NULL);
		ZPOOL("sync", "abzfile", NULL, NULL, NULL, NULL);
		ZPOOL("trim", "-w", "abzfile", NULL, NULL, NULL);
		ZPOOL("export", "abzfile", NULL, NULL, NULL, NULL);
		snprintf(command, sizeof(command),
		    "/rescue/dd if=/tmp/vfile of=%s bs=64k status=none", node);
		CHECK(shell(command) == 0, "dd");
		CHECK(unlink("/tmp/vfile") == 0, "%s", strerror(errno));
		printf("kld: zfs file pool left on %s\n", node);
	} else if (keep) {
		ZPOOL("export", "abzdisk", NULL, NULL, NULL, NULL);
		printf("kld: zfs pool left on %s\n", node);
	} else {
		ZPOOL("destroy", "abzdisk", NULL, NULL, NULL, NULL);
	}
	CHECK(unlink("/tmp/blob") == 0, "%s", strerror(errno));
}

/*
 * FreeBSD's pool (tests/corpus/zfs), a fresh copy of which the case has on a
 * disk: made there as /dev/md2, so found by its labels.
 */
static void
zfs_freebsd_pool(void)
{
	char disk[16];

	if (!find_disk(128 << 20, disk, sizeof(disk))) {
		CHECK(0, "no FreeBSD pool");
		return;
	}
	ZPOOL("import", "-N", "-o", "cachefile=none", "abz1ord", NULL);
	ZPOOL("status", "abz1ord", NULL, NULL, NULL, NULL);
	SAYS(disk);
	SAYS("state: ONLINE");
	ZFS("list", "-r", "-tall", "-oname,used,compression", "abz1ord", NULL);
	SAYS("@");
	SAYS("lz4");
	ZPOOL("scrub", "-w", "abz1ord", NULL, NULL, NULL);
	ZPOOL("status", "abz1ord", NULL, NULL, NULL, NULL);
	SAYS("scrub repaired 0B");
	SAYS("with 0 errors");
	ZPOOL("export", "abz1ord", NULL, NULL, NULL, NULL);
}

/*
 * FreeBSD's sums of its gzip pool's streams (tests/corpus/zfs/abz2gz-send-md5.txt), and of
 * the root's stream received again with gzip-9 and without compression, then sent
 * (abz2gz-recv-md5.txt).
 */
#define GZIP_ROOT_SUM	"2b0a4c1c6c61049b2296a5c708552063"
#define GZIP_FAST_SUM	"df4e84d87bdd35a29fdb91a64059912b"
#define GZIP_AGAIN_SUM	"9ea7eb4b6bde6d71115fccc49c02ee8d"
#define PLAIN_AGAIN_SUM	"307aea3da028e7d4fdd63bed2bc1ee81"

/* The MD5 sum of what `command` writes, which it writes to /tmp/sum. */
static void
stream_sum(const char *command, char *sum, size_t len)
{
	char line[256];
	ssize_t n;
	int fd;

	snprintf(line, sizeof(line), "%s | /rescue/md5 >/tmp/sum", command);
	CHECK(shell(line) == 0, "%s", line);
	fd = open("/tmp/sum", O_RDONLY);
	n = fd >= 0 ? read(fd, sum, len - 1) : -1;
	CHECK(n == 33 && sum[32] == '\n', "a sum of %zd bytes", n);
	sum[n > 32 ? 32 : 0] = '\0';
	close(fd);
	(void)unlink("/tmp/sum");
}

/*
 * gzip (docs/storage/zfs.md §4.1), before anything is mounted: a send decompresses
 * every block, so FreeBSD's gzip pool, a fresh copy of which the case has on a
 * disk of 160 MiB, gives the streams FreeBSD gave (tests/corpus/zfs,
 * abz2gz-send-md5.txt). Received again with gzip, a stream is compressed as
 * FreeBSD compresses it: the copy sends as FreeBSD's copy does, and so does one
 * received without compression.  With abyss.test.zfs_keep=gzip the gzip copy stays,
 * for FreeBSD to read (tests/zfs/exchange.sh).
 */
static void
zfs_freebsd_gzip(void)
{
	char disk[16], sum[64], plain[64], value[8];

	if (!find_disk(160 << 20, disk, sizeof(disk))) {
		CHECK(0, "no FreeBSD gzip pool");
		return;
	}
	ZPOOL("import", "-N", "-o", "cachefile=none", "abz2gz", NULL);
	ZFS("get", "-Hovalue", "compression", "abz2gz/fast", NULL, NULL);
	CHECK(strcmp(zfs_out, "gzip-1\n") == 0, "compression %s", zfs_out);
	ZPOOL("scrub", "-w", "abz2gz", NULL, NULL, NULL);
	ZPOOL("status", "abz2gz", NULL, NULL, NULL, NULL);
	SAYS("with 0 errors");
	stream_sum("/rescue/zfs send abz2gz@capture", sum, sizeof(sum));
	CHECK(strcmp(sum, GZIP_ROOT_SUM) == 0, "abz2gz@capture sends %s", sum);
	stream_sum("/rescue/zfs send abz2gz/fast@capture", sum, sizeof(sum));
	CHECK(strcmp(sum, GZIP_FAST_SUM) == 0, "abz2gz/fast@capture sends %s",
	    sum);
	CHECK(shell("/rescue/zfs send abz2gz@capture >/tmp/stream") == 0,
	    "send");
	CHECK(shell("/rescue/zfs receive -u -o compression=off abz2gz/again "
	    "</tmp/stream") == 0, "receive without compression");
	stream_sum("/rescue/zfs send abz2gz/again@capture", plain,
	    sizeof(plain));
	CHECK(strcmp(plain, PLAIN_AGAIN_SUM) == 0,
	    "the uncompressed copy sends %s", plain);
	ZFS("destroy", "-r", "abz2gz/again", NULL, NULL, NULL);
	CHECK(shell("/rescue/zfs receive -u -o compression=gzip-9 abz2gz/again "
	    "</tmp/stream") == 0, "receive with gzip");
	ZPOOL("sync", "abz2gz", NULL, NULL, NULL, NULL);
	ZFS("get", "-Hovalue", "compressratio", "abz2gz/again", NULL, NULL);
	CHECK(strcmp(zfs_out, "1.83x\n") == 0, "compressratio %s", zfs_out);
	stream_sum("/rescue/zfs send abz2gz/again@capture", sum, sizeof(sum));
	CHECK(strcmp(sum, GZIP_AGAIN_SUM) == 0, "the gzip-9 copy sends %s",
	    sum);
	/* Kept for FreeBSD to read (tests/zfs/exchange.sh gzip). */
	if (kenv(KENV_GET, "abyss.test.zfs_keep", value, sizeof(value)) <= 0 ||
	    strcmp(value, "gzip") != 0)
		ZFS("destroy", "-r", "abz2gz/again", NULL, NULL, NULL);
	CHECK(unlink("/tmp/stream") == 0, "%s", strerror(errno));
	ZPOOL("scrub", "-w", "abz2gz", NULL, NULL, NULL);
	ZPOOL("status", "abz2gz", NULL, NULL, NULL, NULL);
	SAYS("with 0 errors");
	ZPOOL("export", "abz2gz", NULL, NULL, NULL, NULL);
	printf("kld: zfs gzip pool read and written\n");
}

/* A mirror on two memory disks, one of which is pulled out from under it. */
static void
zfs_disk_removed(void)
{
	int i;

	CHECK(shell("/rescue/mdconfig -a -t swap -s 96m -u 10 && "
	    "/rescue/mdconfig -a -t swap -s 96m -u 11") == 0, "mdconfig");
	ZPOOL("create", "-mnone", "abzmirror", "mirror", "md10", "md11");
	zfs_fails_saying("/rescue/mdconfig -d -u 10 2>&1", "busy");
	FAILS(open("/dev/md10", O_WRONLY), EPERM);
	CHECK(shell("/rescue/mdconfig -d -u 10 -o force") == 0, "force");
	for (i = 0; i < 50; i++) {
		ZPOOL("status", "abzmirror", NULL, NULL, NULL, NULL);
		if (strstr(zfs_out, "REMOVED") != NULL)
			break;
		usleep(200000);
	}
	SAYS("REMOVED");
	SAYS("DEGRADED");
	/* The pool goes on with what is left. */
	ZFS("create", "abzmirror/after", NULL, NULL, NULL, NULL);
	ZPOOL("sync", "abzmirror", NULL, NULL, NULL, NULL);
	ZPOOL("scrub", "-w", "abzmirror", NULL, NULL, NULL);
	ZPOOL("export", "abzmirror", NULL, NULL, NULL, NULL);
	ZPOOL("import", "-N", "abzmirror", NULL, NULL, NULL);
	ZPOOL("status", "abzmirror", NULL, NULL, NULL, NULL);
	SAYS("DEGRADED");
	ZPOOL("destroy", "abzmirror", NULL, NULL, NULL, NULL);
	CHECK(shell("/rescue/mdconfig -d -u 11") == 0, "mdconfig -d");
}

/*
 * A disk faulted and reopened is let go with its pool; a claim of a disk holds
 * off one of its partition; and a read-only disk opens only read-only.
 */
static void
zfs_disk_holds(void)
{
	CHECK(shell("/rescue/mdconfig -a -t swap -s 96m -u 18 && "
	    "/rescue/mdconfig -a -t swap -s 96m -u 19") == 0, "mdconfig");
	ZPOOL("create", "-mnone", "abzfault", "mirror", "md18", "md19");
	ZPOOL("offline", "-f", "abzfault", "md18", NULL, NULL);
	ZPOOL("reopen", "abzfault", NULL, NULL, NULL, NULL);
	ZPOOL("export", "abzfault", NULL, NULL, NULL, NULL);
	CHECK(shell("/rescue/mdconfig -d -u 18 && "
	    "/rescue/mdconfig -d -u 19") == 0, "a disk is still held");

	CHECK(shell("/rescue/mdconfig -a -t swap -s 256m -u 20 && "
	    "/rescue/gpart create -s gpt md20 && "
	    "/rescue/gpart add -t freebsd-zfs -s 96m md20") == 0, "gpart");
	ZPOOL("create", "-mnone", "abzpart", "md20p1", NULL, NULL);
	CHECK(zfs_run("/rescue/zpool", "create", "-f", "-mnone", "abzwhole",
	    "md20", NULL) != 0, "a pool over another's partition");
	ZPOOL("destroy", "abzpart", NULL, NULL, NULL, NULL);
	/* Edits of the table not yet committed hold the disk. */
	CHECK(shell("/rescue/gpart delete -f x -i 1 md20") == 0, "gpart");
	CHECK(zfs_run("/rescue/zpool", "create", "-f", "-mnone", "abzwhole",
	    "md20", NULL) != 0, "a pool over uncommitted edits");
	CHECK(shell("/rescue/gpart undo md20") == 0, "gpart undo");
	/* A pool on the whole disk takes the partitions away. */
	ZPOOL("create", "-f", "-mnone", "abzwhole", "md20", NULL);
	CHECK(access("/dev/md20p1", F_OK) != 0, "a partition under the pool");
	ZPOOL("destroy", "abzwhole", NULL, NULL, NULL, NULL);
	CHECK(shell("/rescue/mdconfig -d -u 20") == 0, "mdconfig -d");

	CHECK(shell("/rescue/dd if=/dev/zero of=/tmp/rodisk bs=1m count=0 "
	    "seek=96 status=none && "
	    "/rescue/mdconfig -a -t vnode -f /tmp/rodisk -u 21") == 0, "md");
	ZPOOL("create", "-mnone", "abzro", "md21", NULL, NULL);
	ZPOOL("export", "abzro", NULL, NULL, NULL, NULL);
	CHECK(shell("/rescue/mdconfig -d -u 21 && /rescue/mdconfig -a -t vnode "
	    "-o readonly -f /tmp/rodisk -u 21") == 0, "read-only");
	CHECK(zfs_run("/rescue/zpool", "import", "-N", "abzro", NULL, NULL,
	    NULL) != 0, "a read-only disk was opened to write");
	ZPOOL("import", "-N", "-oreadonly=on", "abzro", NULL, NULL);
	ZPOOL("export", "abzro", NULL, NULL, NULL, NULL);
	CHECK(shell("/rescue/mdconfig -d -u 21") == 0, "mdconfig -d");
	CHECK(unlink("/tmp/rodisk") == 0, "%s", strerror(errno));
}

/*
 * A raidz group is not expanded while a disk of it holds FreeBSD's boot code,
 * which the expansion would write over.
 */
static void
zfs_disk_boot_code(void)
{
	CHECK(shell("for u in 14 15 16 17; do /rescue/mdconfig -a -t swap "
	    "-s 96m -u $u || exit 1; done") == 0, "mdconfig");
	/* The boot extender's header, 512 KiB in. */
	CHECK(shell("printf '\\353\\016BTX' | /rescue/dd of=/dev/md14 "
	    "bs=512 seek=1024 conv=sync status=none") == 0, "dd");
	CHECK(shell("/rescue/zpool create -mnone abzboot raidz1 md14 md15 md16")
	    == 0, "zpool create");
	zfs_fails_saying("/rescue/zpool attach abzboot raidz1-0 md17 2>&1",
	    "already being used by a boot loader");
	ZPOOL("destroy", "abzboot", NULL, NULL, NULL, NULL);
	CHECK(shell("for u in 14 15 16 17; do /rescue/mdconfig -d -u $u || "
	    "exit 1; done") == 0, "mdconfig -d");
}

/*
 * The configuration cache, /etc/zfs/zpool.cache: written as pools come and go,
 * and enough to import a pool from, though its disk has moved since.  The unload
 * in the middle, with the pool imported, closes the disk and leaves the file.
 */
static void
zfs_cache_file(void)
{
	static const char cache[] = "/etc/zfs/zpool.cache";
	struct stat sb;
	int id;

	/* The test's root is read-only. */
	CHECK(shell("/rescue/mount -t tmpfs tmpfs /etc/zfs") == 0, "mount");
	CHECK(shell("/rescue/dd if=/dev/zero of=/tmp/vdisk bs=1m count=0 seek=96 status=none && "
	    "/rescue/mdconfig -a -t vnode -f /tmp/vdisk -u 12") == 0,
	    "mdconfig");
	id = kldload(DIR "zfs.ko");
	CHECK(id > 0, "%s", strerror(errno));
	if (id <= 0)
		return;
	ZPOOL("create", "-mnone", "abzcache", "md12", NULL, NULL);
	CHECK(stat(cache, &sb) == 0 && sb.st_size > 0, "no cache file: %s",
	    strerror(errno));
	CHECK(kldunload(id) == 0, "%s", strerror(errno));
	CHECK(stat(cache, &sb) == 0 && sb.st_size > 0,
	    "the unload took the cache file: %s", strerror(errno));
	CHECK(shell("/rescue/mdconfig -d -u 12 && "
	    "/rescue/mdconfig -a -t vnode -f /tmp/vdisk -u 13") == 0,
	    "the disk moved");
	id = kldload(DIR "zfs.ko");
	CHECK(id > 0, "%s", strerror(errno));
	if (id <= 0)
		return;
	ZPOOL("list", NULL, NULL, NULL, NULL, NULL);
	SAYS("no pools available");
	ZPOOL("import", "-N", "-c", cache, "abzcache", NULL);
	ZPOOL("status", "abzcache", NULL, NULL, NULL, NULL);
	SAYS("md13");
	SAYS("state: ONLINE");
	ZPOOL("export", "abzcache", NULL, NULL, NULL, NULL);
	CHECK(stat(cache, &sb) != 0 || sb.st_size == 0,
	    "the cache file still names the pool");
	CHECK(kldunload(id) == 0, "%s", strerror(errno));
	CHECK(shell("/rescue/mdconfig -d -u 13") == 0, "mdconfig -d");
	CHECK(unlink("/tmp/vdisk") == 0, "%s", strerror(errno));
	CHECK(unmount("/etc/zfs", 0) == 0, "%s", strerror(errno));
	printf("kld: zfs pools on disks\n");
}

/*
 * One round of the exit's loop (docs/storage/zfs.md §14): load, pools on a file and
 * on a disk made, exported, imported and destroyed, unload. The unload's ledger
 * checks what the module's layer counts.
 */
static int
zfs_exit_round(void)
{
	int id;

	id = kldload(DIR "zfs.ko");
	CHECK(id > 0, "%s", strerror(errno));
	if (id <= 0)
		return (0);
	ZPOOL("create", "-mnone", "abzloopf", "/tmp/vloop", NULL, NULL);
	ZPOOL("create", "-mnone", "abzloopd", "md22", NULL, NULL);
	ZFS("create", "abzloopf/a", NULL, NULL, NULL, NULL);
	ZFS("create", "abzloopd/a", NULL, NULL, NULL, NULL);
	ZPOOL("export", "abzloopf", NULL, NULL, NULL, NULL);
	ZPOOL("export", "abzloopd", NULL, NULL, NULL, NULL);
	ZPOOL("import", "-N", "-d", "/tmp", "abzloopf", NULL);
	ZPOOL("import", "-N", "abzloopd", NULL, NULL, NULL);
	ZPOOL("destroy", "abzloopf", NULL, NULL, NULL, NULL);
	ZPOOL("destroy", "abzloopd", NULL, NULL, NULL, NULL);
	CHECK(kldunload(id) == 0, "%s", strerror(errno));
	return (1);
}

static void
zfs_exit_loop(void)
{
	long before = 0, after, pages = 0, pages_after;
	int fd, i;

	fd = open("/tmp/vloop", O_RDWR | O_CREAT, 0600);
	CHECK(fd >= 0 && ftruncate(fd, 96 << 20) == 0 && close(fd) == 0,
	    "%s", strerror(errno));
	CHECK(shell("/rescue/mdconfig -a -t swap -s 96m -u 22") == 0,
	    "mdconfig");
	/*
	 * After a warm-up, eight more rounds.  The counts are not exact: the name
	 * cache frees what it drops 256 at a time, a userland mutex's chain keeps
	 * its queue, and both grow for longer than a test can run.  A round that
	 * left a few dozen allocations, or a page, would still show; what the
	 * module's layer makes, each unload's ledger counts exactly.
	 */
	for (i = 0; i < 12; i++) {
		if (!zfs_exit_round())
			return;
		if (i == 3) {
			sleep(1);
			drain_devctl();
			before = heap_count("vm.heap_live");
			pages = heap_count("vm.heap_pages");
		}
	}
	sleep(1);
	drain_devctl();
	after = heap_count("vm.heap_live");
	pages_after = heap_count("vm.heap_pages");
	printf("kld: heap %ld before 8 rounds of zfs, %ld after\n", before, after);
	printf("kld: and %ld pages before, %ld after\n", pages, pages_after);
	CHECK(after - before < 768, "%ld allocations more", after - before);
	CHECK(pages_after - pages < 16, "%ld pages more", pages_after - pages);
	CHECK(shell("/rescue/mdconfig -d -u 22") == 0, "mdconfig -d");
	CHECK(unlink("/tmp/vloop") == 0, "%s", strerror(errno));
}

/* A `zpool wait` for abzwait's scrub, which does not end while scans are held. */
static pid_t
zfs_waiter(void)
{
	pid_t pid;

	pid = fork();
	if (pid == 0) {
		execl("/rescue/zpool", "zpool", "wait", "-t", "scrub",
		    "abzwait", (char *)NULL);
		_exit(127);
	}
	sleep(2);
	CHECK(waitpid(pid, NULL, WNOHANG) == 0, "zpool wait did not wait");
	return (pid);
}

/*
 * A signal ends a call waiting in the module, and an unload waits for one, as
 * FreeBSD's `destroy_dev` does, then goes on.
 */
static void
zfs_waiting_call(void)
{
	int hold = 1, id, status;
	pid_t waiter, unloader;

	CHECK(shell("/rescue/mdconfig -a -t swap -s 96m -u 23") == 0,
	    "mdconfig");
	id = kldload(DIR "zfs.ko");
	CHECK(id > 0, "%s", strerror(errno));
	if (id <= 0)
		return;
	ZPOOL("create", "-mnone", "abzwait", "md23", NULL, NULL);
	CHECK(sysctlbyname("vfs.zfs.scan_suspend_progress", NULL, NULL, &hold,
	    sizeof(hold)) == 0, "%s", strerror(errno));
	ZPOOL("scrub", "abzwait", NULL, NULL, NULL, NULL);

	waiter = zfs_waiter();
	CHECK(kill(waiter, SIGTERM) == 0 &&
	    waitpid(waiter, &status, 0) == waiter && WIFSIGNALED(status) &&
	    WTERMSIG(status) == SIGTERM, "the signal: status %#x", status);

	waiter = zfs_waiter();
	unloader = fork();
	if (unloader == 0)
		_exit(kldunload(id) == 0 ? 0 : errno);
	sleep(2);
	CHECK(waitpid(unloader, &status, WNOHANG) == 0,
	    "unloaded under a call: status %#x", status);
	CHECK(kill(waiter, SIGKILL) == 0 &&
	    waitpid(waiter, &status, 0) == waiter, "kill");
	CHECK(waitpid(unloader, &status, 0) == unloader && status == 0,
	    "the unload: status %#x", status);

	/* The scrub was the pool's to keep, and ends once it may. */
	id = kldload(DIR "zfs.ko");
	CHECK(id > 0, "%s", strerror(errno));
	if (id <= 0)
		return;
	ZPOOL("import", "-N", "abzwait", NULL, NULL, NULL);
	ZPOOL("wait", "-t", "scrub", "abzwait", NULL, NULL);
	ZPOOL("status", "abzwait", NULL, NULL, NULL, NULL);
	SAYS("with 0 errors");
	ZPOOL("destroy", "abzwait", NULL, NULL, NULL, NULL);
	CHECK(kldunload(id) == 0, "%s", strerror(errno));
	CHECK(shell("/rescue/mdconfig -d -u 23") == 0, "mdconfig -d");
	printf("kld: zfs calls that wait\n");
}

/* Whether the case has disks for ZFS, as the -kld cases do (xtask's zfs_disks). */
static int
with_disks(void)
{
	char value[8];

	return (kenv(KENV_GET, "abyss.test.zfs_disks", value,
	    sizeof(value)) > 0);
}

/*
 * A dataset mounted read-only (docs/storage/zfs.md §8.2) from pool `pool`, imported with
 * `import_opt` (read-only or not): the mount's statfs as FreeBSD's zfs_statfs gives it,
 * mount -p's line as FreeBSD's (tests/corpus/zfs/z2/trace/mount-p-readonly.txt), an unload
 * refused while it is mounted, and the unmount.
 */
static void
zfs_mount_one(const char *pool, const char *import_opt, int id)
{
	static char out[4096];
	char command[160], line[160];
	struct xvfsconf vfc;
	struct statfs sf;
	struct stat st;
	int status;

	/* FreeBSD left abz2zil imported, for its log: -f. */
	ZPOOL("import", "-fN", "-ocachefile=none", import_opt, pool, NULL);
	(void)mkdir("/tmp/zmnt", 0755);
	snprintf(command, sizeof(command),
	    "/rescue/mount -t zfs -o ro %s /tmp/zmnt", pool);
	CHECK(shell(command) == 0, "%s", command);
	CHECK(statfs("/tmp/zmnt", &sf) == 0, "%s", strerror(errno));
	CHECK(strcmp(sf.f_fstypename, "zfs") == 0, "type %s", sf.f_fstypename);
	CHECK(strcmp(sf.f_mntfromname, pool) == 0, "from %s", sf.f_mntfromname);
	CHECK((sf.f_flags & (MNT_RDONLY | MNT_LOCAL | MNT_NFS4ACLS)) ==
	    (MNT_RDONLY | MNT_LOCAL | MNT_NFS4ACLS), "flags %#jx",
	    (uintmax_t)sf.f_flags);
	CHECK(sf.f_bsize == 512 && sf.f_iosize == 131072, "sizes %ju %ju",
	    (uintmax_t)sf.f_bsize, (uintmax_t)sf.f_iosize);
	CHECK(sf.f_namemax == 255, "namemax %u", sf.f_namemax);
	CHECK(sf.f_blocks > sf.f_bfree && sf.f_bfree > 0 &&
	    sf.f_files > (uint64_t)sf.f_ffree, "blocks %ju %ju files %ju %jd",
	    (uintmax_t)sf.f_blocks, (uintmax_t)sf.f_bfree,
	    (uintmax_t)sf.f_files, (intmax_t)sf.f_ffree);
	CHECK(getvfsbyname("zfs", &vfc) == 0, "%s", strerror(errno));
	CHECK((sf.f_fsid.val[1] & 0xff) == (vfc.vfc_typenum & 0xff),
	    "fsid %#x, type %d", sf.f_fsid.val[1], vfc.vfc_typenum);
	CHECK(stat("/tmp/zmnt", &st) == 0, "%s", strerror(errno));
	CHECK(S_ISDIR(st.st_mode) && (st.st_mode & 07777) == 0755,
	    "mode %o", st.st_mode);
	CHECK(st.st_dev == ((dev_t)(uint32_t)sf.f_fsid.val[0] |
	    ((dev_t)(uint32_t)sf.f_fsid.val[1] << 32)), "dev %#jx",
	    (uintmax_t)st.st_dev);
	CHECK(st.st_uid == 0 && st.st_gid == 0 && st.st_gen != 0 &&
	    st.st_birthtim.tv_sec > 0, "owner %u:%u gen %ju", st.st_uid,
	    st.st_gid, (uintmax_t)st.st_gen);
	{
		char *argv[] = { __DECONST(char *, "/rescue/mount"),
		    __DECONST(char *, "-p"), NULL };

		status = run(argv, out, sizeof(out));
		/* Its columns are padded by tabs to the names' lengths. */
		snprintf(line, sizeof(line), "\n%s\t", pool);
		CHECK(status == 0 && strstr(out, line) != NULL &&
		    strstr(out, "\t/tmp/zmnt\t\tzfs\tro,nfsv4acls \t0 0\n") != NULL,
		    "mount -p: %s", out);
	}
	FAILS(kldunload(id), EBUSY);
	if (strcmp(pool, "abz2pop") == 0) {
		/* A second mount stacks on the first, as on FreeBSD. */
		CHECK(shell("/rescue/mount -t zfs -o ro abz2pop/gz /tmp/zmnt") == 0,
		    "abz2pop/gz over abz2pop");
		CHECK(statfs("/tmp/zmnt", &sf) == 0 &&
		    strcmp(sf.f_mntfromname, "abz2pop/gz") == 0, "top: %s",
		    sf.f_mntfromname);
		CHECK(unmount("/tmp/zmnt", 0) == 0, "%s", strerror(errno));
		CHECK(statfs("/tmp/zmnt", &sf) == 0 &&
		    strcmp(sf.f_mntfromname, "abz2pop") == 0, "below: %s",
		    sf.f_mntfromname);
	}
	CHECK(unmount("/tmp/zmnt", 0) == 0, "%s", strerror(errno));
	CHECK(statfs("/tmp/zmnt", &sf) == 0 &&
	    strcmp(sf.f_fstypename, "tmpfs") == 0, "after: %s", sf.f_fstypename);
	ZPOOL("export", pool, NULL, NULL, NULL, NULL);
}

/*
 * FreeBSD's `ls -loR` of abz2pop (tests/corpus/zfs/z2/abz2pop-listing.txt), as
 * listing_mask leaves it, with the owners' numbers for their names (the image
 * has no password file) and every time in full (capture-z2.sh sets `random`'s).
 */
static const char pop_listing[] =
    "drwxr-xr--+ 4 0 0 uarch 8 Dec 14 2026 15:20 dir\n"
    "drwxr-xr-x 2 0 0 uarch 4 Dec 14 2026 15:20 gz\n"
    "-rw-r--r-- 1 0 0 uarch 4194304 Dec 14 2026 15:20 holes\n"
    "-rw-r--r--+ 2 0 0 uarch 524288 Jan 2 2000 03:04 random\n"
    "-rw-r--r--+ 1 0 0 uarch,nodump 880000 Dec 14 2026 15:20 text\n"
    "drwxr-xr-x 3 0 0 uarch 6 Dec 14 2026 15:20 xdir\n"
    "\n"
    "./dir:\n"
    "prw-r--r-- 1 0 0 uarch 0 Dec 14 2026 15:20 fifo\n"
    "-rw-r--r--+ 2 0 0 uarch 524288 Jan 2 2000 03:04 hard\n"
    "-rw-r--r--+ 1 0 0 uarch 0 Dec 14 2026 15:20 inherited\n"
    "drwxr-xr-x+ 2 0 0 uarch 2 Dec 14 2026 15:20 inheriteddir\n"
    "lrwxr-xr-x 1 0 0 uarch 9 Dec 14 2026 15:20 link -> ../random\n"
    "drwsr-x--- 2 65534 0 uarch 2 Dec 14 2026 15:20 sub\n"
    "\n"
    "./dir/inheriteddir:\n"
    "\n"
    "./dir/sub:\n"
    "\n"
    "./gz:\n"
    "-rw-r--r-- 1 0 0 uarch 262144 Dec 14 2026 15:20 random\n"
    "-rw-r--r-- 1 0 0 uarch 1200000 Dec 14 2026 15:20 text\n"
    "\n"
    "./xdir:\n"
    "drwxr-xr--+ 4 0 0 uarch 8 Dec 14 2026 15:20 dir\n"
    "-rw-r--r-- 1 0 0 uarch 4194304 Dec 14 2026 15:20 holes\n"
    "-rw-r--r--+ 2 0 0 uarch 524288 Jan 2 2000 03:04 random\n"
    "-rw-r--r--+ 1 0 0 uarch,nodump 880000 Dec 14 2026 15:20 text\n"
    "\n"
    "./xdir/dir:\n"
    "prw-r--r-- 1 0 0 uarch 0 Dec 14 2026 15:20 fifo\n"
    "-rw-r--r--+ 2 0 0 uarch 524288 Jan 2 2000 03:04 hard\n"
    "-rw-r--r--+ 1 0 0 uarch 0 Dec 14 2026 15:20 inherited\n"
    "drwxr-xr-x+ 2 0 0 uarch 2 Dec 14 2026 15:20 inheriteddir\n"
    "lrwxr-xr-x 1 0 0 uarch 9 Dec 14 2026 15:20 link -> ../random\n"
    "drwsr-x--- 2 65534 0 uarch 2 Dec 14 2026 15:20 sub\n"
    "\n"
    "./xdir/dir/inheriteddir:\n"
    "\n"
    "./xdir/dir/sub:\n"
    "";

/*
 * `ls -l`'s output without its `total` lines, its columns' runs of blanks as one.
 */
static void
listing_mask(char *text)
{
	char *in = text, *out = text, *eol;

	while (*in != '\0') {
		if ((in == text || in[-1] == '\n') && strncmp(in, "total ", 6) == 0) {
			eol = strchr(in, '\n');
			in = eol != NULL ? eol + 1 : in + strlen(in);
			continue;
		}
		if ((*in == ' ' || *in == '\t') && out > text &&
		    (out[-1] == ' ')) {
			in++;
			continue;
		}
		*out++ = *in == '\t' ? ' ' : *in;
		in++;
	}
	*out = '\0';
}

/*
 * FreeBSD's `getfacl -h` of every file of abz2pop (tests/corpus/zfs/z2/abz2pop-listing.txt),
 * with the owners' numbers for their names, as for pop_listing.
 */
static const char pop_getfacl[] =
    "# file: .\n"
    "# owner: 0\n"
    "# group: 0\n"
    "            owner@:rwxp--aARWcCos:-------:allow\n"
    "            group@:r-x---a-R-c--s:-------:allow\n"
    "         everyone@:r-x---a-R-c--s:-------:allow\n"
    "\n"
    "# file: ./dir\n"
    "# owner: 0\n"
    "# group: 0\n"
    "            owner@:rwxp--aARWcCos:-------:allow\n"
    "            group@:r-x---a-R-c--s:-------:allow\n"
    "         everyone@:r-------------:fd-----:allow\n"
    "\n"
    "# file: ./dir/fifo\n"
    "# owner: 0\n"
    "# group: 0\n"
    "            owner@:rw-p--aARWcCos:-------:allow\n"
    "            group@:r-----a-R-c--s:-------:allow\n"
    "         everyone@:r-----a-R-c--s:-------:allow\n"
    "\n"
    "# file: ./dir/hard\n"
    "# owner: 0\n"
    "# group: 0\n"
    "        user:65534:rw------------:-------:allow\n"
    "            owner@:rw-p--aARWcCos:-------:allow\n"
    "            group@:r-----a-R-c--s:-------:allow\n"
    "         everyone@:r-----a-R-c--s:-------:allow\n"
    "\n"
    "# file: ./dir/inherited\n"
    "# owner: 0\n"
    "# group: 0\n"
    "         everyone@:r-------------:------I:allow\n"
    "            owner@:rw-p--aARWcCos:-------:allow\n"
    "            group@:r-----a-R-c--s:-------:allow\n"
    "         everyone@:r-----a-R-c--s:-------:allow\n"
    "\n"
    "# file: ./dir/inheriteddir\n"
    "# owner: 0\n"
    "# group: 0\n"
    "         everyone@:r-------------:fd----I:allow\n"
    "            owner@:rwxp--aARWcCos:-------:allow\n"
    "            group@:r-x---a-R-c--s:-------:allow\n"
    "         everyone@:r-x---a-R-c--s:-------:allow\n"
    "\n"
    "# file: ./dir/link\n"
    "# owner: 0\n"
    "# group: 0\n"
    "            owner@:rwxp--aARWcCos:-------:allow\n"
    "            group@:r-x---a-R-c--s:-------:allow\n"
    "         everyone@:r-x---a-R-c--s:-------:allow\n"
    "\n"
    "# file: ./dir/sub\n"
    "# owner: 65534\n"
    "# group: 0\n"
    "            owner@:rwxp--aARWcCos:-------:allow\n"
    "            group@:r-x---a-R-c--s:-------:allow\n"
    "         everyone@:------a-R-c--s:-------:allow\n"
    "\n"
    "# file: ./gz\n"
    "# owner: 0\n"
    "# group: 0\n"
    "            owner@:rwxp--aARWcCos:-------:allow\n"
    "            group@:r-x---a-R-c--s:-------:allow\n"
    "         everyone@:r-x---a-R-c--s:-------:allow\n"
    "\n"
    "# file: ./gz/random\n"
    "# owner: 0\n"
    "# group: 0\n"
    "            owner@:rw-p--aARWcCos:-------:allow\n"
    "            group@:r-----a-R-c--s:-------:allow\n"
    "         everyone@:r-----a-R-c--s:-------:allow\n"
    "\n"
    "# file: ./gz/text\n"
    "# owner: 0\n"
    "# group: 0\n"
    "            owner@:rw-p--aARWcCos:-------:allow\n"
    "            group@:r-----a-R-c--s:-------:allow\n"
    "         everyone@:r-----a-R-c--s:-------:allow\n"
    "\n"
    "# file: ./holes\n"
    "# owner: 0\n"
    "# group: 0\n"
    "            owner@:rw-p--aARWcCos:-------:allow\n"
    "            group@:r-----a-R-c--s:-------:allow\n"
    "         everyone@:r-----a-R-c--s:-------:allow\n"
    "\n"
    "# file: ./random\n"
    "# owner: 0\n"
    "# group: 0\n"
    "        user:65534:rw------------:-------:allow\n"
    "            owner@:rw-p--aARWcCos:-------:allow\n"
    "            group@:r-----a-R-c--s:-------:allow\n"
    "         everyone@:r-----a-R-c--s:-------:allow\n"
    "\n"
    "# file: ./text\n"
    "# owner: 0\n"
    "# group: 0\n"
    "           group:5:-w------------:-------:deny\n"
    "            owner@:rw-p--aARWcCos:-------:allow\n"
    "            group@:r-----a-R-c--s:-------:allow\n"
    "         everyone@:r-----a-R-c--s:-------:allow\n"
    "\n"
    "# file: ./xdir\n"
    "# owner: 0\n"
    "# group: 0\n"
    "            owner@:rwxp--aARWcCos:-------:allow\n"
    "            group@:r-x---a-R-c--s:-------:allow\n"
    "         everyone@:r-x---a-R-c--s:-------:allow\n"
    "\n"
    "# file: ./xdir/dir\n"
    "# owner: 0\n"
    "# group: 0\n"
    "            owner@:rwxp--aARWcCos:-------:allow\n"
    "            group@:r-x---a-R-c--s:-------:allow\n"
    "         everyone@:r-------------:fd-----:allow\n"
    "\n"
    "# file: ./xdir/dir/fifo\n"
    "# owner: 0\n"
    "# group: 0\n"
    "            owner@:rw-p--aARWcCos:-------:allow\n"
    "            group@:r-----a-R-c--s:-------:allow\n"
    "         everyone@:r-----a-R-c--s:-------:allow\n"
    "\n"
    "# file: ./xdir/dir/hard\n"
    "# owner: 0\n"
    "# group: 0\n"
    "        user:65534:rw------------:-------:allow\n"
    "            owner@:rw-p--aARWcCos:-------:allow\n"
    "            group@:r-----a-R-c--s:-------:allow\n"
    "         everyone@:r-----a-R-c--s:-------:allow\n"
    "\n"
    "# file: ./xdir/dir/inherited\n"
    "# owner: 0\n"
    "# group: 0\n"
    "         everyone@:r-------------:------I:allow\n"
    "            owner@:rw-p--aARWcCos:-------:allow\n"
    "            group@:r-----a-R-c--s:-------:allow\n"
    "         everyone@:r-----a-R-c--s:-------:allow\n"
    "\n"
    "# file: ./xdir/dir/inheriteddir\n"
    "# owner: 0\n"
    "# group: 0\n"
    "         everyone@:r-------------:fd----I:allow\n"
    "            owner@:rwxp--aARWcCos:-------:allow\n"
    "            group@:r-x---a-R-c--s:-------:allow\n"
    "         everyone@:r-x---a-R-c--s:-------:allow\n"
    "\n"
    "# file: ./xdir/dir/link\n"
    "# owner: 0\n"
    "# group: 0\n"
    "            owner@:rwxp--aARWcCos:-------:allow\n"
    "            group@:r-x---a-R-c--s:-------:allow\n"
    "         everyone@:r-x---a-R-c--s:-------:allow\n"
    "\n"
    "# file: ./xdir/dir/sub\n"
    "# owner: 65534\n"
    "# group: 0\n"
    "            owner@:rwxp--aARWcCos:-------:allow\n"
    "            group@:r-x---a-R-c--s:-------:allow\n"
    "         everyone@:------a-R-c--s:-------:allow\n"
    "\n"
    "# file: ./xdir/holes\n"
    "# owner: 0\n"
    "# group: 0\n"
    "            owner@:rw-p--aARWcCos:-------:allow\n"
    "            group@:r-----a-R-c--s:-------:allow\n"
    "         everyone@:r-----a-R-c--s:-------:allow\n"
    "\n"
    "# file: ./xdir/random\n"
    "# owner: 0\n"
    "# group: 0\n"
    "        user:65534:rw------------:-------:allow\n"
    "            owner@:rw-p--aARWcCos:-------:allow\n"
    "            group@:r-----a-R-c--s:-------:allow\n"
    "         everyone@:r-----a-R-c--s:-------:allow\n"
    "\n"
    "# file: ./xdir/text\n"
    "# owner: 0\n"
    "# group: 0\n"
    "           group:5:-w------------:-------:deny\n"
    "            owner@:rw-p--aARWcCos:-------:allow\n"
    "            group@:r-----a-R-c--s:-------:allow\n"
    "         everyone@:r-----a-R-c--s:-------:allow\n"
    "";

static int
path_order(const void *a, const void *b)
{
	return (strcmp(*(char *const *)a, *(char *const *)b));
}

/*
 * Every path under dir, dir's own first (at most max), as `find dir | sort` gives them; each
 * a copy the caller frees.
 */
static int
paths_under(const char *dir, char **paths, int max)
{
	struct stat st;
	struct _dirdesc *d;	/* DIR, which this file names the modules. */
	struct dirent *e;
	char path[PATH_MAX];
	int n = 0, i;

	if (max < 1)
		return (0);
	paths[n] = strdup(dir);
	CHECK(paths[n++] != NULL, "strdup");
	d = opendir(dir);
	if (d == NULL)
		return (n);
	while ((e = readdir(d)) != NULL && n < max) {
		if (strcmp(e->d_name, ".") == 0 || strcmp(e->d_name, "..") == 0)
			continue;
		snprintf(path, sizeof(path), "%s/%s", dir, e->d_name);
		if (lstat(path, &st) == 0 && S_ISDIR(st.st_mode))
			n += paths_under(path, paths + n, max - n);
		else {
			paths[n] = strdup(path);
			CHECK(paths[n++] != NULL, "strdup");
		}
	}
	closedir(d);
	for (i = 0; i < n; i++)
		if (paths[i] == NULL)
			return (0);
	qsort(paths, (size_t)n, sizeof(paths[0]), path_order);
	return (n);
}

/*
 * The extended attributes of each of paths (not followed), as `lsextattr -h` and
 * `getextattr -h` give them: a line for each path with any, or with an error, naming each
 * namespace's attributes with their values (or its error), into out.
 */
static void
xattr_lines(char **paths, int n, char *out, size_t size)
{
	static const struct {
		int ns;
		const char *name;
	} nss[] = {
		{ EXTATTR_NAMESPACE_USER, "user" },
		{ EXTATTR_NAMESPACE_SYSTEM, "system" },
	};
	char names[1024], name[256], value[256], line[2048];
	ssize_t len, v, off;
	size_t k, used = 0;
	int i, l;

	out[0] = '\0';
	for (i = 0; i < n; i++) {
		line[0] = '\0';
		for (k = 0; k < nitems(nss); k++) {
			len = extattr_list_link(paths[i], nss[k].ns, names, sizeof(names));
			if (len < 0) {
				snprintf(line + strlen(line), sizeof(line) - strlen(line),
				    " %s: %s", nss[k].name, strerror(errno));
				continue;
			}
			for (off = 0; off < len; off += 1 + l) {
				l = (unsigned char)names[off];
				CHECK(off + 1 + l <= len, "%s: a name past the list", paths[i]);
				if (off + 1 + l > len)
					break;
				memcpy(name, names + off + 1, (size_t)l);
				name[l] = '\0';
				v = extattr_get_link(paths[i], nss[k].ns, name, value,
				    sizeof(value) - 1);
				if (v < 0) {
					snprintf(line + strlen(line), sizeof(line) - strlen(line),
					    " %s %s: %s", nss[k].name, name, strerror(errno));
					continue;
				}
				value[v] = '\0';
				snprintf(line + strlen(line), sizeof(line) - strlen(line),
				    " %s %s=%s", nss[k].name, name, value);
			}
		}
		if (line[0] != '\0' && used < size)
			used += (size_t)snprintf(out + used, size - used, "%s:%s\n", paths[i],
			    line);
	}
}

/*
 * FreeBSD's populated pool, mounted read-only as FreeBSD listed it (its datasets xdir and gz
 * over their directories), lists as there (tests/corpus/zfs/z2/abz2pop-listing.txt): `ls`,
 * with the `+` of a file with an access list, and every file's list (`getfacl -h`).
 */
static void
zfs_listing(void)
{
	static const char pop_xattrs[] =
	    "./dir/fifo: user: Operation not supported system: Operation not supported\n"
	    "./dir/hard: user color=green system acl-free=yes\n"
	    "./random: user color=green system acl-free=yes\n"
	    "./text: user empty=\n"
	    "./xdir/dir/fifo: user: Operation not supported system: Operation not supported\n"
	    "./xdir/dir/hard: user color=green system acl-free=yes\n"
	    "./xdir/random: user color=green system acl-free=yes\n"
	    "./xdir/text: user empty=\n";
	static char out[16384];
	/* `ls` alone shows a year or a time of day by today's date. */
	char *ls[] = { __DECONST(char *, "/rescue/ls"), __DECONST(char *, "-loR"),
	    __DECONST(char *, "-D"), __DECONST(char *, "%b %e %Y %H:%M"),
	    __DECONST(char *, "."), NULL };
	int status;

	ZPOOL("import", "-fN", "-ocachefile=none", "-oreadonly=on", "abz2pop", NULL);
	(void)mkdir("/tmp/zmnt", 0755);
	CHECK(shell("/rescue/mount -t zfs -o ro abz2pop /tmp/zmnt && "
	    "/rescue/mount -t zfs -o ro abz2pop/xdir /tmp/zmnt/xdir && "
	    "/rescue/mount -t zfs -o ro abz2pop/gz /tmp/zmnt/gz") == 0, "mounts");
	CHECK(chdir("/tmp/zmnt") == 0, "%s", strerror(errno));
	/* The times as the capture's machine showed them: US Central, in winter. */
	CHECK(setenv("TZ", "CST6", 1) == 0, "%s", strerror(errno));
	status = run(ls, out, sizeof(out));
	CHECK(unsetenv("TZ") == 0, "%s", strerror(errno));
	CHECK(chdir("/") == 0, "%s", strerror(errno));
	listing_mask(out);
	CHECK(status == 0 && strcmp(out, pop_listing) == 0,
	    "ls -loR, status %d:\n%s", status, out);
	{
		char *paths[64], *argv[68];
		int n, i;

		CHECK(chdir("/tmp/zmnt") == 0, "%s", strerror(errno));
		n = paths_under(".", paths, 64);
		CHECK(n > 0 && n < 64, "%d paths", n);
		argv[0] = __DECONST(char *, "/rescue/getfacl");
		argv[1] = __DECONST(char *, "-h");
		for (i = 0; i < n; i++)
			argv[2 + i] = paths[i];
		argv[2 + n] = NULL;
		status = run(argv, out, sizeof(out));
		CHECK(chdir("/") == 0, "%s", strerror(errno));
		CHECK(status == 0 && strcmp(out, pop_getfacl) == 0,
		    "getfacl -h, status %d:\n%s", status, out);
		/*
		 * The extended attributes tests/zfs/capture-z2.sh set, in the system attributes
		 * (the pool's root) and in attribute directories (xattr=dir); a fifo has none.
		 */
		CHECK(chdir("/tmp/zmnt") == 0, "%s", strerror(errno));
		xattr_lines(paths, n, out, sizeof(out));
		CHECK(chdir("/") == 0, "%s", strerror(errno));
		CHECK(strcmp(out, pop_xattrs) == 0, "extended attributes:\n%s", out);
		/*
		 * Holes and data as ZFS finds them, a record (128 KiB) at a time: tests/zfs/
		 * capture-z2.sh wrote "head" at 0 and "middle" at 2 MiB of a 4 MiB file, and
		 * FreeBSD answers so (abz2pop-asked.txt).
		 */
		{
			static const char *const holey[] = { "/tmp/zmnt/holes",
			    "/tmp/zmnt/xdir/holes" };
			static const struct {
				off_t from;
				int whence;
				off_t to;
			} seeks[] = {
				{ 0, SEEK_DATA, 0 }, { 0, SEEK_HOLE, 131072 },
				{ 131072, SEEK_DATA, 2097152 }, { 2097152, SEEK_HOLE, 2228224 },
				{ 2228224, SEEK_HOLE, 2228224 }, { 2228224, SEEK_DATA, -1 },
				{ 4194304, SEEK_HOLE, -1 },
			};
			size_t h, q;
			off_t got;
			int fd;

			for (h = 0; h < nitems(holey); h++) {
				fd = open(holey[h], O_RDONLY);
				CHECK(fd >= 0, "%s: %s", holey[h], strerror(errno));
				if (fd < 0)
					continue;
				for (q = 0; q < nitems(seeks); q++) {
					errno = 0;
					got = lseek(fd, seeks[q].from, seeks[q].whence);
					CHECK(got == seeks[q].to && (got != -1 || errno == ENXIO),
					    "%s: seek %d from %jd: %jd (%s), not %jd", holey[h],
					    seeks[q].whence, (intmax_t)seeks[q].from, (intmax_t)got,
					    strerror(errno), (intmax_t)seeks[q].to);
				}
				close(fd);
			}
		}
		for (i = 0; i < n; i++)
			free(paths[i]);
	}
	{
		/* getconf -a's names (the listing's getconf); -1 is "undefined". */
		static const struct {
			int name;
			long value;
		} conf[] = {
			{ _PC_ACL_EXTENDED, 0 }, { _PC_ACL_NFS4, 1 },
			{ _PC_ACL_PATH_MAX, 254 }, { _PC_CAP_PRESENT, 0 },
			{ _PC_DEALLOC_PRESENT, 1 }, { _PC_FILESIZEBITS, 64 },
			{ _PC_INF_PRESENT, 0 }, { _PC_LINK_MAX, 9223372036854775807L },
			{ _PC_MAC_PRESENT, 0 }, { _PC_MAX_CANON, -1 },
			{ _PC_MAX_INPUT, -1 }, { _PC_MIN_HOLE_SIZE, 131072 },
			{ _PC_NAME_MAX, 255 }, { _PC_PATH_MAX, 1024 },
			{ _PC_PIPE_BUF, 512 }, { _PC_ALLOC_SIZE_MIN, -1 },
			{ _PC_REC_INCR_XFER_SIZE, -1 }, { _PC_REC_MAX_XFER_SIZE, -1 },
			{ _PC_REC_MIN_XFER_SIZE, -1 }, { _PC_REC_XFER_ALIGN, -1 },
			{ _PC_SYMLINK_MAX, -1 }, { _PC_CHOWN_RESTRICTED, -1 },
			{ _PC_NO_TRUNC, -1 }, { _PC_VDISABLE, -1 },
			{ _PC_ASYNC_IO, 200112 }, { _PC_PRIO_IO, -1 },
			{ _PC_SYNC_IO, -1 },
		};
		size_t i;
		long v;

		for (i = 0; i < nitems(conf); i++) {
			v = pathconf("/tmp/zmnt", conf[i].name);
			CHECK(v == conf[i].value, "pathconf %d: %ld, not %ld",
			    conf[i].name, v, conf[i].value);
		}
	}
	printf("kld: FreeBSD's pool lists as there\n");
	{
		/* The listing's sha256 -r, read in pieces of odd sizes. */
		static const struct {
			const char *path, *sum;
		} sums[] = {
			{ "./dir/hard", "2ec81588aed9683707f1d3060b8baba59ef7339a233dea89159b9307c5fa3495" },
			{ "./dir/inherited", "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855" },
			{ "./gz/random", "c27b3a012364f19785b0330e0dabcd625060975132b208dfdff47d1c5f3c90ca" },
			{ "./gz/text", "98fb6149d3ecb89dde6ef443f5273d5f5251a7e21d8fb3283f46ce51cbcd5319" },
			{ "./holes", "bb6a818585a458a7e93c8319e39fef1f791e3984e1b7dcb02c82cbc6afdb9dda" },
			{ "./random", "2ec81588aed9683707f1d3060b8baba59ef7339a233dea89159b9307c5fa3495" },
			{ "./text", "6f82cf901493a2e86e6e36de2d8f0ddcb7abc456f4bf570d1013bcb29312bd8e" },
			{ "./xdir/dir/hard", "42d39355c52484dfe768d7a85cd9268e0e5fc08af96ed079e06e27a93c774007" },
			{ "./xdir/dir/inherited", "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855" },
			{ "./xdir/holes", "bb6a818585a458a7e93c8319e39fef1f791e3984e1b7dcb02c82cbc6afdb9dda" },
			{ "./xdir/random", "42d39355c52484dfe768d7a85cd9268e0e5fc08af96ed079e06e27a93c774007" },
			{ "./xdir/text", "6f82cf901493a2e86e6e36de2d8f0ddcb7abc456f4bf570d1013bcb29312bd8e" },
		};
		static unsigned char buf[70001];
		unsigned char digest[SHA256_DIGEST_LENGTH];
		char hex[2 * SHA256_DIGEST_LENGTH + 1], path[64];
		SHA256_CTX ctx;
		size_t i, j, piece;
		ssize_t n;
		int fd;

		struct stat st;
		unsigned char *map;
		int mapped;

		/* Each file read, then mapped (its pages through the pager, zfs_getpages). */
		for (mapped = 0; mapped < 2; mapped++)
		for (i = 0; i < nitems(sums); i++) {
			snprintf(path, sizeof(path), "/tmp/zmnt/%s", sums[i].path + 2);
			fd = open(path, O_RDONLY);
			CHECK(fd >= 0, "%s: %s", path, strerror(errno));
			SHA256_Init(&ctx);
			if (mapped) {
				CHECK(fstat(fd, &st) == 0, "%s", strerror(errno));
				if (st.st_size > 0) {
					map = mmap(NULL, (size_t)st.st_size, PROT_READ,
					    MAP_SHARED, fd, 0);
					CHECK(map != MAP_FAILED, "%s: %s", path, strerror(errno));
					SHA256_Update(&ctx, map, (size_t)st.st_size);
					CHECK(munmap(map, (size_t)st.st_size) == 0, "%s",
					    strerror(errno));
				}
			} else {
				piece = 4096 + 977 * i;
				while ((n = read(fd, buf, piece)) > 0) {
					SHA256_Update(&ctx, buf, (size_t)n);
					piece = piece * 3 % sizeof(buf) + 1;
				}
				CHECK(n == 0, "%s: %s", path, strerror(errno));
			}
			close(fd);
			SHA256_Final(digest, &ctx);
			for (j = 0; j < sizeof(digest); j++)
				snprintf(hex + 2 * j, 3, "%02x", digest[j]);
			CHECK(strcmp(hex, sums[i].sum) == 0, "%s%s: sum %s, not %s",
			    mapped ? "mapped " : "", path, hex, sums[i].sum);
		}

		/*
		 * A read into a private mapping of the file itself: the copy faults on
		 * the file's own pages, under zfs_read's range lock (vn_io_fault, K6),
		 * and what is read is the file, in pages that were resident (mappedread).
		 */
		fd = open("/tmp/zmnt/random", O_RDONLY);
		CHECK(fd >= 0, "%s", strerror(errno));
		map = mmap(NULL, 524288, PROT_READ | PROT_WRITE, MAP_PRIVATE, fd, 0);
		CHECK(map != MAP_FAILED, "%s", strerror(errno));
		CHECK(pread(fd, map + 65536, 131072, 0) == 131072, "%s", strerror(errno));
		CHECK(pread(fd, buf, 65536, 0) == 65536, "%s", strerror(errno));
		CHECK(memcmp(map + 65536, buf, 65536) == 0, "the file's own mapping");
		CHECK(munmap(map, 524288) == 0, "%s", strerror(errno));
		CHECK(pread(fd, buf, 4096, 4096) == 4096, "%s", strerror(errno));
		map = mmap(NULL, 524288, PROT_READ, MAP_SHARED, fd, 0);
		CHECK(map != MAP_FAILED, "%s", strerror(errno));
		CHECK(memcmp(map + 4096, buf, 4096) == 0, "the mapping, after");
		close(fd);
		/*
		 * Access as the stored lists and the modes decide it, by credential
		 * (zfs_freebsd_access, zfs_zaccess): FreeBSD's answers where the
		 * corpus's getfacl section and the modes settle them.
		 */
		{
			static const struct {
				uid_t uid;
				gid_t gid;
				const char *path;
				int mode, error;
			} cases[] = {
				{ 0, 0, "random", R_OK, 0 },
				/* No execute bit: not even the superuser. */
				{ 0, 0, "random", X_OK, EACCES },
				{ 0, 0, "random", W_OK, EROFS },
				{ 0, 0, "dir/sub", X_OK, 0 },
				/* everyone@ may only read dir, so not reach into it. */
				{ 65534, 65534, "dir", R_OK, 0 },
				{ 65534, 65534, "dir", X_OK, EACCES },
				{ 65534, 65534, "dir/hard", R_OK, EACCES },
				{ 65534, 65534, "random", R_OK, 0 },
				{ 65534, 65534, "random", W_OK, EROFS },
				/* group@ (wheel) may search dir; dir/sub is nobody's, 0750. */
				{ 1001, 0, "dir/sub", X_OK, 0 },
				{ 1001, 0, "dir/sub", R_OK, 0 },
				{ 1001, 0, "dir/sub", W_OK, EROFS },
				{ 1001, 1001, "text", R_OK, 0 },
				{ 1001, 1001, "dir", X_OK, EACCES },
			};
			char at[64];
			pid_t pid;
			int status;

			for (i = 0; i < nitems(cases); i++) {
				snprintf(at, sizeof(at), "/tmp/zmnt/%s", cases[i].path);
				pid = fork();
				CHECK(pid >= 0, "%s", strerror(errno));
				if (pid == 0) {
					gid_t g = cases[i].gid;

					if (cases[i].uid != 0 && (setgroups(1, &g) != 0 ||
					    setgid(g) != 0 || setuid(cases[i].uid) != 0))
						_exit(255);
					_exit(access(at, cases[i].mode) == 0 ? 0 : errno);
				}
				CHECK(waitpid(pid, &status, 0) == pid, "%s", strerror(errno));
				CHECK(WIFEXITED(status) && WEXITSTATUS(status) == cases[i].error,
				    "access(%s, %d) as %u: %d, not %d", at, cases[i].mode,
				    cases[i].uid, WIFEXITED(status) ? WEXITSTATUS(status) : -1,
				    cases[i].error);
			}
		}
		printf("kld: FreeBSD's pool's access lists decide as there\n");

		/*
		 * Identity under recycling (docs/storage/zfs.md §8.1): with kern.maxvnodes at
		 * its least, the reclaimer prunes the mount's idle vnodes every second
		 * while eight processes look names up, list, read and read links. Every
		 * answer stays the one before: the same file, the same bytes; and the
		 * witness finds no lock taken out of order.
		 */
		{
			static const char *const paths[] = {
				"random", "text", "holes", "dir", "dir/hard", "dir/inherited",
				"dir/link", "dir/sub", "gz/random", "gz/text", "xdir/random",
				"xdir/dir/hard",
			};
			static struct {
				struct stat st;
				unsigned char head[512];
				ssize_t n;
				char link[256];
				ssize_t linklen;
			} want[nitems(paths)];
			u_long maxv, least = 1;
			size_t len = sizeof(maxv);
			struct timespec t0, t;
			struct dirent *de;
			char at[64];
			unsigned char got[512];
			char link[256];
			struct stat st;
			pid_t pids[8];
			struct _dirdesc *dirp;	/* DIR, which this file names the module directory */
			int status, fd, k, entries, rounds;

			for (i = 0; i < nitems(paths); i++) {
				snprintf(at, sizeof(at), "/tmp/zmnt/%s", paths[i]);
				CHECK(lstat(at, &want[i].st) == 0, "%s: %s", at, strerror(errno));
				want[i].n = -1;
				if (S_ISREG(want[i].st.st_mode)) {
					fd = open(at, O_RDONLY);
					CHECK(fd >= 0, "%s: %s", at, strerror(errno));
					want[i].n = read(fd, want[i].head, sizeof(want[i].head));
					close(fd);
				}
				want[i].linklen = S_ISLNK(want[i].st.st_mode) ?
				    readlink(at, want[i].link, sizeof(want[i].link)) : -1;
			}
			CHECK(sysctlbyname("kern.maxvnodes", &maxv, &len, &least,
			    sizeof(least)) == 0, "%s", strerror(errno));
			for (k = 0; k < (int)nitems(pids); k++) {
				pids[k] = fork();
				CHECK(pids[k] >= 0, "%s", strerror(errno));
				if (pids[k] != 0)
					continue;
				clock_gettime(CLOCK_MONOTONIC, &t0);
				rounds = 0;
				do {
					for (i = 0; i < nitems(paths); i++) {
						size_t m = (i + (size_t)k) % nitems(paths);

						snprintf(at, sizeof(at), "/tmp/zmnt/%s", paths[m]);
						if (lstat(at, &st) != 0 ||
						    st.st_ino != want[m].st.st_ino ||
						    st.st_dev != want[m].st.st_dev ||
						    st.st_size != want[m].st.st_size ||
						    st.st_nlink != want[m].st.st_nlink)
							_exit(10 + (int)m);
						if (want[m].n >= 0) {
							fd = open(at, O_RDONLY);
							if (fd < 0 ||
							    read(fd, got, sizeof(got)) != want[m].n ||
							    memcmp(got, want[m].head, (size_t)want[m].n) != 0)
								_exit(30 + (int)m);
							close(fd);
						}
						if (want[m].linklen >= 0 &&
						    (readlink(at, link, sizeof(link)) != want[m].linklen ||
						    memcmp(link, want[m].link, (size_t)want[m].linklen) != 0))
							_exit(50 + (int)m);
					}
					dirp = opendir((k & 1) ? "/tmp/zmnt/dir" : "/tmp/zmnt/xdir");
					if (dirp == NULL)
						_exit(70);
					entries = 0;
					while ((de = readdir(dirp)) != NULL)
						entries++;
					closedir(dirp);
					if (entries < 3)
						_exit(71);
					rounds++;
					clock_gettime(CLOCK_MONOTONIC, &t);
				} while (t.tv_sec - t0.tv_sec < 4);
				_exit(rounds > 0 ? 0 : 72);
			}
			for (k = 0; k < (int)nitems(pids); k++) {
				CHECK(waitpid(pids[k], &status, 0) == pids[k], "%s",
				    strerror(errno));
				CHECK(WIFEXITED(status) && WEXITSTATUS(status) == 0,
				    "identity stress %d: status %#x", k, status);
			}
			CHECK(sysctlbyname("kern.maxvnodes", NULL, NULL, &maxv,
			    sizeof(maxv)) == 0, "%s", strerror(errno));
		}
		printf("kld: FreeBSD's pool's files keep who they are as vnodes go\n");

		/* Left mapped across a forced unmount: plain memory, zeros, no signal. */
		CHECK(unmount("/tmp/zmnt/gz", 0) == 0, "%s", strerror(errno));
		CHECK(unmount("/tmp/zmnt/xdir", 0) == 0, "%s", strerror(errno));
		CHECK(unmount("/tmp/zmnt", MNT_FORCE) == 0, "%s", strerror(errno));
		ZPOOL("export", "abz2pop", NULL, NULL, NULL, NULL);
		for (j = 0; j < 524288; j += 4096)
			CHECK(map[j] == 0, "mapped page %zu after the unmount: %d", j / 4096,
			    map[j]);
		CHECK(munmap(map, 524288) == 0, "%s", strerror(errno));
	}
	printf("kld: FreeBSD's pool's files read and map as there\n");
}

/*
 * Writes (docs/storage/zfs.md §8.4) on FreeBSD's populated pool, imported writable and
 * mounted read-write: across a record's end under a shared mapping, whose pages take the
 * new bytes (update_pages); past the end; appended; synchronous (the intent log's commit,
 * zfs_get_data's zfs_zget); into an empty file, whose block grows; then the pool imported
 * again read-only, where all of it reads back.
 */
/*
 * Names made (docs/storage/zfs.md §8.3) in FreeBSD's `dir`, whose list has an inheritable
 * everyone@ read entry (file_inherit/dir_inherit): a file and a directory made there are as
 * FreeBSD made `dir/inherited` and `dir/inheriteddir` (abz2pop-listing.txt): the asked mode,
 * root's, the directory's group. A file made 0600 there is 0644: the inherited entry lets
 * everyone read, which zfs_mode_compute shows in the mode (derived from FreeBSD's source,
 * not captured), as is a fifo made 0640; under aclinherit=discard, 0600 stays. Then a symbolic link, a hard link, and the names
 * already taken.
 */
static void
zfs_made(void)
{
	struct stat st, d0, d1;
	char target[16];
	int fd;

	(void)umask(022);
	CHECK(stat("/tmp/zmnt/dir", &d0) == 0, "%s", strerror(errno));
	fd = open("/tmp/zmnt/dir/made", O_CREAT | O_EXCL | O_RDWR, 0644);
	CHECK(fd >= 0 && write(fd, "made", 4) == 4, "%s", strerror(errno));
	CHECK(fstat(fd, &st) == 0 && st.st_mode == (S_IFREG | 0644) && st.st_uid == 0 &&
	    st.st_gid == 0 && st.st_nlink == 1 && st.st_size == 4, "made: %#o %u:%u %ju",
	    st.st_mode, st.st_uid, st.st_gid, (uintmax_t)st.st_nlink);
	close(fd);
	CHECK(mkdir("/tmp/zmnt/dir/madedir", 0755) == 0, "%s", strerror(errno));
	CHECK(stat("/tmp/zmnt/dir/madedir", &st) == 0 && st.st_mode == (S_IFDIR | 0755) &&
	    st.st_nlink == 2 && st.st_size == 2 && st.st_gid == 0, "madedir: %#o %ju %jd",
	    st.st_mode, (uintmax_t)st.st_nlink, (intmax_t)st.st_size);
	fd = open("/tmp/zmnt/dir/private", O_CREAT | O_EXCL | O_WRONLY, 0600);
	CHECK(fd >= 0 && fstat(fd, &st) == 0 && st.st_mode == (S_IFREG | 0644),
	    "private: %#o", st.st_mode);
	close(fd);
	/* Under aclinherit=discard nothing is inherited: 0600 stays. */
	ZFS("set", "aclinherit=discard", "abz2pop", NULL, NULL, NULL);
	fd = open("/tmp/zmnt/dir/private0", O_CREAT | O_EXCL | O_WRONLY, 0600);
	CHECK(fd >= 0 && fstat(fd, &st) == 0 && st.st_mode == (S_IFREG | 0600),
	    "private0: %#o", st.st_mode);
	close(fd);
	ZFS("inherit", "aclinherit", "abz2pop", NULL, NULL, NULL);
	CHECK(symlink("made", "/tmp/zmnt/dir/madelink") == 0, "%s", strerror(errno));
	CHECK(lstat("/tmp/zmnt/dir/madelink", &st) == 0 && S_ISLNK(st.st_mode) &&
	    st.st_size == 4, "madelink: %#o %jd", st.st_mode, (intmax_t)st.st_size);
	memset(target, 0, sizeof(target));
	CHECK(readlink("/tmp/zmnt/dir/madelink", target, sizeof(target)) == 4 &&
	    strcmp(target, "made") == 0, "target %s", target);
	CHECK(link("/tmp/zmnt/dir/made", "/tmp/zmnt/dir/madehard") == 0, "%s",
	    strerror(errno));
	CHECK(stat("/tmp/zmnt/dir/made", &st) == 0 && st.st_nlink == 2, "links %ju",
	    (uintmax_t)st.st_nlink);
	/* A fifo inherits the file entries too: 0640 shows everyone's read. */
	CHECK(mkfifo("/tmp/zmnt/dir/madefifo", 0640) == 0 &&
	    stat("/tmp/zmnt/dir/madefifo", &st) == 0 && st.st_mode == (S_IFIFO | 0644),
	    "madefifo: %#o", st.st_mode);
	errno = 0;
	CHECK(mkdir("/tmp/zmnt/dir/made", 0755) == -1 && errno == EEXIST, "%s",
	    strerror(errno));
	errno = 0;
	CHECK(open("/tmp/zmnt/dir/made", O_CREAT | O_EXCL | O_RDWR, 0644) == -1 &&
	    errno == EEXIST, "%s", strerror(errno));
	errno = 0;
	CHECK(link("/tmp/zmnt/dir/madedir", "/tmp/zmnt/dir/dirlink") == -1 && errno == EPERM,
	    "%s", strerror(errno));
	CHECK(stat("/tmp/zmnt/dir", &d1) == 0 && d1.st_nlink == d0.st_nlink + 1 &&
	    d1.st_size == d0.st_size + 7, "dir: %ju links, %jd entries",
	    (uintmax_t)d1.st_nlink, (intmax_t)d1.st_size);
}

/* What zfs_made made, read back from the pool imported again. */
static void
zfs_made_kept(void)
{
	struct stat st;
	char back[8], target[16];
	int fd;

	fd = open("/tmp/zmnt/dir/madehard", O_RDONLY);
	CHECK(fd >= 0 && read(fd, back, sizeof(back)) == 4 && memcmp(back, "made", 4) == 0,
	    "kept: made");
	CHECK(fstat(fd, &st) == 0 && st.st_nlink == 2 && st.st_mode == (S_IFREG | 0644),
	    "kept: made's links and mode");
	close(fd);
	CHECK(stat("/tmp/zmnt/dir/madedir", &st) == 0 && st.st_mode == (S_IFDIR | 0755) &&
	    st.st_nlink == 2, "kept: madedir");
	CHECK(stat("/tmp/zmnt/dir/private", &st) == 0 && st.st_mode == (S_IFREG | 0644),
	    "kept: private");
	CHECK(stat("/tmp/zmnt/dir/private0", &st) == 0 && st.st_mode == (S_IFREG | 0600),
	    "kept: private0");
	memset(target, 0, sizeof(target));
	CHECK(readlink("/tmp/zmnt/dir/madelink", target, sizeof(target)) == 4 &&
	    strcmp(target, "made") == 0, "kept: madelink");
	CHECK(stat("/tmp/zmnt/dir/madefifo", &st) == 0 && S_ISFIFO(st.st_mode),
	    "kept: madefifo");
}

/* A dataset's count of unlinked files freed (dataset_kstats' nunlinked). */
static uint64_t
zfs_nunlinked(const char *dataset)
{
	char name[128];

	ZFS("get", "-Hpo", "value", "objsetid", dataset, NULL);
	snprintf(name, sizeof(name), "kstat.zfs.abz2pop.dataset.objset-0x%jx.nunlinked",
	    strtoumax(zfs_out, NULL, 10));
	return (number(name));
}

/*
 * Names removed (docs/storage/zfs.md §8.3): one of a hard link's two names; a directory with
 * an entry refused (ENOTEMPTY), then removed empty; the kinds refused; a file removed while
 * open, which still reads and writes with no links and is freed at its last close (the
 * dataset's nunlinked count); nothing made in a removed directory. A snapshot taken while
 * the removed file was open keeps it in its unlinked set, which its clone's read-write mount
 * drains (zfs_unlinked_drain).
 */
static void
zfs_removed(void)
{
	struct stat st, d0, d1;
	char back[8];
	uint64_t freed0;
	int fd, dfd;

	CHECK(stat("/tmp/zmnt/dir", &d0) == 0, "%s", strerror(errno));
	CHECK(unlink("/tmp/zmnt/dir/madehard") == 0, "%s", strerror(errno));
	CHECK(stat("/tmp/zmnt/dir/made", &st) == 0 && st.st_nlink == 1, "made: %ju links",
	    (uintmax_t)st.st_nlink);
	CHECK(mkdir("/tmp/zmnt/dir/madedir/sub", 0755) == 0, "%s", strerror(errno));
	errno = 0;
	CHECK(rmdir("/tmp/zmnt/dir/madedir") == -1 && errno == ENOTEMPTY, "%s",
	    strerror(errno));
	CHECK(rmdir("/tmp/zmnt/dir/madedir/sub") == 0 && rmdir("/tmp/zmnt/dir/madedir") == 0,
	    "%s", strerror(errno));
	errno = 0;
	CHECK(rmdir("/tmp/zmnt/dir/made") == -1 && errno == ENOTDIR, "%s", strerror(errno));
	errno = 0;
	CHECK(unlink("/tmp/zmnt/dir") == -1 && errno == EPERM, "%s", strerror(errno));
	CHECK(unlink("/tmp/zmnt/dir/madelink") == 0 && unlink("/tmp/zmnt/dir/madefifo") == 0,
	    "%s", strerror(errno));

	freed0 = zfs_nunlinked("abz2pop");
	fd = open("/tmp/zmnt/dir/made", O_RDWR);
	CHECK(fd >= 0 && unlink("/tmp/zmnt/dir/made") == 0, "%s", strerror(errno));
	CHECK(fstat(fd, &st) == 0 && st.st_nlink == 0, "open, removed: %ju links",
	    (uintmax_t)st.st_nlink);
	errno = 0;
	CHECK(stat("/tmp/zmnt/dir/made", &st) == -1 && errno == ENOENT, "%s", strerror(errno));
	CHECK(pwrite(fd, "more", 4, 4) == 4 && pread(fd, back, 8, 0) == 8 &&
	    memcmp(back, "mademore", 8) == 0, "open, removed: read and write");
	ZFS("snapshot", "abz2pop@open", NULL, NULL, NULL, NULL);
	CHECK(zfs_nunlinked("abz2pop") == freed0, "freed while open");
	close(fd);
	CHECK(zfs_nunlinked("abz2pop") == freed0 + 1, "not freed at its last close");

	CHECK(mkdir("/tmp/zmnt/dir/gone", 0755) == 0, "%s", strerror(errno));
	dfd = open("/tmp/zmnt/dir/gone", O_RDONLY | O_DIRECTORY);
	CHECK(dfd >= 0 && rmdir("/tmp/zmnt/dir/gone") == 0, "%s", strerror(errno));
	CHECK(fstat(dfd, &st) == 0 && st.st_nlink == 0, "removed directory: %ju links",
	    (uintmax_t)st.st_nlink);
	errno = 0;
	CHECK(openat(dfd, "x", O_CREAT | O_EXCL | O_WRONLY, 0644) == -1 && errno == ENOENT,
	    "%s", strerror(errno));
	errno = 0;
	CHECK(mkdirat(dfd, "y", 0755) == -1 && errno == ENOENT, "%s", strerror(errno));
	close(dfd);
	CHECK(stat("/tmp/zmnt/dir", &d1) == 0 && d1.st_nlink == d0.st_nlink - 1 &&
	    d1.st_size == d0.st_size - 5, "dir: %ju links, %jd entries",
	    (uintmax_t)d1.st_nlink, (intmax_t)d1.st_size);

	ZFS("clone", "-o", "canmount=noauto", "abz2pop@open", "abz2pop/drained", NULL);
	(void)mkdir("/tmp/zdrained", 0755);
	CHECK(shell("/rescue/mount -t zfs abz2pop/drained /tmp/zdrained") == 0, "the clone");
	CHECK(zfs_nunlinked("abz2pop/drained") == 1, "the clone's drain");
	CHECK(unmount("/tmp/zdrained", 0) == 0, "%s", strerror(errno));
	ZFS("destroy", "abz2pop/drained", NULL, NULL, NULL, NULL);
	ZFS("destroy", "abz2pop@open", NULL, NULL, NULL, NULL);
}

/* What zfs_removed removed, gone from the pool imported again. */
static void
zfs_removed_kept(void)
{
	static const char *const gone[] = { "made", "madehard", "madedir", "madelink",
		"madefifo", "gone" };
	struct stat st;
	size_t i;

	for (i = 0; i < nitems(gone); i++) {
		char at[64];

		snprintf(at, sizeof(at), "/tmp/zmnt/dir/%s", gone[i]);
		errno = 0;
		CHECK(lstat(at, &st) == -1 && errno == ENOENT, "kept: %s: %s", gone[i],
		    strerror(errno));
	}
	CHECK(stat("/tmp/zmnt/dir/private", &st) == 0, "kept: private");
}

/*
 * Names moved (docs/storage/zfs.md §8.3): within a directory; over a file, which is freed; a
 * directory to another parent, whose link counts move and whose `..` follows; a directory
 * into its own subtree (EINVAL); over a directory with an entry (ENOTEMPTY), then over an
 * empty one; and the kinds refused.
 */
static void
zfs_renamed(void)
{
	struct stat st, a, b;
	char back[8];
	uint64_t freed0;
	int fd;

	CHECK(mkdir("/tmp/zmnt/ren", 0755) == 0 && mkdir("/tmp/zmnt/ren/a", 0755) == 0 &&
	    mkdir("/tmp/zmnt/ren/b", 0755) == 0 && mkdir("/tmp/zmnt/ren/a/sub", 0755) == 0,
	    "%s", strerror(errno));
	fd = open("/tmp/zmnt/ren/f", O_CREAT | O_EXCL | O_WRONLY, 0644);
	CHECK(fd >= 0 && write(fd, "one", 3) == 3, "%s", strerror(errno));
	close(fd);
	fd = open("/tmp/zmnt/ren/g", O_CREAT | O_EXCL | O_WRONLY, 0644);
	CHECK(fd >= 0 && write(fd, "two", 3) == 3, "%s", strerror(errno));
	close(fd);
	CHECK(rename("/tmp/zmnt/ren/f", "/tmp/zmnt/ren/f2") == 0, "%s", strerror(errno));
	errno = 0;
	CHECK(stat("/tmp/zmnt/ren/f", &st) == -1 && errno == ENOENT, "%s", strerror(errno));
	freed0 = zfs_nunlinked("abz2pop");
	CHECK(rename("/tmp/zmnt/ren/g", "/tmp/zmnt/ren/f2") == 0, "%s", strerror(errno));
	fd = open("/tmp/zmnt/ren/f2", O_RDONLY);
	CHECK(fd >= 0 && read(fd, back, sizeof(back)) == 3 && memcmp(back, "two", 3) == 0,
	    "f2 after the replacing rename");
	close(fd);
	CHECK(zfs_nunlinked("abz2pop") == freed0 + 1, "the replaced file not freed");

	CHECK(rename("/tmp/zmnt/ren/a/sub", "/tmp/zmnt/ren/b/sub") == 0, "%s", strerror(errno));
	CHECK(stat("/tmp/zmnt/ren/a", &a) == 0 && a.st_nlink == 2 &&
	    stat("/tmp/zmnt/ren/b", &b) == 0 && b.st_nlink == 3, "links %ju %ju",
	    (uintmax_t)a.st_nlink, (uintmax_t)b.st_nlink);
	CHECK(stat("/tmp/zmnt/ren/b/sub/..", &st) == 0 && st.st_ino == b.st_ino,
	    "moved directory's parent %ju", (uintmax_t)st.st_ino);
	errno = 0;
	CHECK(rename("/tmp/zmnt/ren/b", "/tmp/zmnt/ren/b/sub/x") == -1 && errno == EINVAL,
	    "%s", strerror(errno));
	errno = 0;
	CHECK(rename("/tmp/zmnt/ren/b", "/tmp/zmnt/ren/b/x") == -1 && errno == EINVAL,
	    "into itself: %s", strerror(errno));
	CHECK(mkdir("/tmp/zmnt/ren/a/full", 0755) == 0 &&
	    mkdir("/tmp/zmnt/ren/a/full/x", 0755) == 0, "%s", strerror(errno));
	errno = 0;
	CHECK(rename("/tmp/zmnt/ren/b/sub", "/tmp/zmnt/ren/a/full") == -1 && errno == ENOTEMPTY,
	    "%s", strerror(errno));
	CHECK(rmdir("/tmp/zmnt/ren/a/full/x") == 0 &&
	    rename("/tmp/zmnt/ren/b/sub", "/tmp/zmnt/ren/a/full") == 0, "%s", strerror(errno));
	CHECK(stat("/tmp/zmnt/ren/a", &a) == 0 && a.st_nlink == 3 &&
	    stat("/tmp/zmnt/ren/b", &b) == 0 && b.st_nlink == 2, "links after %ju %ju",
	    (uintmax_t)a.st_nlink, (uintmax_t)b.st_nlink);
	errno = 0;
	CHECK(rename("/tmp/zmnt/ren/f2", "/tmp/zmnt/ren/a") == -1 && errno == EISDIR, "%s",
	    strerror(errno));
	errno = 0;
	CHECK(rename("/tmp/zmnt/ren/a", "/tmp/zmnt/ren/f2") == -1 && errno == ENOTDIR, "%s",
	    strerror(errno));
}

/* What zfs_renamed moved, where it went, in the pool imported again. */
static void
zfs_renamed_kept(void)
{
	struct stat st, a;
	char back[8];
	int fd;

	fd = open("/tmp/zmnt/ren/f2", O_RDONLY);
	CHECK(fd >= 0 && read(fd, back, sizeof(back)) == 3 && memcmp(back, "two", 3) == 0,
	    "kept: f2");
	close(fd);
	errno = 0;
	CHECK(stat("/tmp/zmnt/ren/g", &st) == -1 && errno == ENOENT, "kept: g");
	CHECK(stat("/tmp/zmnt/ren/a", &a) == 0 && a.st_nlink == 3 &&
	    stat("/tmp/zmnt/ren/a/full/..", &st) == 0 && st.st_ino == a.st_ino, "kept: full");
	CHECK(stat("/tmp/zmnt/ren/b", &st) == 0 && st.st_nlink == 2, "kept: b");
}

/*
 * Attributes changed (docs/storage/zfs.md §8.4): mode, owner and times; a size cut then grown
 * again under a mapping, whose cut part reads as zeros; a truncate by path and a mode
 * change refused to another user; flags, the same ones again still a change; an immutable
 * file's other attributes refused.
 */
static void
zfs_attrs(void)
{
	static unsigned char pat[10000];
	struct timeval tv[2];
	struct stat st, st0;
	unsigned char *map;
	size_t i;
	int fd, status;
	pid_t pid;

	for (i = 0; i < sizeof(pat); i++)
		pat[i] = (unsigned char)(i * 13 + 1);
	CHECK(mkdir("/tmp/zmnt/attr", 0755) == 0, "%s", strerror(errno));
	fd = open("/tmp/zmnt/attr/f", O_CREAT | O_EXCL | O_RDWR, 0644);
	CHECK(fd >= 0 && write(fd, pat, sizeof(pat)) == (ssize_t)sizeof(pat), "%s",
	    strerror(errno));
	CHECK(fstat(fd, &st0) == 0, "%s", strerror(errno));
	usleep(2000);
	CHECK(chmod("/tmp/zmnt/attr/f", 0640) == 0 && stat("/tmp/zmnt/attr/f", &st) == 0 &&
	    (st.st_mode & 07777) == 0640, "mode %o", st.st_mode);
	CHECK(timespeccmp(&st.st_ctim, &st0.st_ctim, >), "ctime after chmod");
	CHECK(chown("/tmp/zmnt/attr/f", 1234, 5678) == 0 && stat("/tmp/zmnt/attr/f", &st) == 0 &&
	    st.st_uid == 1234 && st.st_gid == 5678, "owner %u:%u", st.st_uid, st.st_gid);

	/* Cut to 5000 with its pages resident, then grown back: the cut part is zeros. */
	map = mmap(NULL, 3 * 4096, PROT_READ, MAP_SHARED, fd, 0);
	CHECK(map != MAP_FAILED, "%s", strerror(errno));
	CHECK(map[5000] == pat[5000] && map[9000] == pat[9000], "the mapping before");
	CHECK(ftruncate(fd, 5000) == 0 && fstat(fd, &st) == 0 && st.st_size == 5000, "cut: %s",
	    strerror(errno));
	CHECK(ftruncate(fd, 10000) == 0, "%s", strerror(errno));
	for (i = 5000; i < 10000; i++)
		CHECK(map[i] == 0, "mapped byte %zu after cut and growth: %#x", i, map[i]);
	CHECK(memcmp(map, pat, 5000) == 0, "the kept part, mapped");
	{
		static unsigned char back[10000];
		CHECK(pread(fd, back, sizeof(back), 0) == (ssize_t)sizeof(back) &&
		    memcmp(back, pat, 5000) == 0, "the kept part, read");
		for (i = 5000; i < sizeof(back); i++)
			CHECK(back[i] == 0, "read byte %zu after cut and growth: %#x", i, back[i]);
	}
	CHECK(munmap(map, 3 * 4096) == 0, "%s", strerror(errno));
	close(fd);
	/* After the cut, which sets the modification time. */
	tv[0].tv_sec = 1000000;
	tv[0].tv_usec = 5;
	tv[1].tv_sec = 2000000;
	tv[1].tv_usec = 7;
	CHECK(utimes("/tmp/zmnt/attr/f", tv) == 0 && stat("/tmp/zmnt/attr/f", &st) == 0 &&
	    st.st_atim.tv_sec == 1000000 && st.st_mtim.tv_sec == 2000000 &&
	    st.st_mtim.tv_nsec == 7000, "times %jd %jd", (intmax_t)st.st_atim.tv_sec,
	    (intmax_t)st.st_mtim.tv_sec);

	/* Another user: no write permission (0640, not the group), not the owner. */
	pid = fork();
	CHECK(pid >= 0, "%s", strerror(errno));
	if (pid == 0) {
		if (setgid(4321) != 0 || setuid(4321) != 0)
			_exit(2);
		errno = 0;
		if (truncate("/tmp/zmnt/attr/f", 0) != -1 || errno != EACCES)
			_exit(3);
		errno = 0;
		if (chmod("/tmp/zmnt/attr/f", 0666) != -1 || errno != EPERM)
			_exit(4);
		errno = 0;
		if (chown("/tmp/zmnt/attr/f", 4321, -1) != -1 || errno != EPERM)
			_exit(5);
		_exit(0);
	}
	CHECK(waitpid(pid, &status, 0) == pid && WIFEXITED(status) && WEXITSTATUS(status) == 0,
	    "another user's changes: %#x", status);
	CHECK(stat("/tmp/zmnt/attr/f", &st) == 0 && st.st_size == 10000 &&
	    (st.st_mode & 07777) == 0640, "unchanged by another user");

	CHECK(chflags("/tmp/zmnt/attr/f", UF_NODUMP) == 0 && stat("/tmp/zmnt/attr/f", &st0) == 0 &&
	    st0.st_flags == UF_NODUMP, "flags %#x", st0.st_flags);
	usleep(2000);
	CHECK(chflags("/tmp/zmnt/attr/f", UF_NODUMP) == 0 && stat("/tmp/zmnt/attr/f", &st) == 0 &&
	    timespeccmp(&st.st_ctim, &st0.st_ctim, >), "ctime after the same flags");
	errno = 0;
	CHECK(chflags("/tmp/zmnt/attr/f", UF_NODUMP | UF_OPAQUE) == -1 && errno == EOPNOTSUPP,
	    "a flag ZFS does not keep: %s", strerror(errno));
	CHECK(chflags("/tmp/zmnt/attr/f", UF_NODUMP | SF_IMMUTABLE) == 0, "%s", strerror(errno));
	errno = 0;
	CHECK(chmod("/tmp/zmnt/attr/f", 0600) == -1 && errno == EPERM, "immutable chmod: %s",
	    strerror(errno));
	errno = 0;
	CHECK(truncate("/tmp/zmnt/attr/f", 0) == -1 && errno == EPERM, "immutable truncate: %s",
	    strerror(errno));
	/*
	 * Archive comes back: any change of the change time sets it (zfs_tstamp_update_setup),
	 * and this request leaves it as the file has it.
	 */
	CHECK(chflags("/tmp/zmnt/attr/f", UF_NODUMP) == 0 && stat("/tmp/zmnt/attr/f", &st) == 0 &&
	    st.st_flags == (UF_NODUMP | UF_ARCHIVE), "flags at the end %#x", st.st_flags);
}

/* What zfs_attrs changed, as it left it, in the pool imported again. */
static void
zfs_attrs_kept(void)
{
	static unsigned char back[10000];
	struct stat st;
	size_t i;
	int fd;

	CHECK(stat("/tmp/zmnt/attr/f", &st) == 0, "%s", strerror(errno));
	CHECK((st.st_mode & 07777) == 0640 && st.st_uid == 1234 && st.st_gid == 5678 &&
	    st.st_size == 10000 && st.st_mtim.tv_sec == 2000000 &&
	    st.st_flags == (UF_NODUMP | UF_ARCHIVE),
	    "kept: mode %o owner %u:%u size %jd mtime %jd flags %#x", st.st_mode, st.st_uid,
	    st.st_gid, (intmax_t)st.st_size, (intmax_t)st.st_mtim.tv_sec, st.st_flags);
	fd = open("/tmp/zmnt/attr/f", O_RDONLY);
	CHECK(fd >= 0 && read(fd, back, sizeof(back)) == (ssize_t)sizeof(back), "%s",
	    strerror(errno));
	for (i = 0; i < sizeof(back); i++)
		CHECK(back[i] == (i < 5000 ? (unsigned char)(i * 13 + 1) : 0),
		    "kept: byte %zu %#x", i, back[i]);
	close(fd);
}

static void
zfs_writes(void)
{
	static unsigned char buf[300000], back[300000];
	struct stat st0, st;
	struct statfs sf;
	unsigned char *map;
	off_t size0;
	size_t i;
	int fd, fd2;

	for (i = 0; i < sizeof(buf); i++)
		buf[i] = (unsigned char)(i * 7 + 3);
	ZPOOL("import", "-fN", "-ocachefile=none", "abz2pop", NULL, NULL);
	(void)mkdir("/tmp/zmnt", 0755);
	CHECK(shell("/rescue/mount -t zfs abz2pop /tmp/zmnt") == 0, "read-write mount");
	CHECK(statfs("/tmp/zmnt", &sf) == 0 && (sf.f_flags & MNT_RDONLY) == 0,
	    "flags %#jx", (uintmax_t)sf.f_flags);

	fd = open("/tmp/zmnt/random", O_RDWR);
	CHECK(fd >= 0, "%s", strerror(errno));
	CHECK(fstat(fd, &st0) == 0, "%s", strerror(errno));
	size0 = st0.st_size;
	map = mmap(NULL, (size_t)size0, PROT_READ, MAP_SHARED, fd, 0);
	CHECK(map != MAP_FAILED, "%s", strerror(errno));
	/* Resident before the write: two pages of the range it covers. */
	(void)*(volatile unsigned char *)(map + 130000);
	(void)*(volatile unsigned char *)(map + 131072 + 3000);
	CHECK(pwrite(fd, buf, 5000, 130000) == 5000, "%s", strerror(errno));
	CHECK(memcmp(map + 130000, buf, 5000) == 0, "the mapping after the write");
	CHECK(pread(fd, back, 5000, 130000) == 5000 && memcmp(back, buf, 5000) == 0,
	    "read after write");
	CHECK(pwrite(fd, buf, sizeof(buf), size0 - 1000) == (ssize_t)sizeof(buf), "%s",
	    strerror(errno));
	CHECK(fstat(fd, &st) == 0 && st.st_size == size0 - 1000 + (off_t)sizeof(buf),
	    "size %jd", (intmax_t)st.st_size);
	CHECK(st.st_mtim.tv_sec > st0.st_mtim.tv_sec ||
	    (st.st_mtim.tv_sec == st0.st_mtim.tv_sec &&
	    st.st_mtim.tv_nsec > st0.st_mtim.tv_nsec), "mtime");
	CHECK(st.st_mtim.tv_nsec % 1000 == 0, "a stamp to the microsecond: %ld",
	    st.st_mtim.tv_nsec);
	CHECK(pread(fd, back, sizeof(back), size0 - 1000) == (ssize_t)sizeof(back) &&
	    memcmp(back, buf, sizeof(buf)) == 0, "read past the old end");
	fd2 = open("/tmp/zmnt/random", O_WRONLY | O_APPEND);
	CHECK(fd2 >= 0 && write(fd2, "tail", 4) == 4, "%s", strerror(errno));
	close(fd2);
	CHECK(fstat(fd, &st) == 0 &&
	    st.st_size == size0 - 1000 + (off_t)sizeof(buf) + 4, "appended");
	/*
	 * RLIMIT_FSIZE: ZFS refuses a write that would cross it whole, EFBIG with SIGXFSZ
	 * (vn_rlimit_fsize, which zfs_write calls without vn_rlimit_fsizex's adjustment; derived
	 * from FreeBSD's source, not captured), where UFS writes what fits below it.
	 */
	{
		pid_t pid = fork();
		CHECK(pid >= 0, "%s", strerror(errno));
		if (pid == 0) {
			struct rlimit rl;
			struct stat s1;

			signal(SIGXFSZ, SIG_IGN);
			rl.rlim_cur = (rlim_t)st.st_size + 10;
			rl.rlim_max = RLIM_INFINITY;
			if (setrlimit(RLIMIT_FSIZE, &rl) != 0)
				_exit(2);
			errno = 0;
			if (pwrite(fd, buf, 100, st.st_size) != -1 || errno != EFBIG)
				_exit(3);
			if (fstat(fd, &s1) != 0 || s1.st_size != st.st_size)
				_exit(4);
			if (pwrite(fd, buf, 10, st.st_size) != 10)
				_exit(5);
			_exit(0);
		}
		int status;
		CHECK(waitpid(pid, &status, 0) == pid && WIFEXITED(status) &&
		    WEXITSTATUS(status) == 0, "the size limit: %#x", status);
	}
	CHECK(fsync(fd) == 0, "%s", strerror(errno));
	CHECK(munmap(map, (size_t)size0) == 0, "%s", strerror(errno));
	close(fd);
	fd = open("/tmp/zmnt/text", O_WRONLY | O_SYNC);
	CHECK(fd >= 0 && pwrite(fd, buf, 100, 10) == 100, "%s", strerror(errno));
	close(fd);
	fd = open("/tmp/zmnt/dir/inherited", O_RDWR);
	CHECK(fd >= 0 && write(fd, buf, 20000) == 20000, "%s", strerror(errno));
	CHECK(fstat(fd, &st) == 0 && st.st_size == 20000, "grown: %jd",
	    (intmax_t)st.st_size);
	close(fd);
	zfs_made();
	CHECK(unmount("/tmp/zmnt", 0) == 0, "%s", strerror(errno));
	ZPOOL("export", "abz2pop", NULL, NULL, NULL, NULL);

	ZPOOL("import", "-fN", "-ocachefile=none", "-oreadonly=on", "abz2pop", NULL);
	CHECK(shell("/rescue/mount -t zfs -o ro abz2pop /tmp/zmnt") == 0, "again");
	fd = open("/tmp/zmnt/random", O_RDONLY);
	CHECK(fd >= 0, "%s", strerror(errno));
	CHECK(pread(fd, back, 5000, 130000) == 5000 && memcmp(back, buf, 5000) == 0,
	    "kept: the first write");
	CHECK(pread(fd, back, sizeof(back), size0 - 1000) == (ssize_t)sizeof(back) &&
	    memcmp(back, buf, sizeof(buf)) == 0, "kept: the extension");
	CHECK(pread(fd, back, 4, size0 - 1000 + (off_t)sizeof(buf)) == 4 &&
	    memcmp(back, "tail", 4) == 0, "kept: the append");
	close(fd);
	fd = open("/tmp/zmnt/text", O_RDONLY);
	CHECK(fd >= 0 && pread(fd, back, 100, 10) == 100 && memcmp(back, buf, 100) == 0,
	    "kept: the synchronous write");
	close(fd);
	fd = open("/tmp/zmnt/dir/inherited", O_RDONLY);
	CHECK(fd >= 0 && read(fd, back, 30000) == 20000 && memcmp(back, buf, 20000) == 0,
	    "kept: the grown file");
	close(fd);
	zfs_made_kept();
	printf("kld: FreeBSD's pool takes new names and keeps them\n");
	CHECK(unmount("/tmp/zmnt", 0) == 0, "%s", strerror(errno));
	ZPOOL("export", "abz2pop", NULL, NULL, NULL, NULL);

	ZPOOL("import", "-fN", "-ocachefile=none", "abz2pop", NULL, NULL);
	CHECK(shell("/rescue/mount -t zfs abz2pop /tmp/zmnt") == 0, "read-write again");
	zfs_removed();
	zfs_renamed();
	zfs_attrs();
	CHECK(unmount("/tmp/zmnt", 0) == 0, "%s", strerror(errno));
	ZPOOL("export", "abz2pop", NULL, NULL, NULL, NULL);
	ZPOOL("import", "-fN", "-ocachefile=none", "-oreadonly=on", "abz2pop", NULL);
	CHECK(shell("/rescue/mount -t zfs -o ro abz2pop /tmp/zmnt") == 0, "read-only again");
	zfs_removed_kept();
	printf("kld: FreeBSD's pool lets names go and frees what they named\n");
	zfs_renamed_kept();
	printf("kld: FreeBSD's pool moves names and keeps them moved\n");
	zfs_attrs_kept();
	printf("kld: FreeBSD's pool changes attributes and keeps them changed\n");
	CHECK(unmount("/tmp/zmnt", 0) == 0, "%s", strerror(errno));
	ZPOOL("export", "abz2pop", NULL, NULL, NULL, NULL);
	printf("kld: FreeBSD's pool takes writes and keeps them\n");
}

/*
 * FreeBSD's `ls -loR` of abz2zil after its replay (tests/corpus/zfs/z2/abz2zil-listing.txt),
 * as listing_mask leaves it, owners by number.
 */
static const char zil_listing[] =
    "drwxr-xr-x 2 0 0 uarch 3 base\n"
    "drwxr-xr-x 3 0 0 uarch 6 made\n"
    "-rw-r--r-- 1 0 0 uarch 1048576 random\n"
    "-rw-r--r-- 2 0 0 uarch 100000 written\n"
    "\n"
    "./base:\n"
    "-rw-r--r-- 1 0 0 uarch 7 renamed\n"
    "\n"
    "./made:\n"
    "drwxr-xr-x 2 0 0 uarch 2 deeper\n"
    "-rw-------+ 1 65534 0 uarch 0 file\n"
    "-rw-r--r-- 2 0 0 uarch 100000 hard\n"
    "lrwxr-xr-x 1 0 0 uarch 10 sym -> ../written\n"
    "\n"
    "./made/deeper:\n"
    "";

/*
 * `ls -l`'s times taken out of a masked listing: a replayed write, truncation or change of
 * a directory takes the replay's time, on FreeBSD too (its capture replayed in the minute
 * it was made), so only the times a record carries are checked, by stat.
 */
static void
listing_untimed(char *text)
{
	static const char *const months[] = { "Jan ", "Feb ", "Mar ", "Apr ", "May ",
	    "Jun ", "Jul ", "Aug ", "Sep ", "Oct ", "Nov ", "Dec " };
	char *p, *end;
	size_t m;

	for (p = text; *p != '\0'; p++) {
		if (p == text || p[-1] != ' ')
			continue;
		for (m = 0; m < nitems(months); m++)
			if (strncmp(p, months[m], 4) == 0)
				break;
		if (m == nitems(months))
			continue;
		/* "Mon DD HH:MM " or "Mon DD  YYYY ": three fields. */
		end = p;
		for (int f = 0; f < 3 && end != NULL; f++) {
			end = strchr(end, ' ');
			if (end != NULL)
				end++;
		}
		if (end == NULL)
			continue;
		memmove(p, end, strlen(end) + 1);
	}
}

/*
 * Lists set and read on a writable mount (docs/storage/zfs.md §8.6): setfacl, then chmod 640 and
 * 755 under each aclmode, as on FreeBSD (tests/corpus/zfs/z2/acl/aclmode-*.txt; restricted
 * refuses), and what FreeBSD's ZFS refuses: a list of another type (EINVAL), a check of one
 * (EOPNOTSUPP), a delete (EINVAL). A list set is there after an export and a read-only import.
 */
static void
zfs_lists(void)
{
	static const char *const modes[] = { "discard", "groupmask", "passthrough",
	    "restricted" };
	static const char *const want[] = {
	    "# file: /tmp/zmnt/mode-discard\n"
	    "# owner: 0\n"
	    "# group: 0\n"
	    "            owner@:rw-p--aARWcCos:-------:allow\n"
	    "            group@:r-----a-R-c--s:-------:allow\n"
	    "         everyone@:------a-R-c--s:-------:allow\n",
	    "# file: /tmp/zmnt/mode-discard\n"
	    "# owner: 0\n"
	    "# group: 0\n"
	    "            owner@:rwxp--aARWcCos:-------:allow\n"
	    "            group@:r-x---a-R-c--s:-------:allow\n"
	    "         everyone@:r-x---a-R-c--s:-------:allow\n",
	    "# file: /tmp/zmnt/mode-groupmask\n"
	    "# owner: 0\n"
	    "# group: 0\n"
	    "           group:5:--x-----------:-------:deny\n"
	    "        user:65534:r-------------:-------:allow\n"
	    "            owner@:rw-p--aARWcCos:-------:allow\n"
	    "            group@:r-----a-R-c--s:-------:allow\n"
	    "         everyone@:------a-R-c--s:-------:allow\n",
	    "# file: /tmp/zmnt/mode-groupmask\n"
	    "# owner: 0\n"
	    "# group: 0\n"
	    "           group:5:--x-----------:-------:deny\n"
	    "        user:65534:r-------------:-------:allow\n"
	    "            owner@:rwxp--aARWcCos:-------:allow\n"
	    "            group@:r-x---a-R-c--s:-------:allow\n"
	    "         everyone@:r-x---a-R-c--s:-------:allow\n",
	    "# file: /tmp/zmnt/mode-passthrough\n"
	    "# owner: 0\n"
	    "# group: 0\n"
	    "           group:5:--x-----------:-------:deny\n"
	    "        user:65534:rw------------:-------:allow\n"
	    "            owner@:rw-p--aARWcCos:-------:allow\n"
	    "            group@:r-----a-R-c--s:-------:allow\n"
	    "         everyone@:------a-R-c--s:-------:allow\n",
	    "# file: /tmp/zmnt/mode-passthrough\n"
	    "# owner: 0\n"
	    "# group: 0\n"
	    "           group:5:--x-----------:-------:deny\n"
	    "        user:65534:rw------------:-------:allow\n"
	    "            owner@:rwxp--aARWcCos:-------:allow\n"
	    "            group@:r-x---a-R-c--s:-------:allow\n"
	    "         everyone@:r-x---a-R-c--s:-------:allow\n",
	    "# file: /tmp/zmnt/mode-restricted\n"
	    "# owner: 0\n"
	    "# group: 0\n"
	    "           group:5:--x-----------:-------:deny\n"
	    "        user:65534:rw------------:-------:allow\n"
	    "            owner@:rw-p--aARWcCos:-------:allow\n"
	    "            group@:r-----a-R-c--s:-------:allow\n"
	    "         everyone@:r-----a-R-c--s:-------:allow\n",
	    "# file: /tmp/zmnt/mode-restricted\n"
	    "# owner: 0\n"
	    "# group: 0\n"
	    "           group:5:--x-----------:-------:deny\n"
	    "        user:65534:rw------------:-------:allow\n"
	    "            owner@:rw-p--aARWcCos:-------:allow\n"
	    "            group@:r-----a-R-c--s:-------:allow\n"
	    "         everyone@:r-----a-R-c--s:-------:allow\n",
	};
	static char out[4096];
	char path[64], *getfacl[] = { __DECONST(char *, "/rescue/getfacl"),
	    __DECONST(char *, "-h"), path, NULL };
	char *setfacl[] = { __DECONST(char *, "/rescue/setfacl"), __DECONST(char *, "-a"),
	    __DECONST(char *, "0"), NULL, path, NULL };
	char prop[32];
	acl_t acl;
	size_t i;
	int fd, status, k;

	ZPOOL("import", "-fN", "-ocachefile=none", "abz2pop", NULL, NULL);
	CHECK(shell("/rescue/mount -t zfs abz2pop /tmp/zmnt") == 0, "read-write mount");
	for (i = 0; i < nitems(modes); i++) {
		snprintf(prop, sizeof(prop), "aclmode=%s", modes[i]);
		ZFS("set", prop, "abz2pop", NULL, NULL, NULL);
		snprintf(path, sizeof(path), "/tmp/zmnt/mode-%s", modes[i]);
		fd = open(path, O_CREAT | O_EXCL | O_WRONLY, 0644);
		CHECK(fd >= 0, "%s: %s", path, strerror(errno));
		if (fd >= 0)
			close(fd);
		setfacl[3] = __DECONST(char *, "u:65534:read_data/write_data::allow");
		status = run(setfacl, out, sizeof(out));
		CHECK(status == 0, "setfacl %s: %d %s", path, status, out);
		setfacl[3] = __DECONST(char *, "g:5:execute::deny");
		status = run(setfacl, out, sizeof(out));
		CHECK(status == 0, "setfacl %s: %d %s", path, status, out);
		for (k = 0; k < 2; k++) {
			errno = 0;
			if (strcmp(modes[i], "restricted") == 0)
				CHECK(chmod(path, k == 0 ? 0640 : 0755) == -1 &&
				    errno == EPERM, "chmod %s: %s", path, strerror(errno));
			else
				CHECK(chmod(path, k == 0 ? 0640 : 0755) == 0, "chmod %s: %s",
				    path, strerror(errno));
			status = run(getfacl, out, sizeof(out));
			CHECK(status == 0 && strcmp(out, want[2 * i + (size_t)k]) == 0,
			    "aclmode=%s, chmod %o, status %d:\n%s", modes[i],
			    k == 0 ? 0640 : 0755, status, out);
		}
	}
	ZFS("inherit", "aclmode", "abz2pop", NULL, NULL, NULL);
	snprintf(path, sizeof(path), "/tmp/zmnt/mode-passthrough");
	errno = 0;
	CHECK(acl_get_file(path, ACL_TYPE_ACCESS) == NULL && errno == EINVAL,
	    "a POSIX.1e list: %s", strerror(errno));
	acl = acl_get_file(path, ACL_TYPE_NFS4);
	CHECK(acl != NULL, "%s", strerror(errno));
	if (acl != NULL) {
		errno = 0;
		CHECK(acl_valid_file_np(path, ACL_TYPE_NFS4, acl) == -1 &&
		    errno == EOPNOTSUPP, "aclcheck: %s", strerror(errno));
		acl_free(acl);
	}
	errno = 0;
	CHECK(acl_delete_file_np(path, ACL_TYPE_NFS4) == -1 && errno == EINVAL,
	    "a delete: %s", strerror(errno));
	CHECK(unmount("/tmp/zmnt", 0) == 0, "%s", strerror(errno));
	ZPOOL("export", "abz2pop", NULL, NULL, NULL, NULL);
	ZPOOL("import", "-fN", "-ocachefile=none", "-oreadonly=on", "abz2pop", NULL);
	CHECK(shell("/rescue/mount -t zfs -o ro abz2pop /tmp/zmnt") == 0, "read-only mount");
	status = run(getfacl, out, sizeof(out));
	CHECK(status == 0 && strcmp(out, want[5]) == 0, "kept, status %d:\n%s", status,
	    out);
	/* zfs_zaccess refuses a list's change on a read-only mount; a delete is refused first. */
	acl = acl_get_file(path, ACL_TYPE_NFS4);
	CHECK(acl != NULL, "%s", strerror(errno));
	if (acl != NULL) {
		errno = 0;
		CHECK(acl_set_file(path, ACL_TYPE_NFS4, acl) == -1 && errno == EROFS,
		    "a read-only set: %s", strerror(errno));
		acl_free(acl);
	}
	errno = 0;
	CHECK(acl_delete_file_np(path, ACL_TYPE_NFS4) == -1 && errno == EINVAL,
	    "a read-only delete: %s", strerror(errno));
	CHECK(unmount("/tmp/zmnt", 0) == 0, "%s", strerror(errno));
	ZPOOL("export", "abz2pop", NULL, NULL, NULL, NULL);
	printf("kld: lists set on FreeBSD's pool read and chmod as there\n");
}

/*
 * The replay pool mounted after a writable import, read-only (FreeBSD replays then too,
 * its flag lifted meanwhile): the log's writes, names, truncations, owners and modes are
 * there as FreeBSD's replay left them (the times the records carry), and a second mount,
 * with the log spent, finds the same, the list the log set included (its getfacl). The
 * extended attribute the log also set is read with step 8's attributes.
 */
static void
zfs_replayed(void)
{
	static const char zil_getfacl[] =
	    "# file: ./made/file\n"
	    "# owner: 65534\n"
	    "# group: 0\n"
	    "        user:65534:r-------------:-------:allow\n"
	    "            owner@:rw-p--aARWcCos:-------:allow\n"
	    "            group@:------a-R-c--s:-------:allow\n"
	    "         everyone@:------a-R-c--s:-------:allow\n";
	char *getfacl[] = { __DECONST(char *, "/rescue/getfacl"), __DECONST(char *, "-h"),
	    __DECONST(char *, "./made/file"), NULL };
	static char out[4096];
	static const struct {
		const char *path, *sum;
	} sums[] = {
		{ "base/renamed", "9160d4be34c8695bd172a76c7c7966587ea5a4d991ad22c87b2b91af54aa9ebb" },
		{ "made/file", "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855" },
		{ "made/hard", "7e7970088224ef68c7df1dc5e46e55f25dcccc207ebfa62c0ba0fa5eb4d2d2cb" },
		{ "random", "8f7e9e97dd1f9b67cc9d9d264c63f6942480da33e5f0b82517b0131e667d644e" },
		{ "written", "7e7970088224ef68c7df1dc5e46e55f25dcccc207ebfa62c0ba0fa5eb4d2d2cb" },
	};
	char *mount[] = { __DECONST(char *, "/rescue/mount"),
	    __DECONST(char *, "-t"), __DECONST(char *, "zfs"),
	    __DECONST(char *, "-o"), __DECONST(char *, "ro"),
	    __DECONST(char *, "abz2zil"), __DECONST(char *, "/tmp/zmnt"), NULL };
	char *ls[] = { __DECONST(char *, "/rescue/ls"), __DECONST(char *, "-loR"),
	    __DECONST(char *, "."), NULL };
	static const char *const stamped[] = { "base/renamed", "made/deeper", "made/file",
	    "made/sym" };
	struct stat st;
	static unsigned char buf[65536];
	unsigned char digest[SHA256_DIGEST_LENGTH];
	char hex[2 * SHA256_DIGEST_LENGTH + 1], path[64];
	SHA256_CTX ctx;
	size_t i, j;
	ssize_t n;
	int fd, round, status;

	for (round = 0; round < 2; round++) {
		ZPOOL("import", "-fN", "-ocachefile=none", "abz2zil", NULL, NULL);
		status = run(mount, out, sizeof(out));
		CHECK(status == 0, "mount %d: %d %s", round, status, out);
		if (status != 0) {
			ZPOOL("export", "abz2zil", NULL, NULL, NULL, NULL);
			return;
		}
		CHECK(chdir("/tmp/zmnt") == 0, "%s", strerror(errno));
		CHECK(setenv("TZ", "CST6", 1) == 0, "%s", strerror(errno));
		status = run(ls, out, sizeof(out));
		CHECK(unsetenv("TZ") == 0, "%s", strerror(errno));
		CHECK(chdir("/") == 0, "%s", strerror(errno));
		listing_mask(out);
		listing_untimed(out);
		CHECK(status == 0 && strcmp(out, zil_listing) == 0,
		    "replayed ls -loR %d, status %d:\n%s", round, status, out);
		CHECK(chdir("/tmp/zmnt") == 0, "%s", strerror(errno));
		status = run(getfacl, out, sizeof(out));
		CHECK(chdir("/") == 0, "%s", strerror(errno));
		CHECK(status == 0 && strcmp(out, zil_getfacl) == 0,
		    "replayed getfacl %d, status %d:\n%s", round, status, out);
		{
			char v[16] = "";
			ssize_t got = extattr_get_file("/tmp/zmnt/made/file",
			    EXTATTR_NAMESPACE_USER, "replayed", v, sizeof(v) - 1);

			CHECK(got == 3 && strcmp(v, "yes") == 0, "replayed attribute %d: %zd %s",
			    round, got, got < 0 ? strerror(errno) : v);
		}
		/*
		 * The times the records carry: the creates' (their record's), and what the
		 * log did not touch; FreeBSD's listing shows them in the minute 15:20 of
		 * 2026-12-14, US Central.
		 */
		for (i = 0; i < nitems(stamped); i++) {
			snprintf(path, sizeof(path), "/tmp/zmnt/%s", stamped[i]);
			CHECK(lstat(path, &st) == 0 && st.st_mtim.tv_sec >= 1797283200 &&
			    st.st_mtim.tv_sec < 1797283260, "%s: mtime %jd", path,
			    (intmax_t)st.st_mtim.tv_sec);
		}
		for (i = 0; i < nitems(sums); i++) {
			snprintf(path, sizeof(path), "/tmp/zmnt/%s", sums[i].path);
			fd = open(path, O_RDONLY);
			CHECK(fd >= 0, "%s: %s", path, strerror(errno));
			SHA256_Init(&ctx);
			while (fd >= 0 && (n = read(fd, buf, sizeof(buf))) > 0)
				SHA256_Update(&ctx, buf, (size_t)n);
			if (fd >= 0)
				close(fd);
			SHA256_Final(digest, &ctx);
			for (j = 0; j < sizeof(digest); j++)
				snprintf(hex + 2 * j, 3, "%02x", digest[j]);
			CHECK(strcmp(hex, sums[i].sum) == 0, "replayed %s: sum %s, not %s",
			    path, hex, sums[i].sum);
		}
		CHECK(unmount("/tmp/zmnt", 0) == 0, "%s", strerror(errno));
		ZPOOL("export", "abz2zil", NULL, NULL, NULL, NULL);
	}
	printf("kld: FreeBSD's pool replays its intent log as there\n");
}

/*
 * Extended attributes set, replaced, listed and removed on FreeBSD's pool, in its root's
 * system attributes (xattr=sa, where a value past 32 KiB goes to the attribute directory
 * and a later small one comes back, removing the other copy) and in attribute directories
 * (its xdir dataset); refused names, a fifo's refusal, a file with an attribute directory
 * removed; kept across an export, and refused on a read-only import.
 */
static void
zfs_xattrs(void)
{
	static const char *const dirs[] = { "/tmp/zmnt", "/tmp/zmnt/xdir" };
	static char big[40000], buf[40001];
	static const char *const bad[] = { "a/b", "user.x", "freebsd:x", "system.x",
	    "security.x", "trusted.x" };
	char path[64], list[64];
	ssize_t r;
	size_t d, i;
	int fd;

	memset(big, 'x', sizeof(big));
	ZPOOL("import", "-fN", "-ocachefile=none", "abz2pop", NULL, NULL);
	CHECK(shell("/rescue/mount -t zfs abz2pop /tmp/zmnt && "
	    "/rescue/mount -t zfs abz2pop/xdir /tmp/zmnt/xdir") == 0, "read-write mounts");
	for (d = 0; d < nitems(dirs); d++) {
		snprintf(path, sizeof(path), "%s/xa-file", dirs[d]);
		fd = open(path, O_CREAT | O_EXCL | O_WRONLY, 0644);
		CHECK(fd >= 0, "%s: %s", path, strerror(errno));
		if (fd >= 0)
			close(fd);
		r = extattr_set_file(path, EXTATTR_NAMESPACE_USER, "k", "v1", 2);
		CHECK(r == 2, "%s: set: %zd %s", path, r, strerror(errno));
		memset(buf, 0, sizeof(buf));
		r = extattr_get_file(path, EXTATTR_NAMESPACE_USER, "k", buf, sizeof(buf));
		CHECK(r == 2 && strcmp(buf, "v1") == 0, "%s: get: %zd %s", path, r, buf);
		r = extattr_set_file(path, EXTATTR_NAMESPACE_USER, "k", big, sizeof(big));
		CHECK(r == (ssize_t)sizeof(big), "%s: a large set: %zd %s", path, r,
		    strerror(errno));
		r = extattr_get_file(path, EXTATTR_NAMESPACE_USER, "k", NULL, 0);
		CHECK(r == (ssize_t)sizeof(big), "%s: a large size: %zd %s", path, r,
		    strerror(errno));
		r = extattr_get_file(path, EXTATTR_NAMESPACE_USER, "k", buf, sizeof(buf));
		CHECK(r == (ssize_t)sizeof(big) && memcmp(buf, big, sizeof(big)) == 0,
		    "%s: a large get: %zd", path, r);
		r = extattr_set_file(path, EXTATTR_NAMESPACE_USER, "k", "v2", 2);
		CHECK(r == 2, "%s: set again: %zd %s", path, r, strerror(errno));
		memset(buf, 0, sizeof(buf));
		r = extattr_get_file(path, EXTATTR_NAMESPACE_USER, "k", buf, sizeof(buf));
		CHECK(r == 2 && strcmp(buf, "v2") == 0, "%s: get again: %zd %s", path, r, buf);
		r = extattr_list_file(path, EXTATTR_NAMESPACE_USER, list, sizeof(list));
		CHECK(r == 2 && memcmp(list, "\001k", 2) == 0, "%s: one copy: %zd", path, r);
		r = extattr_set_file(path, EXTATTR_NAMESPACE_SYSTEM, "s", "sys", 3);
		CHECK(r == 3, "%s: a system set: %zd %s", path, r, strerror(errno));
		r = extattr_list_file(path, EXTATTR_NAMESPACE_SYSTEM, list, sizeof(list));
		CHECK(r == 2 && memcmp(list, "\001s", 2) == 0, "%s: system list: %zd", path, r);
		for (i = 0; i < nitems(bad); i++) {
			errno = 0;
			r = extattr_set_file(path, EXTATTR_NAMESPACE_USER, bad[i], "v", 1);
			CHECK(r == -1 && errno == EINVAL, "%s: name %s: %zd %s", path, bad[i], r,
			    strerror(errno));
		}
		CHECK(extattr_delete_file(path, EXTATTR_NAMESPACE_USER, "k") == 0,
		    "%s: delete: %s", path, strerror(errno));
		errno = 0;
		r = extattr_get_file(path, EXTATTR_NAMESPACE_USER, "k", buf, sizeof(buf));
		CHECK(r == -1 && errno == ENOATTR, "%s: deleted: %zd %s", path, r,
		    strerror(errno));
		errno = 0;
		CHECK(extattr_delete_file(path, EXTATTR_NAMESPACE_USER, "k") == -1 &&
		    errno == ENOATTR, "%s: deleted twice: %s", path, strerror(errno));
		r = extattr_list_file(path, EXTATTR_NAMESPACE_USER, list, sizeof(list));
		CHECK(r == 0, "%s: none left: %zd %s", path, r, strerror(errno));
		r = extattr_set_file(path, EXTATTR_NAMESPACE_USER, "kept", "yes", 3);
		CHECK(r == 3, "%s: kept: %zd %s", path, r, strerror(errno));
		if (d == 1) {
			/*
			 * In an attribute directory, `.` is the directory (EISDIR, as FreeBSD's
			 * open of it) and `..` the file itself, whose data a set replaces; a
			 * delete of either is refused (from FreeBSD's source, not captured).
			 */
			errno = 0;
			r = extattr_set_file(path, EXTATTR_NAMESPACE_USER, ".", "v", 1);
			CHECK(r == -1 && errno == EISDIR, "%s: set .: %zd %s", path, r,
			    strerror(errno));
			errno = 0;
			r = extattr_get_file(path, EXTATTR_NAMESPACE_USER, ".", buf, sizeof(buf));
			CHECK(r == -1 && errno == EISDIR, "%s: get .: %zd %s", path, r,
			    strerror(errno));
			errno = 0;
			CHECK(shell("echo -n the file itself >/tmp/zmnt/xdir/xa-file") == 0,
			    "write");
			memset(buf, 0, sizeof(buf));
			r = extattr_get_file(path, EXTATTR_NAMESPACE_USER, "..", buf, sizeof(buf));
			CHECK(r == 15 && strcmp(buf, "the file itself") == 0, "%s: get ..: %zd %s",
			    path, r, buf);
			r = extattr_set_file(path, EXTATTR_NAMESPACE_USER, "..", "value", 5);
			CHECK(r == 5, "%s: set ..: %zd %s", path, r, strerror(errno));
			memset(buf, 0, sizeof(buf));
			fd = open(path, O_RDONLY);
			CHECK(fd >= 0 && read(fd, buf, sizeof(buf)) == 5 &&
			    strcmp(buf, "value") == 0, "%s: after a set of ..: %s", path, buf);
			close(fd);
			errno = 0;
			CHECK(extattr_delete_file(path, EXTATTR_NAMESPACE_USER, "..") == -1 &&
			    errno == EINVAL, "%s: delete ..: %s", path, strerror(errno));
			errno = 0;
			CHECK(extattr_delete_file(path, EXTATTR_NAMESPACE_USER, ".") == -1 &&
			    errno == EINVAL, "%s: delete .: %s", path, strerror(errno));
		}
		/* A file with an attribute directory, removed; and a fifo, which has none. */
		snprintf(path, sizeof(path), "%s/xa-gone", dirs[d]);
		fd = open(path, O_CREAT | O_EXCL | O_WRONLY, 0644);
		CHECK(fd >= 0, "%s: %s", path, strerror(errno));
		if (fd >= 0)
			close(fd);
		r = extattr_set_file(path, EXTATTR_NAMESPACE_USER, "k", big, sizeof(big));
		CHECK(r == (ssize_t)sizeof(big), "%s: set: %zd %s", path, r, strerror(errno));
		CHECK(unlink(path) == 0, "%s: %s", path, strerror(errno));
		snprintf(path, sizeof(path), "%s/xa-fifo", dirs[d]);
		CHECK(mkfifo(path, 0644) == 0, "%s: %s", path, strerror(errno));
		errno = 0;
		r = extattr_set_file(path, EXTATTR_NAMESPACE_USER, "k", "v", 1);
		CHECK(r == -1 && errno == EOPNOTSUPP, "%s: %zd %s", path, r, strerror(errno));
		CHECK(unlink(path) == 0, "%s: %s", path, strerror(errno));
	}
	CHECK(shell("/rescue/umount /tmp/zmnt/xdir && /rescue/umount /tmp/zmnt") == 0,
	    "unmounts");
	ZPOOL("export", "abz2pop", NULL, NULL, NULL, NULL);
	ZPOOL("import", "-fN", "-ocachefile=none", "-oreadonly=on", "abz2pop", NULL);
	CHECK(shell("/rescue/mount -t zfs -o ro abz2pop /tmp/zmnt && "
	    "/rescue/mount -t zfs -o ro abz2pop/xdir /tmp/zmnt/xdir") == 0,
	    "read-only mounts");
	for (d = 0; d < nitems(dirs); d++) {
		snprintf(path, sizeof(path), "%s/xa-file", dirs[d]);
		memset(buf, 0, sizeof(buf));
		r = extattr_get_file(path, EXTATTR_NAMESPACE_USER, "kept", buf, sizeof(buf));
		CHECK(r == 3 && strcmp(buf, "yes") == 0, "%s: kept: %zd %s", path, r, buf);
		memset(buf, 0, sizeof(buf));
		r = extattr_get_file(path, EXTATTR_NAMESPACE_SYSTEM, "s", buf, sizeof(buf));
		CHECK(r == 3 && strcmp(buf, "sys") == 0, "%s: system kept: %zd %s", path, r,
		    buf);
		errno = 0;
		r = extattr_set_file(path, EXTATTR_NAMESPACE_USER, "kept", "no", 2);
		CHECK(r == -1 && errno == EROFS, "%s: read-only set: %zd %s", path, r,
		    strerror(errno));
		errno = 0;
		CHECK(extattr_delete_file(path, EXTATTR_NAMESPACE_USER, "kept") == -1 &&
		    errno == EROFS, "%s: read-only delete: %s", path, strerror(errno));
		/* The system namespace checks no access: the pool refuses (FreeBSD asserts). */
		errno = 0;
		r = extattr_set_file(path, EXTATTR_NAMESPACE_SYSTEM, "s", "new", 3);
		CHECK(r == -1 && errno == EROFS, "%s: read-only system set: %zd %s", path, r,
		    strerror(errno));
		errno = 0;
		CHECK(extattr_delete_file(path, EXTATTR_NAMESPACE_SYSTEM, "s") == -1 &&
		    errno == EROFS, "%s: read-only system delete: %s", path, strerror(errno));
	}
	CHECK(shell("/rescue/umount /tmp/zmnt/xdir && /rescue/umount /tmp/zmnt") == 0,
	    "unmounts");
	ZPOOL("export", "abz2pop", NULL, NULL, NULL, NULL);
	printf("kld: extended attributes set on FreeBSD's pool read as there\n");
}

/*
 * What a shared mapping writes reaches the pool (zfs_putpages): one file written through its
 * mapping and msync(2)ed, one left to the unmount's write-back; both read back after an
 * export and an import, with the file's tail past the last whole page kept as written.
 */
static void
zfs_mapped(void)
{
	static const char *const names[] = { "/tmp/zmnt/mapped-synced", "/tmp/zmnt/mapped-left" };
	const size_t size = 3 * 4096 + 100;
	unsigned char *m, buf[3 * 4096 + 100];
	size_t i, k;
	int fd;

	ZPOOL("import", "-fN", "-ocachefile=none", "abz2pop", NULL, NULL);
	CHECK(shell("/rescue/mount -t zfs abz2pop /tmp/zmnt") == 0, "read-write mount");
	for (k = 0; k < nitems(names); k++) {
		fd = open(names[k], O_CREAT | O_EXCL | O_RDWR, 0644);
		CHECK(fd >= 0, "%s: %s", names[k], strerror(errno));
		if (fd < 0)
			continue;
		CHECK(ftruncate(fd, (off_t)size) == 0, "%s", strerror(errno));
		m = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
		CHECK(m != MAP_FAILED, "%s: mmap: %s", names[k], strerror(errno));
		if (m != MAP_FAILED) {
			for (i = 0; i < size; i++)
				m[i] = (unsigned char)(i * 7 + k);
			if (k == 0)
				CHECK(msync(m, size, MS_SYNC) == 0, "msync: %s", strerror(errno));
			CHECK(munmap(m, size) == 0, "%s", strerror(errno));
		}
		CHECK(pread(fd, buf, sizeof(buf), 0) == (ssize_t)size, "%s: read: %s", names[k],
		    strerror(errno));
		for (i = 0; i < size && buf[i] == (unsigned char)(i * 7 + k); i++)
			;
		CHECK(i == size, "%s: read differs at %zu", names[k], i);
		close(fd);
	}
	CHECK(shell("/rescue/umount /tmp/zmnt") == 0, "unmount");
	ZPOOL("export", "abz2pop", NULL, NULL, NULL, NULL);
	ZPOOL("import", "-fN", "-ocachefile=none", "-oreadonly=on", "abz2pop", NULL);
	CHECK(shell("/rescue/mount -t zfs -o ro abz2pop /tmp/zmnt") == 0, "read-only mount");
	for (k = 0; k < nitems(names); k++) {
		fd = open(names[k], O_RDONLY);
		CHECK(fd >= 0, "%s: %s", names[k], strerror(errno));
		if (fd < 0)
			continue;
		memset(buf, 0, sizeof(buf));
		CHECK(pread(fd, buf, sizeof(buf), 0) == (ssize_t)size, "%s: read: %s", names[k],
		    strerror(errno));
		for (i = 0; i < size && buf[i] == (unsigned char)(i * 7 + k); i++)
			;
		CHECK(i == size, "%s: kept differs at %zu", names[k], i);
		close(fd);
	}
	CHECK(shell("/rescue/umount /tmp/zmnt") == 0, "unmount");
	ZPOOL("export", "abz2pop", NULL, NULL, NULL, NULL);
	printf("kld: what a mapping writes reaches the pool\n");
}

/* What clone_fill put at `i`: no two records alike. */
static unsigned char
clone_byte(size_t i)
{
	return ((unsigned char)(i * 31 + (i >> 9) * 7 + (i >> 17)));
}

/* Whether `path` is `size` bytes of clone_byte, but for `edit` at `at` (none if size). */
static void
clone_check(const char *path, size_t size, size_t at, unsigned char edit)
{
	static unsigned char buf[65536];
	struct stat st;
	size_t off = 0, i;
	ssize_t n;
	int fd;

	fd = open(path, O_RDONLY);
	CHECK(fd >= 0, "%s: %s", path, strerror(errno));
	if (fd < 0)
		return;
	CHECK(fstat(fd, &st) == 0 && st.st_size == (off_t)size, "%s: size %jd, not %zu", path,
	    (intmax_t)st.st_size, size);
	while ((n = read(fd, buf, sizeof(buf))) > 0) {
		for (i = 0; i < (size_t)n; i++)
			if (buf[i] != (off + i == at ? edit : clone_byte(off + i)))
				break;
		CHECK(i == (size_t)n, "%s: differs at %zu", path, off + i);
		if (i != (size_t)n)
			break;
		off += (size_t)n;
	}
	CHECK(n >= 0, "%s: %s", path, strerror(errno));
	close(fd);
}

/* `len` bytes of `in` from `inoff` to `out` at `outoff`, in as many calls as it takes. */
static int
clone_to(int in, off_t inoff, int out, off_t outoff, size_t len, unsigned flags)
{
	ssize_t n;

	while (len > 0) {
		n = copy_file_range(in, &inoff, out, &outoff, len, flags);
		if (n <= 0)
			return (n == 0 ? EIO : errno);
		len -= (size_t)n;
	}
	return (0);
}

/*
 * Block cloning (zfs_clone_range): a file of three records and a tail cloned in its dataset
 * and to another, with a byte a mapping stored and nobody pushed; onto a file that is mapped;
 * refused where blocks cannot be shared, which the plain copy then does; the copies their own
 * afterwards, and kept across an export and an import.
 */
static void
zfs_cloned(void)
{
	static unsigned char buf[65536];
	const size_t rec = 131072, size = 3 * rec + 100;
	const char *src = "/tmp/zmnt/cl-src", *dst = "/tmp/zmnt/cl-dst";
	const char *far = "/tmp/zmnt/xdir/cl-far", *old = "/tmp/zmnt/cl-old";
	const char *part = "/tmp/zmnt/cl-part";
	unsigned char *m, c;
	size_t i, n, off;
	int in, out;

	ZPOOL("import", "-fN", "-ocachefile=none", "abz2pop", NULL, NULL);
	CHECK(shell("/rescue/mount -t zfs abz2pop /tmp/zmnt") == 0, "mount");
	CHECK(shell("/rescue/mount -t zfs abz2pop/xdir /tmp/zmnt/xdir") == 0, "mount");
	CHECK(pathconf("/tmp/zmnt", _PC_CLONE_BLKSIZE) > 0, "the pool does not clone");
	in = open(src, O_CREAT | O_EXCL | O_RDWR, 0644);
	CHECK(in >= 0, "%s: %s", src, strerror(errno));
	for (off = 0; off < size; off += n) {
		n = MIN(sizeof(buf), size - off);
		for (i = 0; i < n; i++)
			buf[i] = clone_byte(off + i);
		CHECK(write(in, buf, n) == (ssize_t)n, "%s", strerror(errno));
	}
	/* Stored through a mapping, and left there: the clone must have it. */
	m = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, in, 0);
	CHECK(m != MAP_FAILED, "mmap: %s", strerror(errno));
	if (m != MAP_FAILED)
		m[rec + 5] = 0xa5;

	out = open(dst, O_CREAT | O_EXCL | O_RDWR, 0644);
	CHECK(clone_to(in, 0, out, 0, size, COPY_FILE_RANGE_CLONE) == 0, "clone: %s",
	    strerror(errno));
	close(out);
	clone_check(dst, size, rec + 5, 0xa5);
	out = open(far, O_CREAT | O_EXCL | O_RDWR, 0644);
	CHECK(clone_to(in, 0, out, 0, size, COPY_FILE_RANGE_CLONE) == 0,
	    "clone to another dataset: %s", strerror(errno));
	close(out);
	clone_check(far, size, rec + 5, 0xa5);
	/* What is allocated, so after compression: how much is not the point. */
	CHECK(shell("/rescue/zpool sync abz2pop; "
	    "v=$(/rescue/zpool get -Hp -o value bcloneused abz2pop); echo \"shared $v\"; "
	    "/rescue/test \"$v\" -gt 0") == 0, "the blocks are not shared");

	/* A part that is not whole blocks is not cloned, and is copied. */
	out = open(part, O_CREAT | O_EXCL | O_RDWR, 0644);
	CHECK(clone_to(in, 1, out, 0, 5000, COPY_FILE_RANGE_CLONE) == EOPNOTSUPP,
	    "a part cloned");
	CHECK(clone_to(in, 1, out, 0, 5000, 0) == 0, "copy: %s", strerror(errno));
	CHECK(pread(out, buf, 5000, 0) == 5000, "%s", strerror(errno));
	for (i = 0; i < 5000 && buf[i] == clone_byte(i + 1); i++)
		;
	CHECK(i == 5000, "the copy differs at %zu", i);
	close(out);

	/* Over a file whose pages are mapped: the mapping shows what was cloned. */
	out = open(old, O_CREAT | O_EXCL | O_RDWR, 0644);
	memset(buf, 0x11, sizeof(buf));
	for (off = 0; off < size; off += n) {
		n = MIN(sizeof(buf), size - off);
		CHECK(write(out, buf, n) == (ssize_t)n, "%s", strerror(errno));
	}
	if (m != MAP_FAILED) {
		unsigned char *o = mmap(NULL, size, PROT_READ, MAP_SHARED, out, 0);

		CHECK(o != MAP_FAILED && o[0] == 0x11 && o[rec + 5] == 0x11, "mmap");
		CHECK(clone_to(in, 0, out, 0, size, COPY_FILE_RANGE_CLONE) == 0,
		    "clone over a file: %s", strerror(errno));
		CHECK(o != MAP_FAILED && o[0] == clone_byte(0) && o[rec + 5] == 0xa5,
		    "the mapping keeps what was there");
		munmap(o, size);
		munmap(m, size);
	}
	close(out);

	/* The source changed: the clones are their own. */
	c = 0x5a;
	CHECK(pwrite(in, &c, 1, (off_t)(rec + 5)) == 1, "%s", strerror(errno));
	close(in);
	clone_check(src, size, rec + 5, 0x5a);
	clone_check(dst, size, rec + 5, 0xa5);
	CHECK(shell("/rescue/umount /tmp/zmnt/xdir") == 0, "unmount");
	CHECK(shell("/rescue/umount /tmp/zmnt") == 0, "unmount");
	ZPOOL("export", "abz2pop", NULL, NULL, NULL, NULL);
	ZPOOL("import", "-fN", "-ocachefile=none", "-oreadonly=on", "abz2pop", NULL);
	CHECK(shell("/rescue/mount -t zfs -o ro abz2pop /tmp/zmnt") == 0, "mount");
	CHECK(shell("/rescue/mount -t zfs -o ro abz2pop/xdir /tmp/zmnt/xdir") == 0, "mount");
	clone_check(src, size, rec + 5, 0x5a);
	clone_check(dst, size, rec + 5, 0xa5);
	clone_check(old, size, rec + 5, 0xa5);
	clone_check(far, size, rec + 5, 0xa5);
	CHECK(shell("/rescue/umount /tmp/zmnt/xdir") == 0, "unmount");
	CHECK(shell("/rescue/umount /tmp/zmnt") == 0, "unmount");
	ZPOOL("export", "abz2pop", NULL, NULL, NULL, NULL);
	printf("kld: blocks cloned in a pool's datasets\n");
}

/*
 * A log of FreeBSD's with three TX_CLONE_RANGE (within a dataset, to another, over a file of
 * other blocks) and a TX_MKXATTR replayed at the mounts of its pool's two datasets: the files,
 * the attributes and the blocks shared are as FreeBSD's replay leaves them
 * (tests/corpus/zfs/z2/abz2log-listing.txt), and so after a second import.
 */
static void
zfs_log_clones(void)
{
	static const char blob[] =
	    "a8275789fa7502968df24be3e03842f94453e554307a29ea22f72f83f3e21cc7";
	static const struct {
		const char *path, *sum;
		off_t size;
	} files[] = {
		{ "/tmp/zmnt/source", blob, 400000 },
		{ "/tmp/zmnt/cloned", blob, 400000 },
		{ "/tmp/zmnt/over", blob, 400000 },
		{ "/tmp/zmnt/xdir/cloned", blob, 400000 },
		{ "/tmp/zmnt/xdir/file",
		    "dacf36547c7774a0a170806363b5d412991fbc0d6260b2c00b1d3a80a816c23f", 6 },
		{ "/tmp/zmnt/done",
		    "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855", 0 },
	};
	static unsigned char buf[65536];
	unsigned char digest[SHA256_DIGEST_LENGTH];
	char hex[2 * SHA256_DIGEST_LENGTH + 1], v[16];
	struct stat st;
	SHA256_CTX ctx;
	size_t i, j;
	ssize_t n;
	int fd, round;

	for (round = 0; round < 2; round++) {
		ZPOOL("import", "-fN", "-ocachefile=none", "abz2log", NULL, NULL);
		CHECK(shell("/rescue/mount -t zfs abz2log /tmp/zmnt") == 0, "mount");
		CHECK(shell("/rescue/mount -t zfs abz2log/xdir /tmp/zmnt/xdir") == 0, "mount");
		for (i = 0; i < nitems(files); i++) {
			fd = open(files[i].path, O_RDONLY);
			CHECK(fd >= 0 && fstat(fd, &st) == 0 && st.st_size == files[i].size,
			    "%s, round %d: %s, size %jd", files[i].path, round, strerror(errno),
			    fd >= 0 ? (intmax_t)st.st_size : -1);
			if (fd < 0)
				continue;
			SHA256_Init(&ctx);
			while ((n = read(fd, buf, sizeof(buf))) > 0)
				SHA256_Update(&ctx, buf, (size_t)n);
			close(fd);
			SHA256_Final(digest, &ctx);
			for (j = 0; j < sizeof(digest); j++)
				snprintf(hex + 2 * j, 3, "%02x", digest[j]);
			CHECK(n == 0 && strcmp(hex, files[i].sum) == 0, "%s, round %d: %s",
			    files[i].path, round, hex);
		}
		memset(v, 0, sizeof(v));
		CHECK(extattr_get_file("/tmp/zmnt/xdir/file", EXTATTR_NAMESPACE_USER, "color", v,
		    sizeof(v) - 1) == 4 && strcmp(v, "blue") == 0, "color %d: %s", round, v);
		memset(v, 0, sizeof(v));
		CHECK(extattr_get_file("/tmp/zmnt/xdir/file", EXTATTR_NAMESPACE_SYSTEM, "kept", v,
		    sizeof(v) - 1) == 3 && strcmp(v, "yes") == 0, "kept %d: %s", round, v);
		CHECK(shell("/rescue/zpool sync abz2log; "
		    "s=$(/rescue/zpool get -Hp -o value bcloneused,bclonesaved abz2log); "
		    "/rescue/echo $s; /rescue/test \"$(/rescue/echo $s)\" = '401408 1204224'")
		    == 0, "the blocks shared are not FreeBSD's");
		CHECK(shell("/rescue/umount /tmp/zmnt/xdir") == 0, "unmount");
		CHECK(shell("/rescue/umount /tmp/zmnt") == 0, "unmount");
		ZPOOL("export", "abz2log", NULL, NULL, NULL, NULL);
	}
	printf("kld: a log's clones and attribute directory replayed as on FreeBSD\n");
}

/* What the other end of `sv[0]` gets of sendfile(2) of `fd` from `from`, compared. */
static void
sent_is(int fd, int to, int from_sock, off_t from, size_t size, const char *what)
{
	static unsigned char buf[65536];
	size_t got = 0, i;
	off_t sent = 0;
	int status;
	ssize_t n;
	pid_t pid;

	pid = fork();
	CHECK(pid >= 0, "fork: %s", strerror(errno));
	if (pid == 0) {
		close(to);
		while ((n = read(from_sock, buf, sizeof(buf))) > 0) {
			for (i = 0; i < (size_t)n; i++)
				if (buf[i] != clone_byte((size_t)from + got + i))
					_exit(2);
			got += (size_t)n;
		}
		_exit(got == size - (size_t)from ? 0 : 3);
	}
	close(from_sock);
	CHECK(sendfile(fd, to, from, 0, NULL, &sent, 0) == 0, "%s: sendfile: %s", what,
	    strerror(errno));
	CHECK(sent == (off_t)size - from, "%s: sent %jd", what, (intmax_t)sent);
	close(to);
	CHECK(waitpid(pid, &status, 0) == pid && status == 0, "%s: the reader: %#x", what,
	    status);
}

/* sendfile(2) of a dataset's file (its pages filled by zfs_getpages), to both socket kinds. */
static void
zfs_sendfile(void)
{
	static unsigned char buf[65536];
	const size_t size = 3 * 131072 + 100;
	struct sockaddr_in sin = { .sin_len = sizeof(sin), .sin_family = AF_INET,
	    .sin_addr.s_addr = htonl(INADDR_LOOPBACK) };
	socklen_t slen = sizeof(sin);
	size_t off, i, n;
	int fd, l, c, a, sv[2];

	ZPOOL("import", "-fN", "-ocachefile=none", "abz2pop", NULL, NULL);
	CHECK(shell("/rescue/mount -t zfs abz2pop /tmp/zmnt") == 0, "mount");
	CHECK(shell("/rescue/ifconfig lo0 inet 127.0.0.1/8 up") == 0, "lo0");
	fd = open("/tmp/zmnt/sent", O_CREAT | O_EXCL | O_RDWR, 0644);
	CHECK(fd >= 0, "%s", strerror(errno));
	for (off = 0; off < size; off += n) {
		n = MIN(sizeof(buf), size - off);
		for (i = 0; i < n; i++)
			buf[i] = clone_byte(off + i);
		CHECK(write(fd, buf, n) == (ssize_t)n, "%s", strerror(errno));
	}
	CHECK(socketpair(AF_UNIX, SOCK_STREAM, 0, sv) == 0, "%s", strerror(errno));
	sent_is(fd, sv[0], sv[1], 0, size, "unix");
	l = socket(AF_INET, SOCK_STREAM, 0);
	CHECK(bind(l, (struct sockaddr *)&sin, sizeof(sin)) == 0 && listen(l, 2) == 0 &&
	    getsockname(l, (struct sockaddr *)&sin, &slen) == 0, "%s", strerror(errno));
	c = socket(AF_INET, SOCK_STREAM, 0);
	CHECK(connect(c, (struct sockaddr *)&sin, sizeof(sin)) == 0, "%s", strerror(errno));
	a = accept(l, NULL, NULL);
	CHECK(a >= 0, "%s", strerror(errno));
	sent_is(fd, c, a, 4097, size, "tcp");
	close(l);
	close(fd);
	CHECK(unlink("/tmp/zmnt/sent") == 0, "%s", strerror(errno));
	CHECK(shell("/rescue/umount /tmp/zmnt") == 0, "unmount");
	ZPOOL("export", "abz2pop", NULL, NULL, NULL, NULL);
	printf("kld: sendfile of a dataset's file\n");
}

/* The byte of `rb` files at `off`: what they held at the snapshot, and what they hold after. */
static unsigned char
rollback_byte(size_t off, int later)
{
	return ((unsigned char)(clone_byte(off) ^ (later ? 0x5a : 0)));
}

static void
rollback_fill(int fd, size_t size, int later)
{
	static unsigned char buf[65536];
	size_t off, i, n;

	for (off = 0; off < size; off += n) {
		n = MIN(sizeof(buf), size - off);
		for (i = 0; i < n; i++)
			buf[i] = rollback_byte(off + i, later);
		CHECK(pwrite(fd, buf, n, (off_t)off) == (ssize_t)n, "%s", strerror(errno));
	}
}

/* Whether the whole of `fd` holds what `rollback_fill` wrote, as read and as mapped. */
static int
rollback_holds(int fd, const unsigned char *map, size_t size, int later)
{
	static unsigned char buf[65536];
	size_t off, i, n;

	for (off = 0; off < size; off += n) {
		n = MIN(sizeof(buf), size - off);
		if (pread(fd, buf, n, (off_t)off) != (ssize_t)n)
			return (0);
		for (i = 0; i < n; i++)
			if (buf[i] != rollback_byte(off + i, later) ||
			    (map != NULL && map[off + i] != rollback_byte(off + i, later)))
				return (0);
	}
	return (1);
}

/*
 * `zfs rollback` of a mounted dataset (docs/storage/zfs.md §8.8: zfs_suspend_fs, zfs_resume_fs,
 * zfs_rezget): a file held open and mapped, changed since the snapshot, holds what the snapshot
 * had; a name unlinked since comes back; a file made since is gone, and answers an error, not a
 * panic, to the descriptor still open on it; and everything works after, and across an export.
 */
static void
zfs_rollback(void)
{
	const size_t size = 3 * 131072 + 100;
	unsigned char *map, c = 0;
	struct stat st;
	int keep, back, late, fd;

	struct statfs sf;

	ZPOOL("import", "-fN", "-ocachefile=none", "abz2pop", NULL, NULL);
	/* The mount's own options stay over the properties through the suspension. */
	CHECK(shell("/rescue/mount -o nosuid,noatime -t zfs abz2pop /tmp/zmnt") == 0, "mount");
	CHECK(statfs("/tmp/zmnt", &sf) == 0 && (sf.f_flags & MNT_NOSUID) != 0 &&
	    (sf.f_flags & MNT_NOATIME) != 0, "the options before: %jx", (uintmax_t)sf.f_flags);
	keep = open("/tmp/zmnt/rb-keep", O_CREAT | O_EXCL | O_RDWR, 0644);
	back = open("/tmp/zmnt/rb-back", O_CREAT | O_EXCL | O_RDWR, 0644);
	CHECK(keep >= 0 && back >= 0, "create: %s", strerror(errno));
	rollback_fill(keep, size, 0);
	rollback_fill(back, size, 0);
	CHECK(mkdir("/tmp/zmnt/rb-dir", 0755) == 0, "%s", strerror(errno));
	map = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, keep, 0);
	CHECK(map != MAP_FAILED, "mmap: %s", strerror(errno));
	CHECK(rollback_holds(keep, map, size, 0), "the file at the snapshot");
	ZFS("snapshot", "abz2pop@rb", NULL, NULL, NULL, NULL);

	/* After it: the file changed (through a mapping too), a name gone, another made. */
	rollback_fill(keep, size, 1);
	map[7] = rollback_byte(7, 1);
	map[size - 1] = rollback_byte(size - 1, 1);
	CHECK(rollback_holds(keep, map, size, 1), "the file after the snapshot");
	CHECK(unlink("/tmp/zmnt/rb-back") == 0 && rmdir("/tmp/zmnt/rb-dir") == 0, "%s",
	    strerror(errno));
	late = open("/tmp/zmnt/rb-late", O_CREAT | O_EXCL | O_RDWR, 0644);
	CHECK(late >= 0 && write(late, "late", 4) == 4, "%s", strerror(errno));
	ZFS("rollback", "abz2pop@rb", NULL, NULL, NULL, NULL);

	CHECK(statfs("/tmp/zmnt", &sf) == 0 && (sf.f_flags & MNT_NOSUID) != 0 &&
	    (sf.f_flags & MNT_NOATIME) != 0, "the options after: %jx", (uintmax_t)sf.f_flags);
	CHECK(rollback_holds(keep, map, size, 0), "the open file after the rollback");
	CHECK(fstat(keep, &st) == 0 && (size_t)st.st_size == size, "its size");
	fd = open("/tmp/zmnt/rb-keep", O_RDONLY);
	CHECK(fd >= 0 && rollback_holds(fd, NULL, size, 0), "the file opened after");
	close(fd);
	fd = open("/tmp/zmnt/rb-back", O_RDWR);
	CHECK(fd >= 0 && rollback_holds(fd, NULL, size, 0), "the name unlinked, back: %s",
	    strerror(errno));
	close(fd);
	CHECK(stat("/tmp/zmnt/rb-dir", &st) == 0 && S_ISDIR(st.st_mode), "the directory back");
	CHECK(stat("/tmp/zmnt/rb-late", &st) != 0 && errno == ENOENT, "the later file is gone");
	/* The descriptor on it: an error, whichever, and no panic. */
	(void)pread(late, &c, 1, 0);
	(void)write(late, "x", 1);
	close(late);
	/* And the file system works: a name made, a file changed and extended, the mapping stored to. */
	fd = open("/tmp/zmnt/rb-after", O_CREAT | O_EXCL | O_RDWR, 0644);
	CHECK(fd >= 0 && write(fd, "after", 5) == 5, "%s", strerror(errno));
	close(fd);
	map[11] = rollback_byte(11, 1);
	rollback_fill(keep, size, 1);
	CHECK(rollback_holds(keep, map, size, 1), "the file changed again");
	munmap(map, size);
	close(keep);
	close(back);
	CHECK(shell("/rescue/umount /tmp/zmnt") == 0, "unmount");
	ZPOOL("export", "abz2pop", NULL, NULL, NULL, NULL);
	ZPOOL("import", "-fN", "-ocachefile=none", "abz2pop", NULL, NULL);
	CHECK(shell("/rescue/mount -t zfs abz2pop /tmp/zmnt") == 0, "mount");
	fd = open("/tmp/zmnt/rb-keep", O_RDONLY);
	CHECK(fd >= 0 && rollback_holds(fd, NULL, size, 1), "the file after an import");
	close(fd);
	CHECK(stat("/tmp/zmnt/rb-after", &st) == 0 && st.st_size == 5, "the later name");
	CHECK(stat("/tmp/zmnt/rb-late", &st) != 0, "the later file stays gone");
	ZFS("destroy", "abz2pop@rb", NULL, NULL, NULL, NULL);
	CHECK(shell("/rescue/umount /tmp/zmnt") == 0, "unmount");
	ZPOOL("export", "abz2pop", NULL, NULL, NULL, NULL);
	printf("kld: a mounted dataset rolled back\n");
}


static void write_file(const char *path, const void *data, size_t len);

/* How many mounts there are from `name` (a dataset or a snapshot of one). */
static int
mounts_from(const char *name)
{
	struct statfs *fs;
	int i, n, count = 0;

	n = getfsstat(NULL, 0, MNT_NOWAIT);
	CHECK(n > 0, "getfsstat: %s", strerror(errno));
	fs = malloc(n * sizeof(*fs));
	CHECK(fs != NULL && getfsstat(fs, n * sizeof(*fs), MNT_NOWAIT) == n, "getfsstat again");
	for (i = 0; i < n; i++)
		if (strcmp(fs[i].f_mntfromname, name) == 0)
			count++;
	free(fs);
	return (count);
}

/* Whether directory `path` lists `name`. */
static int
dir_has(const char *path, const char *name)
{
	struct dirent *e;
	struct _dirdesc *d = opendir(path);
	int found = 0;

	CHECK(d != NULL, "%s: %s", path, strerror(errno));
	while ((e = readdir(d)) != NULL)
		if (strcmp(e->d_name, name) == 0)
			found = 1;
	closedir(d);
	return (found);
}

/* How many entries directory `path` lists, `.` and `..` included. */
static int
dir_count(const char *path)
{
	struct dirent *e;
	struct _dirdesc *d = opendir(path);
	int n = 0;

	CHECK(d != NULL, "%s: %s", path, strerror(errno));
	while ((e = readdir(d)) != NULL)
		n++;
	closedir(d);
	return (n);
}

/* A file's whole contents, up to 63 bytes, or "" if it cannot be read. */
static const char *
text_of(const char *path)
{
	static char buf[64];
	ssize_t n;
	int fd = open(path, O_RDONLY);

	buf[0] = '\0';
	if (fd < 0)
		return (buf);
	n = read(fd, buf, sizeof(buf) - 1);
	close(fd);
	buf[n > 0 ? n : 0] = '\0';
	return (buf);
}

/*
 * `.zfs` and the snapshots under it (docs/storage/zfs.md §9.1): the control directory, a
 * snapshot mounted when a lookup crosses it and read only with a device number of its own,
 * what a snapshot shows of the file system when it was made, and the snapshots unmounted when
 * one is renamed or destroyed, or when its dataset is unmounted.
 */
static void
zfs_snapshots(void)
{
	struct statfs sf;
	struct stat st, top;
	int fd;

	ZPOOL("import", "-fN", "-ocachefile=none", "abz2pop", NULL, NULL);
	CHECK(shell("/rescue/mount -t zfs abz2pop /tmp/zmnt") == 0, "mount");
	CHECK(mkdir("/tmp/zmnt/sn", 0755) == 0, "mkdir: %s", strerror(errno));
	write_file("/tmp/zmnt/sn/f", "one", 3);
	ZFS("snapshot", "abz2pop@s1", NULL, NULL, NULL, NULL);
	write_file("/tmp/zmnt/sn/f", "two", 3);
	write_file("/tmp/zmnt/sn/g", "late", 4);

	/* `.zfs` and `snapshot`: read-only directories of the superuser's. */
	CHECK(stat("/tmp/zmnt", &top) == 0, "stat");
	CHECK(stat("/tmp/zmnt/.zfs", &st) == 0 && S_ISDIR(st.st_mode) && (st.st_mode & 07777) == 0555 &&
	    st.st_uid == 0 && st.st_gid == 0 && st.st_nlink == 3 && st.st_ino == 1 &&
	    st.st_dev == top.st_dev, ".zfs: mode %o nlink %ju ino %ju: %s", st.st_mode,
	    (uintmax_t)st.st_nlink, (uintmax_t)st.st_ino, strerror(errno));
	CHECK(stat("/tmp/zmnt/.zfs/snapshot", &st) == 0 && S_ISDIR(st.st_mode) &&
	    (st.st_mode & 07777) == 0555 && (int)st.st_nlink == dir_count("/tmp/zmnt/.zfs/snapshot") &&
	    st.st_ino == 2, ".zfs/snapshot: mode %o nlink %ju ino %ju", st.st_mode,
	    (uintmax_t)st.st_nlink, (uintmax_t)st.st_ino);
	CHECK(!dir_has("/tmp/zmnt", ".zfs"), "the root hides .zfs by default");
	CHECK(dir_has("/tmp/zmnt/.zfs", "snapshot") && !dir_has("/tmp/zmnt/.zfs", "shares"),
	    ".zfs lists snapshot only");
	CHECK(dir_has("/tmp/zmnt/.zfs/snapshot", "s1"), "snapshot lists s1");
	CHECK(mkdir("/tmp/zmnt/.zfs/x", 0755) != 0 && mkdir("/tmp/zmnt/.zfs/snapshot/x", 0755) != 0,
	    "no directory made in .zfs");
	CHECK(chmod("/tmp/zmnt/.zfs", 0777) != 0, "no chmod of .zfs");
	CHECK(stat("/tmp/zmnt/.zfs/snapshot/nope", &st) != 0 && errno == ENOENT, "no such snapshot");

	/* Nothing mounted before a snapshot is entered; then one, read only, with its own device. */
	CHECK(mounts_from("abz2pop@s1") == 0, "mounted before it is entered");
	CHECK(strcmp(text_of("/tmp/zmnt/.zfs/snapshot/s1/sn/f"), "one") == 0, "the file as it was: %s",
	    text_of("/tmp/zmnt/.zfs/snapshot/s1/sn/f"));
	CHECK(strcmp(text_of("/tmp/zmnt/sn/f"), "two") == 0, "the file now");
	CHECK(mounts_from("abz2pop@s1") == 1, "mounted once: %d", mounts_from("abz2pop@s1"));
	CHECK(stat("/tmp/zmnt/.zfs/snapshot/s1/sn/g", &st) != 0 && errno == ENOENT,
	    "a later file is not there");
	CHECK(stat("/tmp/zmnt/.zfs/snapshot/s1", &st) == 0 && st.st_dev != top.st_dev,
	    "the snapshot's own device");
	CHECK(statfs("/tmp/zmnt/.zfs/snapshot/s1", &sf) == 0 &&
	    strcmp(sf.f_mntfromname, "abz2pop@s1") == 0 && (sf.f_flags & MNT_RDONLY) != 0 &&
	    (sf.f_flags & MNT_NOSUID) != 0 && (sf.f_flags & MNT_NOATIME) != 0 &&
	    strcmp(sf.f_mntonname, "/tmp/zmnt/.zfs/snapshot/s1") == 0,
	    "statfs: from %s on %s flags %jx", sf.f_mntfromname, sf.f_mntonname, (uintmax_t)sf.f_flags);
	CHECK(open("/tmp/zmnt/.zfs/snapshot/s1/sn/f", O_WRONLY) < 0 && errno == EROFS, "a write: %s",
	    strerror(errno));
	/* Files by handle, in the dataset and in the snapshot. */
	CHECK(shell("/usr/tests/abyss/fhandle /tmp/zmnt /tmp/zmnt/sn /tmp/zmnt/.zfs/snapshot/s1/sn")
	    == 0, "files by handle");
	CHECK(mkdir("/tmp/zmnt/.zfs/snapshot/s1/new", 0755) != 0 && errno == EROFS, "a mkdir: %s",
	    strerror(errno));
	CHECK(unlink("/tmp/zmnt/.zfs/snapshot/s1/sn/f") != 0, "an unlink");
	/* What pjdfstest asks of a read-only file system, on a snapshot: each changes nothing, EROFS. */
#define SNAPRO(call, what) CHECK((call) != 0 && errno == EROFS, what ": %s", strerror(errno))
	SNAPRO(chmod("/tmp/zmnt/.zfs/snapshot/s1/sn/f", 0600), "chmod");
	SNAPRO(chown("/tmp/zmnt/.zfs/snapshot/s1/sn/f", 1, 1), "chown");
	SNAPRO(truncate("/tmp/zmnt/.zfs/snapshot/s1/sn/f", 0), "truncate");
	SNAPRO(rename("/tmp/zmnt/.zfs/snapshot/s1/sn/f", "/tmp/zmnt/.zfs/snapshot/s1/sn/h"), "rename");
	SNAPRO(symlink("f", "/tmp/zmnt/.zfs/snapshot/s1/sn/l"), "symlink");
	SNAPRO(link("/tmp/zmnt/.zfs/snapshot/s1/sn/f", "/tmp/zmnt/.zfs/snapshot/s1/sn/l"), "link");
	SNAPRO(mkfifo("/tmp/zmnt/.zfs/snapshot/s1/sn/q", 0600), "mkfifo");
	SNAPRO(rmdir("/tmp/zmnt/.zfs/snapshot/s1/sn"), "rmdir");
	SNAPRO(utimes("/tmp/zmnt/.zfs/snapshot/s1/sn/f", NULL), "utimes");
	SNAPRO(chflags("/tmp/zmnt/.zfs/snapshot/s1/sn/f", UF_NODUMP), "chflags");
#undef SNAPRO
	CHECK(stat("/tmp/zmnt/.zfs/snapshot", &st) == 0 &&
	    (int)st.st_nlink == dir_count("/tmp/zmnt/.zfs/snapshot"), "nlink with one snapshot");

	/* A second snapshot, entered through `..` of the first. */
	ZFS("snapshot", "abz2pop@s2", NULL, NULL, NULL, NULL);
	CHECK(stat("/tmp/zmnt/.zfs/snapshot", &st) == 0 &&
	    (int)st.st_nlink == dir_count("/tmp/zmnt/.zfs/snapshot"), "nlink with two: %ju",
	    (uintmax_t)st.st_nlink);
	CHECK(strcmp(text_of("/tmp/zmnt/.zfs/snapshot/s1/../s2/sn/g"), "late") == 0, "s2 through s1");
	CHECK(mounts_from("abz2pop@s2") == 1, "s2 mounted");

	/* `snapdir=hidden` (the default) hides the name, not the directory; visible lists it. */
	CHECK(stat("/tmp/zmnt/.zfs/snapshot/s1", &st) == 0, "hidden: still reached");
	ZFS("set", "snapdir=visible", "abz2pop", NULL, NULL, NULL);
	CHECK(dir_has("/tmp/zmnt", ".zfs"), "visible: .zfs listed");
	ZFS("set", "snapdir=hidden", "abz2pop", NULL, NULL, NULL);
	CHECK(!dir_has("/tmp/zmnt", ".zfs"), "hidden again");

	/* A snapshot in use stays; unused, it goes, and the next lookup mounts it again. */
	fd = open("/tmp/zmnt/.zfs/snapshot/s1/sn/f", O_RDONLY);
	CHECK(fd >= 0, "open");
	CHECK(shell("/rescue/umount /tmp/zmnt/.zfs/snapshot/s1") != 0, "umount with a file open");
	close(fd);
	CHECK(shell("/rescue/umount /tmp/zmnt/.zfs/snapshot/s1") == 0, "umount");
	CHECK(mounts_from("abz2pop@s1") == 0, "unmounted");
	CHECK(strcmp(text_of("/tmp/zmnt/.zfs/snapshot/s1/sn/f"), "one") == 0, "mounted again");
	CHECK(mounts_from("abz2pop@s1") == 1, "mounted again once");

	/* Unload is refused while a snapshot is mounted. */
	CHECK(mounts_from("abz2pop@s1") == 1, "s1 is mounted for the unload check");
	{
		int zid = kldfind("zfs.ko");

		CHECK(zid > 0, "zfs.ko");
		FAILS(kldunload(zid), EBUSY);
	}

	/* A forced unmount takes a snapshot that has a file open; the file's reads then fail. */
	fd = open("/tmp/zmnt/.zfs/snapshot/s1/sn/f", O_RDONLY);
	CHECK(fd >= 0, "open before the forced unmount");
	CHECK(shell("/rescue/umount -f /tmp/zmnt/.zfs/snapshot/s1") == 0, "forced umount with a file open");
	CHECK(mounts_from("abz2pop@s1") == 0, "forced: unmounted");
	close(fd);
	CHECK(strcmp(text_of("/tmp/zmnt/.zfs/snapshot/s1/sn/f"), "one") == 0, "mounted again after force");

	/* A mounted snapshot renamed is unmounted, and the new name mounts. */
	ZFS("rename", "abz2pop@s1", "abz2pop@s1b", NULL, NULL, NULL);
	CHECK(mounts_from("abz2pop@s1") == 0 && mounts_from("abz2pop@s1b") == 0, "renamed: unmounted");
	CHECK(stat("/tmp/zmnt/.zfs/snapshot/s1", &st) != 0 && errno == ENOENT, "the old name");
	CHECK(strcmp(text_of("/tmp/zmnt/.zfs/snapshot/s1b/sn/f"), "one") == 0, "the new name");
	CHECK(mounts_from("abz2pop@s1b") == 1, "the new name mounted");
	CHECK(!dir_has("/tmp/zmnt/.zfs/snapshot", "s1") && dir_has("/tmp/zmnt/.zfs/snapshot", "s1b"),
	    "the directory lists the new name only");
	/* The inode is the old one's (a rename keeps the snapshot): the mount is of the present name. */
	CHECK(statfs("/tmp/zmnt/.zfs/snapshot/s1b", &sf) == 0 &&
	    strcmp(sf.f_mntfromname, "abz2pop@s1b") == 0, "the mount is from the new name");

	/* A mounted snapshot destroyed is unmounted first. */
	ZFS("destroy", "abz2pop@s1b", NULL, NULL, NULL, NULL);
	CHECK(mounts_from("abz2pop@s1b") == 0, "destroyed: unmounted");
	CHECK(stat("/tmp/zmnt/.zfs/snapshot/s1b", &st) != 0 && errno == ENOENT, "destroyed: gone");

	/* The dataset's unmount takes its snapshots with it. */
	CHECK(mounts_from("abz2pop@s2") == 1, "s2 still mounted");
	CHECK(shell("/rescue/umount /tmp/zmnt") == 0, "unmount with a snapshot mounted");
	CHECK(mounts_from("abz2pop@s2") == 0 && mounts_from("abz2pop") == 0, "all unmounted");
	ZFS("destroy", "abz2pop@s2", NULL, NULL, NULL, NULL);
	CHECK(shell("/rescue/mount -t zfs abz2pop /tmp/zmnt") == 0, "mount");
	CHECK(unlink("/tmp/zmnt/sn/f") == 0 && unlink("/tmp/zmnt/sn/g") == 0 &&
	    rmdir("/tmp/zmnt/sn") == 0, "clean up");
	CHECK(shell("/rescue/umount /tmp/zmnt") == 0, "unmount");
	ZPOOL("export", "abz2pop", NULL, NULL, NULL, NULL);
	printf("kld: snapshots under .zfs\n");
}

static void nfs4_text(const char *path, char *out, size_t size);

/* `zfsxattr_t` and the project requests (sys/zfs_project.h, for a system that is not Linux). */
struct life_xattr {
	uint32_t xflags, extsize, nextents, projid, cowextsize;
	unsigned char pad[8];
};
#define LIFE_FSGETXATTR	_IOR('X', 31, struct life_xattr)
#define LIFE_FSSETXATTR	_IOW('X', 32, struct life_xattr)
#define LIFE_PROJINHERIT	0x20000000

static void
life_from(const char *path, const char *want)
{
	struct statfs sf;

	CHECK(statfs(path, &sf) == 0, "%s: %s", path, strerror(errno));
	CHECK(strcmp(sf.f_mntfromname, want) == 0, "%s is from %s, not %s", path,
	    sf.f_mntfromname, want);
}

static void
life_project(int fd, uint32_t want, uint32_t flags, const char *what)
{
	struct life_xattr x;

	memset(&x, 0xee, sizeof(x));
	CHECK(ioctl(fd, LIFE_FSGETXATTR, &x) == 0, "%s: get: %s", what, strerror(errno));
	CHECK(x.projid == want && x.xflags == flags, "%s: project %u flags %#x, not %u %#x",
	    what, x.projid, x.xflags, want, flags);
}

/*
 * A dataset's life while it is mounted (docs/storage/zfs.md §8.8): its recordsize changing
 * statfs's preferred size, its rename showing in `f_mntfromname`, `zfs upgrade`, a default
 * quota, project identifiers on files and directories (a file with an access list keeping it),
 * and `zfs receive -F` of a full and an incremental stream into a mounted dataset, an open file
 * on it showing what was received.
 */
static void
zfs_life(void)
{
	struct life_xattr x;
	struct statfs sf;
	struct stat st;
	acl_t acl;
	char buf[16];
	char buf2[1024];
	int fd, keep, status;
	pid_t pid;

	ZPOOL("import", "-fN", "-ocachefile=none", "abz2pop", NULL, NULL);
	CHECK(shell("/rescue/mkdir /tmp/zlife /tmp/zsrc /tmp/zold") == 0, "mkdir");

	/* A rename and a record size, live. */
	ZFS("create", "-omountpoint=legacy", "abz2pop/life", NULL, NULL, NULL);
	CHECK(shell("/rescue/mount -t zfs abz2pop/life /tmp/zlife") == 0, "mount");
	life_from("/tmp/zlife", "abz2pop/life");
	ZFS("set", "recordsize=16K", "abz2pop/life", NULL, NULL, NULL);
	CHECK(statfs("/tmp/zlife", &sf) == 0 && sf.f_iosize == 16384, "iosize %ju",
	    (uintmax_t)sf.f_iosize);
	ZFS("set", "recordsize=64K", "abz2pop/life", NULL, NULL, NULL);
	CHECK(statfs("/tmp/zlife", &sf) == 0 && sf.f_iosize == 65536, "iosize %ju",
	    (uintmax_t)sf.f_iosize);
	ZFS("rename", "-u", "abz2pop/life", "abz2pop/life2", NULL, NULL);
	life_from("/tmp/zlife", "abz2pop/life2");

	/* A default quota: a user who wrote 2 MiB may write no more once it is accounted. */
	ZFS("set", "defaultuserquota=1M", "abz2pop/life2", NULL, NULL, NULL);
	CHECK(chown("/tmp/zlife", 1234, 1234) == 0, "%s", strerror(errno));
	pid = fork();
	if (pid == 0) {
		static unsigned char block[131072];
		unsigned x = 12345;
		int i, w;

		if (setgid(1234) != 0 || setuid(1234) != 0)
			_exit(10);
		/* Not zeros, which a pool stores as holes. */
		for (i = 0; i < (int)sizeof(block); i++) {
			x = x * 1103515245u + 12345u;
			block[i] = (unsigned char)(x >> 16);
		}
		w = open("/tmp/zlife/quota", O_CREAT | O_WRONLY, 0644);
		/* Until a transaction group's accounting says over: at least the quota. */
		for (i = 0; i < 64; i++) {
			if (w < 0)
				_exit(11);
			if (write(w, block, sizeof(block)) != (ssize_t)sizeof(block))
				_exit(errno == EDQUOT && i >= 8 ? 0 : 20 + i);
		}
		close(w);
		_exit(0);
	}
	CHECK(waitpid(pid, &status, 0) == pid && status == 0, "the first 2 MiB: %#x", status);
	ZPOOL("sync", "abz2pop", NULL, NULL, NULL, NULL);
	pid = fork();
	if (pid == 0) {
		if (setgid(1234) != 0 || setuid(1234) != 0)
			_exit(10);
		fd = open("/tmp/zlife/quota", O_WRONLY | O_APPEND);
		if (fd < 0)
			_exit(100 + errno);
		if (write(fd, "x", 1) != -1)
			_exit(13);
		_exit(errno == EDQUOT ? 0 : errno);
	}
	CHECK(waitpid(pid, &status, 0) == pid && status == 0, "over quota: %#x", status);
	ZFS("set", "defaultuserquota=none", "abz2pop/life2", NULL, NULL, NULL);
	CHECK(unlink("/tmp/zlife/quota") == 0, "%s", strerror(errno));

	/* Project identifiers, on a file that has none, with an access list. */
	CHECK(pathconf("/tmp/zlife", _PC_ACL_NFS4) == 1, "_PC_ACL_NFS4");
	fd = open("/tmp/zlife/proj", O_CREAT | O_RDWR, 0644);
	CHECK(fd >= 0 && write(fd, "project", 7) == 7, "%s", strerror(errno));
	acl = acl_from_text("owner@:rw-p--aARWcCos:-------:allow,"
	    "user:42:r-----a-R-c--s:-------:allow,everyone@:r-----a-R-c--s:-------:allow");
	CHECK(acl != NULL && acl_set_file("/tmp/zlife/proj", ACL_TYPE_NFS4, acl) == 0,
	    "acl_set_file: %s", strerror(errno));
	if (acl != NULL)
		acl_free(acl);
	life_project(fd, 0, 0, "a file with none");
	memset(&x, 0, sizeof(x));
	x.projid = 77;
	x.xflags = LIFE_PROJINHERIT;
	CHECK(ioctl(fd, LIFE_FSSETXATTR, &x) == 0, "set: %s", strerror(errno));
	life_project(fd, 77, LIFE_PROJINHERIT, "after the set");
	x.projid = 0xffffffffu;
	CHECK(ioctl(fd, LIFE_FSSETXATTR, &x) == -1 && errno == EINVAL, "an invalid project");
	x.projid = 5;
	x.xflags = 1;
	CHECK(ioctl(fd, LIFE_FSSETXATTR, &x) == -1 && errno == EOPNOTSUPP, "a flag not known");
	life_project(fd, 77, LIFE_PROJINHERIT, "after the refusals");
	CHECK(pread(fd, buf, 7, 0) == 7 && memcmp(buf, "project", 7) == 0, "the data");
	nfs4_text("/tmp/zlife/proj", buf2, sizeof(buf2));
	CHECK(strstr(buf2, "user:42:") != NULL, "the list is lost: %s", buf2);
	close(fd);
	CHECK(mkdir("/tmp/zlife/pdir", 0755) == 0, "%s", strerror(errno));
	fd = open("/tmp/zlife/pdir", O_RDONLY);
	x.projid = 78;
	x.xflags = LIFE_PROJINHERIT;
	CHECK(fd >= 0 && ioctl(fd, LIFE_FSSETXATTR, &x) == 0, "set on a directory: %s",
	    strerror(errno));
	close(fd);
	fd = open("/tmp/zlife/pdir/child", O_CREAT | O_RDWR, 0644);
	CHECK(fd >= 0, "%s", strerror(errno));
	life_project(fd, 78, LIFE_PROJINHERIT, "a file made in it");
	close(fd);
	CHECK(shell("/rescue/umount /tmp/zlife") == 0, "unmount");
	CHECK(shell("/rescue/mount -t zfs abz2pop/life2 /tmp/zlife") == 0, "mount");
	fd = open("/tmp/zlife/proj", O_RDONLY);
	CHECK(fd >= 0, "%s", strerror(errno));
	life_project(fd, 77, LIFE_PROJINHERIT, "after a remount");
	close(fd);
	CHECK(shell("/rescue/umount /tmp/zlife") == 0, "unmount");

	/* `zfs upgrade` of a mounted file system. */
	ZFS("create", "-omountpoint=legacy", "-oversion=3", "abz2pop/old", NULL, NULL);
	CHECK(shell("/rescue/mount -t zfs abz2pop/old /tmp/zold && "
	    "echo before > /tmp/zold/before") == 0, "mount");
	CHECK(shell("/rescue/test \"$(/rescue/zfs get -Hpo value version abz2pop/old)\" = 3") == 0,
	    "version 3");
	ZFS("upgrade", "abz2pop/old", NULL, NULL, NULL, NULL);
	CHECK(shell("/rescue/test \"$(/rescue/zfs get -Hpo value version abz2pop/old)\" = 5") == 0,
	    "version 5");
	CHECK(shell("echo after > /tmp/zold/after && /rescue/test \"$(/rescue/cat /tmp/zold/before)\" "
	    "= before && /rescue/test \"$(/rescue/cat /tmp/zold/after)\" = after") == 0,
	    "files of both versions");
	CHECK(shell("/rescue/umount /tmp/zold") == 0, "unmount");
	ZFS("destroy", "-r", "abz2pop/old", NULL, NULL, NULL);

	/* `zfs receive -F` into a mounted dataset. */
	ZFS("create", "-omountpoint=legacy", "abz2pop/src", NULL, NULL, NULL);
	CHECK(shell("/rescue/mount -t zfs abz2pop/src /tmp/zsrc && echo one > /tmp/zsrc/file && "
	    "echo gone > /tmp/zsrc/unlinked") == 0, "mount");
	CHECK(shell("/rescue/umount /tmp/zsrc && /rescue/zfs snapshot abz2pop/src@a && "
	    "/rescue/zfs send abz2pop/src@a | /rescue/zfs receive -o mountpoint=legacy "
	    "abz2pop/dst") == 0, "the first stream");
	CHECK(shell("/rescue/mount -t zfs abz2pop/dst /tmp/zold") == 0, "mount");
	keep = open("/tmp/zold/file", O_RDWR);
	fd = open("/tmp/zold/unlinked", O_RDONLY);
	CHECK(keep >= 0 && fd >= 0, "%s", strerror(errno));
	CHECK(shell("echo local > /tmp/zold/local && echo changed > /tmp/zold/file") == 0, "local");
	CHECK(shell("/rescue/mount -t zfs abz2pop/src /tmp/zsrc && echo two > /tmp/zsrc/file && "
	    "/rescue/rm /tmp/zsrc/unlinked && echo new > /tmp/zsrc/new && "
	    "/rescue/umount /tmp/zsrc && /rescue/zfs snapshot abz2pop/src@b") == 0, "the source");
	CHECK(shell("/rescue/zfs send -i @a abz2pop/src@b | /rescue/zfs receive -F abz2pop/dst") == 0,
	    "the incremental stream into a mounted dataset");
	CHECK(pread(keep, buf, 4, 0) == 4 && memcmp(buf, "two\n", 4) == 0, "the open file: %.4s", buf);
	CHECK(stat("/tmp/zold/local", &st) == -1 && errno == ENOENT, "the local file stays");
	CHECK(stat("/tmp/zold/new", &st) == 0, "the new file: %s", strerror(errno));
	CHECK(stat("/tmp/zold/unlinked", &st) == -1 && errno == ENOENT, "the removed name stays");
	/* The descriptor on the file removed on the sender: an error or its data, no panic. */
	(void)pread(fd, buf, 4, 0);
	close(fd);
	close(keep);
	CHECK(shell("echo works > /tmp/zold/after && /rescue/test \"$(/rescue/cat /tmp/zold/after)\" "
	    "= works") == 0, "writing after");
	/* A full stream over a mounted dataset, which has the received contents. */
	CHECK(shell("/rescue/zfs destroy abz2pop/dst@b && /rescue/zfs destroy abz2pop/dst@a") == 0,
	    "the snapshots");
	CHECK(shell("/rescue/zfs send abz2pop/src@b | /rescue/zfs receive -F abz2pop/dst") == 0,
	    "a full stream into a mounted dataset");
	/* As FreeBSD's libzfs does for a new file system's stream, it unmounted the dataset. */
	CHECK(shell("/rescue/mount -t zfs abz2pop/dst /tmp/zold") == 0, "mount again");
	CHECK(shell("/rescue/test \"$(/rescue/cat /tmp/zold/file)\" = two && "
	    "/rescue/test ! -e /tmp/zold/after") == 0, "what the full stream has");
	CHECK(shell("/rescue/umount /tmp/zold") == 0, "unmount");
	ZFS("destroy", "-r", "abz2pop/dst", NULL, NULL, NULL);
	ZFS("destroy", "-r", "abz2pop/src", NULL, NULL, NULL);
	ZFS("destroy", "-r", "abz2pop/life2", NULL, NULL, NULL);
	CHECK(shell("/rescue/rmdir /tmp/zlife /tmp/zsrc /tmp/zold") == 0, "rmdir");
	ZPOOL("export", "abz2pop", NULL, NULL, NULL, NULL);
	printf("kld: a mounted dataset lives\n");
}

/*
 * A file left open and mapped across a forced unmount of a dataset (docs/storage/zfs.md §14),
 * answering as FreeBSD 15.1's does (tests/corpus/zfs/z2/doomed/zfs.txt): descriptors `EBADF` or
 * `ENXIO`, the mapping plain memory whose pages the unmount zeroed unless they had been stored
 * to. The mapping and the descriptor stay, for `zfs_doomed_after`, once the module is unloaded.
 */
static volatile unsigned char *doomed_map;
static int doomed_fd = -1;

static void
zfs_doomed(void)
{
	static const struct {
		const char *what;
		long want;
		int err;
	} probes[] = {
		{ "fstat", -1, EBADF }, { "fstatfs", -1, EBADF }, { "read", -1, ENXIO },
		{ "pread", -1, ENXIO }, { "write", -1, ENXIO }, { "msync", 0, 0 },
		{ "touch page 0 (read before)", 0, 0 }, { "touch page 1 (never touched)", 0, 0 },
		{ "touch page 2 (written before)", 'w', 0 }, { "store page 0", 0, 0 },
		{ "store page 1", 0, 0 }, { "fsync", 0, 0 }, { "lseek end", -1, EBADF },
		{ "ftruncate", -1, EBADF }, { "mmap again", -1, ENOENT },
	};
	const long pg = getpagesize();
	static unsigned char buf[3 * 4096];
	struct statfs sf;
	struct stat st;
	char b[16] = "x";
	unsigned i;
	int fd, status;

	CHECK(pg == 4096, "page size");
	ZPOOL("import", "-fN", "-ocachefile=none", "abz2pop", NULL, NULL);
	ZFS("create", "-omountpoint=legacy", "abz2pop/doom", NULL, NULL, NULL);
	CHECK(shell("/rescue/mkdir /tmp/zdoom && /rescue/mount -t zfs abz2pop/doom /tmp/zdoom") == 0,
	    "mount");
	fd = open("/tmp/zdoom/f", O_RDWR | O_CREAT, 0644);
	memset(buf, 'a', sizeof(buf));
	CHECK(fd >= 0 && write(fd, buf, sizeof(buf)) == (ssize_t)sizeof(buf) && fsync(fd) == 0,
	    "%s", strerror(errno));
	close(fd);
	/* Fresh pages: the file read back only through the mapping. */
	CHECK(shell("/rescue/umount /tmp/zdoom && /rescue/mount -t zfs abz2pop/doom /tmp/zdoom") == 0,
	    "remount");
	doomed_fd = open("/tmp/zdoom/f", O_RDWR);
	CHECK(doomed_fd >= 0, "%s", strerror(errno));
	doomed_map = mmap(NULL, 3 * pg, PROT_READ | PROT_WRITE, MAP_SHARED, doomed_fd, 0);
	CHECK(doomed_map != MAP_FAILED && doomed_map[0] == 'a', "page 0 before");
	doomed_map[2 * pg] = 'w';
	/* What a reboot leaves: data written and not synced, the unmount forced, as `unmount_all`. */
	CHECK(shell("echo kept > /tmp/zdoom/g") == 0, "write");
	CHECK(unmount("/tmp/zdoom", MNT_FORCE) == 0, "umount -f: %s", strerror(errno));
	for (i = 0; i < sizeof(probes) / sizeof(probes[0]); i++) {
		pid_t pid = fork();

		if (pid == 0) {
			long r = 0;

			errno = 0;
			switch (i) {
			case 0: r = fstat(doomed_fd, &st); break;
			case 1: r = fstatfs(doomed_fd, &sf); break;
			case 2: r = read(doomed_fd, b, 1); break;
			case 3: r = pread(doomed_fd, b, 1, 0); break;
			case 4: r = write(doomed_fd, b, 1); break;
			case 5: r = msync((void *)doomed_map, 3 * pg, MS_SYNC); break;
			case 6: r = doomed_map[0]; break;
			case 7: r = doomed_map[pg]; break;
			case 8: r = doomed_map[2 * pg]; break;
			case 9: doomed_map[0] = 'y'; break;
			case 10: doomed_map[pg] = 'y'; break;
			case 11: r = fsync(doomed_fd); break;
			case 12: r = lseek(doomed_fd, 0, SEEK_END); break;
			case 13: r = ftruncate(doomed_fd, 0); break;
			case 14: r = (long)mmap(NULL, pg, PROT_READ, MAP_SHARED, doomed_fd, 0) ==
			    (long)MAP_FAILED ? -1 : 0; break;
			}
			if (r != probes[i].want || (r < 0 && errno != probes[i].err)) {
				printf("kld: doomed %s: %ld, errno %d\n", probes[i].what, r, errno);
				_exit(1);
			}
			_exit(0);
		}
		CHECK(waitpid(pid, &status, 0) == pid && WIFEXITED(status) && WEXITSTATUS(status) == 0,
		    "%s: status %#x", probes[i].what, status);
	}
	/* In the process that mapped it: the children's stores (shared) are here. */
	CHECK(doomed_map[0] == 'y' && doomed_map[pg] == 'y' && doomed_map[2 * pg] == 'w',
	    "in place: %d %d %d", doomed_map[0], doomed_map[pg], doomed_map[2 * pg]);
	doomed_map[pg] = 'z';
	CHECK(doomed_map[pg] == 'z', "stored");
	/* The pool, without a clean export first, is as the unmount left it. */
	ZPOOL("export", "abz2pop", NULL, NULL, NULL, NULL);
	ZPOOL("import", "-fN", "-ocachefile=none", "abz2pop", NULL, NULL);
	CHECK(shell("/rescue/mount -t zfs abz2pop/doom /tmp/zdoom") == 0, "mount again");
	CHECK(shell("/rescue/test \"$(/rescue/cat /tmp/zdoom/g)\" = kept") == 0,
	    "what was written before the forced unmount");
	CHECK(shell("/rescue/umount /tmp/zdoom") == 0, "unmount");
	ZFS("destroy", "abz2pop/doom", NULL, NULL, NULL, NULL);
	CHECK(shell("/rescue/rmdir /tmp/zdoom") == 0, "rmdir");
	ZPOOL("export", "abz2pop", NULL, NULL, NULL, NULL);
	printf("kld: a file doomed by a forced unmount answers as FreeBSD's\n");
}

/* The same file after the module is unloaded: still plain memory, and the descriptor dead. */
static void
zfs_doomed_after(void)
{
	char b[1];
	struct stat st;

	if (doomed_fd < 0)
		return;
	CHECK(doomed_map[0] == 'y' && doomed_map[4096] == 'z' && doomed_map[8192] == 'w',
	    "the mapping after the unload: %d %d %d", doomed_map[0], doomed_map[4096],
	    doomed_map[8192]);
	doomed_map[4096] = 'q';
	CHECK(doomed_map[4096] == 'q', "a store");
	FAILS(fstat(doomed_fd, &st), EBADF);
	FAILS(read(doomed_fd, b, 1), ENXIO);
	CHECK(munmap((void *)doomed_map, 3 * 4096) == 0, "%s", strerror(errno));
	CHECK(close(doomed_fd) == 0, "%s", strerror(errno));
	printf("kld: a file doomed by a forced unmount outlives the module\n");
}

/*
 * Hogs, one after another, that take memory until the kernel kills them (no swap), in a process
 * group of their own: hogs_stop ends them all. The killer takes the process with the most
 * memory, a hog.
 */
static pid_t
hogs_start(void)
{
	const size_t chunk = 4 << 20;
	int status;
	pid_t pid = fork();

	if (pid != 0) {
		CHECK(pid > 0 && (setpgid(pid, pid) == 0 || errno == EACCES), "hogs: %s",
		    strerror(errno));
		return (pid);
	}
	(void)setpgid(0, 0);
	for (;;) {
		pid_t hog = fork();

		if (hog == 0) {
			for (;;) {
				char *p = mmap(NULL, chunk, PROT_READ | PROT_WRITE,
				    MAP_ANON | MAP_PRIVATE, -1, 0);

				if (p == MAP_FAILED)
					_exit(1);
				memset(p, 1, chunk);
			}
		}
		if (hog < 0 || waitpid(hog, &status, 0) != hog)
			_exit(2);
		usleep(200000);
	}
}

static void
hogs_stop(pid_t pid)
{
	int status;

	CHECK(killpg(pid, SIGKILL) == 0, "%s", strerror(errno));
	CHECK(waitpid(pid, &status, 0) == pid && WIFSIGNALED(status), "the hogs ended: %#x",
	    status);
}

/* fsx with `args` on /tmp/zmnt, its own files in /tmp; the pages its pager filled. */
static uint64_t
zfs_fsx_run(const char *args)
{
	struct timespec t0, t1;
	uint64_t filled = number("vm.stats.vm.v_vnodepgsin");
	char cmd[400];

	snprintf(cmd, sizeof(cmd), "cd /tmp/zmnt && /usr/tests/fsx/fsx -q %s -P /tmp fsxdata "
	    ">/tmp/fsx.out 2>&1; r=$?; [ $r = 0 ] || /rescue/tail -c 1200 /tmp/fsx.out; "
	    "exit $r", args);
	clock_gettime(CLOCK_MONOTONIC, &t0);
	CHECK(shell(cmd) == 0, "fsx %s on a dataset", args);
	clock_gettime(CLOCK_MONOTONIC, &t1);
	filled = number("vm.stats.vm.v_vnodepgsin") - filled;
	printf("kld: fsx %s: %jd s, %ju pages filled\n", args,
	    (intmax_t)(t1.tv_sec - t0.tv_sec), (uintmax_t)filled);
	return (filled);
}

/* Whether the longest seed runs under pressure: always on amd64, on request elsewhere. */
static int
zfs_fsx_long(void)
{
	char v[16];

#ifdef __amd64__
	(void)v;
	return (1);
#else
	return (kenv(KENV_GET, "abyss.test.zfs_fsx_long", v, sizeof(v)) > 0);
#endif
}

/*
 * FreeBSD's fsx on a writable dataset, mapped reads and writes on, with the seeds and counts of
 * FreeBSD's recorded run (tests/corpus/zfs/z2/fsx.txt). On a small guest they run again while
 * hogs take its memory, the longest there only, on amd64: the page daemon then takes the file's pages,
 * and the cache gives memory up. (zfs_mapped_large has dirty pages taken.)
 */
static void
zfs_fsx(void)
{
	static const char *const runs[] = { "-N 20000 -S 7", "-N 100000 -S 1", "-N 100000 -S 2",
	    "-N 100000 -S 3" };
	uint64_t calm = 0, pressed = 0;
	size_t i, n = nitems(runs);
	pid_t hogs;

#ifdef __aarch64__
	/* Emulated, the small guest has time for two, twice; the larger one runs them all. */
	if (small_guest())
		n = 2;
#endif
	ZPOOL("import", "-fN", "-ocachefile=none", "abz2pop", NULL, NULL);
	CHECK(shell("/rescue/mount -t zfs abz2pop /tmp/zmnt") == 0, "read-write mount");
	for (i = 0; i < n; i++)
		calm += zfs_fsx_run(runs[i]);
	if (small_guest()) {
		hogs = hogs_start();
		for (i = 0; i < n; i++)
			pressed += zfs_fsx_run(runs[i]);
		/*
		 * Emulated aarch64 outlasts the case's time (about 45 minutes with the hogs): it
		 * runs only when asked to, with the case's time lengthened (ABYSS_BOOT_SECS).
		 */
		if (zfs_fsx_long())
			(void)zfs_fsx_run("-N 1000000 -S 6");
		hogs_stop(hogs);
		CHECK(pressed > calm, "no page was taken and filled again: %ju calm, %ju pressed",
		    (uintmax_t)calm, (uintmax_t)pressed);
		printf("kld: fsx on a dataset under memory pressure\n");
	}
	CHECK(shell("/rescue/umount /tmp/zmnt") == 0, "unmount");
	ZPOOL("scrub", "-w", "abz2pop", NULL, NULL, NULL);
	ZPOOL("export", "abz2pop", NULL, NULL, NULL, NULL);
	printf("kld: fsx on a dataset as on FreeBSD\n");
}

#define	LARGE_PAGES ((640ul << 20) / 4096)

/*
 * Every page of `path`, a new file larger than the guest's memory, stored to through a shared
 * mapping: the page daemon must have pages written back to have any to give, or the kernel
 * kills the process that does it. Every page reads back as stored.
 */
static void
store_large(const char *path)
{
	struct timespec t0, t1;
	uint64_t *m, put = number("vm.stats.vm.v_vnodepgsout");
	size_t i, bad;
	int fd, status;
	pid_t pid;

	clock_gettime(CLOCK_MONOTONIC, &t0);
	pid = fork();
	if (pid == 0) {
		fd = open(path, O_RDWR | O_CREAT | O_EXCL, 0644);
		if (fd < 0 || ftruncate(fd, (off_t)(LARGE_PAGES * 4096)) != 0)
			_exit(1);
		m = mmap(NULL, LARGE_PAGES * 4096, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
		if (m == MAP_FAILED)
			_exit(2);
		for (i = 0; i < LARGE_PAGES; i++)
			m[i * 512 + i % 512] = i + 1;
		for (i = bad = 0; i < LARGE_PAGES; i++)
			bad += m[i * 512 + i % 512] != i + 1;
		_exit(bad == 0 ? 0 : 3);
	}
	CHECK(waitpid(pid, &status, 0) == pid && status == 0,
	    "%s, a mapping larger than memory: status %#x", path, status);
	clock_gettime(CLOCK_MONOTONIC, &t1);
	put = number("vm.stats.vm.v_vnodepgsout") - put;
	printf("kld: %s: %lu pages stored through a mapping in %jd s, %ju written back "
	    "meanwhile\n", path, LARGE_PAGES, (intmax_t)(t1.tv_sec - t0.tv_sec),
	    (uintmax_t)put);
}

static void
read_large(const char *path)
{
	static uint64_t page[512];
	size_t i, bad;
	int fd = open(path, O_RDONLY);

	for (i = bad = 0; i < LARGE_PAGES; i++)
		bad += read(fd, page, sizeof(page)) != (ssize_t)sizeof(page) ||
		    page[i % 512] != i + 1;
	CHECK(fd >= 0 && bad == 0, "%s: %zu pages are not as stored", path, bad);
	close(fd);
}

/*
 * Mappings larger than memory on UFS (the small guest's scratch disk), whose writes the laundry starts,
 * and on a dataset, whose writes it waits for (zfs_putpages); the dataset's read again after an
 * export and an import.
 */
static void
zfs_mapped_large(void)
{
	char command[64], disk[16];
	struct statfs sf;

	if (!small_guest())
		return;
	/* The scratch disk zfs_pool() made a file system on; /tmp is a tmpfs by now. */
	CHECK(find_disk(1536 << 20, disk, sizeof(disk)), "no scratch disk");
	snprintf(command, sizeof(command), "/rescue/mount /dev/%s /tmp/zmnt", disk);
	CHECK(shell(command) == 0, "the scratch disk");
	CHECK(statfs("/tmp/zmnt", &sf) == 0 && strcmp(sf.f_fstypename, "ufs") == 0, "not UFS");
	store_large("/tmp/zmnt/large");
	read_large("/tmp/zmnt/large");
	CHECK(unlink("/tmp/zmnt/large") == 0, "%s", strerror(errno));
	CHECK(shell("/rescue/umount /tmp/zmnt") == 0, "unmount");
	ZPOOL("import", "-fN", "-ocachefile=none", "abz2pop", NULL, NULL);
	CHECK(shell("/rescue/zfs create -o compression=lz4 -o mountpoint=legacy abz2pop/large && "
	    "/rescue/mount -t zfs abz2pop/large /tmp/zmnt") == 0, "a dataset");
	store_large("/tmp/zmnt/large");
	CHECK(shell("/rescue/umount /tmp/zmnt") == 0, "unmount");
	ZPOOL("export", "abz2pop", NULL, NULL, NULL, NULL);
	ZPOOL("import", "-fN", "-ocachefile=none", "abz2pop", NULL, NULL);
	CHECK(shell("/rescue/mount -t zfs abz2pop/large /tmp/zmnt") == 0, "mount");
	read_large("/tmp/zmnt/large");
	CHECK(shell("/rescue/umount /tmp/zmnt") == 0, "unmount");
	ZFS("destroy", "abz2pop/large", NULL, NULL, NULL, NULL);
	ZPOOL("export", "abz2pop", NULL, NULL, NULL, NULL);
	printf("kld: mappings of files larger than memory, on UFS and a dataset\n");
}

/*
 * The speed record (docs/storage/zfs.md §13, recorded and not gated): sequential and small-file work
 * on a mounted dataset, the same function as tests/zfs/speed-main.c runs on FreeBSD.
 */
static void
zfs_speed_record(void)
{
	ZPOOL("import", "-fN", "-ocachefile=none", "abz2pop", NULL, NULL);
	CHECK(shell("/rescue/mount -t zfs abz2pop /tmp/zmnt") == 0, "mount");
	CHECK(zfs_speed("/tmp/zmnt", "AbyssBSD") == 0, "the speed record: %s", strerror(errno));
	CHECK(shell("/rescue/umount /tmp/zmnt") == 0, "unmount");
	ZPOOL("export", "abz2pop", NULL, NULL, NULL, NULL);
}

/*
 * Mounts (docs/storage/zfs.md §8.2): FreeBSD's populated pool, imported read-only and
 * writable, and its pool with an intent log left to replay, which mounts on a read-only
 * import, replaying nothing, and replays on a writable one (step 7.6).
 */
static void
zfs_mounts(int id)
{
	zfs_mount_one("abz2pop", "-oreadonly=on", id);
	zfs_mount_one("abz2pop", "-oreadonly=off", id);
	zfs_mount_one("abz2zil", "-oreadonly=on", id);
	zfs_listing();
	zfs_writes();
	zfs_replayed();
	zfs_lists();
	zfs_xattrs();
	zfs_mapped();
	zfs_cloned();
	zfs_log_clones();
	zfs_sendfile();
	zfs_rollback();
	zfs_snapshots();
	zfs_life();
	zfs_doomed();
	zfs_fsx();
	zfs_mapped_large();
	zfs_speed_record();
	CHECK(rmdir("/tmp/zmnt") == 0, "%s", strerror(errno));
	printf("kld: zfs datasets mount\n");
}

/* A file of `len` bytes. */
static void
write_file(const char *path, const void *data, size_t len)
{
	int fd = open(path, O_WRONLY | O_CREAT | O_TRUNC, 0600);

	CHECK(fd >= 0 && write(fd, data, len) == (ssize_t)len && close(fd) == 0, "%s: %s", path,
	    strerror(errno));
}

/* The MD5 sum of a file is `sum`. */
static void
sum_is(const char *path, const char *sum)
{
	static char out[128];
	char *argv[] = { __DECONST(char *, "/rescue/md5"), __DECONST(char *, "-q"),
	    __DECONST(char *, path), NULL };
	int status = run(argv, out, sizeof(out));

	CHECK(status == 0 && strncmp(out, sum, 32) == 0, "%s: %d, %.40s, not %s", path, status, out,
	    sum);
}

/* The MD5 sum of a file is the one the file `sumfile` holds. */
static void
sum_same(const char *path, const char *sumfile)
{
	static char want[64];
	ssize_t n;
	int fd = open(sumfile, O_RDONLY);

	n = fd >= 0 ? read(fd, want, 32) : -1;
	CHECK(n == 32, "%s", sumfile);
	if (fd >= 0)
		close(fd);
	want[n == 32 ? 32 : 0] = '\0';
	sum_is(path, want);
}

/*
 * Encryption (docs/storage/zfs.md §11). FreeBSD 15.2's pool abz3enc (tests/corpus/zfs/z3) holds an
 * `aes-256-gcm` and an `aes-128-ccm` dataset under one raw key: a read of each, a key that is
 * wrong, a key that is not loaded. Then datasets of ours, one of each mode and a passphrase's, are
 * written, remounted after their keys were unloaded, rekeyed, scrubbed and sent raw; with
 * abyss.test.zfs_keep=enc the pool stays on the blank disk for FreeBSD to read.
 */
static void
zfs_encrypted(void)
{
	static unsigned char key[32], wrong[32];
	char command[320], disk[16], node[32], value[8];
	int i, keep;

	for (i = 0; i < 32; i++) {
		key[i] = (unsigned char)i;
		wrong[i] = (unsigned char)(255 - i);
	}
	write_file("/tmp/enc.key", key, sizeof(key));
	write_file("/tmp/wrong.key", wrong, sizeof(wrong));
	write_file("/tmp/pass.key", "a passphrase\n", 13);
	(void)mkdir("/tmp/zmnt", 0755);

	/* What FreeBSD made. */
	ZPOOL("import", "-fN", "-ocachefile=none", "abz3enc", NULL, NULL);
	ZFS("get", "-Hovalue", "keystatus", "abz3enc/gcm", NULL, NULL);
	CHECK(strcmp(zfs_out, "unavailable\n") == 0, "keystatus %s", zfs_out);
	zfs_fails_saying("/rescue/mount -t zfs abz3enc/gcm /tmp/zmnt 2>&1", "");
	zfs_fails_saying("/rescue/zfs load-key -L file:///tmp/wrong.key abz3enc/gcm 2>&1",
	    "Incorrect key");
	ZFS("load-key", "-L", "file:///tmp/enc.key", "abz3enc/gcm", NULL, NULL);
	ZFS("load-key", "-L", "file:///tmp/enc.key", "abz3enc/ccm", NULL, NULL);
	ZFS("get", "-Hovalue", "keystatus", "abz3enc/gcm", NULL, NULL);
	CHECK(strcmp(zfs_out, "available\n") == 0, "keystatus %s", zfs_out);
	CHECK(shell("/rescue/mount -t zfs abz3enc/gcm /tmp/zmnt") == 0, "mount gcm");
	sum_is("/tmp/zmnt/text", "eb774d9f10a3b2bd3ea3f8eeda8c14c4");
	sum_is("/tmp/zmnt/random", "3f8b9872941fabacb441fde915872467");
	sum_is("/tmp/zmnt/d/f", "c76472ba190d1b56c59c51b6295e0677");
	CHECK(shell("/rescue/umount /tmp/zmnt") == 0, "unmount");
	CHECK(shell("/rescue/mount -t zfs abz3enc/ccm /tmp/zmnt") == 0, "mount ccm");
	sum_is("/tmp/zmnt/text", "c53a299319a7a1385b8ff4efc422b95b");
	CHECK(shell("/rescue/umount /tmp/zmnt") == 0, "unmount");
	ZFS("unload-key", "abz3enc/gcm", NULL, NULL, NULL, NULL);
	ZFS("get", "-Hovalue", "keystatus", "abz3enc/gcm", NULL, NULL);
	CHECK(strcmp(zfs_out, "unavailable\n") == 0, "keystatus %s", zfs_out);
	/* A scrub needs no key: it checks the blocks as they are. */
	ZPOOL("scrub", "-w", "abz3enc", NULL, NULL, NULL);
	ZPOOL("status", "abz3enc", NULL, NULL, NULL, NULL);
	SAYS("with 0 errors");
	ZPOOL("export", "abz3enc", NULL, NULL, NULL, NULL);

	/* What is made here. */
	keep = kenv(KENV_GET, "abyss.test.zfs_keep", value, sizeof(value)) > 0 &&
	    strcmp(value, "enc") == 0;
	CHECK(find_disk(192 << 20, disk, sizeof(disk)), "no blank disk");
	snprintf(node, sizeof(node), "/dev/%s", disk);
	ZPOOL("create", "-m", "none", "abzenc", node, NULL);
	ZFS("create", "-oencryption=aes-256-gcm", "-okeyformat=raw",
	    "-okeylocation=file:///tmp/enc.key", "abzenc/gcm", NULL);
	ZFS("create", "-oencryption=aes-128-ccm", "-okeyformat=raw",
	    "-okeylocation=file:///tmp/enc.key", "abzenc/ccm", NULL);
	ZFS("create", "-oencryption=aes-256-gcm", "-okeyformat=passphrase", "-opbkdf2iters=100000",
	    "-okeylocation=file:///tmp/pass.key", "abzenc/pass");
	ZFS("get", "-Hovalue", "encryption", "abzenc/ccm", NULL, NULL);
	CHECK(strcmp(zfs_out, "aes-128-ccm\n") == 0, "encryption %s", zfs_out);
	for (i = 0; i < 3; i++) {
		static const char *const set[] = { "abzenc/gcm", "abzenc/ccm", "abzenc/pass" };
		static const char *const keyed[] = { "file:///tmp/enc.key", "file:///tmp/enc.key",
		    "file:///tmp/pass.key" };

		snprintf(command, sizeof(command), "/rescue/mount -t zfs %s /tmp/zmnt", set[i]);
		CHECK(shell(command) == 0, "%s", command);
		CHECK(shell("cd /tmp/zmnt && /rescue/mkdir d && "
		    "/rescue/dd if=/dev/random of=random bs=64k count=20 status=none && "
		    "n=0; while [ $n -lt 150 ]; do /rescue/echo file$n >d/f$n; n=$((n+1)); done; "
		    "/rescue/ln -s random link; /rescue/chmod 600 random") == 0, "files");
		(void)zfs_fsx_run("-N 20000 -S 7");
		snprintf(command, sizeof(command), "/rescue/md5 -q /tmp/zmnt/random >/tmp/sum%d; /rescue/cat /tmp/sum%d", i, i);
		CHECK(shell(command) == 0, "md5");
		CHECK(shell("/rescue/umount /tmp/zmnt") == 0, "unmount");
		ZFS("unload-key", set[i], NULL, NULL, NULL, NULL);
		snprintf(command, sizeof(command), "/rescue/mount -t zfs %s /tmp/zmnt 2>&1", set[i]);
		zfs_fails_saying(command, "");
		ZFS("load-key", "-L", keyed[i], set[i], NULL, NULL);
		snprintf(command, sizeof(command), "/rescue/mount -t zfs %s /tmp/zmnt", set[i]);
		CHECK(shell(command) == 0, "%s", command);
		snprintf(command, sizeof(command), "/tmp/sum%d", i);
		sum_same("/tmp/zmnt/random", command);
		CHECK(shell("/rescue/umount /tmp/zmnt") == 0, "unmount");
	}
	/* The passphrase becomes a raw key; the data stays. */
	ZFS("change-key", "-okeyformat=raw", "-okeylocation=file:///tmp/enc.key", "abzenc/pass",
	    NULL, NULL);
	ZFS("unload-key", "abzenc/pass", NULL, NULL, NULL, NULL);
	ZFS("load-key", "abzenc/pass", NULL, NULL, NULL, NULL);
	CHECK(shell("/rescue/mount -t zfs abzenc/pass /tmp/zmnt && /rescue/test -s /tmp/zmnt/random "
	    "&& /rescue/umount /tmp/zmnt") == 0, "rekeyed");
	ZPOOL("scrub", "-w", "abzenc", NULL, NULL, NULL);
	ZPOOL("status", "abzenc", NULL, NULL, NULL, NULL);
	SAYS("with 0 errors");
	/* Raw: the blocks leave as they are, and need the key at the other end. */
	ZFS("snapshot", "abzenc/gcm@one", NULL, NULL, NULL, NULL);
	CHECK(shell("/rescue/zfs send -w abzenc/gcm@one | /rescue/zfs receive abzenc/raw") == 0,
	    "raw send");
	ZFS("get", "-Hovalue", "keystatus", "abzenc/raw", NULL, NULL);
	CHECK(strcmp(zfs_out, "unavailable\n") == 0, "keystatus %s", zfs_out);
	ZFS("load-key", "-L", "file:///tmp/enc.key", "abzenc/raw", NULL, NULL);
	CHECK(shell("/rescue/mount -t zfs abzenc/raw /tmp/zmnt") == 0, "raw receive");
	sum_same("/tmp/zmnt/random", "/tmp/sum0");
	CHECK(shell("/rescue/umount /tmp/zmnt") == 0, "unmount");
	for (i = 0; i < 3; i++)
		(void)unlink(i == 0 ? "/tmp/sum0" : i == 1 ? "/tmp/sum1" : "/tmp/sum2");
	if (keep) {
		ZPOOL("export", "abzenc", NULL, NULL, NULL, NULL);
		printf("kld: zfs encrypted pool left on %s\n", node);
	} else {
		ZPOOL("destroy", "abzenc", NULL, NULL, NULL, NULL);
	}
	printf("kld: zfs encryption\n");
}


/* The streams disk's slots (xtask's `zfs_disks`): 2 MiB each. */
enum { STREAM_COMPRESSED, STREAM_CUT, STREAM_FULL, STREAM_INCR, STREAM_RAW, STREAM_REPL };

/* `zfs receive` of the stream in `slot` of disk `dev`, with `args`; the exit status. */
static int
receive_stream(const char *dev, int slot, const char *args)
{
	char command[256];

	snprintf(command, sizeof(command),
	    "/rescue/dd if=/dev/%s bs=2m skip=%d count=1 status=none | /rescue/zfs receive %s 2>&1",
	    dev, slot, args);
	return (shell(command));
}

/* What the `src` dataset of FreeBSD's streams holds after `@two` (and `full` after both). */
static void
streams_two(const char *dir)
{
	char path[128];

	snprintf(path, sizeof(path), "%s/text", dir);
	sum_is(path, "c44cd048776506c3cfbf941684aff1fd");
	snprintf(path, sizeof(path), "%s/random", dir);
	sum_is(path, "d27db6ab6269e017f8d9557b521a815d");
	snprintf(path, sizeof(path), "%s/holes", dir);
	sum_is(path, "d80d31242315838061aa8825f37cf635");
	snprintf(path, sizeof(path), "%s/dir/added", dir);
	sum_is(path, "2832e21254f4d3b0ed755a827d07ce58");
}

/* What it holds at `@one`. */
static void
streams_one(const char *dir)
{
	char path[128];

	snprintf(path, sizeof(path), "%s/text", dir);
	sum_is(path, "676ad5754bcdec2a27ebe6bc1799845f");
	snprintf(path, sizeof(path), "%s/random", dir);
	sum_is(path, "d27db6ab6269e017f8d9557b521a815d");
	snprintf(path, sizeof(path), "%s/holes", dir);
	sum_is(path, "d80d31242315838061aa8825f37cf635");
}

/*
 * Clones, promotion, send and receive (docs/storage/zfs.md §9.2): the streams FreeBSD made
 * (`tests/corpus/zfs/z3/streams`, on a disk of their own) received here (full, incremental,
 * compressed, replicated, raw and encrypted, a cut one refused), a stream of ours cut and
 * resumed, and a clone promoted.
 */
static void
zfs_streams(void)
{
	char command[256], disk[16], dev[16], node[32], token[512];
	struct stat st;
	int n;

	CHECK(find_disk(12 << 20, dev, sizeof(dev)), "no streams disk");
	CHECK(find_disk(192 << 20, disk, sizeof(disk)), "no blank disk");
	snprintf(node, sizeof(node), "/dev/%s", disk);
	(void)mkdir("/tmp/zmnt", 0755);
	(void)mkdir("/tmp/zchild", 0755);
	ZPOOL("create", "-f", "-mnone", "abzs", node, NULL);

	/* A full stream, then the increment. */
	CHECK(receive_stream(dev, STREAM_FULL, "-u abzs/full") == 0, "full");
	CHECK(receive_stream(dev, STREAM_INCR, "-u abzs/full") == 0, "incremental");
	ZFS("list", "-Honame", "-t", "snapshot", "-r", "abzs/full");
	CHECK(strcmp(zfs_out, "abzs/full@one\nabzs/full@two\n") == 0, "snapshots %s", zfs_out);
	CHECK(shell("/rescue/mount -t zfs abzs/full /tmp/zmnt") == 0, "mount");
	streams_two("/tmp/zmnt");
	CHECK(stat("/tmp/zmnt/dir/fifo", &st) == 0 && S_ISFIFO(st.st_mode), "the fifo");
	CHECK(stat("/tmp/zmnt/holes", &st) == 0 && st.st_size == 2 << 20 && st.st_blocks < 1024,
	    "holes: %jd bytes %jd blocks", (intmax_t)st.st_size, (intmax_t)st.st_blocks);
	/* The snapshot it carried shows the first state, through `.zfs`. */
	streams_one("/tmp/zmnt/.zfs/snapshot/one");
	CHECK(shell("/rescue/umount /tmp/zmnt") == 0, "unmount");
	/* An increment needs its base. */
	CHECK(receive_stream(dev, STREAM_INCR, "-u abzs/nobase") != 0, "an increment without a base");

	/* A stream cut short is refused and leaves nothing. */
	CHECK(receive_stream(dev, STREAM_CUT, "-u abzs/cut") != 0, "a cut stream");
	CHECK(shell("/rescue/zfs list abzs/cut >/dev/null 2>&1") != 0, "nothing left of it");
	/* Resumable, FreeBSD's cut stream: a token is left. */
	CHECK(receive_stream(dev, STREAM_CUT, "-s -u abzs/res") != 0, "a cut stream, resumable");
	ZFS("get", "-Hovalue", "receive_resume_token", "abzs/res", NULL, NULL);
	CHECK(zfs_out[0] != '-' && zfs_out[0] != '\0', "a resume token: %s", zfs_out);
	ZFS("receive", "-A", "abzs/res", NULL, NULL, NULL);

	/* Compressed blocks sent as they are. */
	CHECK(receive_stream(dev, STREAM_COMPRESSED, "-u abzs/comp") == 0, "compressed");
	CHECK(shell("/rescue/mount -t zfs abzs/comp /tmp/zmnt") == 0, "mount");
	streams_one("/tmp/zmnt");
	CHECK(shell("/rescue/umount /tmp/zmnt") == 0, "unmount");

	/* A replication stream: the datasets and their snapshots. */
	CHECK(receive_stream(dev, STREAM_REPL, "-u -d abzs") == 0, "replication");
	ZFS("list", "-Honame", "-tall", "-r", "abzs/src", NULL);
	CHECK(strcmp(zfs_out, "abzs/src\nabzs/src@one\nabzs/src@two\nabzs/src@three\n"
	    "abzs/src/child\nabzs/src/child@three\n") == 0, "replicated: %s", zfs_out);
	CHECK(shell("/rescue/mount -t zfs abzs/src /tmp/zmnt && "
	    "/rescue/mount -t zfs abzs/src/child /tmp/zchild") == 0, "mount");
	streams_two("/tmp/zmnt");
	sum_is("/tmp/zchild/f", "9930ef772ac6cf2f557106341c52eb91");
	CHECK(shell("/rescue/umount /tmp/zchild && /rescue/umount /tmp/zmnt") == 0, "unmount");

	/* A raw stream of an encrypted dataset: the key loads after. */
	CHECK(receive_stream(dev, STREAM_RAW, "abzs/raw") == 0, "raw");
	ZFS("get", "-Hovalue", "keystatus", "abzs/raw", NULL, NULL);
	CHECK(strcmp(zfs_out, "unavailable\n") == 0, "keystatus %s", zfs_out);
	ZFS("load-key", "-L", "file:///tmp/enc.key", "abzs/raw", NULL, NULL);
	CHECK(shell("/rescue/mount -t zfs abzs/raw /tmp/zmnt") == 0, "mount raw");
	sum_is("/tmp/zmnt/text", "eb774d9f10a3b2bd3ea3f8eeda8c14c4");
	sum_is("/tmp/zmnt/random", "3f8b9872941fabacb441fde915872467");
	CHECK(shell("/rescue/umount /tmp/zmnt") == 0, "unmount");

	/* A replication send holds its snapshots through a second open of the control device. */
	CHECK(shell("/rescue/zfs send -R abzs/src@three >/dev/null") == 0, "send -R");
	/*
	 * Streams of ours for FreeBSD to receive (tests/zfs/exchange.sh streams): over the slots of
	 * the disk they were read from, with abyss.test.zfs_keep=streams.
	 */
	if (kenv(KENV_GET, "abyss.test.zfs_keep", token, sizeof(token)) > 0 &&
	    strcmp(token, "streams") == 0) {
		static const struct {
			int slot;
			const char *send;
		} ours[] = {
			{ STREAM_FULL, "send abzs/full@one" },
			{ STREAM_INCR, "send -i @one abzs/full@two" },
			{ STREAM_COMPRESSED, "send -c abzs/comp@one" },
			{ STREAM_REPL, "send -R abzs/src@three" },
			{ STREAM_RAW, "send -w abzs/raw@one" },
		};
		size_t i;

		ZFS("list", "-Honame", "-tsnapshot", "abzs/raw", NULL, NULL);
		CHECK(strcmp(zfs_out, "abzs/raw@one\n") == 0, "the raw snapshot: %s", zfs_out);
		for (i = 0; i < sizeof(ours) / sizeof(ours[0]); i++) {
			snprintf(command, sizeof(command), "/rescue/zfs %s >/tmp/ours", ours[i].send);
			CHECK(shell(command) == 0, "%s", ours[i].send);
			snprintf(command, sizeof(command),
			    "/rescue/dd if=/tmp/ours of=/dev/%s bs=2m seek=%d conv=sync status=none",
			    dev, ours[i].slot);
			CHECK(shell(command) == 0, "stream %s on the disk", ours[i].send);
			CHECK(stat("/tmp/ours", &st) == 0 && st.st_size < 2 << 20, "%s: %jd bytes",
			    ours[i].send, (intmax_t)st.st_size);
		}
		(void)unlink("/tmp/ours");
		printf("kld: zfs streams of ours left on %s\n", dev);
	}

	/* Our own stream, cut and resumed. */
	CHECK(shell("/rescue/zfs send abzs/full@one >/tmp/own") == 0, "send");
	CHECK(shell("/rescue/dd if=/tmp/own of=/tmp/own.cut bs=1k count=700 status=none") == 0, "cut");
	CHECK(shell("/rescue/zfs receive -s -u abzs/resumed </tmp/own.cut >/dev/null 2>&1") != 0,
	    "a cut receive");
	ZFS("get", "-Hovalue", "receive_resume_token", "abzs/resumed", NULL, NULL);
	n = (int)strcspn(zfs_out, "\n");
	CHECK(n > 1 && n < (int)sizeof(token), "the token: %s", zfs_out);
	snprintf(token, sizeof(token), "%.*s", n, zfs_out);
	snprintf(command, sizeof(command), "/rescue/zfs send -t %s >/tmp/own.rest", token);
	CHECK(shell(command) == 0, "send of the rest");
	CHECK(shell("/rescue/zfs receive -s -u abzs/resumed </tmp/own.rest") == 0, "the rest");
	CHECK(shell("/rescue/mount -t zfs abzs/resumed /tmp/zmnt") == 0, "mount");
	streams_one("/tmp/zmnt");
	CHECK(shell("/rescue/umount /tmp/zmnt") == 0, "unmount");
	(void)unlink("/tmp/own");
	(void)unlink("/tmp/own.cut");
	(void)unlink("/tmp/own.rest");

	/* A clone: it shares the snapshot, changes alone, and takes the origin over when promoted. */
	ZFS("clone", "abzs/full@one", "abzs/clone", NULL, NULL, NULL);
	ZFS("get", "-Hovalue", "origin", "abzs/clone", NULL, NULL);
	CHECK(strcmp(zfs_out, "abzs/full@one\n") == 0, "origin %s", zfs_out);
	CHECK(shell("/rescue/mount -t zfs abzs/clone /tmp/zmnt") == 0, "mount clone");
	streams_one("/tmp/zmnt");
	write_file("/tmp/zmnt/own", "clone", 5);
	CHECK(shell("/rescue/umount /tmp/zmnt") == 0, "unmount");
	CHECK(shell("/rescue/zfs destroy abzs/full@one >/dev/null 2>&1") != 0, "origin in use");
	ZFS("promote", "abzs/clone", NULL, NULL, NULL, NULL);
	ZFS("get", "-Hovalue", "origin", "abzs/full", NULL, NULL);
	CHECK(strcmp(zfs_out, "abzs/clone@one\n") == 0, "origin after promote %s", zfs_out);
	ZFS("get", "-Hovalue", "origin", "abzs/clone", NULL, NULL);
	CHECK(strcmp(zfs_out, "-\n") == 0, "promoted origin %s", zfs_out);
	CHECK(shell("/rescue/mount -t zfs abzs/clone /tmp/zmnt") == 0, "mount promoted");
	streams_one("/tmp/zmnt");
	sum_is("/tmp/zmnt/own", "d329fd777726c300d7a044e482b967e7");
	CHECK(shell("/rescue/umount /tmp/zmnt") == 0, "unmount");

	ZPOOL("scrub", "-w", "abzs", NULL, NULL, NULL);
	ZPOOL("status", "abzs", NULL, NULL, NULL, NULL);
	SAYS("with 0 errors");
	ZPOOL("destroy", "abzs", NULL, NULL, NULL, NULL);
	(void)rmdir("/tmp/zchild");
	printf("kld: zfs streams, clones and promotion\n");
}


/* `run`, in jail `jid`. */
static int
run_in_jail(int jid, char *const argv[], char *out, size_t size)
{
	int p[2], status;
	size_t have = 0;
	ssize_t n;
	pid_t pid;

	CHECK(pipe(p) == 0, "%s", strerror(errno));
	pid = fork();
	if (pid == 0) {
		dup2(p[1], 1);
		dup2(p[1], 2);
		close(p[0]);
		close(p[1]);
		if (jail_attach(jid) != 0)
			_exit(126);
		execv(argv[0], argv);
		_exit(127);
	}
	close(p[1]);
	while (have < size - 1 && (n = read(p[0], out + have, size - 1 - have)) > 0)
		have += n;
	out[have] = '\0';
	close(p[0]);
	CHECK(waitpid(pid, &status, 0) == pid, "%s", strerror(errno));
	return (WIFEXITED(status) ? WEXITSTATUS(status) : -1);
}

/* A command of /rescue's, its arguments ending in NULL, in jail `jid`: how it ended; the output is in `zfs_out`. */
static int
in_jail(int jid, const char *const args[])
{
	int status = run_in_jail(jid, (char *const *)__DECONST(char **, args), zfs_out,
	    sizeof(zfs_out));

	printf("kld: in jail %d: %s %s %s -> %d\n%.600s", jid, args[0], args[1],
	    args[2] != NULL ? args[2] : "", status, zfs_out);
	return (status);
}

/* Sets jail `jid`'s `zfs.mount_snapshot` to `set` (0 or 1; -1 leaves it), and returns what `jail_get` says. */
static int
jail_snapshot_param(int jid, int set)
{
	struct iovec iov[6];
	int value = set, got = -1, n = 0;

	if (set >= 0) {
		memset(iov, 0, sizeof(iov));
		iov[n].iov_base = __DECONST(char *, "jid");
		iov[n++].iov_len = 4;
		iov[n].iov_base = &jid;
		iov[n++].iov_len = sizeof(jid);
		iov[n].iov_base = __DECONST(char *, "zfs.mount_snapshot");
		iov[n++].iov_len = sizeof("zfs.mount_snapshot");
		iov[n].iov_base = &value;
		iov[n++].iov_len = sizeof(value);
		CHECK(jail_set(iov, n, JAIL_UPDATE) == jid, "jail_set zfs.mount_snapshot: %s", strerror(errno));
	}
	n = 0;
	memset(iov, 0, sizeof(iov));
	iov[n].iov_base = __DECONST(char *, "jid");
	iov[n++].iov_len = 4;
	iov[n].iov_base = &jid;
	iov[n++].iov_len = sizeof(jid);
	iov[n].iov_base = __DECONST(char *, "zfs.mount_snapshot");
	iov[n++].iov_len = sizeof("zfs.mount_snapshot");
	iov[n].iov_base = &got;
	iov[n++].iov_len = sizeof(got);
	CHECK(jail_get(iov, n, 0) == jid, "jail_get zfs.mount_snapshot: %s", strerror(errno));
	return (got);
}

/* What a child that is a user does for `as_user`: mounts abzj/user, or tmpfs, on /tmp/zju; unmounts it. */
static int
user_nmount(const char *type, const char *from)
{
	struct iovec iov[6];

	memset(iov, 0, sizeof(iov));
	iov[0].iov_base = __DECONST(char *, "fstype");
	iov[0].iov_len = sizeof("fstype");
	iov[1].iov_base = __DECONST(char *, type);
	iov[1].iov_len = strlen(type) + 1;
	iov[2].iov_base = __DECONST(char *, "fspath");
	iov[2].iov_len = sizeof("fspath");
	iov[3].iov_base = __DECONST(char *, "/tmp/zju");
	iov[3].iov_len = sizeof("/tmp/zju");
	iov[4].iov_base = __DECONST(char *, "from");
	iov[4].iov_len = sizeof("from");
	iov[5].iov_base = __DECONST(char *, from);
	iov[5].iov_len = strlen(from) + 1;
	return (nmount(iov, 6, 0) == 0 ? 0 : errno);
}

static int user_mount(void) { return (user_nmount("zfs", "abzj/user")); }
static int user_tmpfs(void) { return (user_nmount("tmpfs", "tmpfs")); }
static int user_unmount(void) { return (unmount("/tmp/zju", 0) == 0 ? 0 : errno); }

/* What `fn` returns, run in a child that is user `uid`. */
static int
as_user(uid_t uid, int (*fn)(void))
{
	int status = 0;
	pid_t pid = fork();

	if (pid == 0) {
		if (setgid(uid) != 0 || setuid(uid) != 0)
			_exit(125);
		_exit(fn());
	}
	CHECK(pid > 0 && waitpid(pid, &status, 0) == pid, "%s", strerror(errno));
	return (WIFEXITED(status) ? WEXITSTATUS(status) : -1);
}

/*
 * Datasets in a jail (docs/storage/zfs.md §9.3): `zfs jail` attaches a dataset with the
 * `jailed` property, the jail sees it, what is below it and the parents (read only) and nothing
 * else, creates and mounts below it, and `zfs unjail` takes it away. As FreeBSD 15.2 does (the
 * same commands were run there).
 */
static void
zfs_jails(void)
{
	struct iovec iov[16];
	char disk[16], node[32], errmsg[256];
	int jid, n = 0, statfs_level = 1;

	CHECK(find_disk(192 << 20, disk, sizeof(disk)), "no blank disk");
	snprintf(node, sizeof(node), "/dev/%s", disk);
	(void)mkdir("/tmp/zjm", 0755);
	(void)mkdir("/tmp/zjo", 0755);
	ZPOOL("create", "-f", "-mnone", "abzj", node, NULL);
	ZFS("create", "abzj/in", NULL, NULL, NULL, NULL);
	ZFS("create", "abzj/in/sub", NULL, NULL, NULL, NULL);
	ZFS("create", "abzj/out", NULL, NULL, NULL, NULL);
	ZFS("set", "mountpoint=/tmp/zjm", "abzj/in", NULL, NULL, NULL);
	ZFS("set", "mountpoint=/tmp/zjo", "abzj/out", NULL, NULL, NULL);
	ZFS("set", "jailed=on", "abzj/in", NULL, NULL, NULL);

	memset(iov, 0, sizeof(iov));
#define JARG(name, value, len) do {						\
	iov[n].iov_base = __DECONST(char *, name);				\
	iov[n].iov_len = strlen(name) + 1;					\
	iov[n + 1].iov_base = __DECONST(char *, value);			\
	iov[n + 1].iov_len = len;						\
	n += 2;									\
} while (0)
	JARG("path", "/", 2);
	JARG("name", "zjail", 6);
	JARG("persist", NULL, 0);
	JARG("allow.mount", NULL, 0);
	JARG("allow.mount.zfs", NULL, 0);
	JARG("enforce_statfs", &statfs_level, sizeof(statfs_level));
	JARG("errmsg", errmsg, sizeof(errmsg));
#undef JARG
	errmsg[0] = '\0';
	jid = jail_set(iov, n, JAIL_CREATE);
	CHECK(jid > 0, "jail_set: %s: %s", strerror(errno), errmsg);
	if (jid <= 0)
		return;

	/* Nothing attached: nothing seen. */
	CHECK(in_jail(jid, (const char *const[]){ "/rescue/zfs", "list", "-Honame", "-r", "abzj", NULL }) != 0 &&
	    strstr(zfs_out, "abzj/in") == NULL, "before");
	ZFS("jail", "zjail", "abzj/in", NULL, NULL, NULL);
	CHECK(in_jail(jid, (const char *const[]){ "/rescue/zfs", "list", "-Honame", "-r", "abzj", NULL }) == 0 &&
	    strcmp(zfs_out, "abzj\nabzj/in\nabzj/in/sub\n") == 0, "attached: %s", zfs_out);
	CHECK(in_jail(jid, (const char *const[]){ "/rescue/zfs", "list", "-Honame", "abzj/out", NULL }) != 0, "not visible");
	zfs_fails_saying("/rescue/zfs jail zjail abzj/in 2>&1", "already exists");

	/* Created, snapshotted and mounted below what is attached, and not elsewhere. */
	CHECK(in_jail(jid, (const char *const[]){ "/rescue/zfs", "create", "abzj/in/new", NULL }) == 0, "create below");
	CHECK(in_jail(jid, (const char *const[]){ "/rescue/zfs", "create", "abzj/out/x", NULL }) != 0, "create beside");
	CHECK(in_jail(jid, (const char *const[]){ "/rescue/zfs", "create", "abzj/y", NULL }) != 0, "create in the parent");
	CHECK(in_jail(jid, (const char *const[]){ "/rescue/zfs", "snapshot", "abzj/in@s", NULL }) == 0, "snapshot");
	CHECK(in_jail(jid, (const char *const[]){ "/rescue/mount", "-t", "zfs", "abzj/in", "/tmp/zjm", NULL }) == 0, "mount in the jail");
	CHECK(in_jail(jid, (const char *const[]){ "/rescue/mount", "-t", "zfs", "abzj/out", "/tmp/zjo", NULL }) != 0,
	    "mount of what is not attached");
	write_file("/tmp/zjm/inside", "jail", 4);
	CHECK(strcmp(text_of("/tmp/zjm/.zfs/snapshot/s/inside"), "") == 0, "the snapshot has no file");
	CHECK(shell("/rescue/umount /tmp/zjm") == 0, "unmount");

	/*
	 * `zfs.mount_snapshot`: the snapshots of `.zfs` of a dataset the jail has not got mount only
	 * with the jail parameter (`zfs_mount`, `isctlsnap`); `zfs_jailparam_set` bounds a child by
	 * its parent, and a jail that does not inherit reports its own value.
	 */
	ZFS("snapshot", "abzj/out@s", NULL, NULL, NULL, NULL);
	ZFS("set", "snapdir=visible", "abzj/out", NULL, NULL, NULL);
	CHECK(jail_snapshot_param(jid, -1) == 0, "zfs.mount_snapshot is 0 by default");
	CHECK(in_jail(jid, (const char *const[]){ "/rescue/ls", "/tmp/zjo/.zfs/snapshot/s", NULL }) != 0,
	    "a snapshot of what is not attached, without the parameter");
	CHECK(mounts_from("abzj/out@s") == 0, "nothing mounted without the parameter");
	CHECK(jail_snapshot_param(jid, 1) == 1, "set to 1 and read back");
	CHECK(in_jail(jid, (const char *const[]){ "/rescue/ls", "/tmp/zjo/.zfs/snapshot/s", NULL }) == 0,
	    "a snapshot of what is not attached, with the parameter");
	CHECK(mounts_from("abzj/out@s") == 1, "mounted with the parameter");
	CHECK(shell("/rescue/umount /tmp/zjo") == 0, "unmount abzj/out with its snapshot");
	CHECK(shell("/rescue/mount -t zfs abzj/out /tmp/zjo") == 0, "host mount of abzj/out again");
	CHECK(jail_snapshot_param(jid, 0) == 0, "set back to 0");
	CHECK(in_jail(jid, (const char *const[]){ "/rescue/ls", "/tmp/zjo/.zfs/snapshot/s", NULL }) != 0,
	    "refused again");
	CHECK(mounts_from("abzj/out@s") == 0, "nothing mounted when refused again");
	ZFS("destroy", "abzj/out@s", NULL, NULL, NULL, NULL);

	/*
	 * `vfs.usermount`: a user outside a jail mounts and unmounts what `zfs allow` gave them the
	 * `mount` permission on, on a directory of theirs, set-id off; a type that does not delegate
	 * its administration stays the superuser's.
	 */
	{
		int one = 1, zero = 0;
		struct statfs sf;

		(void)mkdir("/tmp/zju", 0755);
		CHECK(chown("/tmp/zju", 1001, 1001) == 0, "chown of the mount point");
		ZFS("create", "-ocanmount=noauto", "-omountpoint=/tmp/zju", "abzj/user", NULL, NULL);
		ZFS("allow", "-u", "1001", "mount", "abzj/user", NULL);
		CHECK(as_user(1001, user_mount) == EPERM, "vfs.usermount is 0: refused");
		CHECK(sysctlbyname("vfs.usermount", NULL, NULL, &one, sizeof(one)) == 0, "vfs.usermount=1");
		CHECK(as_user(1001, user_tmpfs) == EPERM, "a type that does not delegate: refused");
		CHECK(as_user(1001, user_mount) == 0, "the user mounts what is allowed");
		CHECK(mounts_from("abzj/user") == 1, "mounted once");
		CHECK(statfs("/tmp/zju", &sf) == 0 && strcmp(sf.f_fstypename, "zfs") == 0 &&
		    (sf.f_flags & MNT_NOSUID) != 0, "nosuid");
		CHECK(as_user(1002, user_unmount) == EPERM, "another user cannot unmount it");
		CHECK(as_user(1001, user_unmount) == 0, "the user unmounts it");
		CHECK(mounts_from("abzj/user") == 0, "unmounted");
		ZFS("unallow", "-u", "1001", "mount", "abzj/user", NULL);
		CHECK(as_user(1001, user_mount) == EPERM, "without the permission: refused");
		ZFS("allow", "-u", "1001", "mount", "abzj/user", NULL);
		CHECK(chown("/tmp/zju", 0, 0) == 0, "the mount point is the superuser's");
		CHECK(as_user(1001, user_mount) == EPERM, "on a directory that is not theirs: refused");
		CHECK(sysctlbyname("vfs.usermount", NULL, NULL, &zero, sizeof(zero)) == 0, "vfs.usermount=0");
		ZFS("destroy", "abzj/user", NULL, NULL, NULL, NULL);
		(void)rmdir("/tmp/zju");
	}

	/* Taken away. */
	ZFS("unjail", "zjail", "abzj/in", NULL, NULL, NULL);
	CHECK(in_jail(jid, (const char *const[]){ "/rescue/zfs", "list", "-Honame", "-r", "abzj", NULL }) != 0, "after unjail");
	zfs_fails_saying("/rescue/zfs unjail zjail abzj/in 2>&1", "does not exist");

	CHECK(jail_remove(jid) == 0, "jail_remove: %s", strerror(errno));
	ZPOOL("destroy", "abzj", NULL, NULL, NULL, NULL);
	(void)rmdir("/tmp/zjm");
	(void)rmdir("/tmp/zjo");
	printf("kld: zfs in a jail\n");
}



/* The kernel stacks of every process's threads, to the console: what a hung step waits for. */
static void
dump_stacks(void)
{
	static char buf[64 * 1024];
	struct kld_file_stat st;
	int pid, id = kldfind("zfs.ko");

	st.version = sizeof(st);
	if (id > 0 && kldstat(id, &st) == 0)
		printf("kld: zfs.ko at %p size %zu\n", st.address, st.size);
	for (pid = 0; pid < 4000; pid++) {
		int mib[4] = { CTL_KERN, KERN_PROC, KERN_PROC_KSTACK, pid };
		size_t len = sizeof(buf);
		struct kinfo_kstack *k = (struct kinfo_kstack *)(void *)buf;
		size_t i;

		if (sysctl(mib, 4, buf, &len, NULL, 0) != 0)
			continue;
		for (i = 0; i < len / sizeof(*k); i++)
			printf("kld: stack pid %d tid %d state %d: %s\n", pid, (int)k[i].kkst_tid,
			    (int)k[i].kkst_state, k[i].kkst_trace);
	}
}

/* A disk node's size, sector size and stripe size, in the words of diskinfo. */
static void
disk_geometry(const char *path, off_t *size, u_int *sector, off_t *stripe)
{
	int fd = open(path, O_RDONLY);

	CHECK(fd >= 0, "%s: %s", path, strerror(errno));
	*size = *stripe = 0;
	*sector = 0;
	if (fd >= 0) {
		CHECK(ioctl(fd, DIOCGMEDIASIZE, size) == 0, "%s: size", path);
		CHECK(ioctl(fd, DIOCGSECTORSIZE, sector) == 0, "%s: sector size", path);
		CHECK(ioctl(fd, DIOCGSTRIPESIZE, stripe) == 0, "%s: stripe size", path);
		close(fd);
	}
}

/* Whether `path` is there now. */
static int
node_is(const char *path)
{
	return (access(path, F_OK) == 0);
}

/*
 * Volumes as providers (docs/storage/zfs.md §10), what FreeBSD 15.2 did with the same commands
 * (tests/corpus/zfs/z3/abz3vol-volumes.txt): a node `zvol/POOL/NAME` of 512-byte sectors and a
 * stripe of `volblocksize`; reads, writes and a file system on it; `volmode=dev` and `none`;
 * growing; snapshots as nodes with `snapdev`; rename; and a volume that is open is not
 * destroyed.
 */
static void
zfs_volumes(void)
{
	static char out[512];
	char disk[16], node[32], value[8];
	off_t size, stripe;
	u_int sector;
	int i, keep;

	pid_t watch = fork();
	long heap_before = heap_count("vm.heap_live");

	if (watch == 0) {
		sleep(200);
		dump_stacks();
		_exit(0);
	}
	CHECK(find_disk(192 << 20, disk, sizeof(disk)), "no blank disk");
	snprintf(node, sizeof(node), "/dev/%s", disk);
	keep = kenv(KENV_GET, "abyss.test.zfs_keep", value, sizeof(value)) > 0 &&
	    strcmp(value, "vol") == 0;
	/* What FreeBSD made (tests/corpus/zfs/z3/abz3vol-volumes.txt): two nodes and a UFS. */
	ZPOOL("import", "-fN", "-ocachefile=none", "abz3vol", NULL, NULL);
	CHECK(node_is("/dev/zvol/abz3vol/v1") && node_is("/dev/zvol/abz3vol/sparse") &&
	    node_is("/dev/zvol/abz3vol/vdev") && !node_is("/dev/zvol/abz3vol/vnone"),
	    "FreeBSD's volumes");
	disk_geometry("/dev/zvol/abz3vol/v1", &size, &sector, &stripe);
	CHECK(size == 24 << 20 && sector == 512 && stripe == 8192, "FreeBSD's v1: %jd %u %jd",
	    (intmax_t)size, sector, (intmax_t)stripe);
	disk_geometry("/dev/zvol/abz3vol/sparse", &size, &sector, &stripe);
	CHECK(size == 1 << 30 && stripe == 16384, "FreeBSD's sparse volume: %jd %jd",
	    (intmax_t)size, (intmax_t)stripe);
	(void)mkdir("/tmp/zvm", 0755);
	CHECK(shell("/rescue/mount -r -t ufs /dev/zvol/abz3vol/v1 /tmp/zvm && "
	    "[ \"$(/rescue/md5 -q /tmp/zvm/file)\" = 9841bf920b2854c1aeb07cdc8a23037b ]; "
	    "r=$?; /rescue/umount /tmp/zvm; exit $r") == 0, "the file FreeBSD wrote on the volume");
	ZFS("set", "snapdev=visible", "abz3vol/v1", NULL, NULL, NULL);
	CHECK(node_is("/dev/zvol/abz3vol/v1@snap"), "FreeBSD's snapshot as a node");
	ZFS("set", "snapdev=hidden", "abz3vol/v1", NULL, NULL, NULL);
	ZPOOL("export", "abz3vol", NULL, NULL, NULL, NULL);
	CHECK(!node_is("/dev/zvol/abz3vol/v1"), "the nodes go with the export");

	ZPOOL("create", "-f", "-mnone", "abzv", node, NULL);
	ZFS("create", "-V", "16m", "-o", "volblocksize=8k", "abzv/v1");
	ZFS("create", "-V", "16m", "-o", "volmode=dev", "abzv/vdev");
	ZFS("create", "-sV", "64m", "-o", "volmode=dev", "abzv/sparse");
	ZFS("create", "-V", "4m", "-o", "volmode=none", "abzv/hidden");

	disk_geometry("/dev/zvol/abzv/v1", &size, &sector, &stripe);
	CHECK(size == 16 << 20 && sector == 512 && stripe == 8192, "geometry: %jd %u %jd",
	    (intmax_t)size, sector, (intmax_t)stripe);
	CHECK(node_is("/dev/zvol/abzv/vdev") && node_is("/dev/zvol/abzv/sparse") &&
	    !node_is("/dev/zvol/abzv/hidden"), "the nodes");
	CHECK(geom_has("zvol/abzv/v1") && geom_has("zvol/abzv/vdev"), "the providers");

	/* A pattern in and out, through the node. */
	CHECK(shell("/rescue/dd if=/dev/random of=/tmp/vpat bs=64k count=16 status=none && "
	    "/rescue/dd if=/tmp/vpat of=/dev/zvol/abzv/v1 bs=64k status=none && "
	    "/rescue/dd if=/dev/zvol/abzv/v1 of=/tmp/vback bs=64k count=16 status=none && "
	    "[ \"$(/rescue/md5 -q /tmp/vpat)\" = \"$(/rescue/md5 -q /tmp/vback)\" ]") == 0,
	    "a pattern through the volume");
	/* Past the end is an error. */
	CHECK(shell("/rescue/dd if=/tmp/vpat of=/dev/zvol/abzv/v1 bs=64k seek=256 count=1 "
	    "status=none 2>/dev/null") != 0, "a write past the end");

	/* A file system on it. */
	(void)mkdir("/tmp/zvm", 0755);
	CHECK(shell("/rescue/newfs -U /dev/zvol/abzv/v1 >/dev/null && "
	    "/rescue/mount /dev/zvol/abzv/v1 /tmp/zvm") == 0, "a file system on the volume");
	write_file("/tmp/zvm/f", "volume", 6);
	CHECK(shell("/rescue/umount /tmp/zvm") == 0, "umount");
	CHECK(shell("/rescue/fsck_ffs -n /dev/zvol/abzv/v1 >/dev/null") == 0, "fsck of the volume");
	zfs_fails_saying("exec 3</dev/zvol/abzv/vdev; /rescue/zfs destroy abzv/vdev 2>&1; r=$?; "
	    "exec 3<&-; exit $r", "dataset is busy");

	/* Taken away when no one holds it: the last close is settled by a worker. */
	for (i = 0; i < 100; i++) {
		if (shell("/rescue/zfs destroy abzv/vdev 2>/dev/null") == 0)
			break;
		usleep(100000);
	}
	CHECK(i < 100 && !node_is("/dev/zvol/abzv/vdev"), "destroy after the close: %d", i);

	/* A partition table on a provider; a volume of volmode dev has none tasted. */
	ZFS("create", "-V", "8m", "abzv/v2", NULL, NULL);
	CHECK(shell("/rescue/gpart create -s gpt zvol/abzv/v2 >/dev/null && "
	    "/rescue/gpart add -t freebsd-ufs -s 2m zvol/abzv/v2 >/dev/null") == 0, "gpart");
	CHECK(node_is("/dev/zvol/abzv/v2p1"), "a partition of the volume");
	ZFS("set", "volmode=dev", "abzv/v2", NULL, NULL, NULL);
	CHECK(node_is("/dev/zvol/abzv/v2") && !node_is("/dev/zvol/abzv/v2p1"),
	    "a dev volume has no partitions");
	ZFS("set", "volmode=geom", "abzv/v2", NULL, NULL, NULL);
	CHECK(node_is("/dev/zvol/abzv/v2p1"), "the partition again");

	/* Growing, and snapshots as nodes. */
	ZFS("snapshot", "abzv/v1@snap", NULL, NULL, NULL, NULL);
	ZFS("set", "volsize=24m", "abzv/v1", NULL, NULL, NULL);
	disk_geometry("/dev/zvol/abzv/v1", &size, &sector, &stripe);
	CHECK(size == 24 << 20, "volsize 24m: %jd", (intmax_t)size);
	CHECK(!node_is("/dev/zvol/abzv/v1@snap"), "snapdev is hidden");
	ZFS("set", "snapdev=visible", "abzv/v1", NULL, NULL, NULL);
	CHECK(node_is("/dev/zvol/abzv/v1@snap"), "snapdev visible");
	disk_geometry("/dev/zvol/abzv/v1@snap", &size, &sector, &stripe);
	CHECK(size == 16 << 20 && sector == 512 && stripe == 8192, "the snapshot's size: %jd",
	    (intmax_t)size);
	CHECK(shell("/rescue/dd if=/tmp/vpat of=/dev/zvol/abzv/v1@snap bs=64k count=1 "
	    "status=none 2>/dev/null") != 0, "a snapshot is read only");
	CHECK(shell("/rescue/dd if=/dev/zero of=/dev/zvol/abzv/v1 bs=64k count=16 status=none") == 0,
	    "overwrite");
	CHECK(shell("/rescue/mount -r -t ufs /dev/zvol/abzv/v1@snap /tmp/zvm && "
	    "[ \"$(/rescue/cat /tmp/zvm/f)\" = volume ]; r=$?; /rescue/umount /tmp/zvm; exit $r") == 0,
	    "the snapshot as it was: a file system with a file");
	ZFS("set", "snapdev=hidden", "abzv/v1", NULL, NULL, NULL);
	CHECK(!node_is("/dev/zvol/abzv/v1@snap"), "snapdev hidden again");

	/* Rename and clone. */
	CHECK(shell("/rescue/dd if=/dev/zvol/abzv/v2 bs=512 count=40 status=none | /rescue/md5 -q "
	    ">/tmp/vtable-before") == 0, "the table before");
	ZFS("rename", "abzv/v2", "abzv/w2", NULL, NULL, NULL);
	CHECK(node_is("/dev/zvol/abzv/w2") && !node_is("/dev/zvol/abzv/v2"), "renamed");
	CHECK(shell("/rescue/dd if=/dev/zvol/abzv/w2 bs=512 count=40 status=none | /rescue/md5 -q "
	    ">/tmp/vtable-after && [ \"$(/rescue/cat /tmp/vtable-before)\" = "
	    "\"$(/rescue/cat /tmp/vtable-after)\" ]") == 0,
	    "the same blocks under the new name");
	ZFS("clone", "abzv/v1@snap", "abzv/c1", NULL, NULL, NULL);
	CHECK(node_is("/dev/zvol/abzv/c1"), "a clone has a node");


	/* A volume of a known pattern, for FreeBSD to read (tests/zfs/exchange.sh vol). */
	ZFS("create", "-V", "1m", "abzv/pat", NULL, NULL);
	{
		static char pattern[1 << 20];

		for (i = 0; i < (int)sizeof(pattern); i++)
			pattern[i] = "zvol pattern\n"[i % 13];
		write_file("/dev/zvol/abzv/pat", pattern, sizeof(pattern));
		sum_is("/dev/zvol/abzv/pat", "66f4af1177685aaaefc7ba2ed37d7f3c");
	}

	/* Unloading is refused while a volume has a node. */
	{
		int id = kldfind("zfs.ko");

		CHECK(id > 0, "zfs.ko");
		FAILS(kldunload(id), EBUSY);
	}

	/*
	 * The nodes go with their pool (abyss.test.zfs_keep=vol: exported, for FreeBSD to read).
	 * Held for a moment still, by a table looked for or a close not yet settled.
	 */
	for (i = 0; i < 100; i++) {
		if (zfs_run("/rescue/zpool", keep ? "export" : "destroy", "abzv", NULL, NULL, NULL,
		    NULL) == 0)
			break;
		usleep(100000);
	}
	CHECK(i < 100, "the end of the pool: %d tries", i);
	CHECK(!node_is("/dev/zvol/abzv/v1") && !node_is("/dev/zvol/abzv/w2"), "gone with the pool");
	if (keep)
		printf("kld: zfs volume pool left on %s\n", node);
	(void)out;
	kill(watch, SIGKILL);
	(void)waitpid(watch, NULL, 0);
	sleep(2);
	printf("kld: zfs volumes: heap %ld before, %ld after\n", heap_before,
	    heap_count("vm.heap_live"));
}

/* Whether abyss.test.zfs_keep names `what`. */
static int
zfs_keep_is(const char *what)
{
	char value[16];

	return (kenv(KENV_GET, "abyss.test.zfs_keep", value, sizeof(value)) > 0 &&
	    strcmp(value, what) == 0);
}

/* The pools on disks, with zfs.ko loaded: a scratch tmpfs for their files. */
static void
zfs_disks(void)
{
	static char out[512];
	char *mount[] = { __DECONST(char *, "/rescue/mount"),
	    __DECONST(char *, "-t"), __DECONST(char *, "tmpfs"),
	    __DECONST(char *, "tmpfs"), __DECONST(char *, "/tmp"), NULL };
	int status;

	status = run(mount, out, sizeof(out));
	CHECK(status == 0, "mount: %s", out);
	tmpfs_punch();
	disk_trim();
	zfs_disk_pool();
	zfs_disk_grown();
	zfs_freebsd_pool();
	zfs_freebsd_gzip();
	zfs_encrypted();
	/* The pool kept for FreeBSD to read is on the disk the rest would make theirs on. */
	if (!zfs_keep_is("enc")) {
		zfs_streams();
		zfs_jails();
		zfs_volumes();
	}
	zfs_disk_removed();
	zfs_disk_boot_code();
	zfs_disk_holds();
}

/*
 * /dev/zfs (docs/storage/zfs.md §5.1): FreeBSD's zpool finds no pools, a call from
 * a thread that exits, and an unload with the device open, which the file
 * outlives.
 */
static void
zfs_device(void)
{
	char *list[] = { __DECONST(char *, "/rescue/zpool"),
	    __DECONST(char *, "list"), NULL };
	char *datasets[] = { __DECONST(char *, "/rescue/zfs"), NULL, NULL };
	char out[512];
	pthread_t t;
	void *answer;
	int fd, id, status;

	if (access("/rescue/zpool", X_OK) != 0)
		return;
	CHECK(kenv(KENV_SET, "vfs.zfs.txg.timeout", "7", 2) == 0, "%s",
	    strerror(errno));
	/* A legacy name, and one the cache has not been made to tune yet. */
	CHECK(kenv(KENV_SET, "vfs.zfs.arc_max", "256M", 5) == 0 &&
	    kenv(KENV_SET, "vfs.zfs.arc.min", "64M", 4) == 0, "%s",
	    strerror(errno));
	id = kldload(DIR "zfs.ko");
	CHECK(kenv(KENV_UNSET, "vfs.zfs.txg.timeout", NULL, 0) == 0 &&
	    kenv(KENV_UNSET, "vfs.zfs.arc_max", NULL, 0) == 0 &&
	    kenv(KENV_UNSET, "vfs.zfs.arc.min", NULL, 0) == 0, "kenv");
	CHECK(id > 0, "%s", strerror(errno));
	if (id <= 0)
		return;
	status = run(list, out, sizeof(out));
	printf("kld: zpool list, status %d: %s", status, out);
	CHECK(status == 0 && strcmp(out, "no pools available\n") == 0,
	    "status %d", status);
	list[1] = __DECONST(char *, "status");
	status = run(list, out, sizeof(out));
	CHECK(status == 0 && strcmp(out, "no pools available\n") == 0,
	    "status: %d %s", status, out);
	datasets[1] = __DECONST(char *, "list");
	status = run(datasets, out, sizeof(out));
	CHECK(status == 0 && strcmp(out, "no datasets available\n") == 0,
	    "zfs list: %d %s", status, out);

	zfs_sysctls();
	zfs_every_ioctl(1);
	zfs_every_ioctl(0);
	zfs_pool();
	if (with_disks()) {
		zfs_disks();
		zfs_mounts(id);
	}
	{
		/* A number past the table: ZFS_ERR_IOC_CMD_UNAVAIL, which libzfs_core knows. */
		static char cmd[32768];
		struct iocparm parm = { .version = 15, .cmd = (uintptr_t)cmd };

		fd = open("/dev/zfs", O_RDWR);
		CHECK(fd >= 0, "%s", strerror(errno));
		FAILS(ioctl(fd, _IOWR('Z', 0xff, struct iocparm), &parm), 1029);
		close(fd);
	}
	zfs_rounds_leave_nothing();

	fd = open("/dev/zfs", O_RDWR);
	CHECK(fd >= 0, "%s", strerror(errno));
	CHECK(pthread_create(&t, NULL, ask, (void *)(intptr_t)fd) == 0, "create");
	CHECK(pthread_join(t, &answer) == 0, "join");
	CHECK(answer == NULL, "%s", strerror((int)(intptr_t)answer));

	CHECK(kldunload(id) == 0, "%s", strerror(errno));
	zfs_doomed_after();
	FAILS(open("/dev/zfs", O_RDWR), ENOENT);
	answer = ask((void *)(intptr_t)fd);
	/*
	 * The node is revoked with the module: the kernel answers as for any
	 * revoked node.
	 */
	CHECK((int)(intptr_t)answer == ENOTTY ||
	    (int)(intptr_t)answer == ENXIO, "after the unload: %s",
	    strerror((int)(intptr_t)answer));
	CHECK(close(fd) == 0, "%s", strerror(errno));
	printf("kld: zfs control device answers\n");
	if (with_disks()) {
		zfs_cache_file();
		zfs_exit_loop();
		zfs_waiting_call();
		CHECK(unmount("/tmp", 0) == 0, "%s", strerror(errno));
	}
}

/*
 * Reads the queue of events for devd, which nothing reads here: each node made
 * or destroyed, /dev/zfs at each load and unload, is an allocation until then.
 */
static void
drain_devctl(void)
{
	char event[8192];
	int fd;

	fd = open("/dev/devctl", O_RDONLY | O_NONBLOCK);
	CHECK(fd >= 0, "%s", strerror(errno));
	if (fd < 0)
		return;
	while (read(fd, event, sizeof(event)) > 0)
		;
	close(fd);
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
 * zfs.ko, which has no driver (docs/drivers/modules.md §5.4): OpenZFS starts and stops, with no
 * device yet (docs/storage/zfs.md §4), in a loop that leaves nothing behind.  An unload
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
	drain_devctl();
	before = heap_count("vm.heap_live");
	pages = heap_count("vm.heap_pages");
	for (i = 0; i < 8; i++) {
		if (!zfs_once())
			return;
	}
	sleep(1);
	drain_devctl();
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
	zfs_device();
}

static void *
ends(void *arg)
{
	return (arg);
}

/*
 * ktest_spl.ko: zfs.ko's porting layer with a test of it in C (docs/storage/zfs.md §4). The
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

/* nmount of a ktestfs on /mnt with `opt` (and its empty value) if not NULL. */
static int
ktestfs_nmount(int flags, const char *opt)
{
	struct iovec iov[16];
	int n = 0;

#define	PAIR(name, value) do {						\
	iov[n].iov_base = __DECONST(char *, name);			\
	iov[n++].iov_len = strlen(name) + 1;				\
	iov[n].iov_base = __DECONST(char *, value);			\
	iov[n++].iov_len = strlen(value) + 1;				\
} while (0)
	PAIR("fstype", "ktestfs");
	PAIR("fspath", "/mnt");
	PAIR("from", "kt0");
	if (opt != NULL)
		PAIR(opt, "");
#undef PAIR
	return (nmount(iov, n, flags));
}

/* One load, mount, read, unmount and unload of ktest_fs.ko; whether it went. */
static int
fs_module_once(void)
{
	char buf[8];
	int fd, id, ok;

	id = kldload(DIR "ktest_fs.ko");
	CHECK(id > 0, "%s", strerror(errno));
	if (id <= 0)
		return (0);
	ok = ktestfs_nmount(MNT_RDONLY, NULL) == 0;
	CHECK(ok, "nmount: %s", strerror(errno));
	if (ok) {
		fd = open("/mnt/hello", O_RDONLY);
		CHECK(fd >= 0 && read(fd, buf, sizeof(buf)) == sizeof(buf),
		    "%s", strerror(errno));
		if (fd >= 0)
			close(fd);
		CHECK(unmount("/mnt", 0) == 0, "%s", strerror(errno));
	}
	ok = kldunload(id) == 0;
	CHECK(ok, "unload: %s", strerror(errno));
	return (ok);
}

/*
 * A file system that decides (docs/storage/vfs.md §16, K3): ktestfs, as FreeBSD's ZFS does, lets
 * an append-only file be removed (pjdfstest's FreeBSD:ZFS branch of unlink/09), where the
 * generic rule, which /tmp's file system keeps, refuses; an immutable one stays on both.
 */
static void
fs_module_decides(void)
{
	struct statfs sf;
	int fd, id;

	fd = open("/tmp/flagged", O_RDWR | O_CREAT, 0644);
	CHECK(fd >= 0 && close(fd) == 0, "%s", strerror(errno));
	CHECK(chflags("/tmp/flagged", SF_APPEND) == 0, "%s", strerror(errno));
	FAILS(unlink("/tmp/flagged"), EPERM);
	CHECK(chflags("/tmp/flagged", 0) == 0 && unlink("/tmp/flagged") == 0,
	    "%s", strerror(errno));
	CHECK(statfs("/tmp", &sf) == 0, "%s", strerror(errno));

	id = kldload(DIR "ktest_fs.ko");
	CHECK(id > 0, "%s", strerror(errno));
	if (id <= 0)
		return;
	CHECK(ktestfs_nmount(0, NULL) == 0, "nmount: %s", strerror(errno));
	CHECK(chflags("/mnt/flagged", SF_IMMUTABLE) == 0, "%s",
	    strerror(errno));
	FAILS(unlink("/mnt/flagged"), EPERM);
	CHECK(chflags("/mnt/flagged", SF_APPEND) == 0, "%s", strerror(errno));
	/* Through a null mount over it, ktestfs still decides (null_bypass). */
	CHECK(mkdir("/tmp/null", 0755) == 0 &&
	    shell("/rescue/mount -t nullfs /mnt /tmp/null") == 0, "nullfs: %s",
	    strerror(errno));
	CHECK(unlink("/tmp/null/flagged") == 0,
	    "an append-only file stayed: %s", strerror(errno));
	FAILS(access("/mnt/flagged", F_OK), ENOENT);
	CHECK(unmount("/tmp/null", 0) == 0 && rmdir("/tmp/null") == 0, "%s",
	    strerror(errno));
	CHECK(unmount("/mnt", 0) == 0, "%s", strerror(errno));
	CHECK(kldunload(id) == 0, "%s", strerror(errno));
	printf("kld: a file system that decides (%s refuses, ktestfs removes)\n",
	    sf.f_fstypename);
}

/* The NFSv4 list of `path`, as getfacl -n would print it, into `out`. */
static void
nfs4_text(const char *path, char *out, size_t size)
{
	acl_t acl;
	char *text;

	out[0] = '\0';
	acl = acl_get_file(path, ACL_TYPE_NFS4);
	CHECK(acl != NULL, "acl_get_file %s: %s", path, strerror(errno));
	if (acl == NULL)
		return;
	text = acl_to_text_np(acl, NULL, ACL_TEXT_NUMERIC_IDS);
	if (text != NULL) {
		snprintf(out, size, "%s", text);
		acl_free(text);
	}
	acl_free(acl);
}

/*
 * NFSv4 lists on UFS (docs/storage/vfs.md §16, K4) through a null mount over it: nullfs passes
 * the list calls to the file system below, so what is set through it is kept, a chmod
 * through it rewrites the list once, and a file made through it inherits as one made
 * below does.
 */
static void
nfs4_through_nullfs(void)
{
	static const char list[] =
	    "user:42:r-----a-R-c--s:-------:allow,"
	    "owner@:rw-p--aARWcCos:-------:allow,"
	    "group@:r-----a-R-c--s:-------:allow,"
	    "everyone@:r-----a-R-c--s:-------:allow";
	static const char inheriting[] =
	    "user:42:r-----a-R-c--s:f------:allow,"
	    "owner@:rwxp--aARWcCos:-------:allow,"
	    "group@:r-x---a-R-c--s:-------:allow,"
	    "everyone@:r-x---a-R-c--s:-------:allow";
	char below[1024], above[1024];
	acl_t acl;
	int fd;

	CHECK(shell("/rescue/mdconfig -a -t swap -s 32m -u 20 && "
	    "/rescue/newfs /dev/md20 >/dev/null && "
	    "/rescue/mkdir -p /tmp/nfs4 /tmp/nfs4null && "
	    "/rescue/mount -o nfsv4acls /dev/md20 /tmp/nfs4 && "
	    "/rescue/mount -t nullfs /tmp/nfs4 /tmp/nfs4null") == 0,
	    "an NFSv4 UFS under nullfs");
	CHECK(pathconf("/tmp/nfs4null", _PC_ACL_NFS4) == 1, "_PC_ACL_NFS4");
	fd = open("/tmp/nfs4null/xxx", O_RDWR | O_CREAT, 0644);
	CHECK(fd >= 0 && close(fd) == 0, "%s", strerror(errno));
	acl = acl_from_text(list);
	CHECK(acl != NULL && acl_set_file("/tmp/nfs4null/xxx", ACL_TYPE_NFS4,
	    acl) == 0, "acl_set_file: %s", strerror(errno));
	if (acl != NULL)
		acl_free(acl);
	nfs4_text("/tmp/nfs4/xxx", below, sizeof(below));
	nfs4_text("/tmp/nfs4null/xxx", above, sizeof(above));
	CHECK(strstr(below, "user:42:") != NULL, "the list set through nullfs "
	    "is not kept: %s", below);
	CHECK(strcmp(below, above) == 0, "below %s, above %s", below, above);

	/* Through nullfs, as below, a new file inherits. */
	CHECK(mkdir("/tmp/nfs4null/ddd", 0755) == 0, "%s", strerror(errno));
	acl = acl_from_text(inheriting);
	CHECK(acl != NULL && acl_set_file("/tmp/nfs4null/ddd", ACL_TYPE_NFS4,
	    acl) == 0, "acl_set_file: %s", strerror(errno));
	if (acl != NULL)
		acl_free(acl);
	fd = open("/tmp/nfs4null/ddd/yyy", O_RDWR | O_CREAT, 0644);
	CHECK(fd >= 0 && close(fd) == 0, "%s", strerror(errno));
	nfs4_text("/tmp/nfs4/ddd/yyy", below, sizeof(below));
	CHECK(strstr(below, "user:42:") != NULL, "nothing inherited: %s", below);

	/*
	 * Inheritance reads the parent's list unchecked (ufs_getacl_nfs4_internal): a user
	 * without read_acl on the directory cannot read its list but may create in it.
	 */
	CHECK(mkdir("/tmp/nfs4/eee", 0755) == 0, "%s", strerror(errno));
	acl = acl_from_text("owner@:rwxpDdaARWcCos:-------:allow,"
	    "user:4242:rwxpDdaARW-Cos:fd-----:allow,"
	    "everyone@:------a-R----s:-------:allow");
	CHECK(acl != NULL && acl_set_file("/tmp/nfs4/eee", ACL_TYPE_NFS4,
	    acl) == 0, "acl_set_file: %s", strerror(errno));
	if (acl != NULL)
		acl_free(acl);
	{
		pid_t pid;
		int status = -1;

		pid = fork();
		if (pid == 0) {
			acl_t got;

			if (setuid(4242) != 0)
				_exit(10);
			got = acl_get_file("/tmp/nfs4/eee", ACL_TYPE_NFS4);
			if (got != NULL || errno != EACCES)
				_exit(11);
			fd = open("/tmp/nfs4/eee/fff", O_RDWR | O_CREAT, 0644);
			_exit(fd >= 0 ? 0 : 12);
		}
		CHECK(pid > 0 && waitpid(pid, &status, 0) == pid &&
		    WIFEXITED(status) && WEXITSTATUS(status) == 0,
		    "a creator without read_acl: status %#x", status);
	}

	CHECK(shell("/rescue/umount /tmp/nfs4null && /rescue/umount /tmp/nfs4 && "
	    "/rescue/mdconfig -d -u 20 && /rescue/rmdir /tmp/nfs4 /tmp/nfs4null")
	    == 0, "clean up");
	printf("kld: NFSv4 lists through nullfs\n");
}

/*
 * A file system's own cache beside the pages (docs/storage/vfs.md §16, K5): FreeBSD's fsx, mapping
 * on, on ktestfs's `data`, whose bytes are the file system's and whose pager is its own; then
 * with a slow pager. fsx's own files go to /tmp.
 */
#define	FSX_PRESSED "cd /mnt && /usr/tests/fsx/fsx -q -N 20000 -S 3 -P /tmp data " \
	">/tmp/fsx.out 2>&1; r=$?; [ $r = 0 ] || /rescue/tail -c 480 /tmp/fsx.out; exit $r"

/*
 * fsx on ktestfs's own pages while hogs take memory (docs/storage/zfs.md §8.5). The file's pager fills more pages than the
 * same run fills without the hogs: the page daemon took the file's pages, and they were filled
 * again (v_vnodepgsin, which the pagers count; without the hogs the count repeats exactly).
 */
static void
fs_module_pages_pressed(void)
{
	uint64_t calm, pressed;
	pid_t pid;

	CHECK(ktestfs_nmount(0, NULL) == 0, "nmount: %s", strerror(errno));
	calm = number("vm.stats.vm.v_vnodepgsin");
	CHECK(shell(FSX_PRESSED) == 0, "fsx before the pressure");
	calm = number("vm.stats.vm.v_vnodepgsin") - calm;
	CHECK(unmount("/mnt", 0) == 0, "%s", strerror(errno));
	CHECK(ktestfs_nmount(0, NULL) == 0, "nmount: %s", strerror(errno));
	pid = hogs_start();
	pressed = number("vm.stats.vm.v_vnodepgsin");
	CHECK(shell(FSX_PRESSED) == 0, "fsx under memory pressure");
	pressed = number("vm.stats.vm.v_vnodepgsin") - pressed;
	hogs_stop(pid);
	printf("kld: pages filled by fsx: %ju calm, %ju under pressure\n", (uintmax_t)calm,
	    (uintmax_t)pressed);
	CHECK(pressed > calm, "no page of the file was taken and filled again");
	CHECK(unmount("/mnt", 0) == 0, "%s", strerror(errno));
	printf("kld: fsx on a module's own pages under memory pressure\n");
}

static void
fs_module_pages(void)
{
	static const char *const runs[] = {
	    "cd /mnt && /usr/tests/fsx/fsx -q -N 20000 -S 7 -P /tmp data",
	    "cd /mnt && /usr/tests/fsx/fsx -q -N 20000 -S 1 -P /tmp data",
	};
	char command[256];
	int id, r;
	size_t i;

	id = kldload(DIR "ktest_fs.ko");
	CHECK(id > 0, "%s", strerror(errno));
	if (id <= 0)
		return;
	for (i = 0; i < 2 * nitems(runs); i++) {
		r = ktestfs_nmount(0, i < nitems(runs) ? NULL : "slow");
		CHECK(r == 0, "nmount: %s", strerror(errno));
		if (r != 0)
			break;
		snprintf(command, sizeof(command), "%s >/tmp/fsx.out 2>&1; r=$?; "
		    "[ $r = 0 ] || /rescue/tail -c 480 /tmp/fsx.out; exit $r",
		    runs[i % nitems(runs)]);
		CHECK(shell(command) == 0, "%s%s", runs[i % nitems(runs)],
		    i < nitems(runs) ? "" : " (slow pager)");
		CHECK(unmount("/mnt", 0) == 0, "%s", strerror(errno));
	}
	if (small_guest())
		fs_module_pages_pressed();
	CHECK(kldunload(id) == 0, "unload: %s", strerror(errno));
	(void)unlink("/tmp/data.fsxgood");
	(void)unlink("/tmp/data.fsxlog");
	(void)unlink("/tmp/fsx.out");
	printf("kld: fsx on a module's own pages\n");
}

/*
 * No page faults under a file system's locks (docs/storage/vfs.md §16, K6, FreeBSD's vn_io_fault):
 * ktestfs's `data` holds its lock across the copy, as zfs_write and zfs_read hold the range
 * lock, and its pager takes the same lock; so a write from a mapping of the file itself, and a
 * read into one, fault on pages that only that pager can fill. In a child the parent waits
 * for with a time limit: a deadlock sleeps where no signal reaches.
 */
static void
fs_module_own_mapping(void)
{
	char page[4096];
	char *map;
	pid_t pid;
	int fd, id, status, i, done;

	id = kldload(DIR "ktest_fs.ko");
	CHECK(id > 0, "%s", strerror(errno));
	if (id <= 0)
		return;
	CHECK(ktestfs_nmount(0, NULL) == 0, "nmount: %s", strerror(errno));
	fd = open("/mnt/data", O_RDWR | O_TRUNC);
	CHECK(fd >= 0, "%s", strerror(errno));
	memset(page, 'a', sizeof(page));
	CHECK(write(fd, page, sizeof(page)) == sizeof(page), "%s", strerror(errno));
	memset(page, 'b', sizeof(page));
	CHECK(write(fd, page, sizeof(page)) == sizeof(page), "%s", strerror(errno));
	pid = fork();
	if (pid == 0) {
		/* Fresh: nothing of the file is resident, so each copy faults. */
		map = mmap(NULL, 2 * sizeof(page), PROT_READ | PROT_WRITE, MAP_SHARED,
		    fd, 0);
		if (map == MAP_FAILED)
			_exit(10);
		if (pwrite(fd, map, sizeof(page), sizeof(page)) != sizeof(page))
			_exit(11);
		if (map[sizeof(page)] != 'a')
			_exit(12);
		if (pread(fd, map, sizeof(page), sizeof(page)) != sizeof(page))
			_exit(13);
		_exit(map[0] == 'a' ? 0 : 14);
	}
	done = 0;
	status = -1;
	for (i = 0; i < 200 && pid > 0 && !done; i++) {
		done = waitpid(pid, &status, WNOHANG) == pid;
		if (!done)
			usleep(50000);
	}
	CHECK(done, "a copy from the file's own mapping did not finish in 10 s (deadlock)");
	CHECK(!done || (WIFEXITED(status) && WEXITSTATUS(status) == 0),
	    "own mapping: status %#x", status);
	if (!done)
		return;
	/*
	 * copy_file_range goes to the file system when both files are of its type (K8,
	 * vn_copy_file_range); ktestfs clones, tmpfs's generic copy refuses a clone.
	 */
	{
		off_t in = 0, out = 2 * sizeof(page);
		int t;

		CHECK(copy_file_range(fd, &in, fd, &out, sizeof(page),
		    COPY_FILE_RANGE_CLONE) == sizeof(page), "clone: %s", strerror(errno));
		CHECK(in == sizeof(page) && out == 3 * (off_t)sizeof(page),
		    "offsets %jd %jd", (intmax_t)in, (intmax_t)out);
		CHECK(pread(fd, page, sizeof(page), 2 * sizeof(page)) == sizeof(page) &&
		    page[0] == 'a' && page[sizeof(page) - 1] == 'a', "the clone's bytes");
		CHECK(pathconf("/mnt/data", _PC_CLONE_BLKSIZE) == 4096,
		    "ktestfs _PC_CLONE_BLKSIZE");
		t = open("/tmp/cfr", O_RDWR | O_CREAT | O_TRUNC, 0644);
		CHECK(t >= 0 && write(t, page, sizeof(page)) == sizeof(page), "%s",
		    strerror(errno));
		in = 0;
		out = sizeof(page);
		FAILS((int)copy_file_range(t, &in, t, &out, sizeof(page),
		    COPY_FILE_RANGE_CLONE), EOPNOTSUPP);
		CHECK(copy_file_range(t, &in, t, &out, sizeof(page), 0) == sizeof(page),
		    "tmpfs copy: %s", strerror(errno));
		CHECK(pathconf("/tmp/cfr", _PC_CLONE_BLKSIZE) == 0, "tmpfs _PC_CLONE_BLKSIZE");
		if (t >= 0)
			close(t);
		unlink("/tmp/cfr");
	}
	CHECK(close(fd) == 0, "%s", strerror(errno));
	CHECK(unmount("/mnt", 0) == 0, "%s", strerror(errno));
	CHECK(kldunload(id) == 0, "unload: %s", strerror(errno));
	printf("kld: a copy from and to the file's own mapping; copy_file_range\n");
}

/*
 * A read or write whose buffer stops being mapped partway fails with EFAULT, and a write so
 * leaves the file as it was (tests/corpus/zfs/z2/partial/, FreeBSD 15.1 on UFS and ZFS).
 */
static void
partial_faults(const char *path)
{
	struct stat st;
	char *buf;
	long pg = getpagesize();
	int fd;

	buf = mmap(NULL, 3 * pg, PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE, -1, 0);
	CHECK(buf != MAP_FAILED, "%s", strerror(errno));
	if (buf == MAP_FAILED)
		return;
	memset(buf, 'w', 3 * pg);
	mprotect(buf + 2 * pg, pg, PROT_NONE);
	fd = open(path, O_RDWR | O_CREAT | O_TRUNC, 0644);
	CHECK(fd >= 0, "%s: %s", path, strerror(errno));
	FAILS((int)write(fd, buf + pg / 2, 2 * pg), EFAULT);
	CHECK(fstat(fd, &st) == 0 && st.st_size == 0, "%s: size %jd after a failed write",
	    path, (intmax_t)st.st_size);
	FAILS((int)write(fd, buf + 2 * pg, pg), EFAULT);
	CHECK(ftruncate(fd, 4 * pg) == 0, "%s", strerror(errno));
	FAILS((int)pread(fd, buf + pg / 2, 2 * pg, 0), EFAULT);
	FAILS((int)pread(fd, buf + 2 * pg, pg, 0), EFAULT);
	close(fd);
	munmap(buf, 3 * pg);
}

static void
fs_module_partial(void)
{
	int id;

	id = kldload(DIR "ktest_fs.ko");
	CHECK(id > 0, "%s", strerror(errno));
	if (id <= 0)
		return;
	CHECK(ktestfs_nmount(0, NULL) == 0, "nmount: %s", strerror(errno));
	partial_faults("/mnt/data");
	CHECK(unmount("/mnt", 0) == 0, "%s", strerror(errno));
	CHECK(kldunload(id) == 0, "unload: %s", strerror(errno));
	printf("kld: a transfer faulting partway\n");
}

/*
 * Appenders whose writes go in pieces (K6: io_hold_cnt pages at a time, the source's untouched
 * pages brought in before each) keep their records whole: the range lock holds the file for
 * each, as vn_io_fault's does.
 */
static void
fs_module_appenders(void)
{
	enum { RECORDS = 64, PG = 4096, REC = 40 * PG };
	char *buf, c;
	int fd, id, i, i2, k, status, bad, go[2];
	pid_t pids[2];

	id = kldload(DIR "ktest_fs.ko");
	CHECK(id > 0, "%s", strerror(errno));
	if (id <= 0)
		return;
	CHECK(ktestfs_nmount(0, NULL) == 0, "nmount: %s", strerror(errno));
	fd = open("/mnt/data", O_RDWR | O_TRUNC);
	CHECK(fd >= 0, "%s", strerror(errno));
	close(fd);
	CHECK(pipe(go) == 0, "%s", strerror(errno));
	for (k = 0; k < 2; k++) {
		pids[k] = fork();
		if (pids[k] == 0) {
			close(go[1]);
			fd = open("/mnt/data", O_WRONLY | O_APPEND);
			if (fd < 0 || read(go[0], &c, 1) != 0)
				_exit(10);
			for (i = 0; i < RECORDS; i++) {
				buf = mmap(NULL, REC, PROT_READ | PROT_WRITE,
				    MAP_ANON | MAP_PRIVATE, -1, 0);
				if (buf == MAP_FAILED)
					_exit(11);
				/* The odd pages untouched: a write in three pieces, faulting. */
				for (i2 = 0; i2 < REC; i2 += 2 * PG)
					memset(buf + i2, 'p' + k, PG);
				if (write(fd, buf, REC) != REC)
					_exit(12);
				munmap(buf, REC);
			}
			_exit(0);
		}
	}
	/* Both start together, as the pipe closes. */
	usleep(100000);
	close(go[0]);
	close(go[1]);
	for (k = 0; k < 2; k++)
		CHECK(pids[k] > 0 && waitpid(pids[k], &status, 0) == pids[k] &&
		    WIFEXITED(status) && WEXITSTATUS(status) == 0, "appender %d", k);
	buf = malloc(REC);
	fd = open("/mnt/data", O_RDONLY);
	bad = buf == NULL || fd < 0;
	for (i = 0; !bad && i < 2 * RECORDS; i++) {
		if (read(fd, buf, REC) != REC)
			bad = 1;
		for (k = 1; !bad && k < REC; k++)
			if (buf[k] != ((k / PG) % 2 == 0 ? buf[0] : 0))
				bad = 1;
		if (buf[0] != 'p' && buf[0] != 'q')
			bad = 1;
	}
	CHECK(!bad && read(fd, buf, 1) == 0, "a record torn at %d", i);
	free(buf);
	close(fd);
	CHECK(unmount("/mnt", 0) == 0, "%s", strerror(errno));
	CHECK(kldunload(id) == 0, "unload: %s", strerror(errno));
	printf("kld: appenders in pieces keep their records whole\n");
}

/*
 * docs/storage/zfs.md §14 with a mapping: a file open and mapped across a forced unmount
 * and the module's unload, then touched. FreeBSD's answer (tests/corpus/zfs/z2/doomed/): the
 * mapping is plain memory with no signal, the file answers ENXIO. Page 0 was read before, page
 * 1 never touched, page 2 stored to before: reclaim writes the pages back and gives up the
 * clean ones, so all read zero, as on UFS; where the writing fails (failputs, as ZFS's does
 * while it is torn down), page 2 stays dirty and keeps its 'w', as on ZFS. Stores stick. In a
 * child, so a fault there cannot take the test with it.
 */
static void
fs_module_doomed_mapping_as(const char *opt, int page2)
{
	char page[4096];
	int go[2], ready[2], fd, id, status, i, done;
	pid_t pid;
	char c = 0;

	id = kldload(DIR "ktest_fs.ko");
	CHECK(id > 0, "%s", strerror(errno));
	if (id <= 0)
		return;
	CHECK(ktestfs_nmount(0, opt) == 0, "nmount: %s", strerror(errno));
	fd = open("/mnt/data", O_RDWR | O_TRUNC);
	CHECK(fd >= 0, "%s", strerror(errno));
	memset(page, 'a', sizeof(page));
	for (i = 0; i < 3; i++)
		CHECK(write(fd, page, sizeof(page)) == sizeof(page), "%s", strerror(errno));
	CHECK(pipe(go) == 0 && pipe(ready) == 0, "%s", strerror(errno));
	pid = fork();
	if (pid == 0) {
		volatile char *map;

		map = mmap(NULL, 3 * sizeof(page), PROT_READ | PROT_WRITE, MAP_SHARED,
		    fd, 0);
		if (map == MAP_FAILED)
			_exit(10);
		if (map[0] != 'a')
			_exit(11);
		map[2 * sizeof(page)] = 'w';
		(void)write(ready[1], &c, 1);
		if (read(go[0], &c, 1) != 1)
			_exit(12);
		if (map[0] != 0)
			_exit(13);
		if (map[sizeof(page)] != 0)
			_exit(14);
		if (map[2 * sizeof(page)] != page2)
			_exit(15);
		map[0] = 'y';
		map[sizeof(page)] = 'z';
		if (map[0] != 'y' || map[sizeof(page)] != 'z')
			_exit(16);
		if (pread(fd, page, 1, 0) != -1 || errno != ENXIO)
			_exit(17);
		_exit(munmap(__DEVOLATILE(void *, map), 3 * sizeof(page)) == 0 ? 0 : 18);
	}
	CHECK(pid > 0 && read(ready[0], &c, 1) == 1, "the child did not map");
	CHECK(unmount("/mnt", MNT_FORCE) == 0, "%s", strerror(errno));
	done = 0;
	for (i = 0; i < 100 && !done; i++) {
		done = kldunload(id) == 0;
		if (!done)
			usleep(10000);
	}
	CHECK(done, "unload with a mapping left: %s", strerror(errno));
	(void)write(go[1], &c, 1);
	done = 0;
	status = -1;
	for (i = 0; i < 200 && pid > 0 && !done; i++) {
		done = waitpid(pid, &status, WNOHANG) == pid;
		if (!done)
			usleep(50000);
	}
	CHECK(done && WIFEXITED(status) && WEXITSTATUS(status) == 0,
	    "the doomed mapping%s%s: status %#x", opt != NULL ? ", " : "",
	    opt != NULL ? opt : "", status);
	close(fd);
	close(go[0]);
	close(go[1]);
	close(ready[0]);
	close(ready[1]);
}

static void
fs_module_doomed_mapping(void)
{
	long before, after, pages, pages_after, held, held_after;
	int i;

	fs_module_doomed_mapping_as(NULL, 0);
	fs_module_doomed_mapping_as("failputs", 'w');
	/* And they leave nothing behind (docs/storage/zfs.md §14), a page kept dirty included. */
	before = heap_count("vm.heap_live");
	pages = heap_count("vm.heap_pages");
	held = (long)number("vm.stats.vm.v_active_count");
	for (i = 0; i < 8; i++) {
		fs_module_doomed_mapping_as(NULL, 0);
		fs_module_doomed_mapping_as("failputs", 'w');
	}
	after = heap_count("vm.heap_live");
	pages_after = heap_count("vm.heap_pages");
	held_after = (long)number("vm.stats.vm.v_active_count");
	printf("kld: 16 doomed mappings: heap %ld to %ld, heap pages %ld to %ld, "
	    "object pages %ld to %ld\n", before, after, pages, pages_after, held,
	    held_after);
	/*
	 * Each round's objects, gone, leave their allocations on the page daemon's list of pager
	 * objects until the list's next pruning (sys/vm's PAGED), which a pass of the daemon does:
	 * a mapping's file and the twin its dirty pages are written through, two each at most. A
	 * pass inside the window prunes some of what was left before it as well; one before the
	 * window leaves all of it to the count (29 a window, 16 rounds, when the pass came
	 * earlier).
	 */
	CHECK(after - before < 8 + 2 * 16, "%ld allocations more", after - before);
	CHECK(pages_after - pages < 8, "%ld heap pages more", pages_after - pages);
	CHECK(held_after - held < 8, "%ld object pages more", held_after - held);
	printf("kld: a mapping across a forced unmount and the unload\n");
}

/* Rounds of ktest_fs leave nothing behind (docs/storage/zfs.md §14). */
static void
fs_module_rounds(void)
{
	long before, after, pages, pages_after;
	int i;

	for (i = 0; i < 2; i++) {
		if (!fs_module_once())
			return;
	}
	before = heap_count("vm.heap_live");
	pages = heap_count("vm.heap_pages");
	for (i = 0; i < 8; i++) {
		if (!fs_module_once())
			return;
	}
	after = heap_count("vm.heap_live");
	pages_after = heap_count("vm.heap_pages");
	printf("kld: heap %ld before 8 rounds of ktest_fs, %ld after\n", before,
	    after);
	CHECK(after - before < 8, "%ld allocations more", after - before);
	CHECK(pages_after - pages < 8, "%ld pages more", pages_after - pages);
}

/*
 * ktest_fs.ko: a file system type a module registers (docs/storage/vfs.md §16, K1).
 * Listed and counted as FreeBSD's types are, mounted by nmount (not the old
 * mount(2), which it has no interface for), updated by itself, setting a flag
 * of its mount; and its module stays while anything of a mount of it does.
 */
static void
fs_module(void)
{
	static const char text[] = "hello from a module's file system\n";
	struct xvfsconf vfc;
	struct statfs sf;
	char buf[64];
	int fd, i, id, unloaded;

	if (access(DIR "ktest_fs.ko", F_OK) != 0)
		return;
	FAILS(getvfsbyname("ktestfs", &vfc), ENOENT);
	id = kldload(DIR "ktest_fs.ko");
	CHECK(id > 0, "%s", strerror(errno));
	if (id <= 0)
		return;
	CHECK(getvfsbyname("ktestfs", &vfc) == 0 && vfc.vfc_refcount == 0,
	    "getvfsbyname: %s", strerror(errno));
	FAILS(mount("ktestfs", "/mnt", 0, NULL), EOPNOTSUPP);
	CHECK(ktestfs_nmount(MNT_RDONLY, NULL) == 0, "nmount: %s",
	    strerror(errno));
	CHECK(getvfsbyname("ktestfs", &vfc) == 0 && vfc.vfc_refcount == 1,
	    "refcount %d", vfc.vfc_refcount);
	CHECK(modfind("ktest_fs") > 0, "modfind: %s", strerror(errno));
	/* mount(8) lists it as fstab would have it. */
	CHECK(zfs_run("/rescue/mount", "-p", NULL, NULL, NULL, NULL, NULL) == 0,
	    "mount -p");
	SAYS("kt0\t\t\t/mnt\t\t\tktestfs\tro\t\t0 0");
	CHECK(statfs("/mnt", &sf) == 0 && strcmp(sf.f_fstypename, "ktestfs") ==
	    0 && strcmp(sf.f_mntfromname, "kt0") == 0 &&
	    (sf.f_flags & MNT_RDONLY) != 0 && (sf.f_flags & MNT_NOATIME) == 0,
	    "statfs: %s %s %#jx", sf.f_fstypename, sf.f_mntfromname,
	    (uintmax_t)sf.f_flags);
	/* Its own fsid and st_dev (modules/ktest-fs/src/fs.rs, FSID and DEV). */
	CHECK(sf.f_fsid.val[0] == 0x6b746673 && sf.f_fsid.val[1] == 0x0ddba11,
	    "fsid %#x %#x", sf.f_fsid.val[0], sf.f_fsid.val[1]);
	{
		struct stat st;

		CHECK(stat("/mnt/hello", &st) == 0 &&
		    st.st_dev == 0x6b7466730ddba11eULL, "st_dev %#jx",
		    (uintmax_t)st.st_dev);
	}
	fd = open("/mnt/hello", O_RDONLY);
	CHECK(fd >= 0 && read(fd, buf, sizeof(buf)) == (ssize_t)strlen(text) &&
	    memcmp(buf, text, strlen(text)) == 0, "hello: %s", strerror(errno));
	CHECK(ktestfs_nmount(MNT_UPDATE | MNT_RDONLY, "atimeoff") == 0,
	    "update: %s", strerror(errno));
	CHECK(statfs("/mnt", &sf) == 0 && (sf.f_flags & MNT_NOATIME) != 0,
	    "flags after the update %#jx", (uintmax_t)sf.f_flags);
	FAILS(kldunload(id), EBUSY);
	/*
	 * A forced unmount ends the mount though the file stays open (delmntque,
	 * vfs_mount_destroy), so the module goes; the file is dead, and answers as
	 * FreeBSD's do (tests/corpus/zfs/z2/doomed/).
	 */
	CHECK(unmount("/mnt", MNT_FORCE) == 0, "%s", strerror(errno));
	unloaded = 0;
	for (i = 0; i < 100 && !unloaded; i++) {
		unloaded = kldunload(id) == 0;
		if (!unloaded) {
			CHECK(errno == EBUSY, "%s", strerror(errno));
			usleep(10000);
		}
	}
	CHECK(unloaded, "the module stayed after a forced unmount");
	FAILS(pread(fd, buf, sizeof(buf), 0), ENXIO);
	FAILS((int)read(fd, buf, sizeof(buf)), ENXIO);
	{
		struct stat st;

		FAILS(fstat(fd, &st), EBADF);
		FAILS(fstatfs(fd, &sf), EBADF);
		FAILS((int)lseek(fd, 0, SEEK_END), EBADF);
	}
	CHECK(fd < 0 || close(fd) == 0, "%s", strerror(errno));
	FAILS(getvfsbyname("ktestfs", &vfc), ENOENT);
	FAILS(modfind("ktest_fs"), ENOENT);
	CHECK(ktestfs_nmount(MNT_RDONLY, NULL) != 0, "mounted after unload");
	printf("kld: a module's file system\n");
	nfs4_through_nullfs();
	fs_module_pages();
	fs_module_own_mapping();
	fs_module_partial();
	fs_module_appenders();
	fs_module_doomed_mapping();
	fs_module_decides();
	fs_module_rounds();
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

/*
 * A reboot with a dataset mounted (docs/storage/zfs.md §14), in two boots of one case: the
 * first makes a pool on the case's disk, mounts a dataset, writes (a file synced, one not, one
 * held open and written to) and calls reboot(2), which unmounts what is mounted and resets; the
 * second finds the pool, imports it as it is (no force: the first boot never exported it),
 * reads what was written, and scrubs it clean.
 */
static int
zfs_reboot(void)
{
	static char out[8192];
	char *list[] = { __DECONST(char *, "/rescue/zpool"), __DECONST(char *, "import"),
	    __DECONST(char *, "-d"), __DECONST(char *, "/dev"), NULL };
	char disk[16], command[256];
	int id, fd;

	CHECK(find_disk(192 << 20, disk, sizeof(disk)), "no disk for the reboot case");
	id = kldload(MODULE);
	CHECK(id > 0, "%s", strerror(errno));
	if (id <= 0)
		return (1);
	CHECK(shell("/rescue/mkdir /tmp/zreboot") == 0, "mkdir");
	(void)run(list, out, sizeof(out));
	if (strstr(out, "abzreboot") == NULL) {
		snprintf(command, sizeof(command),
		    "/rescue/zpool create -m none abzreboot /dev/%s", disk);
		CHECK(shell(command) == 0, "create");
		CHECK(shell("/rescue/zfs create -o mountpoint=legacy abzreboot/r && "
		    "/rescue/mount -t zfs abzreboot/r /tmp/zreboot") == 0, "mount");
		CHECK(shell("echo synced > /tmp/zreboot/synced && /rescue/sync && "
		    "echo unsynced > /tmp/zreboot/unsynced && /rescue/mkdir /tmp/zreboot/d && "
		    "echo inside > /tmp/zreboot/d/f") == 0, "write");
		fd = open("/tmp/zreboot/open", O_RDWR | O_CREAT, 0644);
		CHECK(fd >= 0 && write(fd, "held", 4) == 4, "%s", strerror(errno));
		printf("kld: rebooting with a dataset mounted\n");
		fflush(stdout);
		reboot(0);
		CHECK(0, "reboot returned: %s", strerror(errno));
		return (1);
	}
	/* The second boot: the pool as the first left it, imported without force. */
	ZPOOL("import", "-N", "-ocachefile=none", "abzreboot", NULL, NULL);
	CHECK(shell("/rescue/mount -t zfs abzreboot/r /tmp/zreboot") == 0, "mount");
	CHECK(shell("/rescue/test \"$(/rescue/cat /tmp/zreboot/synced)\" = synced && "
	    "/rescue/test \"$(/rescue/cat /tmp/zreboot/unsynced)\" = unsynced && "
	    "/rescue/test \"$(/rescue/cat /tmp/zreboot/d/f)\" = inside && "
	    "/rescue/test \"$(/rescue/cat /tmp/zreboot/open)\" = held") == 0,
	    "what the first boot wrote");
	CHECK(shell("/rescue/umount /tmp/zreboot") == 0, "unmount");
	CHECK(shell("/rescue/zpool scrub -w abzreboot") == 0, "scrub");
	{
		char *status[] = { __DECONST(char *, "/rescue/zpool"),
		    __DECONST(char *, "status"), __DECONST(char *, "abzreboot"), NULL };

		(void)run(status, out, sizeof(out));
		CHECK(strstr(out, "with 0 errors") != NULL, "scrub result: %s", out);
	}
	ZPOOL("export", "abzreboot", NULL, NULL, NULL, NULL);
	CHECK(kldunload(id) == 0, "%s", strerror(errno));
	printf("kld: a reboot with a dataset mounted left a pool that imports clean\n");
	return (0);
}

int
main(void)
{
	uint32_t n;
	int fd, id;

	if (access(DIR MODULE ".ko", F_OK) != 0)
		return (0);
	{
		char value[8];

		if (kenv(KENV_GET, "abyss.test.zfs_reboot", value, sizeof(value)) > 0)
			return (zfs_reboot());
	}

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
	fs_module();

	securelevel();
	if (!failed)
		printf("kld: passed\n");
	return (failed);
}
