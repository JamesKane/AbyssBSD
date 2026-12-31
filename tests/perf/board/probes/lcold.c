// SPDX-License-Identifier: BSD-2-Clause
/* lcold CPU KIND N: how much of the instruction cache a system call leaves. After each call of KIND
 * (u: UDP loopback send, n: TCP send that transmits nothing, p: pipe write to a blocked reader on CPU 0,
 * g: getpid, 0: nothing), runs 256 tiny functions, each on a cache line of its own (16 KiB), and times that. */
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
#define	F(i)	__attribute__((noinline, aligned(64))) static unsigned f##i(unsigned x) { return (x * 3 + 0x##i); }
#define	F16(h)	F(h##0) F(h##1) F(h##2) F(h##3) F(h##4) F(h##5) F(h##6) F(h##7) \
		F(h##8) F(h##9) F(h##a) F(h##b) F(h##c) F(h##d) F(h##e) F(h##f)
F16(0) F16(1) F16(2) F16(3) F16(4) F16(5) F16(6) F16(7)
F16(8) F16(9) F16(a) F16(b) F16(c) F16(d) F16(e) F16(f)
#define	P(i)	f##i,
#define	P16(h)	P(h##0) P(h##1) P(h##2) P(h##3) P(h##4) P(h##5) P(h##6) P(h##7) \
		P(h##8) P(h##9) P(h##a) P(h##b) P(h##c) P(h##d) P(h##e) P(h##f)
static unsigned (*const tab[256])(unsigned) = {
	P16(0) P16(1) P16(2) P16(3) P16(4) P16(5) P16(6) P16(7)
	P16(8) P16(9) P16(a) P16(b) P16(c) P16(d) P16(e) P16(f)
};

static void pin(int cpu){ cpuset_t s; CPU_ZERO(&s); CPU_SET(cpu,&s);
	if (cpuset_setaffinity(CPU_LEVEL_WHICH, CPU_WHICH_PID, -1, sizeof(s), &s)) err(1,"pin"); }
static uint64_t now(void){ struct timespec ts; clock_gettime(CLOCK_MONOTONIC_PRECISE,&ts);
	return (uint64_t)ts.tv_sec*1000000000ULL+ts.tv_nsec; }
static int cmp(const void*a,const void*b){ uint64_t x=*(const uint64_t*)a,y=*(const uint64_t*)b; return (x>y)-(x<y); }
static volatile unsigned sink;
int main(int argc, char **argv){
	if (argc != 4) errx(2, "usage");
	int cpu=atoi(argv[1]), kind=argv[2][0], n=atoi(argv[3]);
	struct sockaddr_in a; memset(&a,0,sizeof a); a.sin_len=sizeof a; a.sin_family=AF_INET;
	a.sin_port=htons(5314); a.sin_addr.s_addr=htonl(INADDR_LOOPBACK);
	int one=1, l=socket(AF_INET, kind=='u'?SOCK_DGRAM:SOCK_STREAM, 0), pp[2], s=-1;
	setsockopt(l,SOL_SOCKET,SO_REUSEADDR,&one,sizeof one);
	if (bind(l,(struct sockaddr*)&a,sizeof a)) err(1,"bind");
	if (kind!='u' && listen(l,8)) err(1,"listen");
	if (pipe(pp)) err(1,"pipe");
	pid_t pid=fork();
	if (pid==0){ pin(0); char b[4096];
		if (kind=='p') { while (read(pp[0],b,1)==1) ; _exit(0); }
		if (kind=='n') { int c=accept(l,NULL,NULL); while (read(c,b,sizeof b)>0) ; _exit(0); }
		for(;;) pause(); }
	pin(cpu);
	if (kind=='u'||kind=='n'){ s=socket(AF_INET, kind=='u'?SOCK_DGRAM:SOCK_STREAM, 0);
		if (connect(s,(struct sockaddr*)&a,sizeof a)) err(1,"connect"); }
	if (kind=='p') s=pp[1];
	uint64_t *t=calloc(n,sizeof *t), *w=calloc(n,sizeof *w); char c=0;
	for (int i=-200;i<n;i++){
		uint64_t t0=now();
		if (kind=='g') (void)getppid(); else if (kind!='0') (void)write(s,&c,1);
		uint64_t t1=now(); unsigned x=i;
		for (int k=0;k<256;k++) x=tab[k](x);
		uint64_t t2=now(); sink+=x;
		if (i>=0){ w[i]=t1-t0; t[i]=t2-t1; }
	}
	kill(pid,SIGTERM); waitpid(pid,NULL,0);
	qsort(t,n,sizeof *t,cmp); qsort(w,n,sizeof *w,cmp);
	printf("lcold cpu=%d kind=%c: call p50 %ju ns; 256 functions after it p10 %ju p50 %ju p90 %ju ns\n",cpu,kind,
	    (uintmax_t)w[n/2],(uintmax_t)t[n/10],(uintmax_t)t[n/2],(uintmax_t)t[n*9/10]);
	return 0; }
