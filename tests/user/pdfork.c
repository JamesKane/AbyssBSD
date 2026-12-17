/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * pdfork: checks process descriptors from user mode: pdfork returns the
 * child's pid and a descriptor, pdgetpid reads it back, pdkill signals,
 * closing the last descriptor kills a child (but not with PD_DAEMON), and
 * fstat describes the descriptor. As of 15.2 the parent holds the child
 * too: its exit sends SIGCHLD and waitpid collects it, by its pid or any;
 * with PD_NOWAITPID only the descriptor holds it, and closing that reaps
 * it. pdwait reports the exit, before and after waitpid, while the
 * descriptor is open, and a stop; a holder that is not the parent sleeps
 * in pdwait until the child exits. A stop is NOTE_PDSIGCHLD on the
 * descriptor.
 *
 * Runs on FreeBSD too. Exits 0 on success; prints what failed otherwise.
 */

#include <sys/types.h>
#include <sys/event.h>
#include <sys/procdesc.h>
#include <sys/stat.h>
#include <sys/wait.h>

#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

static int failed;

#define	CHECK(cond, ...) do {						\
	if (!(cond)) {							\
		printf("pdfork: line %d: %s: ", __LINE__, #cond);	\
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

static volatile sig_atomic_t chld;

static void
on_chld(int sig)
{
	(void)sig;
	chld++;
}

static void
sleep_ms(int ms)
{
	struct timespec t = { 0, ms * 1000000L };

	nanosleep(&t, NULL);
}

int
main(void)
{
	struct stat st;
	sigset_t chld_set, pending;
	int fd, fd2, status, p[2];
	pid_t pid, got;
	char c;

	signal(SIGCHLD, on_chld);
	sigemptyset(&chld_set);
	sigaddset(&chld_set, SIGCHLD);
	sigprocmask(SIG_BLOCK, &chld_set, NULL);

	/*
	 * An exit: SIGCHLD, and waitpid on the pid collects it; pdwait
	 * reports it before and after.
	 */
	pid = pdfork(&fd, 0);
	if (pid == 0)
		_exit(5);
	CHECK(pid > 0 && fd >= 0, "pdfork: %s", strerror(errno));
	CHECK(pdgetpid(fd, &got) == 0 && got == pid, "pdgetpid %d", got);
	CHECK(fstat(fd, &st) == 0 && S_ISREG(st.st_mode), "fstat mode %o",
	    st.st_mode);
	status = 0;
	CHECK(pdwait(fd, &status, WEXITED, NULL, NULL) == 0 &&
	    WIFEXITED(status) && WEXITSTATUS(status) == 5,
	    "pdwait: %s, status %#x", strerror(errno), status);
	CHECK(sigpending(&pending) == 0 && sigismember(&pending, SIGCHLD),
	    "no SIGCHLD from a pdfork child");
	CHECK(waitpid(pid, &status, 0) == pid && WIFEXITED(status) &&
	    WEXITSTATUS(status) == 5, "status %#x", status);
	status = 0;
	CHECK(pdwait(fd, &status, WEXITED | WNOHANG, NULL, NULL) == 0 &&
	    WEXITSTATUS(status) == 5, "pdwait after waitpid: %s, status %#x",
	    strerror(errno), status);
	CHECK(close(fd) == 0, "close");

	/* waitpid(-1) collects one too. */
	pid = pdfork(&fd, 0);
	if (pid == 0)
		_exit(0);
	CHECK(pdwait(fd, &status, WEXITED, NULL, NULL) == 0, "pdwait: %s",
	    strerror(errno));
	CHECK(waitpid(-1, &status, WNOHANG) == pid, "waitpid(-1) missed it");
	close(fd);

	/*
	 * PD_NOWAITPID: no SIGCHLD, and waitpid finds no child; pdwait
	 * reports the exit, and closing the descriptor reaps it.
	 */
	sigprocmask(SIG_UNBLOCK, &chld_set, NULL);
	sigprocmask(SIG_BLOCK, &chld_set, NULL);
	pid = pdfork(&fd, PD_NOWAITPID);
	if (pid == 0)
		_exit(7);
	CHECK(pid > 0, "pdfork PD_NOWAITPID: %s", strerror(errno));
	status = 0;
	CHECK(pdwait(fd, &status, WEXITED, NULL, NULL) == 0 &&
	    WEXITSTATUS(status) == 7, "pdwait: %s, status %#x",
	    strerror(errno), status);
	CHECK(sigpending(&pending) == 0 && !sigismember(&pending, SIGCHLD),
	    "SIGCHLD from a PD_NOWAITPID child");
	FAILS(waitpid(pid, &status, WNOHANG), ECHILD);
	FAILS(waitpid(-1, &status, WNOHANG), ECHILD);
	CHECK(kill(pid, 0) == 0, "its zombie is gone before the close");
	close(fd);
	FAILS(kill(pid, 0), ESRCH);
	sigprocmask(SIG_UNBLOCK, &chld_set, NULL);

	/* pdkill signals; the status says so. */
	pid = pdfork(&fd, 0);
	if (pid == 0) {
		for (;;)
			pause();
	}
	CHECK(pdkill(fd, SIGTERM) == 0, "pdkill: %s", strerror(errno));
	CHECK(waitpid(pid, &status, 0) == pid && WIFSIGNALED(status) &&
	    WTERMSIG(status) == SIGTERM, "status %#x", status);
	FAILS(pdkill(fd, 1000), EINVAL);
	close(fd);

	/*
	 * Closing the last descriptor kills the child: its end of a pipe
	 * closes. A dup keeps it alive until both are gone.
	 */
	CHECK(pipe(p) == 0, "pipe");
	pid = pdfork(&fd, PD_CLOEXEC);
	if (pid == 0) {
		close(p[0]);
		for (;;)
			pause();
	}
	close(p[1]);
	CHECK(fcntl(fd, F_GETFD) == FD_CLOEXEC, "PD_CLOEXEC");
	fd2 = dup(fd);
	close(fd);
	sleep_ms(50);
	CHECK(kill(pid, 0) == 0, "child died with a descriptor open");
	close(fd2);
	CHECK(read(p[0], &c, 1) == 0, "child still running");
	close(p[0]);

	/* PD_DAEMON: closing leaves it running. */
	pid = pdfork(&fd, PD_DAEMON);
	if (pid == 0) {
		sleep_ms(100);
		_exit(0);
	}
	close(fd);
	CHECK(kill(pid, 0) == 0, "PD_DAEMON child killed");

	/*
	 * A stop: NOTE_PDSIGCHLD on the descriptor, and pdwait(WUNTRACED)
	 * reports it. Then a holder that is not the parent sleeps in pdwait
	 * until the child is killed.
	 */
	CHECK(pipe(p) == 0, "pipe");
	pid = pdfork(&fd, 0);
	if (pid == 0) {
		close(p[0]);
		for (;;)
			pause();
	}
	{
		struct kevent kev;
		struct timespec ts = { 5, 0 };
		int kq = kqueue();
		pid_t helper;

		EV_SET(&kev, fd, EVFILT_PROCDESC, EV_ADD | EV_CLEAR,
		    NOTE_PDSIGCHLD, 0, NULL);
		CHECK(kq >= 0 && kevent(kq, &kev, 1, NULL, 0, NULL) == 0,
		    "EVFILT_PROCDESC: %s", strerror(errno));
		CHECK(pdkill(fd, SIGSTOP) == 0, "pdkill SIGSTOP");
		status = 0;
		CHECK(pdwait(fd, &status, WUNTRACED, NULL, NULL) == 0 &&
		    WIFSTOPPED(status) && WSTOPSIG(status) == SIGSTOP,
		    "pdwait stop: %s, status %#x", strerror(errno), status);
		memset(&kev, 0, sizeof(kev));
		CHECK(kevent(kq, NULL, 0, &kev, 1, &ts) == 1 &&
		    (kev.fflags & NOTE_PDSIGCHLD) != 0,
		    "no NOTE_PDSIGCHLD for a stop (fflags %#x)", kev.fflags);
		close(kq);
		CHECK(pdkill(fd, SIGCONT) == 0, "pdkill SIGCONT");

		close(p[1]);
		helper = fork();
		if (helper == 0) {
			status = 0;
			if (pdwait(fd, &status, WEXITED, NULL, NULL) != 0 ||
			    !WIFSIGNALED(status) || WTERMSIG(status) != SIGTERM)
				_exit(1);
			_exit(0);
		}
		sleep_ms(100);
		CHECK(pdkill(fd, SIGTERM) == 0, "pdkill SIGTERM");
		CHECK(waitpid(helper, &status, 0) == helper &&
		    WIFEXITED(status) && WEXITSTATUS(status) == 0,
		    "the helper's pdwait: status %#x", status);
		CHECK(read(p[0], &c, 1) == 0, "child still running");
		close(p[0]);
		CHECK(waitpid(pid, &status, 0) == pid && WIFSIGNALED(status),
		    "status %#x", status);
		close(fd);
	}

	pid = pdfork(&fd, 0x10);
	CHECK(pid == -1 && errno == EINVAL, "bad flags: %d", pid);
	FAILS(pdgetpid(0, &got), EBADF);

	if (!failed)
		printf("pdfork: ok\n");
	return (failed);
}
