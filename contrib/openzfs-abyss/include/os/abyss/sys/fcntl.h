/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#define O_RDONLY 0x0000
#define O_WRONLY 0x0001
#define O_RDWR 0x0002
#define O_ACCMODE 0x0003
#define FREAD 0x0001
#define FWRITE 0x0002
#define O_APPEND 0x0008
#define O_SYNC 0x0080
#define O_CREAT 0x0200
#define O_TRUNC 0x0400
#define O_EXCL 0x0800
#define O_NOCTTY 0x8000
#define O_DIRECT 0x00010000
#define O_DSYNC 0x01000000
#define O_RSYNC O_SYNC
#define O_LARGEFILE 0
#define F_FREESP 11
#define SEEK_SET 0
#define SEEK_CUR 1
#define SEEK_END 2
#define SEEK_DATA 3
#define SEEK_HOLE 4
