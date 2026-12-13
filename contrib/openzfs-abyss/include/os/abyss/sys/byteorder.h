/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
#include <sys/isa_defs.h>
#define BSWAP_8(x) ((x) & 0xff)
#define BSWAP_16(x) __builtin_bswap16(x)
#define BSWAP_32(x) __builtin_bswap32(x)
#define BSWAP_64(x) __builtin_bswap64(x)
#define bswap16(x) __builtin_bswap16(x)
#define bswap32(x) __builtin_bswap32(x)
#define bswap64(x) __builtin_bswap64(x)
#define BE_16(x) BSWAP_16(x)
#define BE_32(x) BSWAP_32(x)
#define BE_64(x) BSWAP_64(x)
#define LE_16(x) (x)
#define LE_32(x) (x)
#define LE_64(x) (x)
#define be16toh(x) BSWAP_16(x)
#define be32toh(x) BSWAP_32(x)
#define be64toh(x) BSWAP_64(x)
#define htobe16(x) BSWAP_16(x)
#define htobe32(x) BSWAP_32(x)
#define htobe64(x) BSWAP_64(x)
#define le16toh(x) (x)
#define le32toh(x) (x)
#define le64toh(x) (x)
#define htole16(x) (x)
#define htole32(x) (x)
#define htole64(x) (x)
#define ntohs(x) BSWAP_16(x)
#define ntohl(x) BSWAP_32(x)
#define htons(x) BSWAP_16(x)
#define htonl(x) BSWAP_32(x)
#define ntohll(x) BSWAP_64(x)
#define htonll(x) BSWAP_64(x)
#define _BYTE_ORDER 1234
#define _LITTLE_ENDIAN 1234
#define _BIG_ENDIAN 4321
#define BYTE_ORDER _BYTE_ORDER
#define LITTLE_ENDIAN _LITTLE_ENDIAN
#define BIG_ENDIAN _BIG_ENDIAN
#define BE_IN8(xa) (*((uint8_t *)(xa)))
#define BE_IN16(xa) (((uint16_t)BE_IN8(xa) << 8) | BE_IN8((uint8_t *)(xa) + 1))
#define BE_IN32(xa) (((uint32_t)BE_IN16(xa) << 16) | BE_IN16((uint8_t *)(xa) + 2))
#define BE_IN64(xa) (((uint64_t)BE_IN32(xa) << 32) | BE_IN32((uint8_t *)(xa) + 4))
