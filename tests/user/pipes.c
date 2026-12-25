/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * pipes: checks pipes from user mode: both ends read and write, the end
 * of file once the writer closes, EPIPE and SIGPIPE once the reader
 * closes, non-blocking ends, a buffer's capacity, writes of PIPE_BUF
 * bytes staying whole between two writers, a large transfer between
 * processes, large writes read straight from the writer's memory, EINTR against SA_RESTART, close-on-exec across execve,
 * /dev/fd/N and /dev/stdin sharing a descriptor's file, and a byte
 * written reaching a reader that sleeps with another (a build's token
 * pipe: cargo's helper thread and a compiler's).
 *
 * Runs on FreeBSD too. Exits 0 on success; prints what failed otherwise.
 *
 * Links with: -lthr
 */

#include <sys/types.h>
#include <sys/event.h>
#include <sys/filio.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/sysctl.h>
#include <sys/wait.h>

#include <errno.h>
#include <pthread.h>
#include <fcntl.h>
#include <limits.h>
#include <poll.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

static int failed;

#define	CHECK(cond, ...) do {						\
	if (!(cond)) {							\
		printf("pipes: line %d: %s: ", __LINE__, #cond);	\
		printf(__VA_ARGS__);					\
		printf("\n");						\
		failed = 1;						\
	}								\
} while (0)

/* `r` failed with `want` (strerror's buffer is shared: copy each). */
#define	FAILS(r, want) do {						\
	errno = 0;							\
	long r_ = (long)(r);						\
	int e_ = errno;							\
	char got_[64], want_[64];					\
	strlcpy(got_, strerror(e_), sizeof(got_));			\
	strlcpy(want_, strerror(want), sizeof(want_));			\
	CHECK(r_ == -1 && e_ == (want), "got %ld (%s), want %s", r_,	\
	    got_, want_);						\
} while (0)

static volatile sig_atomic_t caught;

static void
handler(int sig)
{
	caught = sig;
}

static int
exited_ok(pid_t pid)
{
	int status;

	return (waitpid(pid, &status, 0) == pid && WIFEXITED(status) &&
	    WEXITSTATUS(status) == 0);
}

static void
basics(void)
{
	int p[2], n;
	char buf[16];
	struct stat st;

	CHECK(pipe(p) == 0, "pipe: %s", strerror(errno));
	CHECK(write(p[1], "hello", 5) == 5, "write");
	CHECK(fstat(p[0], &st) == 0 && S_ISFIFO(st.st_mode) &&
	    st.st_size == 5, "fstat mode %o size %jd", st.st_mode,
	    (intmax_t)st.st_size);
	CHECK(ioctl(p[0], FIONREAD, &n) == 0 && n == 5, "FIONREAD %d", n);
	CHECK(read(p[0], buf, sizeof(buf)) == 5 && memcmp(buf, "hello", 5) == 0,
	    "read");
	/* Both ends go both ways. */
	CHECK(write(p[0], "back", 4) == 4 && read(p[1], buf, 4) == 4 &&
	    memcmp(buf, "back", 4) == 0, "reverse direction");
	FAILS(lseek(p[0], 0, SEEK_SET), ESPIPE);
	FAILS(pread(p[0], buf, 1, 0), ESPIPE);
	/* The writer closes: what is left, then the end. */
	CHECK(write(p[1], "xy", 2) == 2, "write");
	close(p[1]);
	CHECK(read(p[0], buf, sizeof(buf)) == 2, "leftover");
	CHECK(read(p[0], buf, sizeof(buf)) == 0, "end of file");
	close(p[0]);
}

static void
broken(void)
{
	int p[2];

	CHECK(pipe(p) == 0, "pipe");
	close(p[0]);
	signal(SIGPIPE, SIG_IGN);
	FAILS(write(p[1], "x", 1), EPIPE);
	signal(SIGPIPE, handler);
	caught = 0;
	FAILS(write(p[1], "x", 1), EPIPE);
	CHECK(caught == SIGPIPE, "no SIGPIPE");
	signal(SIGPIPE, SIG_DFL);
	close(p[1]);
}

