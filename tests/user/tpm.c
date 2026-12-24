/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * tpm: /dev/tpm0 (tpmtis). The node is root's, mode 0600. A write sends one
 * command, and reads bring its response, in as many pieces as they like,
 * then nothing. Each open has its own response, and commands of several
 * processes do not mix. A command shorter than a header is EINVAL, one
 * longer than the buffer E2BIG, one with fewer bytes than it says EIO, after
 * which the TPM still works; ioctl is ENOTTY.
 *
 * The commands only ask: the TPM's version, random bytes, and a register's
 * value. Nothing in the TPM is changed, so it can run on a real machine.
 * Takes the device as its argument; without one it skips.
 * Exits 0 on success; prints what failed otherwise.
 */

#include <sys/param.h>
#include <sys/endian.h>
#include <sys/ioctl.h>
#include <sys/stat.h>
#include <sys/wait.h>

#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

#define	HEADER	10
#define	CHILDREN	6
#define	ROUNDS	20

static int failed;

#define	CHECK(cond, ...) do {						\
	if (!(cond)) {							\
		printf("tpm: line %d: %s: ", __LINE__, #cond);		\
		printf(__VA_ARGS__);					\
		printf("\n");						\
		failed = 1;						\
	}								\
} while (0)

#define	FAILS(e, n)	do {						\
	errno = 0;							\
	CHECK((e) == -1 && errno == (n), "%s", strerror(errno));	\
} while (0)

/* TPM2_GetRandom(n) */
static size_t
get_random(uint8_t *c, uint16_t n)
{

	be16enc(c, 0x8001);
	be32enc(c + 2, 12);
	be32enc(c + 6, 0x17b);
	be16enc(c + 10, n);
	return (12);
}

/* Sends a command and reads its response; its length, or -1. */
static ssize_t
ask(int fd, const uint8_t *c, size_t len, uint8_t *r, size_t room)
{

	if (write(fd, c, len) != (ssize_t)len)
		return (-1);
	return (read(fd, r, room));
}

/* n random bytes, the response's length telling them from another's. */
static void
random_bytes(int fd, uint16_t n)
{
	uint8_t c[12], r[128];
	ssize_t got;

	got = ask(fd, c, get_random(c, n), r, sizeof(r));
	CHECK(got == HEADER + 2 + n, "%zd for %u: %s", got, n,
	    strerror(errno));
	if (got != HEADER + 2 + n)
		return;
	CHECK(be16dec(r) == 0x8001 && be32dec(r + 2) == (uint32_t)got &&
	    be32dec(r + 6) == 0 && be16dec(r + 10) == n, "a bad response");
}

