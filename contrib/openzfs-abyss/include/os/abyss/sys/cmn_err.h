/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
#define CE_CONT 0
#define CE_NOTE 1
#define CE_WARN 2
#define CE_PANIC 3
#define CE_IGNORE 4
int printf(const char *, ...);
void cmn_err(int, const char *, ...);
void vcmn_err(int, const char *, va_list);
void zfs_panic_recover(const char *, ...);
