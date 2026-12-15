/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
/* FreeBSD's sys/filio.h: _IOWR('f', 97, off_t) and _IOWR('f', 98, off_t). */
#define FIOSEEKDATA 0xc0086661UL
#define FIOSEEKHOLE 0xc0086662UL
