# ZFS-Lite

Status: designed, not built

ZFS-Lite is a ZFS written in Rust for the machines AbyssBSD is for: a desktop or workstation with one to four disks.
It reads and writes the OpenZFS on-disk format, and FreeBSD's `zpool`, `zfs` and `bectl` drive it unchanged, but it
is built on the kernel's own page cache, locks, storage requests and module interface, with no porting layer and no
C. It stands beside the OpenZFS module ([zfs.md](zfs.md)), which is complete: a system runs one or the other, by
the user's choice (§15).

The design is ModernBSD's ZFS-Lite (`~/Projects/OS/ModernBSD`: `docs/roadmap/ZFS-Lite.md`, `docs/lld/zfs-read.md`,
`zfs-write.md`, `zfs-control.md`), respecified for Rust and for this kernel. The behaviour reference for everything a
program or another system can observe is stock FreeBSD 15.2.

## 1. Goals and boundaries

### 1.1 Goals

1. **The kernel's own mechanisms only.** No Solaris porting layer, no second cache for file data, no task-queue
   pipeline, no name/value lists inside the engine, no C and no clang in the build.
2. **Desktop scale.** One to four disks, magnetic or solid state, single, striped or mirrored; 8 to 64 GiB of memory
   shared with a compositor, a browser and a compiler. Interactive latency, power cuts and unplugged disks matter
   more than the throughput of a disk shelf.
3. **The interfaces people know.** `zpool`, `zfs`, `bectl`, `mount -t zfs`, `.zfs/snapshot`, a ZFS root with boot
   environments, and the sysctls `top` reads, all from FreeBSD's unchanged userland.
4. **What a Mac's file system does.** The subset of ZFS is chosen by one rule: it is the set that brings a pool
   closest to the Apple File System (APFS) as a person uses it on a Mac (§4.4). What APFS has, ZFS-Lite has where
   the format can express it; what APFS leaves out, ZFS-Lite leaves out.
5. **Pools move both ways.** A pool made here imports, scrubs clean and boots on FreeBSD 15.2, and FreeBSD's desktop
   pools import here (§4).

### 1.2 What only OpenZFS does

APFS has none of these, so ZFS-Lite refuses each by name, never half does it. Someone who needs one chooses OpenZFS
(§15).

| Not in ZFS-Lite | What ZFS-Lite offers instead |
|---|---|
| RAID-Z, dRAID, spares, separate log, cache, special and dedup devices, device removal | Mirrors and stripes, as Apple's RAID sets under APFS; such a pool is refused at import (§4.3) |
| Deduplication | File clones (§9); a pool with deduplication active imports read-only |
| Volumes | Files (disk images), `md` and GPT swap partitions |
| Delegation (`zfs allow`), datasets attached to jails, channel programs | The superuser administers pools |
| User, group and project quotas enforced | Dataset quotas and reservations; the accounting is still kept (§4.3) |
| `gzip` compression for new data | `lz4`, and `zstd` from stage L5; `gzip` blocks are still read |
| Resumable and redacted send streams | Full, incremental and raw streams, from stage L6 |

What ZFS-Lite offers in return: one copy of file data, shared with `mmap`; memory use bounded and given back under
pressure; a module with no CDDL code in it; an engine small enough to test on the host.

## 2. Sources and licence

Every file of ZFS-Lite is BSD-2-Clause, and no Common Development and Distribution License (CDDL) file is compiled
into `zfslite.ko`. `contrib/openzfs` stays in the tree for `zfs.ko`; a system installed without `zfs.ko` carries no
CDDL kernel code.

Sources, in the order they are used:

1. **ModernBSD's ZFS-Lite**, BSD-2-Clause C by the same owner (`lib/src/zfs.c`, `zfs_write.c`, `zfs_zstd.c`,
   `nvlist.c`, `services/fs/zfs*.c`, `contract/zfs/`). It may be ported; a ported file keeps its copyright line.
2. **`lib/fs/zfs-boot`**, already in this tree, which becomes the read half of `lib/fs/zfs` (§3).
3. **FreeBSD's `stand/libsa/zfs`** (BSD-2-Clause): layouts, the features a reader must know, name/value list framing.
4. **Published format descriptions**: the ZFS On-Disk Specification, the feature descriptions in
   `zpool-features(7)`, RFC 8878 (Zstandard), the LZ4 block format, FIPS 180-4, the BLAKE3 specification, the
   Unicode Character Database.
5. **Clean-room specifications** for what none of the above describes: the block reference table and the
   encryption format (which fields are encrypted, how authentication codes and wrapped keys are stored). They are
   written on the other side of the wall as `~/Projects/OS/chinese-wall/specs/zfs-brt` and `zfs-crypt`, as driver
   specifications are, and checked here against FreeBSD-made pools.
6. **Stock FreeBSD 15.2 as a black box**: `zdb`, `zpool scrub`, `ktrace` and DTrace of the userland tools, pools
   exchanged both ways ([freebsd-parity](../../.claude/skills/freebsd-parity)).

OpenZFS's CDDL kernel sources are not opened for this work, although they are in the tree: `zfslite.ko`'s licence
rests on it. Nothing is shared between the two modules' sources except `lib/base/abi`'s layouts. Open, for the
owner: whether the Rust in `modules/zfs/src/zpl` that was written to behave as named CDDL files (`acl.rs` and
others) may be copied. Until ruled, it is not.

## 3. Crates

The split is UFS's ([vfs.md](vfs.md) §10.3): the format and a synchronous engine in a library that runs on the host,
the kernel's threads and interfaces in the module.

