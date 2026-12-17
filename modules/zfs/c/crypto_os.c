/* SPDX-License-Identifier: BSD-2-Clause */
/*
 * The cipher layer under OpenZFS's encryption (zio_crypt.c, hkdf.c): FreeBSD's freebsd_crypto.h
 * contract, which FreeBSD's crypto_os.c implements over its opencrypto framework. Here the
 * ciphers are modules/zfs/src/os/crypto.rs's; this file reads the C structures (the session
 * information, the vectors of a data buffer) and hands over plain pointers.
 *
 * Behavior reference: sys/contrib/openzfs/module/os/freebsd/zfs/crypto_os.c.
 */
#include <sys/zfs_context.h>
#include <sys/zio_crypt.h>
#include <sys/uio.h>

/* Rust's, in os/crypto.rs. */
void *abyss_aead_new(int ccm, const uint8_t *key, size_t keylen);
void abyss_aead_free(void *cipher);
int abyss_aead_run(void *cipher, int encrypt, const uint8_t *iv, struct iovec *iov, int iovcnt,
    size_t aad_len, size_t data_len);
void abyss_hmac_init(struct hmac_ctx *ctx, const uint8_t *key, size_t keylen);
void abyss_hmac_update(struct hmac_ctx *ctx, const uint8_t *data, size_t len);
void abyss_hmac_final(struct hmac_ctx *ctx, uint8_t *out, size_t outlen);

_Static_assert(sizeof(struct iovec) == 2 * sizeof(void *), "iovec is a base and a length");

void
crypto_mac_init(struct hmac_ctx *ctx, const crypto_key_t *c_key)
{
	abyss_hmac_init(ctx, c_key->ck_data, CRYPTO_BITS2BYTES(c_key->ck_length));
}

void
crypto_mac_update(struct hmac_ctx *ctx, const void *data, size_t datasize)
{
	abyss_hmac_update(ctx, data, datasize);
}

void
crypto_mac_final(struct hmac_ctx *ctx, void *md, size_t mdsize)
{
	abyss_hmac_final(ctx, md, mdsize);
}

void
crypto_mac(const crypto_key_t *key, const void *in_data, size_t in_data_size, void *out_data,
    size_t out_data_size)
{
	struct hmac_ctx ctx;

	crypto_mac_init(&ctx, key);
	crypto_mac_update(&ctx, in_data, in_data_size);
	crypto_mac_final(&ctx, out_data, out_data_size);
}

int
freebsd_crypt_newsession(freebsd_crypt_session_t *sessp, const struct zio_crypt_info *c_info,
    crypto_key_t *key)
{
	int ccm;

	if (c_info->ci_crypt_type == ZC_TYPE_CCM)
		ccm = 1;
	else if (c_info->ci_crypt_type == ZC_TYPE_GCM)
		ccm = 0;
	else
		return (EOPNOTSUPP);
	sessp->fs_cipher = abyss_aead_new(ccm, key->ck_data, CRYPTO_BITS2BYTES(key->ck_length));
	return (sessp->fs_cipher == NULL ? EINVAL : 0);
}

void
freebsd_crypt_freesession(freebsd_crypt_session_t *sessp)
{
	if (sessp->fs_cipher != NULL)
		abyss_aead_free(sessp->fs_cipher);
	sessp->fs_cipher = NULL;
}

/*
 * The vectors, joined, are the associated data (auth_len bytes), the data (datalen) and the tag
 * (ZIO_DATA_MAC_LEN): encrypting leaves the ciphertext and the tag there, decrypting checks the
 * tag and leaves the plaintext.
 */
int
freebsd_crypt_uio(boolean_t encrypt, freebsd_crypt_session_t *input_sessionp,
    const struct zio_crypt_info *c_info, zfs_uio_t *data_uio, crypto_key_t *key, uint8_t *ivbuf,
    size_t datalen, size_t auth_len)
{
	freebsd_crypt_session_t temporary = { 0 };
	freebsd_crypt_session_t *session = input_sessionp;
	struct uio *uio = GET_UIO_STRUCT(data_uio);
	size_t total = 0;
	int error;

	for (int i = 0; i < uio->uio_iovcnt; i++)
		total += uio->uio_iov[i].iov_len;
	zfs_uio_resid(data_uio) = total;
	if (session == NULL) {
		error = freebsd_crypt_newsession(&temporary, c_info, key);
		if (error != 0)
			return (error);
		session = &temporary;
	}
	error = abyss_aead_run(session->fs_cipher, encrypt, ivbuf, uio->uio_iov, uio->uio_iovcnt,
	    auth_len, datalen);
	if (session == &temporary)
		freebsd_crypt_freesession(&temporary);
	return (error);
}
