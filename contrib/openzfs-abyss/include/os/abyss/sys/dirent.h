/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
/* FreeBSD's sys/dirent.h types of a directory entry. */
#define DT_UNKNOWN 0
#define DT_FIFO 1
#define DT_CHR 2
#define DT_DIR 4
#define DT_BLK 6
#define DT_REG 8
#define DT_LNK 10
#define DT_SOCK 12
#define DT_WHT 14