| Crate | Kind | Holds |
|---|---|---|
| `lib/data/nvpair` | `no_std`, `forbid(unsafe_code)` | Sun name/value lists in both encodings: XDR (labels, the stored pool configuration) and native little-endian (`/dev/zfs`). Not `lib/data/nv`, which is FreeBSD's `libnv` format |
| `lib/data/lz4`, `lib/data/zstd` | `no_std`, `forbid(unsafe_code)` | Block codecs. Zstandard is a decoder until stage L5 |
| `lib/data/crypto` | exists | SHA-256 and SHA-512 are there; BLAKE3 is added |
| `lib/fs/zfs` | `no_std` + `alloc`, `forbid(unsafe_code)` | The format (§5) and the engine (§6 to §9) over the traits `VdevIo` and `Clock`. Absorbs `lib/fs/zfs-boot`; the loader uses its read half |
| `modules/zfslite` | module, `zfslite.ko` | Disks as `VdevIo`, the sync and scrub threads, the metadata cache's memory hook, the pager, the file system type, `/dev/zfs`, sysctls, root import |

Rules of `lib/fs/zfs`:

- Everything read from a disk or from `/dev/zfs` is untrusted. Parsers take byte slices and return
  `Result<_, Error>`; no cast of a slice to a structure, no index without a checked length, no recursion whose depth
  the input chooses (block trees and nested lists are walked with an explicit bounded stack).
- `Error` is an enum: `Io`, `Checksum`, `Corrupt(&'static str)`, `Unsupported(&'static str)`, `NoSpace`, `ReadOnly`,
  `Busy`, `Exists`, `NotFound`, `NoMemory`. The module maps it to `Errno` in one place.
- Allocation is fallible ([engineering.md](../dev/engineering.md) §3.6); the write path allocates nothing it cannot
  reserve before a transaction is assigned.
- Each engine call takes the implementation's context, `Sleepable` in the kernel and `()` on the host, as UFS's do.

## 4. Pools it reads and writes

### 4.1 Layout

Pool version 5000. Top-level devices are single disks or mirrors of two or three, up to eight of them striped. A leaf
is a partition, a whole disk, an `md` device or (for tests) a file. New pools use 4 KiB sectors (`ashift` 12) unless a
larger sector size is reported or another `ashift` from 9 to 13 is asked for. Records are up to 1 MiB.

### 4.2 Checksums and compression

| | Read | Written |
|---|---|---|
| Checksums | fletcher2, fletcher4, SHA-256, SHA-512/256, BLAKE3, the label and intent-log forms | fletcher4 (default), SHA-256, BLAKE3 |
| Compression | `lz4`, `zstd`, `lzjb`, `zle`, `gzip`, embedded blocks | `lz4` (default), `off`, embedded blocks; `zstd` 1 to 9 from L5 |

Skein, Edon-R and compression settings not written are refused when set (`ENOTSUP`); a block that uses one fails
with a checksum error naming it.

### 4.3 Features

Three outcomes, decided at import from the pool's feature tables and device tree and printed with the feature's name:

- **Read and write**: every active feature is in the maintained set.
- **Read-only**: every active feature is known or read-only compatible, but one of them cannot be maintained.
- **Refused** (`ENOTSUP`): a feature needed to read is unknown, or the device tree holds a kind §1.2 leaves out.

| Set | Features |
|---|---|
| Enabled at `zpool create` and maintained | `async_destroy`, `empty_bpobj`, `enabled_txg`, `extensible_dataset`, `embedded_data`, `hole_birth`, `lz4_compress`, `spacemap_histogram`, `spacemap_v2`, `vdev_zaps_v2`, `large_blocks`, `blake3`, `sha512`, `bookmarks`; `block_cloning` from L3; `zstd_compress` and `encryption` from L5 |
| Maintained when a FreeBSD-made pool has them active | `log_spacemap`, `large_dnode`, `userobj_accounting`, `project_quota` (accounting kept, limits not enforced), `filesystem_limits`, `livelist`, `head_errlog`, `zilsaxattr`, `dynamic_gang_header`, `bookmark_v2`, `bookmark_written`, `block_cloning_endian` |
| Read-only when active | `fast_dedup` and classic deduplication, `zpool_checkpoint`, `obsolete_counts`, `resilver_defer`, `device_rebuild`, `large_microzap`, `physical_rewrite`, multihost protection |
| Refused when active | `device_removal`, `draid`, `raidz_expansion`, `redaction_bookmarks`, `redacted_datasets`, `redaction_list_spill`, `longname`, `edonr`, `skein`, anything unknown that is not read-only compatible |

- Before the stage that maintains it, `block_cloning` active means read-only and `encryption` active means refused.
- `zpool create` enables the first row whatever `feature@` properties the tool sends, and a compatibility file
  `/usr/share/zfs/compatibility.d/abyssbsd` names the same set for pools made elsewhere.
- `livelist` matters: a boot environment is a clone, and a clone on a FreeBSD-made pool keeps a live list that every
  write and free in it must update. `userobj_accounting` is active in every dataset FreeBSD makes.
- The table is checked against FreeBSD 15.2's feature list in stage L0; a feature missing from it is treated as
  unknown.

### 4.4 The Apple File System as the measure

The left column is what APFS gives a Mac's user (Apple's *File System Guide* and *Apple File System Reference*, and
the behaviour of macOS's tools). Apple's format is not read or written; only the capabilities are matched.

