/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
#ifndef __BEGIN_DECLS
#define __BEGIN_DECLS
#define __END_DECLS
#endif
#ifndef __unused
#define __unused __attribute__((__unused__))
#endif
#ifndef __DECONST
#define __DECONST(type, var) ((type)(__UINTPTR_TYPE__)(const void *)(var))
#endif
#ifndef __min_size
#define __min_size(x) static (x)
#endif
#ifndef __ssp_real
/* No fortified variants here: a function is its own name. */
#define __ssp_real(fn) fn
#endif
