/*
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * CGJPEG: a JPEG decoder over libjpeg-turbo (IJG/BSD-3 and zlib licences;
 * LICENSES.md). The library reports errors by longjmp, which Swift cannot
 * survive, so the whole read happens here.
 */
#ifndef CG_JPEG_H
#define CG_JPEG_H

#include <stddef.h>
#include <stdint.h>

/* Decode a JPEG (baseline or progressive; grey or YCbCr) to straight RGBA,
 * four bytes a pixel, rows top to bottom. Refuses images of more than
 * `max_pixels` pixels and CMYK ones. Returns 0 and a malloc'd buffer the
 * caller frees with cgjpeg_free, or -1 with *out untouched. */
int cgjpeg_decode(const uint8_t *data, size_t len, uint32_t max_pixels,
                  uint8_t **out, int *width, int *height);
void cgjpeg_free(uint8_t *p);

#endif
