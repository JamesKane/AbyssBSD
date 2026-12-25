/*
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * A read or write whose buffer stops being mapped partway (docs/storage/vfs.md §16.6): what
 * FreeBSD returns, with the file's size after. Usage: partial DIR.
 */
#include <sys/mman.h>
#include <sys/stat.h>

#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

static void
show(const char *what, ssize_t r, int fd)
{
	struct stat st;

	fstat(fd, &st);
	printf("%-28s ret=%zd errno=%s size=%jd\n", what, r,
	    r < 0 ? strerror(errno) : "-", (intmax_t)st.st_size);
}

int
main(int argc, char **argv)
{
	char path[1024], *buf;
	long pg = getpagesize();
	ssize_t r;
	int fd;

	if (argc != 2)
		return (2);
	snprintf(path, sizeof(path), "%s/partial.data", argv[1]);
	buf = mmap(NULL, 3 * pg, PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE, -1, 0);
	memset(buf, 'w', 3 * pg);
	mprotect(buf + 2 * pg, pg, PROT_NONE);

	fd = open(path, O_RDWR | O_CREAT | O_TRUNC, 0644);
	r = write(fd, buf + pg / 2, 2 * pg);
	show("write 2 pages, last 1/2 none", r, fd);
	r = write(fd, buf + 2 * pg, pg);
	show("write from none", r, fd);
	ftruncate(fd, 4 * pg);
	r = pread(fd, buf + pg / 2, 2 * pg, 0);
	show("pread 2 pages, last 1/2 none", r, fd);
	r = pread(fd, buf + 2 * pg, pg, 0);
	show("pread into none", r, fd);
	close(fd);
	unlink(path);
	return (0);
}
