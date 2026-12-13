/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
#include <sys/byteorder.h>
#define MAXUID_UNUSED 0
#define _MODULE_STRING_UNUSED
struct opensolaris_utsname { const char *sysname, *nodename, *release; char version[32]; const char *machine; };
