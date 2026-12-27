/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * sigio: SIGIO and SIGURG, for the owner fcntl(F_SETOWN) names.
 *
 * - F_SETOWN and F_GETOWN name a process, a process group or nobody; one that does not exist
 *   (ESRCH) or is in another session (EPERM) leaves no owner; the older ioctls give the same
 *   number negated;
 * - O_ASYNC alone signals nobody, nor does an owner alone; with both, SIGIO comes when a pipe,
 *   a FIFO, a UNIX-domain, UDP or TCP socket, a listening socket or a terminal has something
 *   to say; a pipe's writer is not signalled;
 * - every member of a group that owns gets the signal;
 * - an owner that exits, or a group whose last member goes, owns no longer;
 * - accept passes the listener's owner and O_ASYNC on, accept4 neither;
 * - SIGURG comes with TCP's urgent data, O_ASYNC or not;
 * - a terminal that controls a session has its owner set only from there;
 * - a file that refuses O_ASYNC keeps its flags; one without an owner says ENOTTY;
 * - Capsicum's fcntl rights hold for both commands;
 * - an event device signals its reader.
 *
 * Runs on FreeBSD too, as root. Exits 0 on success; prints what failed otherwise.
 */

#include <sys/param.h>
#include <sys/capsicum.h>
#include <sys/event.h>
#include <sys/filio.h>
#include <sys/ioctl.h>
#include <sys/socket.h>
#include <sys/sockio.h>
#include <sys/stat.h>
#include <sys/ttycom.h>
#include <sys/wait.h>

#include <netinet/in.h>

#include <dev/evdev/input.h>

#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <termios.h>
#include <unistd.h>

static int failed;

#define	CHECK(cond, ...) do {						\
	if (!(cond)) {							\
		printf("sigio: line %d: %s: ", __LINE__, #cond);	\
		printf(__VA_ARGS__);					\
		printf("\n");						\
		failed = 1;						\
	}								\
} while (0)

#define	OK(call)	CHECK((call) != -1, "%s", strerror(errno))

static void
handler(int sig __unused)
{
}

/* Takes `sig` if it comes within `ms`: it is blocked throughout. */
static int
got(int sig, int ms)
{
	struct timespec ts = { ms / 1000, (ms % 1000) * 1000000L };
	sigset_t set;

	sigemptyset(&set);
	sigaddset(&set, sig);
	return (sigtimedwait(&set, NULL, &ts) == sig);
}

/* Takes every SIGIO that waits: each is queued. */
static void
drain(void)
{
	while (got(SIGIO, 0))
		;
}

#define	SIGNALLED(sig)	CHECK(got(sig, 10000), "no signal")
#define	QUIET(sig)	CHECK(!got(sig, 0), "a signal nobody asked for")

static void
async(int fd, int on)
{
	int fl = fcntl(fd, F_GETFL);

	OK(fl);
	OK(fcntl(fd, F_SETFL, on ? fl | O_ASYNC : fl & ~O_ASYNC));
	CHECK(((fcntl(fd, F_GETFL) & O_ASYNC) != 0) == (on != 0), "O_ASYNC not as set");
}

/* What `w` writes, `r`'s owner hears of: only with both an owner and O_ASYNC. */
static void
both(const char *what, int r, int w)
{
	char c[8];

	drain();	/* What a close before this sent. */
	CHECK(fcntl(r, F_GETOWN) == 0, "owner %d", fcntl(r, F_GETOWN));
	async(r, 1);
	CHECK(write(w, "a", 1) == 1, "%s", strerror(errno));
	CHECK(!got(SIGIO, 0), "%s: a signal nobody asked for", what);
	async(r, 0);
	OK(fcntl(r, F_SETOWN, getpid()));
	CHECK(fcntl(r, F_GETOWN) == getpid(), "owner %d", fcntl(r, F_GETOWN));
	CHECK(write(w, "b", 1) == 1, "%s", strerror(errno));
	CHECK(!got(SIGIO, 0), "%s: a signal nobody asked for", what);
	async(r, 1);
	CHECK(write(w, "c", 1) == 1, "%s", strerror(errno));
	CHECK(got(SIGIO, 10000), "%s: no signal", what);
	CHECK(read(r, c, sizeof(c)) == 3, "%s", strerror(errno));
	drain();	/* The room made may signal too. */
	async(r, 0);
	CHECK(write(w, "d", 1) == 1, "%s", strerror(errno));
	CHECK(!got(SIGIO, 0), "%s: a signal nobody asked for", what);
	CHECK(read(r, c, sizeof(c)) == 1, "%s", strerror(errno));
	OK(fcntl(r, F_SETOWN, 0));
	CHECK(fcntl(r, F_GETOWN) == 0, "owner %d", fcntl(r, F_GETOWN));
}

