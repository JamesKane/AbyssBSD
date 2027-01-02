/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * fhandle: files by handle (as root): getfh(2), lgetfh(2), fhopen(2),
 * fhstat(2), fhstatfs(2) and fhreadlink(2).
 *
 * With directories as arguments it checks each, and the file system must have
 * handles. With none it checks the root of every mounted ufs, zfs, msdosfs,
 * cd9660 and tmpfs. In each directory it takes the handle of the directory and
 * of what is in it, and finds the same files by them; where it can write, it
 * also makes a file and a link, and reads and writes them by handle.
 * On ufs it checks that a handle with another generation, or with a number no
 * inode has, is stale.
 *
 * Exits 0 on success; prints what failed otherwise.
 */

#include <sys/param.h>
#include <sys/mount.h>
#include <sys/stat.h>

#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static int failures;

#define CHECK(cond, ...) do {						\
	if (!(cond)) {							\
		printf("fhandle: %s:%d: ", where, __LINE__);		\
		printf(__VA_ARGS__);					\
		printf(" (errno %d)\n", errno);				\
		failures++;						\
	}								\
} while (0)

/* The directory being checked, for messages. */
static const char *where;

/* `path`, which lstat() described as `want`, found by `fh`. */
static void
same_file(const char *path, const fhandle_t *fh, const struct stat *want)
{
	struct stat got;
	int fd;

	memset(&got, 0, sizeof(got));
	CHECK(fhstat(fh, &got) == 0, "fhstat %s", path);
	CHECK(got.st_ino == want->st_ino && got.st_dev == want->st_dev &&
	    got.st_mode == want->st_mode && got.st_size == want->st_size,
	    "fhstat %s: inode %ju mode %o size %jd, not %ju %o %jd", path,
	    (uintmax_t)got.st_ino, (unsigned)got.st_mode, (intmax_t)got.st_size,
	    (uintmax_t)want->st_ino, (unsigned)want->st_mode,
	    (intmax_t)want->st_size);
	if (!S_ISREG(want->st_mode) && !S_ISDIR(want->st_mode))
		return;
	fd = fhopen(fh, O_RDONLY);
	CHECK(fd >= 0, "fhopen %s", path);
	if (fd < 0)
		return;
	memset(&got, 0, sizeof(got));
	CHECK(fstat(fd, &got) == 0 && got.st_ino == want->st_ino &&
	    got.st_dev == want->st_dev, "fstat of fhopen %s", path);
	if (S_ISREG(want->st_mode) && want->st_size > 0) {
		char a[64], b[64];
		int plain = open(path, O_RDONLY);
		ssize_t n = plain < 0 ? -1 : read(plain, a, sizeof(a));

		CHECK(n > 0 && read(fd, b, sizeof(b)) == n &&
		    memcmp(a, b, (size_t)n) == 0, "data of %s by handle", path);
		if (plain >= 0)
			(void)close(plain);
	}
	(void)close(fd);
}

/* What is in `dir` already: at most `most` entries. */
static void
entries(const char *dir, int most)
{
	DIR *d = opendir(dir);
	struct dirent *e;
	char path[PATH_MAX];
	struct stat st;
	fhandle_t fh;

	CHECK(d != NULL, "opendir");
	if (d == NULL)
		return;
	while (most > 0 && (e = readdir(d)) != NULL) {
		if (strcmp(e->d_name, ".") == 0 || strcmp(e->d_name, "..") == 0)
			continue;
		snprintf(path, sizeof(path), "%s/%s", dir, e->d_name);
		/* Another file system begins there, or it went meanwhile. */
		if (lstat(path, &st) != 0)
			continue;
		memset(&fh, 0, sizeof(fh));
		if (lgetfh(path, &fh) != 0) {
			/* A mount point, of a file system with no handles. */
			CHECK(S_ISDIR(st.st_mode) && errno == EOPNOTSUPP,
			    "lgetfh %s", path);
			continue;
		}
		/* A mount point's handle is the mounted root's. */
		if (S_ISDIR(st.st_mode)) {
			struct stat root;

			if (fhstat(&fh, &root) == 0 && root.st_dev != st.st_dev)
				continue;
		}
		same_file(path, &fh, &st);
		most--;
	}
	(void)closedir(d);
}

