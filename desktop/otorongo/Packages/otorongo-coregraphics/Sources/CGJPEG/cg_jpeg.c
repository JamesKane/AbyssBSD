/* SPDX-License-Identifier: BSD-2-Clause */
#include "cg_jpeg.h"

#include <setjmp.h>
#include <stdio.h>
#include <stdlib.h>
#include <jpeglib.h>

struct cgjpeg_err {
    struct jpeg_error_mgr pub;
    jmp_buf jump;
};

static void cgjpeg_fail(j_common_ptr c) {
    longjmp(((struct cgjpeg_err *)c->err)->jump, 1);
}

static void cgjpeg_quiet(j_common_ptr c, int level) { (void)c; (void)level; }

int cgjpeg_decode(const uint8_t *data, size_t len, uint32_t max_pixels,
                  uint8_t **out, int *width, int *height) {
    struct jpeg_decompress_struct c;
    struct cgjpeg_err err;
    uint8_t *pixels = NULL;
    c.err = jpeg_std_error(&err.pub);
    err.pub.error_exit = cgjpeg_fail;
    err.pub.emit_message = cgjpeg_quiet;
    if (setjmp(err.jump)) {
        jpeg_destroy_decompress(&c);
        free(pixels);
        return -1;
    }
    jpeg_create_decompress(&c);
    jpeg_mem_src(&c, data, (unsigned long)len);
    jpeg_read_header(&c, TRUE);
    if (c.num_components == 4 || c.image_width == 0 || c.image_height == 0 ||
        (uint64_t)c.image_width * c.image_height > max_pixels) {
        jpeg_destroy_decompress(&c);
        return -1;
    }
    c.out_color_space = JCS_EXT_RGBA;
    jpeg_start_decompress(&c);
    size_t stride = (size_t)c.output_width * 4;
    pixels = malloc(stride * c.output_height);
    if (!pixels) { jpeg_destroy_decompress(&c); return -1; }
    while (c.output_scanline < c.output_height) {
        JSAMPROW row = pixels + (size_t)c.output_scanline * stride;
        jpeg_read_scanlines(&c, &row, 1);
    }
    jpeg_finish_decompress(&c);
    *width = (int)c.output_width;
    *height = (int)c.output_height;
    jpeg_destroy_decompress(&c);
    *out = pixels;
    return 0;
}

void cgjpeg_free(uint8_t *p) { free(p); }