static void
old_names(int fd, unsigned long set, unsigned long get)
{
	int v = -getpid();

	OK(ioctl(fd, set, &v));
	CHECK(fcntl(fd, F_GETOWN) == getpid(), "owner %d", fcntl(fd, F_GETOWN));
	v = 0;
	OK(ioctl(fd, get, &v));
	CHECK(v == -getpid(), "%d", v);
	v = getpgrp();
	OK(ioctl(fd, set, &v));
	OK(ioctl(fd, FIOGETOWN, &v));
	CHECK(v == -getpgrp(), "%d", v);
	OK(fcntl(fd, F_SETOWN, 0));
}

static void
local(void)
{
	char path[] = "/tmp/sigio.XXXXXX";
	int p[2], fd;

	OK(pipe(p));
	both("pipe", p[0], p[1]);
	old_names(p[0], TIOCSPGRP, TIOCGPGRP);
	/* The two ends own apart, and the one that writes hears nothing of it. */
	OK(fcntl(p[1], F_SETOWN, getpid()));
	CHECK(fcntl(p[0], F_GETOWN) == 0, "owner %d", fcntl(p[0], F_GETOWN));
	async(p[1], 1);
	CHECK(write(p[1], "x", 1) == 1, "%s", strerror(errno));
	QUIET(SIGIO);
	close(p[0]);
	close(p[1]);

	OK(socketpair(AF_UNIX, SOCK_STREAM, 0, p));
	both("socket", p[0], p[1]);
	old_names(p[0], SIOCSPGRP, SIOCGPGRP);
	/* The other end's close is something to say. */
	OK(fcntl(p[0], F_SETOWN, getpid()));
	async(p[0], 1);
	close(p[1]);
	SIGNALLED(SIGIO);
	close(p[0]);

	fd = mkstemp(path);
	OK(fd);
	close(fd);
	unlink(path);
	OK(mkfifo(path, 0600));
	fd = open(path, O_RDWR);
	OK(fd);
	both("FIFO", fd, fd);
	close(fd);
	unlink(path);
}

static void
owners(void)
{
	int p[2], sync[2], st, i;
	pid_t kid, other;
	char c;

	OK(pipe(p));
	OK(pipe(sync));
	/* Nobody with that number. */
	OK(fcntl(p[0], F_SETOWN, getpid()));
	CHECK(fcntl(p[0], F_SETOWN, 99999999) == -1 && errno == ESRCH, "%s", strerror(errno));
	CHECK(fcntl(p[0], F_GETOWN) == 0, "owner %d", fcntl(p[0], F_GETOWN));
	CHECK(fcntl(p[0], F_SETOWN, -99999999) == -1 && errno == ESRCH, "%s", strerror(errno));

	/* Another session's, and one that exits while it owns. */
	kid = fork();
	if (kid == 0) {
		setsid();
		write(sync[1], "", 1);
		pause();
		_exit(0);
	}
	read(sync[0], &c, 1);
	OK(fcntl(p[0], F_SETOWN, getpid()));
	CHECK(fcntl(p[0], F_SETOWN, kid) == -1 && errno == EPERM, "%s", strerror(errno));
	CHECK(fcntl(p[0], F_GETOWN) == 0, "owner %d", fcntl(p[0], F_GETOWN));
	CHECK(fcntl(p[0], F_SETOWN, -kid) == -1 && errno == EPERM, "%s", strerror(errno));
	kill(kid, SIGKILL);
	waitpid(kid, &st, 0);

	kid = fork();
	if (kid == 0) {
		pause();
		_exit(0);
	}
	OK(fcntl(p[0], F_SETOWN, kid));
	async(p[0], 1);
	CHECK(fcntl(p[0], F_GETOWN) == kid, "owner %d", fcntl(p[0], F_GETOWN));
	kill(kid, SIGKILL);
	waitpid(kid, &st, 0);
	CHECK(fcntl(p[0], F_GETOWN) == 0, "owner %d", fcntl(p[0], F_GETOWN));
	CHECK(write(p[1], "x", 1) == 1, "%s", strerror(errno));
	QUIET(SIGIO);

	/* A group of two, each of which is told; it owns until the second is reaped. */
	kid = other = 0;
	for (i = 0; i < 2; i++) {
		other = fork();
		if (other == 0) {
			setpgid(0, kid);
			write(sync[1], "", 1);
			_exit(got(SIGIO, 10000) ? 7 : 1);
		}
		read(sync[0], &c, 1);
		if (kid == 0)
			kid = other;
	}
	OK(fcntl(p[0], F_SETOWN, -kid));
	CHECK(fcntl(p[0], F_GETOWN) == -kid, "owner %d, not %d", fcntl(p[0], F_GETOWN), -kid);
	CHECK(write(p[1], "x", 1) == 1, "%s", strerror(errno));
	QUIET(SIGIO);
	waitpid(kid, &st, 0);
	CHECK(WIFEXITED(st) && WEXITSTATUS(st) == 7, "status %#x", st);
	waitpid(other, &st, 0);
	CHECK(WIFEXITED(st) && WEXITSTATUS(st) == 7, "status %#x", st);
	CHECK(fcntl(p[0], F_GETOWN) == 0, "owner %d", fcntl(p[0], F_GETOWN));
	close(p[0]);
	close(p[1]);
	close(sync[0]);
	close(sync[1]);
}

