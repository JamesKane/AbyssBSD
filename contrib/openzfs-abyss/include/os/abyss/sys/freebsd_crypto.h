/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
/* What the portable encryption code asks of the platform's cipher layer. */
#include <sys/errno.h>
#include <sys/mutex.h>
#include <sys/rwlock.h>
#include <crypto/sha2/sha256.h>
#include <crypto/sha2/sha512.h>
typedef void *crypto_mac_t;
typedef void *crypto_ctx_template_t;
typedef struct crypto_key { int ck_format; void *ck_data; size_t ck_length; } crypto_key_t;
#define CRYPTO_KEY_RAW 1
#define CRYPTO_BITS2BYTES(n) ((n) == 0 ? 0 : (((n) - 1) >> 3) + 1)
#define CRYPTO_BYTES2BITS(n) ((n) << 3)
typedef enum zfs_crypto_alg { ZC_TYPE_NONE_UNUSED } zfs_crypto_alg_unused_t;
typedef struct freebsd_crypt_session { uint64_t fs_opaque[8]; } freebsd_crypt_session_t;
void crypto_mac(const void *, const void *, size_t, void *, size_t);
void crypto_mac_init(void *, const void *);
void crypto_mac_update(void *, const void *, size_t);
void crypto_mac_final(void *, void *, size_t);
int freebsd_crypt_newsession(freebsd_crypt_session_t *, const struct zio_crypt_info *, const void *, size_t);
void freebsd_crypt_freesession(freebsd_crypt_session_t *);
int freebsd_crypt_uio(boolean_t, freebsd_crypt_session_t *, const struct zio_crypt_info *, zfs_uio_t *, const void *, size_t, uint8_t *, size_t, size_t);
