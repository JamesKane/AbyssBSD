/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#define htonl(x) __builtin_bswap32(x)
#define ntohl(x) __builtin_bswap32(x)