static void
inet(void)
{
	struct sockaddr_in sin = { .sin_len = sizeof(sin), .sin_family = AF_INET };
	socklen_t len = sizeof(sin);
	int l, a, b, c, u, v;
	char buf[8];

	sin.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
	u = socket(AF_INET, SOCK_DGRAM, 0);
	v = socket(AF_INET, SOCK_DGRAM, 0);
	OK(bind(u, (struct sockaddr *)&sin, sizeof(sin)));
	OK(getsockname(u, (struct sockaddr *)&sin, &len));
	OK(connect(v, (struct sockaddr *)&sin, sizeof(sin)));
	OK(fcntl(u, F_SETOWN, getpid()));
	async(u, 1);
	CHECK(write(v, "u", 1) == 1, "%s", strerror(errno));
	SIGNALLED(SIGIO);
	old_names(u, SIOCSPGRP, SIOCGPGRP);
	close(u);
	close(v);

	sin.sin_port = 0;
	l = socket(AF_INET, SOCK_STREAM, 0);
	OK(bind(l, (struct sockaddr *)&sin, sizeof(sin)));
	OK(listen(l, 4));
	OK(getsockname(l, (struct sockaddr *)&sin, &len));
	OK(fcntl(l, F_SETOWN, getpid()));
	async(l, 1);
	a = socket(AF_INET, SOCK_STREAM, 0);
	OK(connect(a, (struct sockaddr *)&sin, sizeof(sin)));
	SIGNALLED(SIGIO);
	b = accept(l, NULL, NULL);
	OK(b);
	CHECK(fcntl(b, F_GETOWN) == getpid(), "owner %d", fcntl(b, F_GETOWN));
	CHECK((fcntl(b, F_GETFL) & O_ASYNC) != 0, "flags %#x", fcntl(b, F_GETFL));
	drain();
	CHECK(write(a, "t", 1) == 1, "%s", strerror(errno));
	SIGNALLED(SIGIO);
	CHECK(read(b, buf, sizeof(buf)) == 1, "%s", strerror(errno));

	/* Urgent data, with and without O_ASYNC. */
	QUIET(SIGURG);
	async(b, 0);
	CHECK(send(a, "!", 1, MSG_OOB) == 1, "%s", strerror(errno));
	SIGNALLED(SIGURG);
	CHECK(recv(b, buf, 1, MSG_OOB) == 1 && buf[0] == '!', "%s", strerror(errno));
	OK(fcntl(b, F_SETOWN, 0));
	CHECK(send(a, "?", 1, MSG_OOB) == 1, "%s", strerror(errno));
	CHECK(!got(SIGURG, 100), "a signal without an owner");
	close(a);
	close(b);

	a = socket(AF_INET, SOCK_STREAM, 0);
	OK(connect(a, (struct sockaddr *)&sin, sizeof(sin)));
	c = accept4(l, NULL, NULL, 0);
	OK(c);
	CHECK(fcntl(c, F_GETOWN) == 0, "owner %d", fcntl(c, F_GETOWN));
	CHECK((fcntl(c, F_GETFL) & O_ASYNC) == 0, "flags %#x", fcntl(c, F_GETFL));
	close(a);
	close(c);
	close(l);
	drain();
}

