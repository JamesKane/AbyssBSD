/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef INSTALLER_CRYPT_H
#define INSTALLER_CRYPT_H

#include <stddef.h>

/* crypt(3) of `key` with `salt` ("$6$<salt>" for SHA-512) into `out`, which
 * holds `size` bytes. 0, or -1 when crypt fails or the result does not fit. */
int installer_crypt(const char *key, const char *salt, char *out, size_t size);

#endif