static void
nonblocking(void)
{
	int other[2], p[2], total = 0, r;
	char buf[1024];

	/*
	 * Stock FreeBSD (15.1, 15.2, and main in December 2026) cannot grow
	 * the only pipe of the system past 32 KiB: once its first buffer is
	 * freed, the rest are the one entry of pipe_map, and
	 * vm_map_findspace, starting below that entry, gives up without
	 * looking at the space above it. With another pipe open it does.
	 */
	CHECK(pipe(other) == 0, "another pipe");
	CHECK(pipe2(p, O_NONBLOCK | O_CLOEXEC) == 0, "pipe2");
	CHECK(fcntl(p[0], F_GETFL) == (O_RDWR | O_NONBLOCK), "F_GETFL %#x",
	    fcntl(p[0], F_GETFL));
	CHECK(fcntl(p[0], F_GETFD) == FD_CLOEXEC, "O_CLOEXEC");
	FAILS(read(p[0], buf, sizeof(buf)), EAGAIN);
	memset(buf, 'z', sizeof(buf));
	while ((r = write(p[1], buf, sizeof(buf))) > 0)
		total += r;
	CHECK(r == -1 && errno == EAGAIN, "full: %s", strerror(errno));
	/* The buffer grew from PIPE_SIZE to BIG_PIPE_SIZE. */
	CHECK(total == 65536, "capacity %d", total);
	/* A small write waits for room for all of it: none now. */
	FAILS(write(p[1], buf, 1), EAGAIN);
	CHECK(read(p[0], buf, 100) == 100, "drain");
	/* 100 free: a PIPE_BUF write does not fit whole, a short one does. */
	FAILS(write(p[1], buf, PIPE_BUF), EAGAIN);
	CHECK(write(p[1], buf, 100) == 100, "short write");
	FAILS(pipe2(p, 0x80000000), EINVAL);
	close(p[0]);
	close(p[1]);
	close(other[0]);
	close(other[1]);
}

/* A child that writes `n` bytes of a pattern, then exits. */
static void
pattern_child(int fd, int n)
{
	char buf[4096];
	int i, done = 0;

	while (done < n) {
		int chunk = n - done < (int)sizeof(buf) ? n - done :
		    (int)sizeof(buf);
		for (i = 0; i < chunk; i++)
			buf[i] = (char)((done + i) % 251);
		if (write(fd, buf, chunk) != chunk)
			_exit(1);
		done += chunk;
	}
	_exit(0);
}

static void
transfer(void)
{
	int p[2], got = 0, r, i, bad = 0;
	char buf[3000];
	pid_t pid;
	const int n = 300000;

	CHECK(pipe(p) == 0, "pipe");
	pid = fork();
	if (pid == 0) {
		close(p[0]);
		pattern_child(p[1], n);
	}
	close(p[1]);
	while ((r = read(p[0], buf, sizeof(buf))) > 0) {
		for (i = 0; i < r; i++)
			bad += buf[i] != (char)((got + i) % 251);
		got += r;
	}
	CHECK(r == 0 && got == n && bad == 0, "got %d of %d, %d wrong", got,
	    n, bad);
	CHECK(exited_ok(pid), "writer");
	close(p[0]);
}

static void
atomic_writes(void)
{
	int p[2], i, w, r, have = 0, blocks = 0, mixed = 0;
	char buf[PIPE_BUF * 8], block[PIPE_BUF];
	pid_t pids[2];

	CHECK(pipe(p) == 0, "pipe");
	for (w = 0; w < 2; w++) {
		pids[w] = fork();
		if (pids[w] == 0) {
			close(p[0]);
			memset(block, 'a' + w, sizeof(block));
			for (i = 0; i < 200; i++)
				if (write(p[1], block, sizeof(block)) !=
				    (ssize_t)sizeof(block))
					_exit(1);
			_exit(0);
		}
	}
	close(p[1]);
	while ((r = read(p[0], buf + have, sizeof(buf) - have)) > 0) {
		have += r;
		while (have >= PIPE_BUF) {
			for (i = 1; i < PIPE_BUF; i++)
				mixed += buf[i] != buf[0];
			memmove(buf, buf + PIPE_BUF, have - PIPE_BUF);
			have -= PIPE_BUF;
			blocks++;
		}
	}
	CHECK(blocks == 400 && have == 0 && mixed == 0,
	    "%d blocks, %d left, %d mixed bytes", blocks, have, mixed);
	CHECK(exited_ok(pids[0]) && exited_ok(pids[1]), "writers");
	close(p[0]);
}

