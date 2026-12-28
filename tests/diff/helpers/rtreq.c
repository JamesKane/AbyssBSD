/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * rtreq add|change|delete [-g] [-b | -r] net/len gateway: a route by routing
 * socket, as routing daemons add one; route(8) uses netlink, which has
 * other rules for a gateway that is an address of this host's. -g sets
 * RTF_GATEWAY, -b RTF_BLACKHOLE, -r RTF_REJECT. Prints the reply's flags
 * (netstat's letters), interface, and gateway, or the error. The gateway
 * "none" leaves it out.
 */

#include <sys/param.h>
#include <sys/socket.h>

#include <net/if.h>
#include <net/route.h>
#include <netinet/in.h>
#include <arpa/inet.h>

#include <err.h>
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

struct req {
	struct rt_msghdr h;
	struct sockaddr_in dst, gw, mask;
};

int
main(int argc, char **argv)
{
	union {
		struct req r;
		char b[1024];
	} m;
	char ifname[IF_NAMESIZE] = "?", *slash;
	int c, flags = RTF_UP | RTF_STATIC, len, s, type;

	if (argc < 2)
		errx(2, "usage: rtreq add|change|delete [-g] [-b | -r] net/len gateway");
	type = strcmp(argv[1], "add") == 0 ? RTM_ADD :
	    strcmp(argv[1], "delete") == 0 ? RTM_DELETE : RTM_CHANGE;
	argc--;
	argv++;
	while ((c = getopt(argc, argv, "gbr")) != -1)
		flags |= c == 'g' ? RTF_GATEWAY : c == 'b' ? RTF_BLACKHOLE :
		    c == 'r' ? RTF_REJECT : 0;
	argc -= optind;
	argv += optind;
	if (argc != 2 || (slash = strchr(argv[0], '/')) == NULL)
		errx(2, "usage: rtreq add|change|delete [-g] [-b | -r] net/len gateway");
	*slash = '\0';
	len = atoi(slash + 1);

	memset(&m, 0, sizeof(m));
	m.r.h.rtm_msglen = sizeof(m.r);
	m.r.h.rtm_version = RTM_VERSION;
	m.r.h.rtm_type = type;
	m.r.h.rtm_flags = flags;
	m.r.h.rtm_addrs = RTA_DST | RTA_GATEWAY | RTA_NETMASK;
	m.r.h.rtm_seq = 1;
	m.r.dst.sin_len = m.r.gw.sin_len = m.r.mask.sin_len = sizeof(m.r.dst);
	m.r.dst.sin_family = m.r.gw.sin_family = m.r.mask.sin_family = AF_INET;
	if (inet_aton(argv[0], &m.r.dst.sin_addr) == 0 ||
	    (strcmp(argv[1], "none") != 0 &&
	    inet_aton(argv[1], &m.r.gw.sin_addr) == 0))
		errx(2, "bad address");
	m.r.mask.sin_addr.s_addr = htonl(len == 0 ? 0 : 0xffffffffU << (32 - len));

	if (strcmp(argv[1], "none") == 0) {
		m.r.h.rtm_addrs &= ~RTA_GATEWAY;
		m.r.gw = m.r.mask;
	}

	s = socket(PF_ROUTE, SOCK_RAW, AF_INET);
	if (s < 0)
		err(2, "socket");
	if (write(s, &m, sizeof(m.r)) != (ssize_t)sizeof(m.r)) {
		printf("%s\n", strerror(errno));
		return (1);
	}
	do {
		if (read(s, &m, sizeof(m)) < (ssize_t)sizeof(m.r.h))
			err(2, "read");
	} while (m.r.h.rtm_pid != getpid() || m.r.h.rtm_seq != 1);
	if_indextoname(m.r.h.rtm_index, ifname);
	flags = m.r.h.rtm_flags;
	printf("%s%s%s%s%s%s %s gateway %s\n", flags & RTF_UP ? "U" : "",
	    flags & RTF_GATEWAY ? "G" : "", flags & RTF_HOST ? "H" : "",
	    flags & RTF_STATIC ? "S" : "", flags & RTF_BLACKHOLE ? "B" : "",
	    flags & RTF_REJECT ? "R" : "", ifname, inet_ntoa(m.r.gw.sin_addr));
	return (0);
}
