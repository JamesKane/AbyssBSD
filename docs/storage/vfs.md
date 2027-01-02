# VFS and file systems

Status: built

This document describes the virtual file system (`sys/vfs`), its caches, mounting, the built-in file systems, and the
interfaces a file system in a module uses. ZFS is in [zfs.md](zfs.md). FreeBSD defines what userland sees and what is
on disk (`sys/kern/vfs_*.c`, `sys/ufs`, `sys/fs/*`, `sys/vm/vnode_pager.c`); it is not the source of the code.

## 1. Goals and boundaries

### 1.1 Goals

- **FreeBSD's userland view.** `stat`, `statfs`, `getfsstat`, `getdirentries` (cookies, `d_off`), `nmount` options,
  `errno` choices, timestamps, link counts, `st_blocks` and `st_blksize` are FreeBSD's. `mount`, `df`, `ls`, `find`,
  `tar` and `fsck_ffs` run unmodified and agree with FreeBSD.
- **On-disk compatibility.** A UFS2 or FAT image written here passes FreeBSD's `fsck_ffs -f` or `fsck_msdosfs`, and
  FreeBSD mounts it. Images FreeBSD wrote mount here.
- **One cache for file data.** A file's pages live in its vnode's VM object. `read`, `write` and `mmap` share them, so
  nothing is cached twice and a mapping sees writes at once. (ZFS keeps its own cache as well; see §16.5.)
- **Crash behaviour.** Without soft updates `fsck` repairs; with them only leaked blocks and inodes are left.
- **Performance parity** with FreeBSD, within 2% per component (§15).
- **File-system logic testable on the host.** On-disk formats and their engines are `lib/` crates over a block-device
  trait.

### 1.2 Not built

UFS1 writing, UFS snapshots and background `fsck`, disk quotas on UFS, NFS, unionfs. Differences from FreeBSD are listed in [deviations.md](../overview/deviations.md).

## 2. Principles

1. **Lifetimes are in the types.** Memory references (`Arc<Vnode>`) and use references (open files, working
   directories, mappings) differ. A use reference is a guard type. Dropping the last one runs the file system's
   `inactive`, which frees an unlinked file.
2. **The generic layer owns the protocol.** Lock order, name-cache maintenance, `..`, mount crossing, `O_EXCL`,
   permission checks and timestamps are done once, in `sys/vfs`. A file system implements operations on nodes it
   already holds locked and does not reimplement lookup rules. A file system may take over access decisions (§16.3).
3. **No surprise blocking.** Pagers may sleep. Nothing holding a spinlock calls into a file system.
4. **Typed states.** A vnode is `Live` or `Doomed`, a buffer `Clean`, `Dirty` or `Busy`, a mount `Mounting`, `Active`
   or `Unmounting`. These are enums, not flag words.
5. **No locked instruction on a hot path that FreeBSD does not take.** Each costs about 9 ns on the gating CPU. A
   lookup that hits the name cache takes one reference, on the result.

## 3. Crates

| Crate or module | Contents | Tested |
|---|---|---|
| `sys/vfs` | Vnodes, vnode and name caches, `namei`, mounts, node traits, advisory and range locks, generic `read`/`write` over the page cache, ACLs, types registry, tmpfs, nullfs, tarfs, devfs rules, inotify | host (in-memory test file system), kernel |
| `sys/bufcache` | Metadata buffer cache over `sys/storage`, write-back, dirty throttling | host (simulated disk), kernel |
| `sys/storage` | `Bio`, disks, partitions, holds, FreeBSD device names | host, kernel |
| `lib/fs/ufs` | UFS2 layout and engine over `BlockIo`: superblock, cylinder groups, inodes, block maps, allocation, directories, extended attributes, soft updates, journal | host, against `makefs`/`newfs` images and `fsck_ffs` |
| `lib/fs/fat` | FAT12/16/32 and VFAT long names | host, against `newfs_msdos` images and `fsck_msdosfs` |
| `lib/fs/cd9660` | ISO 9660 with Rock Ridge and Joliet, read-only | host, against hand-made records and `makefs`/`bsdtar` images |
| `kernel/src/fs/{devfs,ufs,msdosfs,fdescfs,cd9660}` | Node traits over the engines, pagers, mount options | kernel, user tests |

The loader reads the kernel from UFS2 with `lib/fs/ufs`'s read side (`no_std`, no allocation in the block path), or
from ZFS with `lib/fs/zfs-boot` ([zfs.md](zfs.md) §12).

## 4. Vnodes

### 4.1 Identity and the vnode cache

A vnode is the one in-memory object for an inode while anything refers to it. Each mount keeps a table from inode
number to vnode. `get(ino)` returns the existing vnode or asks the file system to load it (`vget`), so two lookups of a
file meet at one vnode, one lock and one page cache. Loads are serialized per mount, so an inode is loaded once.

`kern.maxvnodes` is sized as FreeBSD's `desiredvnodes` (one per 32 KiB of memory, one more per 32 KiB of the first
1.5 GiB, plus room for processes). The reclaimer (`vnlru`) runs once a second. Past the limit, each mount gives up its
longest-unused idle vnodes in proportion to how many it has, down to nine tenths of the limit (`Mount::prune`). That
purges name-cache entries, writes back what is dirty, and runs `reclaim`.