| APFS | ZFS-Lite | Where |
|---|---|---|
| Copy-on-write metadata, crash protection | Copy-on-write of everything; a commit is atomic | §7.1 |
| A container whose volumes share free space; volumes made and deleted at once; quota and reserve per volume | A pool and its datasets; `quota`, `reservation`, `refquota`, `refreservation` | §9 |
| File and directory clones (`cp -c`, `clonefile`) | `copy_file_range` clones blocks within a pool (`block_cloning`); `cp` uses it. A directory is cloned file by file | §9.1 |
| Snapshots of a volume, mounted read-only, reverted to, deleted in any order | Snapshots, `.zfs/snapshot`, rollback; also writable clones of a snapshot, which APFS has not | §9 |
| A system booted from a snapshot, updated into a new one | Boot environments (`bectl`), a read-only root dataset if wanted. Not signed | §11 |
| Encryption per volume: off, one key, or a key per file; metadata encrypted; FileVault unlock at boot | Encryption per dataset with one wrapped key, AES-256-GCM, key change and unload; file contents, attributes and names in directories encrypted, the dataset's structure not; the loader unlocks an encrypted root | §9.2, §11 |
| Names insensitive to case and to Unicode normalization by default, sensitive on request | `casesensitivity=insensitive` with `normalization=formD` offered at `zfs create` and by the installer; `sensitive` stays the default, as on FreeBSD | §9.3 |
| Sparse files; 64-bit object numbers; nanosecond times; BSD flags; access control lists; extended attributes used heavily | The same; attributes stored in the system-attribute form for speed | §9 |
| Transparent compression of files | `lz4`, `zstd` per dataset | §4.2 |
| Trim; tuned for solid state, works on spinning disks | Trim by hand and automatic; per-leaf scheduling | §7.4, §7.5 |
| Striped, mirrored and concatenated sets under the container (Apple RAID); no parity RAID | Stripes and mirrors in the pool; no RAID-Z | §4.1 |
| No deduplication, no block devices carved from the container, no per-user quotas | None of them | §1.2 |
| A container grown in place | A pool grows when its partition does (`autoexpand`, `zpool online -e`); it does not shrink, which APFS can | §7.2 |
| Replication of a volume and of the change between snapshots (`asr`) | `zfs send` and `receive`, full and incremental, raw for encrypted datasets | L6 |
| Checksums of metadata only | Checksums of data too, self-healing on mirrors, scrub: the format gives them, and they stay | §7.5 |

