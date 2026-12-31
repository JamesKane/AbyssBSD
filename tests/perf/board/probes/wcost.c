// SPDX-License-Identifier: BSD-2-Clause
/* wcost CPU PEERCPU KIND N GAPUS: the time of one small send on CPU. KIND t: TCP to a
 * reader on PEERCPU that reads everything; u: UDP to a socket nobody reads; n: TCP without
 * TCP_NODELAY to the reader. GAPUS: microseconds of busy wait between sends. */
#include <sys/param.h>
#include <sys/cpuset.h>
#include <sys/socket.h>
#include <sys/wait.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <err.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
static void pin(int cpu){ cpuset_t s; CPU_ZERO(&s); CPU_SET(cpu,&s);
	if (cpuset_setaffinity(CPU_LEVEL_WHICH, CPU_WHICH_PID, -1, sizeof(s), &s)) err(1,"pin"); }
static uint64_t now(void){ struct timespec ts; clock_gettime(CLOCK_MONOTONIC_PRECISE,&ts);
	return (uint64_t)ts.tv_sec*1000000000ULL+ts.tv_nsec; }
static int cmp(const void*a,const void*b){ uint64_t x=*(const uint64_t*)a,y=*(const uint64_t*)b; return (x>y)-(x<y); }
static volatile unsigned sink; static unsigned char pg[33*4096], ln[4096];
int main(int argc, char **argv){ memset(pg,1,sizeof pg); memset(ln,1,sizeof ln);
	if (argc != 6) errx(2, "usage");
	int cpu=atoi(argv[1]), pcpu=atoi(argv[2]), kind=argv[3][0], n=atoi(argv[4]), gap=atoi(argv[5]);
	struct sockaddr_in a; memset(&a,0,sizeof a); a.sin_len=sizeof a; a.sin_family=AF_INET;
	a.sin_port=htons(5313); a.sin_addr.s_addr=htonl(INADDR_LOOPBACK);
	int one=1, l=socket(AF_INET, kind=='u'?SOCK_DGRAM:SOCK_STREAM, 0);
	setsockopt(l,SOL_SOCKET,SO_REUSEADDR,&one,sizeof one);
	if (bind(l,(struct sockaddr*)&a,sizeof a)) err(1,"bind");
	if (kind!='u' && listen(l,8)) err(1,"listen");
	int pp[2]; if (pipe(pp)) err(1,"pipe");
	pid_t pid=fork();
	if (pid==0){ pin(pcpu); char b[4096];
		if (kind=='u') for(;;) pause();
		if (kind=='p') { while (read(pp[0],b,1)==1) ; _exit(0); }
		int s=accept(l,NULL,NULL); while (read(s,b,sizeof b)>0); _exit(0); }
	pin(cpu);
	int s=socket(AF_INET, kind=='u'?SOCK_DGRAM:SOCK_STREAM, 0);
	if (kind=='p') s=pp[1]; else
	if (connect(s,(struct sockaddr*)&a,sizeof a)) err(1,"connect");
	if (kind=='t') setsockopt(s,IPPROTO_TCP,TCP_NODELAY,&one,sizeof one);
	uint64_t *t=calloc(n,sizeof *t), *u=calloc(n,sizeof *u), *v=calloc(n,sizeof *v); char c=0;
	for (int i=-200;i<n;i++){
		uint64_t t0=now();
		if (write(s,&c,1)!=1 && kind!='u') err(1,"write");
		uint64_t t1=now();
		unsigned sum=0;
		for (int k=0;k<32;k++) sum+=pg[k*4096];
		uint64_t t2=now();
		for (int k=0;k<32;k++) sum+=ln[k*64];
		uint64_t t3=now(); sink+=sum;
		if (i>=0) { t[i]=t1-t0; u[i]=t2-t1; v[i]=t3-t2; }
		while (now()-t1 < (uint64_t)gap*1000) ;
	}
	kill(pid,SIGTERM); waitpid(pid,NULL,0);
	qsort(t,n,sizeof *t,cmp);
	printf("wcost cpu=%d peer=%d kind=%c gap=%d: p10 %ju p50 %ju p90 %ju ns\n",cpu,pcpu,kind,gap,
	    (uintmax_t)t[n/10],(uintmax_t)t[n/2],(uintmax_t)t[n*9/10]);
	qsort(u,n,sizeof *u,cmp); qsort(v,n,sizeof *v,cmp);
	printf("   32 pages touched after: p50 %ju p90 %ju; 32 lines of one page: p50 %ju p90 %ju ns\n",(uintmax_t)u[n/2],(uintmax_t)u[n*9/10],(uintmax_t)v[n/2],(uintmax_t)v[n*9/10]);
	return 0; }
