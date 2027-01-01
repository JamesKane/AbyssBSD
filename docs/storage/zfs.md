# OpenZFS

Status: partly built

`zfs.ko` is upstream OpenZFS's portable C with an operating-system layer written in Rust. Stock FreeBSD `zpool` and
`zfs` drive it on x86_64 and aarch64, and the system can boot from a pool. The behaviour reference is FreeBSD
15.2's `sys/contrib/openzfs/module/os/freebsd`. Open items are in §15 and designs not built in §16. A second
implementation that a user may choose instead, a ZFS in Rust for desktop pools, is designed in
[zfs-lite.md](zfs-lite.md).

## 1. What works

- Pools on files and disks, mirrors, scrub, export and import (by search and `zpool.cache`), history, trim, growth
  (`autoexpand`), disk removal, `gzip`, `lz4` and `zstd`.
- Mounted datasets with every vnode operation: NFSv4 ACLs, `aclmode`/`aclinherit`, extended attributes (`xattr=sa` and
  `dir`), file flags, `mmap`, `sendfile`, holes, block cloning, quotas and project IDs, `zfs upgrade`, rollback and
  `receive -F` of a mounted dataset, intent-log replay, forced unmount.
- Snapshots and `.zfs`, clones and promotion, send and receive (full, incremental, `-R`, resumable, compressed, raw),
  delegation, jails.
- Volumes, encryption (AES-CCM and GCM), ZFS root.

Pools are exchanged with FreeBSD 15.2 in both directions, and FreeBSD 15.1's pools are kept as a test of older pools.

## 2. Source and licensing

The on-disk format and pool behaviour are defined by upstream OpenZFS, so it is used, not rewritten.

### 2.1 Version

The import is FreeBSD's `release/15.2.0` `sys/contrib/openzfs` (OpenZFS 2.4.4), recorded in `contrib/openzfs/IMPORT`
and made by `tools/openzfs/import.sh`. It matches the userland, so FreeBSD's tools meet the requests and pool features
they were built with, and it moves only when the ABI target moves, in a commit of its own.

### 2.2 Directories and licences

| Directory | Holds | Licence |
|---|---|---|
| `contrib/openzfs/` | Upstream files, unchanged, with their notices | Common Development and Distribution License (CDDL); some BSD, MIT or Apache-2.0 |
| `contrib/openzfs-abyss/` | Our C headers (`include/os/abyss`), including replacements for `zfs_context_os.h` and `freebsd_crypto.h`; manifests `files.txt`, `freebsd-files.txt`, `zlib-files.txt` | Derived headers keep their origin's licence; new ones BSD-2-Clause |
| `contrib/freebsd/` | Self-contained C of FreeBSD's that `zfs.ko` needs, unchanged | BSD, ISC, public domain or zlib |
| `modules/zfs/` | The operating-system code in Rust (plus small C of ours) | BSD-2-Clause |

- Only files the build compiles, their headers and licence files are imported, each listed with its licence in a
  manifest that `cargo xtask check` verifies. A file offered only under the GPL is rejected.
- Upstream files are not edited. A file that must change moves to `contrib/openzfs-abyss/`. No OpenZFS file is copied
  into the kernel or `lib/`, so the kernel stays BSD-2-Clause.
- `include/os/freebsd/spl` is not imported: `sys/kstat.h` and `sys/sunddi.h` are GPL-only and are never read. Ours are
  written from the CDDL user-space versions in `lib/libspl/include/sys`. `module/os/linux` is not consulted.
- A distribution carries a notices file and says where the CDDL sources are.

### 2.3 C and compiler