What APFS does and the ZFS format cannot, so neither module does: a directory's size known at once; a key per file
and protection classes; an atomic swap of two names (FreeBSD has no call for it); a signed system volume; tiering of
a solid-state and a spinning disk in one container (Fusion Drive: OpenZFS's special devices are the nearest, and
are §1.2's); shrinking.

## 5. Format types

Newtypes, so units cannot be mixed: `Txg(u64)`, `Guid(u64)`, `ObjectId(u64)`, `BlockId(u64)`, `Ashift(u8)`,
`VdevId(u32)`, `Dva { vdev, offset, asize }`, `Lsize`, `Psize`. A block pointer is decoded once into an enum:

```rust
pub enum BlockPtr {
    Hole { birth: Txg },
    Embedded { kind: EmbeddedKind, lsize: Lsize, compress: Compress, payload: [u8; 112], psize: u8 },
    Block { dvas: Dvas, lsize: Lsize, psize: Psize, compress: Compress, checksum: Checksum,
            cksum: [u64; 4], kind: ObjectType, level: u8, birth: Txg, phys_birth: Txg, fill: u64, gang: bool },
}
```

Decoders and encoders exist for: labels and the uberblock ring, block pointers (gang headers of both sizes), object
sets and dnodes (large dnodes, bonus, spill), micro and fat name tables with the upgrade between them, system
attributes (registry, layouts, packing) and the old znode layout (read), directories, datasets, dead lists and block
pointer objects, space maps (one-word and two-word entries, the pool-wide log), the intent log's chain and records.
Every encoder has a round-trip test with its decoder and a byte comparison with a FreeBSD-made block.

## 6. States and locks

### 6.1 States

```rust
pub enum PoolState { Importing, Online, Degraded, Suspended, Exporting, Faulted }
pub enum LeafState { Closed, Opening, Healthy, Degraded, Faulted, Removed, Offline }
pub enum CacheState { Loading, Clean, Dirty(Txg), Syncing(Txg) }
pub enum LogState { Idle, Logging, Committing, Replaying, Disabled }
```

A transaction group and a transaction are typestates; a wrong order does not compile:

```rust
Tx<Open>      -- holds and a space reservation; dropping it releases them
  .assign(ctx)? -> Tx<Assigned>   // joins the open group; may wait for the dirty limit
Tx<Assigned>  -- the only type the mutators of dnodes, name tables and datasets accept
  .commit() -> Txg                // dropping without commit is a bug the debug build panics on

Group<Open> -> Group<Quiescing> -> Group<Syncing> -> Group<Committed>   // one owner: the sync thread
```

A pool `Suspended` (every copy of a device gone) fails new transactions with `EIO` until `zpool clear`, as FreeBSD's
`failmode=continue` does.

### 6.2 Lock order

Every lock is an ordinary kernel lock with a class the witness checks ([engineering.md](../dev/engineering.md) §5);
none is outside the witness, as the OpenZFS module's are. Sleeping locks, outermost first:

1. `pool.config`: device tree, import and export, leaf state changes.
2. `pool.dsl`: the dataset tree, snapshots, clones, properties.
3. `pool.txg`: transaction group transitions.
4. `node.meta`: one file's or object's block tree and attributes.
5. `pool.alloc`: space maps and free ranges.

Below them, never held across a disk request or a sleep: the open group's counters and the metadata cache's table.
VFS order is the kernel's: a vnode's lock, then its range lock, then anything above. The pager is called with pages
busy and takes `node.meta` only; it never assigns a transaction while a page is busy (§8.2).

## 7. The write engine

### 7.1 A transaction group's commit

One sync thread per pool commits group N every 5 seconds (`vfs.zfs.txg.timeout`), sooner when dirty data passes its
limit or something waits:

1. **Quiesce.** New transactions join N+1; wait for N's to commit.
2. **Data and file metadata.** Write what is dirty to fresh space, never over a block that group N-1 or a snapshot
   refers to: file records not yet written (§8.2), dnodes, indirect blocks, name tables, attributes, each dataset's
   object set. Compress, checksum, write every healthy copy. A block replaced goes to the snapshot's dead list if it
   was born at or before the newest snapshot, else to the deferred frees.
3. **Pool metadata.** Allocate first, then serialize: the space of the space-map blocks, the meta object set's dirty
   blocks and its root is allocated before the space maps are written, so that writing the maps changes no map.
4. **Flush** every leaf written. A leaf that fails is marked and the group continues if each top-level device keeps
   one healthy copy; otherwise the pool suspends.
5. **Uberblock.** Write it (group N, the new root) to slot `N mod slots` of all four labels of every healthy leaf.
6. **Flush** again. Only now is N durable: its deferred frees become allocatable from group N+2 and are queued for
   trim.

Power lost before step 6 ends leaves the newest valid uberblock pointing at N-1, whose tree was not touched. A disk
that reports no volatile cache is not flushed ([vfs.md](vfs.md) §9.3). Changes of the pool's configuration rewrite
two labels, flush, then the other two.

### 7.2 Space

Each top-level device is cut into metaslabs (at most 128 at creation). A loaded metaslab is a `RangeTree` of free
extents with the histogram FreeBSD's tools read; allocation is first fit within a cursor region on spinning disks
and best fit by size class on solid state, aligned to the sector. Unloaded metaslabs cost only their summary; a
desktop pool keeps a few loaded. `copies=2` places the second copy on another top-level device when there is one.
Space is reserved at `Tx::assign` from worst-case sizes, so `ENOSPC` comes from `write`, not from the sync thread,
and the pool keeps FreeBSD's slop (1/32, at least 128 MiB) for deletes.

### 7.3 Dirty data and pacing

Dirty file data is bounded by `vfs.zfs.dirty_data_max` (the smaller of a tenth of memory and 512 MiB). Past 60% a
writer is delayed in proportion; at the limit it waits for the sync thread. This is in addition to the page cache's
own limit ([vfs.md](vfs.md) §9.4).

### 7.4 Disk requests

The engine issues plain `sys/storage` requests (`Read`, `Write`, `Flush`, `Delete`) and waits for them; a commit
issues a batch and waits for the batch. There is no pipeline of stages. Per leaf:

- **Solid state:** requests go straight down, at most a fixed number outstanding, with scrub and trim taking a
  share that shrinks while foreground requests wait.
- **Spinning:** writes of a commit are sorted by offset and adjacent ones joined, so a commit is a few sweeps.

A mirror read takes the healthy copy with the shortest queue. A leaf's removal ([drivers/model.md](../drivers/model.md))
fails its requests with `ENXIO`, marks it `Removed` under `pool.config`, and degrades or suspends the pool; the claim
on the disk is released when the last request returns, never inside the removal notice.

### 7.5 Self-healing, scrub, trim

A copy that fails its checksum is read from another; on a writable pool the good bytes are written back over the bad
copy and the leaf's error counts rise. Scrub walks every block pointer of the pool from the meta object set, reads
every copy, repairs the same way, paces itself behind foreground work, and records progress so `zpool status` shows
it and an export resumes it. `zpool attach` resilvers with the same walk. Trim is `Delete` of freed extents: by hand
(`zpool trim`) and, with `autotrim=on`, a bounded amount after each commit.

### 7.6 The intent log

`fsync`, `O_SYNC` and `sync=always` must not wait a whole commit on a spinning disk. Each dataset has a chain of log
blocks in the pool, in the stock format, so FreeBSD replays a log written here and the reverse.

- Records: create, mkdir, symlink, remove, rmdir, link, rename, write, truncate, setattr, ACL and extended-attribute
  sets. A write of up to 32 KiB is copied into the record; a larger one is written as its record's block and the log
  points at it, and that block is not freed before its group commits.
- `fsync` writes the file's pending records and one flush. A commit makes them obsolete and frees the chain.
- At a writable import, a chain whose records are newer than the dataset's replay mark is replayed through the same
  mutators the file system uses, then committed. A record kind not known fails the import of that dataset
  read-write, naming it, rather than dropping the rest.
- Until the log exists (stage L2a), `fsync` waits for a commit.

## 8. Caches

### 8.1 Metadata

Object sets, dnode blocks, indirect blocks, name tables, space maps: decompressed blocks keyed by (device, offset,
birth group), in one table with a clock hand. It is the kernel's memory to take: a hook on the page daemon
([memory.md](../kernel/memory.md) §3.2) frees `Clean` blocks nobody holds and never waits; `Dirty` and `Syncing` blocks
are pinned until their commit. The ceiling is an eighth of memory (`vfs.zfs.lite.meta_max`), the floor 16 MiB. It is
not the buffer cache: blocks are variable in size, compressed on disk, never rewritten in place, and may have three
addresses.

### 8.2 File data

A regular file's data lives only in its VM object's pages ([vfs.md](vfs.md) §8.1). `read`, `write`, `mmap` and
`sendfile` share them; there is no second copy to keep coherent and nothing like `mappedread` or `update_pages`.

- **Fill.** The pager reads the record holding the page into a scratch buffer, verifies, decompresses, fills the page
  asked for and the record's other missing pages, and reads ahead by records on a sequential file. Scratch buffers
  come from a small reserved set, so a fill under memory pressure allocates nothing.
- **Write.** `write` opens a transaction (space, dirty limit), copies into pages with no-fault copies
  ([vfs.md](vfs.md) §16.6) and marks them dirty. Bytes are not copied into the engine.
- **Write-back.** The pager's write of a record may come at any time (laundry, `msync`, the syncer, `fsync`) and at
  the latest in step 2 of the commit, which asks each dirty file for its pages. It gathers the record (reading the
  missing part of a partly resident record), allocates, compresses, checksums and writes it at once: a new block is
  referred to by nothing on disk until the commit. Only the block pointer waits, dirty in the file's dnode. A record
  rewritten in the same group frees the earlier block at once, unless the intent log points at it.
- The pager never assigns a transaction with a page busy: the space was reserved by the `write` or by the fault that
  made the page writable, which can therefore fail with `ENOSPC` (`SIGBUS` for a mapping), as on FreeBSD.
- A file's pager goes through `vfs::pager::Detachable`, as every module's does ([vfs.md](vfs.md) §16.5).

### 8.3 What `top` is told

`kstat.zfs.misc.arcstats.size` is the metadata cache plus the resident pages of ZFS files, so `top`'s "ARC" line
still means "memory ZFS would give back". The ten other counters `top` reads are filled from the same two sources;
`l2_hdr_size` is 0 and `vfs.zfs.compressed_arc_enabled` is 0.

## 9. The file system

`zfslite.ko` registers the type `zfs` ([vfs.md](vfs.md) §16.1) with FreeBSD's flags and identity (`f_fsid` from the
dataset's GUID), so `mount -t zfs` and `fstab` do not change with the choice. Unlike the OpenZFS module it leaves access decisions to the VFS and the kernel's NFSv4 engine
(`vfs::acl_nfs4`, [vfs.md](vfs.md) §16.4) wherever FreeBSD's results are the same, and sets `decides` only for the
rules that are ZFS's own.

- **Operations:** lookup, create, mkdir, mknod, symlink, link, remove, rmdir, rename, setattr, read, write, truncate,
  `fsync`, readdir with name-table cursors as cookies, holes (`SEEK_HOLE`), file flags, `pathconf`,
  `copy_file_range` (§9.1). `posix_fallocate` answers `EOPNOTSUPP`.
- **One node per object**, found through the vnode cache; an unlinked open file is on the dataset's delete queue
  and freed at reclaim or at the next mount.
- **ACLs** are NFSv4 lists kept in the system attributes in the stock form. `aclmode` and `aclinherit` are honoured
  at FreeBSD's defaults; another value is refused when set.
- **Extended attributes** are read in both stored forms and written in the system-attribute form; a value too large
  for it is refused (`E2BIG`).
- **Properties** kept: `mountpoint`, `canmount`, `readonly`, `atime`, `relatime`, `exec`, `setuid`, `compression`,
  `checksum`, `recordsize`, `copies`, `quota`, `refquota`, `reservation`, `refreservation`, `sync`, `snapdir`,
  `xattr`, `dnodesize`, `casesensitivity`, `normalization`, `utf8only`, `encryption`, `keyformat`, `keylocation`,
  `pbkdf2iters`, and user properties. A property not
  kept is stored if FreeBSD's tools set it on an existing pool and reported, but setting it answers `ENOTSUP`.
- **Snapshots:** `.zfs/snapshot/NAME` mounts the snapshot read-only on lookup ([vfs.md](vfs.md) §16.10), as FreeBSD
  does. Snapshot, clone, promote, rollback, rename and destroy are dataset operations under `pool.dsl` committed in
  one group; destroy of a large dataset is asynchronous (`async_destroy`).

### 9.1 Clones of files

`copy_file_range` between files of one pool, across datasets, shares the source's blocks instead of copying them
([vfs.md](vfs.md) §16.8): the source's dirty pages are written first, whole records are shared and counted in the
pool's block reference table, and partial records at the ends are copied. A free of a shared block lowers its count
and frees it at zero. `COPY_FILE_RANGE_CLONE` is honoured, and where FreeBSD answers that it cannot clone (another
pool, cloning off, different record sizes or encryption keys) the generic copy is used. A clone costs no data space
and shows in `zpool get bcloneused`. Before stage L3 the generic copy is used.

### 9.2 Encryption

A dataset made with `encryption=on` (AES-256-GCM; the CCM suites and 128- and 192-bit keys are read and written
too) has a master key wrapped by a user key from a passphrase (PBKDF2), a hex string or raw bytes. File data, the
intent log's records, attributes, ACLs and directory entries are encrypted and authenticated; object counts, sizes
and the dataset's name and properties are not. Children inherit the key or take their own. `zfs load-key`,
`unload-key` and `change-key` work; a dataset without its key is listed and cannot be mounted; destroying one
needs no key. Keys are held in wired memory, wiped when unloaded and never logged; keeping them out of a kernel dump
([dumps.md](../kernel/dumps.md)) is part of stage L5. The ciphers are `lib/data/crypto`'s, through `sys/crypto`'s engines where the CPU has them.
A scrub verifies encrypted blocks without keys, by their stored authentication codes.

### 9.3 Names

A dataset is case-sensitive unless created otherwise. `casesensitivity=insensitive` (and `mixed`, read and treated
as insensitive for lookups that ask for it) compares names folded by Unicode's simple case folding and, with
`normalization` set, composed or decomposed first; the name stored is the one given. The tables are generated
from the Unicode Character Database by `xtask` into `lib/data/unicode`, linked into the module only. The name cache
is off for such a dataset, as on FreeBSD. `utf8only=on` refuses names that are not UTF-8.

## 10. Control

### 10.1 `/dev/zfs`

The device speaks FreeBSD 15.2's protocol (`zfs_iocparm_t`, version 15, `zfs_cmd_t`, native name/value lists), with
`zfs_cmd_t` copied out even on failure. The layouts go in `lib/base/abi`, checked by `abi-check`.

`modules/zfslite/src/control/` is the only code that sees them. It copies the command in, bounds and parses the lists
into typed requests, checks privilege (changes need the superuser; queries do not), calls the engine's typed API,
and encodes the answer:

```rust
pub enum Request<'a> {
    PoolCreate { name: PoolName<'a>, tree: VdevSpec, props: PoolProps, root_props: DatasetProps },
    PoolImport { .. }, PoolExport { .. }, PoolDestroy { .. }, PoolConfigs, PoolStats { .. },
    PoolTryImport { .. }, PoolScan { .. }, PoolTrim { .. }, PoolWait { .. }, PoolHistory { .. },
    PoolSetProps { .. }, PoolGetProps { .. }, LogHistory { .. },
    VdevSetState { .. }, VdevAttach { .. }, VdevDetach { .. },
    ObjsetStats { .. }, ObjsetZplProps { .. }, DatasetListNext { .. }, SnapshotListNext { .. },
    SetProp { .. }, Create { .. }, Destroy { .. }, DestroySnaps { .. }, Rollback { .. }, Rename { .. },
    Promote { .. }, Snapshot { .. }, Clone { .. }, GetBookmarks { .. }, GetBootEnv { .. }, SetBootEnv { .. },
    LoadKey { .. }, UnloadKey { .. }, ChangeKey { .. },   // stage L5
    Send { .. }, Receive { .. },                           // stage L6
}
```

A request number outside the enum answers `ENOTSUP`; there are no stubs that succeed. The set is the one stage L0
counts from the programs that must work: `zpool`, `zfs`, `bectl`, `top`, the installer's steps, `rc.d/zpool`, `zfs`
and `zfsbe`, `pkg` and `freebsd-update` (boot environments), and the `periodic` ZFS scripts. `zdb` reads disks
itself and needs nothing. The kernel writes `/etc/zfs/zpool.cache` and never reads it.

### 10.2 Sysctls

`vfs.zfs.version.spa`, `.zpl`, `.ioctl` and `.module` (`libzfs` refuses to run without the last two),
`vfs.zfs.txg.timeout`, `vfs.zfs.dirty_data_max`, `vfs.zfs.trim.enabled`, the `arcstats` of §8.3, per-pool counters
under `kstat.zfs.<pool>`, and `vfs.zfs.lite.*` for this implementation's own (`vfs.zfs.lite.mode` is 1 here and
absent under OpenZFS, so a script can tell). OpenZFS's several hundred tunables are absent.