static void
terminals(void)
{
	int m, t, st, sync[2], back[2];
	struct termios tio;
	pid_t kid;
	char c;

	m = posix_openpt(O_RDWR | O_NOCTTY);
	OK(m);
	OK(grantpt(m));
	OK(unlockpt(m));
	t = open(ptsname(m), O_RDWR | O_NOCTTY);
	OK(t);
	OK(tcgetattr(t, &tio));
	cfmakeraw(&tio);
	OK(tcsetattr(t, TCSANOW, &tio));
	both("terminal", t, m);
	/* The master's requests are the terminal's. */
	OK(fcntl(m, F_SETOWN, getpid()));
	CHECK(fcntl(t, F_GETOWN) == getpid(), "owner %d", fcntl(t, F_GETOWN));
	OK(fcntl(t, F_SETOWN, 0));

	/* Once it controls a session, only that session names the owner. */
	OK(pipe(sync));
	OK(pipe(back));
	kid = fork();
	if (kid == 0) {
		setsid();
		if (ioctl(t, TIOCSCTTY, 0) == -1 || fcntl(t, F_SETOWN, -getpgrp()) == -1 ||
		    fcntl(t, F_GETOWN) != -getpgrp() ||
		    fcntl(t, F_SETFL, O_RDWR | O_ASYNC) == -1)
			_exit(2);
		write(sync[1], "", 1);
		c = got(SIGIO, 10000) ? 7 : 1;
		read(back[0], &st, 1);
		_exit(c);
	}
	read(sync[0], &c, 1);
	CHECK(fcntl(t, F_SETOWN, getpid()) == -1 && errno == ENOTTY, "%s", strerror(errno));
	CHECK(fcntl(t, F_GETOWN) == -1 && errno == ENOTTY, "%s", strerror(errno));
	CHECK(write(m, "x", 1) == 1, "%s", strerror(errno));
	write(back[1], "", 1);
	waitpid(kid, &st, 0);
	CHECK(WIFEXITED(st) && WEXITSTATUS(st) == 7, "status %#x", st);
	close(t);
	close(m);
	close(sync[0]);
	close(sync[1]);
	close(back[0]);
	close(back[1]);
}

static void
refusals(void)
{
	cap_rights_t rights;
	uint32_t fcntls = CAP_FCNTL_GETOWN;
	int fd, p[2];

	fd = open("/dev/null", O_RDWR);
	OK(fd);
	CHECK(fcntl(fd, F_SETFL, O_NONBLOCK | O_ASYNC) == -1 && errno == EINVAL, "%s",
	    strerror(errno));
	CHECK((fcntl(fd, F_GETFL) & (O_NONBLOCK | O_ASYNC)) == 0, "flags %#x",
	    fcntl(fd, F_GETFL));
	close(fd);
	fd = open("/", O_RDONLY);
	OK(fd);
	CHECK(fcntl(fd, F_SETOWN, getpid()) == -1 && errno == ENOTTY, "%s", strerror(errno));
	CHECK(fcntl(fd, F_GETOWN) == -1 && errno == ENOTTY, "%s", strerror(errno));
	close(fd);
	fd = kqueue();
	CHECK(fcntl(fd, F_SETOWN, getpid()) == -1 && errno == ENOTTY, "%s", strerror(errno));
	close(fd);
	CHECK(fcntl(99, F_GETOWN) == -1 && errno == EBADF, "%s", strerror(errno));

	OK(pipe(p));
	OK(cap_rights_limit(p[0], cap_rights_init(&rights, CAP_READ, CAP_FCNTL)));
	OK(cap_fcntls_limit(p[0], fcntls));
	OK(fcntl(p[0], F_GETOWN));
	CHECK(fcntl(p[0], F_SETOWN, getpid()) == -1 && errno == ENOTCAPABLE, "%s",
	    strerror(errno));
	close(p[0]);
	close(p[1]);
}

/* An event device's reader: a mouse, told of a movement by a write to its own node. */
static void
events(void)
{
	struct input_event ev[2] = {
		{ .type = EV_REL, .code = REL_X, .value = 3 },
		{ .type = EV_SYN, .code = SYN_REPORT },
	};
	char name[64], path[32];
	int e = -1, i;

	for (i = 0; i < 32; i++) {
		snprintf(path, sizeof(path), "/dev/input/event%d", i);
		e = open(path, O_RDWR);
		if (e == -1)
			continue;
		if (ioctl(e, EVIOCGNAME(sizeof(name)), name) != -1 &&
		    strcmp(name, "System mouse") == 0)
			break;
		close(e);
		e = -1;
	}
	if (e == -1) {
		printf("sigio: no System mouse: its events not checked\n");
		return;
	}
	OK(fcntl(e, F_SETOWN, getpid()));
	CHECK(fcntl(e, F_GETOWN) == getpid(), "owner %d", fcntl(e, F_GETOWN));
	CHECK(write(e, ev, sizeof(ev)) == sizeof(ev), "%s", strerror(errno));
	QUIET(SIGIO);
	async(e, 1);
	CHECK(write(e, ev, sizeof(ev)) == sizeof(ev), "%s", strerror(errno));
	SIGNALLED(SIGIO);
	close(e);
}

int
main(void)
{
	sigset_t set;

	signal(SIGIO, handler);
	signal(SIGURG, handler);
	sigemptyset(&set);
	sigaddset(&set, SIGIO);
	sigaddset(&set, SIGURG);
	sigprocmask(SIG_BLOCK, &set, NULL);
	local();
	owners();
	inet();
	terminals();
	refusals();
	events();
	if (failed == 0)
		printf("sigio: ok\n");
	return (failed);
}
