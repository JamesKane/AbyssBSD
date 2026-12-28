/* SPDX-License-Identifier: BSD-2-Clause */
/*
 * Accept filters (SO_ACCEPTFILTER): when a listener hands out a connection, what happens to
 * those that wait as they end, as the queue fills and as the filter goes, and the calls'
 * errors. The four filters are modules, loaded here.
 */

#include <sys/param.h>
#include <sys/linker.h>
#include <sys/socket.h>
#include <sys/sysctl.h>
#include <netinet/in.h>
#include <netinet/tcp.h>

#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

static int failed;
/* FreeBSD still finds a filter whose module went, without its code. */
static int stock;

static void
check(int ok, const char *what, long a, long b)
{
	if (ok)
		return;
	printf("accf: %s: %ld, %ld\n", what, a, b);
	failed = 1;
}

static const struct {
	const char *mod, *name;
} filters[] = {
	{ "accf_data", "dataready" }, { "accf_http", "httpready" },
	{ "accf_dns", "dnsready" }, { "accf_tls", "tlsready" },
};
#define NFILTERS nitems(filters)

/* setsockopt's error, or 0. */
static int
filter(int fd, const char *name)
{
	struct accept_filter_arg a;

	memset(&a, 0, sizeof(a));
	strlcpy(a.af_name, name, sizeof(a.af_name));
	return (setsockopt(fd, SOL_SOCKET, SO_ACCEPTFILTER, &a, sizeof(a)) == 0 ? 0 : errno);
}

static int
unfilter(int fd)
{
	return (setsockopt(fd, SOL_SOCKET, SO_ACCEPTFILTER, NULL, 0) == 0 ? 0 : errno);
}

static struct sockaddr_storage at;

static int
listener(int af, const char *name, int backlog)
{
	socklen_t len;
	int fd = socket(af, SOCK_STREAM | SOCK_NONBLOCK, 0), e;

	memset(&at, 0, sizeof(at));
	at.ss_family = af;
	at.ss_len = af == AF_INET ? sizeof(struct sockaddr_in) : sizeof(struct sockaddr_in6);
	if (af == AF_INET)
		((struct sockaddr_in *)&at)->sin_addr.s_addr = htonl(INADDR_LOOPBACK);
	else
		((struct sockaddr_in6 *)&at)->sin6_addr = in6addr_loopback;
	check(bind(fd, (struct sockaddr *)&at, at.ss_len) == 0, "bind", errno, 0);
	len = sizeof(at);
	getsockname(fd, (struct sockaddr *)&at, &len);
	check(listen(fd, backlog) == 0, "listen", errno, 0);
	if (name != NULL) {
		e = filter(fd, name);
		check(e == 0, name, e, 0);
	}
	return (fd);
}

static int
client(void)
{
	int fd = socket(at.ss_family, SOCK_STREAM, 0), on = 1;

	setsockopt(fd, IPPROTO_TCP, TCP_NODELAY, &on, sizeof(on));
	check(connect(fd, (struct sockaddr *)&at, at.ss_len) == 0, "connect", errno, 0);
	return (fd);
}

static int
readable(int fd, int ms)
{
	struct pollfd p = { .fd = fd, .events = POLLIN };

	return (poll(&p, 1, ms) == 1);
}

static int
option(int fd, int name)
{
	socklen_t len = sizeof(int);
	int v = -1;

	getsockopt(fd, SOL_SOCKET, name, &v, &len);
	return (v);
}

/* That the listener has nothing to hand out. */
static void
waits(int l, const char *what, long n)
{
	int fd;

	check(!readable(l, 50), what, n, -1);
	fd = accept(l, NULL, NULL);
	check(fd < 0 && errno == EWOULDBLOCK, what, n, fd);
	if (fd >= 0)
		close(fd);
}

static int
comes(int l, const char *what, long n)
{
	int fd;

	check(readable(l, 5000), what, n, -2);
	fd = accept(l, NULL, NULL);
	check(fd >= 0, what, n, errno);
	return (fd);
}