### 10.3 Module

`zfslite.ko` loads and unloads as a module that is not a driver ([modules.md](../drivers/modules.md) §5.4): `EBUSY`
while a dataset is mounted; an imported pool alone does not refuse and is exported; then the device is revoked, the
hooks and threads drained, and the ledger checked. With no C there is no raw-lock, `setjmp` or variadic export for
it, no 12 KiB stack rule of its own (the engine's walks are iterative), and no compiler in its build identity.

## 11. ZFS root

The loader's side does not change ([zfs.md](zfs.md) §12.2, [installer.md](../system/installer.md) §2.3): it reads the
boot environment through `lib/fs/zfs`'s read half, which adds striped pools and `zstd` to what `zfs-boot` reads. The
loader preloads the chosen module (§15.1) and the kernel loads it before the root mount; for `zfs:POOL/DATASET` the
module tastes every disk, takes the newest label of the pool, imports and mounts. Boot-once stays the ESP's `NEXTBOOT` file. The installer's
`zfs` and `encrypted-zfs` layouts are unchanged, since they use one disk, `lz4` and GELI.

From stage L5 a root may instead be an encrypted dataset, as FileVault is a Mac's: the loader asks for the
passphrase, unwraps the key with `lib/fs/zfs` and reads the kernel from the encrypted boot environment, then hands
the key it derived to the kernel in the boot protocol, as it hands GELI's ([installer.md](../system/installer.md)
§2.4), so the passphrase is asked for once. Stock FreeBSD's loader cannot boot such a
pool; FreeBSD can still import it. The installer offers it as a third encrypted layout under ZFS-Lite only.

