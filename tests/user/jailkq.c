/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * jailkq: what kevent(2) says of jails (as root): EVFILT_JAIL, on a jail by its
 * id, and EVFILT_JAILDESC, on a jail descriptor. A jail made below the watched
 * one (NOTE_JAIL_CHILD, the data its id; NOTE_JAIL_MULTI and no data for
 * several), changed (NOTE_JAIL_SET), attached to (NOTE_JAIL_ATTACH, the data
 * the process) and removed (NOTE_JAIL_REMOVE, with EV_EOF); a note that asked
 * for none of what happened goes unreported with its jail.
 *
 * Exits 0 on success; prints what failed otherwise.
 */

#include <sys/param.h>
#include <sys/event.h>
#include <sys/jail.h>
#include <sys/uio.h>
#include <sys/wait.h>

#include <errno.h>
#include <poll.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static int failures;

#define CHECK(cond, ...) do {						\
	if (!(cond)) {							\
		printf("jailkq: line %d: ", __LINE__);			\
		printf(__VA_ARGS__);					\
		printf(" (errno %d)\n", errno);				\
		failures++;						\
	}								\
} while (0)

#define ALL	(NOTE_JAIL_CHILD | NOTE_JAIL_SET | NOTE_JAIL_ATTACH |	\
		    NOTE_JAIL_REMOVE)

static void
param(struct iovec *iov, int *n, const char *name, const void *value,
    size_t len)
{
	iov[*n].iov_base = __DECONST(char *, name);
	iov[*n].iov_len = strlen(name) + 1;
	iov[*n + 1].iov_base = __DECONST(void *, value);
	iov[*n + 1].iov_len = len;
	*n += 2;
}

/* A persistent jail named `name` at the root, with a descriptor if asked. */
static int
make(const char *name, int *desc)
{
	struct iovec iov[8];
	int n = 0, jid;

	param(iov, &n, "name", name, strlen(name) + 1);
	param(iov, &n, "path", "/", 2);
	param(iov, &n, "persist", NULL, 0);
	if (desc != NULL) {
		*desc = -1;
		param(iov, &n, "desc", desc, sizeof(*desc));
	}
	jid = jail_set(iov, n, JAIL_CREATE | (desc != NULL ? JAIL_GET_DESC : 0));
	CHECK(jid > 0, "jail_set %s", name);
	return (jid);
}

static void
rename_host(int jid, const char *host)
{
	struct iovec iov[4];
	int n = 0;

	param(iov, &n, "jid", &jid, sizeof(jid));
	param(iov, &n, "host.hostname", host, strlen(host) + 1);
	CHECK(jail_set(iov, n, JAIL_UPDATE) == jid, "jail_set update");
}

static void
watch(int kq, uintptr_t ident, short filter, u_int notes, void *udata)
{
	struct kevent kev;

	EV_SET(&kev, ident, filter, EV_ADD, notes, 0, udata);
	CHECK(kevent(kq, &kev, 1, NULL, 0, NULL) == 0, "EV_ADD filter %d",
	    filter);
}

/* The one event waiting, which must be `udata`'s; 0 if there is none. */
static int
next(int kq, void *udata, struct kevent *kev)
{
	struct timespec none = { 0, 0 };
	int n;

	memset(kev, 0, sizeof(*kev));
	n = kevent(kq, NULL, 0, kev, 1, &none);
	CHECK(n >= 0, "kevent");
	if (n == 1)
		CHECK(kev->udata == udata, "an event of another note");
	return (n == 1);
}

#define EXPECT(kq, who, want, value) do {				\
	struct kevent got_;						\
	if (!next(kq, who, &got_))					\
		CHECK(0, "no event, wanted %#x", (unsigned)(want));	\
	else								\
		CHECK(got_.fflags == (want) && got_.data == (value),	\
		    "fflags %#x data %jd flags %#x, wanted %#x %jd",	\
		    got_.fflags, (intmax_t)got_.data, got_.flags,	\
		    (unsigned)(want), (intmax_t)(value));		\
} while (0)

#define NOTHING(kq) do {						\
	struct kevent got_;						\
	struct timespec none_ = { 0, 0 };				\
	CHECK(kevent(kq, NULL, 0, &got_, 1, &none_) == 0,		\
	    "an event nobody expects: fflags %#x", got_.fflags);	\
} while (0)

