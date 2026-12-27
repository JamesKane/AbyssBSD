/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * sockvis: who sees whose sockets in net.inet.{tcp,udp,raw}.pcblist (as root). Everyone sees all,
 * unless security.bsd.see_other_uids is 0 (then those of one's own real uid), see_other_gids is 0
 * (then those of users one shares a group with) or see_jail_proc is 0 (then none of a jail below);
 * root sees them all the same. From inside a jail only the jail's own are seen, by root too. A
 * connection a listener accepts belongs to the listener's owner, and to their jail.
 *
 * Links with: -ljail
 */

#include <sys/param.h>
#include <sys/jail.h>
#include <sys/queue.h>
#include <sys/socket.h>
#include <sys/socketvar.h>
#include <sys/sysctl.h>
#include <sys/wait.h>

#include <netinet/in.h>
#include <netinet/in_pcb.h>
#include <netinet/tcp.h>
#include <netinet/tcp_var.h>

#include <err.h>
#include <jail.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define	RAWPROTO	253

/* Who looks. */
struct who {
	uid_t	ruid, euid;
	gid_t	groups[2];
	int	ngroups;
	int	jid;
};

struct seen {
	int	tcp, udp, raw;
};

static int failed;

static void
become(const struct who *w)
{
	if (w->jid != 0 && jail_attach(w->jid) != 0)
		err(1, "jail_attach");
	if (w->ruid == 0 && w->euid == 0)
		return;
	if (setgroups(w->ngroups, w->groups) != 0 ||
	    setresgid(w->groups[0], w->groups[0], w->groups[0]) != 0 ||
	    setresuid(w->ruid, w->euid, w->ruid) != 0)
		err(1, "become %d", w->ruid);
}

/* The records of list `name` for local port `port`, or for raw sockets of protocol RAWPROTO. */
static int
count(const char *name, int port)
{
	struct xinpcb *xi;
	struct xinpgen *xig;
	char *buf, *p;
	size_t len;
	int n = 0;

	for (;;) {
		if (sysctlbyname(name, NULL, &len, NULL, 0) != 0)
			err(1, "%s", name);
		len += 64 * sizeof(struct xtcpcb);
		if ((buf = malloc(len)) == NULL)
			err(1, "malloc");
		if (sysctlbyname(name, buf, &len, NULL, 0) == 0)
			break;
		free(buf);
	}
	xig = (struct xinpgen *)buf;
	for (p = buf + xig->xig_len; p < buf + len; p += xig->xig_len) {
		xig = (struct xinpgen *)p;
		if (xig->xig_len <= sizeof(struct xinpgen))
			break;
		xi = strstr(name, "tcp") != NULL ?
		    &((struct xtcpcb *)p)->xt_inp : (struct xinpcb *)p;
		if (port != 0 ? ntohs(xi->inp_lport) == port : xi->inp_ip_p == RAWPROTO)
			n++;
	}
	free(buf);
	return (n);
}

static struct seen
look(const struct who *w, int tcp, int udp)
{
	struct seen s;
	int fds[2], st;
	pid_t pid;

	if (pipe(fds) != 0)
		err(1, "pipe");
	fflush(stdout);
	if ((pid = fork()) == 0) {
		become(w);
		s.tcp = count("net.inet.tcp.pcblist", tcp);
		s.udp = count("net.inet.udp.pcblist", udp);
		s.raw = count("net.inet.raw.pcblist", 0);
		_exit(write(fds[1], &s, sizeof(s)) != sizeof(s));
	}
	close(fds[1]);
	if (read(fds[0], &s, sizeof(s)) != sizeof(s))
		errx(1, "no answer");
	close(fds[0]);
	if (waitpid(pid, &st, 0) != pid || st != 0)
		errx(1, "viewer status %#x", st);
	return (s);
}

static int
bound(int type, int *port)
{
	struct sockaddr_in sin = { .sin_len = sizeof(sin), .sin_family = AF_INET };
	socklen_t len = sizeof(sin);
	int fd;

	sin.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
	if ((fd = socket(AF_INET, type, 0)) < 0 ||
	    bind(fd, (struct sockaddr *)&sin, sizeof(sin)) != 0 ||
	    getsockname(fd, (struct sockaddr *)&sin, &len) != 0)
		err(1, "bound");
	*port = ntohs(sin.sin_port);
	return (fd);
}

/* As `w`: a listener and a connection it accepted (one port), and a UDP socket; then waits. */
static pid_t
owner(const struct who *w, int *tcp, int *udp)
{
	struct sockaddr_in sin;
	socklen_t len = sizeof(sin);
	int c, fds[2], l, ports[2];
	pid_t pid;

	if (pipe(fds) != 0)
		err(1, "pipe");
	fflush(stdout);
	if ((pid = fork()) == 0) {
		become(w);
		l = bound(SOCK_STREAM, &ports[0]);
		(void)bound(SOCK_DGRAM, &ports[1]);
		if (listen(l, 1) != 0 || (c = socket(AF_INET, SOCK_STREAM, 0)) < 0 ||
		    getsockname(l, (struct sockaddr *)&sin, &len) != 0 ||
		    connect(c, (struct sockaddr *)&sin, len) != 0 ||
		    accept(l, NULL, NULL) < 0)
			err(1, "connection");
		if (write(fds[1], ports, sizeof(ports)) != sizeof(ports))
			err(1, "write");
		for (;;)
			pause();
	}
	close(fds[1]);
	if (read(fds[0], ports, sizeof(ports)) != sizeof(ports))
		errx(1, "no sockets");
	close(fds[0]);
	*tcp = ports[0];
	*udp = ports[1];
	return (pid);
}

static void
knobs(int uids, int gids, int jails)
{
	if (sysctlbyname("security.bsd.see_other_uids", NULL, NULL, &uids, sizeof(uids)) != 0 ||
	    sysctlbyname("security.bsd.see_other_gids", NULL, NULL, &gids, sizeof(gids)) != 0 ||
	    sysctlbyname("security.bsd.see_jail_proc", NULL, NULL, &jails, sizeof(jails)) != 0)
		err(1, "knobs");
}

static void
expect(const char *what, struct seen s, int tcp, int udp, int raw)
{
	if (s.tcp == tcp && s.udp == udp && s.raw == raw)
		return;
	printf("sockvis: %s: tcp %d udp %d raw %d, not %d %d %d\n", what, s.tcp, s.udp, s.raw,
	    tcp, udp, raw);
	failed = 1;
}

int
main(void)
{
	struct who root = { 0 };
	struct who a = { 2001, 2001, { 2001, 3000 }, 2, 0 };
	struct who b = { 2002, 2002, { 2002 }, 1, 0 };
	struct who friend = { 2003, 2003, { 2003, 3000 }, 2, 0 };
	struct who setuid_a = { 2002, 2001, { 2002 }, 1, 0 };
	struct who jroot = { 0 }, ja = a;
	int jtcp, judp, tcp, udp;
	pid_t in, out;

	if (socket(AF_INET, SOCK_RAW, RAWPROTO) < 0)
		err(1, "raw socket");
	out = owner(&a, &tcp, &udp);
	jroot.jid = jail_setv(JAIL_CREATE, "name", "sockvis", "path", "/", "persist", "true",
	    "ip4", "inherit", NULL);
	if (jroot.jid < 0)
		errx(1, "jail: %s", jail_errmsg);
	ja.jid = jroot.jid;
	in = owner(&ja, &jtcp, &judp);

	knobs(1, 1, 1);
	expect("another user", look(&b, tcp, udp), 2, 1, 1);
	expect("another user, a jail's", look(&b, jtcp, judp), 2, 1, 1);
	expect("in the jail, the host's", look(&jroot, tcp, udp), 0, 0, 0);
	expect("in the jail, its own", look(&jroot, jtcp, judp), 2, 1, 0);

	knobs(0, 1, 1);
	expect("uids: root", look(&root, tcp, udp), 2, 1, 1);
	expect("uids: the owner", look(&a, tcp, udp), 2, 1, 0);
	expect("uids: another user", look(&b, tcp, udp), 0, 0, 0);
	expect("uids: by the real uid", look(&setuid_a, tcp, udp), 0, 0, 0);
	expect("uids: root in the jail", look(&jroot, jtcp, judp), 2, 1, 0);

	knobs(1, 0, 1);
	expect("gids: root", look(&root, tcp, udp), 2, 1, 1);
	expect("gids: no group shared", look(&b, tcp, udp), 0, 0, 0);
	expect("gids: a group shared", look(&friend, tcp, udp), 2, 1, 0);

	knobs(1, 1, 0);
	expect("jails: root", look(&root, jtcp, judp), 2, 1, 1);
	expect("jails: the same uid outside", look(&a, jtcp, judp), 0, 0, 1);
	expect("jails: the same uid inside", look(&ja, jtcp, judp), 2, 1, 0);

	knobs(1, 1, 1);
	kill(in, SIGKILL);
	kill(out, SIGKILL);
	waitpid(in, NULL, 0);
	waitpid(out, NULL, 0);
	jail_remove(jroot.jid);
	printf("sockvis: %s\n", failed ? "FAILED" : "ok");
	return (failed);
}