## 12. Kernel interfaces used

All exist, and OpenZFS uses most of them; ZFS-Lite adds none.

| Interface | Where |
|---|---|
| File system types at run time, `Detachable` pagers, no-fault copies, mount on lookup | [vfs.md](vfs.md) §16 |
| Page cache objects, write-back, the page daemon's hook, waiting allocation | `sys/vm`, [memory.md](../kernel/memory.md) |
| Disk registry, exclusive claims, growth and removal notices, `Read`/`Write`/`Flush`/`Delete` | `sys/storage` |
| A module's device node with per-open state, sysctls, threads, loader environment, host ID, privilege | `sys/*` |
| NFSv4 ACL evaluation | `sys/vfs` |

To confirm in L1 and L2, and to fix in the kernel if not so: a pager may take a sleeping lock and issue disk requests
from the laundry thread; a fault that makes a page writable can ask the file system to reserve space and fail.

## 13. Testing

There are no external crates, so no fuzzing framework: the harnesses are ours, in `std` host tests.

| Test | What it shows |
|---|---|
| `cargo test -p zfs`, `-p nvpair`, `-p lz4`, `-p zstd` | Vectors; encoder and decoder round trips; FreeBSD-made blocks byte for byte |
| Mutation runs (a seeded generator corrupting corpus pools, lists and compressed streams; a panic, overflow or unbounded loop is a failure) | No input breaks a parser |
| Engine on a host image with a `VdevIo` that stops after the n-th write, for every n of a workload | Every cut leaves a pool that imports with the last flushed group, here and (sampled) under FreeBSD's `zdb` |
| Host tests that pause at named points: commit against a free, cache eviction against a dirty block, leaf removal during a commit | The three races ModernBSD models, each with its planted defect caught |
| Boot cases `ARCH-zfslite`, `-zfslite-lowmem`, `-zfslite-reboot`, `-zfslite-root`, `-zfs-choice` (§15.3) | Load and unload with an empty ledger; FreeBSD's tools end to end; memory pressure; kill of QEMU mid-write then replay; a mirror leaf removed under load |
| `tests/zfs/exchange.sh` | Pools made here pass FreeBSD 15.2's `zpool scrub` with no errors and `zdb -c -b` with no leaks and matching checksums; FreeBSD's pools of §4.3's first two rows are written here and pass the same |
| `cargo xtask pjdfstest`, `tests/diff/scenarios/zfs*.sh` | FreeBSD's results, line for line, less the rows of §1.2 |
| `cargo xtask --remote perf --suite zfslite` | The bound of §14 |

