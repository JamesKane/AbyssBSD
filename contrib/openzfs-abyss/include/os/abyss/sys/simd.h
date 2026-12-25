/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
/* No vector instructions in the first build (docs/storage/zfs.md §2.4). */
#define kfpu_allowed() 0
#define kfpu_begin() do { } while (0)
#define kfpu_end() do { } while (0)
#define kfpu_init() 0
#define kfpu_fini() do { } while (0)
#define zfs_neon_available() 0
#define zfs_sha256_available() 0
#define zfs_sha512_available() 0