static void
interrupted(void)
{
	struct sigaction sa;
	struct timespec ms50 = { 0, 50000000 };
	int p[2];
	char c;
	pid_t pid, me = getpid();

	memset(&sa, 0, sizeof(sa));
	sa.sa_handler = handler;
	sigaction(SIGUSR1, &sa, NULL);
	CHECK(pipe(p) == 0, "pipe");
	/* No SA_RESTART: the read fails. */
	pid = fork();
	if (pid == 0) {
		nanosleep(&ms50, NULL);
		kill(me, SIGUSR1);
		_exit(0);
	}
	caught = 0;
	FAILS(read(p[0], &c, 1), EINTR);
	CHECK(caught == SIGUSR1, "handler did not run");
	CHECK(exited_ok(pid), "signaller");
	/* SA_RESTART: the read goes on, and gets what comes next. */
	sa.sa_flags = SA_RESTART;
	sigaction(SIGUSR1, &sa, NULL);
	pid = fork();
	if (pid == 0) {
		nanosleep(&ms50, NULL);
		kill(me, SIGUSR1);
		nanosleep(&ms50, NULL);
		write(p[1], "r", 1);
		_exit(0);
	}
	caught = 0;
	CHECK(read(p[0], &c, 1) == 1 && c == 'r', "restarted read");
	CHECK(caught == SIGUSR1, "handler did not run");
	CHECK(exited_ok(pid), "signaller");
	signal(SIGUSR1, SIG_DFL);
	close(p[0]);
	close(p[1]);
}

/* Run again as `pipes exec <kept> <closed>`: check what survived. */
static int
after_exec(int kept, int closed)
{
	if (fcntl(kept, F_GETFD) != 0 || write(kept, "k", 1) != 1)
		return (2);
	if (fcntl(closed, F_GETFD) != -1 || errno != EBADF)
		return (3);
	return (0);
}

static void
close_on_exec(const char *self)
{
	int keep[2], gone[2];
	char a[16], b[16], c;
	pid_t pid;

	CHECK(pipe(keep) == 0 && pipe2(gone, O_CLOEXEC) == 0, "pipes");
	pid = fork();
	if (pid == 0) {
		snprintf(a, sizeof(a), "%d", keep[1]);
		snprintf(b, sizeof(b), "%d", gone[1]);
		execl(self, "pipes", "exec", a, b, (char *)NULL);
		_exit(9);
	}
	close(keep[1]);
	close(gone[1]);
	CHECK(read(keep[0], &c, 1) == 1 && c == 'k', "kept descriptor");
	/* The child's copy closed at exec: only ours held it, and it went. */
	CHECK(read(gone[0], &c, 1) == 0, "close-on-exec descriptor");
	CHECK(exited_ok(pid), "exec'd child");
	close(keep[0]);
	close(gone[0]);
}

/*
 * /dev/fd/0-2 (and /dev/stdin) share that descriptor's file, opened for
 * no more than it allows; devfs has only those three.
 */
static void
dev_fd(void)
{
	char c;
	int p[2], fd, ro, saved0, saved1;

	CHECK(pipe(p) == 0, "pipe: %s", strerror(errno));
	fflush(stdout);
	saved0 = dup(0);
	saved1 = dup(1);
	dup2(p[1], 1);
	fd = open("/dev/fd/1", O_WRONLY);
	c = 0;
	if (fd >= 0 && write(fd, "w", 1) == 1)
		(void)read(p[0], &c, 1);
	if (fd >= 0)
		close(fd);
	dup2(saved1, 1);
	CHECK(c == 'w', "write through /dev/fd/1");
	ro = open("/dev/null", O_RDONLY);
	dup2(ro, 0);
	FAILS(open("/dev/stdin", O_WRONLY), EACCES);
	dup2(p[0], 0);
	fd = open("/dev/stdin", O_RDONLY | O_CLOEXEC);
	CHECK(fd >= 0, "open /dev/stdin: %s", strerror(errno));
	/* The copy takes the descriptor's flags, not O_CLOEXEC. */
	CHECK(fcntl(fd, F_GETFD) == 0, "the copy's flags");
	CHECK(write(p[1], "s", 1) == 1 && read(fd, &c, 1) == 1 && c == 's',
	    "read through /dev/stdin");
	close(fd);
	dup2(saved0, 0);
	close(saved0);
	close(saved1);
	close(ro);
	close(p[0]);
	close(p[1]);
}

/* A reader that stays, as cargo's jobserver helper does. */
static void *
stayer(void *arg)
{
	int fd = *(int *)arg;
	char c;

	for (;;)
		(void)read(fd, &c, 1);
	return (NULL);
}

/* Another that takes one byte and goes, as a compiler's does. */
static void *
taker(void *arg)
{
	int fd = *(int *)arg;
	char c;

	(void)read(fd, &c, 1);
	return (NULL);
}

