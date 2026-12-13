/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
int random_get_bytes(uint8_t *, size_t);
int random_get_pseudo_bytes(uint8_t *, size_t);
uint32_t random_in_range(uint32_t);
uint64_t random_get_pseudo_u64_unused(void);
