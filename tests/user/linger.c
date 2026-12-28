/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * linger: a nonzero SO_LINGER time makes the last close of a TCP socket wait until the peer has
 * acknowledged everything. The peer here does not read, so the end cannot reach it: close(2)
 * then waits the whole time and fails with EWOULDBLOCK, or with EINTR for a signal, SA_RESTART
 * or not; the descriptor is gone all the same, and the data still arrives. dup2(2),
 * close_range(2), execve(2) and exit wait too and say nothing; an exiting process stops waiting
 * for a signal sent meanwhile that would have killed it, but not for a stop. A non-blocking socket, and a close that is not the last, do not.
 */

#include <sys/param.h>
#include <sys/socket.h>
#include <sys/sysctl.h>
#include <sys/time.h>
#include <sys/wait.h>

#include <netinet/in.h>

#include <err.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <signal.h>
#include <stdio.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

/* A wait that must not run out, and what stands for "at once": no test waits either long. */
#define	LONG	60
#define	SOON	20000

static int failed;
static int lsock;
static struct sockaddr_in addr;

static void
check(int ok, const char *what, long a, long b)
{
	if (ok)
		return;
	printf("linger: %s: %ld, %ld\n", what, a, b);
	failed = 1;
}

static long
ms(void)
{
	struct timespec ts;

	clock_gettime(CLOCK_MONOTONIC, &ts);
	return (ts.tv_sec * 1000L + ts.tv_nsec / 1000000);
}

static void
on_alarm(int sig __unused)
{
}

/*
 * A connection that lingers for `secs`, `*peer` its other end. `*sent` bytes are on their way,
 * more than the peer takes without reading; none if `sent` is NULL.
 */
static int
stuck(int secs, int *peer, size_t *sent)
{
	struct linger l = { .l_onoff = 1, .l_linger = secs };
	char buf[4096];
	ssize_t n;
	int fd;

	if ((fd = socket(AF_INET, SOCK_STREAM, 0)) < 0 ||
	    connect(fd, (struct sockaddr *)&addr, sizeof(addr)) != 0 ||
	    (*peer = accept(lsock, NULL, NULL)) < 0)
		err(1, "connection");
	if (setsockopt(fd, SOL_SOCKET, SO_LINGER, &l, sizeof(l)) != 0)
		err(1, "SO_LINGER");
	if (sent == NULL)
		return (fd);
	memset(buf, 7, sizeof(buf));
	fcntl(fd, F_SETFL, O_NONBLOCK);
	*sent = 0;
	for (int idle = 0; idle < 5; idle++) {
		while ((n = write(fd, buf, sizeof(buf))) > 0) {
			*sent += n;
			idle = 0;
		}
		usleep(10000);
	}
	fcntl(fd, F_SETFL, 0);
	return (fd);
}

/* Reads `peer` to its end. */
static size_t
drain(int peer)
{
	char buf[65536];
	size_t got = 0;
	ssize_t n;

	while ((n = read(peer, buf, sizeof(buf))) > 0)
		got += n;
	if (n < 0)
		warn("drain");
	close(peer);
	return (got);
}

static void
drained(const char *what, int peer, size_t sent)
{
	size_t got = drain(peer);

	check(got == sent, what, got, sent);
}

