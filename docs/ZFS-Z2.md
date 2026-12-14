# OpenZFS: stage Z2

Status: **proposed design**. It works out stage Z2 of [ADR-0038](adr/0038-openzfs.md), mounted
datasets, after [ZFS.md](ZFS.md) (stage Z1, done 2026-12-14); §2 lists where it asks that record to
change and §10 what the owner is asked to decide. The behavior reference is OpenZFS 2.4.2 as
FreeBSD release/15.1.0 ships it (`git show release/15.1.0:sys/contrib/openzfs/...`, commit
96841ea), not `../freebsd-src`'s HEAD, which is 2.4.99. `contrib/openzfs` holds none of
`module/os/freebsd/zfs`; its files are read from that tag.

## 1. What Z2 delivers

Stock FreeBSD 15.1 `zfs` and `zpool`, unchanged, with datasets mounted, on both architectures:

- `zpool import` and `zfs mount -a` mount datasets at their `mountpoint`; `canmount`, `zfs
  unmount` (and `-f`), legacy `mount -t zfs pool/fs /mnt`, `mount -u -o ro|rw`, `mount -p` and
  `statfs` answer as FreeBSD's do.
- Every vnode operation FreeBSD's layer has, except those of §5.9's table: files, directories,
  symbolic and hard links, rename, `setattr`, `fsync` with the intent log and its replay after a
  crash, holes (`SEEK_DATA`, `fspacectl`), `pathconf`, file flags, extended attributes (`xattr=sa`,
  the default, and `dir`), NFSv4 access control lists with `aclmode`, `aclinherit` and `acltype`,
  `mmap` with `read` and `write` kept in step with it, `sendfile`, and `copy_file_range` as block
  cloning, as FreeBSD's `bclone_enabled=1` does.
- Properties change a mounted dataset live (`atime`, `readonly`, `exec`, `setuid`, `xattr`,
  `recordsize`, `acltype`, `aclmode`, `aclinherit`, `longname`) and temporary mount options are
  reported as FreeBSD's are. Quotas (`userquota@`, `groupquota@`, `projectquota@`, default quotas)
  and `zfs upgrade` work, since they need the file system state Z2 builds.
- `zfs rollback` and `zfs receive -F` of a mounted dataset suspend and resume it, as FreeBSD's do;
  snapshots and receive are portable code that Z1 already reaches.
- `gzip` compression reads and writes.

**Exit.** As ADR-0038 has it: FreeBSD's `pjdfstest` and `fsx` pass on a mounted dataset as they do
on FreeBSD 15.1, and `gzip` pools read. In full:

