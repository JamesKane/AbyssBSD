/*
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Sealed anonymous memory (PHASE4 S2.1): how a payload too big for an IPC
 * record travels between processes that don't trust each other. See
 * oto_platform.h.
 *
 * memfd_create(2) and file seals are on Linux and on FreeBSD 13+, with the
 * same names. Seals are asked of the kernel's own memory objects only: a
 * file on a filesystem another process controls answers F_GET_SEALS with an
 * error, so requiring the seals also rules out a descriptor whose reads can
 * hang. An ordinary file can answer without an error (Linux tmpfs reports
 * F_SEAL_SEAL), so the check wants every seal it relies on, not success.
 */
#if defined(__linux__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif
#include <fcntl.h>
#include <sys/mman.h>
#include "oto_platform.h"

/* What a reader relies on: neither the bytes nor the size can change. */
#define OTO_SEALS (F_SEAL_SHRINK | F_SEAL_GROW | F_SEAL_WRITE)

int oto_memory_create(const char *name) {
    return memfd_create(name, MFD_CLOEXEC | MFD_ALLOW_SEALING);
}

int oto_memory_seal(int fd) {
    return fcntl(fd, F_ADD_SEALS, OTO_SEALS | F_SEAL_SEAL);
}

int oto_memory_is_sealed(int fd) {
    int seals = fcntl(fd, F_GET_SEALS);
    return seals >= 0 && (seals & OTO_SEALS) == OTO_SEALS;
}
