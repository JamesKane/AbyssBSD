/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#define _ZFS_LITTLE_ENDIAN 1
#define _LITTLE_ENDIAN_UNUSED
#define _SUNOS_VTOC_16
#ifdef __riscv
#define _ALIGNMENT_REQUIRED 1
#else
#define _ALIGNMENT_REQUIRED 0
#endif
#define _LP64 1
#define _ISA_LP64 1