Every pool a test writes is checked by stock FreeBSD's `zdb` and scrub: they are the judge of the format, not our
own reader. The build server's rules for pools stand ([zfs.md](zfs.md) §14).

## 14. Performance and memory

ZFS-Lite is a component of its own, `fs.zfslite`, with the same bound as `fs.zfs`: a geometric mean at most 1.02
against stock FreeBSD 15.2 with OpenZFS on the same machine ([performance.md](../dev/performance.md)), on a fresh pool of 1 GiB or more. Expected from the
design, to be measured and not assumed: warm reads and mapped files gain from the single copy; `fsync` depends on the
intent log (§7.6); creates depend on the name-table and dnode paths holding no lock across a disk request. A spinning
disk has no reference machine yet; the sorted commit (§7.4) is measured on one before stage L3 ends.

Memory: file pages are the page cache's and are reclaimed as any file's; metadata is capped (§8.1). A 512 MiB guest
runs the `-zfslite-lowmem` case.

## 15. Choosing, and stages

### 15.1 One module at a time

| | OpenZFS | ZFS-Lite |
|---|---|---|
| File | `/boot/kernel/zfs.ko` | `/boot/kernel/zfslite.ko` |
| Module name in the kernel | `zfs` | `zfs` |
| Registers | the type `zfs`, `/dev/zfs`, `vfs.zfs.*`, `kstat.zfs.*` | the same |
| Chosen by | default; `zfs_load="YES"` | `zfslite_load="YES"` |

- Both declare the module name `zfs`, so the second to load is refused (`EEXIST`) and everything that asks for "zfs"
  by name is satisfied by whichever is loaded: `libzfs`'s own `kldload zfs`, `rc.d/zfs`'s `required_modules`,
  the automatic load of `mount -t zfs`. `kldstat` shows the file that is loaded.
- **The choice is `zfslite_load="YES"` in `/boot/loader.conf`** (or `kld_list="zfslite"` in `rc.conf` on a system
  whose root is not ZFS; it runs before `rc.d/zfs`). With it the loader preloads `zfslite.ko` and not `zfs.ko` for
  a ZFS root ([installer.md](../system/installer.md) §2.3); without it nothing changes from today. If both are set,
  ZFS-Lite wins and the loader says so. A load by name with neither loaded takes `zfs.ko`, as on FreeBSD.
- A boot environment carries its own `loader.conf`, so the choice travels with the environment, and `NEXTBOOT` can
  try the other module once.
- `/etc/zfs/zpool.cache`, `fstab`, dataset properties and the tools are common; nothing else is configured.

### 15.2 Moving between them

The format is common, so switching is the setting and a restart.