C is allowed for `zfs.ko` only (policy checks reject C outside the `contrib` directories and the module's `c/`).
`xtask` compiles it with clang for the kernel's targets: GNU C, freestanding, position independent, no red zone,
general registers only, and **as `__FreeBSD__`** (without it the portable code takes other platforms' behaviour,
such as for `jailed`). The gating compiler is the build server's FreeBSD base clang; 19 is the oldest accepted.
Warnings in `contrib/` are not errors. The clang version is part of the module's build identity.

### 2.4 Assembly and vector instructions

The first build uses OpenZFS's portable C checksums and parity and none of its assembly. The portable code refers to
some assembly by name, so Rust defines those names; most are never selected. Four are selected (SHA-256 and SHA-512
block functions on both architectures) and are the kernel's own SHA-2 functions, checked at every load against FIPS
180's answers (a wrong one would write pools FreeBSD cannot read). Vectorized routines would need a kernel
vector-register section.

## 3. Boundary with the C

### 3.1 Layout

| Where | What |
|---|---|
| `modules/zfs/src/` | Entry and module context (`context.rs`) |
| `modules/zfs/spl/` | The porting layer: the C symbols FreeBSD's `spl` provides |
| `modules/zfs/src/os/` | Control device, disks, files, cache hooks, parameters, crypto, volumes, root import |
| `modules/zfs/src/zpl/` | The mounted file system (§8) |
| `modules/zfs/c/` | Our C: `os_layer.c`, `zvol_os.c`, `crypto_os.c`, XDR memory stream, load-time `va_list` check |

- **The C never imports from the kernel.** Every name it leaves undefined is defined by Rust in the same image; only
  Rust imports kernel exports, by mangled name, so a C `panic` or `printf` cannot bind a kernel symbol with another
  calling convention. The build fails on any other undefined name.
- **Layouts are stated once.** Structures both sides see (`znode_t`, `zfsvfs_t`, lock and task types, XDR streams,
  label and control structures) have sizes and offsets in one table from which the build generates a C
  `_Static_assert` and a Rust `const` assertion. `zfs_cmd_t` and error numbers are also checked against FreeBSD's
  headers, as `abi-check` does.
- The layer is an `unsafe` boundary reviewed under [unsafe-review.md](../dev/unsafe-review.md).

### 3.2 Kernel facilities

The module reaches only `sys/` crates and `#[no_mangle]` exports. It uses:

| Facility | Where |
|---|---|
| Raw locks `RawMutex`, `RawSx`, `RawCv` in C's storage, outside the witness's order checks (ZFS holds more than 16 locks, in orders no levels describe; sleeping where forbidden is still caught) | `sys/sched` |
| Thread exit and a thread-exit hook that counts as a reference to the module's code | `sched` |
| Waiting allocation (`abyss_alloc_wait`), page counts, a low-memory hook on the page daemon | `sys/vm` |
| Disk registry, claims and growth notices, delete requests | `sys/storage` |
| In-kernel file API | `kernel/src/fs/kfile.rs` |
| A module-published device node with per-open state destroyed at unload | `sys/bus` |
| `sysctl` handlers, loader environment, host ID, random bytes, credentials, privilege, jails | `sys/*` |
| `setjmp`/`longjmp` for channel programs' Lua | `arch/setjmp` |
| File system types at run time, access, pages, `copy_file_range` | [vfs.md](vfs.md) §16 |

## 4. The porting layer

### 4.1 C's names

String functions, number parsing, `sscanf`, `qsort`, XDR and Skein are FreeBSD's C. XDR is from FreeBSD's C library
(`lib/libc/xdr`), not the kernel's copy, whose Sun licence limits redistribution; the memory stream is
`modules/zfs/c/xdr_mem.c`. `printf`'s family is Rust C-variadic functions over one formatter, host-tested against C.
Memory functions and `strlen` are the kernel's `arch` copies, linked into every module (the toolchain's `memcpy` is
slow). A name not yet written is a stub in `spl/src/stubs.rs` that panics with its name, so a missing function cannot
be classed away silently.

### 4.2 Locks, threads, tasks

- `kmutex_t`, `krwlock_t` and `kcondvar_t` are opaque storage (64, 96 and 48 bytes) holding the kernel's raw locks,
  constructed in place and never moved. Mutexes do not recurse. `rw_tryupgrade` always fails, which callers allow.
- `cv_timedwait` takes an absolute tick (`hz` 1000), `cv_timedwait_hires` nanoseconds; a timeout is -1, a signal 0
  from the `_sig` forms.
