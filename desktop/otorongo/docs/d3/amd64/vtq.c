/* SPDX-License-Identifier: BSD-2-Clause */
#include <sys/consio.h>
#include <sys/ioctl.h>
#include <stdio.h>
#include <fcntl.h>
int main(int c,char**v){int fd=open(v[1],O_RDWR);if(fd<0){perror("open");return 1;}int a=-1;ioctl(fd,VT_GETACTIVE,&a);printf("active vt=%d\n",a);
 struct vt_mode m; if(ioctl(fd,VT_GETMODE,&m)==0)printf("mode=%d relsig=%d acqsig=%d\n",m.mode,m.relsig,m.acqsig);return 0;}
