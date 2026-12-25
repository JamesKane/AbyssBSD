/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * The speed record of docs/storage/zfs.md §13 (recorded, not gated): sequential and small-file
 * work on a mounted dataset.  The same function runs in tests/user/kld.c on AbyssBSD and, through
 * tests/zfs/speed-main.c, on FreeBSD, so that both print the same lines.
 */

#include <sys/stat.h>
#include <sys/types.h>

#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#define	SPEED_SEQ	(32u << 20)	/* the sequential file, bytes */
#define	SPEED_CHUNK	(128u << 10)	/* one write or read, a record */
#define	SPEED_FILES	2000		/* small files made */
#define	SPEED_SMALL	4096		/* the size of each */

static double
speed_now(void)
{
	struct timespec ts;

	clock_gettime(CLOCK_MONOTONIC, &ts);
	return ((double)ts.tv_sec * 1000.0 + (double)ts.tv_nsec / 1e6);
}

/*
 * Runs the record in `dir` (a directory of a mounted dataset) and prints one line for each
 * measure, in milliseconds; returns 0, or -1 if something could not be done.
 */
static int
zfs_speed(const char *dir, const char *label)
{
	char path[256];
	unsigned char *buf;
	double t0, t1;
	size_t i;
	int fd;

	buf = malloc(SPEED_CHUNK);
	if (buf == NULL)
		return (-1);
	/* Data that does not compress: a fixed pseudo-random sequence. */
	{
		uint64_t x = 88172645463325252ull;

		for (i = 0; i < SPEED_CHUNK; i++) {
			x ^= x << 13;
			x ^= x >> 7;
			x ^= x << 17;
			buf[i] = (unsigned char)(x >> 24);
		}
	}

	snprintf(path, sizeof(path), "%s/speed-seq", dir);
	t0 = speed_now();
	fd = open(path, O_CREAT | O_TRUNC | O_WRONLY, 0644);
	if (fd < 0)
		return (-1);
	for (i = 0; i < SPEED_SEQ / SPEED_CHUNK; i++) {
		buf[0] = (unsigned char)i;
		if (write(fd, buf, SPEED_CHUNK) != (ssize_t)SPEED_CHUNK)
			return (-1);
	}
	fsync(fd);
	close(fd);
	t1 = speed_now();
	printf("zfs speed: %s: sequential write %u MiB and fsync: %.0f ms\n", label,
	    SPEED_SEQ >> 20, t1 - t0);

	t0 = speed_now();
	fd = open(path, O_RDONLY);
	if (fd < 0)
		return (-1);
	while (read(fd, buf, SPEED_CHUNK) > 0)
		;
	close(fd);
	t1 = speed_now();
	printf("zfs speed: %s: sequential read %u MiB (cached): %.0f ms\n", label,
	    SPEED_SEQ >> 20, t1 - t0);

	t0 = speed_now();
	for (i = 0; i < SPEED_FILES; i++) {
		snprintf(path, sizeof(path), "%s/speed-%zu", dir, i);
		fd = open(path, O_CREAT | O_TRUNC | O_WRONLY, 0644);
		if (fd < 0 || write(fd, buf, SPEED_SMALL) != (ssize_t)SPEED_SMALL)
			return (-1);
		close(fd);
	}
	t1 = speed_now();
	printf("zfs speed: %s: create %u files of %u bytes: %.0f ms\n", label, SPEED_FILES,
	    SPEED_SMALL, t1 - t0);

	t0 = speed_now();
	for (i = 0; i < SPEED_FILES; i++) {
		snprintf(path, sizeof(path), "%s/speed-%zu", dir, i);
		fd = open(path, O_RDONLY);
		if (fd < 0 || read(fd, buf, SPEED_SMALL) != (ssize_t)SPEED_SMALL)
			return (-1);
		close(fd);
	}
	t1 = speed_now();
	printf("zfs speed: %s: read them again: %.0f ms\n", label, t1 - t0);

	t0 = speed_now();
	for (i = 0; i < SPEED_FILES; i++) {
		snprintf(path, sizeof(path), "%s/speed-%zu", dir, i);
		if (unlink(path) != 0)
			return (-1);
	}
	snprintf(path, sizeof(path), "%s/speed-seq", dir);
	unlink(path);
	t1 = speed_now();
	printf("zfs speed: %s: remove them and the large file: %.0f ms\n", label, t1 - t0);
	free(buf);
	return (0);
}
