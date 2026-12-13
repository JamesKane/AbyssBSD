/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
#define Z_OK 0
int z_uncompress(void *, size_t *, const void *, size_t);
int z_compress_level(void *, size_t *, const void *, size_t, int);
