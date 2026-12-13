/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
typedef uint32_t caddr32_t;
typedef struct timeval32 { int32_t tv_sec, tv_usec; } timeval32_t;
typedef struct timestruc32 { int32_t tv_sec, tv_nsec; } timestruc32_t, timespec32_t;
