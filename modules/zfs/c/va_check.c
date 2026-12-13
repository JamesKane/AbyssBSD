/* SPDX-License-Identifier: BSD-2-Clause */
/*
 * That a C va_list is what the Rust side takes, and that Rust's variadic functions read what C
 * passes: more arguments than either architecture passes in registers, of two widths.
 */
#include <sys/types.h>
#include <stdarg.h>

long zfs_abyss_va_list_sum(int pairs, va_list ap);
long zfs_abyss_va_sum(int pairs, ...);
int zfs_abyss_va_check(void);

static long
relay(int pairs, ...)
{
	va_list ap;
	long sum;

	va_start(ap, pairs);
	sum = zfs_abyss_va_list_sum(pairs, ap);
	va_end(ap);
	return (sum);
}

#define	PAIRS	1, 2L, 3, 4L, 5, 6L, 7, 8L, 9, 10L, 11, 12L

int
zfs_abyss_va_check(void)
{
	return (relay(6, PAIRS) == 78 && zfs_abyss_va_sum(6, PAIRS) == 78 ? 0 : 1);
}