### 4.2 References

- `Arc<Vnode>`: memory. It keeps the vnode valid but does not keep the file open.
- `VnodeUse`: a use reference (FreeBSD's `v_usecount`), held by open files, working and root directories,
  executables, mappings and watches. Dropping the last one calls `inactive` with the vnode locked. If `Node::unlinked`
  says the link count is zero, the file system frees the inode and blocks.

A release kernel inlines `VnodeUse`'s drop into modules; its body is `VnodeUse::release`, called once.

### 4.3 States and revocation

The node's data sits behind the vnode lock as `Live(data)` or `Doomed`. Forced unmount and `revoke(2)` doom vnodes.
I/O on a doomed file answers as FreeBSD's dead vnode operations do (`ENXIO` for read and write, `EBADF` for `fstat`,
`ftruncate` and `lseek`; `ENOENT` for lookup and `mmap`; `fsync` and `msync` succeed). A vnode's kind never changes,
so code cannot ask a file for directory entries.

### 4.4 Attributes

Mode, owner, group, link count, size, four timestamps, flags, generation and blocks are read and written through
`getattr`/`setattr`. The generic layer turns `chmod`, `chown`, `utimensat`, `truncate` and `chflags` into `setattr`
after the permission checks. Timestamps are stamped to the microsecond (FreeBSD's default
`vfs.timestamp_precision`), and which operations touch which times matches FreeBSD's.

## 5. Locking

| Lock | Kind | Protects | Order |
|---|---|---|---|
| Per-mount rename lock | sleepable, exclusive | renames between directories | first |
| Vnode lock | sleepable shared/exclusive | node state and contents | parent before child; unrelated vnodes by address |
| Per-mount vnode table | spinlock | inode table | leaf |
| Name-cache bucket | spinlock (writers only) | entries | leaf |
| Buffer | busy flag | one buffer during I/O | after vnode locks |
| Vnode range lock | sleepable, granted in arrival order | transfers on no-fault file systems (§16.6) | before the file system's locks |
| VM object | spinlock | resident pages | leaf |

- Lookup takes each directory shared and locks the child after dropping the parent, except for the last component of an
  operation that modifies the parent, which keeps the parent exclusive.
- `..` never locks child then parent: the walk drops the child, locks the parent, and checks that it is still live.
- A rename within one directory takes only that directory. A rename across directories takes the mount's rename lock,
  then both directories in address order, and checks that the source is not an ancestor of the target. This avoids
  FreeBSD's retry loop at the cost of serializing cross-directory renames per mount.
- The witness has a class per lock, in this order.

## 6. Name lookup

### 6.1 The name cache

A hash table keyed by (directory, name) maps to a positive entry (a weak vnode reference) or a negative one. It never
keeps a vnode in core. Only the generic layer adds and removes entries, under the directory's exclusive lock for
changes. Entries are purged when their vnode is reclaimed and for a whole mount on unmount.