- Task queues have a fixed number of their own threads, FIFO within priority, `TQ_FRONT`, delayed tasks,
  allocation-free `taskq_dispatch_ent`, `taskq_cancel_id` (0, `EBUSY`, `ENOENT`) and `taskq_member`. `taskq_wait_id`
  of a delayed task not yet due removes it, so it never runs.
- Thread-specific data lasts across system calls (one call's pool name is used by the next call's history record);
  destructors run at thread exit and key destruction.
- An uncontended unlock is one atomic exchange that touches nothing afterwards, so a lock may be freed as soon as it is
  released.
- A debug build writes each allocation's size before it and checks it at free (not for page-aligned blocks), and panics
  on a read lock of a lock the thread already reads.

### 4.3 Memory

- `kmem_cache` is constructors, destructors and counts over the kernel heap, which caches per processor up to 8 KiB.
  It keeps no objects.
- Freed blocks of 4 KiB to 256 KiB are kept by size and alignment (at most 8 MiB of a kind, 64 MiB in all) and reused;
  the page daemon's hook, `kmem_cache_reap_now` and module stop give them back. Without this each record's buffer is
  mapped and unmapped with a cross-CPU TLB shootdown.
- Power-of-two blocks from 16 KiB come from the direct map when the heap has a contiguous block at once, else from
  mapped pages.
- ARC buffer data (ABD) scatter buffers are arrays of page allocations.
- **Memory-pressure contract** (otherwise the cache can starve the kernel): `KM_SLEEP` waits until it succeeds,
  otherwise allocation may fail. The low-memory hook runs on the page daemon and must never make it wait without
  bound: it lowers the target, wakes eviction and waits only while eviction progresses (until the amount asked is
  gone, 0.1 s without progress, or 1 s). A `KM_SLEEP` allocation on the daemon, or waiting there for a thread that waits
  for memory, never ends. Each disk vdev has request and copy buffers reserved at open, so the path that frees memory
  does not allocate.
- The cache's ceiling is FreeBSD's: the larger of 5/8 of memory and memory less 1 GiB.

### 4.4 Parameters and statistics

The records in the `set_zfs_params` section become `vfs.zfs.*` sysctls, typed and placed as FreeBSD's, set from the
kernel environment before `zfs_kmod_init`. The Rust side references the section's bounds so `--gc-sections` keeps it.
Statistics are `kstat.zfs.*` sysctls from `kstat_install` to `kstat_delete`; a pool's are `kstat.zfs.<pool>.*`.
OpenZFS frees some statistics' data before deleting them, so their sysctls are removed first (`--wrap` of
`spa_stats_destroy` and `ddt_unload`). Parameters FreeBSD declares by hand (the state sizes of the adaptive replacement cache, ARC, `arc_free_target`,
`dbgmsg_*`, disk-vdev ones and similar) are absent.

## 5. Control device, disks and lifecycle

### 5.1 `/dev/zfs`

FreeBSD's interface: `_IOWR('Z', n, zfs_iocparm_t)`, version 15; `zfs_cmd_t` copied in and **copied out even when the
call fails**. Each open has its own minor, on-exit list and event cursor, and `zfs_file_private` finds another open's
state for cleanup descriptors (`zfs send -R`). Handlers are OpenZFS's. `vfs.zfs.version.ioctl` and `.module` exist
(`libzfs` refuses to run without them), and `zfs_max_nvlist_src_size_os` is not zero. After unload an open file
answers `ENOTTY` and closes.

### 5.2 Disk vdev

`os/disk.rs`, after `vdev_geom.c`: paths under `/dev/`; on load the labels must match, or every disk is tasted for the
pool and vdev GUIDs; an exclusive write claim; ashift from sector and stripe size; flush (`ENOTSUP` when there is
none); a removed disk is noticed at the next transaction group and never closed inline.

- Disk completion callbacks must not sleep, and `zio_interrupt` takes sleeping locks: the callback queues the request
  and one thread per vdev calls `zio_interrupt`.