static void
errors(void)
{
	struct accept_filter_arg a;
	socklen_t len;
	int l = listener(AF_INET, NULL, 5), s = socket(AF_INET, SOCK_STREAM, 0), e;

	for (u_int i = 0; i < NFILTERS; i++) {
		e = filter(l, filters[i].name);
		check(e == ENOENT || (stock && e == 0), "a filter not loaded", i, e);
		if (e == 0)
			unfilter(l);
	}
	for (u_int i = 0; i < NFILTERS; i++)
		check(kldload(filters[i].mod) > 0, filters[i].mod, errno, 0);
	for (u_int i = 0; i < NFILTERS; i++) {
		e = filter(l, filters[i].name);
		check(e == 0, "a filter loaded", i, e);
		e = filter(l, filters[i].name);
		check(e == EBUSY, "a second filter", i, e);
		len = sizeof(a);
		memset(&a, 0xff, sizeof(a));
		e = getsockopt(l, SOL_SOCKET, SO_ACCEPTFILTER, &a, &len);
		check(e == 0 && len == sizeof(a), "the filter's name", errno, len);
		check(strcmp(a.af_name, filters[i].name) == 0 && a.af_arg[0] == 0, a.af_name, i, 0);
		check(option(l, SO_ACCEPTCONN) != 0, "SO_ACCEPTCONN", 0, 0);
		e = unfilter(l);
		check(e == 0, "removing it", i, e);
		e = unfilter(l);
		check(e == 0, "removing none", i, e);
	}
	len = sizeof(a);
	e = getsockopt(l, SOL_SOCKET, SO_ACCEPTFILTER, &a, &len);
	check(e == -1 && errno == EINVAL, "the name of none", e, errno);
	e = filter(s, "dataready");
	check(e == EINVAL, "a filter without listen", e, 0);
	e = filter(s, "nosuch");
	check(e == ENOENT, "no such filter without listen", e, 0);
	e = unfilter(s);
	check(e == EINVAL, "removing without listen", e, 0);
	e = setsockopt(l, SOL_SOCKET, SO_ACCEPTFILTER, &a, sizeof(a) - 1);
	check(e == -1 && errno == EINVAL, "a short argument", e, errno);
	close(l);
	close(s);
}

/* What is sent, piece by piece ("|" between), and whether the connection comes after the last;
 * after each earlier one it must not. The pieces of `dns` and `tls` have their length. */
static const struct {
	const char *name, *pieces;
	int comes;
} talks[] = {
	{ "dataready", "x", 1 },
	{ "httpready", "G|ET / HT|TP/1.1\r\n|Host: a\r\n|\r\n", 1 },
	{ "httpready", "GET / HTTP/1.0\r\n\r\n", 1 },
	{ "httpready", "HEAD / HTTP/1.1\n|\n", 1 },
	{ "httpready", "H|E|A|D| |/| |H|T|T|P|/|1|.|1|\r|\n|\r|\n", 1 },
	{ "httpready", "GET  /a   HTTP/1.1|\r\n\r\n", 1 },
	{ "httpready", "GET / HTTP/1.1\r\nA: b\r\n\r\nmore", 0 },
	{ "httpready", "GET / HTTP/1.2", 1 },
	{ "httpready", "GET / HTTP/2", 1 },
	{ "httpready", "GET / HTTP/1", 0 },
	{ "httpready", "GET / HTTP/2.0", 1 },
	{ "httpready", "GET /\r", 1 },
	{ "httpready", "GET / X", 1 },
	{ "httpready", "GE|X", 1 },
	{ "httpready", "P", 0 },
	{ "httpready", "P|O", 1 },
	{ "httpready", "get / HTTP/1.1", 1 },
};

static void
talk(int af)
{
	for (u_int i = 0; i < nitems(talks); i++) {
		int l = listener(af, talks[i].name, 5), c = client(), s;
		char buf[128], *p = buf, *q;

		strlcpy(buf, talks[i].pieces, sizeof(buf));
		waits(l, "before anything", i);
		check(option(l, SO_LISTENINCQLEN) == 1, "SO_LISTENINCQLEN", i,
		    option(l, SO_LISTENINCQLEN));
		while ((q = strsep(&p, "|")) != NULL) {
			write(c, q, strlen(q));
			if (p != NULL || !talks[i].comes)
				waits(l, talks[i].pieces, p == NULL ? -1 : p - buf);
		}
		if (talks[i].comes) {
			struct accept_filter_arg a;
			socklen_t len = sizeof(a);
			ssize_t want = 0, n;

			s = comes(l, talks[i].pieces, i);
			for (const char *r = talks[i].pieces; *r != '\0'; r++)
				want += *r != '|';
			n = recv(s, buf, sizeof(buf), 0);
			check(n == want, "all of it is there", n, want);
			check(getsockopt(s, SOL_SOCKET, SO_ACCEPTFILTER, &a, &len) == -1 &&
			    errno == EINVAL, "the accepted socket's filter", errno, 0);
			check(option(l, SO_LISTENINCQLEN) == 0, "none waits", i, 0);
			close(s);
		}
		close(c);
		close(l);
	}
}

