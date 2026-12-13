/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
#include <sys/vnode.h>
struct mount { void *vfs_data; uint64_t vfs_flag; unsigned long mnt_opaque[2]; };
#define VFS_RDONLY 0x1
#define VFS_NOSETUID 0x8
#define vfs_is_readonly(v) ((v)->vfs_flag & VFS_RDONLY)
typedef struct fid { uint16_t fid_len; uint16_t fid_data0; char fid_data[16]; } fid_t;
#define MNT_FORCE 0x00080000
