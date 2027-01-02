/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * ipopts: the IPv4 header options of a socket (IP_OPTIONS, ip(4)). What is
 * set is read back after four bytes for a source route's first stop, which
 * is taken out of the route; lengths and options that are malformed are
 * refused, and clear what was set; an empty value clears them too. UDP and TCP carry their data over the
 * loopback interface with a record route option in each packet, and a TCP
 * socket that is accepted does not take its listener's options.
 *
 * Exits 0 on success; prints what failed otherwise.
 */

#include <sys/param.h>
#include <sys/socket.h>
#include <sys/wait.h>

#include <netinet/in.h>
#include <netinet/ip.h>
#include <arpa/inet.h>

#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static int failures;

#define CHECK(cond, ...) do {						\
	if (!(cond)) {							\
		printf("ipopts: line %d: ", __LINE__);			\
		printf(__VA_ARGS__);					\
		printf(" (errno %d)\n", errno);				\
		failures++;						\
	}								\
} while (0)

/* A route to record, with room for one address. */
static const unsigned char rr[8] = { IPOPT_NOP, IPOPT_RR, 7, 4, 0, 0, 0, 0 };

static int
set(int s, const void *opts, socklen_t len)
{
	errno = 0;
	return (setsockopt(s, IPPROTO_IP, IP_OPTIONS, opts, len));
}

static socklen_t
get(int s, int name, unsigned char *buf, socklen_t len)
{
	if (getsockopt(s, IPPROTO_IP, name, buf, &len) != 0)
		return ((socklen_t)-1);
	return (len);
}

static void
values(void)
{
	/* To 10.1.2.3, then 10.4.5.6; and a route recorded. */
	static const unsigned char route[20] = {
		IPOPT_NOP, IPOPT_LSRR, 11, 4, 10, 1, 2, 3, 10, 4, 5, 6,
		IPOPT_NOP, IPOPT_RR, 7, 4, 0, 0, 0, 0,
	};
	static const unsigned char kept[20] = {
		10, 1, 2, 3,
		IPOPT_NOP, IPOPT_LSRR, 7, 4, 10, 4, 5, 6,
		IPOPT_NOP, IPOPT_RR, 7, 4, 0, 0, 0, 0,
	};
	static const unsigned char toolong[4] = { IPOPT_RR, 9, 4, 0 };
	static const unsigned char noroute[4] = { IPOPT_LSRR, 3, 4, 0 };
	unsigned char buf[256], big[256];
	socklen_t n;
	int s;

	s = socket(AF_INET, SOCK_DGRAM, 0);
	CHECK(s >= 0, "socket");
	n = get(s, IP_OPTIONS, buf, sizeof(buf));
	CHECK(n == 0, "no options read as %d bytes", (int)n);

	CHECK(set(s, rr, sizeof(rr)) == 0, "a record route");
	n = get(s, IP_OPTIONS, buf, sizeof(buf));
	CHECK(n == 12 && memcmp(buf, "\0\0\0\0", 4) == 0 &&
	    memcmp(buf + 4, rr, sizeof(rr)) == 0, "read back %d bytes", (int)n);
	n = get(s, IP_RETOPTS, buf, sizeof(buf));
	CHECK(n == 12, "IP_RETOPTS read %d bytes", (int)n);

	CHECK(set(s, route, sizeof(route)) == 0, "a source route");
	n = get(s, IP_OPTIONS, buf, sizeof(buf));
	CHECK(n == sizeof(kept) && memcmp(buf, kept, sizeof(kept)) == 0,
	    "the route read back as %d bytes", (int)n);

	/*
	 * A value too long to look at, and a name that cannot be set, leave
	 * the options as they were; a value refused for what it holds
	 * clears them (ip_pcbopts() frees the old ones first).
	 */
	memset(big, IPOPT_NOP, sizeof(big));
	CHECK(set(s, big, 240) == -1 && errno == EMSGSIZE, "240 bytes");
	CHECK(setsockopt(s, IPPROTO_IP, IP_RETOPTS, rr, sizeof(rr)) == -1 &&
	    errno == ENOPROTOOPT, "IP_RETOPTS set");
	n = get(s, IP_OPTIONS, buf, sizeof(buf));
	CHECK(n == sizeof(kept), "after those refusals %d bytes", (int)n);
	CHECK(set(s, big, 3) == -1 && errno == EINVAL, "three bytes");
	n = get(s, IP_OPTIONS, buf, sizeof(buf));
	CHECK(n == 0, "after a refused value %d bytes", (int)n);
	CHECK(set(s, big, 44) == -1 && errno == EINVAL, "44 bytes");
	CHECK(set(s, toolong, 4) == -1 && errno == EINVAL,
	    "an option past the end");
	CHECK(set(s, noroute, 4) == -1 && errno == EINVAL,
	    "a route with no stop");

	/* Forty bytes are the most; forty-four with a route's first stop. */
	CHECK(set(s, big, 40) == 0, "40 bytes");
	big[0] = IPOPT_LSRR;
	big[1] = 11;
	big[2] = 4;
	CHECK(set(s, big, 44) == 0, "44 bytes with a route");
	n = get(s, IP_OPTIONS, buf, sizeof(buf));
	CHECK(n == 44 && buf[5] == 7, "the long route read back as %d", (int)n);

	CHECK(set(s, NULL, 0) == 0, "clearing");
	n = get(s, IP_OPTIONS, buf, sizeof(buf));
	CHECK(n == 0, "cleared options read as %d bytes", (int)n);
	close(s);
}