/*
 * Two threads sleep reading one pipe. A byte written wakes both, and one
 * of them takes it; the other goes back to sleep. The next byte must wake
 * it: the pipe's flag for a sleeping reader is cleared by the first write,
 * and a reader that sleeps again has to set it again.
 */
static void
sleepers(void)
{
	struct timespec nap = { 0, 300000 };
	pthread_t a, b;
	int p[2], stuck = 0, avail;
	char c;

	CHECK(pipe(p) == 0, "pipe: %s", strerror(errno));
	CHECK(pthread_create(&a, NULL, stayer, &p[0]) == 0, "thread");
	for (int round = 0; round < 100; round++) {
		CHECK(pthread_create(&b, NULL, taker, &p[0]) == 0, "thread");
		nanosleep(&nap, NULL);
		CHECK(write(p[1], "x", 1) == 1, "write");
		nanosleep(&nap, NULL);
		CHECK(write(p[1], "y", 1) == 1, "write");
		/*
		 * Both bytes are taken at once: by the stayer, or one by each.
		 * A bug leaves one there for good, so a generous wait (an
		 * emulated machine can be slow) costs nothing when it passes.
		 */
		for (int i = 0; i < 2000; i++) {
			avail = 0;
			ioctl(p[0], FIONREAD, &avail);
			if (avail == 0)
				break;
			usleep(1000);
		}
		if (avail != 0) {
			stuck++;
			while (avail-- > 0)
				(void)read(p[0], &c, 1);
		}
		/*
		 * The taker may have taken nothing: the stayer is free to win
		 * every race, and on a small machine can. Stop it where it is.
		 */
		pthread_cancel(b);
		pthread_join(b, NULL);
		if (stuck >= 3)
			break;	/* enough to say it, without waiting more */
	}
	CHECK(stuck == 0, "a byte waited in the pipe, a reader asleep, in %d of 100 rounds", stuck);
	pthread_cancel(a);
	close(p[0]);
	close(p[1]);
}

/*
 * Large blocking writes: the reader takes them straight from the writer's
 * memory (pipe_direct_write), so a write waits until all of it is read,
 * and what the tests below do to that memory or to the writer meanwhile
 * must not show in what is read.
 */
#define	BIG	65536

struct writer {
	pthread_t thread;
	int fd;
	char *buf;
	size_t len;
	volatile ssize_t got;
	volatile int error;
	volatile int done;
};

static void *
writer_main(void *arg)
{
	struct writer *w = arg;
	ssize_t n;

	n = write(w->fd, w->buf, w->len);
	w->error = errno;
	w->got = n;
	w->done = 1;
	return (NULL);
}

static void
fill(char *b, size_t n, unsigned seed)
{
	for (size_t i = 0; i < n; i++)
		b[i] = (char)((i * 31 + i / 4096 + seed) & 0xff);
}

static int
filled(const char *b, size_t from, size_t n, unsigned seed)
{
	for (size_t i = 0; i < n; i++)
		if (b[i] != (char)(((from + i) * 31 + (from + i) / 4096 +
		    seed) & 0xff))
			return (0);
	return (1);
}

/* Until `want` bytes wait in the pipe `fd` reads; how many there are. */
static int
waiting(int fd, int want)
{
	int n = 0;

	for (int i = 0; i < 5000; i++) {
		if (ioctl(fd, FIONREAD, &n) != 0)
			return (-1);
		if (n >= want)
			break;
		usleep(1000);
	}
	return (n);
}

static void
start_writer(struct writer *w, int fd, char *buf, size_t len)
{
	memset(w, 0, sizeof(*w));
	w->fd = fd;
	w->buf = buf;
	w->len = len;
	CHECK(pthread_create(&w->thread, NULL, writer_main, w) == 0, "thread");
}

static size_t
read_all(int fd, char *b, size_t n, size_t step)
{
	size_t done = 0;
	ssize_t r;

	while (done < n) {
		r = read(fd, b + done, n - done < step ? n - done : step);
		if (r <= 0)
			break;
		done += (size_t)r;
	}
	return (done);
}

static int
is_abyss(void)
{
	char ident[64] = "";
	size_t n = sizeof(ident);

	return (sysctlbyname("kern.ident", ident, &n, NULL, 0) == 0 &&
	    strcmp(ident, "ABYSSBSD") == 0);
}

