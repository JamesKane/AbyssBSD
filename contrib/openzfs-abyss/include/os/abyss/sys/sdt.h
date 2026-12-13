/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#define DTRACE_PROBE(a) do { } while (0)
#define DTRACE_PROBE1(a, t1, v1) do { (void)sizeof (v1); } while (0)
#define DTRACE_PROBE2(a, t1, v1, t2, v2) do { (void)sizeof (v1); (void)sizeof (v2); } while (0)
#define DTRACE_PROBE3(a, t1, v1, t2, v2, t3, v3) do { (void)sizeof (v1); (void)sizeof (v2); (void)sizeof (v3); } while (0)
#define DTRACE_PROBE4(a, t1, v1, t2, v2, t3, v3, t4, v4) do { (void)sizeof (v1); (void)sizeof (v2); (void)sizeof (v3); (void)sizeof (v4); } while (0)
#define SET_ERROR(e) (e)
