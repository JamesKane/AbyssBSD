/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/time.h>
#define ddi_time_after(a, b) ((long)((b) - (a)) < 0)
#define ddi_time_before(a, b) ddi_time_after(b, a)
#define ddi_time_after_eq(a, b) ((long)((a) - (b)) >= 0)
#define ddi_time_before_eq(a, b) ddi_time_after_eq(b, a)
#define ddi_time_after64 ddi_time_after
#define usleep_range(a, b) spl_usleep_range((a), (b))
void spl_usleep_range(unsigned long, unsigned long);