- Data is copied through 16 reserved 128 KiB buffers, split at the disk's transfer limit. Transfers and deletes are
  whole sectors.
- A claim (`sys/storage/src/hold.rs`) works as GEOM's access counts do: claims, write opens, mounts and partition tables
  with uncommitted edits exclude each other, up and down the partitions. Claiming to write spoils the partition table
  and the last close retastes it.
- Trim is `BIO_DELETE`/`DIOCGDELETE`; what a trimmed range reads afterwards is the device's to decide.
- Growth is reported to the claim; a task on `system_taskq` takes it up (the vdev's close waits for the report), and
  unload waits for these tasks before `zfs_kmod_fini`.

### 5.3 File vdevs and new file systems

`zfs_file_*` (`os/file.rs`) reaches regular files by absolute path with the calling thread's credential.
`zpool create` and `zfs create` make a file system's root, attributes, access control list and share directory in
`os/create.rs`, matching FreeBSD's `zdb` output object for object. The kernel writes `/etc/zfs/zpool.cache` and never
reads it (`rc.d/zpool` imports from it).

### 5.4 Loading and unloading

A module with no device binding has nothing to count calls into it, so the unload order is fixed:

1. Busy check (a mounted dataset or anything of a past mount, a volume with a provider, fault injection): `EBUSY`. An
   imported pool alone does not refuse. The check is not atomic against calls, as FreeBSD's is not.
2. Revoke `/dev/zfs` and wait for the calls inside.
3. Deregister the low-memory hook and disk removal listener, waiting for calls in either.
4. `zfs_kmod_fini`.
5. Join every module thread. A thread signals its waiter and then calls `thread_exit` from module code, so the module
   stays mapped while any thread that began in it has not exited (`sched::threads_from`).
6. Check the ledger (allocations, threads, callouts, sysctls, thread-specific data, disk claims, completion callbacks);
   anything left keeps the module mapped and names its holder.

A ZFS root preloads `zfs.ko` (§12).

## 6. Building

`cargo xtask build` compiles the portable C for both module targets. `xtask/src/module.rs` links C objects with the
Rust, treats their variables as the module's own, and applies the undefined-name rule. A debug `zfs.ko` compiles the
C with `ZFS_DEBUG` (assertions on); release builds compile assertions out, as FreeBSD's do. A module panic is a kernel
panic. `BuildId` covers `contrib/` and the clang version.

## 7. Kernel stack

An ioctl runs on the caller's 16 KiB kernel stack; ZFS's own threads get 32 KiB. The rule: **at most 12 KiB used** on
every path. Debug kernels paint the stack and record the high-water mark (`os/stack.rs`). The largest is a pool-import
ioctl: 10.8 KiB on x86_64 and 11.5 KiB on aarch64. Running such a call on a ZFS thread instead is not a way out: its
thread-specific data, copies, credentials and signals are the caller's.

## 8. The file system layer

Rust in `modules/zfs/src/zpl/`, behaving as FreeBSD's `zfs_vfsops.c`, `zfs_vnops_os.c`, `zfs_znode_os.c`,
`zfs_dir.c`, `zfs_acl.c` and `dmu_os.c`. The portable ZPL (`zfs_read`, `zfs_write`, `zfs_fsync`, `zfs_holey`,
`zfs_clone_range`, `zfs_get_data`, the log, replay, system attributes, FUIDs, quotas, range locks) is compiled and
called, not rewritten. The layer declares that it decides access and does no-fault I/O ([vfs.md](vfs.md) §16).
Replayed operations are written under their C names and FreeBSD's signatures, so `zfs_replay.c` and the node
operations call the same code. Everything read from a pool is untrusted: ACEs, attributes and directory entries parse
into `Result`s, never assertions.

### 8.1 Structures, identity, lifetime

- `znode_t` and `zfsvfs_t` are FreeBSD's (`include/os/freebsd/zfs`), imported unchanged. The vnode and mount
  placeholders the C reads are small C structures inside the znode's allocation; no C pointer outlives the znode.
- One znode per object. `zfs_zget` finds a live znode through the attribute handle's user pointer. A new znode is made
  under `ZFS_OBJ_HOLD` and published to the VFS after its transaction commits. **Lock order: the VFS's load lock, then
  `ZFS_OBJ_HOLD`, never the reverse.** A file system's load guard enters before the load lock, and an entered caller
  uses `Mount::vget_entered`.
- A doomed znode is waited for and looked up again, except by the thread reclaiming it. A new vnode is refused
  (`EBUSY`) on a mount being unmounted.
- `zhold`/`zrele` count uses on the vnode; `zfs_zrele_async` drops them on the pool's release queue, which unmount
  drains before the busy check.
- `zfs_prune_task` is registered with `arc_add_prune_callback`: each mount gives up its longest-unused vnodes in
  proportion, one prune at a time.

### 8.2 Mounts

`zfs` registers with `VFCF_DELEGADMIN | VFCF_JAIL | VFCF_FILEREVINC`. Mounts are `MNT_LOCAL | MNT_NFS4ACLS` whatever
`acltype` is. `st_dev` and `f_fsid` come from the dataset's GUID. `zfsvfs_setup` opens the intent log, drains the
unlinked set, and replays; an unlinked file is freed at its vnode's reclaim and its pages are not written back.
`zfs_sync` ignores the syncer's lazy pass (`MNTK_NOMSYNC`): pages dirtied through mappings reach disk by the page
daemon, `fsync` or `msync`. Teardown uses FreeBSD's two teardown locks (`rms`). Property callbacks change the mount's
flags live. A dataset rename updates its mounts' `f_mntfromname`.

### 8.3 Names

`lookup`, `readdir` (ZAP cursors as cookies) and `readlink` are FreeBSD's. The name cache is off for a dataset that is
case-insensitive or normalizes names, and during intent-log replay. Rename stops its parent climb at a path's depth
(`ELOOP`), so a damaged pool's parent cycle cannot hang it.

### 8.4 Attributes and file operations

The node operations take the caller's credential: `create`, `mkdir`, `mknod`, `symlink`, `link`, `remove`, `rmdir`,
`rename`, `setattr`, `read`, `write`, `fsync`, `deallocate` (`zfs_space`), `advise` (`WILLNEED` prefetches,
`DONTNEED` evicts), `seek_extent` (`zfs_holey`), `pathconf`. `posix_fallocate` is `EOPNOTSUPP`. The
`ZFS_IOC_FSGETXATTR`/`FSSETXATTR` ioctls set project IDs; adding one to a file without it rewrites the attributes and
keeps the ACL (current list format only).

### 8.5 Pages

Data lives in ZFS's cache; a file's VM object holds only what faults and `sendfile` brought in.

- `zfs_write` calls `update_pages` for resident pages; `zfs_read` calls `mappedread`, where a resident page wins since
  it may hold data written through a mapping. Both are under the range lock.
- The pager is `zfs_getpages` (range lock over the blocks, one record per fill) and `zfs_putpages`: under the blocks'
  range lock each page is copied again from the object and written in one transaction with `TX_WRITE` logged, so a
  refreshed page is not undone and a truncated page is not brought back. Over quota or without a transaction the pages
  stay dirty. Every put is asynchronous; `fsync` pushes the pages and then commits the log.
- Size changes and purges happen under the range lock; the pager's stamp makes a racing fill read again.
- Dirty pages are written by the page daemon's laundry thread ([memory.md](../kernel/memory.md)).

### 8.6 ACLs and extended attributes

The `zfs_acl.c` engine is Rust: both stored list forms, `zfs_zaccess` and its fast paths, inheritance, `chmod` under
each `aclmode`, `zfs_mode_compute`, set-group-ID and sticky rules. `getacl`/`setacl` take NFSv4 lists only (1 to 1,024
entries). Extended attributes use both forms, FreeBSD's names (`freebsd:system:` for the system namespace,
`xattr_compat=1`, `user.` also looked up), with a value over 32 KiB moving to the attribute directory. Every attribute
call takes the file's attribute lock as writer, which keeps the directory's other callers out. A change on a read-only
import is `EROFS`. As on FreeBSD, an attribute named `..` in the directory form reaches the file itself.

