/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * reuselb: SO_REUSEPORT_LB (as root). Sockets with the option on one address and port share what
 * comes for it, over IPv4 and IPv6, by the sender's address and port: one sender always reaches
 * the same one. The group of the address comes before the wildcard's, and any group before a
 * socket without the option. A socket is in the group if it had the option when it was bound,
 * until it connects or closes; an IPv6 one that takes IPv4 too on every address never is.
 */

#include <sys/param.h>
#include <sys/socket.h>
#include <sys/wait.h>

#include <netinet/in.h>
#include <netinet/tcp.h>

#include <err.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

#define	N	200

static int failed;

static void
check(int ok, const char *what, long a, long b)
{
	if (ok)
		return;
	printf("reuselb: %s: %ld, %ld\n", what, a, b);
	failed = 1;
}

struct where {
	struct sockaddr_storage ss;
	socklen_t len;
};

static struct where
at(int af, int any, int port)
{
	struct where w;
	struct sockaddr_in *sin = (struct sockaddr_in *)&w.ss;
	struct sockaddr_in6 *sin6 = (struct sockaddr_in6 *)&w.ss;

	memset(&w, 0, sizeof(w));
	w.len = af == AF_INET ? sizeof(*sin) : sizeof(*sin6);
	w.ss.ss_len = w.len;
	w.ss.ss_family = af;
	sin->sin_port = htons(port);
	if (!any && af == AF_INET)
		sin->sin_addr.s_addr = htonl(INADDR_LOOPBACK);
	else if (!any)
		sin6->sin6_addr = in6addr_loopback;
	return (w);
}

static int
port_of(int fd)
{
	struct sockaddr_storage ss;
	socklen_t len = sizeof(ss);

	if (getsockname(fd, (struct sockaddr *)&ss, &len) != 0)
		err(1, "getsockname");
	return (ntohs(((struct sockaddr_in *)&ss)->sin_port));
}

/* A socket bound there with option `opt`, a listener if it is a stream; -1 if bind refuses. */
static int
member(int af, int type, int any, int port, int opt)
{
	struct where w = at(af, any, port);
	int fd, one = 1;

	if ((fd = socket(af, type | SOCK_NONBLOCK, 0)) < 0)
		err(1, "socket");
	if (opt != 0 && setsockopt(fd, SOL_SOCKET, opt, &one, sizeof(one)) != 0)
		err(1, "option %#x", opt);
	if (bind(fd, (struct sockaddr *)&w.ss, w.len) != 0) {
		close(fd);
		return (-1);
	}
	if (type == SOCK_STREAM && listen(fd, 32) != 0)
		err(1, "listen");
	return (fd);
}

/* Takes what came to the `n` sockets, `got[i]` more to the i-th; waits for one at least. */
static void
collect(int type, const int *fds, int n, int *got)
{
	struct pollfd p[8];
	char b[16];
	int c;

	for (int i = 0; i < n; i++)
		p[i] = (struct pollfd){ .fd = fds[i], .events = POLLIN };
	if (poll(p, n, 20000) <= 0)
		errx(1, "nothing came");
	for (int i = 0; i < n; i++) {
		if (type == SOCK_DGRAM) {
			while (recv(fds[i], b, sizeof(b), 0) > 0)
				got[i]++;
		} else {
			while ((c = accept(fds[i], NULL, NULL)) >= 0) {
				got[i]++;
				close(c);
			}
		}
	}
}

/* `count` senders, each with a port of its own, to the `n` sockets at `port`. */
static void
send_to(int af, int type, int port, const int *fds, int n, int count, int *got)
{
	struct where w = at(af, 0, port);
	int fd;

	memset(got, 0, n * sizeof(*got));
	for (int i = 0; i < count; i++) {
		if ((fd = socket(af, type, 0)) < 0 ||
		    connect(fd, (struct sockaddr *)&w.ss, w.len) != 0)
			err(1, "sender");
		if (type == SOCK_DGRAM && send(fd, "x", 1, 0) != 1)
			err(1, "send");
		collect(type, fds, n, got);
		close(fd);
	}
}

