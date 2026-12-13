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
 * unloads while other processes do I/O.  Without the module files (on FreeBSD)
 * it does nothing; without the device it checks all but the I/O.
 *
 * With the kenv variable abyss.test.kld_securelevel set, it ends by raising
 * kern.securelevel, which cannot be lowered again, and checks that nothing
 * loads or unloads then.  Only a boot that runs no other program sets it.
 *
 * Exits 0 on success; prints what failed otherwise.
 */

#include <sys/param.h>
#include <sys/linker.h>
#include <sys/module.h>
#include <sys/stat.h>
#include <sys/sysctl.h>
#include <sys/wait.h>

#include <errno.h>
#include <fcntl.h>
#include <kenv.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define	DIR	"/boot/kernel/"
#define	MODULE	"ktest_edu"
#define	NODE	"/dev/edu0"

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

static void
stress(void)
{
	pid_t users[3];
	size_t i;
	int held, id, round, status;

	for (i = 0; i < nitems(users); i++) {
		users[i] = fork();
		if (users[i] == 0)
			user();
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

	securelevel();
	if (!failed)
		printf("kld: passed\n");
	return (failed);
}