static void
bytes(const char *name, const char *what, const void *first, size_t n1, const void *then, size_t n2)
{
	int l = listener(AF_INET, name, 5), c = client(), s;

	if (n1 != 0) {
		write(c, first, n1);
		waits(l, what, 1);
	}
	write(c, then, n2);
	s = comes(l, what, 2);
	close(s);
	close(c);
	close(l);
}

static void
lengths(void)
{
	bytes("dnsready", "dns", "\0", 1, "\3abc", 4);
	bytes("dnsready", "dns in parts", "\0\3ab", 4, "c", 1);
	bytes("dnsready", "dns of nothing", NULL, 0, "\0\0", 2);
	bytes("tlsready", "tls", "\x16\3\1\0", 4, "\2ab", 3);
	bytes("tlsready", "tls in parts", "\x16\3\1\0\3ab", 7, "c", 1);
	bytes("tlsready", "not tls", "GET ", 4, "/", 1);
	bytes("tlsready", "too long for tls", "\x16\3\1\x40", 4, "\1", 1);
}

/* The client goes before its request is whole: by FIN and by RST. */
static void
ends(void)
{
	static const struct {
		const char *name, *sent;
		int fin, rst;
	} t[] = {
		{ "dataready", "", 1, 1 },
		{ "httpready", "", 1, 1 },
		{ "httpready", "GET / HTTP/1.1\r\n", 1, 1 },
		{ "tlsready", "\x16", 1, 1 },
		{ "dnsready", "\1", 0, 0 },
	};

	for (u_int i = 0; i < nitems(t); i++) {
		for (int rst = 0; rst < 2; rst++) {
			struct linger lin = { .l_onoff = 1, .l_linger = 0 };
			int l = listener(AF_INET, t[i].name, 5), c = client(), s, got;

			write(c, t[i].sent, strlen(t[i].sent));
			waits(l, "before the end", i);
			if (rst)
				setsockopt(c, SOL_SOCKET, SO_LINGER, &lin, sizeof(lin));
			close(c);
			got = readable(l, 300);
			check(got == (rst ? t[i].rst : t[i].fin), rst ? "reset" : "closed", i, got);
			check(option(l, SO_LISTENINCQLEN) == !got, "left waiting", i,
			    option(l, SO_LISTENINCQLEN));
			s = accept(l, NULL, NULL);
			check((s >= 0) == got || (rst && errno == ECONNABORTED), "accept", s, errno);
			if (s >= 0)
				close(s);
			close(l);
		}
	}
}

/* One more than the backlog may wait; then the oldest goes, reset. */
static void
fills(void)
{
	int l = listener(AF_INET, "dataready", 2), c[6], s, n;
	char b;

	for (int i = 0; i < 6; i++) {
		c[i] = client();
		usleep(20000);
	}
	n = option(l, SO_LISTENINCQLEN);
	check(n == 3, "how many wait", n, 3);
	check(option(l, SO_LISTENQLEN) == 0, "none is ready", 0, 0);
	for (int i = 0; i < 3; i++) {
		check(readable(c[i], 1000), "an old one is let go", i, 0);
		n = recv(c[i], &b, 1, MSG_DONTWAIT);
		check(n == -1 && errno == ECONNRESET, "by a reset", n, errno);
	}
	for (int i = 3; i < 6; i++)
		check(!readable(c[i], 20), "a new one stays", i, 0);
	/* Those that wait do not keep one with data out, and the order is of the data. */
	write(c[5], "5", 1);
	s = comes(l, "the last first", 5);
	check(recv(s, &b, 1, 0) == 1 && b == '5', "it is that one", b, '5');
	close(s);
	/* The listener's close ends the rest. */
	close(l);
	for (int i = 3; i < 5; i++) {
		check(readable(c[i], 1000), "the listener is closed", i, 0);
		n = recv(c[i], &b, 1, MSG_DONTWAIT);
		check(n == -1 && errno == ECONNRESET, "so it is reset", n, errno);
	}
	for (int i = 0; i < 6; i++)
		close(c[i]);
}

