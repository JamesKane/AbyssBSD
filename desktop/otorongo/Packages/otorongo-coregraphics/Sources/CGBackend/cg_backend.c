/*
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * See cg_backend.h. Three box blurs approximate a Gaussian (the classic
 * result: box widths chosen so the summed variance matches sigma^2).
 */
#include <math.h>
#include <stdlib.h>
#include <string.h>
#include "cg_backend.h"

/* Box sizes for n passes approximating a Gaussian of `sigma`. */
static void box_sizes(double sigma, int n, int *sizes) {
    double ideal = sqrt((12.0 * sigma * sigma / n) + 1.0);
    int wl = (int)floor(ideal);
    if (wl % 2 == 0) wl--;
    int wu = wl + 2;
    double mideal = (12.0 * sigma * sigma - n * wl * wl - 4.0 * n * wl - 3.0 * n) / (-4.0 * wl - 4.0);
    int m = (int)lround(mideal);
    for (int i = 0; i < n; i++) sizes[i] = i < m ? wl : wu;
}

/* One box pass of radius r over `src` into `dst`, each `len` long. Edges
 * extend with zero (shadows fade out). */
static void box_line(const uint8_t *src, uint8_t *dst, int len, int r) {
    int acc = 0;
    int w = 2 * r + 1;
    for (int i = -r; i <= r; i++) if (i >= 0 && i < len) acc += src[i];
    for (int i = 0; i < len; i++) {
        dst[i] = (uint8_t)((acc + w / 2) / w);
        int out = i - r, in = i + r + 1;
        if (out >= 0) acc -= src[out];
        if (in < len) acc += src[in];
    }
}

int cgb_blur_extent(double sigma) {
    if (sigma <= 0) return 0;
    int sizes[3], r = 0;
    box_sizes(sigma, 3, sizes);
    for (int i = 0; i < 3; i++) if (sizes[i] > 1) r += (sizes[i] - 1) / 2;
    return r;
}

int cgb_alpha_bounds(const uint8_t *a8, int stride, int width, int height,
                     int *x0, int *y0, int *x1, int *y1) {
    int minx = width, miny = height, maxx = -1, maxy = -1;
    for (int y = 0; y < height; y++) {
        const uint8_t *row = a8 + (size_t)y * stride;
        int first = -1, last = -1;
        for (int x = 0; x < width; x++) if (row[x]) { if (first < 0) first = x; last = x; }
        if (first < 0) continue;
        if (first < minx) minx = first;
        if (last > maxx) maxx = last;
        if (y < miny) miny = y;
        maxy = y;
    }
    if (maxx < 0) return 0;
    *x0 = minx; *y0 = miny; *x1 = maxx + 1; *y1 = maxy + 1;
    return 1;
}

int cgb_blur_a8(uint8_t *data, int width, int height, int stride, double sigma) {
    if (sigma <= 0 || width <= 0 || height <= 0) return 0;
    int sizes[3];
    box_sizes(sigma, 3, sizes);
    int maxlen = width > height ? width : height;
    uint8_t *line = malloc((size_t)maxlen);
    uint8_t *out = malloc((size_t)maxlen);
    if (!line || !out) { free(line); free(out); return -1; }
    for (int pass = 0; pass < 3; pass++) {
        int r = (sizes[pass] - 1) / 2;
        if (r <= 0) continue;
        for (int y = 0; y < height; y++) {           /* rows */
            uint8_t *row = data + (size_t)y * stride;
            memcpy(line, row, (size_t)width);
            box_line(line, out, width, r);
            memcpy(row, out, (size_t)width);
        }
        for (int x = 0; x < width; x++) {            /* columns */
            for (int y = 0; y < height; y++) line[y] = data[(size_t)y * stride + x];
            box_line(line, out, height, r);
            for (int y = 0; y < height; y++) data[(size_t)y * stride + x] = out[y];
        }
    }
    free(line);
    free(out);
    return 0;
}

void cgb_extract_alpha(const uint8_t *argb, int argb_stride, uint8_t *a8, int a8_stride,
                       int width, int height) {
    for (int y = 0; y < height; y++) {
        const uint32_t *s = (const uint32_t *)(argb + (size_t)y * argb_stride);
        uint8_t *d = a8 + (size_t)y * a8_stride;
        for (int x = 0; x < width; x++) d[x] = (uint8_t)(s[x] >> 24);
    }
}