int
main(void)
{
	static char here, byid, bydesc, quiet, late;
	struct kevent kev;
	struct pollfd pfd;
	int kq_here, kq_id, kq_desc, kq_quiet, desc, qdesc, jid, a, b, status;
	pid_t pid;

	if (geteuid() != 0) {
		printf("jailkq: not root; skipped\n");
		return (0);
	}
	/* A kqueue each, so that which note spoke needs no sorting. */
	kq_here = kqueue();
	kq_id = kqueue();
	kq_desc = kqueue();
	kq_quiet = kqueue();
	CHECK(kq_here >= 0 && kq_id >= 0 && kq_desc >= 0 && kq_quiet >= 0,
	    "kqueue");

	/* No such jail; and a jail descriptor takes only its own filter. */
	EV_SET(&kev, 999999, EVFILT_JAIL, EV_ADD, ALL, 0, NULL);
	CHECK(kevent(kq_here, &kev, 1, NULL, 0, NULL) == -1 && errno == ENOENT,
	    "a note on no jail");

	/* Id 0 is the jail of the caller: it hears of its children. */
	watch(kq_here, 0, EVFILT_JAIL, ALL, &here);
	NOTHING(kq_here);
	jid = make("jailkq", &desc);
	CHECK(desc >= 0, "no descriptor");
	EXPECT(kq_here, &here, NOTE_JAIL_CHILD, jid);
	NOTHING(kq_here);

	watch(kq_id, (uintptr_t)jid, EVFILT_JAIL, ALL, &byid);
	watch(kq_desc, (uintptr_t)desc, EVFILT_JAILDESC, ALL, &bydesc);
	EV_SET(&kev, desc, EVFILT_READ, EV_ADD, 0, 0, NULL);
	CHECK(kevent(kq_desc, &kev, 1, NULL, 0, NULL) == -1 && errno == EINVAL,
	    "EVFILT_READ on a jail descriptor");
	NOTHING(kq_id);
	NOTHING(kq_desc);

	/* Changed: the jail hears, its parent does not. */
	rename_host(jid, "jailkq.example");
	EXPECT(kq_id, &byid, NOTE_JAIL_SET, 0);
	EXPECT(kq_desc, &bydesc, NOTE_JAIL_SET, 0);
	NOTHING(kq_here);
	NOTHING(kq_id);

	/* Two more children before anybody looks: no one id to give. */
	a = make("jailkq-a", NULL);
	b = make("jailkq-b", NULL);
	EXPECT(kq_here, &here, NOTE_JAIL_CHILD | NOTE_JAIL_MULTI, 0);
	NOTHING(kq_id);

	/* A process attaches. */
	pid = fork();
	if (pid == 0)
		_exit(jail_attach(jid) == 0 ? 0 : 1);
	CHECK(waitpid(pid, &status, 0) == pid && status == 0, "jail_attach");
	EXPECT(kq_id, &byid, NOTE_JAIL_ATTACH, pid);
	EXPECT(kq_desc, &bydesc, NOTE_JAIL_ATTACH, pid);
	NOTHING(kq_here);

	/* A change and an attach together: both notes, the process's id. */
	rename_host(jid, "jailkq2.example");
	pid = fork();
	if (pid == 0)
		_exit(jail_attach(jid) == 0 ? 0 : 1);
	CHECK(waitpid(pid, &status, 0) == pid && status == 0, "jail_attach");
	EXPECT(kq_id, &byid, NOTE_JAIL_SET | NOTE_JAIL_ATTACH, pid);
	EXPECT(kq_desc, &bydesc, NOTE_JAIL_SET | NOTE_JAIL_ATTACH, pid);

	/* Notes that ask only for changes, on a jail that is only removed. */
	watch(kq_quiet, (uintptr_t)a, EVFILT_JAIL, NOTE_JAIL_SET, &quiet);
	(void)make("jailkq-q", &qdesc);
	watch(kq_quiet, (uintptr_t)qdesc, EVFILT_JAILDESC, NOTE_JAIL_SET, &quiet);
	CHECK(jail_remove(a) == 0, "jail_remove");
	CHECK(jail_remove_jd(qdesc) == 0, "jail_remove_jd");
	NOTHING(kq_quiet);
	/* The parent hears of its children's ends? It asked, but no. */
	CHECK(jail_remove(b) == 0, "jail_remove");
	{
		/* Only the two children made for the quiet notes were not seen. */
		struct kevent got;

		if (next(kq_here, &here, &got))
			CHECK(got.fflags == NOTE_JAIL_CHILD,
			    "the parent heard fflags %#x", got.fflags);
	}

	/* Removed: the end of the notes. */
	CHECK(jail_remove(jid) == 0, "jail_remove");
	CHECK(next(kq_id, &byid, &kev) && kev.fflags == NOTE_JAIL_REMOVE &&
	    (kev.flags & EV_EOF) != 0, "by id: fflags %#x flags %#x",
	    kev.fflags, kev.flags);
	CHECK(next(kq_desc, &bydesc, &kev) && kev.fflags == NOTE_JAIL_REMOVE &&
	    (kev.flags & EV_EOF) != 0, "by descriptor: fflags %#x flags %#x",
	    kev.fflags, kev.flags);
	NOTHING(kq_id);
	NOTHING(kq_desc);
	pfd.fd = desc;
	pfd.events = POLLIN;
	CHECK(poll(&pfd, 1, 0) == 1 && (pfd.revents & POLLHUP) != 0,
	    "poll of a removed jail's descriptor: %#x", pfd.revents);
	/* A note added to the descriptor after that hears of it at once. */
	watch(kq_desc, (uintptr_t)desc, EVFILT_JAILDESC, ALL, &late);
	CHECK(next(kq_desc, &late, &kev) && kev.fflags == NOTE_JAIL_REMOVE &&
	    (kev.flags & EV_EOF) != 0, "a late note: fflags %#x flags %#x",
	    kev.fflags, kev.flags);
	EV_SET(&kev, jid, EVFILT_JAIL, EV_ADD, ALL, 0, NULL);
	CHECK(kevent(kq_id, &kev, 1, NULL, 0, NULL) == -1 && errno == ENOENT,
	    "a note on a removed jail");

	(void)close(desc);
	(void)close(qdesc);
	if (failures != 0)
		printf("jailkq: %d failure(s)\n", failures);
	return (failures != 0);
}
