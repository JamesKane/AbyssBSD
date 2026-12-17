/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
/*
 * What the portable encryption code (zio_crypt.c, hkdf.c) asks of the platform's cipher layer,
 * as FreeBSD's freebsd_crypto.h declares it. The functions are modules/zfs/c/crypto_os.c's, over
 * modules/zfs/src/os/crypto.rs.
 */
#include <sys/types.h>
#include <sys/errno.h>
#include <sys/mutex.h>
#include <sys/rwlock.h>
#include <sys/sha2.h>

#define SUN_CKM_AES_CCM "CKM_AES_CCM"
#define SUN_CKM_AES_GCM "CKM_AES_GCM"
#define SUN_CKM_SHA512_HMAC "CKM_SHA512_HMAC"

#define CRYPTO_BITS2BYTES(n) ((n) == 0 ? 0 : (((n) - 1) >> 3) + 1)
#define CRYPTO_BYTES2BITS(n) ((n) << 3)

struct zio_crypt_info;

/* The session is the keyed cipher, which the Rust side owns. */
typedef struct freebsd_crypt_session {
	void *fs_cipher;
} freebsd_crypt_session_t;

/* Unused types, to keep the portable code as it is. */
typedef void *crypto_mechanism_t;
typedef void *crypto_ctx_template_t;

/* A raw key: the bytes and their length in bits. */
typedef struct crypto_key {
	void *ck_data;
	size_t ck_length;
} crypto_key_t;

/* The state of a SHA-512 MAC in progress: the Rust side's (its size is asserted there). */
typedef struct hmac_ctx {
	uint64_t hc_state[64] __attribute__((__aligned__(16)));
} *crypto_context_t;

void crypto_mac(const crypto_key_t *key, const void *in_data, size_t in_data_size,
    void *out_data, size_t out_data_size);
void crypto_mac_init(struct hmac_ctx *ctx, const crypto_key_t *key);
void crypto_mac_update(struct hmac_ctx *ctx, const void *data, size_t data_size);
void crypto_mac_final(struct hmac_ctx *ctx, void *out_data, size_t out_data_size);

int freebsd_crypt_newsession(freebsd_crypt_session_t *sessp, const struct zio_crypt_info *,
    crypto_key_t *);
void freebsd_crypt_freesession(freebsd_crypt_session_t *sessp);

struct zfs_uio;
int freebsd_crypt_uio(boolean_t, freebsd_crypt_session_t *, const struct zio_crypt_info *,
    struct zfs_uio *, crypto_key_t *, uint8_t *, size_t, size_t);