int
main(int argc, char **argv)
{
	/* TPM2_GetCapability(TPM_PROPERTIES, FAMILY_INDICATOR, 1) */
	static const uint8_t family[] = { 0x80, 0x01, 0, 0, 0, 22, 0, 0, 0x01,
	    0x7a, 0, 0, 0, 6, 0, 0, 0x01, 0x00, 0, 0, 0, 1 };
	/* TPM2_PCR_Read(SHA-256, register 0) */
	static const uint8_t pcr[] = { 0x80, 0x01, 0, 0, 0, 20, 0, 0, 0x01,
	    0x7e, 0, 0, 0, 1, 0, 0x0b, 3, 1, 0, 0 };
	static uint8_t big[4097];
	uint8_t c[12], r[256], r2[256];
	struct stat st;
	pid_t pids[CHILDREN];
	ssize_t n, m;
	int fd, fd2, i, j, status;

	if (argc < 2) {
		printf("tpm: no device given, skipped\n");
		return (0);
	}
	CHECK(stat(argv[1], &st) == 0, "%s", strerror(errno));
	CHECK(S_ISCHR(st.st_mode) && (st.st_mode & ALLPERMS) == 0600 &&
	    st.st_uid == 0 && st.st_gid == 0, "%o %u %u", st.st_mode,
	    st.st_uid, st.st_gid);
	fd = open(argv[1], O_RDWR);
	fd2 = open(argv[1], O_RDWR);
	if (fd < 0 || fd2 < 0) {
		printf("tpm: %s: %s\n", argv[1], strerror(errno));
		return (1);
	}

	/* Nothing to read before a command. */
	CHECK(read(fd, r, sizeof(r)) == 0, "%s", strerror(errno));

	/*
	 * Firmware starts the TPM, but the virtual machine's knows nothing of
	 * it: TPM_RC_INITIALIZE. TPM2_Startup(CLEAR) then, once.
	 */
	n = ask(fd, c, get_random(c, 8), r, sizeof(r));
	if (n == HEADER && be32dec(r + 6) == 0x100) {
		get_random(c, 0);
		be32enc(c + 6, 0x144);
		n = ask(fd, c, 12, r, sizeof(r));
		CHECK(n == HEADER && be32dec(r + 6) == 0, "%zd", n);
	}

	/* "2.0", read in pieces. */
	CHECK(write(fd, family, sizeof(family)) == sizeof(family), "%s",
	    strerror(errno));
	for (n = 0; (m = read(fd, r + n, 7)) > 0; n += m)
		;
	CHECK(m == 0 && n == 27, "%zd, %zd", m, n);
	CHECK(be32dec(r + 6) == 0 && memcmp(r + 23, "2.0", 4) == 0,
	    "response code %#x", be32dec(r + 6));

	/* Each open has its own response. */
	CHECK(write(fd, c, get_random(c, 8)) == 12, "%s", strerror(errno));
	CHECK(write(fd2, c, get_random(c, 16)) == 12, "%s", strerror(errno));
	n = read(fd, r, sizeof(r));
	m = read(fd2, r2, sizeof(r2));
	CHECK(n == 20 && m == 28, "%zd, %zd", n, m);

	/* A second command replaces a response not read. */
	CHECK(write(fd, c, get_random(c, 8)) == 12, "%s", strerror(errno));
	random_bytes(fd, 5);
	CHECK(read(fd, r, sizeof(r)) == 0, "%s", strerror(errno));

	/* The register reads the same twice. */
	n = ask(fd, pcr, sizeof(pcr), r, sizeof(r));
	m = ask(fd2, pcr, sizeof(pcr), r2, sizeof(r2));
	CHECK(n > HEADER && n == m && memcmp(r, r2, n) == 0, "%zd, %zd", n,
	    m);

	/* An error of the TPM's is a response like any other. */
	get_random(c, 8);
	be32enc(c + 6, 0x1);
	n = ask(fd, c, 12, r, sizeof(r));
	CHECK(n == HEADER && be32dec(r + 6) != 0, "%zd", n);

	get_random(c, 8);
	FAILS(write(fd, c, HEADER - 1), EINVAL);
	FAILS(write(fd, big, sizeof(big)), E2BIG);
	be32enc(c + 2, 13);
	FAILS(write(fd, c, 12), EIO);
	random_bytes(fd, 9);
	FAILS(ioctl(fd, _IO('t', 1)), ENOTTY);

	for (i = 0; i < CHILDREN; i++) {
		fflush(stdout);
		pids[i] = fork();
		if (pids[i] == 0) {
			failed = 0;
			fd = open(argv[1], O_RDWR);
			for (j = 0; j < ROUNDS; j++)
				random_bytes(fd, 3 + 2 * i);
			fflush(stdout);
			_exit(failed);
		}
		CHECK(pids[i] > 0, "%s", strerror(errno));
	}
	for (i = 0; i < CHILDREN; i++) {
		CHECK(waitpid(pids[i], &status, 0) == pids[i], "%s",
		    strerror(errno));
		CHECK(status == 0, "child %d: %#x", i, status);
	}
	return (failed);
}
