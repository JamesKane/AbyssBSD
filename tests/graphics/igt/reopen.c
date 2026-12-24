/* SPDX-License-Identifier: BSD-2-Clause */
/* igt opens a card again as /proc/self/fd/N, which FreeBSD does not have (and
 * whose /dev/fd/N is the same open file, not another). Preloaded, this opens
 * the node that descriptor N is of.
 * It also refuses mappings through the GPU's aperture with ENODEV, as our
 * driver does, so that both systems' runs test the same.
 * What igt writes to end others' jobs goes to our driver's sysctl, which is
 * not there under FreeBSD, whose own file does it.
 *	cc -shared -fPIC -o reopen.so reopen.c */
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/sysctl.h>
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static int
node(int fd, char *path, size_t size)
{
	struct stat want, st;
	struct dirent *e;
	DIR *d;
	int found = 0;

	if (fstat(fd, &want) != 0 || (d = opendir("/dev/dri")) == NULL)
		return (0);
	while (!found && (e = readdir(d)) != NULL) {
		snprintf(path, size, "/dev/dri/%s", e->d_name);
		found = stat(path, &st) == 0 && S_ISCHR(st.st_mode) &&
		    st.st_rdev == want.st_rdev;
	}
	closedir(d);
	return (found);
}

int
open(const char *path, int flags, ...)
{
	char real[64];
	mode_t mode = 0;
	va_list ap;
	int fd;

	if (flags & O_CREAT) {
		va_start(ap, flags);
		mode = va_arg(ap, int);
		va_end(ap);
	}
	if (sscanf(path, "/proc/self/fd/%d", &fd) == 1 &&
	    node(fd, real, sizeof(real)))
		path = real;
	return (syscall(SYS_openat, AT_FDCWD, path, flags, mode));
}

int
ioctl(int fd, unsigned long request, ...)
{
	va_list ap;
	void *arg;

	va_start(ap, request);
	arg = va_arg(ap, void *);
	va_end(ap);
	/* Number 0x24 of i915's: the old form has no flags, and in the new one
	 * 0 of the 64 bits at byte 16 is the aperture. */
	if ((request & 0xffff) == ('d' << 8 | 0x64)) {
		size_t size = request >> 16 & 0x1fff;

		if (size <= 16 || ((uint64_t *)arg)[2] == 0) {
			errno = ENODEV;
			return (-1);
		}
	}
	return (syscall(SYS_ioctl, fd, request, arg));
}

static int drop_caches = -1;

int
openat(int dir, const char *path, int flags, ...)
{
	mode_t mode = 0;
	va_list ap;
	int fd;

	if (flags & O_CREAT) {
		va_start(ap, flags);
		mode = va_arg(ap, int);
		va_end(ap);
	}
	fd = syscall(SYS_openat, dir, path, flags, mode);
	if (fd >= 0 && strcmp(path, "i915_gem_drop_caches") == 0)
		drop_caches = fd;
	return (fd);
}

/* How often the driver has had jobs ended, or -1. */
static int
dropped(void)
{
	char text[8192];
	size_t size = sizeof(text) - 1;
	const char *at;

	if (sysctlbyname("dev.drmn.0.engines", text, &size, NULL, 0) != 0)
		return (-1);
	text[size] = '\0';
	at = strstr(text, "dropped ");
	return (at != NULL ? atoi(at + 8) : -1);
}

ssize_t
write(int fd, const void *data, size_t size)
{
	char text[32] = "";
	int one = 1, before;

	if (fd == drop_caches && fd >= 0 && size < sizeof(text)) {
		drop_caches = -1;
		memcpy(text, data, size);
		/* DROP_RESET_ACTIVE */
		if ((strtoul(text, NULL, 0) & 0x80) != 0 &&
		    (before = dropped()) >= 0 &&
		    sysctlbyname("dev.drmn.0.drop_jobs", NULL, NULL, &one,
		    sizeof(one)) == 0)
			for (int n = 0; n < 3000 && dropped() == before; n++)
				usleep(1000);
	}
	return (syscall(SYS_write, fd, data, size));
}
