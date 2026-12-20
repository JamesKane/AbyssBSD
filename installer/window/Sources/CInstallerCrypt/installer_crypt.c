/* SPDX-License-Identifier: BSD-2-Clause */
#include "installer_crypt.h"

#include <string.h>
#if defined(__linux__)
#include <crypt.h>
#else
#include <unistd.h>
#endif

int
installer_crypt(const char *key, const char *salt, char *out, size_t size)
{
	const char *h = crypt(key, salt);
	size_t n;

	/* glibc and libxcrypt answer a failure with "*0" or "*1", FreeBSD with NULL. */
	if (h == NULL || h[0] == '*')
		return (-1);
	n = strlen(h);
	if (n + 1 > size)
		return (-1);
	memcpy(out, h, n + 1);
	return (0);
}
