/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * oob: TCP's urgent byte over the loopback, at many places in the stream:
 * poll(2) tells of it, the reader is at the mark, the byte comes with
 * MSG_OOB, and the stream goes on without it. FreeBSD SA-26:93's ground.
 *
 * Runs on FreeBSD 15.2 too, where the expected answers come from.
 *
 * Exits 0 on success; prints what failed otherwise.
 */

#include <sys/param.h>
#include <sys/socket.h>

#include <netinet/in.h>
#include <netinet/tcp.h>

#include <err.h>
#include <errno.h>
#include <poll.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define	MAXOFF	1100
#define	SUFFIX	17

static char data[MAXOFF + SUFFIX], buf[MAXOFF + SUFFIX + 1];

static void
in_band(int s, size_t len, size_t off, int split)
{
	size_t got;
	ssize_t n;

	for (got = 0; got < len; got += n) {
		n = recv(s, buf, len - got, 0);
		if (n <= 0)
			err(1, "%zu/%d: recv at %zu: %zd", off, split, got, n);
		if (memcmp(buf, data + got, n) != 0)
			errx(1, "%zu/%d: wrong bytes at %zu of %zu (%zd)",
			    off, split, got, len, n);
	}
}

int
main(void)
{
	struct sockaddr_in sin;
	struct pollfd p;
	socklen_t len;
	size_t i, off;
	ssize_t n;
	int c, l, one, s, split;
	char b;

	for (i = 0; i < sizeof(data); i++)
		data[i] = 'a' + i % 26;
	memset(&sin, 0, sizeof(sin));
	sin.sin_len = sizeof(sin);
	sin.sin_family = AF_INET;
	sin.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
	len = sizeof(sin);
	if ((l = socket(PF_INET, SOCK_STREAM, 0)) < 0 ||
	    bind(l, (struct sockaddr *)&sin, sizeof(sin)) != 0 ||
	    getsockname(l, (struct sockaddr *)&sin, &len) != 0 ||
	    listen(l, 1) != 0 ||
	    (c = socket(PF_INET, SOCK_STREAM, 0)) < 0 ||
	    connect(c, (struct sockaddr *)&sin, sizeof(sin)) != 0 ||
	    (s = accept(l, NULL, NULL)) < 0)
		err(1, "connection");
	one = 1;
	if (setsockopt(c, IPPROTO_TCP, TCP_NODELAY, &one, sizeof(one)) != 0)
		err(1, "TCP_NODELAY");

	for (off = 0; off <= MAXOFF; off++) {
		for (split = 0; split < 2; split++) {
			memcpy(buf, data, off);
			buf[off] = 'A';
			if (split == 0 && off > 0 &&
			    send(c, buf, off, 0) != (ssize_t)off)
				err(1, "%zu: send", off);
			i = split ? 0 : off;
			if (send(c, buf + i, off + 1 - i, MSG_OOB) !=
			    (ssize_t)(off + 1 - i))
				err(1, "%zu/%d: send urgent", off, split);
			if (send(c, data, SUFFIX, 0) != SUFFIX)
				err(1, "%zu/%d: send after", off, split);
			in_band(s, off, off, split);
			p.fd = s;
			p.events = POLLPRI;
			p.revents = 0;
			if (poll(&p, 1, 3000) != 1) {
				b = 0;
				n = recv(s, &b, 1, MSG_OOB);
				errx(1, "%zu/%d: no POLLPRI; at mark %d, "
				    "MSG_OOB %zd %x errno %d", off, split,
				    sockatmark(s), n, b, errno);
			}
			if (sockatmark(s) != 1)
				errx(1, "%zu/%d: not at mark", off, split);
			while ((n = recv(s, &b, 1, MSG_OOB)) < 0 &&
			    errno == EWOULDBLOCK)
				usleep(1000);
			if (n != 1 || b != 'A')
				errx(1, "%zu/%d: urgent byte %zd %x", off,
				    split, n, b);
			in_band(s, SUFFIX, off, split);
		}
	}
	close(c);
	if (recv(s, &b, 1, 0) != 0)
		errx(1, "more after the end");
	return (0);
}
