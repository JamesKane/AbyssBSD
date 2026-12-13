/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
#include <sys/cred.h>
#include <sys/vnode.h>
int secpolicy_nfs(cred_t *);
int secpolicy_zfs(cred_t *);
int secpolicy_zfs_proc(cred_t *, proc_t *);
int secpolicy_sys_config(cred_t *, boolean_t);
int secpolicy_zinject(cred_t *);
int secpolicy_fs_unmount(cred_t *, struct mount *);
int secpolicy_basic_link(struct vnode *, cred_t *);
int secpolicy_vnode_owner(struct vnode *, cred_t *, uid_t);
int secpolicy_vnode_chown(struct vnode *, cred_t *, uid_t);
int secpolicy_vnode_stky_modify(cred_t *);
int secpolicy_vnode_remove(struct vnode *, cred_t *);
int secpolicy_vnode_access(cred_t *, struct vnode *, uid_t, int);
int secpolicy_vnode_access2(cred_t *, struct vnode *, uid_t, mode_t, mode_t);
int secpolicy_vnode_any_access(cred_t *, struct vnode *, uid_t);
int secpolicy_vnode_setdac(struct vnode *, cred_t *, uid_t);
int secpolicy_vnode_setattr(cred_t *, struct vnode *, struct vattr *, const struct vattr *, int, int (*)(void *, int, cred_t *), void *);
int secpolicy_vnode_create_gid(cred_t *);
int secpolicy_vnode_setids_setgids(struct vnode *, cred_t *, gid_t);
struct znode;
int secpolicy_vnode_setid_retain(struct znode *, cred_t *, boolean_t);
void secpolicy_setid_clear(vattr_t *, struct vnode *, cred_t *);
int secpolicy_setid_setsticky_clear(struct vnode *, vattr_t *, const vattr_t *, cred_t *);
int secpolicy_fs_owner(struct mount *, cred_t *);
int secpolicy_fs_mount(cred_t *, struct vnode *, struct mount *);
void secpolicy_fs_mount_clearopts(cred_t *, struct mount *);
int secpolicy_xvattr(struct vnode *, void *, uid_t, cred_t *, vtype_t);
int secpolicy_smb(cred_t *);
