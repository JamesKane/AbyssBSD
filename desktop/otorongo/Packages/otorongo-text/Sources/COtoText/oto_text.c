/*
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * See oto_text.h.
 */
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <ft2build.h>
#include FT_FREETYPE_H
#include FT_TRUETYPE_TABLES_H
#include FT_OUTLINE_H
#include <hb.h>
#include <hb-ft.h>
#include <fontconfig/fontconfig.h>
#include <cairo.h>
#include <cairo-ft.h>
#include "oto_text.h"

struct oto_font {
    FT_Face shape_face;            /* HarfBuzz's; size set per shape */
    FT_Face draw_face;             /* cairo's */
    hb_font_t *hb;
    cairo_font_face_t *cairo_face;
    pthread_mutex_t lock;          /* serializes shaping (it sets a size) */
    int lock_ready;
};

/* FreeType's library is not thread-safe for creating and destroying faces. */
static pthread_mutex_t g_ft_lock = PTHREAD_MUTEX_INITIALIZER;
static FT_Library g_ft;

static void ft_done_face_locked(void *face) {
    pthread_mutex_lock(&g_ft_lock);
    FT_Done_Face((FT_Face)face);
    pthread_mutex_unlock(&g_ft_lock);
}

static int ft_library(void) {
    if (g_ft) return 1;
    return FT_Init_FreeType(&g_ft) == 0;
}

int oto_text_add_font_dir(const char *dir) {
    if (dir == NULL) return 0;
    FcConfig *c = FcConfigGetCurrent();
    return FcConfigAppFontAddDir(c, (const FcChar8 *)dir) ? 1 : 0;
}

int oto_text_match(const char *family, int weight, int slant, char *path, size_t pathlen,
                   int *index, int *exact) {
    if (family == NULL || path == NULL || pathlen == 0) return 0;
    FcPattern *p = FcPatternCreate();
    if (!p) return 0;
    FcPatternAddString(p, FC_FAMILY, (const FcChar8 *)family);
    FcPatternAddInteger(p, FC_WEIGHT, weight);
    FcPatternAddInteger(p, FC_SLANT, slant);
    FcConfigSubstitute(NULL, p, FcMatchPattern);
    FcDefaultSubstitute(p);
    FcResult r;
    FcPattern *m = FcFontMatch(NULL, p, &r);
    FcPatternDestroy(p);
    if (!m) return 0;
    FcChar8 *file = NULL, *fam = NULL;
    int idx = 0, ok = 0;
    if (FcPatternGetString(m, FC_FILE, 0, &file) == FcResultMatch && strlen((const char *)file) < pathlen) {
        strcpy(path, (const char *)file);
        FcPatternGetInteger(m, FC_INDEX, 0, &idx);
        if (index) *index = idx;
        if (exact) {
            *exact = 0;
            for (int i = 0; FcPatternGetString(m, FC_FAMILY, i, &fam) == FcResultMatch; i++)
                if (FcStrCmpIgnoreCase(fam, (const FcChar8 *)family) == 0) { *exact = 1; break; }
        }
        ok = 1;
    }
    FcPatternDestroy(m);
    return ok;
}

oto_font *oto_font_open(const char *path, int index) {
    if (path == NULL) return NULL;
    oto_font *f = calloc(1, sizeof *f);
    if (!f) return NULL;
    pthread_mutex_lock(&g_ft_lock);
    int ok = ft_library()
        && FT_New_Face(g_ft, path, index, &f->shape_face) == 0
        && FT_New_Face(g_ft, path, index, &f->draw_face) == 0;
    pthread_mutex_unlock(&g_ft_lock);
    if (!ok) { oto_font_close(f); return NULL; }
    FT_Select_Charmap(f->shape_face, FT_ENCODING_UNICODE);
    FT_Select_Charmap(f->draw_face, FT_ENCODING_UNICODE);
    f->hb = hb_ft_font_create_referenced(f->shape_face);
    /* Unhinted outlines and advances for shaping. */
    hb_ft_font_set_load_flags(f->hb, FT_LOAD_NO_HINTING);
    f->cairo_face = cairo_ft_font_face_create_for_ft_face(f->draw_face, 0);
    /* cairo may keep scaled fonts over this face after we let go of it, so
     * cairo frees the FT_Face when its last reference goes (cairo-ft docs). */
    static const cairo_user_data_key_t key;
    if (cairo_font_face_set_user_data(f->cairo_face, &key, f->draw_face, ft_done_face_locked) != CAIRO_STATUS_SUCCESS) {
        cairo_font_face_destroy(f->cairo_face);
        f->cairo_face = NULL;
        oto_font_close(f);
        return NULL;
    }
    pthread_mutex_init(&f->lock, NULL);
    f->lock_ready = 1;
    return f;
}