- Fixed size: 2^17 entries, newest first per bucket; an insert past the limit evicts the bucket's oldest.
- Negative entries are held to a fifth of the cache (FreeBSD's `ncnegfactor`), at least 1,024.
- A file system can opt out (`FileSystem::name_cache`) when names are not stable.
- Each vnode keeps the keys of its entries, so purging one costs only its own. Every directory records the entry naming
  it, which `getcwd` and `..` use.

### 6.2 The lockless walk

`walk_fast` resolves a whole path inside one epoch section, with no lock and no reference but on the result
(FreeBSD's `cache_fplookup`). Entries taken out are freed only after a grace period. A name the cache does not know
hands the locked walk the directory it is in. The locked walk starts over for `..`, a symbolic link to follow, a dying
vnode, `O_RESOLVE_BENEATH`, or a caller who is not the superuser (who needs each directory's search permission
checked).

### 6.3 `namei`

`namei` handles mount crossing, `..` at mount roots, symbolic links (`MAXSYMLINKS`), `O_RESOLVE_BENEATH` and
`path_of`. Lookup modes are explicit types (`Lookup`, `Create`, `Delete`, `Rename`), each returning what its operation
needs: `Create` returns the locked parent and either the existing vnode or a slot for the new name. A node marked as an
automount point is mounted on lookup (§16.10).

## 7. Operations

A file system implements the operations each kind supports, on locked vnodes (`sys/vfs/src/node.rs` and the
`FileSystem` trait in `mount.rs`).

```text
FileSystem: root, load(ino), statfs, rename, sync(wait), sync_aged, begin_unmount, unmount, set_read_only, reload
Node (all): attr, perm, access, setattr, fsync, inactive, reclaim, pathconf, extattr, ACL, vptocnp
Directory:  lookup, create, link, remove, rmdir, readdir(cookie)
Regular:    read, write, write_with(cred, flags), deallocate, object (pager), seek_extent
Symlink:    target
```

The generic layer supplies `open` (with `O_TRUNC`, `O_EXCL`, `O_CREAT`), `read` and `write` through the page cache,
`getdirentries` with FreeBSD's `dirent` packing and cookies, `fsync`, `fdatasync`, `posix_fallocate`, advisory locks
and inotify events. FIFOs and sockets in a file system get vnodes whose I/O goes to the pipe and socket code.

## 8. Caches

### 8.1 File data: the page cache

Each regular file vnode owns a VM object with a pager (`sys/vfs/src/pagecache.rs`).

- **read** looks up the pages of the range; the pager fills missing ones, with read-ahead (§8.3). The data is copied
  out. A large read frees pages behind itself and waits for memory with no transfer open, so reading a file larger
  than memory cannot pin it.
- **write** allocates blocks for the range first (so `ENOSPC` is reported by `write`), copies into pages (a page
  partly written is filled first), marks them dirty, and grows the size as data lands.
- **mmap** maps the object's pages. A clean page is mapped read-only; the first write faults and marks it dirty, so no
  hardware dirty bits are needed. `msync` and `munmap` hand dirty pages to write-back.
- **Truncation** frees pages past the new end and zeroes the tail of the last page.
- **Pressure** is handled by the page daemon and its laundry thread ([memory.md](../kernel/memory.md)). A write-back
  takes write access from mappings before writing (`Object::remove_write`), whoever asks for it: `fsync`, `msync`, `sync`, the syncer
  or the laundry. The pages stay mapped for reading, and are written again only once stored to again. A page stays held
  until no translation can store to it, so no store is lost.
- A fill that read a file before a write, truncate or purge changed it does not put old bytes in a page: the pager
  carries a stamp that the change moves first, and the VM reads again if the stamp moved.

### 8.2 Metadata: the buffer cache

Superblocks, cylinder groups, inode blocks, indirect blocks, FAT sectors and directory blocks go through
`sys/bufcache`, keyed by (disk, block, size). Operations mirror FreeBSD's: `bread`, `getblk` (no read when the block
is overwritten whole), `bwrite`, `bawrite`, `bdwrite`, `brelse`. A file system may give the cache a `BufHook`, which
checks each block read (check-hash) and is asked about every write; UFS soft updates use it (§10.3). Background writes
go out from a copy. Clean unheld buffers are evicted least recently used first.

UFS directory blocks are read through the buffer cache too, keyed by physical block, so they get the same write
ordering as other metadata.

### 8.3 Clustering and read-ahead

Sequential reads are detected per open file (FreeBSD's `f_seqcount`). The page cache reads ahead in clusters up to
1 MiB, contiguous on disk as the block map reports. Write-back joins contiguous dirty pages the same way. Sequential
UFS2 throughput depends on this.

## 9. Write-back

### 9.1 The syncer

One kernel thread wakes once a second. Each writable mount writes what has been dirty for more than 30 seconds
(`sync_aged`). One delay is used for everything, where FreeBSD has 30, 29 and 28 seconds for files, directories and
metadata. File data goes too, on UFS and FAT, once every 30 seconds. A mount being unmounted writes itself out instead.

### 9.2 One writer per page

A write-back (`Object::sync`) writes copies of its pages, so two of the same page could reach the disk in the wrong
order. A page is therefore written by one walk at a time, as FreeBSD's `vm_object_page_clean` keeps it busy:

- A second `sync` passes over what an older one has yet to reach or is writing now. It does not wait, because the older
  one's pager may have called it (out of space). It asks the older one to write again what is dirty once its piece is done.
- `Object::sync_waiting` (`fsync`, `msync`) waits for the older ones, so what was dirty on entry is written.
- `Object::start_sync` marks pages clean before the pager takes or refuses their write. A `sync` waits for that moment
  to pass, and does not take such a page for written.

### 9.3 `fsync` and friends

`fsync` writes the vnode's dirty pages and metadata (inode, indirect blocks, and with soft updates the directory
entries it depends on), waits, then sends a cache flush (`BIO_FLUSH`). A disk with no volatile write cache
(`can_flush` false) refuses the flush with `EOPNOTSUPP` without a device command, and that is not an error.
`fdatasync` skips metadata that only timestamps changed. `sync(2)` starts writes on every mount and returns.
`unmount` and `reboot` write everything, wait and flush.

### 9.4 Throttling

- Buffers: past a high watermark of dirty bytes, the writer that crosses it starts writes of the oldest until what is
  not yet going out is under the low watermark.
- Pages: a writer that finds more than `dirty_limit` pages dirty in all files (sized from memory) writes its own file's
  pages back before returning.

## 10. File systems

The built-in types are `devfs`, `tmpfs`, `tarfs`, `ufs`, `msdosfs`, `nullfs`, `fdescfs` and `cd9660`. Modules
register more at run time (§16.1); `zfs` is one.

### 10.1 devfs

Nodes appear and disappear as devices are published and withdrawn: disks and partitions (`nda0`, `nda0p1`, `ada0`,
`vtbd0`), terminals, `null`, `zero`, `random`, `urandom`, `devctl`, `pci` and the rest, with FreeBSD's names, modes
and owners. More instances can be mounted, including in jails, with `devfs(8)` rulesets (`sys/vfs/src/devfsrule.rs`).
Opening a disk node gives raw block access (`read`, `write`, `DIOCG*`), which `fsck_ffs` and `newfs` use.

### 10.2 tmpfs

A writable in-memory file system. File data lives in anonymous VM objects, which swap. Directories are sorted maps with
FreeBSD's cookie scheme. Options: `size`, `inodes`, `mode`, `uid`, `gid`. `statfs` follows FreeBSD's tmpfs. It keeps
extended attributes but no ACLs.

### 10.3 UFS2

`lib/fs/ufs` holds the format and an engine over `BlockIo`; each call takes the implementation's context (`Sleepable`
in the kernel, `()` on the host and in the loader). In the kernel `BlockIo` is the buffer cache; file data goes
through the page cache, and the engine maps offsets to disk blocks and allocates them.

