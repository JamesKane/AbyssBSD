/* SPDX-License-Identifier: BSD-2-Clause */
#include <dev/evdev/input.h>
#include <sys/ioctl.h>
#include <stdio.h>
#include <fcntl.h>
#include <string.h>
#include <unistd.h>
static int tb(unsigned char *b,int i){return b[i/8]>>(i%8)&1;}
int main(int c,char**v){int fd=open(v[1],O_RDONLY);if(fd<0){perror("open");return 1;}
 char name[80]={0};ioctl(fd,EVIOCGNAME(80),name);printf("name=%s\n",name);
 struct input_id id;ioctl(fd,EVIOCGID,&id);printf("id bus=%x vendor=%x product=%x\n",id.bustype,id.vendor,id.product);
 unsigned char p[8]={0};ioctl(fd,EVIOCGPROP(8),p);printf("props:");for(int i=0;i<8;i++)if(tb(p,i))printf(" %d",i);printf("\n");
 unsigned char ev[8]={0};ioctl(fd,EVIOCGBIT(0,8),ev);printf("ev:");for(int i=0;i<32;i++)if(tb(ev,i))printf(" %d",i);printf("\n");
 unsigned char k[96]={0};ioctl(fd,EVIOCGBIT(EV_KEY,96),k);printf("keys:");int n=0;for(int i=0;i<KEY_MAX&&i<768;i++)if(tb(k,i)){if(i>=0x100||n++<3)printf(" 0x%x",i);}printf(" (%d keys)\n",n);
 unsigned char a[8]={0};ioctl(fd,EVIOCGBIT(EV_ABS,8),a);for(int i=0;i<64;i++)if(tb(a,i)){struct input_absinfo ai;ioctl(fd,EVIOCGABS(i),&ai);printf("abs %d min=%d max=%d fuzz=%d flat=%d res=%d\n",i,ai.minimum,ai.maximum,ai.fuzz,ai.flat,ai.resolution);}
 unsigned char r[4]={0};ioctl(fd,EVIOCGBIT(EV_REL,4),r);printf("rel:");for(int i=0;i<16;i++)if(tb(r,i))printf(" %d",i);printf("\n");return 0;}
