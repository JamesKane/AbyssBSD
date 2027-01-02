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
 *   zfsprobe fh PATH                PATH's handle (lgetfh), and the file found by it
 *   zfsprobe fhforge FILE           what handles made from FILE's find; then FILE removed
 *   zfsprobe fhsnap FILE DIR        a snapshot's FILE by its handle given to DIR's dataset
 */
#include <sys/param.h>
#include <sys/ioccom.h>
#include <sys/mount.h>
#include <sys/stat.h>

#include <err.h>
#include <errno.h>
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

/* What fhstat() says of `fh`: the file `want` describes, another, or the error. */
static const char *
found(const fhandle_t *fh, const struct stat *want)
{
	struct stat got;

	if (fhstat(fh, &got) != 0)
		return (strerror(errno));
	return (got.st_ino == want->st_ino && got.st_dev == want->st_dev ?
	    "the file" : "another file");
}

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
	} else if (strcmp(argv[1], "fh") == 0) {
		fhandle_t fh;

		memset(&fh, 0, sizeof(fh));
		if (lgetfh(argv[2], &fh) != 0) {
			printf("lgetfh: %s\n", strerror(errno));
			return (0);
		}
		if (lstat(argv[2], &st) != 0)
			err(1, "lstat");
		/* zfid_short_t: six bytes of object number, four of generation. */
		printf("length %u, generation %s, fhstat: %s", fh.fh_fid.fid_len,
		    memcmp((char *)&fh.fh_fid + 8, "\0\0\0", 4) == 0 ? "0" : "set",
		    found(&fh, &st));
		fd = fhopen(&fh, O_RDONLY);
		printf(", fhopen: %s\n", fd >= 0 ? "0" : strerror(errno));
	} else if (strcmp(argv[1], "fhforge") == 0) {
		fhandle_t fh, bad;
		char *fid;

		memset(&fh, 0, sizeof(fh));
		if (getfh(argv[2], &fh) != 0 || stat(argv[2], &st) != 0)
			err(1, "getfh");
		printf("as made: %s", found(&fh, &st));
		bad = fh;
		fid = (char *)&bad.fh_fid;
		fid[8] ^= 1;
		printf("; another generation: %s", found(&bad, &st));
		bad = fh;
		fid[2] = 0x56, fid[3] = 0x34, fid[4] = 0x12, fid[5] = 0;
		printf("; no such object: %s", found(&bad, &st));
		bad = fh;
		bad.fh_fid.fid_len = 12;
		printf("; another length: %s", found(&bad, &st));
		if (unlink(argv[2]) != 0)
			err(1, "unlink");
		printf("; removed: %s\n", found(&fh, &st));
	} else if (strcmp(argv[1], "fhsnap") == 0 && argc == 4) {
		fhandle_t fh, bad;
		char *fid;

		memset(&fh, 0, sizeof(fh));
		if (getfh(argv[2], &fh) != 0 || stat(argv[2], &st) != 0 ||
		    statfs(argv[3], &sf) != 0)
			err(1, "getfh");
		/* zfid_long_t: then six bytes of the snapshot's number, and two. */
		fh.fh_fsid = sf.f_fsid;
		printf("by the dataset: %s", found(&fh, &st));
		bad = fh;
		fid = (char *)&bad.fh_fid;
		fid[12] ^= 0x55, fid[13] ^= 0x55;
		printf("; no such snapshot: %s", found(&bad, &st));
		bad = fh;
		fid[18] = 1;
		printf("; a snapshot generation: %s\n", found(&bad, &st));
	} else
		errx(2, "usage");
	return (0);
}