- **To OpenZFS:** always possible. A pool ZFS-Lite made or wrote has only features OpenZFS knows.
- **To ZFS-Lite:** possible when §4.3 says read and write. Before the setting is changed, `zfslite-check POOL` (a
  userland program that reads the pool's configuration and features through `/dev/zfs`, under either module) reports the outcome and names what stands in the
  way: a device kind, an active feature, a volume, a delegation, an enforced user quota. A root pool that would import read-only or
  be refused still boots the old environment, since the setting is in the new one.
- A pool is never imported by both, as with any two systems; the host ID and the label's state guard it as usual.

### 15.3 The installer and packages

The installer's ZFS layouts ([installer.md](../system/installer.md)) gain a choice of implementation where the
medium has both modules, defaulting to OpenZFS; the default is the owner's to change once stage L4's exit is met. `zpool create`
under ZFS-Lite enables only its maintained features (§4.3); under OpenZFS the installer passes
`-o compatibility=abyssbsd` when the person asks for a pool both can write. Each module is a package of its own, so
a system can be installed without either. The boot case `ARCH-zfs-choice` installs with one, switches to the other
and back, and checks a scrub after each.

### 15.4 Memory: one implementation's cost, never both

A running system pays for the module it chose and nothing for the other.

- **Nothing of either is in the kernel image.** `lib/fs/zfs`, `lib/data/nvpair`, `lz4`, `zstd` and BLAKE3 are linked
  into `zfslite.ko` only, as OpenZFS's C and porting layer are linked into `zfs.ko` only. The kernel exports no
  symbol that only one of them uses unless it costs no memory until called; `cargo xtask check` fails if a kernel
  build contains a symbol of those crates, and records the kernel's size so a change for either module shows.
  The loader's copy of the reader is the loader's memory, gone when the kernel starts.
- **The loader preloads one.** With both settings present it reads only `zfslite.ko`; the other file is never read
  from disk. On a UFS root neither is preloaded.
- **A second load costs nothing lasting.** The name `zfs` is checked from the module's header before its image is
  mapped and relocated, so the refused file's pages are returned at once (`EEXIST`), and `devmatch` and the
  automatic load by name never pick the other file.
- **Everything is allocated at load, import or mount, and returned at export and unload.** Neither module reserves
  memory in the kernel at boot on the chance it is loaded: ZFS-Lite's scratch buffers (§8.2) are taken at the first
  import, its metadata cache grows from nothing, its threads start per pool; OpenZFS's reserved disk buffers and
  caches are its own likewise ([zfs.md](zfs.md) §4.3). Each module's unload checks its ledger (§10.3, [zfs.md](zfs.md) §5.4), so changing implementation without a restart (`kldunload zfs`, `kldload zfslite`) leaves nothing of the
  first behind.
- **Ceilings are per module, and there is one.** OpenZFS's cache ceiling and ZFS-Lite's metadata ceiling (§8.1)
  never add up, because the two are never loaded together.

The `ARCH-zfs-choice` case measures it: with each module loaded, idle and after a fixed workload, then unloaded,
wired and heap memory return to the no-ZFS baseline within a stated margin, and `kldstat` lists one of the two.

### 15.5 Stages

| Stage | Built | Exit |
|---|---|---|
| L0 | The contract counted on stock 15.2: requests, sysctls, features, per program (§10.1); §4.3's table checked | Committed as `tests/corpus/zfs/contract.tsv` |
| L1 | `nvpair`, codecs, `lib/fs/zfs` read half (from `zfs-boot`), read-only mounts of single, striped and mirrored pools, `.zfs`, mirror fallback | Checksums of every file of FreeBSD-made pools match; mutation runs clean; the loader uses the crate |
| L2a | Space maps, commits, the pager's write-back, every file operation, snapshots and clones, pool growth, self-healing, scrub, trim, leaf removal; `fsync` by commit | Exchange both ways; write-cut test; QEMU kill test |
| L2b | The intent log and replay | FreeBSD replays our log and we replay FreeBSD's |
| L3 | `/dev/zfs`, sysctls, `zpool create`, attach and detach, ZFS root; file clones (§9.1); names insensitive to case and normalization (§9.3) | §13's boot cases, pjdfstest, differential scenarios, both architectures and riscv64 in QEMU |
| L4 | The choice: the loader's setting, `zfslite-check`, the installer's option, the packages | `-zfs-choice`, with §15.4's memory measurement; the 2% bound; runs on the reference machines ([hardware-run](../../.claude/skills/hardware-run)) |
| L5 | Encryption (§9.2) and the encrypted root (§11); `zstd` compression | Encrypted datasets exchanged with FreeBSD both ways, keys loaded on each; an encrypted root boots |
| L6 | Send and receive (full, incremental, raw), extended attributes in the directory form if wanted | Streams exchanged with FreeBSD and with `zfs.ko` both ways |

OpenZFS's own open work (its speed items, [zfs.md](zfs.md) §13 and §15) is independent of these stages.

## 16. Risks

| Risk | Answer |
|---|---|
| A block FreeBSD's `zdb` or scrub rejects (name-table hashing, attribute spill, space accounting, hole birth rules) | §13: stock tools judge every written pool, from the first writing stage |
| A feature active on FreeBSD-made pools that is costlier to maintain than it looks (`livelist`, `log_spacemap`, `userobj_accounting`) | Such a pool imports read-only until its feature is in the maintained row, and OpenZFS remains the way to write it; pools made here do not enable them |
| Two implementations to keep passing | Both run the same pjdfstest, differential and exchange scripts; only the engine-specific tests are separate |
| The request set grows past what L0 counted | Counted per program before L3; anything else is `ENOTSUP` and listed |
| The pager cannot do what §8.2 needs from the laundry thread | §12: confirmed first, in L1 and L2a, before the file operations are written |
| The encryption and block-cloning formats are described precisely only in CDDL source | §2's clean-room specifications, then FreeBSD as judge: it must mount, scrub and `zdb` what is written here. Both are late stages, and a pool without them loses nothing |
| A wrong cipher use loses data silently | Test vectors; every encrypted block written in tests is decrypted by FreeBSD; nonces are never reused (checked by a test that records them) |
| Small synchronous writes on spinning disks | L2b before L3; measured on a spinning disk |
| The rest of a partly resident record must be read under memory pressure to write one page | Reserved scratch buffers (§8.2); the `-zfslite-lowmem` case |