### 8.7 Data copies and cloning

`zfs_uiomove` and friends use the VFS's `Uio` with no-fault copies ([vfs.md](vfs.md) §16.6).
`copy_file_range` between files of one pool, across datasets, is `zfs_clone_range` after pushing the source's dirty
pages with nothing held; where FreeBSD answers `ENOSYS` (partial blocks, other pool, cloning off) the generic copy is
used or `CLONE` refused. Logged clones are validated before replay. Direct I/O is off (`vfs.zfs.dio_enabled=0`), so
`O_DIRECT` goes through the cache (see §15).

### 8.8 Suspend, resume, forced unmount

Rollback and receive suspend the file system (teardown locks held for writing, attribute handles destroyed) and resume
it over the new objset, re-reading every znode. A znode that cannot be read is doomed; a file system that cannot
resume is marked unmounted (every operation `EIO`) until unmounted. After a forced unmount, descriptors answer as
[vfs.md](vfs.md) §4.3; a mapping stays plain memory, and a page stored to before stays. A reboot unmounts datasets and
the pool imports cleanly.

## 9. Snapshots, streams, jails

### 9.1 `.zfs`

`zpl/ctldir.rs` makes `.zfs` (stat inode 1), `.zfs/snapshot` (2) and a directory per snapshot (its object number).
Their vnode inodes are above 2^62, because objects 1 and 2 are files in some datasets. A lookup crossing a snapshot's
directory mounts `dataset@snapshot` read-only (`ro,nosuid,noatime,nfsv4acls`) with its own device number.
`zfsctl_snapshot_unmount` (destroy, rename, receive) and the dataset's unmount take these down. `snapdir` only hides
the name. There is an empty `.zfs/shares`. Differences from FreeBSD: `readdir` entries carry vnode inodes, and `.zfs`
has no ACL.

