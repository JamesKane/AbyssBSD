# OpenZFS: stage Z2

Status: **accepted design** (the owner, 2026-12-14, with §10 a-d as proposed), revised after review (an independent agent, read-only: "revise"; its
findings are taken in, §11). It works out stage Z2 of [ADR-0038](adr/0038-openzfs.md), mounted
datasets, after [ZFS.md](ZFS.md) (stage Z1, done 2026-12-14); §2 lists where it asks that record to
change and §10 what the owner is asked to decide. The behavior reference is OpenZFS 2.4.2 as
FreeBSD release/15.1.0 ships it (`git show release/15.1.0:sys/contrib/openzfs/...`, commit
96841ea), not `../freebsd-src`'s HEAD, which is 2.4.99. `contrib/openzfs` holds none of
`module/os/freebsd/zfs`; its files are read from that tag. Line numbers below are that tag's.

## 1. What Z2 delivers

Stock FreeBSD 15.1 `zfs` and `zpool`, unchanged, with datasets mounted, on both architectures:

- `zpool import` and `zfs mount -a` mount datasets at their `mountpoint`; `canmount`, `zfs
  unmount` (and `-f`), legacy `mount -t zfs pool/fs /mnt`, `mount -u -o ro|rw`, `mount -p` and
  `statfs` answer as FreeBSD's do. Mounting is privileged (`secpolicy_fs_mount`); delegated mounts
  and mounts from a jail are refused until Z3, with delegation.
- Every vnode operation FreeBSD's layer has, except those §5.9 names: files, directories, symbolic
  and hard links, rename, `setattr`, file flags, `fsync` with the intent log and its replay after a
  crash, holes (`SEEK_DATA`, `fspacectl`), `pathconf`, `posix_fadvise`, extended attributes
  (`xattr=sa`, the default, and `dir`), NFSv4 access control lists with `aclmode` and
  `aclinherit`, `mmap` with `read` and `write` kept in step with it, `sendfile`, and
  `copy_file_range` as block cloning, as FreeBSD's `bclone_enabled=1` does.
- Properties change a mounted dataset live as FreeBSD's callbacks do (`atime`, `readonly`, `exec`,
  `setuid`, `xattr`, `recordsize`, `snapdir`, `aclmode`, `aclinherit`, `acltype`, `longname`); the
  first four change the mount's flags, and temporary mount options are reported as FreeBSD's are.
- Quotas (`userquota@`, `groupquota@`, default quotas; `projectquota@` with the file `ioctl` that
  sets project IDs), `zfs upgrade`, and `zfs rollback` and `zfs receive -F` of a mounted dataset,
  which suspend and resume it.
- `gzip` compression reads and writes.

**Exit.** As ADR-0038 has it: FreeBSD's `pjdfstest` and `fsx` pass on a mounted dataset as they do
on FreeBSD 15.1, and `gzip` pools read. In full, on both architectures:

