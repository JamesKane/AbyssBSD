/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * smb: /dev/smbN and smbmsg(8) on a real controller (QEMU's q35 has an
 * ICH9's, ichsmb, with the EEPROMs of eight memory modules on it, which
 * can be written). There is no node until smb is loaded (kldload; nothing
 * loads it by itself), and none after it is unloaded; an open left over
 * is ENOTTY then, its vnode being dead (vn_ioctl). The node is root's, mode 0600. Bytes, words, and blocks
 * are written and read back; an address nobody answers at is ENXIO, one
 * with the direction bit EINVAL, an unknown request ENOTTY.
 *
 * It writes to the module at 0xa0, so it runs only when given the device
 * (the kernel test does, in QEMU); without one it skips.
 * Exits 0 on success; prints what failed otherwise.
 */

#include <sys/param.h>
#include <sys/ioctl.h>
#include <sys/linker.h>
#include <sys/module.h>
#include <sys/stat.h>
#include <sys/wait.h>

#include <dev/smbus/smb.h>

#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

#define	SMBMSG	"/usr/sbin/smbmsg"
#define	MODULE	0xa0

static int failed;

#define	CHECK(cond, ...) do {						\
	if (!(cond)) {							\
		printf("smb: line %d: %s: ", __LINE__, #cond);		\
		printf(__VA_ARGS__);					\
		printf("\n");						\
		failed = 1;						\
	}								\
} while (0)

#define	OK(e)		CHECK((e) == 0, "%s", strerror(errno))
#define	FAILS(e, n)	do {						\
	errno = 0;							\
	CHECK((e) == -1 && errno == (n), "%s", strerror(errno));	\
} while (0)

/* Runs argv; its standard output in out, and its exit status, or -1. */
static int
run(char *const argv[], char *out, size_t len)
{
	pid_t pid;
	ssize_t n;
	size_t got;
	int p[2], status;

	if (pipe(p) != 0)
		return (-1);
	pid = fork();
	if (pid == 0) {
		close(p[0]);
		if (dup2(p[1], 1) < 0)
			_exit(126);
		execv(argv[0], argv);
		_exit(127);
	}
	close(p[1]);
	got = 0;
	while (got + 1 < len && (n = read(p[0], out + got, len - 1 - got)) > 0)
		got += n;
	out[got] = '\0';
	close(p[0]);
	if (pid < 0 || waitpid(pid, &status, 0) != pid || !WIFEXITED(status))
		return (-1);
	return (WEXITSTATUS(status));
}

static struct smbcmd
to(int cmd)
{
	struct smbcmd c;

	memset(&c, 0, sizeof(c));
	c.slave = MODULE;
	c.cmd = cmd;
	return (c);
}

static void
transfers(int fd)
{
	struct smbcmd c;
	char data[4] = { 0x11, 0x22, 0x33, 0x44 }, back[32];
	unsigned int i;

	c = to(0);
	OK(ioctl(fd, SMB_QUICK_WRITE, &c));

	c = to(0xf0);
	c.wdata.byte = 0x5a;
	OK(ioctl(fd, SMB_WRITEB, &c));
	c = to(0xf1);
	c.wdata.byte = 0x7e;
	OK(ioctl(fd, SMB_WRITEB, &c));
	c = to(0xf0);
	back[0] = back[1] = 0;
	c.rbuf = back;
	c.rcount = 8;
	OK(ioctl(fd, SMB_READW, &c));
	CHECK(c.rdata.word == 0x7e5a && c.rcount == 2, "%#x, %d",
	    (u_short)c.rdata.word, c.rcount);
	CHECK(back[0] == 0x5a && back[1] == 0x7e, "%#x %#x", back[0], back[1]);
	c = to(0xf0);
	OK(ioctl(fd, SMB_READB, &c));
	CHECK(c.rdata.byte == 0x5a, "%#x", c.rdata.byte);
	/* A byte sent sets the EEPROM's pointer; one received is there. */
	c = to(0xf1);
	OK(ioctl(fd, SMB_SENDB, &c));
	c = to(0);
	OK(ioctl(fd, SMB_RECVB, &c));
	CHECK(c.cmd == 0x7e, "%#x", c.cmd);

	/* A block: the EEPROM keeps the count and the bytes, as they come. */
	c = to(0xf4);
	c.wbuf = data;
	c.wcount = sizeof(data);
	OK(ioctl(fd, SMB_BWRITE, &c));
	/* Its count byte where the block starts makes it a block to read. */
	c = to(0xf3);
	c.wdata.byte = sizeof(data);
	OK(ioctl(fd, SMB_WRITEB, &c));
	for (i = 0; i < sizeof(data); i++) {
		c = to(0xf4 + i);
		c.wdata.byte = data[i];
		OK(ioctl(fd, SMB_WRITEB, &c));
	}
	memset(back, 0, sizeof(back));
	c = to(0xf3);
	c.rbuf = back;
	c.rcount = sizeof(back);
	OK(ioctl(fd, SMB_BREAD, &c));
	CHECK(c.rcount == sizeof(data) && memcmp(back, data, 4) == 0,
	    "%d: %02x %02x %02x %02x", c.rcount, back[0], back[1], back[2],
	    back[3]);
	c.rcount = 2;
	OK(ioctl(fd, SMB_BREAD, &c));
	CHECK(c.rcount == 2, "%d", c.rcount);

	/* What fails, and that the bus still works after it. */
	c = to(0);
	c.slave = 0x30;
	FAILS(ioctl(fd, SMB_READB, &c), ENXIO);
	c.slave = MODULE | 1;
	FAILS(ioctl(fd, SMB_READB, &c), EINVAL);
	c = to(0);
	FAILS(ioctl(fd, SMB_OLD_TRANS, &c), ENOTTY);
	FAILS(ioctl(fd, SMB_BWRITE, &c), EINVAL);
	c.wbuf = (char *)8;
	c.wcount = 1;
	FAILS(ioctl(fd, SMB_BWRITE, &c), EFAULT);
	c = to(0xf0);
	OK(ioctl(fd, SMB_READB, &c));
	CHECK(c.rdata.byte == 0x5a, "%#x", c.rdata.byte);
}