void oto_font_close(oto_font *f) {
    if (!f) return;
    if (f->hb) hb_font_destroy(f->hb);                  /* drops HarfBuzz's reference */
    if (f->cairo_face) cairo_font_face_destroy(f->cairo_face);  /* frees draw_face when cairo is done */
    else if (f->draw_face) ft_done_face_locked(f->draw_face);
    if (f->shape_face) ft_done_face_locked(f->shape_face);       /* our own reference */
    if (f->lock_ready) pthread_mutex_destroy(&f->lock);
    free(f);
}

void oto_font_family(const oto_font *f, char *buf, size_t len) {
    if (!buf || len == 0) return;
    snprintf(buf, len, "%s", f && f->shape_face->family_name ? f->shape_face->family_name : "");
}

void oto_font_style(const oto_font *f, char *buf, size_t len) {
    if (!buf || len == 0) return;
    snprintf(buf, len, "%s", f && f->shape_face->style_name ? f->shape_face->style_name : "");
}

int oto_font_has_glyph(const oto_font *f, uint32_t cp) {
    if (!f) return 0;
    /* Under the shaping lock: a character map keeps state in the face (the
     * last range looked up), and FreeType faces aren't safe for two threads.
     * (The face's other fields read here and in the metrics don't change
     * once it is open.) */
    pthread_mutex_lock((pthread_mutex_t *)&f->lock);
    int has = FT_Get_Char_Index(f->shape_face, cp) != 0;
    pthread_mutex_unlock((pthread_mutex_t *)&f->lock);
    return has;
}

/* The top of a glyph's outline in font units, or 0. For fonts whose OS/2
 * table predates sxHeight/sCapHeight (version < 2), as DejaVu's does. */
static double outline_top(FT_Face face, FT_ULong cp) {
    FT_UInt gi = FT_Get_Char_Index(face, cp);
    if (gi == 0) return 0;
    if (FT_Load_Glyph(face, gi, FT_LOAD_NO_SCALE | FT_LOAD_NO_HINTING) != 0) return 0;
    FT_BBox box;
    FT_Outline_Get_CBox(&face->glyph->outline, &box);
    return (double)box.yMax;
}

void oto_font_get_metrics(const oto_font *f, double size, oto_font_metrics *out) {
    if (!f || !out) return;
    FT_Face face = f->shape_face;
    double upem = face->units_per_EM ? face->units_per_EM : 1000;
    double k = size / upem;
    memset(out, 0, sizeof *out);
    out->units_per_em = upem;
    /* hhea is what Mac layout used for line metrics; FreeType's height is
     * its ascender - descender + lineGap, so the leading is the line gap. */
    out->ascent = face->ascender * k;
    out->descent = -face->descender * k;
    out->leading = (face->height - face->ascender + face->descender) * k;
    if (out->leading < 0) out->leading = 0;
    TT_OS2 *os2 = FT_Get_Sfnt_Table(face, FT_SFNT_OS2);
    if (os2 && os2->version != 0xFFFF && os2->version >= 2 && os2->sxHeight > 0 && os2->sCapHeight > 0) {
        out->x_height = os2->sxHeight * k;
        out->cap_height = os2->sCapHeight * k;
    }
    if (out->x_height == 0 || out->cap_height == 0) {
        /* Measured from the outlines of x and H, under the shaping lock: it
         * loads glyphs into the shaping face. */
        pthread_mutex_lock((pthread_mutex_t *)&f->lock);
        out->x_height = outline_top(face, 'x') * k;
        out->cap_height = outline_top(face, 'H') * k;
        pthread_mutex_unlock((pthread_mutex_t *)&f->lock);
    }
}