static void
closes(void)
{
	struct sigaction sa = { .sa_handler = on_alarm };
	struct itimerval it = { .it_value = { .tv_usec = 300000 } };
	size_t sent;
	long t;
	pid_t pid;
	int e, fd, fd2, peer, r;

	/* Nothing on its way: only the end to acknowledge. */
	fd = stuck(LONG, &peer, NULL);
	t = ms();
	r = close(fd);
	check(r == 0 && ms() - t < SOON, "idle close", r, ms() - t);
	drained("idle data", peer, 0);

	/* The time runs out. */
	fd = stuck(1, &peer, &sent);
	t = ms();
	r = close(fd);
	e = errno;
	check(r == -1 && e == EWOULDBLOCK, "time out", r, e);
	check(ms() - t >= 990, "time out after", ms() - t, 1000);
	check(fcntl(fd, F_GETFD) == -1 && errno == EBADF, "descriptor", fd, errno);
	drained("data after a time out", peer, sent);

	/* The peer reads. */
	fd = stuck(LONG, &peer, &sent);
	fflush(stdout);
	if ((pid = fork()) == 0) {
		close(fd);
		usleep(300000);
		_exit(drain(peer) != sent);
	}
	close(peer);
	usleep(100000);
	t = ms();
	r = close(fd);
	check(r == 0 && ms() - t < SOON, "read", r, ms() - t);
	check(ms() - t >= 50, "read too soon", ms() - t, 200);
	waitpid(pid, &r, 0);
	check(r == 0, "data read", r, 0);

	/* The end was sent before. */
	fd = stuck(1, &peer, &sent);
	shutdown(fd, SHUT_WR);
	r = close(fd);
	e = errno;
	check(r == -1 && e == EWOULDBLOCK, "after shutdown", r, e);
	drained("data after shutdown", peer, sent);

	/* The peer resets. */
	fd = stuck(LONG, &peer, &sent);
	fflush(stdout);
	if ((pid = fork()) == 0) {
		struct linger l = { .l_onoff = 1 };

		close(fd);
		usleep(300000);
		setsockopt(peer, SOL_SOCKET, SO_LINGER, &l, sizeof(l));
		_exit(0);
	}
	close(peer);
	usleep(100000);
	t = ms();
	r = close(fd);
	check(r == 0 && ms() - t < SOON, "reset", r, ms() - t);
	waitpid(pid, NULL, 0);

	/* A signal. */
	for (int i = 0; i < 2; i++) {
		sa.sa_flags = i == 0 ? 0 : SA_RESTART;
		sigaction(SIGALRM, &sa, NULL);
		fd = stuck(LONG, &peer, &sent);
		setitimer(ITIMER_REAL, &it, NULL);
		t = ms();
		r = close(fd);
		e = errno;
		check(r == -1 && e == EINTR && ms() - t < SOON, "signal", r, e);
		check(fcntl(fd, F_GETFD) == -1, "descriptor after a signal", fd, i);
		drained("data after a signal", peer, sent);
	}

	/* Non-blocking. */
	fd = stuck(LONG, &peer, &sent);
	fcntl(fd, F_SETFL, O_NONBLOCK);
	t = ms();
	r = close(fd);
	check(r == 0 && ms() - t < SOON, "non-blocking", r, ms() - t);
	drained("non-blocking data", peer, sent);

	/* Not the last, then the last. */
	fd = stuck(1, &peer, &sent);
	fd2 = dup(fd);
	r = close(fd);
	check(r == 0, "not the last", r, errno);
	r = close(fd2);
	e = errno;
	check(r == -1 && e == EWOULDBLOCK, "the last", r, e);
	drained("data after the last", peer, sent);

	/* dup2 onto it, and close_range over it. */
	fd = stuck(1, &peer, &sent);
	t = ms();
	r = dup2(lsock, fd);
	check(r == fd && ms() - t >= 990, "dup2", r, ms() - t);
	close(fd);
	drained("data after dup2", peer, sent);
	fd = stuck(1, &peer, &sent);
	t = ms();
	r = close_range(fd, fd, 0);
	check(r == 0 && ms() - t >= 990, "close_range", r, ms() - t);
	drained("data after close_range", peer, sent);
}

/* The process ends or runs another program with two descriptors for a lingering socket. */
static void
ends(void)
{
	static const int mib[] = { CTL_KERN, KERN_PROC, KERN_PROC_PATHNAME, -1 };
	static const char *const how[] = { "exit", "exec", "exit, stopped", "exit, killed" };
	size_t sent;
	long t;
	pid_t pid;
	char self[PATH_MAX];
	size_t len = sizeof(self);
	int fd, peer, st;

	if (sysctl(mib, 4, self, &len, NULL, 0) != 0)
		err(1, "pathname");
	for (int i = 0; i < 4; i++) {
		fd = stuck(i == 3 ? LONG : 2, &peer, &sent);
		fflush(stdout);
		t = ms();
		if ((pid = fork()) == 0) {
			(void)fcntl(dup(fd), F_SETFD, FD_CLOEXEC);
			(void)fcntl(fd, F_SETFD, FD_CLOEXEC);
			/* Its parent's go first. */
			usleep(100000);
			if (i == 1)
				execl(self, self, "exec", (char *)NULL);
			_exit(i == 1);
		}
		close(fd);
		if (i >= 2) {
			usleep(600000);
			kill(pid, i == 2 ? SIGTSTP : SIGKILL);
		}
		if (i == 3) {
			/* Its other descriptor for it is not the last: one wait, one signal. */
			waitpid(pid, &st, 0);
			check(st == 0 && ms() - t < SOON, how[i], st, ms() - t);
			drained(how[i], peer, sent);
			continue;
		}
		waitpid(pid, &st, 0);
		check(st == 0, how[i], st, 0);
		check(ms() - t >= 1990, how[i], ms() - t, 2000);
		drained(how[i], peer, sent);
	}
}

int
main(int argc, char **argv __unused)
{
	socklen_t len = sizeof(addr);
	int small = 8192;

	/* What `ends` runs. */
	if (argc > 1)
		return (0);

	addr.sin_len = sizeof(addr);
	addr.sin_family = AF_INET;
	addr.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
	if ((lsock = socket(AF_INET, SOCK_STREAM, 0)) < 0 ||
	    setsockopt(lsock, SOL_SOCKET, SO_RCVBUF, &small, sizeof(small)) != 0 ||
	    bind(lsock, (struct sockaddr *)&addr, sizeof(addr)) != 0 ||
	    getsockname(lsock, (struct sockaddr *)&addr, &len) != 0 || listen(lsock, 4) != 0)
		err(1, "listener");
	closes();
	ends();
	printf("linger: %s\n", failed ? "FAILED" : "ok");
	return (failed);
}