static void
loopback(struct sockaddr_in *sin)
{
	memset(sin, 0, sizeof(*sin));
	sin->sin_len = sizeof(*sin);
	sin->sin_family = AF_INET;
	sin->sin_addr.s_addr = htonl(INADDR_LOOPBACK);
}

static void
udp(void)
{
	struct sockaddr_in sin;
	socklen_t len = sizeof(sin);
	char buf[64];
	int a, b;

	a = socket(AF_INET, SOCK_DGRAM, 0);
	b = socket(AF_INET, SOCK_DGRAM, 0);
	loopback(&sin);
	CHECK(bind(a, (struct sockaddr *)&sin, sizeof(sin)) == 0, "bind");
	CHECK(getsockname(a, (struct sockaddr *)&sin, &len) == 0, "name");
	CHECK(set(b, rr, sizeof(rr)) == 0, "a record route");
	CHECK(sendto(b, "with options", 12, 0, (struct sockaddr *)&sin,
	    sizeof(sin)) == 12, "sendto");
	CHECK(recv(a, buf, sizeof(buf), 0) == 12 &&
	    memcmp(buf, "with options", 12) == 0, "the datagram");
	close(a);
	close(b);
}

#define TOTAL	(300 * 1024)

static void
tcp(void)
{
	struct sockaddr_in sin;
	socklen_t len = sizeof(sin);
	unsigned char buf[4096], opts[64];
	size_t got = 0, i;
	ssize_t n;
	pid_t pid;
	int l, c, s, status, bad = 0;

	l = socket(AF_INET, SOCK_STREAM, 0);
	loopback(&sin);
	CHECK(bind(l, (struct sockaddr *)&sin, sizeof(sin)) == 0, "bind");
	CHECK(getsockname(l, (struct sockaddr *)&sin, &len) == 0, "name");
	CHECK(set(l, rr, sizeof(rr)) == 0, "the listener's options");
	CHECK(listen(l, 1) == 0, "listen");

	pid = fork();
	if (pid == 0) {
		c = socket(AF_INET, SOCK_STREAM, 0);
		if (set(c, rr, sizeof(rr)) != 0 ||
		    connect(c, (struct sockaddr *)&sin, sizeof(sin)) != 0)
			_exit(1);
		for (i = 0; i < sizeof(buf); i++)
			buf[i] = (unsigned char)(i * 7);
		for (i = 0; i < TOTAL; i += sizeof(buf))
			if (write(c, buf, sizeof(buf)) != (ssize_t)sizeof(buf))
				_exit(2);
		close(c);
		_exit(0);
	}
	s = accept(l, NULL, NULL);
	CHECK(s >= 0, "accept");
	CHECK(get(s, IP_OPTIONS, opts, sizeof(opts)) == 0,
	    "the accepted socket has options");
	while ((n = read(s, buf, sizeof(buf))) > 0) {
		for (i = 0; i < (size_t)n; i++, got++)
			if (buf[i] != (unsigned char)((got % 4096) * 7))
				bad++;
	}
	CHECK(n == 0 && got == TOTAL && bad == 0,
	    "read %zu bytes, %d wrong", got, bad);
	CHECK(waitpid(pid, &status, 0) == pid && WIFEXITED(status) &&
	    WEXITSTATUS(status) == 0, "the sender, status %#x", status);
	close(s);
	close(l);
}

int
main(void)
{
	values();
	udp();
	tcp();
	if (failures != 0)
		return (1);
	printf("ipopts: ok\n");
	return (0);
}
