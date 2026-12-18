/*
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * COtoText: fonts, shaping and glyph drawing, over fontconfig, FreeType,
 * HarfBuzz and cairo-ft. Only opaque handles cross into Swift; no
 * third-party header does.
 *
 * Based on ADE's ctext (AbyssBSD e329b0c2^), relicensed BSD-2-Clause by the
 * owner, and reshaped from a global face chain into font objects.
 *
 * Each font holds **two FT_Faces** of the same file: one HarfBuzz shapes with
 * (its size is set per call), one cairo rasterizes from (cairo sets its own
 * sizes). Sharing one face let a shape call change the size cairo was
 * drawing at (ADE HANDOFF §2.6).
 */
#ifndef OTO_TEXT_H
#define OTO_TEXT_H

#include <stddef.h>
#include <stdint.h>

typedef struct oto_font oto_font;

/* Let fontconfig see the fonts in `dir` (the theme's, the tests'). 1, or 0. */
int oto_text_add_font_dir(const char *dir);

/* Ask fontconfig for `family` at fontconfig `weight` (FC_WEIGHT_*: 80
 * regular, 200 bold) and `slant` (0 roman, 100 italic). Writes the matched
 * file into `path` and its face index into `*index`, and sets `*exact` to 1
 * when the match's family is the one asked for (not a substitute). 1 on a
 * match, 0 otherwise. */
int oto_text_match(const char *family, int weight, int slant, char *path, size_t pathlen,
                   int *index, int *exact);

/* Open face `index` of the font file at `path`. NULL on failure. */
oto_font *oto_font_open(const char *path, int index);
void oto_font_close(oto_font *f);

/* The family and style names, NUL-terminated into `buf`. */
void oto_font_family(const oto_font *f, char *buf, size_t len);
void oto_font_style(const oto_font *f, char *buf, size_t len);

/* Whether the font has a glyph for Unicode code point `cp`. */
int oto_font_has_glyph(const oto_font *f, uint32_t cp);

typedef struct {
    double units_per_em;
    double ascent;      /* above the baseline, positive */
    double descent;     /* below the baseline, positive */
    double leading;     /* line gap */
    double x_height;    /* 0 when the font does not say */
    double cap_height;  /* 0 when the font does not say */
} oto_font_metrics;

/* Metrics at `size` (pixels per em; points at 1×). Unhinted, unrounded. */
void oto_font_get_metrics(const oto_font *f, double size, oto_font_metrics *out);

typedef struct {
    uint32_t glyph;     /* glyph index in the font (not a code point) */
    uint32_t cluster;   /* byte offset in the UTF-8 input it came from */
    double x_advance, y_advance;
    double x_offset, y_offset;
} oto_glyph;

/* Shape `len` bytes of UTF-8, left to right, at `size`, with unhinted
 * advances (Quartz and ATS position glyphs at fractional advances). Writes
 * up to `cap` glyphs and returns how many the text produced, which may be
 * more than `cap` (call again with room). -1 on error. */
int oto_font_shape(oto_font *f, const char *utf8, int len, double size, oto_glyph *out, int cap);

/* The same in the given direction (`rtl` non-zero: right to left). Glyphs of
 * a right-to-left run come out in visual order, left to right on the screen,
 * with their clusters descending; HarfBuzz mirrors paired characters (a
 * parenthesis) itself in such a run. */
int oto_font_shape_dir(oto_font *f, const char *utf8, int len, double size, int rtl, oto_glyph *out, int cap);

/* Draw glyphs with cairo context `cr` (a cairo_t *), whose matrix maps a
 * y-up user space to the device and whose source is already set. `x` and
 * `y` are each glyph's origin in that user space. `antialias`: 0 none, 1
 * grayscale. `hint`: 0 none, 1 slight. */
void oto_font_draw(void *cr, oto_font *f, double size, const uint32_t *glyphs,
                   const double *x, const double *y, int n, int antialias, int hint);

#endif