1. `pjdfstest` on a ZFS mount matches FreeBSD 15.1's baseline on ZFS line for line (`cargo xtask
   pjdfstest`, a third file system beside tmpfs and UFS), its `FreeBSD:ZFS` branches and
   `granular` groups included.
2. `fsx` with mapped reads and writes on, with the seeds and counts of FreeBSD's recorded run,
   passes on a mounted dataset as it does there, also in the small-memory cases, where the cache
   must give memory back (Z1's step 4 open item).
3. FreeBSD mounts a dataset we populated (files, holes, links, extended attributes, non-trivial
   access control lists, `gzip` blocks) and lists it as we do (`ls -lo`, `getfacl`, `lsextattr`,
   `sha256`), scrubbed clean; and the reverse with a dataset FreeBSD populated.
4. Differential scenarios (`tests/diff`), recorded on FreeBSD 15.1, for what pjdfstest does not
   cover: live property changes, quotas, `zfs upgrade`, rollback and `receive -F` of a mounted
   dataset, block cloning across datasets of one pool, `posix_fallocate`, legacy mounts, intent log
   replay. FreeBSD's own `cddl/zfs` kyua tests are not usable: they fail on FreeBSD 15.1 too.
5. Module lifetime: `kldunload` is refused while a dataset is mounted or anything of a past mount
   remains; a loop of import, mount, write, unmount, export and unload leaves nothing behind; a
   forced unmount with a file open and mapped, then unload, then touching the file, answers as
   FreeBSD's does (`tests/corpus/zfs/z2/doomed/`: `EBADF`, `ENXIO`, the mapping zero-filled
   memory), not a panic; a reboot with datasets mounted unmounts them and the pool imports
   clean.
6. Stack high-water marks (§7) within 12 KiB on every path it names.
7. Sequential and small-file speed are recorded, not gated.

Not in Z2: the `.zfs` directory and mounted snapshots, clones' promotion, volumes, `zfs jail`,
delegation, encryption (Z3); a ZFS root (Z4); speed (Z5).

## 2. Changes asked of ADR-0038

1. **Decision 7, the zlib licence.** `gzip` needs FreeBSD's zlib (`sys/contrib/zlib`), under the
   zlib licence, not a BSD, ISC or public domain grant. It is permissive and asks only that its
   notice stay and altered copies be marked; the files are imported unchanged. The decision and
   `tools/freebsd/import.sh` admit it by name (§10 d).
2. **What moves into Z2.** Suspend and resume, quotas, `zfs upgrade`, `zfs_set_default_quota` and
   block cloning are reached by a mounted dataset, so Z2 does them rather than refusing them. The
   ADR's Z3 row keeps snapshots' mounting, clones' promotion, delegation, send and receive as
   features.
3. **Decision 6 in the virtual file system's terms**: §4's K3 to K7.

## 3. Ground truth (step 1)

On the build server, under Z1's rule (`zpool list` first; test pools on memory or file disks with
names nothing there uses; `-o cachefile=none`, `-R` a scratch directory; never `import -a`; export
and `mdconfig -d` afterwards; its `md0` is the p11 machine's):

- **pjdfstest on ZFS**: `record_baseline` gains a pool made as the run makes it (`zpool create -m`
  on a memory disk, 15.1's defaults), giving `tests/pjdfstest/freebsd-zfs.txt`. 15.1's TAP
  `pjdfstest`, as for tmpfs and UFS.
- **fsx** on a mounted dataset with the seeds, operation counts and memory sizes our runs use,
  its results recorded.
- **Images** (`tests/corpus/zfs`): a populated pool (as §1 exit 3), a `gzip` pool, and a pool with
  an intent log to replay: a file-backed pool, `zpool freeze`, writes and `fsync`s, export (the
  ZFS test suite's `slog_replay` method), each with FreeBSD's listings of it after import.
- **Traces**: `ktrace` of `zfs mount`, `zfs unmount`, legacy `mount -t zfs`, `zfs set readonly=on`
  and `atime=off` on a live mount, and `zfs rollback` of a mounted dataset (the `nmount` options,
  the control calls and their order); `mount -p`, `df` and `statfs` of a dataset; `getfacl` after
  `chmod` under each `aclmode`, of new files under each `aclinherit`, and under `acltype=posix`
  and `off`; `lsextattr` of both name forms (`xattr_compat`).
- **The differential scenarios** of §1 exit 4, recorded as Z1's were.

## 4. Kernel changes

Each is general and shown without ZFS, by a test module (`ktest_fs`) with a small file system that
keeps its data outside the pages, and by UFS. Nothing here changes how UFS or tmpfs behave unless
they opt in.

| | Change | Shown by |
|---|---|---|
| K1 | **File system types at run time.** A registry replaces the `nmount` match and the fixed lists (`mount(2)`'s, `vfs.conflist`, the jail's mount names, `modfind`'s); a type names itself (copied, not borrowed from a module), takes the raw `nmount` options, answers `MNT_UPDATE`, sets and clears its mount's flags itself (FreeBSD's property callbacks do: `zfs_vfsops.c:480-593`), and **pins its module until every `Mount` of the type is gone**, not only while mounted; a forced unmount ends its `Mount` with its vnodes (`delmntque`; `vfs_mount_destroy` drains the references, then lowers `vfc_refcount`, all `vfs_unregister` checks), so an open file left doomed does not pin it | `ktest_fs`: mount, `lsvfs`, `mount -p`, update, a flag set from the file system, refused unload, unmount, unload |
| K2 | **Exports for modules** of `vfs` (mounts, vnodes, the name cache, `pagecache`, `Mount::prune` for vnode recycling) and of `vm` objects and pagers; `page_ops` public in a `sys/` crate | `ktest_fs` links against them |
| K3 | **A file system may take over the namespace and attribute decisions.** `checks_access()` becomes a capability under which `vfs::ops` keeps only the structural checks (read-only mount, `.` and `..`, kinds, mount points, `ETXTBSY`) and leaves to the file system what UFS's rules decide today: access, sticky-bit and flag checks on remove and rename, owner checks and flag rules in `setattr`, the new file's group and set-group-ID bit, inheritance. The caller's credential reaches `create`, `remove`, `rename`, `link`, `setattr`, `attr` (which may then fail), `readdir`, `read`, `write` (with FreeBSD's I/O flags: append, sync, direct), `deallocate`, the extended attribute calls, and new `open` and `close` hooks. The generic checks are restated in FreeBSD's `VOP_ACCESSX` terms (`VADMIN`, `VDELETE`, `VDELETE_CHILD`, `VAPPEND`, `VWRITE_ACL`, `VWRITE_OWNER`). Also: `RegularNode::allocate`, whose default is today's emulation and which a file system may refuse with `EOPNOTSUPP` (FreeBSD's ZFS does, and `posix_fallocate` returns it); an `advise` hook (`posix_fadvise`); a node `ioctl` hook for file `ioctl`s | pjdfstest on UFS and tmpfs unchanged; `ktest_fs` answering differently from UFS where pjdfstest's `FreeBSD:ZFS` branches do |
| K4 | **NFSv4 access control lists**: `ACL_TYPE_NFS4` in the `__acl_*` system calls with their layout in `abi-check`, FreeBSD's `acl_nfs4_check` and trivial-list helpers in `sys/vfs`, `_PC_ACL_NFS4`, `MNT_NFS4ACLS` no longer refused; access through K3's masks | UFS with `-o nfsv4acls` (§10 a): FreeBSD's `tests/sys/acl` (`tools-nfs4*`) as on FreeBSD |
| K5 | **A file system's own cache beside the pages.** Copy to and from resident pages without creating them (`mappedread`, `update_pages`); a pager that may sleep, take locks and wait for a transaction group, with a `Sleepable`, from faults, `msync` and the page daemon's laundry; a pager write that leaves pages dirty without error (ZFS's over-quota skip, `zfs_vnops_os.c:4455-4461`) and one that completes later (`VM_PAGER_PEND`); size changes and range purges; the order between page busy and a file system's range lock written down as FreeBSD's `zfs_getpages` has it (unbusy, take the range lock, grab again: `zfs_vnops_os.c:4206-4240`); **at reclaim a dead pager**, after pending write-backs drain, that leaves the mapping plain memory as FreeBSD's `vgone` does: what was resident goes (dirty pages ZFS could not write stay), the rest reads zero, stores stay, no signal (`tests/corpus/zfs/z2/doomed/`) | `ktest_fs`: `fsx` with mapping on, under memory pressure; a slow pager; forced unmount with a mapped file |
| K6 | **No page faults under a file system's locks** (FreeBSD's `vn_io_fault`, which ZFS asks for with `MNTK_NO_IOPF`): a file system that opts in gets `read` and `write` with the user's pages faulted in and held first, and copies that do not fault, retried in pieces when they would; `Uio` gains a no-fault mode and a prefault | `ktest_fs`: `write(fd, mmap(fd))` and `read` into a mapping of the same range, which deadlock without it |
| K7 | **`statfs` and identity from the file system**: `f_fsid` and the `st_dev` of its files (ZFS's are the dataset's GUID), kept apart from the mount's internal key (cross-device checks, name-cache purges, `MNT_BYFSID`); `f_namemax`, `f_iosize` | `ktest_fs` |
| K8 | **`copy_file_range` handed to the file system** when both files' mounts are of its type (FreeBSD's rule, `vfs_vnops.c:3371`: clones cross datasets of a pool); the generic copy refuses `COPY_FILE_RANGE_CLONE` with `EOPNOTSUPP` (`vfs_vnops.c:3590`; ours copies today); `_PC_CLONE_BLKSIZE` from the file system | `ktest_fs`; UFS and tmpfs answer as FreeBSD's do |
| K9 | **Unmount in the file system's order.** A `begin_unmount(force)` hook before the busy check, which may refuse, quiesces the file system's own holders (ZFS's asynchronous releases, unlinked drain, intent log) and under force makes new operations fail with `EIO`; `unmount` after reclaim cannot fail; shutdown's unmount of everything forces | `ktest_fs`; the reboot case of §1 exit 5 |

## 5. The file system layer

Rust in `modules/zfs/src/zpl/`, with FreeBSD's `zfs_vfsops.c`, `zfs_vnops_os.c`, `zfs_znode_os.c`,
`zfs_dir.c`, `zfs_acl.c`, `dmu_os.c` and the `spl` helpers they use (`spl_vfs.c`, `spl_acl.c`,
`acl_common.c`, `spl_uio.c`, `spl_vm.c`, `spl_zlib.c`, `spl_policy.c`) as the behavior reference:
about 17,000 lines of C there. The portable ZPL (`zfs_vnops.c`'s `zfs_read`, `zfs_write`,
`zfs_fsync`, `zfs_holey`, `zfs_clone_range`, `zfs_get_data`; `zfs_log.c`, `zfs_replay.c`,
`zfs_sa.c`, `zfs_fuid.c`, `zfs_quota.c`, `zfs_rlock.c`, `zil.c`) is compiled already and is called,
not rewritten. The layer declares K3's and K6's capabilities and makes every decision FreeBSD's
does itself.

### 5.1 Structures, identity and lifetime

`znode_t` and `zfsvfs_t` are FreeBSD's (`include/os/freebsd/zfs/sys/zfs_znode_impl.h`,
`zfs_vfsops_os.h`), unchanged, with their layouts in Z1's one table. The portable C reads few vnode
and mount fields (`v_data`, `v_type`, `vfs_flag`); `include/os/abyss`'s placeholders become small
C structures that the znode's allocation holds, so `ZTOV` and `VTOZ` work and no C pointer to them
outlives the znode.

- **One znode per object.** The znode is the file system's; its node (`NodeOps`) is a handle on
  it. `zfs_zget` finds a live znode through the system-attribute handle's user pointer, as
  FreeBSD's does (`zfs_znode_os.c:949-1040`), whether C (the intent log's `zfs_get_data`, replay,
  the unlinked drain, directory lookups) or `FileSystem::load` asks. A new znode is made under
  `ZFS_OBJ_HOLD` and handed to the VFS with `Mount::adopt`, so the C path never enters
  `Mount::vget`: the order is the VFS's load lock, then `ZFS_OBJ_HOLD`, never the reverse.
- **Doomed znodes.** A znode whose vnode is being reclaimed is waited for and looked up again,
  except by the thread reclaiming it (FreeBSD's case of the intent log during reclaim).
- **References.** `zhold` and `zrele` count on the vnode (`VnodeUse`), so `inactive` runs when the
  last goes and unmount sees them; `zfs_zrele_async` drops on a task queue, since a last release
  may reach the disk; K9 drains it before the busy check.
- **Recycling.** `zfs_prune`, registered with the cache as `arc_add_prune_callback` is on FreeBSD
  (`zfs_vfsops.c:2147-2195`), recycles unused vnodes with `Mount::prune` so the cache can give back
  the metadata znodes hold.

Shown in step 6 by concurrent lookup, prune and intent-log `zget` stress under `WITNESS`.

### 5.2 Mounts

`zfs_mount`, `zfs_domount` (`MNT_NFS4ACLS` always, whatever `acltype` is, as `zfs_vfsops.c:1459`;
pjdfstest finds the file system by it), `zfsvfs_create`, `zfsvfs_init`, `zfsvfs_setup` (intent
log open and replay, the unlinked set drained), the property callbacks, `zfs_statfs`, `zfs_root`,
`zfs_vget`, `zfs_umount` through K9 and `zfsvfs_teardown`, `zfs_suspend_fs` and `zfs_resume_fs`
(`zfs_rezget` of every znode), `zfs_end_fs`, and `zfs_vfs_ref`/`held`/`rele` for the control calls.
The two teardown locks (`z_teardown_lock`, `z_teardown_inactive_lock`) are the porting layer's
`rms` locks, as FreeBSD's. `zfs_sync` ignores the syncer's lazy pass, as FreeBSD's does
(`MNTK_NOMSYNC`): `sync_aged` does nothing, and pages a mapping dirtied go to disk through the page
daemon, `fsync` or `msync`. `os::busy()` is true while a dataset is mounted.

### 5.3 Znodes and names

`zfs_znode_alloc`, `zfs_mknode`, `zfs_zget`, `zfs_rezget`, inactive and free, timestamps, growth of
the block size, extension, truncation and range freeing; directory entries (`zfs_dirent_lookup`,
`zfs_link_create`, `zfs_link_destroy`), the unlinked set and `zfs_rmnode`, the extended attribute
directory. Z1's `create.rs` (file system creation without znodes) is folded into `zfs_mknode`'s
path. The name cache follows FreeBSD's rule (`zfs_vfsops.c:992`): off for a dataset that is
case-insensitive or normalizes names, on for `casesensitivity=mixed` without normalization, and
off during intent log replay.

### 5.4 Vnode operations

The `vfs` node traits over the portable calls, each taking the credential K3 passes: `open` and
`close` (append-only and the sync count, `zfs_vnops_os.c:217-261`), `lookup` (with `..`, the
extended attribute directory, and `ACE_EXECUTE`), `create`, `mkdir`, `mknod`, `symlink` (one
`create` in our VFS), `link`, `remove` (`zfs_zaccess_delete`), `rmdir`, the file system's `rename`
(`zfs_zaccess_rename`, FreeBSD's lock order written down from `zfs_rename_` before code), `readdir`
with ZAP cursors as cookies, `attr` (`ACE_READ_ATTRIBUTES`) and `setattr`
(`secpolicy_vnode_setattr` with `zfs_zaccess_unix`, file flags), `read` and `write` through
`zfs_read` and `zfs_write` with K6, `fsync` through `zfs_fsync`, `deallocate` through
`zfs_space`, `allocate` refused (`EOPNOTSUPP`, as FreeBSD's vector), `advise` (`WILLNEED` prefetches
with `dmu_prefetch`, `DONTNEED` evicts with `dmu_evict_range`, the rest ignored: `zfs_vnops_os.c:6728-6785`),
`seek_extent` through `zfs_holey`, `pathconf` (`_PC_ACL_NFS4` from `acltype`, `_PC_ACL_EXTENDED` 0,
`_PC_CLONE_BLKSIZE`), `vptocnp`, `inactive` and `reclaim`, and the file `ioctl`s
`ZFS_IOC_FSGETXATTR` and `FSSETXATTR` (project IDs).

### 5.5 Pages (decision 6)

FreeBSD's model: data lives in ZFS's cache, and a regular file's VM object holds the pages that
faults (`zfs_getpages`) and `sendfile` (`mappedread_sf`) brought in. `zfs_write` calls
`update_pages` when the file has resident pages, refreshing those only; `zfs_read` calls
`mappedread`, where a resident page wins, since it may hold data written through a mapping. The
pager is `zfs_getpages` (K5's order, then `dmu_read_pages`) and `zfs_putpages` (range lock, a
transaction, `dmu_write_pages`, `zfs_log_write`): a synchronous or invalidating put registers
`zfs_putpage_commit_cb` and completes when the intent log commits; an asynchronous one logs
without waiting and marks the pages clean at once (`zfs_vnops_os.c:4497-4541`); over quota it skips
and the pages stay dirty. `fsync` pushes the object's pages first, so the intent log covers what a
mapping wrote before `zil_commit`. With direct I/O off (§10 c), `O_DIRECT` reaches `zfs_read` and
`zfs_write` as K3's flag and goes through the cache uncached, as FreeBSD's does
(`zfs_vnops.c:265-271`).

**Memory pressure.** Z1's step 4 left the page daemon waiting on cache eviction that itself
allocates. As built (step 9.3), the daemon waits for neither: the cache's low-memory hook lowers
the target, wakes the eviction thread and waits for what goes only while it goes (until the amount
asked has gone, a tenth of a second without any, or a second in all), where FreeBSD's
`arc_wait_for_eviction` waits without end on its page daemon; the reserve for eviction's own
allocations this section first promised is then not needed. Dirty pages are written back by a
laundry thread, as FreeBSD's `vm_pageout_laundry_worker`: ZFS's put may wait for a transaction
group there. `zfs_prune` gives back znodes' metadata. Shown by the small-memory `fsx` cases and by
mappings larger than memory.

### 5.6 Access control lists and extended attributes

`zfs_acl.c`'s engine in Rust (it is OS code, not portable): reading ACE nodes in each version's
form, `zfs_zaccess` and its fast paths, `zfs_acl_ids_create` with inheritance under each
`aclinherit` and the set-group-ID rule of a new subdirectory (`zfs_acl.c:1700-1706`),
`zfs_acl_chmod` under each `aclmode`, `zfs_mode_compute`, `zfs_zaccess_delete` and
`zfs_zaccess_rename`; `getacl` and `setacl` with `ACL_TYPE_NFS4` only, as FreeBSD's, converting
through `acl_from_aces` and `aces_from_acl`. `acltype` changes only what `_PC_ACL_NFS4` answers;
FreeBSD's ZFS has no POSIX.1e lists. Extended attributes in both forms (`xattr=sa` packed in the
system attributes, `dir` as files), FreeBSD's namespaces and name rules, and
`vfs.zfs.xattr_compat=1` (FreeBSD's default, `zfs_vnops_os.c:5851`) with the lookup that tries
both name forms (`:6073-6080`). Everything read from a pool is untrusted: ACEs, system attributes
and directory entries are parsed into `Result`s, never assertions.

### 5.7 Data copies

`zfs_uiomove`, `zfs_uiocopy`, `zfs_uioskip` and `zfs_uio_fault_move` over K6's `Uio`;
`dmu_read_pages` and `dmu_write_pages` (`dmu_os.c`) in Rust.

### 5.8 Block cloning

`copy_file_range` between files of one pool reaches `zfs_clone_range` through K8 when
`bclone_enabled` is set, as FreeBSD's `zfs_freebsd_copy_file_range` does, flushing mapped pages
first; otherwise it answers as FreeBSD's.

### 5.9 Every unwritten name

A name a mounted dataset reaches and nobody wrote is a panic on untrusted input. Each name now in
`spl/src/stubs.rs` or `os/refused.rs`, and each operation FreeBSD's vector has, is one of these:

| Names | Z2 |
|---|---|
| `mappedread`, `update_pages`, `zfs_create`, `zfs_link`, `zfs_mkdir`, `zfs_remove`, `zfs_rename`, `zfs_rmdir`, `zfs_setattr`, `zfs_space`, `zfs_symlink`, `zfs_write_simple`, `zfs_zrele_async`, `zfs_make_xattrdir`, `zfs_is_readonly` | Implemented (§5.4, §5.5) |
| `zfs_zget`, `zfs_cmpldev`, `zfs_grow_blocksize`, `zfs_rlimit_fsize`, `zfs_tstamp_update_setup`, `zfs_tstamp_update_setup_ext`, `zfs_znode_update_vfs` | Implemented (§5.1, §5.3) |
| `zfs_acl_data_locator`, `zfs_acl_node_read`, `zfs_acl_xform`, `zfs_external_acl`, `zfs_getacl`, `zfs_setacl`, `zfs_zaccess`, `zfs_zaccess_rwx` | Implemented (§5.6) |
| `vrele`, `zfs_vn_unlock`, `vn_has_cached_data`, `vn_flush_cached_data`, `vn_rlimit_fsize`, `spl_iftovt`, `ksid_lookupdomain`, `ksiddomain_rele` | Implemented (`vn_flush_cached_data` does nothing: step 9.1) |
| `zfs_uiomove`, `zfs_uiocopy`, `zfs_uioskip`, `zfs_uio_fault_move` | Implemented (§5.7) |
| `zfsvfs_create`, `zfsvfs_create_impl`, `zfs_set_version`, `zfs_set_default_quota`, `zfs_suspend_fs`, `zfs_resume_fs`, `zfs_end_fs`, `zfsvfs_free`, `zfsvfs_update_fromname`, `zfs_get_temporary_prop`, `zfs_get_vfs_flag_unmounted`, `zfs_vfs_ref`, `zfs_vfs_held`, `zfs_vfs_rele`, `zfs_ioctl_update_mount_cache`, `zfs_racct_*` | Implemented (§5.2) |
| `z_compress_level`, `z_uncompress` | Implemented (§6) |
| `zfs_uio_get_dio_pages_alloc`, `zfs_uio_free_dio_pages`, `zfs_uio_page_aligned`, `abd_alloc_from_pages`, `abd_free_linear_page` | Reached only with direct I/O on, which is refused (§10 c); stay unwritten |
| Named attributes (`O_NAMEDATTR`, the `named` mount option, `zfs_lookup_nameddir`, `zfs_readdir_named`, `_PC_NAMEDATTR_ENABLED`, `_PC_HAS_NAMEDATTR`; `zfs_vnops_os.c:4865-5010`) | Our kernel has the constants but no `O_NAMEDATTR` lookup; the option is refused, `pathconf` answers 0; a recorded deviation, done with the VFS's named attributes, not here |
| File handles (`zfs_fid`, `zfs_fhtovp`, `zfs_checkexp`) | Our kernel offers no `getfh` or `fhopen`; not reached |
| `.zfs` (`zfsctl_*`), mounted snapshots | Z3; `zfsctl_snapshot_unmount` stays 0 (§10 b) |
| Volumes (`zvol_os_*`), encryption | Refused as in Z1 |
| `seq_printf`; the BLAKE3 and SHA-2 vector routines (`zfs_blake3_*_sse2`/`sse41`, `zfs_sha256_block_armv8`/`neon`, `zfs_sha512_block_armv8`) | Not reached from a mount: Z1's classing stands, and step 11 checks it again with a link map |

## 6. `gzip`

FreeBSD's zlib (release/15.1.0 `sys/contrib/zlib`: `adler32.c`, `compress.c`, `crc32.c`,
`deflate.c`, `inffast.c`, `inflate.c`, `inftrees.c`, `trees.c`, `uncompr.c`, `zutil.c`, and the
headers they include: `zlib.h`, `zconf.h`, `deflate.h`, `inflate.h`, `inftrees.h`, `inffast.h`,
`crc32.h`, `trees.h`, `zutil.h`) imported unchanged into `contrib/freebsd` by
`tools/freebsd/import.sh`, and compiled into `zfs.ko` as the other imported C is. `z_compress_level`
and `z_uncompress` are Rust, with `spl_zlib.c`'s behavior (a workspace per call from the module's
allocator). Z1's `zfs_refusals` stops expecting a `gzip` create to fail; it keeps checking
encryption.

## 7. Stack

Z1's rule stands (a debug kernel with debug C records each stack's high-water mark), and Z1 measured
10,640 of 16,384 bytes for an `ioctl` on aarch64 (ZFS.md §7). FreeBSD gives a kernel thread 16 KiB
on both architectures; so do we. Z2's paths start at a system call and go through the VFS, the ZPL,
the intent log and the DMU. Measured from step 6 on: lookup, `read`, `readdir`, a fault through
`zfs_getpages`; from step 7: `write` with the intent log, `create` with inheritance, `rename`,
`remove`, `fsync` through `zil_commit`, last close through `zfs_rmnode`; from step 9: the page
daemon through `zfs_putpages`. The rule is a number: at most 12 KiB used. A path over it goes to the
owner at once, not at the step's end; the ruling's choices are larger kernel stacks for user
threads, or the deep part run on a ZFS thread where the caller's context is not needed (a pager's
write is such a part; a system call's copy is not).

## 8. Order of work

| Step | Work | Shown by |
|---|---|---|
| **1. Ground truth** | §3 on the build server | Baselines, images, traces and scenarios in the test corpus |
| **2. `gzip`** | §6 | FreeBSD's `gzip` pool imports and scrubs; ours with `compression=gzip` is read by FreeBSD |
| **3. Types at run time** | K1, K2, K7, K9 | `ktest_fs`, both architectures, the lifetime cases of §1 exit 5 on it |
| **4. Decisions and lists** | K3, K4 | pjdfstest on UFS and tmpfs unchanged; FreeBSD's `tests/sys/acl` NFSv4 cases on UFS (§10 a); `ktest_fs` answering ZFS's way |
| **5. Pages** | K5, K6, K8 | `ktest_fs`: `fsx` with mapping under memory pressure, `write` from its own mapping, dead pager after forced unmount |
| **6. Read-only mount** | §5.1 to §5.3; lookup, `readdir`, `attr`, `read`, `readlink`, mapped reads, `statfs`, unmount; reading ACEs, `zfs_zaccess` and its fast paths | FreeBSD's populated pool mounts read-only and lists as there; identity stress; stack marks |
| **7. Read and write** | §5.4 whole, `zfs_acl_ids_create` and inheritance, the intent log and its replay, the unlinked set, timestamps, file flags | pjdfstest groups without `granular` match; the replay image replays as on FreeBSD; stack marks |
| **8. Lists and attributes** | `getacl`, `setacl`, `chmod` under each `aclmode`, extended attributes | pjdfstest whole matches; the `getfacl` and `lsextattr` traces match |
| **9. Mapping** | §5.5, §5.7, `sendfile`, §5.8, memory pressure | `fsx` as FreeBSD's run, small-memory cases included; cloning scenarios |
| **10. The dataset's life** | Live properties, quotas and project IDs, upgrade, suspend and resume, forced unmount, shutdown | §1 exit 4's scenarios; exit 5 |
| **11. The exit** | §1's exit on both architectures, release builds, the `unsafe` review, §5.9's link map | §1 |

## 9. Risks

- **Lock order** across our vnode locks, the VFS's load lock, the teardown locks, range locks,
  page busy and transaction group waits, with C calling back into Rust (`zfs_zget` from the intent
  log). Guard: the orders of §5.1, K5 and rename written down from FreeBSD's before code, `WITNESS`
  on, the identity stress of step 6, pjdfstest's rename groups.
- **Generic rules that differ from ZFS's.** The most likely cause of pjdfstest mismatches. Guard:
  K3 hands the decisions over whole, and pjdfstest's `FreeBSD:ZFS` branches show where ZFS answers
  differently.
- **Faults under the file system's locks.** A copy that faults on a mapping of the file being
  read or written deadlocks the thread. Guard: K6, and its test before ZFS uses it.
- **Module code after unload.** Mounts, vnodes and pagers hold trait objects in module text.
  Guard: K1's pin, K5's dead pager, §1 exit 5.
- **The pager's context.** `zfs_putpages` waits for a transaction group from the page daemon, which
  must still make progress when memory is short. Guard: §5.5's rule, tested under pressure.
- **Untrusted pools.** Guard: §5.6's rule, and pools exchanged both ways.
- **Size.** Behavior from about 17,000 lines of C, and nine kernel changes. Each step ends in
  something shown, so a slip is visible early.

## 10. Decisions asked of the owner

a. **NFSv4 lists on UFS.** K4 needs a test that is not ZFS. FreeBSD's UFS takes `-o nfsv4acls`, and
   `compat-deviations.md` records our refusal of it. Proposed: implement it on UFS, shown by
   FreeBSD's `tests/sys/acl`, which closes that deviation. (pjdfstest's NFSv4 groups run only on
   ZFS, `granular/00.t:9`.)
b. **`.zfs` until Z3.** FreeBSD finds `.zfs` by name even with `snapdir=hidden`. Proposed: it is not
   found until Z3, recorded as a deviation; pjdfstest does not touch it.
c. **Direct I/O.** FreeBSD 15.1 ships `vfs.zfs.dio_enabled=0` (a range-locking issue in
   `zfs_getpages`, `zfs_vnops.c:84-93`), and the tunable is writable. Proposed: writing 1 is refused
   (`EINVAL`) until Z5, recorded as a deviation; at 0, `O_DIRECT` behaves as FreeBSD's does.
d. **The zlib licence** of §2.1.

## 11. Review

An independent agent read the first draft against release/15.1.0's sources and ours and asked for a
revision. Taken in: the generic layer's UFS rules handed to the file system (K3); NFSv4 lists'
test on UFS by `tests/sys/acl` (K4); faults under the file system's locks (K6); module code after
a forced unmount (K1, K5, exit 5); znode identity and lifetime (§5.1); unmount's order (K9); vnode
recycling for the cache (§5.1); putpages' synchronous and asynchronous paths (§5.5); clone across
datasets and the clone flag (K8); `st_dev` and the fsid (K7); the file system setting its own
mount's flags (K1); ACL work moved into steps 6 and 7; `zpool freeze` for the replay image; named
attributes, project-ID `ioctl`s, `posix_fadvise` and `posix_fallocate` (§5.4, §5.9, K3); stack
threshold and timing (§7); delegation kept in Z3; the name cache rule; `xattr_compat`; both
teardown locks; zlib's headers; exit cases for what pjdfstest does not cover (exit 4); the syncer.

## 12. Progress

- **Step 1** (2026-12-14). pjdfstest's results on a new pool are recorded
  (`tests/pjdfstest/freebsd-zfs.txt`, 230 scripts; on FreeBSD's ZFS the NFSv4 `granular` groups
  fail many of their own cases, which is what ours must match). `tests/zfs/capture-z2.sh` made
  the images, listings, traces and access control lists of §3, and ran fsx on a dataset (all
  five runs pass); `tests/corpus/zfs/README.md` lists them. Two things it showed: FreeBSD's ZFS
  gives a new file `UF_ARCHIVE`; `lsextattr` of a FIFO is refused (`EOPNOTSUPP`). Changed from
  §3: the differential scenarios of §1 exit 4 are written with step 10, when the shell cases'
  roots have `zfs.ko` to run them; their FreeBSD side is recorded then.
- **Step 2** (2026-12-14). zlib imported (`contrib/openzfs-abyss/zlib-files.txt`, compiled into
  `zfs.ko` only); `z_compress_level`, `z_uncompress` and zlib's allocator in
  `modules/zfs/src/os/zlib.rs`. The `-kld` cases attach FreeBSD's `gzip` pool: it imports and
  scrubs clean, its streams' sums are FreeBSD's, and the root received again with `gzip-9` and
  without compression sends as FreeBSD's copies do (FreeBSD's differ from each other too, so
  the first form of the test, which expected them equal, was wrong). The other way: with
  `abyss.test.zfs_keep=gzip` the copy our zlib compressed stays on the disk, and FreeBSD imports
  it, scrubs it clean and sends it to the sum of its own copy (`tests/zfs/exchange.sh gzip`;
  under its own pool name, since a stream names its dataset).
- **Step 3** (2026-12-14). K1: `sys/vfs/src/types.rs` holds the types, built in and from modules;
  a mount holds its type (`TypeHold`, dropped after the file system), so `kldunload` is refused
  while any mount of the type remains, for now including one a forced unmount left to an open
  file (on FreeBSD the unload goes ahead there: step 5 ends the `Mount` at a forced unmount);
  `vfs.conflist` and `getvfsbyname` list module types with their counts; the old `mount(2)`
  refuses them (`EOPNOTSUPP`, no interface for it); an update goes to the type's own `update`
  first. K2: the exports `ktest_fs` needs. K7: `FileSystem::fsid` gives `f_fsid` and `st_dev`;
  the mount's id stays its key inside the kernel. `f_namemax` comes from `FsStats::namemax`. K9:
  `begin_unmount(force)` before the busy check and `unmount_aborted` when the unmount does not
  happen. `ktest_fs.ko` shows these on both architectures (`tests/user/kld.c`, `fs_module`),
  with exit 5's lifetime cases on it: refusal while mounted or held, eight rounds of load,
  mount, read, unmount and unload leave the heap as it was, and a file whose mount was forced
  away reads `ENXIO`, as FreeBSD's `dead_read` gives (ours gave `EBADF`: fixed for every file
  system, writes too). The reboot case is ZFS's, at step 10.
  `mount -p` lists the module's mount and `modfind` finds its module while loaded, not after.
  Not done from K1's row: `allow.mount.<type>` for a module's type (FreeBSD's `prison_add_vfs`
  makes one when a type marked for jails registers; ours stay the five built in), moved to Z3
  with jails. Found: our `zfs.ko` declares the module `zfs` only, where FreeBSD's also declares
  `zfsctrl`, `zfs_vdev` and `zfs_zvol` (`kldstat -v`); for step 11.
  Open, for step 10: K9's `unmount` after reclaim is still fallible, and UFS's final write can
  fail there, leaving the mount in place with its files gone; FreeBSD's `ffs_unmount` flushes
  before it lets anything go, and fails whole.
- **Step 4** (under way). Ground truth: FreeBSD 15.1 passes `tests/sys/acl` 00 (POSIX lists on
  UFS, 106 commands) and 02 (NFSv4 lists on UFS with `-o nfsv4acls`: `tools-nfs4-psarc`, 187 commands;
  `tools-nfs4` runs only under `vfs.acl_nfs4_old_semantics=1`) whole, run from 15.1's sources on the build server (its tests
  package lacks them; they need perl, which our roots lack, so ours run them the same way).
  pjdfstest's `FreeBSD:ZFS` branches, which `ktest_fs` must be able to answer: the flags
  `chflags` accepts (`chflags/00`, `12`), and append-only files that ZFS lets be renamed,
  removed, truncated and opened with `O_TRUNC` (`rename/06`, `07`, `unlink/09`, `10`,
  `rmdir/09`, `10`, `truncate/08`, `ftruncate/08`, `open/11`), plus the flag groups of `chmod/08`,
  `chown/08`, `link/12`, `13`, `mkdir/08`, `mkfifo/10`, `open/09`, `10`, `rename/08`,
  `symlink/09`. Search permission: our lockless walk serves only the superuser, and the locked
  walk's check goes through `acl::access`, which a file system that checks access answers, so
  a deny entry on a directory cannot be passed by. For step 6: FreeBSD's ZFS sets `st_dev` by
  `vn_fsid`, `(u32)f_fsid[1] << 32 | (u32)f_fsid[0]`, unsigned, and `f_fsid` from the dataset's
  `fsid_guid` (`zfs_vfsops.c:1264`); the capture's `pop` section is to record both for a dataset.
  K3 is in two parts. (a) The node operations take the caller's credential, with no change
  in behaviour. (b) `FileSystem::decides`, under which `vfs::ops` keeps only the structural
  rules; `Node::access` answers access (`VOP_ACCESSX`); `SetAttr::now` carries
  `VA_UTIMES_NULL`; nullfs decides when the file system below does and then passes the caller's
  credential down (`null_bypass`). pjdfstest on tmpfs and UFS before and after: the same counts
  as FreeBSD's, with the one known difference (`chflags/09`). `ktest_fs` decides as ZFS does
  for `unlink/09`: an append-only file goes, directly and through nullfs, where tmpfs refuses
  it. Not yet: K3's `read`, `write`, `deallocate`, `readdir`, `open`,
  `close`, `advise`, `ioctl` and `allocate` hooks, which come with the steps that use them (5, 7
  and 9).
  K4: `sys/vfs/src/acl_nfs4.rs` holds the rules (`acl_nfs4_check`, the trivial list, a mode to a
  list and back, inheritance, `vaccess_acl_nfs4` with FreeBSD's `VOP_ACCESSX` masks), with host
  tests against `tools-nfs4-psarc.test`'s expected listings; `vfs::acl` stores a whole `struct
  acl` in `nfs4.acl` as UFS does, and the generic layer follows UFS's rules on an NFSv4 mount:
  `ufs_delete_denied` for removal and rename, `VAPPEND` to add a directory, `VWRITE_ACL`,
  `VWRITE_OWNER`, `VWRITE_ATTRIBUTES` and `VADMIN` in place of ownership in `setattr`, the list
  rewritten after a `chmod`, inheritance at creation. UFS mounts with `nfsv4acls`; `_PC_ACL_NFS4`
  answers 1; `vfs.acl_nfs4_old_semantics` exists (0 only, a recorded deviation), which test 02
  reads to choose its file. kyua's packages gain Perl, so `sys/acl` runs: 00 and 02 pass in
  bhyve, as on FreeBSD; 01, 03 and 04 wait for ZFS (step 8). Through nullfs the list calls go
  to the file system below, as `null_bypass` takes `VOP_GETACL`, `VOP_SETACL` and
  `VOP_ACLCHECK` there, and only that file system inherits and rewrites lists (a `kld` case:
  set, read and inherit through a null mount over an `nfsv4acls` UFS). Rename checks the
  target directory's `VWRITE` (with `VAPPEND` for a directory) before `ufs_delete_denied`, and
  a directory moving to a new parent needs `VWRITE` on itself, on every kind of list.
  pjdfstest gains a third run, UFS on a memory disk mounted with `nfsv4acls`, recorded on
  FreeBSD too: its scripts work as other users, so it holds the rules past root's privileges
  (`granular`, which tests the lists themselves, runs only on ZFS). On FreeBSD a device cannot be made there (UFS keeps no extended attributes on a device's
  inode, so `ufs_makeinode` cannot store the inherited list), which whole blocks of its
  `chflags`, `chmod` and `chown` scripts show; ours refuses the same way, before the entry is
  made. Still different: a new file whose inherited list finds no space stays, with the error,
  where `ufs_makeinode` stores the list before the entry and frees the inode.
  Open, for later steps: `Node::attr` takes no credential and cannot fail, where ZFS's
  `zfs_getattr` checks `ACE_READ_ATTRIBUTES` for a non-owner on a non-trivial list (step 6);
  for a file system that decides, rename's `ENOTEMPTY` is still the generic layer's, ahead of
  the file system's access check, where ZFS checks access first (pjdfstest at step 7 may show
  the order); and with Perl in kyua's packages, the next full suite runs the other tests Perl
  gates (step 11).
- **Step 5, plan** (2026-12-14). What there is: each file system makes its own VM object and
  pager (`RegularNode::object`, `vm::object::Pager`); `read` and `write` copy through that
  object's pages (`vfs::pagecache`); a fault fills with no VM lock held and calls the pager
  directly, never the vnode; reclaim drops the node but the doomed vnode keeps its `Arc<Mount>`,
  and the `Mount` owns the file system and its `TypeHold`; `Mount::fs()` lends a plain reference;
  `copy_file_range` is a generic loop and ignores `COPY_FILE_RANGE_CLONE`. In four parts:
  (a) A forced unmount ends the `Mount`'s file system (`delmntque`, `vfs_mount_destroy`):
  `Mount::fs()` lends through a count (FreeBSD's `vfs_busy`); a forced unmount, after reclaiming
  every vnode, waits for the count to drain, then drops the file system and its `TypeHold` and
  answers later calls with a dead file system (`dead_vnodeops`' errors). At reclaim the object's
  pager becomes a dead pager after its write-backs drain, and the old pager is dropped once no
  fill holds it. FreeBSD's answers, recorded on 15.1 for UFS and ZFS
  (`tests/corpus/zfs/z2/doomed/`): `fstat`, `fstatfs`, `lseek`, `ftruncate` give `EBADF`;
  `read`, `write` `ENXIO`; `msync`, `fsync` succeed; the mapping is memory: resident pages go
  (ZFS keeps one dirtied through the mapping), everything reads zero, stores stay, no signal;
  `mmap` again `ENOENT`. Split in two: (a1) the count, the dead file system and the unload, with
  no mapping (`fs_module`'s unload after a forced unmount then succeeds); (a2) the dead pager,
  after (b) gives `ktest_fs` a pager. Module code must not run after the `TypeHold` drops: the
  old pager's drop and in-flight fills are drained first, and `RegularNode::resident` (a
  `'static` slice the kernel caches by node forever) is refused for a module's types.
  (b) K5: `Object` gains copies to and from resident pages that create none (`mappedread`,
  `update_pages`), purges and size changes for a file system's own pager. `ktest_fs` gains a
  read-write file whose data is its own buffer, behind a lock held across the copy in `read`
  and `write` and taken by its pager (`zfs_read`, `zfs_write`, `zfs_getpages`), with a
  slow-pager switch; FreeBSD's `fsx` with mapping runs on it under a small memory.
  (c) K6: `write(fd, mmap(fd))` on that file deadlocks first (shown before the fix); then
  `vn_io_fault`: a file system that opts in gets its user pages faulted in and held before the
  call, and copies that do not fault.
  (d) K8: `copy_file_range` goes to the file system when both mounts are of its type;
  `COPY_FILE_RANGE_CLONE` is refused by the generic copy (`EOPNOTSUPP`); `_PC_CLONE_BLKSIZE`
  comes from the file system.
