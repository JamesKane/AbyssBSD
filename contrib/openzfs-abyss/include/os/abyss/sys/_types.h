/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
/* What FreeBSD headers imported here take from their <sys/_types.h>. */
#include <sys/types.h>
#include <stdarg.h>
typedef __builtin_va_list __va_list;
#ifndef __printflike
#define __printflike(fmt, args) __attribute__((__format__(__printf__, fmt, args)))
#endif