/* A file and a link made in `dir`, which can be written. */
static void
written(const char *dir, const char *type)
{
	char path[PATH_MAX], link[PATH_MAX], target[PATH_MAX];
	struct stat st;
	fhandle_t fh, bad;
	int fd;
	ssize_t n;

	snprintf(path, sizeof(path), "%s/fhandle.%d", dir, (int)getpid());
	snprintf(link, sizeof(link), "%s/fhandle.%d.l", dir, (int)getpid());
	(void)unlink(path);
	(void)unlink(link);
	fd = open(path, O_RDWR | O_CREAT | O_EXCL, 0644);
	if (fd < 0 && (errno == EROFS || errno == EACCES))
		return;
	CHECK(fd >= 0, "create %s", path);
	if (fd < 0)
		return;
	CHECK(write(fd, "by handle\n", 10) == 10, "write %s", path);
	CHECK(fsync(fd) == 0, "fsync %s", path);
	(void)close(fd);
	CHECK(lstat(path, &st) == 0, "lstat %s", path);
	memset(&fh, 0, sizeof(fh));
	CHECK(getfh(path, &fh) == 0, "getfh %s", path);
	same_file(path, &fh, &st);
	/* Written through the handle, read by name. */
	fd = fhopen(&fh, O_WRONLY | O_APPEND);
	CHECK(fd >= 0, "fhopen for writing %s", path);
	if (fd >= 0) {
		CHECK(write(fd, "more\n", 5) == 5, "write by handle");
		(void)close(fd);
		CHECK(stat(path, &st) == 0 && st.st_size == 15,
		    "size after a write by handle: %jd", (intmax_t)st.st_size);
	}
	CHECK(fhopen(&fh, O_RDWR | O_CREAT) == -1 && errno == EINVAL,
	    "fhopen with O_CREAT");

	if (symlink("fhandle target", link) == 0) {
		fhandle_t lfh, through;
		struct stat lst;

		memset(&lfh, 0, sizeof(lfh));
		CHECK(lgetfh(link, &lfh) == 0, "lgetfh %s", link);
		CHECK(lstat(link, &lst) == 0, "lstat %s", link);
		same_file(link, &lfh, &lst);
		n = fhreadlink(&lfh, target, sizeof(target));
		CHECK(n == 14 && memcmp(target, "fhandle target", 14) == 0,
		    "fhreadlink gave %zd bytes", n);
		/* getfh() follows: the link hangs, so there is nothing. */
		CHECK(getfh(link, &through) == -1 && errno == ENOENT,
		    "getfh through a hanging link");
		CHECK(unlink(link) == 0, "unlink %s", link);
	}

	if (strcmp(type, "ufs") == 0) {
		/* struct ufid: the length, padding, the number, the generation. */
		bad = fh;
		bad.fh_fid.fid_data[6] ^= 1;
		CHECK(fhstat(&bad, &st) == -1 && errno == ESTALE,
		    "a handle with another generation");
		bad = fh;
		memset(&bad.fh_fid.fid_data[2], 0xff, 4);
		CHECK(fhstat(&bad, &st) == -1 && errno == ESTALE,
		    "a handle with a number no inode has");
		bad = fh;
		memset(&bad.fh_fid.fid_data[2], 0, 4);
		CHECK(fhstat(&bad, &st) == -1 && errno == ESTALE,
		    "a handle with number 0");
	}
	/* No file system has that identity. */
	bad = fh;
	bad.fh_fsid.val[0] ^= 0x5a5a5a5a;
	bad.fh_fsid.val[1] ^= 0x5a5a5a5a;
	CHECK(fhstat(&bad, &st) == -1 && errno == ESTALE,
	    "a handle of no file system");

	/*
	 * A removed file's handle goes stale when its inode is freed, which
	 * soft updates put off: until then it still finds the file. FAT has
	 * nothing to tell by, tmpfs says EINVAL, and ZFS ENOENT (EINVAL while
	 * the file is still in use).
	 */
	CHECK(unlink(path) == 0, "unlink %s", path);
	if (strcmp(type, "msdosfs") != 0) {
		errno = 0;
		CHECK(fhstat(&fh, &st) == 0 || errno == ESTALE ||
		    (errno == EINVAL && strcmp(type, "tmpfs") == 0) ||
		    ((errno == ENOENT || errno == EINVAL) &&
		    strcmp(type, "zfs") == 0),
		    "the handle of a removed file");
	}
}

/* Directory `dir`, which must have handles if `must`. */
static void
check(const char *dir, int must)
{
	struct statfs sf, by;
	struct stat st;
	fhandle_t fh;

	where = dir;
	if (statfs(dir, &sf) != 0 || stat(dir, &st) != 0) {
		CHECK(!must, "statfs");
		return;
	}
	memset(&fh, 0, sizeof(fh));
	if (getfh(dir, &fh) != 0) {
		CHECK(0, "getfh on %s", sf.f_fstypename);
		return;
	}
	CHECK(fh.fh_fsid.val[0] == sf.f_fsid.val[0] &&
	    fh.fh_fsid.val[1] == sf.f_fsid.val[1], "the handle's fsid");
	CHECK(fh.fh_fid.fid_len > 0 &&
	    fh.fh_fid.fid_len <= sizeof(struct fid), "fid_len %u",
	    (unsigned)fh.fh_fid.fid_len);
	same_file(dir, &fh, &st);
	memset(&by, 0, sizeof(by));
	CHECK(fhstatfs(&fh, &by) == 0 &&
	    strcmp(by.f_mntonname, sf.f_mntonname) == 0 &&
	    strcmp(by.f_fstypename, sf.f_fstypename) == 0, "fhstatfs: %s on %s",
	    by.f_fstypename, by.f_mntonname);
	entries(dir, 16);
	written(dir, sf.f_fstypename);
	printf("fhandle: %s (%s) checked\n", dir, sf.f_fstypename);
}

int
main(int argc, char **argv)
{
	static const char *types[] = { "ufs", "zfs", "msdosfs", "cd9660",
	    "tmpfs" };
	struct statfs *mounts;
	int i, n;
	size_t t;

	if (geteuid() != 0) {
		printf("fhandle: not root; skipped\n");
		return (0);
	}
	if (argc > 1) {
		for (i = 1; i < argc; i++)
			check(argv[i], 1);
	} else {
		n = getmntinfo(&mounts, MNT_WAIT);
		for (i = 0; i < n; i++) {
			for (t = 0; t < nitems(types); t++) {
				if (strcmp(mounts[i].f_fstypename, types[t]) == 0)
					check(mounts[i].f_mntonname, 0);
			}
		}
	}
	if (failures != 0)
		printf("fhandle: %d failure(s)\n", failures);
	return (failures != 0);
}
