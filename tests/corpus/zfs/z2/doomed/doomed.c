/*
 * What FreeBSD answers on a file left open and mapped across a forced unmount: run as root
 * with the mount point as argv[1], a fresh UFS there. Prints one line per probe.
 */
#include <sys/types.h>
#include <sys/mman.h>
#include <sys/mount.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static volatile char *map;
static long pg;

static void
on_signal(int sig, siginfo_t *si, void *uc)
{
	(void)uc;
	printf("signal %s si_code %d\n", sig == SIGBUS ? "SIGBUS" : sig == SIGSEGV ?
	    "SIGSEGV" : "other", si->si_code);
	fflush(stdout);
	_exit(0);
}

static void
probe(const char *what, int fd, int n)
{
	pid_t pid;
	int status;

	printf("%s: ", what);
	fflush(stdout);
	pid = fork();
	if (pid == 0) {
		struct sigaction sa;
		struct stat st;
		struct statfs sf;
		char b[16] = "x";
		long r = 0;

		memset(&sa, 0, sizeof(sa));
		sa.sa_sigaction = on_signal;
		sa.sa_flags = SA_SIGINFO;
		sigaction(SIGBUS, &sa, NULL);
		sigaction(SIGSEGV, &sa, NULL);
		errno = 0;
		switch (n) {
		case 0: r = fstat(fd, &st); break;
		case 1: r = fstatfs(fd, &sf); break;
		case 2: r = read(fd, b, 1); break;
		case 3: r = pread(fd, b, 1, 0); break;
		case 4: r = write(fd, b, 1); break;
		case 5: r = msync((void *)map, 3 * pg, MS_SYNC); break;
		case 6: r = map[0]; printf("byte %ld, ", r); r = 0; break;
		case 7: r = map[pg]; printf("byte %ld, ", r); r = 0; break;
		case 8: r = map[2 * pg]; printf("byte %ld, ", r); r = 0; break;
		case 9: map[0] = 'y'; break;
		case 10: map[pg] = 'y'; break;
		case 11: r = fsync(fd); break;
		case 12: r = lseek(fd, 0, SEEK_END); break;
		case 13: r = ftruncate(fd, 0); break;
		case 14: r = (long)mmap(NULL, pg, PROT_READ, MAP_SHARED, fd, 0) == (long)MAP_FAILED ? -1 : 0; break;
		}
		printf("returns %ld errno %s\n", r, r < 0 ? strerror(errno) : "-");
		fflush(stdout);
		_exit(0);
	}
	waitpid(pid, &status, 0);
	if (!WIFEXITED(status))
		printf("child died, status %#x\n", status);
}

int
main(int argc, char **argv)
{
	static const char *names[] = { "fstat", "fstatfs", "read", "pread", "write",
	    "msync", "touch page 0 (read before)", "touch page 1 (never touched)",
	    "touch page 2 (written before)", "store page 0", "store page 1", "fsync",
	    "lseek end", "ftruncate", "mmap again" };
	char path[1024], cmd[1200], buf[3 * 4096];
	int fd, i;

	pg = getpagesize();
	snprintf(path, sizeof(path), "%s/f", argv[1]);
	fd = open(path, O_RDWR | O_CREAT, 0644);
	memset(buf, 'a', sizeof(buf));
	write(fd, buf, 3 * pg);
	fsync(fd);
	close(fd);
	/* Fresh pages: read the file back in only through the mapping. */
	if (strncmp(argv[2], "zfs:", 4) == 0)
		snprintf(cmd, sizeof(cmd), "zfs unmount %s && zfs mount %s", argv[2] + 4,
		    argv[2] + 4);
	else
		snprintf(cmd, sizeof(cmd), "umount %s && mount /dev/%s %s", argv[1], argv[2],
		    argv[1]);
	if (system(cmd) != 0)
		return (1);
	fd = open(path, O_RDWR);
	map = mmap(NULL, 3 * pg, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
	printf("page 0 before: %c\n", map[0]);
	map[2 * pg] = 'w';
	snprintf(cmd, sizeof(cmd), "umount -f %s", argv[1]);
	printf("umount -f: %d\n", system(cmd));
	if (argc > 3) {
		/* In the process that mapped it, no fork between. */
		printf("in place: page 0 %d, page 1 %d, page 2 %d\n", map[0], map[pg], map[2 * pg]);
		map[pg] = 'z';
		printf("in place: stored, page 1 now %d\n", map[pg]);
		return (0);
	}
	for (i = 0; i < 15; i++)
		probe(names[i], fd, i);
	return (0);
}