static void
groups(int af, int type)
{
	struct where w;
	int fds[4], got[4], fd, one = 1, port, sum = 0;

	/* Four share. */
	fds[0] = member(af, type, 0, 0, SO_REUSEPORT_LB);
	port = port_of(fds[0]);
	for (int i = 1; i < 4; i++)
		if ((fds[i] = member(af, type, 0, port, SO_REUSEPORT_LB)) < 0)
			err(1, "member");
	send_to(af, type, port, fds, 4, N, got);
	for (int i = 0; i < 4; i++) {
		check(got[i] >= N / 16, "share", i, got[i]);
		sum += got[i];
	}
	check(sum == N, "all", sum, N);

	/* One that is not in the group shares its port but gets nothing. */
	check(member(af, type, 0, port, 0) == -1 && errno == EADDRINUSE, "no option", errno, 0);
	check(member(af, type, 0, port, SO_REUSEPORT) == -1 && errno == EADDRINUSE,
	    "SO_REUSEPORT", errno, 0);

	/* A member goes. */
	close(fds[3]);
	send_to(af, type, port, fds, 3, N / 4, got);
	check(got[0] + got[1] + got[2] == N / 4, "after a close", got[0] + got[1] + got[2], N / 4);

	/* The wildcard's group gets nothing, then everything. */
	if ((fds[3] = member(af, type, 1, port, SO_REUSEPORT_LB)) < 0)
		err(1, "wildcard");
	send_to(af, type, port, fds, 4, N / 4, got);
	check(got[3] == 0, "wildcard beside the address", got[3], 0);
	for (int i = 0; i < 3; i++)
		close(fds[i]);
	send_to(af, type, port, &fds[3], 1, N / 4, got);
	check(got[0] == N / 4, "wildcard alone", got[0], N / 4);

	/* It comes before a socket of the address itself, without the option. */
	if ((fds[0] = member(af, type, 0, port, SO_REUSEADDR)) < 0)
		err(1, "beside the wildcard");
	fds[1] = fds[3];
	send_to(af, type, port, fds, 2, N / 8, got);
	check(got[0] == 0, "before the address", got[0], got[1]);
	close(fds[0]);
	close(fds[1]);

	/* The option after bind lets others in, but its socket is no member. */
	fds[0] = member(af, type, 0, 0, 0);
	port = port_of(fds[0]);
	setsockopt(fds[0], SOL_SOCKET, SO_REUSEPORT_LB, &one, sizeof(one));
	if ((fds[1] = member(af, type, 0, port, SO_REUSEPORT_LB)) < 0)
		err(1, "beside a late option");
	send_to(af, type, port, fds, 2, N / 8, got);
	check(got[0] == 0 && got[1] == N / 8, "late option", got[0], got[1]);
	close(fds[0]);
	close(fds[1]);

	/* A socket for both protocols and every address: no group, one gets all. */
	if (af == AF_INET6) {
		int zero = 0;

		port = 0;
		for (int i = 0; i < 2; i++) {
			w = at(af, 1, port);
			fds[i] = socket(af, type | SOCK_NONBLOCK, 0);
			setsockopt(fds[i], SOL_SOCKET, SO_REUSEPORT_LB, &one, sizeof(one));
			setsockopt(fds[i], IPPROTO_IPV6, IPV6_V6ONLY, &zero, sizeof(zero));
			if (bind(fds[i], (struct sockaddr *)&w.ss, w.len) != 0)
				err(1, "both protocols");
			if (type == SOCK_STREAM)
				listen(fds[i], 32);
			port = port_of(fds[i]);
		}
		for (fd = AF_INET; fd != 0; fd = fd == AF_INET ? AF_INET6 : 0) {
			send_to(fd, type, port, fds, 2, N / 8, got);
			check(got[0] == 0 || got[1] == 0, "both protocols", got[0], got[1]);
		}
		close(fds[0]);
		close(fds[1]);
	}
}

