/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
#define SEC 1
#define MILLISEC 1000
#define MICROSEC 1000000
#define NANOSEC 1000000000
#define NSEC2SEC(n) ((n) / (NANOSEC / SEC))
#define SEC2NSEC(m) ((hrtime_t)(m) * (NANOSEC / SEC))
#define NSEC2MSEC(n) ((n) / (NANOSEC / MILLISEC))
#define MSEC2NSEC(m) ((hrtime_t)(m) * (NANOSEC / MILLISEC))
#define NSEC2USEC(n) ((n) / (NANOSEC / MICROSEC))
#define USEC2NSEC(m) ((hrtime_t)(m) * (NANOSEC / MICROSEC))
#define MSEC_TO_TICK(ms) (((ms) * zfs_hz) / 1000)
#define USEC_TO_TICK(us) (((us) * zfs_hz) / 1000000)
#define NSEC_TO_TICK(ns) ((ns) / (NANOSEC / zfs_hz))
#define SEC_TO_TICK(s) ((s) * zfs_hz)
extern int zfs_hz;
hrtime_t gethrtime(void);
time_t gethrestime_sec(void);
void gethrestime(timestruc_t *);
void gethrestime_lasttick(timestruc_t *);
clock_t zfs_lbolt(void);
#define ddi_get_lbolt() zfs_lbolt()
#define ddi_get_lbolt64() ((int64_t)zfs_lbolt())
#define TIMESPEC_OVERFLOW(ts) 0
#define getnanotime(ts) gethrestime(ts)
#define getnanouptime(ts) spl_getnanouptime(ts)
void spl_getnanouptime(timestruc_t *);
void delay(clock_t);