1. `pjdfstest` on a ZFS mount matches FreeBSD 15.1's baseline on ZFS line for line (`cargo xtask
   pjdfstest`, a third file system beside tmpfs and UFS), both architectures.
2. `fsx` with mapped reads and writes on, as `ufs_workload` runs it, passes on a mounted dataset,
   also in the small-memory cases, where the cache must give memory back (step 4's open item).
3. FreeBSD mounts a dataset we populated (files, holes, links, extended attributes, non-trivial
   access control lists, `gzip` blocks) and lists it as we do (`ls -lo`, `getfacl`, `lsextattr`,
   `sha256`), scrubbed clean; and the reverse with a dataset FreeBSD populated.
4. `kldunload` is refused while anything is mounted, and a loop of import, mount, write, unmount,
   export and unload leaves nothing behind.
5. Stack high-water marks measured from the system call down (write with the intent log, create
   with inheritance, rename, remove) are within §7's rule.
6. Sequential and small-file speed are recorded, not gated.

Not in Z2: the `.zfs` directory and mounted snapshots, clones' promotion, volumes, `zfs jail`,
delegation, encryption (Z3); a ZFS root (Z4); speed (Z5).

## 2. Changes asked of ADR-0038

1. **Decision 7, the zlib licence.** `gzip` needs FreeBSD's zlib (`sys/contrib/zlib`, ten files),
   which is under the zlib licence, not a BSD, ISC or public domain grant. It is permissive and
   asks only that its notice stay and altered copies be marked; the files are imported unchanged.
   `tools/freebsd/import.sh` and the notices file admit it by name.
2. **What moves into Z2.** Suspend and resume, quotas, `zfs upgrade`, `zfs_set_default_quota` and
   block cloning are reached by a mounted dataset, so Z2 does them rather than refusing them. The
   ADR's Z3 row keeps snapshots' mounting, clones' promotion, send and receive as features.
3. **Decision 6 in the virtual file system's terms**: §4's K4 and K5.

## 3. Ground truth (step 1)

On the build server, under Z1's rule (`zpool list` first; test pools on memory disks with names
nothing there uses; `-o cachefile=none`, `-R` a scratch directory; never `import -a`; export and
`mdconfig -d` afterwards; its `md0` is the p11 machine's):

- **pjdfstest on ZFS**: `record_baseline` gains a pool made as the run makes it (`zpool create -m`
  on a memory disk, 15.1's defaults), giving `tests/pjdfstest/freebsd-zfs.txt`. 15.1's TAP
  `pjdfstest`, as for tmpfs and UFS, not 16's Rust one.
- **fsx** on a mounted dataset, the same seeds and operation counts our runs use.
- **Images** (`tests/corpus/zfs`): a populated pool, a `gzip` pool, and a pool with an intent log
  left to replay (written, then the machine stopped before the transaction group synced), each
  with FreeBSD's listings of it.
- **Traces**: `ktrace` of `zfs mount`, `zfs unmount`, a live property change and `zfs rollback` of
  a mounted dataset (the `nmount` options and the order of the control calls); `mount -p`, `df`
  and `statfs` of a dataset; `getfacl` after `chmod` under each `aclmode`, and of new files under
  each `aclinherit`.

## 4. Kernel changes

Each is general and tested without ZFS, as Z1's were.

| | Change | Why | Shown by |
|---|---|---|---|
| K1 | **File system types at run time.** A registry replaces the `nmount` match and the fixed lists (`mount(2)`'s, `vfs.conflist`, the jail's mount names, `modfind`'s); a type names itself (copied, not borrowed from a module), takes the raw `nmount` options, answers `MNT_UPDATE`, and keeps its module from unloading while mounted | A module's file system | A test module with a small file system: mount, `lsvfs`, `mount -p`, update, refused unload, unmount, unload |
| K2 | **Exports for modules** of `vfs` (mounts, vnodes, the name cache, `pagecache`) and of `vm` objects and pagers; `page_ops` public in a `sys/` crate | The layer is in `zfs.ko` | The test module of K1 |
| K3 | **A credential reaches node operations**: create, `setattr`, remove, rename, link, extended attributes | Quotas, inheritance and ZFS's own permission rules need the caller's | Host tests of `vfs::ops`; pjdfstest on UFS and tmpfs unchanged |
| K4 | **Access decided by the file system** (FreeBSD's `VOP_ACCESSX`: an access mask, the credential, the node's answer), and **NFSv4 access control lists**: `ACL_TYPE_NFS4` in the `__acl_*` system calls with their layout in `abi-check`, FreeBSD's `acl_nfs4_check` and the trivial-list helpers in `sys/vfs`, `_PC_ACL_NFS4`, `MNT_NFS4ACLS` no longer refused | ZFS's access rules are its lists' | UFS with `-o nfsv4acls` (§10, decision a): FreeBSD's `sys/acl` tests and pjdfstest's NFSv4 cases on UFS |
| K5 | **A file system's own cache beside the pages.** Copy to and from resident pages without creating them (`mappedread`, `update_pages`); a pager that may sleep, take locks and wait for a transaction group when the page daemon launders it, with a `Sleepable`; size changes and range purges; `fsync` ordering documented (pages pushed, then the file system's log) | Decision 6: `read`, `write` and `mmap` agree | A test file system in the K1 module whose data lives outside the pages: `fsx` with mapping on, under memory pressure |
| K6 | **`statfs` from the file system**: `fsid`, `f_namemax`, `f_iosize` | `dmu_objset_fsid_guid`, `longname` | The K1 module |
| K7 | **`copy_file_range` handed to the file system** when both ends are its, falling back to copying | Block cloning | UFS and tmpfs unchanged (fallback); the K1 module's hook |

Nothing here changes how UFS or tmpfs behave unless they take K4's NFSv4 lists.

## 5. The file system layer

Rust in `modules/zfs/src/zpl/`, with FreeBSD's `zfs_vfsops.c`, `zfs_vnops_os.c`, `zfs_znode_os.c`,
`zfs_dir.c`, `zfs_acl.c`, `dmu_os.c` and the `spl` helpers they use (`spl_vfs.c`, `spl_acl.c`,
`acl_common.c`, `spl_uio.c`, `spl_vm.c`, `spl_zlib.c`) as the behavior reference: about 16,700 lines
of C there. The portable ZPL (`zfs_vnops.c`'s `zfs_read`, `zfs_write`, `zfs_fsync`, `zfs_holey`,
`zfs_clone_range`, `zfs_get_data`; `zfs_log.c`, `zfs_replay.c`, `zfs_sa.c`, `zfs_fuid.c`,
`zfs_quota.c`, `zfs_rlock.c`, `zil.c`) is compiled already and is called, not rewritten.

### 5.1 Structures

`znode_t` and `zfsvfs_t` are FreeBSD's (`include/os/freebsd/zfs/sys/zfs_znode_impl.h`,
`zfs_vfsops_os.h`), unchanged, with their layouts in Z1's one table. The portable C reads few vnode
and mount fields (`v_data`, `v_type`, `vfs_flag`); `include/os/abyss`'s placeholder `vnode` and
`mount` become small C structures each Rust node and mount owns, so `ZTOV` and `VTOZ` work. `zhold`
and `zrele` (`vhold`, `vrele`) take and drop the vnode's references; `zfs_zrele_async` drops on a
task queue, as FreeBSD's does, since a last release may reach the disk.

### 5.2 Mounts

`zfs_mount`, `zfs_domount`, `zfsvfs_create`, `zfsvfs_init`, `zfsvfs_setup` (intent log open and
replay, the unlinked set drained), the property callbacks, `zfs_statfs`, `zfs_root`, `zfs_vget`,
`zfs_sync`, `zfs_umount` and `zfsvfs_teardown`, `zfs_suspend_fs` and `zfs_resume_fs` (`zfs_rezget`
of every znode), `zfs_end_fs`, and `zfs_vfs_ref`/`held`/`rele` for the control calls. The teardown
lock is the porting layer's `rms` lock, as FreeBSD's. The mount privilege is FreeBSD's
(`secpolicy_fs_mount`, then delegation `mount` and ownership of the covered directory).
`os::busy()` is true while a dataset is mounted.

### 5.3 Znodes and names

`zfs_znode_alloc`, `zfs_mknode`, `zfs_zget`, `zfs_rezget`, inactive and free, timestamps, growth of
the block size, extension, truncation and range freeing; directory entries (`zfs_dirent_lookup`,
`zfs_link_create`, `zfs_link_destroy`), the unlinked set and `zfs_rmnode`, the extended attribute
directory. Z1's `create.rs` (file system creation without znodes) is folded into `zfs_mknode`'s
path. A dataset that is case-insensitive or normalizes names turns the name cache off
(`name_cache()`), since the cache compares bytes.

### 5.4 Vnode operations

The `vfs` node traits over the portable calls: `lookup` (with `..` and the extended attribute
directory), `create`/`mkdir`/`mknod`/`symlink` (one `create` in our VFS), `link`, `remove`, `rmdir`,
the file system's `rename` with FreeBSD's checks, `readdir` with ZAP cursors as cookies, `attr` and
`setattr` (file flags included), `read`/`write` through `zfs_read`/`zfs_write`, `fsync` through
`zfs_fsync`, `deallocate` through `zfs_space`, `seek_extent` through `zfs_holey`, `pathconf`,
`vptocnp`, `inactive` and `reclaim`. Access is the file system's (K4): `zfs_zaccess` and its
`secpolicy_*` rules.

### 5.5 Pages (decision 6)

FreeBSD's model: data lives in ZFS's cache, and a regular file's VM object holds only pages that
mapping, `sendfile` or `update_pages` put there. `zfs_write` calls `update_pages` when the file has
resident pages; `zfs_read` calls `mappedread`, where a resident page wins, since it may hold data
written through a mapping. The object's pager is `zfs_getpages` (range lock, then `dmu_read_pages`
into the pages) and `zfs_putpages` (range lock, a transaction, `dmu_write_pages`, `zfs_log_write`,
the commit callback marking the pages clean), on K5's sleeping pager. `fsync` pushes the object's
pages first, so the intent log covers what a mapping wrote before `zil_commit`.

### 5.6 Access control lists and extended attributes

`zfs_acl.c`'s engine in Rust (it is OS code, not portable): reading ACE nodes in each version's
form, `zfs_acl_chmod` under each `aclmode`, inheritance under each `aclinherit`,
`zfs_mode_compute`, `zfs_zaccess`, `zfs_zaccess_delete` and `zfs_zaccess_rename`; `getacl` and
`setacl` with `ACL_TYPE_NFS4` only, as FreeBSD's, converting through `acl_from_aces` and
`aces_from_acl`; `acltype=posix` answers as FreeBSD's does (no POSIX.1e lists on FreeBSD's ZFS).
Extended attributes in both forms (`xattr=sa` packed in the system attributes, `dir` as files),
FreeBSD's namespaces and name rules. Everything read from a pool, ours or someone else's, is
untrusted: ACEs, system attributes and directory entries are parsed into `Result`s, never
assertions.

### 5.7 Pages and data copies

`zfs_uiomove`, `zfs_uiocopy`, `zfs_uioskip` and `zfs_uio_fault_move` over `vfs::Uio`;
`dmu_read_pages` and `dmu_write_pages` (`dmu_os.c`) in Rust.

### 5.8 Block cloning

`copy_file_range` within one pool reaches `zfs_clone_range` (K7) when `bclone_enabled` is set, as
FreeBSD's `zfs_freebsd_copy_file_range` does, flushing mapped pages first; otherwise the generic
copy.

### 5.9 What is reachable and what refuses

Z1 classed every name (§5.7 there); a mounted dataset reaches more. Each name now in
`spl/src/stubs.rs` or `os/refused.rs` is either implemented in Z2 or refused with a stated error,
a test, and a line in `compat-deviations.md`:

| Names | Z2 |
|---|---|
| `zfs_vnops_os`, `zfs_znode_os`, `zfs_dir`, `zfs_acl`, `zfs_vfsops` stubs; `vrele`, `vhold`, `zfs_vn_unlock`, `vn_has_cached_data`, `vn_flush_cached_data`, `vn_rlimit_fsize`, `spl_iftovt`, `ksid_*`, the `uio` functions; `zfsvfs_create`, `zfs_suspend_fs`, `zfs_resume_fs`, `zfs_end_fs`, `zfs_set_version`, `zfs_set_default_quota`, `zfsvfs_free`, `zfsvfs_update_fromname`, `zfs_get_temporary_prop`, `zfs_vfs_*`, `zfs_ioctl_update_mount_cache`, `zfs_racct_*` | Implemented |
| `z_compress_level`, `z_uncompress` | Implemented (§6) |
| `zfs_uio_get_dio_pages_alloc`, `zfs_uio_free_dio_pages`, `zfs_uio_page_aligned`, `abd_alloc_from_pages`, `abd_free_linear_page` (direct I/O) | §10, decision c |
| `.zfs` (`zfsctl_*`), mounted snapshots | Z3; `zfsctl_snapshot_unmount` stays 0. §10, decision b |
| Volumes (`zvol_os_*`), encryption, raw send and receive | Z3, as in Z1 |

## 6. `gzip`

FreeBSD's zlib (release/15.1.0 `sys/contrib/zlib`: `adler32.c`, `compress.c`, `crc32.c`,
`deflate.c`, `inffast.c`, `inflate.c`, `inftrees.c`, `trees.c`, `uncompr.c`, `zutil.c`) imported
unchanged into `contrib/freebsd` by `tools/freebsd/import.sh`, and compiled into `zfs.ko` as the
other imported C is. `z_compress_level` and `z_uncompress` are Rust, with `spl_zlib.c`'s behavior
(a workspace per call from the module's allocator). Z1's `zfs_refusals` stops expecting a `gzip`
create to fail; it keeps checking encryption.

## 7. Stack

Z1's rule stands: a debug kernel with debug C records each stack's high-water mark. Z2 adds paths
that start at a system call and go through the VFS, the ZPL, the intent log and the DMU. FreeBSD
gives a kernel thread 16 KiB (four pages) on both architectures; so do we. If a measured path comes
within 4 KiB of the end, the owner rules before step 7: larger kernel stacks for user threads.

## 8. Order of work

| Step | Work | Shown by |
|---|---|---|
| **1. Ground truth** | §3 on the build server | Baselines, images and traces in the test corpus |
| **2. `gzip`** | §6 | FreeBSD's `gzip` pool imports and scrubs; ours with `compression=gzip` is read by FreeBSD |
| **3. Types at run time** | K1, K2, K6 | The test module's file system, both architectures |
| **4. Credentials, access, NFSv4 lists** | K3, K4 | pjdfstest on UFS and tmpfs unchanged; NFSv4 cases on UFS as on FreeBSD (decision a) |
| **5. Pages** | K5, K7 | `fsx` with mapping on the test module's file system, under memory pressure |
| **6. Read-only mount** | §5.1 to §5.3, lookup, `readdir`, `attr`, `read`, `readlink`, mapped reads, `statfs`, unmount | FreeBSD's populated pool mounts read-only and lists as there |
| **7. Read and write** | §5.4 whole, the intent log and its replay, the unlinked set, timestamps, file flags | pjdfstest groups without access control lists match; the replay image replays as on FreeBSD |
| **8. Lists and attributes** | §5.6 | pjdfstest whole matches; `getfacl` traces match |
| **9. Mapping** | §5.5, §5.7, `sendfile`, §5.8 | `fsx` passes, small-memory cases included; block clone counts as FreeBSD's |
| **10. The dataset's life** | Live properties, quotas, upgrade, suspend and resume, forced unmount, busy | Traces of step 1 match; rollback of a mounted dataset |
| **11. The exit** | §1's exit, both architectures, release builds, the load loop with mounts, the `unsafe` review, stack marks | §1 |

## 9. Risks

- **Locking against the VFS's.** FreeBSD's layer leans on vnode locks (rename takes four), ours
  takes them for the file system. A wrong order is a rare hang. Guard: rename's and remove's
  order written down from FreeBSD's before code, `WITNESS` on, and pjdfstest's rename groups.
- **The pager's context.** `zfs_putpages` opens a transaction and may wait for a transaction group
  from the page daemon, which must still make progress when memory is short. Guard: K5 is tested
  with a slow pager under memory pressure before ZFS uses it.
- **Behavior in FreeBSD's layer** (what a property does to a mount, ACL inheritance, timestamps)
  is reproduced from reading. Guard: pjdfstest's baseline is FreeBSD's on ZFS, and the corpus
  traces.
- **Untrusted pools.** Directory entries, ACEs and system attributes come from disks anyone wrote.
  Guard: §5.6's rule, and FreeBSD's populated pool and our own exchanged both ways.
- **Size.** Behavior from 16,700 lines of C. The steps each end in something shown, so a slip is
  visible early.

## 10. Decisions asked of the owner

a. **NFSv4 lists on UFS.** K4 needs a test that is not ZFS. FreeBSD's UFS takes `-o nfsv4acls`, and
   `compat-deviations.md` records our refusal of it. Proposed: implement it on UFS as K4's test,
   which closes that deviation.
b. **`.zfs` until Z3.** FreeBSD finds `.zfs` by name even with `snapdir=hidden`. Proposed: it is not
   found until Z3, recorded as a deviation; pjdfstest does not touch it.
c. **Direct I/O.** FreeBSD 15.1 ships `vfs.zfs.dio_enabled=0` (a range-locking issue in
   `zfs_getpages`), and the tunable is writable. Proposed: writing 1 is refused (`EINVAL`) until Z5,
   recorded as a deviation; at 0, `O_DIRECT` behaves as FreeBSD's does (buffered).
d. **The zlib licence** of §2.1.