/* One sender's datagrams all reach one member; a member that connects leaves. */
static void
udp(int af)
{
	struct where w, me;
	int fds[4], got[4] = { 0 }, fd, many = 0, port;

	fds[0] = member(af, SOCK_DGRAM, 0, 0, SO_REUSEPORT_LB);
	port = port_of(fds[0]);
	for (int i = 1; i < 4; i++)
		fds[i] = member(af, SOCK_DGRAM, 0, port, SO_REUSEPORT_LB);
	w = at(af, 0, port);
	fd = member(af, SOCK_DGRAM, 0, 0, 0);
	for (int i = 0; i < 20; i++) {
		if (sendto(fd, "x", 1, 0, (struct sockaddr *)&w.ss, w.len) != 1)
			err(1, "sendto");
		collect(SOCK_DGRAM, fds, 4, got);
	}
	for (int i = 0; i < 4; i++)
		many += got[i] != 0;
	check(many == 1, "one sender", many, 1);
	/* It connects to that sender: others' datagrams go to the rest. */
	me = at(af, 0, port_of(fd));
	if (connect(fds[2], (struct sockaddr *)&me.ss, me.len) != 0)
		err(1, "member connects");
	send_to(af, SOCK_DGRAM, port, fds, 4, N / 4, got);
	check(got[2] == 0, "connected member", got[2], 0);
	for (int i = 0; i < 4; i++)
		close(fds[i]);
	close(fd);
}

static int
domain(int fd, int d)
{
	return (setsockopt(fd, IPPROTO_TCP, TCP_REUSPORT_LB_NUMA, &d, sizeof(d)) == 0 ? 0 : errno);
}

static void
rules(int af)
{
	struct where w;
	int fds[2], got[2], e, fd, one = 1, port, st;
	pid_t pid;

	/* No connections from a socket with the option. */
	fd = member(af, SOCK_STREAM, 0, 0, 0);
	fds[0] = socket(af, SOCK_STREAM, 0);
	setsockopt(fds[0], SOL_SOCKET, SO_REUSEPORT_LB, &one, sizeof(one));
	w = at(af, 0, port_of(fd));
	e = connect(fds[0], (struct sockaddr *)&w.ss, w.len) == 0 ? 0 : errno;
	check(e == EOPNOTSUPP, "connect", e, EOPNOTSUPP);
	close(fds[0]);

	/* Another user stays out. */
	fds[0] = member(af, SOCK_STREAM, 0, 0, SO_REUSEPORT_LB);
	port = port_of(fds[0]);
	fflush(stdout);
	if ((pid = fork()) == 0) {
		if (setuid(2001) != 0)
			_exit(2);
		_exit(member(af, SOCK_STREAM, 0, port, SO_REUSEPORT_LB) != -1 ||
		    errno != EADDRINUSE);
	}
	waitpid(pid, &st, 0);
	check(st == 0, "another user", st, 0);

	/* Memory domains: members only, and only such as there are. */
	e = domain(fd, TCP_REUSPORT_LB_NUMA_NODOM);
	check(e == ENOENT, "domain of no member", e, ENOENT);
	e = domain(fds[0], 1000);
	check(e == EINVAL, "no such domain", e, EINVAL);
	fds[1] = member(af, SOCK_STREAM, 0, port, SO_REUSEPORT_LB);
	for (int d = -2; d <= 0; d++) {
		for (int i = 0; i < 2; i++) {
			e = domain(fds[i], d);
			check(e == 0, "domain", d, e);
		}
		send_to(af, SOCK_STREAM, port, fds, 2, N / 4, got);
		check(got[0] > 0 && got[1] > 0, "one domain", got[0], got[1]);
	}
	close(fds[0]);
	close(fds[1]);
	close(fd);
}

int
main(void)
{
	static const int afs[] = { AF_INET, AF_INET6 };

	for (int i = 0; i < 2; i++) {
		groups(afs[i], SOCK_STREAM);
		groups(afs[i], SOCK_DGRAM);
		udp(afs[i]);
		rules(afs[i]);
	}
	printf("reuselb: %s\n", failed ? "FAILED" : "ok");
	return (failed);
}