**Reading** covers the superblock and its checks (magic, sizes, `fs_clean`, check-hash `fs_metackhash`), inodes,
direct and indirect maps, directories, symbolic links, holes and `statfs` from the summary.

**Writing** uses FreeBSD's allocation policies (cylinder-group preference, `dirpref`, fragment reallocation,
`blkpref`), so layout and performance resemble FreeBSD's. It maintains check-hashes. Without soft updates, metadata is
ordered as FreeBSD does it: synchronous writes where order matters, everything else delayed. `fs_clean` is cleared on a
read-write mount and set on a clean unmount. UFS keeps both extended attribute namespaces in the inode's area, with
POSIX.1e ACLs on an `acls` mount (or `tunefs -a`) and NFSv4 ACLs on an `nfsv4acls` one (or `tunefs -N`). Directory
lookup in large directories is hashed (FreeBSD's `dirhash`).

**Soft updates** (`softdep.rs`, `FS_DOSOFTDEP`). All metadata is written delayed; each change is an item with the
waits FreeBSD's rules give it.

- A block pointer waits for its group map and its contents. An allocated inode waits for its group.
- A direct pointer set again before the last reached the disk replaces that one (`allocdirect_merge`). It goes out in
  place of what the disk holds; moved fragments the disk never pointed to are freed; moved data is written only where
  it is now.
- A directory entry waits for the inode it names, written with its new link count. A new directory's entry also waits
  for its first block and its parent's link.
- A free waits for the inode (and any kept indirect block) to be written without the pointers. A disk link count drops
  only once the entry holding the link is gone there.

Waits are ordered by stamps taken with the buffer held; an inode's waits attach when it is copied into its block.
Before each write the buffer cache asks the tracker (the write hook). What may not go out yet is rolled back in a copy,
and the buffer stays dirty: inode pointers and size (as `initiate_write_inodeblock_ufs2`), indirect pointers, and
directory entries (inode number and type); an inode whose group is unwritten goes out zeroed. Frees and link drops
become deferred work that the syncer does once a second through in-core inodes shared with the vnodes
(`Inode::effnlink` is the count everyone sees meanwhile).

What never reached the disk is not waited for, as in FreeBSD. The link of an entry removed before any write carried it
drops in the remover. A file emptied while its inode is still zero on disk has its blocks freed at once, and the inode
too if nothing names or waits on it. A directory's removal stays deferred.

`fsync` writes only the buffers the file needs (pointers' groups and blocks, indirect blocks, inode, then the entries
naming it). `sync` and unmount repeat until nothing waits. Out of space, due frees are done and allocation retried.

Three rules go beyond FreeBSD's so that a second `fsck` also finds nothing: a pointer to an indirect block empty on
disk never goes out; partial truncation disconnects the kept tree before cutting it; a failed `balloc` gives back the
indirect blocks it made.

**The journal** (SU+J, `FS_SUJ`; `journal.rs`). With a journal (`newfs -j`, `tunefs -j enable`), every change of a
name or of a block's owner is recorded in `.sujournal` before the metadata reaches the disk, in FreeBSD's format
(`struct jsegrec`, `jrefrec`, `jblkrec`), so `fsck_ffs -p` replays it instead of a full check. The mount shows
`MNT_SUJ`. An unclean journaled file system mounts read-only (read-write only if forced), and `rc`'s `fsck -p`
replays it.

- A record is made, under the tracker's lock, before its change to a buffer. The journal is written before any
  metadata buffer (except the superblock) and before file data.
- Records are retired by checkpoint, not one at a time: when the tracker is idle a mark is taken, every buffer dirty
  then is written, open unlinked files are recorded again, and all segments before the mark are retired
  (`jsr_oldest`).
- New operations wait for a checkpoint once the journal is half full, counting what pending work will record. Live
  segments are never overwritten: if the journal runs out, the superblock goes out without `FS_SUJ` first and the file
  system runs on soft updates alone until its next clean mount.
- A truncation names, entry by entry, only what a kept indirect block loses; a block freed whole is named by the record
  of what pointed at it, and `fsck_ffs` follows it down.
- A rename keeps the old name on disk until the new one is there, and a moved directory's `..` waits for its new name;
  otherwise a replay finds an unexplained link count. The old slot is not free until then; the directory index leaves
  it out and asks the tracker about such chunks again, two per insert.
- A name whose removal is held is made again in the same slot, so a crash finds it once. Made elsewhere, both could be
  on disk; `fsck_ffs` accepts that and nothing later copes. Changes of one directory chunk (a sector) that wait only on
  each other go out in one write.
- `fsync` writes the new names of the directories above the file too (`softdep_fsync`), or a replay frees the
  directory and the file with it.
- A directory that grows a chunk within its allocated space gets no new pointer to wait on: an entry past the old end
  waits for the inode with the new size, and `fsync` writes it.
- A freed inode number is not reused as the other kind (directory or not) until its group is written with it free,
  otherwise the replay can push the group's directory count below zero, which FreeBSD refuses to mount. FreeBSD 15.1
  does not hold the number back.
- A moved directory's `..` waits for its new parent to be named on disk, all the way up. Removing or replacing a
  directory waits for removals held for renames that take a name of it or are in it, or that its removed subdirectories
  wait for. Ancestors wait for the renames only, not each level below.
- An indirect block freed with its subtree is freed in stages: data first, then each level once the groups of the level
  below are written (`indir_trunc`), so a replay can find what hung under it.
- All chunks of a new directory fragment are made valid empty chunks, since replay reads blocks the size does not cover
  yet.

After a replay a full check may still report what the journal does not carry (block counts, summary, a size past the
last block, a directory briefly with two names). FreeBSD's journals leave the same, and the tests list them.

### 10.4 msdosfs

`lib/fs/fat` holds FAT12/16/32, VFAT long names (with FreeBSD's short-name generation) and FSInfo. A file is identified
by where its directory entry lies, and its number is FreeBSD's file ID for that place (a directory's from its first
cluster). A rename moves the entry; an in-use file's vnode keeps its number, recorded so lookups still find it. The ESP
mounts at `/boot/efi` read-write. Names, local time zone (no `-L`) and `stat` match FreeBSD's msdosfs. There is no
`kiconv`: names are ISO 8859-1.

### 10.5 nullfs

A second view of a directory (or, with `VFCF_FILEMOUNT`, a regular file) of another mount (`sys/vfs/src/nullfs.rs`).
Each nullfs vnode stacks on the lower vnode and holds a use of it; its number is the lower file's and its node passes
every operation down.

- **Data.** Reads, writes, `fsync` and the VM object are the lower vnode's; the layer caches nothing and a mapping maps
  the lower pages.
- **Per-file state** (advisory locks, writer and text counts for `ETXTBSY`, a FIFO's pipe, a bound socket) is the lower
  vnode's (`Node::lower`). Sockets bind at the lowest vnode unless the mount says `nounixbypass`.
- **Names are not cached here.** Each lookup asks the lower directory. `getcwd` uses `Node::vptocnp`.
- **Changes are made below through the generic layer** (`create`, `link`, `remove`, `rmdir`, `setattr`), after this
  layer's checks with the caller's credential; the lower call runs as the superuser. A rename is delegated whole before
  any lock is taken (`ops::rename`), since the lower rename lock must not be taken under vnode locks. Ends on different
  mounts are `EXDEV` first; a read-only layer is `EROFS`.
- **`stat`** reports lower attributes with this mount's `st_dev`; **`statfs`** the lower mount's counts and type;
  `MNT_LOCAL` follows the lower mount.
- **Idle vnodes** are kept while the mount caches (`cache`, default) and dropped with their last use under `nocache`.
- **Removals below.** A mount records its layers (`Mount::add_upper`); removing or replacing a file lets their idle
  vnodes go, top first, so the file is freed when unused.
- **Mount and unmount.** `from` or `target`, of the covered vnode's kind; a nullfs vnode covering its own lower vnode
  is `EDEADLK`. A busy layer unmounts only if forced. The lower mount does not unmount while a layer is on it, forced
  or not. `MNT_UPDATE` accepts only `export`. Jails need `allow.mount.nullfs`.
- **inotify.** A watch placed on a nullfs vnode is kept on the lower vnode, and what is done to a nullfs vnode is told
  to the lower vnode's watches (`sys/vfs/src/inotify.rs`), as FreeBSD's nullfs passes `VOP_INOTIFY` and
  `VOP_INOTIFY_ADD_WATCH` down: a watch through the layer hears changes made below, and one below hears changes made
  through the layer, each once. Such a watch keeps the lower vnode in use, not the layer's.

Locks: an operation holds this layer's vnode locks, then takes the lower ones (parent before child per layer); nothing
below calls up. A layered load gets the lower vnode from its mount, so the `vget` class nests, always upper first.

### 10.6 fdescfs

`/dev/fd` as FreeBSD 15's fdescfs shows it (`kernel/src/fs/fdescfs.rs`). The root (number 1) lists the caller's
descriptors; descriptor `N` is a character device numbered `N + 3`, mode `0555`, timed at boot (its directory entry is
numbered `N + 5`). One vnode serves every process's `N`; opening it shares the descriptor (`dup_fd`).

- `linrdlnk` makes entries report as symbolic links that lookup does not follow; `readlink` gives the vnode's path or
  `anon_inode:[unknown]`, and opening still shares the descriptor. `rdlnk` makes them followed links. `nodup` makes a
  vnode descriptor look up as that vnode, so an open is a new open and directories can be walked.
- The descriptor table is locked before vnodes, so fdescfs answers lookup, `readdir`, `readlink` and `setattr` from
  hooks called without the vnode lock (`lookup_unlocked` and so on), taking the table with a try-lock.
- Access to `N` is what its descriptor was opened for. Names cannot be made or removed. `setattr` goes to the
  descriptor's file and needs what the same change through the descriptor would (`FDESC_SETATTR`).
- Mounts are never `MNT_LOCAL`, `statfs` shows only `MNT_IGNORE`, `MNT_UPDATE` is `EOPNOTSUPP`. Jails need
  `allow.mount.fdescfs`.

### 10.7 cd9660

Read-only ISO 9660 with Rock Ridge (IEEE P1282 over SUSP) and Joliet, as FreeBSD 15's cd9660 reads them.
`lib/fs/cd9660` is the engine; `kernel/src/fs/cd9660.rs` reads records through the buffer cache and file data through
the page cache, with a pager over each file's single extent.

- Volume descriptors from block 16 plus `ssector`: primary, or Joliet supplementary when Rock Ridge is not used; High
  Sierra too. Options: `norrip`, `nojoliet`, `gens`, `extatt`, `brokenjoliet`, `uid`, `gid`, `mask`, `dirmask`,
  `ssector`. `kiconv` is not supported.
- A file's number is where its record lies; a directory's where its data starts.
- Without Rock Ridge, names are lower-cased with versions dropped and only the last version listed; lookups ignore case
  and version. `getdirentries` reports `DT_UNKNOWN`.
- `stat`: masks and mount owner applied, `st_blocks` the size in whole 512-byte blocks, `st_blksize` a page, no birth
  time, generation 1.
- Everything read is untrusted: records are checked against their block, System Use entries against their record, and
  a short entry gives the record's defaults; a malformed Rock Ridge root fails the mount (`EINVAL`).

It mounts from a disk, such as a vnode memory disk (`mdconfig -a -t vnode -f image.iso`).

### 10.8 tarfs

A ustar archive in memory, read-only, as FreeBSD's tarfs (`sys/vfs/src/tarfs.rs`). It is the memory-disk root the
loader preloads. Implied directories get mode 0755, hard links share a vnode, and devices and FIFOs are skipped.

## 11. Mounting

- `nmount(2)` takes FreeBSD's option vector (`fstype`, `fspath`, `from`, `errmsg`, `ro`, `rw`, `update`, `noatime`,
  `nosuid`, `noexec`, `sync`, `async`, and each type's own). `mount(2)` is the old interface; `unmount(2)` takes
  `MNT_FORCE`. Types appear in `vfs.conflist`. `vfs.usermount` lets users mount and unmount.
- `statfs`, `fstatfs` and `getfsstat` report FreeBSD's `struct statfs` (checked by `abi-check`), including `f_fsid`,
  flags and the `mntfromname`/`mntonname` strings.
- **Root.** The loader names the root in `vfs.root.mountfrom`: the `/` line of `/etc/fstab` on the UFS2 file system it
  loaded the kernel from (such as `ufs:/dev/gpt/rootfs0`), or that partition as `ufs:/dev/gptid/<uuid>`. When
  `EFI/ABYSS/CMDLINE` already names a `ufs:` root, the loader takes the kernel from that partition first; otherwise the
  first `freebsd-ufs` partition on its disk with a kernel (a disk can hold another FreeBSD whose root comes first). The
  kernel mounts it read-only, waiting up to 3 seconds for the disk, and falls back to the memory disk. A disk is found
  by device name, `gpt/<label>` or `gptid/<uuid>`. `zfs:POOL/DATASET` roots are in [zfs.md](zfs.md) §12.
- With `init`, `rc` mounts what `fstab` says. Without it the kernel mounts tmpfs on `/tmp` and the ESP on `/boot/efi`.
- `mount -u` moves UFS2 between read-only and read-write. Read-write loads the summary (counted from the groups with
  soft updates) and marks the file system dirty, refusing an unclean one. Read-only writes everything and marks it
  clean. Soft updates are set up when the file system is opened, so a root made read-write has them (`MNT_SOFTDEP`
  shows only while read-write).
- At power-off every file system is unmounted, the root last and forcibly, so a UFS2 root is left clean.
- **A disk has at most one mount**, read-only ones included: a second, under any of its names, is `EBUSY`
  (`Disk::claim_for_mount`, held to the end of the unmount). Two mounts cache the same blocks and undo each other's
  writes; on FAT32 an unmount rewrites the first FAT block and can destroy files a second mount wrote. Read a mounted
  ESP through `/boot/efi`. Disks are held by GEOM's access counts (`sys/storage/src/hold.rs`), so node opens, mounts,
  swap, claims and partition tables refuse each other as FreeBSD's providers do.
- A mount is busy while lookups cross it. Unmount without `MNT_FORCE` is `EBUSY` while vnodes are in use; with it they
  are doomed.

## 12. Advisory locks

`flock(2)` and `fcntl` `F_GETLK`/`F_SETLK`/`F_SETLKW` (and the OFD forms) are kept per vnode as FreeBSD's `lf_advlock`
keeps them: byte ranges, shared and exclusive, merged and split. `F_SETLKW` detects deadlock and returns `EDEADLK`.
Locks go when the owner closes or exits. The generic layer implements them for every file system
(`sys/vfs/src/lockf.rs`).

## 13. Permissions

Access follows FreeBSD's `vaccess`: owner, group and other bits, root's bypass except execute (which needs some execute
bit), the sticky bit on directories, and `chflags` flags (`schg`, `uchg`, append-only). Every check takes the caller's
credential. ACLs are POSIX.1e or NFSv4 (`sys/vfs/src/acl.rs`, `acl_nfs4.rs`). NFSv4 lists follow PSARC/2010/029
semantics only (`vfs.acl_nfs4_old_semantics` is 0). On an NFSv4 mount the generic layer uses `VADMIN`, `VDELETE`,
`VDELETE_CHILD`, `VAPPEND`, `VWRITE_ACL`, `VWRITE_OWNER` and `VWRITE_ATTRIBUTES`, inherits lists at creation and
rewrites them after `chmod`. A file system can decide access itself (§16.3).

## 14. Testing

| Level | What |
|---|---|
| Host, `sys/vfs` | lookup, create, rename, unlink and cache invalidation against a test file system; random operations against a model |
| Host, `lib/fs/*` | images made by FreeBSD tools read; random workloads applied and checked with `fsck_ffs -f -n` / `fsck_msdosfs -n` on the server (`cargo xtask fs-check`) |
| Host, soft updates | random workloads over a cache that writes back in random order and crashes at random points; `fsck_ffs -p` must preen every image |
| Kernel | ktests for the vnode, name and buffer caches, syncer and throttling |
| User | C tests of syscall semantics and errnos, also run on FreeBSD |
| Conformance | `pjdfstest` on tmpfs, UFS2, UFS2 with NFSv4 lists and ZFS (`cargo xtask pjdfstest`) |
| Stress | FreeBSD's `fsx`, built from the FreeBSD tree on the server and never vendored (it is APSL) |
| Crash | `cargo xtask crash-test` kills the VM during a workload (`--journal` for SU+J); `fsck_ffs -p` must repair |
| Differential | the same workload on FreeBSD and here, outputs compared |

## 15. Performance

Parity is defined in [performance.md](../dev/performance.md): each component's geometric mean within 2% of FreeBSD 15.2 on the
same machine. The file-system suite (`p5`, and `zfs` for ZFS) measures name-cache hits and misses, large directories,
create/unlink/rename storms, UFS2, tmpfs and ZFS I/O, `fsync`, extraction of `base.txz`, `find /` and `fsx`. The design
that serves it: the lockless walk (§6.2), one page cache with clustering and read-ahead (§8), FreeBSD's allocation
policies, no extra locked instructions (§2), and hashed directories.

## 16. Interfaces for file systems in modules

These are general and are tested without ZFS by `ktest_fs.ko`, a small file system that keeps its data outside the
pages.

### 16.1 Types at run time

A registry (`sys/vfs/src/types.rs`) holds built-in and module types. A type names itself, takes the raw `nmount`
options, answers `MNT_UPDATE`, sets its mount's flags itself (`FileSystem::mounted`), and pins its module until every
`Mount` of the type is gone. `vfs.conflist` and `getvfsbyname` list module types; the old `mount(2)` refuses them
(`EOPNOTSUPP`).

A module's mount keeps its file system and type hold in one `Arc` that `Mount::fs` lends (FreeBSD's `mnt_ref`). Every
unmount ends the mount (`Mount::end`): the `Arc` is taken out, its loans drain, the file system goes, then the hold.
Later calls meet a dead file system, so a module unloads although a forced unmount left a file open. A built-in type
lends a plain reference and pays nothing. A mount the type made but the VFS did not attach is unmounted
(`Namespace::abandon`). A module's files cannot use `Vnode::resident`, which the kernel would keep a pager over for
good.

Jail parameters `allow.mount.<type>` are a fixed list (`zfs` among them); registering a type does not add one.

Open: `FileSystem::unmount`, called after every vnode is reclaimed, can still fail (UFS's final write), leaving a mount
with no files. FreeBSD's `ffs_unmount` flushes first and fails whole.

### 16.2 Exports

`vfs`, the page cache, the pager and `vm` objects are exported to modules (`vfs::page_ops`).

### 16.3 Deciding access

With `FileSystem::decides`, `vfs::ops` keeps only the structural checks (read-only mount, `.` and `..`, kinds, mount
points, `ETXTBSY`) and the file system decides access, sticky and flag checks, owner rules in `setattr`, the new file's
group and set-group-ID bit, and inheritance. `Node::access` answers `VOP_ACCESSX`; `SetAttr::now` carries
`VA_UTIMES_NULL`. The caller's credential reaches the node operations. nullfs decides when the file system below does.
For such a file system, `ENOTEMPTY` and the subtree check are left to it, after its access checks, and `truncate(2)` by
path asks it for write access. A read-only mount's `EROFS` is left to it too.

Other hooks: `get_acl`/`set_acl`/`check_acl` (asked on the lowest vnode first), `pathconf` per node, `vnode_ioctl`,
`limits_writes` (the file system refuses a write over `RLIMIT_FSIZE` itself), `can_allocate`
(`posix_fallocate` answers `EOPNOTSUPP` when false), `user_may_unmount`. `RegularNode::write_with` receives
`IO_APPEND`, `IO_NDELAY`, `IO_DIRECT` and `IO_SYNC`/`IO_DATASYNC`.

Open: `Node::attr` takes no credential and cannot fail, so ZFS's `ACE_READ_ATTRIBUTES` check for a non-owner on a
non-trivial list is missing.

### 16.4 NFSv4 ACLs

`ACL_TYPE_NFS4` is in the `__acl_*` calls (checked by `abi-check`); UFS mounts with `nfsv4acls` (§13). FreeBSD's
`sys/acl` tests 00 and 02 pass as on FreeBSD.

### 16.5 A cache of the file system's own

A file system whose data is not in the pages copies to and from resident pages without creating them (`mappedread`,
`update_pages`), purges ranges and changes sizes, and supplies a pager that may sleep and take locks. The order
between page busy and its range lock is: unbusy, take the range lock, grab again (FreeBSD's `zfs_getpages`).

`vfs::pager::Detachable`, kernel code, stands between an object and a module's pager. At reclaim the pages are written
back, write access is taken from mappings (`Object::remove_write`), the pager is detached once no call is inside it and
dropped in the module, and only clean pages are removed (`Object::remove_clean`). The mapping is then plain memory,
reading zero and keeping stores with no signal. A write-back after the detach fails, so a page whose writing failed
stays dirty and resident, as on FreeBSD's ZFS. A detached pager's failed write-back is not an error (`Pager::gone`).

### 16.6 No page faults under file system locks

A file system that sets `no_fault_io` (`MNTK_NO_IOPF`) gets copies that do not fault (FreeBSD's `vn_io_fault`):
`Vnode::read_at` and `write_at` take the vnode's range lock (appenders lock the whole file), try the transfer with
`Uio::set_no_fault`, and where a copy would fault, bring the pages in with no file system lock held
(`Uio::prefault`) and continue. A read tries the whole transfer first; otherwise, and for writes, at most
`io_hold_cnt` pages of one buffer go at a time. A page that cannot be had fails the piece with nothing moved
(`EFAULT`, a write leaving the file as it was). Without this, `write(fd, mmap(fd))` deadlocks.

### 16.7 Identity

`FileSystem::fsid` gives `f_fsid` and `st_dev`, separate from the mount's internal ID (used for cross-device checks and
name-cache purges). `FsStats` carries `f_namemax` and `f_iosize`.

### 16.8 `copy_file_range`

When both files' lowest vnodes are of one type, `copy_file_range` goes to `FileSystem::copy_file_range` (`None` falls
back to the generic copy), with both credentials, both ranges range-locked, both offsets held, and the length cut to
`RLIMIT_FSIZE` first. The generic copy writes as `write` does and refuses `COPY_FILE_RANGE_CLONE` with `EOPNOTSUPP`.
`_PC_CLONE_BLKSIZE` comes from the file system. The two credentials are both the caller's: files keep no opener
credential.

### 16.9 Unmount order

`begin_unmount(force)` runs before the busy check; it may refuse, quiesces the file system's own holders and, under
force, makes new operations fail. `unmount_aborted` is called if the unmount does not happen. Shutdown's unmount is
forced.

### 16.10 Mount on lookup

A node whose `automount` is true is mounted when a lookup first crosses it (`FileSystem::cross`); `before_unmount`
lets the parent's file system take such mounts down first. ZFS snapshots use this.

### 16.11 File handles

`getfh`, `lgetfh`, `getfhat`, `fhopen`, `fhstat`, `fhstatfs`, `fhlink`, `fhlinkat` and `fhreadlink` are in
`kernel/src/syscall/handle.rs`. A handle is the mount's identity and a `Fid` that the file system makes (`FileSystem::handle`) and
finds a vnode by (`by_handle`). UFS, ZFS, msdosfs, cd9660, tmpfs and `fusefs` have them, nullfs passes on those of the file system
below, and elsewhere (devfs) the default is `EOPNOTSUPP`. A `Fid` holds what FreeBSD's does: on UFS the inode's number and
generation (`struct ufid`), on msdosfs where the directory entry lies (`struct defid`), on cd9660 the file's number and first
block (`struct ifid`), on ZFS the object number and generation, and for a file of a mounted snapshot the snapshot's too
(`zfid_short_t`, `zfid_long_t`; ZFS answers `EINVAL` or `ENOENT`, not `ESTALE`). What a program passes is checked before anything on the disk is read as an inode or an entry; a handle
that names no file is `ESTALE`. On UFS a removed file's handle goes stale when its inode is freed, which soft updates put off,
as on FreeBSD; FAT has no generation numbers, so a handle there names whatever file has that entry now. The calls are for the superuser outside jails, as a handle goes past every directory on the way.

### 16.12 Files that are elsewhere

[`fusefs`](fusefs.md) keeps nothing itself: its server is a program. A mount whose `tracks_opens` is true is told of each open and
close, and one whose `is_remote` is true is asked again for sizes that others may change. Both are read once per mount.