/* A filter removed: new connections come at once, those that waited wait on. */
static void
removed(void)
{
	int l = listener(AF_INET, "dataready", 5), old = client(), new, s;

	waits(l, "old", 0);
	check(unfilter(l) == 0, "unfilter", errno, 0);
	waits(l, "old, the filter gone", 0);
	new = client();
	s = comes(l, "new", 0);
	close(s);
	waits(l, "old, after new", 0);
	write(old, "x", 1);
	s = comes(l, "old", 0);
	close(s);
	close(old);
	close(new);
	close(l);
}

/* A full buffer waits no longer, and SO_RCVLOWAT is what dataready asks for. */
static void
limits(void)
{
	int l = listener(AF_INET, "httpready", 5), c, s, v = 4096;
	char buf[4096];

	setsockopt(l, SOL_SOCKET, SO_RCVBUF, &v, sizeof(v));
	c = client();
	fcntl(c, F_SETFL, O_NONBLOCK);
	memset(buf, 'a', sizeof(buf));
	memcpy(buf, "GET /", 5);
	write(c, buf, 2000);
	waits(l, "a long line", 0);
	memset(buf, 'a', 5);
	for (int i = 0; i < 40; i++) {
		if (readable(l, 10))
			break;
		write(c, buf, sizeof(buf));
	}
	s = comes(l, "a full buffer", 0);
	close(s);
	close(c);
	close(l);

	l = listener(AF_INET, "dataready", 5);
	v = 4;
	setsockopt(l, SOL_SOCKET, SO_RCVLOWAT, &v, sizeof(v));
	c = client();
	write(c, "abc", 3);
	waits(l, "less than SO_RCVLOWAT", 0);
	write(c, "d", 1);
	s = comes(l, "SO_RCVLOWAT", 0);
	close(s);
	close(c);
	close(l);
}

/* The modules go only if net.accf.unloadable says so. */
static void
unload(void)
{
	size_t len = sizeof(int);
	int v = -1, on = 1, l = listener(AF_INET, NULL, 5), e;

	check(sysctlbyname("net.accf.unloadable", &v, &len, &on, sizeof(on)) == 0 && v == 0,
	    "net.accf.unloadable", v, errno);
	v = 0;
	sysctlbyname("net.accf.unloadable", NULL, NULL, &v, sizeof(v));
	for (u_int i = 0; i < NFILTERS; i++) {
		char ko[32];

		snprintf(ko, sizeof(ko), "%s.ko", filters[i].mod);
		e = kldunload(kldfind(ko));
		check(e == -1 && errno == EOPNOTSUPP, "kldunload", e, errno);
	}
	sysctlbyname("net.accf.unloadable", NULL, NULL, &on, sizeof(on));
	for (u_int i = 0; i < NFILTERS; i++) {
		char ko[32];

		snprintf(ko, sizeof(ko), "%s.ko", filters[i].mod);
		e = kldunload(kldfind(ko));
		check(e == 0, "kldunload when it may", i, errno);
		e = filter(l, filters[i].name);
		check(e == ENOENT || stock, "a filter unloaded", i, e);
		unfilter(l);
	}
	sysctlbyname("net.accf.unloadable", NULL, NULL, &v, sizeof(v));
	close(l);
}

/* net.inet.accf.http.parsehttpversion off: any version waits for its headers. */
static void
any_version(void)
{
	int off = 0, on = 1, l, c, s;

	check(sysctlbyname("net.inet.accf.http.parsehttpversion", NULL, NULL, &off,
	    sizeof(off)) == 0, "parsehttpversion", errno, 0);
	l = listener(AF_INET, "httpready", 5);
	c = client();
	write(c, "GET /\r\n", 7);
	waits(l, "any version", 0);
	write(c, "\r\n", 2);
	s = comes(l, "any version", 1);
	sysctlbyname("net.inet.accf.http.parsehttpversion", NULL, NULL, &on, sizeof(on));
	close(s);
	close(c);
	close(l);
}

int
main(void)
{
	char ident[64] = "";
	size_t len = sizeof(ident);

	setvbuf(stdout, NULL, _IOLBF, 0);
	sysctlbyname("kern.ident", ident, &len, NULL, 0);
	stock = strcmp(ident, "ABYSSBSD") != 0;
	errors();
	talk(AF_INET);
	talk(AF_INET6);
	lengths();
	ends();
	fills();
	removed();
	limits();
	any_version();
	unload();
	printf("accf: %s\n", failed ? "FAILED" : "ok");
	return (failed);
}
