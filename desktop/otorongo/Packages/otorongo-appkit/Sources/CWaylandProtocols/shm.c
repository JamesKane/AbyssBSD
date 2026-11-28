/* SPDX-License-Identifier: BSD-2-Clause
 *
 * From ADE's cwayland_shm.c (381a0bc4), relicensed BSD-2-Clause by the owner. */
#define _GNU_SOURCE
#include <fcntl.h>
#include <sys/mman.h>
#include <unistd.h>
#include "cwaylandprotocols.h"

int wc_create_shm(size_t size) {
#if defined(__linux__)
    int fd = memfd_create("otorongo-shm", MFD_CLOEXEC);
#else
    int fd = shm_open(SHM_ANON, O_RDWR | O_CREAT | O_CLOEXEC, 0600);
#endif
    if (fd < 0) return -1;
    if (ftruncate(fd, (off_t)size) < 0) { close(fd); return -1; }
    return fd;
}