static void
direct(void)
{
	static char in[4 * BIG];
	struct sigaction sa;
	struct kevent kev;
	struct pollfd pfd;
	struct stat st;
	struct writer w, w2;
	struct timespec none = { 0, 0 };
	char *buf, *again;
	int other[2], p[2], kq, n;
	pid_t pid;

	CHECK(pipe(other) == 0, "another pipe");
	buf = mmap(NULL, 4 * BIG, PROT_READ | PROT_WRITE,
	    MAP_ANON | MAP_PRIVATE, -1, 0);
	CHECK(buf != MAP_FAILED, "mmap");

	/* What waits is seen; the write is over once the last byte is read. */
	CHECK(pipe(p) == 0, "pipe");
	fill(buf, BIG, 1);
	start_writer(&w, p[1], buf + 100, 40000);
	n = waiting(p[0], 40000);
	CHECK(n == 40000, "FIONREAD %d", n);
	CHECK(fstat(p[0], &st) == 0 && st.st_size == 40000, "st_size %jd",
	    (intmax_t)st.st_size);
	pfd.fd = p[1];
	pfd.events = POLLOUT;
	CHECK(poll(&pfd, 1, 0) == 0, "writable during a direct write");
	kq = kqueue();
	EV_SET(&kev, p[0], EVFILT_READ, EV_ADD, 0, 0, NULL);
	CHECK(kevent(kq, &kev, 1, &kev, 1, &none) == 1 && kev.data == 40000,
	    "EVFILT_READ data %jd", (intmax_t)kev.data);
	close(kq);
	kq = kqueue();
	EV_SET(&kev, p[1], EVFILT_WRITE, EV_ADD, 0, 0, NULL);
	CHECK(kevent(kq, &kev, 1, &kev, 1, &none) == 0, "EVFILT_WRITE fired");
	close(kq);
	CHECK(read_all(p[0], in, 39999, 7001) == 39999, "read");
	usleep(20000);
	CHECK(!w.done, "over with a byte unread");
	CHECK(read(p[0], in + 39999, 100) == 1, "the last byte");
	pthread_join(w.thread, NULL);
	CHECK(w.got == 40000, "write %zd (%s)", w.got, strerror(w.error));
	CHECK(filled(in, 100, 40000, 1), "contents");
	CHECK(poll(&pfd, 1, 0) == 1, "not writable after it");

	/* Several pieces, and two writers at once: each piece whole. */
	fill(buf, 4 * BIG, 2);
	start_writer(&w, p[1], buf, 3 * BIG + 5000);
	CHECK(read_all(p[0], in, 3 * BIG + 5000, 50000) == 3 * BIG + 5000,
	    "read");
	pthread_join(w.thread, NULL);
	CHECK(w.got == 3 * BIG + 5000 && filled(in, 0, 3 * BIG + 5000, 2),
	    "pieces: %zd", w.got);
	memset(buf, 'a', BIG);
	memset(buf + BIG, 'b', BIG);
	start_writer(&w, p[1], buf, BIG);
	start_writer(&w2, p[1], buf + BIG, BIG);
	CHECK(read_all(p[0], in, 2 * BIG, 9000) == 2 * BIG, "two writers");
	pthread_join(w.thread, NULL);
	pthread_join(w2.thread, NULL);
	n = 1;
	for (int i = 1; i < 2 * BIG; i++)
		n += in[i] != in[i - 1];
	CHECK(w.got == BIG && w2.got == BIG && n == 2, "%d runs", n);

	/*
	 * The memory goes, and other memory comes in its place. Stock FreeBSD
	 * (seen on 15.2) hands the reader the new memory: a wired page stays
	 * in its object, and the new mapping gets it. Only its write's count
	 * is checked there.
	 */
	fill(buf, 4 * BIG, 3);
	start_writer(&w, p[1], buf + BIG, BIG);
	CHECK(waiting(p[0], BIG) == BIG, "waiting");
	CHECK(read(p[0], in, 10000) == 10000, "first part");
	CHECK(munmap(buf + BIG, BIG) == 0, "munmap");
	again = mmap(buf + BIG, BIG, PROT_READ | PROT_WRITE,
	    MAP_ANON | MAP_PRIVATE | MAP_FIXED, -1, 0);
	CHECK(again == buf + BIG, "mmap again");
	n = 0;
	for (int i = 0; i < BIG; i++)
		n += again[i] != 0;
	CHECK(n == 0, "%d bytes of the old memory in the new", n);
	memset(again, 'X', BIG);
	CHECK(read_all(p[0], in + 10000, BIG - 10000, BIG) == BIG - 10000,
	    "the rest");
	pthread_join(w.thread, NULL);
	CHECK(w.got == BIG, "write %zd", w.got);
	CHECK(!is_abyss() || filled(in, BIG, BIG, 3), "contents after munmap");
	n = 0;
	for (int i = 0; i < BIG; i++)
		n += again[i] != 'X';
	CHECK(n == 0, "%d bytes of the new memory lost", n);

	/* The process forks meanwhile, and both go on writing the memory. */
	fill(buf, BIG, 4);
	start_writer(&w, p[1], buf, BIG);
	CHECK(waiting(p[0], BIG) == BIG, "waiting");
	pid = fork();
	if (pid == 0) {
		memset(buf, 'c', BIG);
		_exit(buf[BIG - 1] != 'c');
	}
	CHECK(exited_ok(pid), "child");
	CHECK(read_all(p[0], in, BIG, BIG) == BIG && filled(in, 0, BIG, 4),
	    "contents after fork");
	pthread_join(w.thread, NULL);

	/* A signal: the write says all of the piece went, and it did. */
	memset(&sa, 0, sizeof(sa));
	sa.sa_handler = handler;
	sigaction(SIGUSR1, &sa, NULL);
	fill(buf, BIG, 5);
	start_writer(&w, p[1], buf, 30000);
	CHECK(waiting(p[0], 30000) == 30000, "waiting");
	CHECK(read(p[0], in, 3000) == 3000, "first part");
	pthread_kill(w.thread, SIGUSR1);
	pthread_join(w.thread, NULL);
	CHECK(w.got == 30000, "interrupted: %zd (%s)", w.got,
	    strerror(w.error));
	memset(buf, 'Y', BIG);
	n = waiting(p[0], 27000);
	CHECK(n == 27000, "%d left", n);
	CHECK(read_all(p[0], in + 3000, 27000, 4000) == 27000 &&
	    filled(in, 0, 30000, 5), "contents after a signal");

	/* Memory mapped for writing alone is written from all the same. */
	again = mmap(NULL, BIG, PROT_WRITE, MAP_ANON | MAP_PRIVATE, -1, 0);
	CHECK(again != MAP_FAILED, "mmap");
	fill(again, BIG, 6);
	start_writer(&w, p[1], again, BIG);
	n = waiting(p[0], BIG);
	CHECK(n == BIG, "%d bytes of write-only memory", n);
	if (n == BIG)
		CHECK(read_all(p[0], in, BIG, BIG) == BIG &&
		    filled(in, 0, BIG, 6), "contents of write-only memory");
	pthread_join(w.thread, NULL);
	CHECK(w.got == BIG, "write-only: %zd (%s)", w.got, strerror(w.error));
	munmap(again, BIG);

	/* A page that is not there. */
	CHECK(munmap(buf + 3 * BIG, 4096) == 0, "munmap");
	FAILS(write(p[1], buf + 3 * BIG - 20000, 24000), EFAULT);
	n = -1;
	ioctl(p[0], FIONREAD, &n);
	CHECK(n == 0, "%d bytes of a write that failed", n);

	/* The reader goes: what it did not read counts as written. */
	signal(SIGPIPE, handler);
	caught = 0;
	start_writer(&w, p[1], buf, 20000);
	CHECK(waiting(p[0], 20000) == 20000, "waiting");
	CHECK(read(p[0], in, 1000) == 1000, "first part");
	close(p[0]);
	pthread_join(w.thread, NULL);
	CHECK(w.got == 20000 && caught == 0, "reader gone: %zd (%s) signal %d",
	    w.got, strerror(w.error), (int)caught);
	FAILS(write(p[1], buf, 20000), EPIPE);
	signal(SIGPIPE, SIG_DFL);
	close(p[1]);
	munmap(buf, 4 * BIG);
	close(other[0]);
	close(other[1]);
}

int
main(int argc, char **argv)
{
	if (argc == 4 && strcmp(argv[1], "exec") == 0)
		return (after_exec(atoi(argv[2]), atoi(argv[3])));
	if (argc == 2 && strcmp(argv[1], "sleepers") == 0) {
		sleepers();
		printf("sleepers: %s\n", failed ? "failed" : "ok");
		return (failed);
	}
	basics();
	broken();
	nonblocking();
	transfer();
	direct();
	atomic_writes();
	interrupted();
	dev_fd();
	sleepers();
	close_on_exec(argc > 0 && argv[0][0] == '/' ? argv[0] :
	    "/usr/tests/abyss/pipes");
	if (!failed)
		printf("pipes: ok\n");
	return (failed);
}