int oto_font_shape(oto_font *f, const char *utf8, int len, double size, oto_glyph *out, int cap) {
    return oto_font_shape_dir(f, utf8, len, size, 0, out, cap);
}

int oto_font_shape_dir(oto_font *f, const char *utf8, int len, double size, int rtl, oto_glyph *out, int cap) {
    if (!f || !utf8 || size <= 0) return -1;
    hb_buffer_t *b = hb_buffer_create();
    if (!hb_buffer_allocation_successful(b)) { hb_buffer_destroy(b); return -1; }
    hb_buffer_add_utf8(b, utf8, len, 0, len);
    hb_buffer_set_direction(b, rtl ? HB_DIRECTION_RTL : HB_DIRECTION_LTR);
    hb_buffer_set_cluster_level(b, HB_BUFFER_CLUSTER_LEVEL_MONOTONE_CHARACTERS);
    hb_buffer_guess_segment_properties(b);

    pthread_mutex_lock(&f->lock);
    /* 64ths of a pixel throughout, as FreeType counts. */
    long s64 = (long)(size * 64.0 + 0.5);
    FT_Set_Char_Size(f->shape_face, 0, s64, 72, 72);
    hb_ft_font_changed(f->hb);
    hb_font_set_scale(f->hb, (int)s64, (int)s64);
    hb_shape(f->hb, b, NULL, 0);
    pthread_mutex_unlock(&f->lock);

    unsigned int n = 0;
    hb_glyph_info_t *info = hb_buffer_get_glyph_infos(b, &n);
    hb_glyph_position_t *pos = hb_buffer_get_glyph_positions(b, &n);
    for (unsigned int i = 0; i < n && (int)i < cap; i++) {
        out[i].glyph = info[i].codepoint;
        out[i].cluster = info[i].cluster;
        out[i].x_advance = pos[i].x_advance / 64.0;
        out[i].y_advance = pos[i].y_advance / 64.0;
        out[i].x_offset = pos[i].x_offset / 64.0;
        out[i].y_offset = pos[i].y_offset / 64.0;
    }
    hb_buffer_destroy(b);
    return (int)n;
}

void oto_font_draw(void *crv, oto_font *f, double size, const uint32_t *glyphs,
                   const double *x, const double *y, int n, int antialias, int hint) {
    if (!crv || !f || n <= 0) return;
    cairo_t *cr = crv;
    cairo_glyph_t stack[256];
    cairo_glyph_t *g = n <= 256 ? stack : malloc(sizeof *g * (size_t)n);
    if (!g) return;
    for (int i = 0; i < n; i++) { g[i].index = glyphs[i]; g[i].x = x[i]; g[i].y = y[i]; }
    cairo_save(cr);
    cairo_set_font_face(cr, f->cairo_face);
    /* The user space is y-up; glyphs are designed y-down in cairo's sense. */
    cairo_matrix_t fm;
    cairo_matrix_init_scale(&fm, size, -size);
    cairo_set_font_matrix(cr, &fm);
    cairo_font_options_t *o = cairo_font_options_create();
    cairo_font_options_set_antialias(o, antialias ? CAIRO_ANTIALIAS_GRAY : CAIRO_ANTIALIAS_NONE);
    cairo_font_options_set_hint_style(o, hint ? CAIRO_HINT_STYLE_SLIGHT : CAIRO_HINT_STYLE_NONE);
    cairo_font_options_set_hint_metrics(o, CAIRO_HINT_METRICS_OFF);
    cairo_set_font_options(cr, o);
    cairo_font_options_destroy(o);
    cairo_show_glyphs(cr, g, n);
    cairo_restore(cr);
    if (g != stack) free(g);
}