### 9.2 Clones and streams

`zfs clone`, `promote`, `send`, `receive`, bookmarks and `diff` are the portable code, over `/dev/zfs` and
`zfs_file_*`.

### 9.3 Delegation and jails

`dsl_deleg.c` checks `zfs allow`. A jail holds a list of attached datasets (`zfs jail`); it sees what is attached,
what is below, and the parents read-only, and may create and mount below. `allow.mount.zfs`, `zfs.mount_snapshot` and
`vfs.usermount` with mount delegation behave as on FreeBSD.

## 10. Volumes

`c/zvol_os.c` (FreeBSD's `zvol_os.c` without GEOM and `cdev`) and `os/zvol.rs` make each volume a `sys/storage` disk
`zvol/POOL/NAME`.

- `volmode=geom` is tasted for partition tables, `dev` is not, `none` has no node. `gpart` also works on a `dev`
  volume, where FreeBSD refuses it.
- Reads, writes, `BIO_DELETE` and `BIO_FLUSH` go through the volume task queues (not the caller's thread) to the DMU.
- The objset is owned while the disk is held (`DiskQueues::holds_changed`): the first hold may be refused, the last
  release closes it, and a request with no hold opens the volume itself.
- Resize (`volsize`), rename, `snapdev` nodes, clones, `EBUSY` on destroying an open volume, and refusal of
  `kldunload` while a provider exists.

## 11. Encryption

FreeBSD's `zio_crypt.c` and `hkdf.c` are imported unchanged; under them `c/crypto_os.c` (FreeBSD's `crypto_os`
contract) and `os/crypto.rs` provide AES-GCM, AES-CCM and HMAC-SHA-512 from `lib/data/crypto`. Scattered buffers are
gathered into one for the cipher and written back. Keys are loaded with `zfs load-key` (raw, hex, passphrase) and
dropped with `unload-key`; the cipher's key schedule is made at key load and wiped when dropped; keys are never logged.
CCM with a 12-byte nonce cannot encrypt more than 2^24 - 1 bytes, so 16 MiB records need GCM (the same upstream).

## 12. ZFS root

### 12.1 The reader

`lib/fs/zfs-boot` is Rust, BSD-2-Clause, `no_std`, `forbid(unsafe_code)`, written from the on-disk format with
FreeBSD's `stand/libsa/zfs` as reference. It lists datasets, reads `bootfs`, resolves paths and links, and reads files
of any block shape. It reads single disks and mirrors (first copy that checksums), `lz4`, `lzjb`, `zle` and
uncompressed blocks, fletcher4 and SHA-256. It **refuses by name** RAID-Z, several top-level vdevs, big-endian pools,
gang blocks, `gzip`/`zstd`/dedup blocks, encrypted data and unknown required features. It writes nothing.

### 12.2 The loader

`boot/loader-efi/src/zfs.rs` scans the boot disk's `freebsd-zfs` partitions (unlocking GELI ones), chooses the boot
environment (the `vfs.root.mountfrom=zfs:POOL/ROOT/BE` setting, else `bootfs`, else `ROOT/default`), and reads the
kernel, `loader.conf`, the `*_load` modules and `zfs.ko` (unless `zfs_load` says otherwise) from it. Modules are
passed in the boot protocol's module table. A disk with both a UFS root and a pool boots UFS unless the settings ask
for `zfs:`.

Boot-once settings go in `EFI/ABYSS/NEXTBOOT` on the ESP: the loader reads the file and deletes it first. The loader
cannot write ZFS, so this stands in for `bectl activate -t`, whose label block is not read.

### 12.3 The kernel

The kernel loads preloaded modules before the root mount. For `zfs:POOL/DATASET`, the module (`os/root.rs`) reads the
labels of every disk, takes the newest label of the named pool, builds a root vdev and imports the pool verbatim, then
mounts the dataset. The root is read-only unless `vfs.root.mountfrom.options` contains `rw`; `rc` or
`mount -u -o rw /` makes it writable.

### 12.4 Hazards

- A loader and kernel must agree on the boot protocol version. Changing it needs both copied in one step
  (`deploy --loader` with `--keep`), or the loader stops silently after "starting the kernel".
- Test images: xtask builds the root pool with FreeBSD's `makefs -t zfs` (`abzroot/ROOT/default`), case `ARCH-zfsroot`,
  which also boots a second environment through `NEXTBOOT` and a pool made by our `zpool create`.

## 13. Performance

The bound is the `fs.zfs` component's geometric mean at most 1.02 against stock FreeBSD 15.2 on the same machine
([performance.md](../dev/performance.md)). `cargo xtask --remote perf --suite zfs` runs it: a fresh pool made by
`zpool create` with defaults on a 4 GiB scratch disk, on both systems in bhyve (amd64), over the p5 file measurements.

Current: **1.017** (met). Above 1 by ratio: `fsync` 1.27, `create` 1.24, `seq_read.warm` 1.20, `readdir` and
`rand_read` 1.13, `extract` 1.11, `unlink` 1.10, `open_close` 1.06. aarch64 is not measured.

- **Compare equal pool states.** On a small pool (about 128 MiB) the reserved space leaves so little quota that every
  create waits for a transaction group, on FreeBSD too; use 1 GiB or more, and never a populated corpus pool.
- Leads: a disk completion passes through one more thread than FreeBSD's (queue thread, then `zio` task queue);
  `create` spends 20% in mutexes and `kmem_cache` keeps no objects; `seq_read.warm` is mostly the copy.

## 14. Testing

| Case or tool | What it shows |
|---|---|
| `x86_64-kld`, `aarch64-kld` | Load, unload and ledger; pools, mounts, ACLs, xattrs, replay, snapshots, streams, jails, volumes, encryption, forced unmount, fsx |
| `*-kld-lowmem` | The same in a 512 MiB guest, fsx and mapped writes under memory pressure |
| `*-kld-reboot` | Reboot with a mounted dataset, then import and scrub |
| `*-zfsroot` | ZFS root boot |
| `ktest_spl.ko`, `ktest_fs.ko` | Porting layer and VFS interfaces without ZFS |
| `cargo xtask pjdfstest` | 230 scripts on a dataset, FreeBSD's results line for line |
| `tests/diff/scenarios/zfs.sh`, `zfs3.sh` | Differential against FreeBSD (`ABYSS_DIFF=zfs` or `zfs3`) |
| `tests/zfs/exchange.sh` (`disk`, `file`, `gzip`, `enc`, `vol`, `streams`) | FreeBSD reads pools and streams made here |
| `cargo test -p zfs-boot` | The reader against FreeBSD-made pools, including damaged images |

Ground truth is captured by `tests/zfs/capture.sh`, `capture-z2.sh` and `capture-z3.sh` on FreeBSD; the corpus is
`tests/corpus/zfs` (see its README). The kyua `cddl/zfs` tests fail on stock FreeBSD too (104 broken), so they are no
comparison.

**Rules on the build server**, which has pools of its own: `zpool list` first; test pools on memory disks with names
nothing there uses; `zpool import` with `-o cachefile=none` (or it is imported at the next boot) and `-R` a scratch
directory; never `zpool import -a`; afterwards `zpool export` and `mdconfig -d`, only your own disks.

## 15. Open items and differences

- Temporary mount options are not reported (`zfs_get_temporary_prop` answers `ESRCH`, so `zfs get` does not say
  `temporary`).
- Automounted snapshots are never expired: there is no `vfs.zfs.expire_snapshot` task.
- `vfs.zfs.dio_enabled` can be set to 1, and `O_DIRECT` then reaches stubs that panic.
- `ACE_READ_ATTRIBUTES` is not checked by `getattr` ([vfs.md](vfs.md) §16.3).
- Named attributes (`O_NAMEDATTR`), file handles and `vfs.zfs.super_owner` are not offered.
- Raw statistics and the debug ring (`dbufs`, `dbgmsg`, import progress) are not shown; `abdstats` is not kept.
- Znodes in the pre-system-attribute layout are not upgraded on write; `ZFS_IOC_REWRITE` is absent.
- A mount point at either end of a rename is `EBUSY` where FreeBSD answers `EXDEV`.
- An extended attribute value over 16 MiB is refused by the system call.
- `ETXTBSY` is not enforced for a set of the attribute `..` on a running program's file.
- Stack copies of HMAC state are not wiped.
- One `UNSAFE-REVIEW.md` item: `prune::renamed` can drop a last reference on the sync thread.
- A reset on the X870E once followed the first unmount and export of a root pool; not reproduced, no log.

## 16. Designed, not built

Native replacements behind the same C ABI, without changing upstream `.c` files or reimplementing any layer (that would
need a licence review). The porting layer keeps the C's storage, sleepability, failure values and error numbers, and
ZFS's own helpers (`nvlist`, `avl`, `rrwlock`, `zrlock`, `zthr`, `refcount` and so on) stay as C: `nvlist` is an
on-disk and ioctl format, and the containers are intrusive.

### 16.1 A typed face for Rust callers

A Rust-only layer in `modules/zfs` that makes the same C calls in the same order: `Tx<Open>` to `Tx<Assigned>`
typestate for `dmu_tx` (holds only on an open one, `Drop` aborts it), hold guards for dbufs and `spa_config`, an
enter/exit guard for `ZFS_ENTER`, a handle for `sa_handle`, typed ZAP calls. Transactions first; the existing tests are
the proof.

### 16.2 Remaining native work

| Item | What |
|---|---|
| `kmem_cache` keeps objects | A per-processor magazine over `sys/vm::slab`, with reclaim callbacks, so constructors run once per object |
| Raw statistics | One kernel facility: a sysctl whose value is a sequence of records |
| Scatter lists | `abd` and the disk vdev lend page runs to `sys/storage` without copying |
| Optional, after measurement | Inline lock fast paths over a frozen `RawMutex` layout; one `WorkQueue` in `sys/sched` instead of the module's task queues |