- **Step 5 (a1)** (2026-12-14). A module's mount keeps its file system and its type's hold in
  one `Arc` that `Mount::fs` lends (`FsRef`, FreeBSD's `mnt_ref`); every unmount ends the mount
  (`Mount::end`, `vfs_mount_destroy`): the `Arc` is taken out, its loans drain, and the file
  system goes, then the hold, so the module unloads though a forced unmount left a file open.
  Later calls meet a dead file system. A built-in type's mount lends a plain reference, so the
  built-in file systems' paths pay nothing. `Vnode::resident` refuses a module's files, whose
  contents the kernel would keep a pager over for good. `fs_module` now unloads after the
  forced unmount, and the open file answers FreeBSD's `ENXIO` and `EBADF`.
- **Step 5 (b), (c), (d)** (2026-12-14). K2: `vfs::page_ops` gives modules the kernel's page
  operations. K5 (b): `ktest_fs`'s `data` keeps its bytes in the mount's buffer behind a lock
  held across the copy in `read` and `write`; `read` takes resident pages first (`mappedread`),
  `write` and its own copy refresh them (`update_pages`), its pager fills and writes back under
  the same lock, and the mount option `slow` slows the pager. FreeBSD's fsx with mapping passes
  on it, with either pager, on both architectures. K6 (c): shown first, the `kld` case
  `fs_module_own_mapping` deadlocked (WITNESS: `ktestfs data` taken while held); then
  `FileSystem::no_fault_io` (`MNTK_NO_IOPF`, cached by the mount) has `Vnode::read_at` and
  `write_at` run the transfer with copies that do not fault (`Uio::set_no_fault`: a page at a
  time in a critical section, where the fault handler resolves nothing), and where one would,
  bring the page in with no file system lock held (`Uio::prefault`) and go on from there
  (`vn_io_fault`); a write from the file's own mapping and a read into it now finish. K8 (d):
  `copy_file_range` goes to the file system when both files' lowest vnodes are of one type
  (`FileSystem::copy_file_range`, `None` for the generic copy), the generic copy refuses
  `COPY_FILE_RANGE_CLONE` with `EOPNOTSUPP` and clamps the length to the largest offset as
  FreeBSD's does; `ktest_fs` clones within `data` and answers `_PC_CLONE_BLKSIZE` 4096, tmpfs
  refuses the clone and answers 0. Left for (a2), with step 6's pager: the dead pager at
  reclaim, its drain, and the exit-5 case with a mapping (`tests/corpus/zfs/z2/doomed/`); also
  K5's still open items: a `Sleepable` handed to pagers, a pager write that leaves pages dirty
  without error and one that completes later, fsx under a small memory. The aarch64 hang in a
  bus test seen meanwhile is explained in the next entry.
- **Step 5 (a2), and K6 and K8 made FreeBSD's** (2026-12-14).
  - (a2): shown first, a file left mapped across a forced unmount and the module's unload
    took the kernel down at the next touch (the object's pager was the module's code).
    `vfs::pager::Detachable`, kernel code, now stands between an object and a module's pager;
    the file system makes the object through it, and at reclaim (`vgone`) writes the pages back
    (`vinvalbuf(V_SAVE)`), takes the pager back once no call is inside it, drops it in the
    module, and gives up the resident pages. The mapping is plain memory then, reading zero,
    keeping stores, with no signal, and the file answers `ENXIO`: FreeBSD's answer for UFS
    (`tests/corpus/zfs/z2/doomed/`), now the `kld` case `fs_module_doomed_mapping`. Not yet
    ZFS's, which keeps a page dirtied through the mapping: see "the dead pager" below. A mapping
    keeps a use of its vnode (`crate::fs::mapped`), so reclaim reaches a mapped file only by a
    forced unmount; the `kinfo` notes hold the mount weakly.
  - K6, the range lock: `vn_io_fault` holds the vnode's range lock (`kern_rangelock.c`) across
    a transfer's pieces, and ours had none. `vfs::rangelock` (requests granted in the order they
    came; readers share, writers exclude overlaps), a vnode's made at first use, is taken by
    `read`, `write`, `pread` and `pwrite` where the file system asks for transfers that do not
    fault, all of the file for an appender, which finds the end under it. The `kld` case
    `fs_module_appenders` (two appenders, records three pieces long) tears a record without it.
  - K6, the pieces: FreeBSD 15.1's answer for a transfer whose buffer stops being mapped partway
    is `EFAULT`, a write leaving the file as it was, on UFS and ZFS alike
    (`tests/corpus/zfs/z2/partial/`); ours counted what moved. `io_fault` now follows
    `vn_io_fault1`: a read tries the whole transfer first; then, and for a write from the
    start (FreeBSD's first try at a write is put back, `IO_UNIT`), it goes at most
    `io_hold_cnt` pages of one buffer at a time, their pages brought in before the piece
    (`Uio::prefault` over the piece, skipping what is mapped), a page that cannot be had
    failing the piece with nothing of it moved. `files` (tmpfs, also run on FreeBSD) and `kld`
    (`ktest_fs`) check it.
  - K8: the hook takes both credentials and is called with both ranges range-locked
    (`kern_copy_file_range`'s loop: the output's, then a try at the input's, or the other way
    round) and both offsets held (`foffset_lock_pair`, which ours did not hold), the length cut
    to `RLIMIT_FSIZE` first (the file systems' `vn_rlimit_fsizex`), and inotify told after
    (`vop_copy_file_range_post`). The generic copy now writes as `write` does: it skipped
    `RLIMIT_FSIZE` and the clearing of set-id bits before. The credentials are both the
    caller's: our files keep no credential of their opener (`f_cred`); open, for step 7.
  - The aarch64 hang: 2882338817 is `0xabcd0001`, what the test bus's devices write to their
    pages. The bus tests freed those pages but left their test buses in the tree, detached;
    the user tests later add drivers, a driver added probes what has none (as FreeBSD's
    `devclass_driver_added`), and the old buses attached again and wrote to the freed pages,
    on every run, once onto a device gate's counts. The tests now delete their buses
    (`device_delete_child`) before the pages go.
- **Step 5, memory pressure** (2026-12-14). The `kld` case `fs_module_pages_pressed`, in the small
  guest (`x86_64-kld-lowmem`): fsx with mapping on `ktest_fs`'s `data` while hogs, one after
  another, take memory until the kernel (no swap) kills them; fsx passes, the page daemon works
  meanwhile (`v_pdpages` rises). A release build needed the vm calls the pager uses named in the
  kernel's export table, and two stand-ins (reviewed). Found on the way: `v_free_count` counts
  the kernel zone, open and listed in `compat-deviations.md`. K5's two remaining items move to step 9,
  where ZFS's pager needs them and shows them: a `Sleepable` handed to pagers, and pager writes
  that leave pages dirty (over quota) or complete when the intent log commits.
- **Step 5, the dead pager made FreeBSD's** (2026-12-14). FreeBSD's reclaim writes a vnode's
  pages back and then removes only the clean ones (`vinvalbuf(V_SAVE)`, `bufobj_invalbuf`'s
  `OBJPR_CLEANONLY`), and its dead pager answers a write-back `VM_PAGER_AGAIN`, so a page whose
  writing failed stays dirty, resident and mapped: that is why ZFS, whose writes fail while it
  is torn down, keeps a page dirtied through the mapping (`'w'` in
  `tests/corpus/zfs/z2/doomed/zfs.txt`) where UFS reads zero. Ours gave up every page and let
  write-backs go. Now `Object::remove_clean` removes only clean pages and `Detachable` fails
  write-backs after the detach. A page held dirty for a writable mapping was not cleaned by a
  write-back at all, so reclaim first takes write access from the mappings
  (`Object::remove_write`, `vm_object_page_clean`'s `pmap_remove_write`). The `kld` case
  `fs_module_doomed_mapping` runs FreeBSD's probe both ways: pages read before, never touched and
  stored to before all read zero, as on UFS, and with `ktest_fs`'s `failputs` (write-backs fail,
  as ZFS's), the stored page keeps its `'w'`, as on ZFS. The pagers now count what they fill
  and write back (`v_vnodein`, `v_vnodepgsin`, `v_vnodeout`, `v_vnodepgsout`, which read 0
  before), and `fs_module_pages_pressed` checks that the page daemon took the file's pages:
  fsx without the hogs fills 35,278 pages, the same on every run, and 35,473 to 35,519 with them.
- **Step 6.1, the mount** (2026-12-15). `modules/zfs/src/zpl`: the `zfs` type, registered at load
  (`VFCF_DELEGADMIN | VFCF_JAIL | VFCF_FILEREVINC`, as FreeBSD's) and refused at unload while a
  dataset is mounted; `zfs_mount` and `zfs_domount` (the file system ID and `f_iosize` as
  FreeBSD's, `MNT_LOCAL | MNT_NFS4ACLS`), `zfsvfs_create`, `zfsvfs_create_impl`, `zfsvfs_init`,
  `zfsvfs_setup`, the property callbacks (which set the mount's flags once the VFS has the mount,
  through the new `FileSystem::mounted`), `zfs_statfs`, `zfs_umount` and `zfsvfs_teardown`, and
  `zfs_vfs_ref`, `held` and `rele`, which hold a mount against its unmount as `vfs_busy` does.
  `sys.rs` mirrors `zfsvfs_t` and `znode_t`; it and `os_layer.c` assert the same offsets, sizes
  and constants. A znode is made when the VFS loads a file (`zfs_znode_alloc`, in one
  allocation with the placeholder vnode) and freed at reclaim; names, entries and data are 6.2
  to 6.4. Until step 7, every mount is read-only (`EOPNOTSUPP` for read-write) and one whose
  intent log needs replay on a writable pool is refused (`EOPNOTSUPP`); on a read-only pool
  nothing is replayed, as on FreeBSD. The `kld` case `zfs_mounts`: FreeBSD's populated pool,
  imported read-only and writable, and its replay pool imported read-only, mount; `statfs`,
  `stat` of the root and `mount -p`'s line are FreeBSD's
  (`tests/corpus/zfs/z2/trace/mount-p-readonly.txt`), an unload is refused while mounted, and
  the replay pool on a writable import is refused. With `zfsvfs_create` the layer's, a control
  request on an unmounted dataset makes its own `zfsvfs_t` (`zfsvfs_hold`), so `zfs set
  userquota@` now works as on FreeBSD where Z1 refused it.
  The `unsafe` review found that a mount its type made but the VFS did not attach was dropped
  without an unmount (a ZFS dataset left owned, its callbacks registered). The VFS now unmounts
  it as FreeBSD's `vfs_domount_first` does (`Namespace::abandon`). On the way, UFS's `acls` and
  `nfsv4acls` follow `ffs_mount` and `ffs_mountfs`: both options are refused before the disk is
  touched, and the superblock's ACL flags win over the options with FreeBSD's warning, where
  ours refused the mount after making it.
- **Steps 6.2 and 6.3, names, entries and links** (2026-12-15). `lookup` is `zfs_lookup`'s
  match (`zfs_dirent_lookup`'s match type, `zfs_match_find`, `EILSEQ` for a name that is not
  UTF-8 where `utf8only` is set); `readdir` is `zfs_readdir`'s walk (`.`, `..`, the ZAP from a
  serialized cursor, each entry's offset the cursor after it, its type the entry's); `readlink`
  is `zfs_readlink` (the system attribute, or the old layout's bonus or block). They are
  `os_layer.c`'s, over FreeBSD's code, and the porting layer's `zfs_uiomove`, `zfs_uiocopy`
  and `zfs_uioskip` now move kernel-space transfers (`spl/src/uio.rs`). `pathconf` gains a
  per-file answer (`Node::pathconf`, `VOP_PATHCONF`'s place) for ZFS's `_PC_MIN_HOLE_SIZE`,
  and ZFS answers `_PC_HAS_HIDDENSYSTEM`, `_PC_CLONE_BLKSIZE` and `_PC_CASE_INSENSITIVE` as
  FreeBSD's. `.zfs` is neither found nor listed, nor counted in the root's links, as FreeBSD's
  `zfs_show_ctldir` says while `z_ctldir` is not made (Z3). The `kld` case `zfs_listing` mounts
  FreeBSD's populated pool with its two datasets over their directories, as FreeBSD listed it:
  `ls -loR` matches `abz2pop-listing.txt` (owners by number, there being no password file; times
  in the capture machine's zone, US Central; the `+` of a file with a list and `ls`'s complaint
  that it cannot read one masked until step 8), and every `pathconf` name of the listing's
  `getconf -a` matches. The C's `zfs_zget` is written when a caller of it is (the access checks
  of extended attribute files, step 6.5, and writing).
- **Step 6.4, reads and mapped reads** (2026-12-15). `read` is `zfs_read` over the VFS's
  transfer: the porting layer's `struct uio` gains `uio_abyss`, and a user-space move
  (`zfs_uiomove`, `zfs_uio_fault_move`) goes through it to `Uio::copy_out` or `copy_in`, a copy
  that stops short answering `EFAULT` as `vn_io_fault_uiomove` does, which the VFS's `io_fault`
  takes up. ZFS asks for that (`no_fault_io`, `zfs_domount`'s `MNTK_NO_IOPF`). A file's VM
  object is made at the first need through the kernel's `Detachable`; its pager is
  `zfs_getpages` (the range lock over the blocks, read as reader, taken again if the block size
  changed; the exact bytes from the cache, zeros past the end; a whole record per fill, as its
  read-ahead), and reclaim takes the pager back and gives the clean pages up, as for
  `ktest_fs`. FreeBSD's `zfs_getpages` tries the range lock first and lets the pages' busy go
  before waiting, against `update_pages`; with no writer on a read-only mount the wait is taken
  outright, for step 7 to settle (K5's order). `vn_has_cached_data` asks the object for
  resident pages, and `mappedread` copies those from the pages, the rest from the cache. The
  pager's size is the file's when the object was made: step 7 sets it as `vnode_pager_setsize`.
  `zfs_uiocopy` of a user-space transfer (`zfs_write`'s) is refused until step 7 gives `Uio` a
  copy that leaves it as it was. `mappedread_sf` stays out, as in FreeBSD's build: its
  `#ifdef UIO_NOCOPY` is false there too (`UIO_NOCOPY` is an enumerator). With direct I/O off
  (§10 c), `O_DIRECT` changes nothing a read returns; `RegularNode::read` carries no I/O flags
  yet, so it does not reach `zfs_read` as `DMU_UNCACHEDIO`: for step 7, with K3's flags. The
  `kld` case sums each of the listing's twelve files, read in pieces of odd sizes and then
  mapped, against its `sha256` (FreeBSD's `sha256c.c` in `tests/user/lib`, the sysroot having
  no `libmd`): the `gz` dataset's files are the `gzip` exit item. It also reads into a private
  mapping of the file itself, and leaves a mapping across a forced unmount and the pool's
  export, which then reads zeros with no signal. Stack marks (debug builds, bytes of 16,384;
  the rule is 12,288): lookup 6,992 on aarch64; `readdir` 6,368; `readlink` 3,136; `read`
  7,696 on aarch64 and 6,272 on x86_64; a page fill 5,296 and 3,920. The deepest call
  is still the pool import, `ioctl 0x2`, at 11,392 on aarch64.
- **Step 6.5, access** (2026-12-15). ZFS decides (`FileSystem::decides`, K3), and a znode's
  `access` is FreeBSD's chain: `vop_stdaccessx`'s `vfs_unixify_accmode`, then
  `zfs_freebsd_access` (the search fast path on `ZFS_NO_EXECS_DENIED`, the portable `zfs_access`
  for `VREAD`, `VWRITE`, `VEXEC` and `VAPPEND`, `vaccess` for `VADMIN`, and no execution of a
  file without an execute bit, even for the superuser). `zfs_zaccess` and `zfs_zaccess_rwx`
  are Rust (`zpl/acl.rs`) under the C's names, so the portable callers reach them: the dataset
  check, the DOS read-only flag, the walk of the stored list (`zfs_zaccess_aces_check`, with the
  compiled `zfs_fuid_map_id` and `zfs_groupmember`), then the privileges of `spl_policy.c` for
  what it did not grant. The list is read in both stored forms (a system-attribute znode's
  `DACL_ACES`; an old znode's `ZNODE_ACL`, inline or external, with version 0's `ace_t`), parsed
  into entries that stop where one would run past the bytes, and kept in the `ZBox`; the C's
  `z_acl_cached` stays null, which step 7's callers in the C (`zfs_sa_upgrade` through
  `zfs_acl_node_read` and `zfs_acl_data_locator`) will need answered in the C's layout. Where
  FreeBSD VERIFYs that a znode lacking its `ZNODE_ACL` attribute became a system-attribute one,
  a damaged pool answers `EIO`. The attribute directory's branch of `zfs_zaccess` follows a
  named-attribute lookup (`V_NAMEDATTR`), which nothing here makes: every extended attribute's
  znode takes the early return, as FreeBSD's does without that flag, and `zfs_zget` waits for a
  caller. `vfs.zfs.super_owner` is not offered: its default, off, is what `secpolicy_fs_owner`
  answers. Open (K3): FreeBSD's `zfs_getattr` checks `ACE_READ_ATTRIBUTES` for a caller who is
  not the owner when the list is not trivial; `Node::attr` takes no credential and cannot fail,
  so that check waits for K3's credential-taking `attr` (no list in the corpus denies it).
  `getacl`, and with it the `+` of `ls -l`, stays step 8. The build server being unreachable,
  the `kld` case checks only the answers the corpus's `getfacl` section and the modes settle,
  as root, nobody and a member of wheel, and a stranger: the superuser cannot execute a file
  with no execute bit, nobody may read `dir` but not search it, wheel searches it and
  `dir/sub` (nobody's, 0750), writes answer `EROFS`. FreeBSD's own answers for the lists that
  differ from their modes (`random`'s and `text`'s entries) need the server: for step 8, with
  `getacl`.
  The review (Claude Sonnet 5.5, reading d281e8e8) found no wrong answer; its fixes: the
  slot accessor is `unsafe`, a losing reader's list is dropped after the lock, any version but
  1 is read as version 0 (`zfs_acl_alloc`'s choice), `zfs_zaccess_rwx` takes `mode_t` as
  16 bits, and an old znode's stored size is bounded before the allocation. The `ZBox` list
  is never invalidated: step 7 clears it wherever FreeBSD replaces or frees `z_acl_cached`
  (`zfs_aclset_common`, `zfs_rezget`, chmod and setacl).
- **Step 6.6, identity under recycling** (2026-12-15). `zfs_prune_task` is registered with
  `arc_add_prune_callback` at `zfs_init` and taken away at `zfs_fini`, as FreeBSD's is
  (`zpl/prune.rs`): one prune at a time (`zfs_vnlru_lock`, a mutex below the vnodes' level),
  each of ZFS's mounts giving up its longest unused vnodes in proportion to how many it has,
  where FreeBSD's `vnlru_free_vfsops` takes the longest unused of all of them. The `kld` case
  sets `kern.maxvnodes` to 1, so the kernel's reclaimer prunes the mount every second, while
  eight processes look up, read, list and read links for four seconds: every answer is the one
  before (inode, device, size, links, the first bytes, the link's target), and the debug build's
  witness reports nothing. A probe counted 42 znode reclaims in that window on x86_64. The
  cache's own call for vnodes back is not driven by a test: it needs metadata pressure the
  corpus pool cannot make, and it reaches the same `Mount::prune`. The intent log's `zfs_zget`
  (replay, `zfs_get_data`) has no caller on a read-only mount: its stress joins step 7, with
  the write path that calls it.
- **Step 7's plan** (2026-12-15, before code). Sub-steps, each with ground truth already in the
  tree: 7.1 K3's write (`RegularNode::write_with`: the credential and FreeBSD's `IO_APPEND`,
  `IO_SYNC`, `IO_DIRECT`, `IO_NDELAY` as `zfs_freebsd_write`'s `ioflags` maps them), a read-write
  mount, `zfs_write` and `zfs_fsync` (with `zfs_zget` for `zfs_get_data`), the user-space
  `zfs_uiocopy` and `zfs_uioskip`, `update_pages`, `zfs_tstamp_update_setup`,
  `zfs_grow_blocksize`, `zfs_znode_update_vfs`; 7.2 `zfs_create`, `zfs_mkdir`, `zfs_symlink`,
  `zfs_link` with `zfs_acl_ids_create` and inheritance (the corpus's `aclinherit-*`); 7.3
  `zfs_remove`, `zfs_rmdir`, the unlinked set and its drain, inactive and `zfs_rmnode`; 7.4
  `zfs_rename` (its lock order written from `zfs_rename_` first); 7.5 `zfs_setattr`, file
  flags, `chmod` (the kept list cleared wherever FreeBSD replaces `z_acl_cached`); 7.6 the
  replay image (`abz2zil`) and the intent log's `zfs_zget` stress; 7.7 pjdfstest without the
  `granular` groups against `tests/pjdfstest/freebsd-zfs.txt`. Stack marks as each path opens.
  Each of the replayed operations (`zfs_create` ... `zfs_setattr`, `zfs_space`,
  `zfs_write_simple`) is written once, under its C name and FreeBSD's signature, as
  `zfs_replay.c` calls it; the node traits call the same functions. `zfs_acl_t` and
  `zfs_acl_ids_t` stay Rust: the compiled C reads `zfs_acl_t` only through `z_acl_cached`
  (`zfs_sa_upgrade`, `sa_add_projid`), and `zfs_log_create` takes the C's FUID list and a
  null `vsecattr_t`, as FreeBSD's creates pass. With `z_acl_cached` null, `zfs_sa_upgrade`
  returns at once (`zfs_sa.c:327`): a znode of a pre-system-attribute layout is not upgraded on
  write, as FreeBSD's would be (a recorded deviation; FreeBSD 15's pools have none).
  `sa_add_projid`'s read of the list comes with project IDs (step 10).
- **Step 7.1, writing** (2026-12-15). K3's write: `RegularNode::write_with` (default:
  `write`) takes the writer's credential and FreeBSD's I/O flags, `vn_write`'s
  (`IO_APPEND`, `IO_NDELAY`, and `get_write_ioflag`'s `IO_DIRECT`, `IO_SYNC` for `O_FSYNC` or a
  synchronous mount, `IO_SYNC | IO_DATASYNC` for `O_DSYNC`); nullfs passes them down. The
  generic layer keeps the offset, the appender's end and the `RLIMIT_FSIZE` cut, as `vn_write`
  does before `VOP_WRITE`, so ZFS's `vn_rlimit_fsize` finds nothing left to refuse. `Uio` gains
  `mark`, `restore` and `unmark`, so `zfs_uiocopy` copies from user space and leaves the
  transfer where it was until `zfs_uioskip` takes the bytes, as FreeBSD's copy from a clone
  does; a copy that stops short goes back at once, and one `zfs_write` never takes (its error
  paths) goes back when it returns. File systems now stamp to the microsecond, FreeBSD's
  default `vfs.timestamp_precision` (`TSP_USEC`; the VFS's clock had nanoseconds, for every
  file system). A read-write mount is made, with `zfsvfs_setup`'s check of the encryption
  version (`EROFS`) and its read-write bookkeeping; the unlinked set's drain waits for
  `zfs_rmnode` (7.3), as FreeBSD's is asynchronous anyway. `zfs_write` and `zfs_fsync` run as
  FreeBSD's, with `update_pages` (resident pages refreshed under the range lock, as K5's
  `ktest_fs` model does: their dirty bits and write mappings are left, which the pager's later
  write of the same bytes makes no difference to), `zfs_znode_update_vfs` (the pager's size,
  and on shrinking its pages freed and the last one's tail zeroed), `zfs_tstamp_update_setup`,
  `zfs_grow_blocksize`, `zfs_is_readonly`, and `zfs_zget` for the C, which finds the vnode with
  `Mount::vget` (the load lock before `ZFS_OBJ_HOLD`, as §5.1 has it) and the znode through the
  attribute handle's user pointer, holding a use of the vnode that `zrele` and
  `zfs_zrele_async` (on the pool's release queue) drop, so a last release runs `inactive`. As
  FreeBSD's `insmntque`, a new vnode is refused (`EBUSY`) on a mount being unmounted once its
  vnodes are gone or when forced, so teardown's `zil_close` skips the record whose data the
  transaction group has. The `kld` case writes FreeBSD's pool, imported writable: across a
  record's end under a shared mapping (the mapping sees it), past the end, appended,
  synchronously, into an empty file whose block grows; `fsync`; and the pool imported again
  read-only reads all of it back. Stack marks (x86_64, debug): write 6,512, fsync 2,912.
- **Step 7.1's review** (2026-12-15; docs/UNSAFE-REVIEW.md). `VnodeUse`'s drop stand-in dropped
  the vnode's `Arc` twice; its body is now `VnodeUse::release`, called once. `zfs_zget` reached
  the VFS load, which entered the file system again (a deadlock against an unmount waiting to
  enter, and an inversion with the load lock): a file system's `load_guard` now enters before
  the load lock, and an entered caller uses `Mount::vget_entered`. `zfs_zget` is FreeBSD's
  loop: the znode is read from the object's handle under its hold; a doomed vnode is retried
  unless the calling thread holds it exclusively (`Vnode::is_write_mine`, `VOP_ISLOCKED`), as
  FreeBSD returns it only then; an unlinked znode is `ENOENT`. The `RLIMIT_FSIZE` refusal moved
  into ZFS, as FreeBSD's `vn_rlimit_fsize` refuses a whole write (`EFBIG` and `SIGXFSZ`) where
  UFS's and tmpfs's `vn_rlimit_fsizex` cut it: a file system that limits its own writes says
  so (`FileSystem::limits_writes`, nullfs's from below), and the generic layer then leaves the
  cut to it. The `kld` case checks the refusal (derived from FreeBSD's source, not captured).
  `copy_file_range`'s pair of offset locks (`foffset_lock_pair`, since step 5) is marked as
  such for witness.
- **Step 7.2, names made** (2026-12-15). `zfs_create`, `zfs_mkdir`, `zfs_symlink` and
  `zfs_link` are written in Rust (zpl/dir.rs) under their C names and FreeBSD's signatures,
  in FreeBSD's order of checks, with `zfs_mknode`, `zfs_link_create`, `zfs_dirent_lookup`'s
  `ZNEW` (`.`, `..` and the root's `.zfs` are `EEXIST`, FreeBSD's control directory being always
  there) and `zfs_znode_delete`; the porting layer's refusals of the four go. zpl/aclset.rs has
  `zfs_acl_ids_create` (the creator's owner, the directory's group unless one asked for is
  allowed, the set-group-ID bit as FreeBSD's `secpolicy_vnode_setids_setgids` decides, and no
  sticky bit, which `secpolicy_vnode_stky_modify` refuses everyone), `zfs_acl_inherit` under
  each `aclinherit`, `zfs_acl_chmod`, `zfs_mode_compute` and `zfs_aclset_common` (the
  system-attribute layout and the old one, inline or in its own object); the list read from a
  directory keeps its version and object entries' GUIDs. A new znode gets its vnode after its
  transaction commits: marked as made under its object's hold, it is taken by the first load
  of its object, the creator's (`Mount::vget_entered`) or a concurrent one's, so the VFS's load
  lock is never wanted under `ZFS_OBJ_HOLD` (§5.1), and a load that comes before the commit
  waits as for a reclaim. The node's `create` returns no node, and the VFS finds the vnode in its
  table. The `kld` case makes, in FreeBSD's `dir` (an inheritable `everyone@` read entry), a
  file and a directory as FreeBSD made `dir/inherited` and `dir/inheriteddir`, a file made
  0600 and a fifo made 0640 that come out 0644 (`zfs_mode_compute` of the inherited entry;
  derived from source, not captured), the same file 0600 again under `aclinherit=discard`, a
  symbolic link, a hard link, and the refusals (`EEXIST`, a directory's hard link `EPERM`);
  the pool imported again read-only has them all. Not yet: the `aclinherit-*` captures
  compare whole lists, which needs `getfacl` (step 8, where they are compared); a list given
  to a create (`vsecattr_t`) and extended attributes in a create (`AT_XVATTR`) come only from
  replay (7.6), and are `EOPNOTSUPP` until then; os/create.rs's root-node template is not yet
  folded into `zfs_mknode` (it shares its `sa_bulk_attr_t` now), left for when the build server
  is back to check `zfs create`'s pools against FreeBSD's again. The review (docs/UNSAFE-REVIEW.md)
  found the object leaked on a late failure in `zfs_mknode`, the made znode touched after
  another load could have taken it, and `zfs_acl_inherit`'s `aclmode=restricted` rule missing;
  all fixed. Stack marks (debug): create 5,280 and link 3,168 on x86_64, 6,992 and 4,216 on aarch64.
- **Step 7.3, names removed** (2026-12-15). `zfs_remove` and `zfs_rmdir` are written in
  Rust (zpl/unlink.rs) under their C names (replay finds the file by name, as
  `zfs_lookup_internal` does) and as the node operations (`zfs_remove_`, `zfs_rmdir_`), with
  `zfs_link_destroy`, `zfs_dropname`'s normalized match, `zfs_zaccess_delete` with
  `zfs_delete_final_check` and the sticky rule (acl.rs), the unlinked set
  (`zfs_unlinked_add`), and `zfs_rmnode` run from the vnode's reclaim (`zfs_zinactive`, skipped
  on a read-only mount) with `zfs_purgedir` for an extended attribute directory; the porting
  layer's two refusals go. An unlinked file's pages are not written back at its reclaim
  (`VV_NOSYNC`). The drain (`zfs_unlinked_drain`) runs synchronously at a read-write mount, as
  FreeBSD's `zfsvfs_setup` runs it, from `Zfs::mounted`, the first point `zfs_zget` can reach the
  mount (the mount is not attached yet); step 7.6 puts the replay after it. The drain an
  extended attribute directory queues runs on the pool's release queue, which the teardown
  now waits for at least once. `zfs_zget` keeps taking its use before it reads the znode under
  the object's hold, and lets an unlinked file's use go on the release queue, so its last
  going never frees the file inside the C's caller. The `kld` case removes one of a hard link's
  names, refuses a directory with an entry (`ENOTEMPTY`) then removes it empty, refuses the
  wrong kinds (`ENOTDIR`, `EPERM`), removes a file while open (it reads and writes with no
  links, and the dataset's `nunlinked` count rises at its last close, not before), refuses names
  in a removed directory (`ENOENT`), and mounts a clone of a snapshot taken while that file was
  open, whose drain frees it (`nunlinked` 1); the pool imported again has none of the names.
  Not yet: the sticky rule and the access rules are exercised by pjdfstest (7.7); extended
  attribute directories (`xattr=dir`) come with step 8, which tests `zfs_purgedir`. The review
  (docs/UNSAFE-REVIEW.md) found that the step had moved `zfs_zget`'s use after its unlinked
  check, which let a concurrent unlink and last close free the znode it returned; fixed. Stack
  marks (debug, x86_64): remove 3,904, an unlinked file's free 4,272.
- **Step 7.4, names moved** (2026-12-15). `zfs_rename` is written in Rust (zpl/rename.rs)
  under its C name (replay finds both ends by name, refusing an exchange or a whiteout) and as
  the node operation (`zfs_do_rename_impl`), with `zfs_zaccess_rename` (acl.rs) and
  `zfs_rename_check`, which climbs the target directory's parents under the mount's rename lock;
  FreeBSD's climb has no bound, ours stops at a path's depth (`ELOOP`) so a damaged pool's
  cycle of parents cannot hang it. For a file system that decides, the VFS leaves the
  replaced directory's emptiness (`ENOTEMPTY`, from `zfs_link_destroy`) and the subtree check
  to it, after its access checks, as FreeBSD's ZFS orders them; and for every file system it
  now refuses a directory renamed into itself (`kern_renameat`'s `fvp == tdvp`, `EINVAL`)
  before any of them. The `kld` case renames within a directory, over a file (freed at once:
  the `nunlinked` count), a directory to another parent (both link counts move, `..`
  follows), into its own subtree and into itself (`EINVAL`), over a directory with an entry
  (`ENOTEMPTY`) and then an empty one, and the wrong kinds (`EISDIR`, `ENOTDIR`); the pool
  imported again has them where they went. Open, shared with UFS: a mount point at either end
  is the VFS's `EBUSY`, where FreeBSD's file systems answer `EXDEV` (`kern_renameat` checks
  none). Stack marks (debug): rename 4,512 on x86_64, 5,616 on aarch64 (remove 4,960, an
  unlinked file's free 5,424 there).
- **Step 7.5, attributes changed** (2026-12-15). `zfs_setattr` is written in Rust
  (zpl/setattr.rs) under its C name (replay passes an `xvattr_t`, mirrored and asserted in
  os_layer.c) and as the node operation (`zfs_freebsd_setattr`, which makes `chflags`' flags the
  optional attributes, refusing those ZFS does not keep and, without `PRIV_VFS_SYSFLAGS`, the
  system flags), with `secpolicy_vnode_setattr` and its set-ID rules, `zfs_acl_chmod_setattr`
  and `zfs_acl_chown_setattr` (aclset.rs; the kept list is let go where FreeBSD replaces
  `z_acl_cached`, and read again), `zfs_xvattr_set`, `zfs_setattr_dir` for an extended attribute
  directory's files, and `zfs_freesp` with `zfs_extend`, `zfs_trunc` and `zfs_free_range`;
  `zfs_space` (replay's truncate) comes with it. The pager's size moves and a freed range's
  pages are purged under the range lock, as FreeBSD's `vnode_pager_setsize` and
  `vnode_pager_purge_range` are. A fill that read the file before a write, a truncate or a
  purge changed it no longer puts the old bytes in a page: the pager has a stamp (`Pager::stamp`)
  the change moves first, and the VM reads again when the stamp it took before the fill has
  moved by the time the page goes in (FreeBSD keeps the page busy in the object instead; this
  was open since step 5 for writes). The shim's `ATTR_XVATTR` was Linux's bit, not
  `AT_XVATTR` as FreeBSD's is, so logged creates with optional attributes and replayed records
  read the wrong bit; fixed. In the VFS, `truncate(2)` by path asks a file system that decides
  for write access as `kern_truncate` does (`EISDIR`, then `VOP_ACCESS`), a negative length is
  refused before the lookup for every file system, and a read-only mount's `EROFS` is left to a
  file system that decides (not to a layer over one), which gives it after its own earlier
  refusals. The `kld` case changes a file's mode, owner and times, cuts it with pages resident
  and grows it again (the cut part reads as zeros, mapped and read), has another user's
  truncate, `chmod` and `chown` refused, sets the same flags again (the change time moves),
  refuses a flag ZFS does not keep (`EOPNOTSUPP`) and an immutable file's `chmod` and truncate
  (`EPERM`); the pool imported again keeps all of it. The static asserts caught `TX_SETATTR`
  and `DMU_NEW_OBJECT` written wrong before any run. The review (docs/UNSAFE-REVIEW.md) found
  the owner's access list read after the transaction's assignment (now before, so a failure
  cannot store a new owner with the old mode), `zfs_setattr_dir`'s check of each entry's integer
  (`ENXIO`) missing, and a stale fill's retry with no pause (it yields first now); all fixed.
  Not yet: page write-back for mapped ZFS files (step 9) must take FreeBSD's order against a
  truncate that holds the range lock; `zfs_write_simple` comes with replay (7.6). Stack marks
  (debug): setattr 7,584 on x86_64, 8,528 on aarch64 (a truncate's free).
- **Step 7.6, the intent log replayed** (2026-12-15). A mount replays its dataset's intent
  log as `zfsvfs_setup` does: on a writable pool only, after the unlinked set's drain (from
  `Zfs::mounted`, the first point `zfs_zget` reaches the mount), on a read-only mount too with
  its flag lifted meanwhile, with `z_replay` set and the name cache off; the refusal of step 6
  goes. Every record type was followed from `zfs_replay_vector` to code or an error, macros
  included: the layer gained `zfs_write_simple` (`vn_rdwr`'s write: the kernel's buffer,
  `IO_SYNC`, the kernel's credential), `zfs_setacl` with `zfs_vsec_2_aclp`,
  `zfs_copy_ace_2_fuid` and `zfs_ace_valid` (aclset.rs; step 8's `setfacl` comes to it),
  `zfs_cmpldev` and `zfs_external_acl` under their C names, `IFTOVT`, the FUID table's
  domains (`ksid_lookupdomain`, which any mount of a pool with domains reached), and
  `VOP_UNLOCK` of a created vnode (nothing: the layer's creates return theirs unlocked); each
  was a panic on the pool's own data. `zil_replay` destroys the log however its records end
  (FreeBSD's too), so a log holding a record this layer cannot replay yet is found first
  (`zfs_abyss_zil_unreplayable`, a `zil_parse` over what replay would replay) and its mount
  refused, the log kept: an extended attribute directory's create (`TX_MKXATTR`, step 8), a
  `TX_SETATTR` asking for a project identifier, and a create whose dnode is not one to 32
  slots. `sa_add_projid` rewrites a file's attributes with its list from `z_acl_cached`, which
  stays null here, so it would lose the list (and read it through the unwritten
  `zfs_acl_node_read`): a project identifier added to a file without one is refused
  (`EOPNOTSUPP`), which only another system's log asks for on FreeBSD. Creates take a list (`vsecp`, through
  `zfs_acl_ids_create`) and optional attributes (`secpolicy_xvattr`, then `zfs_xvattr_set` of
  the new file), as replay's `_ACL` and `_ATTR` records give them; `zfs_mkdir` drops a list as
  FreeBSD's does. A replayed record's dnode size outside one to 32 slots is refused
  (`EINVAL`) where FreeBSD's `zfs_mknode` would assert, behind the scan above, which refuses
  the log first (`dnode_try_claim` in `zfs_replay_create` would assert before it). The `kld` case imports FreeBSD's
  replay pool writable, mounts it read-only, and finds its files as FreeBSD's replay left them
  (`ls -loR`, every file's sha256, the times the records carry); a second mount, the log spent,
  finds the same. Replayed writes, truncations and directory changes take the replay's time,
  on FreeBSD too (its capture replayed in the minute it was made, so its listing shows one
  minute throughout). Not yet: the list and the extended attribute the log also set are read
  from step 8; `zfs_zget` under the intent log's own load (`zfs_get_data`) has its stress with
  fsx at step 9. Open, shared with FreeBSD: an export of a read-only pool just after its
  datasets' unmount can answer `EBUSY` (once in the runs): a dataset directory's pool
  reference goes on the eviction queue (`dsl_dir_evict_async`), which `spa_export_common`
  waits for (`spa_evicting_os_wait`) only on a pool that syncs. Open, not the file system's: once in
  the runs (release, aarch64), `zpool list` just after the load exited 0 with nothing on the
  test's pipe where it prints `no pools available` (its `printf`, flushed at exit); the case
  passed on its rerun. With no pools `zpool_do_list` always prints it before returning 0, and
  the test has no signal handler then: a kernel defect (a pipe that loses a writer's last data at
  its exit, or ends a read early), open.
- **Step 8.1, access lists** (2026-12-15). A file system answers the list calls itself through
  three node hooks (`get_acl`, `set_acl`, `check_acl`, sys/vfs/src/node.rs), asked on the
  lowest vnode before the generic code, which keeps UFS's lists in extended attributes; UFS,
  tmpfs and nullfs give none and behave as before. ZFS's are `zfs_freebsd_getacl`,
  `zfs_freebsd_setacl` and `zfs_freebsd_aclcheck` (zpl/aclvop.rs): `zfs_getacl` is written
  under its C name, reached through the common `zfs_getsecattr`, and `acl_from_aces` and
  `aces_from_acl` (spl_acl.c) convert; a set goes through `zfs_setsecattr` to step 7.6's
  `zfs_setacl`, after FreeBSD's checks in its order (only NFSv4 lists, none to delete:
  `EINVAL`; 1 to 1,024 entries, room for six more: `ENOSPC`; `acl_nfs4_check`). A read-only
  mount refuses a change in `zfs_zaccess` (`EROFS`). Where FreeBSD panics on an entry type it
  cannot convert (compound and callback entries, which no FreeBSD system writes), this answers
  `EINVAL`, and the count it returns is the entries written, where FreeBSD's counts object
  entries it leaves out. The `kld` case lists FreeBSD's populated pool with the `+` of every
  file with a list and compares every file's `getfacl -h` with the capture's; replays the log's
  list; sets lists under each `aclmode` and compares them after `chmod` 640 and 755 with what
  FreeBSD gives (`restricted` refusing, `EPERM`), refuses POSIX.1e lists (`EINVAL`), a check
  (`EOPNOTSUPP`) and a delete (`EINVAL`), and finds the list kept on a read-only import, where
  a set is refused (`EROFS`).
- **Step 8.2, extended attributes** (2026-12-15). `zfs_getextattr`, `zfs_setextattr`,
  `zfs_deleteextattr` and `zfs_listextattr` are the node's extended attribute operations
  (zpl/xattr.rs), in both of ZFS's forms: an nvlist in the file's system attributes
  (`xattr=sa`; the common `zfs_sa_get_xattr` and `zfs_sa_set_xattr`) and files in a hidden
  attribute directory (`xattr=dir`, `zfs_get_xattrdir`), with FreeBSD's names (`freebsd:system:`
  for the system namespace, none for the user one under `xattr_compat=1`, and `user.` looked
  for too), its checks in its order, its moves between the forms (a value past 32 KiB goes to
  the directory and removes the other copy; a later one that fits comes back), and a fifo's
  `EOPNOTSUPP`. `zfs_make_xattrdir` is written (dir.rs; `zfs_mknode` takes its `IS_XATTR`), so
  replay's `TX_MKXATTR` is no longer refused. Every call takes the file's attribute lock as a
  writer (FreeBSD reads under a reader): it is what keeps the attribute directory's other
  callers out, whose vnodes are not locked. An attribute named `..` in the directory form
  reaches the file itself, whose data a set truncates and replaces, as on FreeBSD (ruled by the
  owner 2026-12-15; refused before); a delete of `.` or `..` is `EINVAL` (`vfs_lookup`). Where
  FreeBSD differs and would do harm: a change on a pool imported
  read-only, which FreeBSD's system namespace lets through to a transaction group that never
  syncs and an assertion at its log's commit, is `EROFS`; a value's size read from the pool is
  allocated fallibly (`ENOMEM`). The `kld` case reads every path's attributes on FreeBSD's
  pool, in both forms, as its capture script set them (the capture's own `lsextattr` stopped at
  the first fifo); sets, replaces, moves, lists and removes them on both datasets, refuses
  FreeBSD's forbidden names, removes a file with an attribute directory (`zfs_purgedir`), and
  finds them kept on a read-only import, where changes are refused; the replayed log's
  attribute reads. Not yet: a log with `TX_MKXATTR` to replay (FreeBSD's capture has none: the
  next capture adds an `xattr=dir` dataset to its intent log pool), and the attribute
  operations under a credential other than root's (pjdfstest, 7.7). Open, the kernel's: a value
  past 16 MiB is refused by the system call (`MAX_VALUE`), where FreeBSD passes any size to the
  file system through its `uio`.
- **Step 9.1, mapped pages written back** (2026-12-15). The file's pager writes back
  (`zfs_putpages`, the common part in os_layer.c's `zfs_abyss_putpages`): under the blocks'
  range lock, each page is copied again from the file's object and written in one transaction,
  with the times and `TX_WRITE` logged, as FreeBSD copies its busy pages under the lock; the
  VM's own copy, taken before the call, is not written, so a `write` that refreshed a page
  meanwhile (`update_pages`) is not undone, and a page a truncate or a punch cut meanwhile is
  not brought back. Over a block quota, or with no transaction, the pages stay dirty. Reclaim
  writes the pages back with the object still where the pager finds it, until the pager's
  detach has waited out every write-back under way. The node's `seek_extent` is `zfs_holey`, so
  `SEEK_DATA` and `SEEK_HOLE` find ZFS's holes; the VFS pushes the dirty pages before it, and
  `vn_flush_cached_data`, inside `zfs_holey`'s entry of the file system, does nothing: the
  teardown lock, unlike FreeBSD's, does not let a nested reader past a waiting forced unmount
  (`zfs_rewrite`, its other caller, not reached yet, must push its pages first too). The write-back
  used at most 4128 bytes of its caller's stack. Differs from FreeBSD: every put is
  asynchronous; a synchronous one (FreeBSD's `msync(MS_SYNC)` and the vnode's clean) does not
  wait for the intent log at the put, but `fsync` commits it after the VFS pushed the pages, as
  FreeBSD's does; and the put allocates one page (`KM_SLEEP`, before its locks and transaction) and writes page
  by page, so a whole block written through a mapping is read from disk first if not cached
  (FreeBSD's `dmu_write_pages` fills it): the small-memory cases and the speed record look at
  both. The `kld` case writes two
  files through a shared mapping, one `msync`ed, one left to the unmount, and reads both after
  an export and a read-only import; seeks data and holes in FreeBSD's sparse files (the
  expected offsets are ZFS's 128 KiB records, not yet FreeBSD's recorded answers: the next
  capture adds them); and runs FreeBSD's fsx (`-N 20000 -S 7`) on a writable dataset. Not yet:
  the other fsx seeds, the small-memory cases, `sendfile`, block cloning.
- **Step 9.2, block cloning and `sendfile`** (2026-12-15). `copy_file_range` between files of
  one pool, across its datasets too, is `zfs_clone_range` (K8's hook; znode.rs `clone_range`):
  the source's dirty pages pushed first with nothing held, then the source's vnode shared and
  the destination's exclusive (`vfs::vnode::locked_pair`, FreeBSD's `vn_lock_pair`). Where FreeBSD answers `ENOSYS` (a
  range not of whole blocks, another pool, cloning off) the generic copy does it, or
  `COPY_FILE_RANGE_CLONE` is refused (`EOPNOTSUPP`). `zfs_rlimit_fsize` is written. Differs from
  FreeBSD: where the source's pages cannot be pushed the generic copy is used (FreeBSD clones
  without them), and a range past 1 GiB is cloned in pieces, since `update_pages` takes its
  length as an `int`, which one chunk of 16 MiB blocks overflows (FreeBSD's leaves the
  destination's mapped pages stale). A log's `TX_CLONE_RANGE` is checked before it is replayed:
  the record in itself before the mount (which is refused, the log kept), and against its
  file's block size at its turn (`zfs_abyss_replay_clone`), since `dmu_brt_clone` takes its
  count of blocks from the file and only asserts that the record has as many. A byte-swapped one
  is refused. `sendfile` needed nothing: it sends the file's object's pages, filled by
  `zfs_getpages`. The `kld` case clones within a dataset and to another, with a byte stored
  through a mapping and not pushed, over a file that is mapped; finds the blocks shared
  (`bcloneused`), the copies independent and all kept across an export and an import; and sends
  a file to a UNIX and a TCP socket. FreeBSD's `abz2log`, whose
  logs hold three clones and a `TX_MKXATTR`, is replayed with FreeBSD's outcome, the blocks
  shared and saved to the byte; FreeBSD's `lseek` answers and each path's attributes in
  `abz2pop` are recorded (`abz2pop-asked.txt`) and are what the case expects.
- **Step 7.7, pjdfstest on a dataset** (2026-12-15, x86_64). The first run, `mkdir` only, found
  that an unprivileged user could not remove a file of theirs: `zfs_zaccess_common`'s `-1`
  (the list says nothing of the access) was taken for `EACCES` (an entry denies it), so
  `zaccess_delete` asked for privilege where FreeBSD goes on to write and search on the
  directory. Fixed (`Common::Undecided`); every earlier test ran as root. With it all 230
  scripts give FreeBSD's results on a dataset, `granular` (NFSv4 lists), no longer left out,
  among them. `chflags/09.t`, a known difference on every file system for want of a jail's
  address, only lacked `/usr/sbin` (`jail(8)`) in the run's `PATH`: it passes on all four, and
  tests/pjdfstest/known-differences.txt is empty. Not yet: aarch64 (step 11).
- **Step 9.3, memory pressure** (2026-12-15). The small guest's `kld` case runs FreeBSD's recorded
  fsx seeds on a dataset while hogs take its memory, the longest (`-N 1000000 -S 6`) there only and on x86_64 (emulated aarch64 outlasts the case: step 11),
  and stores to every page of a 640 MiB file through a shared mapping, in a 512 MiB guest, on UFS
  and on a dataset, all read back, the dataset's after an export and an import. What it found:
  - *No dirty page of a ZFS file was ever laundered.* The page daemon only starts writes, and
    ZFS's pager starts none; the pages stayed until `msync`, `fsync` or the unmount, and the
    process was killed. Nor, on any file system, was a page a mapping could still store to: it
    stayed dirty after its write, as nothing took the write access back. The laundry thread
    (`vm::object::launder_waiting`) takes it first (`Object::remove_write_in`,
    `vm_page_try_remove_write`), writes, waiting where the pager must (a hole on UFS, a
    transaction group), and frees what it wrote, which the daemon could not while a write-back
    held the object. With only its part for mapped files turned off, nothing of the UFS file is
    written back and the process is killed.
  - *Memory on its way out counted as gone.* A `sync` of a whole file, the syncer's, kept every
    page of it until the last was written; it now keeps only the pages it is writing
    (`Walk::piece`), as FreeBSD's has only those busy. Dirty pages over holes, whose writes UFS
    does not start, were tried by the daemon on every pass and written by nobody once the file was
    unmapped; they are the laundry's now. And the daemon calls the machine out of memory only once
    an eighth of what it lacks has not been freed for 15 seconds (a transaction group's timeout is
    5) while as much is being written back, or for 2 once writing has failed.
  - *`remove_write` could lose a store*: it let the pages be called clean before their
    translations were gone. A page now stays held until they are, and a fault meanwhile keeps it.
  - *A fill's stamp never reached ZFS's pager* (`Detachable` did not pass it on), so a fault that
    raced a write or a truncation could put in what it had read before.
  - *A lock's `retire` could wait for ever*: it yielded, which gives the CPU to equal or better
    threads only, for a waiter of worse priority on the same CPU (the laundry destroying a range
    lock's condition variable fsx had just been woken from). `sched::let_run` sleeps after a few
    yields; the retry loops of ZFS's vnode lookups and of the VFS's lock pairs use it too.
  - *A write fault could map a page that was no longer the file's*, if the daemon freed it between
    the fault's lookup and its marking the page dirty; a store before the translation went was
    lost. `Object::mark_mapped_writable` now answers with the page it marked, and a fault that
    finds none reads it again. Found by the review, from the code; not seen in a run.
  - *The out-of-memory killer took a second process while the first was still exiting*: fsx, with
    195 pages, after a hog of 18,649 (aarch64, debug). It now waits for the last one to be gone, up
    to 10 seconds, and then passes it over, as FreeBSD passes over one already killed.
  - *The kernel's single pages came from the objects' zone alone*, and an allocation of 32 bytes
    failed, a panic, with two of those free and 9,789 of the kernel's own 16,112. They now fall
    back to the kernel's zone, less what interrupt handlers may need, and go back to it when freed.
    The pageout threads may now go into the reserve, as `vm_domain_allocate` lets `pageproc`.

  Not as FreeBSD: the laundry takes a file's dirty pages in index order, going round, not least
  recently used first (there are no page queues), and removes the translations where FreeBSD only
  write-protects them.

  **Runs** (2026-12-15): `kld` and `kld-lowmem` on both architectures, in debug and release, and the
  plain and `lowmem` boot cases. The small aarch64 guest, emulated, runs the first two seeds only.
- **Where Z2 stands** (2026-12-15): steps 1 to 9 are done. Step 10 is not begun. Left for it or
  step 11, beside their own text: `-N 1000000 -S 6` under pressure on aarch64, by hand; a set of the
  attribute `..` on a running program's file, `ETXTBSY` on FreeBSD (`VOP_ADD_WRITECOUNT`), which is
  not looked at here.
- **Step 10.1, suspend and resume** (2026-12-17). `zfs_suspend_fs`, `zfs_resume_fs`, `zfs_end_fs`
  and `zfs_rezget` are written (zfsvfs.rs, znode.rs). `teardown` takes FreeBSD's `unmounting`
  flag: a suspension gives up waiting for the znode list after a second round, destroys every
  znode's attribute handle, and returns with both teardown locks held for writing. Resume makes
  the state over the dataset's new objset (`zfsvfs_init`, `setup` with `mounting` false: callbacks
  and log only), reads every znode again, and lets the locks go. Differs from FreeBSD: the name
  cache of the mount is purged at suspension (FreeBSD's call is compiled out by
  `FREEBSD_NAMECACHE`); a znode that cannot be read again has its vnode doomed (`vgone`) after the
  locks are let go, since the VFS finds vnodes by object number, so a file open on one answers as
  a doomed file, where FreeBSD's answers `EIO`; a file system that cannot be resumed, or whose
  `zfs_end_fs` ran, is marked unmounted (every operation `EIO`) and stays mounted until
  unmounted, where FreeBSD forces the unmount. Risk not tested: `rezget`'s page removal waits for
  fills in flight, which wait for the teardown lock (FreeBSD skips invalid pages). The `kld`
  case rolls back a mounted dataset with a file open and mapped, a name unlinked and a file made
  since the snapshot; passes on both architectures (x86_64 also in release). Not yet:
  `recv -F` of a mounted dataset, `zfs_end_fs`'s path, set_version, default quotas, project IDs,
  `zfsvfs_update_fromname`, forced unmount tests, and exit 4's scenarios.
- **Step 10.2, the dataset's life** (2026-12-17). `zfs_set_version` (`zfs upgrade` of a mounted
  file system) and `zfs_set_default_quota` are FreeBSD's, in c/os_layer.c. A dataset's rename
  changes its mounts' `f_mntfromname` (`zfsvfs_update_fromname`; `Mount::set_from_name`, the
  ZFS mounts' list in prune.rs). Project identifiers: the file requests `ZFS_IOC_FSGETXATTR` and
  `ZFS_IOC_FSSETXATTR` reach the file system through a new `FileSystem::vnode_ioctl`
  (setattr.rs `project_ioctl`, as `zfs_ioctl_getxattr` and `zfs_ioctl_setxattr`), and a file
  that has no project identifier gets one through `sa_add_projid`, for which c/os_layer.c has
  `zfs_acl_node_read` and the locator, reading the list in the current format (one in the first
  version is refused, not converted; setattr.rs lets the kept list go after the call), so a file
  with an access list keeps it. `f_iosize` followed `recordsize` already (`statfs` reads
  `z_max_blksz`). The `kld` case (`zfs_life`) changes `recordsize` and renames a mounted
  dataset, upgrades one from version 3, sets a default user quota (a user who wrote past it is
  refused with `EDQUOT` once a group of transactions has accounted it), sets project
  identifiers (inherited by new files, kept across a remount, an access list kept), and receives
  an incremental stream with `-F` into a mounted dataset (an open file shows the received data,
  a local file is gone, one removed on the sender is gone; libzfs unmounts the target for a full
  stream, as on FreeBSD). Passes on x86_64 (debug and release) and aarch64 (debug). Not done:
  `ZFS_IOC_REWRITE`.
- **Step 10.3, a file left open across a forced unmount** (2026-12-17; exit 5). The `kld` case
  (`zfs_doomed`, `zfs_doomed_after`) runs FreeBSD 15.1's probes (`tests/corpus/zfs/z2/doomed/`)
  on a dataset forced off with a file open and mapped: `fstat`, `fstatfs`, `lseek`, `ftruncate`
  `EBADF`; `read`, `pread`, `write` `ENXIO`; pages read zero unless stored to before; a store
  stays; and after the module is unloaded the mapping is still plain memory and the descriptor
  dead. Three answers differed and were fixed in the kernel: `msync` and `fsync` of the dead
  file are 0 (a detached pager's failed write-back is no error: `Pager::gone`; a doomed
  vnode's `fsync` does nothing), and `mmap` of it is `ENOENT` (`vm_mmap_vnode`'s failed
  `VOP_GETATTR`). Passes on x86_64 (debug and release) and aarch64 (debug).
- **Step 10.4, the differential scenario and shutdown** (2026-12-17; exit 4). `tests/diff/scenarios/zfs.sh`
  (helper `zfsprobe`, FreeBSD's output in `tests/corpus/freebsd/diff/x86_64/zfs.txt`, recorded on the
  build server) runs on both: a legacy mount's `mount -p` line, `recordsize` and `atime` and `readonly`
  changed on a mounted dataset, a default user quota refusing a write, project identifiers
  (`zfs project`, inherited by new files), `zfs upgrade`, rollback with a file open across it,
  `receive -F` into a mounted dataset, `copy_file_range` and `posix_fallocate`. The shell case
  (`ABYSS_DIFF=zfs`, on the server, as the other scenarios) matches line for line. The scenario found
  three things, fixed: a file a rollback could not read again (a znode with no attribute handle)
  panicked at its vnode's release (`getattr` now answers `EIO` as `ZFS_VERIFY_ZP` does);
  `posix_fallocate` on ZFS answers `EOPNOTSUPP` as FreeBSD's does (`FileSystem::can_allocate`);
  and the shell case's check of the loader's line was out of date. Intent log replay is the `kld`
  case's (`abz2zil`, `abz2log`). Shutdown: the kernel's `unmount_all` is a forced unmount, which the
  `kld` case runs on a dataset with unsynced data (`zfs_doomed`): the pool imports and has the data.
  A real reboot with a dataset mounted (two boots) is not a case of its own.
- **Step 10.5, a reboot with a dataset mounted; step 10 closed** (2026-12-17; exit 5). Two new `kld`
  cases, `x86_64-kld-reboot` and `aarch64-kld-reboot` (warm reset, one machine, a 192 MiB disk both
  boots see): the first boot makes a pool, mounts a dataset, writes (a file synced, one not, a
  directory, one held open) and calls `reboot(2)`, which unmounts and resets; the second finds the
  pool, imports it without `-f`, reads everything, scrubs it with no errors and unloads. The
  kernel's first-boot reset is skipped for it (`abyss.test.zfs_reboot`), so the program runs in
  the first boot too. The arm64 release build of `zfs.ko` read the atomics' flag
  (`hal::atomic::LSE`), which the kernel now exports. The FreeBSD recording of `zfs.sh` exists for
  aarch64 as well as x86_64 (identical), and both shell cases match it. The shell case's final
  `No such file or directory` is the kyua baseline of 15.2 (B4 of BASELINE-15.2.md, not recorded
  yet), reached only because `ABYSS_DIFF` narrowed the run. Step 10 is done; next is the OpenZFS
  2.4.4 import (BASELINE-15.2.md §4), then step 11.
  Full runs without the narrowing (`--quick`, every scenario, on the build server, 2026-12-17): the `zfs`
  scenario matches FreeBSD's recording on x86_64 and aarch64. Three other scenarios differ on both:
  `fstat` and `procstat` (the recordings are FreeBSD 15.1's: `AT_OSRELDATE` 1501000 against
  1502000, and the helper's size) and `sound`; they are B4's re-recording of the differential
  runs (BASELINE-15.2.md), not ZFS's. Without `--quick` the run ends in the missing 15.2 kyua
  baseline, also B4's.
  Then `fstat`, `procstat` and `sound` were recorded again on stock FreeBSD 15.2 (both architectures),
  and the full runs (`--quick`, every scenario) pass: `x86_64-shell: 16 differential scenarios as
  on FreeBSD`, `aarch64-shell: 16 ...`, the known differences (`vmmap`, two device resources)
  as listed. Only the stock-test comparison, which `--quick` leaves out, still waits for B4's 15.2
  kyua baseline.
- **OpenZFS 2.4.4 imported** (2026-12-17; B5 of BASELINE-15.2.md, between steps 10 and 11).
  `tools/openzfs/import.sh` and `tools/freebsd/import.sh` now read FreeBSD's `release/15.2.0`
  (a partial clone in `~/.cache/abyss-z2/fbsd152`, since `../freebsd-src` has only 15.1's tag):
  `contrib/openzfs` is 2.4.4 (73 files changed, the same 203 C files to compile) and
  `contrib/freebsd` has `xdr.c` and zlib's newer files. Commit a6b6dfc9 is the import alone. The
  platform layer followed in 9cd494d9: `zfsvfs_t` has a new `z_use_hold` (the layout asserts moved
  by 8 bytes, `sizeof` 5168), `zfsvfs_create_hold` (what `zfsvfs_hold` makes for a control request
  on a dataset that is not mounted; `zfsvfs_create_impl` lets it go with `dmu_objset_rele`), the
  credential of `vdev_open` and `zfs_file_open` (taken, not used: our opens are the kernel's), and
  `_PC_HAS_HIDDENSYSTEM` answering by `z_use_fuids`. FreeBSD 15.2's other platform changes were
  left: `mnt_time` of a mount (snapshot times, Z3's), the volume code (`zvol_os.c`, no volumes
  yet) and the GEOM open's topology lock. All seven `kld` cases pass on the new import: x86_64 and
  aarch64 debug, release, low-memory, and the two reboot cases; the pools of FreeBSD 15.1 in the
  corpus (`abz1ord`, `abz2gz`, `abz2pop`, `abz2zil`, `abz2log`) import and read as before, which is
  the test of a 15.1 pool on 2.4.4 that BASELINE §4 asks to keep. `cargo xtask check`'s policy
  step still lists eight files whose unsafe code changed since its review (step 11's review is what
  clears them).
- **Step 11, the exit** (2026-12-17). Against OpenZFS 2.4.4 (B5), release builds included.
  1. `pjdfstest` on a ZFS mount (`cargo xtask --remote pjdfstest`, both architectures): 230 scripts,
     11,417 tests, FreeBSD 15.2's baseline line for line; tmpfs, UFS and UFS with NFSv4 access
     control lists as before.
  2. `fsx` as FreeBSD's recorded run: the four seeds in every `kld` case (both architectures, debug
     and release), the small-memory cases under hogs; and by hand `-N 1000000 -S 6` under memory
     pressure on emulated aarch64 (`ABYSS_BOOT_EXTRA=abyss.test.zfs_fsx_long=1
     ABYSS_BOOT_SECS=6000`, case `aarch64-kld-lowmem`): 2,901 s, 177,194 pages filled, passed.
  3. Pools exchanged with FreeBSD 15.2 (the build server): the pools we made (`exchange.sh disk`,
     `file` and `gzip`) import there, mount, list as we do, take a file, scrub clean, and the gzip
     pool's send is the sum of its own copy. The other way: the images of FreeBSD 15.1 imported,
     scrubbed and exported by 15.2 (`ABYSS_ZFS_CORPUS`) pass the `kld` case on both architectures,
     the corpus itself stays 15.1's, whose pools are what the test of an older pool uses (a 15.2
     capture, `capture-z2.sh` on the server, was made too, but its random contents and times are
     not what the `kld` expectations hold, so it was not adopted).
  4. The `zfs` differential scenario, recorded on 15.2, passes on both architectures
     (`ABYSS_DIFF=zfs`, `x86_64-shell` and `aarch64-shell`, `--quick`).
  5. Module lifetime: the `kld` cases' loop, the forced unmount and the reboot cases
     (`x86_64-kld-reboot`, `aarch64-kld-reboot`) pass.
  6. Stack high-water marks, debug kernels: at most 10,768 bytes on x86_64 and 11,408 on aarch64 of
     16,384, both an `ioctl` (the rule is 12,288); the vnode operations are far below.
  7. Speed, recorded and not gated (`tests/zfs/speed.h`, the same function in the guest and, through
     `speed-main.c`, on FreeBSD 15.2; 32 MiB sequential, 2,000 files of 4 KiB, a 128 MiB pool of
     the same defaults). AbyssBSD on x86_64 under KVM on a virtio disk: sequential write and
     `fsync` 440 to 510 ms, cached read 15 ms, 2,000 creates 9.2 to 9.6 s, their reads 36 to 40
     ms, their removal 8.9 to 9.0 s. FreeBSD 15.2 on the build server over memory: 25 ms, 2 ms,
     270 to 300 ms, 34 to 38 ms, 370 to 410 ms. The first is not comparable (a disk against
     memory); the small files are: 30 times FreeBSD's for creating and removing, and only for data
     that does not compress (compressible blocks took 0.2 s for 2,000), so a block's allocation
     or its throttle, not the vnode layer, is where to look; this is Z5's (speed) first lead.
     aarch64, emulated: 1.7 s, 95 ms, 34.6 s, 268 ms, 33.1 s.
  8. The `unsafe` review of the eight files steps 10 and B5 changed (`UNSAFE-REVIEW.md`): five
     defects fixed (a resumed file system lost its mount options; four operations read a null
     attribute handle after a failed re-read; a leaked access list in `owner_to`; an unchecked
     on-disk access list size; encryption stubs left their outputs unset), tested, the first by a
     check in `zfs_rollback` that fails without the fix; one open (`prune::renamed`, a last
     reference dropped on the sync thread).
  9. The link map (`llvm-objdump` of the release `zfs.ko`, both architectures): of §5.9's names
     only `seq_printf` (called by the five statistics `show` functions, never installed),
     `abd_free_linear_page` (called by `abd_free`; nothing makes a page-backed buffer) and, on
     aarch64, `zfs_sha256_block_armv8` and `_neon` (behind `tf_sha256_*`, selected only where
     `zfs_sha256_available()`, which is 0) have a caller; the BLAKE3 vector routines, the
     direct-input routines and `zfs_acl_xform` have none. Classing stands.
  Also fixed on the way: the open EBUSY of §12 (an export of a read-only pool just after an
  unmount): `end()` now waits for the buffer eviction queue (`dmu_buf_user_evict_wait`), where
  FreeBSD has the race too.
