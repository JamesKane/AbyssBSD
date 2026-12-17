/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * zfsprobe: what the differential scenario for ZFS (tests/diff/scenarios/zfs.sh) asks a file
 * system that no stock tool prints. Each mode prints one line.
 *
 *   zfsprobe iosize PATH            statfs's f_iosize and f_mntfromname
 *   zfsprobe fallocate FILE OFF LEN posix_fallocate, then the file's size
 *   zfsprobe clone SRC DST          copy_file_range of the whole of SRC into a new DST
 *   zfsprobe project FILE           the project identifier and flags (FS_IOC_FSGETXATTR)
 */
#include <sys/param.h>
#include <sys/ioccom.h>
#include <sys/mount.h>
#include <sys/stat.h>

#include <err.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

struct xattr {
	uint32_t xflags;
	uint32_t extsize;
	uint32_t nextents;
	uint32_t projid;
	uint32_t cowextsize;
	uint8_t pad[8];
};
#define	GETXATTR _IOR('X', 31, struct xattr)

int
main(int argc, char **argv)
{
	struct statfs sf;
	struct stat st;
	int fd, out, e;

	if (argc < 3)
		errx(2, "usage");
	if (strcmp(argv[1], "iosize") == 0) {
		if (statfs(argv[2], &sf) != 0)
			err(1, "statfs");
		printf("iosize %ju from %s\n", (uintmax_t)sf.f_iosize, sf.f_mntfromname);
	} else if (strcmp(argv[1], "fallocate") == 0 && argc == 5) {
		fd = open(argv[2], O_RDWR | O_CREAT, 0644);
		if (fd < 0)
			err(1, "open");
		e = posix_fallocate(fd, atoll(argv[3]), atoll(argv[4]));
		if (fstat(fd, &st) != 0)
			err(1, "fstat");
		printf("posix_fallocate: %s, size %jd\n", e == 0 ? "0" : strerror(e),
		    (intmax_t)st.st_size);
	} else if (strcmp(argv[1], "clone") == 0 && argc == 4) {
		ssize_t n;

		fd = open(argv[2], O_RDONLY);
		out = open(argv[3], O_WRONLY | O_CREAT | O_EXCL, 0644);
		if (fd < 0 || out < 0 || fstat(fd, &st) != 0)
			err(1, "open");
		n = copy_file_range(fd, NULL, out, NULL, st.st_size, 0);
		printf("copy_file_range: %s\n", n == st.st_size ? "all" : "short or failed");
	} else if (strcmp(argv[1], "project") == 0) {
		struct xattr x;

		fd = open(argv[2], O_RDONLY);
		if (fd < 0)
			err(1, "open");
		memset(&x, 0, sizeof(x));
		if (ioctl(fd, GETXATTR, &x) != 0)
			err(1, "ioctl");
		printf("project %u%s\n", x.projid,
		    (x.xflags & 0x20000000) != 0 ? ", inherited by new files" : "");
	} else
		errx(2, "usage");
	return (0);
}
