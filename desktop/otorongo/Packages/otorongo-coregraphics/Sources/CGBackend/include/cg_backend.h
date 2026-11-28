/*
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * CGBackend: pixel helpers for CoreGraphics' cairo backend.
 */
#ifndef CG_BACKEND_H
#define CG_BACKEND_H

#include <stdint.h>

/* Blur an 8-bit alpha plane in place with three box passes in each direction,
 * which approximates a Gaussian of standard deviation `sigma` (pixels).
 * `stride` is the row length in bytes. sigma <= 0 does nothing. Returns 0, or
 * -1 if memory for a scratch row could not be had. */
int cgb_blur_a8(uint8_t *data, int width, int height, int stride, double sigma);

/* Copy the alpha channel of a premultiplied ARGB32 (native-endian) plane into
 * an A8 plane of the same size. */
void cgb_extract_alpha(const uint8_t *argb, int argb_stride, uint8_t *a8, int a8_stride,
                       int width, int height);

#endif
