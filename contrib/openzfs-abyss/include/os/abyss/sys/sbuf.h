/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
struct sbuf { uint64_t s_opaque[8]; };
struct sbuf *sbuf_new(struct sbuf *, char *, int, int);
struct sbuf *sbuf_new_auto(void);
int sbuf_printf(struct sbuf *, const char *, ...);
int sbuf_cat(struct sbuf *, const char *);
int sbuf_finish(struct sbuf *);
char *sbuf_data(struct sbuf *);
ssize_t sbuf_len(struct sbuf *);
void sbuf_delete(struct sbuf *);