/* Eight processes at once: each transfer is whole. */
static void
together(const char *dev)
{
	struct smbcmd c;
	int fd, i, j, status;

	for (i = 0; i < 8; i++) {
		if (fork() != 0)
			continue;
		fd = open(dev, O_RDWR);
		for (j = 0; j < 50; j++) {
			c = to(0xf0);
			if (ioctl(fd, SMB_READW, &c) != 0 ||
			    c.rdata.word != 0x7e5a)
				_exit(1);
			c = to(0xf4);
			if (ioctl(fd, SMB_READW, &c) != 0 ||
			    c.rdata.word != 0x2211)
				_exit(2);
		}
		_exit(0);
	}
	for (i = 0; i < 8; i++)
		CHECK(wait(&status) > 0 && status == 0, "status %#x", status);
}

int
main(int argc, char **argv)
{
	struct smbcmd c;
	struct stat st;
	char out[1024];
	int fd, id;

	if (argc < 2) {
		printf("smb: no device given, skipped\n");
		return (0);
	}
	FAILS(open(argv[1], O_RDWR), ENOENT);
	id = kldload("smb");
	CHECK(id > 0, "kldload: %s", strerror(errno));
	FAILS(kldload("smb"), EEXIST);
	CHECK(kldfind("smb.ko") == id, "kldfind: %s", strerror(errno));
	CHECK(modfind("smbus/smb") > 0, "modfind: %s", strerror(errno));
	fd = open(argv[1], O_RDWR);
	CHECK(fd >= 0, "open %s: %s", argv[1], strerror(errno));
	if (fd < 0)
		return (1);
	OK(fstat(fd, &st));
	CHECK(S_ISCHR(st.st_mode) && (st.st_mode & 0777) == 0600 &&
	    st.st_uid == 0 && st.st_gid == 0, "mode %o uid %d gid %d",
	    st.st_mode, st.st_uid, st.st_gid);
	FAILS(read(fd, out, 1), ENODEV);
	transfers(fd);
	together(argv[1]);

	/* FreeBSD's own tool. */
	if (access(SMBMSG, X_OK) == 0) {
		char *rd[] = { SMBMSG, "-f", argv[1], "-s", "0xa0", "-c",
		    "0xf0", "-i", "1", NULL };
		char *word[] = { SMBMSG, "-f", argv[1], "-s", "0xa0", "-c",
		    "0xf0", "-w", "-i", "2", NULL };
		char *probe[] = { SMBMSG, "-f", argv[1], "-p", NULL };
		int r;

		r = run(rd, out, sizeof(out));
		CHECK(r == 0 && strcmp(out, "0x5a\n") == 0, "%d \"%s\"", r,
		    out);
		r = run(word, out, sizeof(out));
		CHECK(r == 0 && strcmp(out, "0x7e5a\n") == 0, "%d \"%s\"", r,
		    out);
		r = run(probe, out, sizeof(out));
		CHECK(r == 0 && strstr(out, "Device @0xa0: rw\n") != NULL &&
		    strstr(out, "@0x30") == NULL, "%d \"%s\"", r, out);
	} else
		printf("smb: no %s, its part skipped\n", SMBMSG);

	OK(kldunload(id));
	c = to(2);
	FAILS(ioctl(fd, SMB_READB, &c), ENOTTY);
	close(fd);
	FAILS(open(argv[1], O_RDWR), ENOENT);
	if (!failed)
		printf("smb: %s, and smbmsg(8) on it, as expected\n", argv[1]);
	return (failed);
}
