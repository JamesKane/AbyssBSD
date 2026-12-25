# File systems in user space: `fusefs`

Status: built

`fusefs.ko` provides `/dev/fuse` and the file system type `fusefs` on both architectures, so stock 15.2 `mount_fusefs` and
programs built on `libfuse` work unchanged. It speaks protocol 7.35, as FreeBSD's does, with servers from 7.4 on. The behavior
reference is FreeBSD `release/15.2.0`'s `sys/fs/fuse` (BSD-3-Clause). The message formats come from its `fuse_kernel.h`,
offered under GPL-2.0 or BSD-2-Clause and used here **under BSD-2-Clause**. Linux's `fs/fuse` and the GPL parts of `libfuse`
are never consulted.

## 1. What it serves

- Every operation FreeBSD's sends: lookups, attributes, listings, links, creation and removal, reads, writes, `fsync`, record
  locks, extended attributes, `lseek` for holes, `posix_fallocate`, `fspacectl`, `copy_file_range`, block maps, interrupts.
- Three ways to cache data, by `vfs.fusefs.data_cache_mode` and what the server agrees to: none, written through, written back.
- Shared and private mappings, programs run from it, read-ahead (`F_READAHEAD`, `MNT_NOCLUSTERR`).
- The notifications "entry changed" and "inode changed". The others are `ENOSYS`, as on FreeBSD.
- File handles (`getfh`, `fhopen` and the rest, [VFS](vfs.md) §16.11), if the server agrees to `FUSE_EXPORT_SUPPORT`.

A machine that does not load it pays for a few flags, read once at each mount.

## 2. The module

| Place | Holds |
|---|---|
| `modules/fusefs/engine` | What can be decided without a kernel, run under host tests: the messages and their sizes, the queue of a session and what a daemon's write does to it, the agreement made by INIT, mount options, the cache of names, a file's attributes and handles |
| `modules/fusefs/src` | Load and unload, `/dev/fuse`, waiting for replies, the file system's operations, its pager, sysctls |

**The daemon is not trusted.** Anybody may be allowed to mount (`vfs.usermount`), so whatever it writes is untrusted input: every
length is checked against what was asked before a field is read, every number that names something is looked up, and a daemon
that breaks the framing loses its session, as on FreeBSD. It may also never answer; what that can hold up is §4.

**A session** (FreeBSD's `fuse_data`) belongs to one open of `/dev/fuse` and has three states, `New`, `Mounted` and `Dead`. A
request goes from queued to sent to answered. A broken write makes the session dead: it gets no more requests, though what it
already read it may still answer. Closing the device answers all that is left with `ENOTCONN`.

## 3. What it asks of the VFS

All of these are described where they are, in `sys/vfs/src/mount.rs` (`FileSystem`) and `node.rs` (`Node`).

| Needed | How |
|---|---|
| Opens and closes (OPEN, FLUSH, RELEASE) | `FileSystem::open` and `close`, called only on a mount whose `tracks_opens` is true; the open file holds an `Opening` |
| Who is asking | The running thread's credential, process and file creation mask, from the kernel's exports |
| A `stat` that fails | `Node::getattr`; by default it is `attr` |
| Attributes and sizes that change behind the kernel | `is_remote`: `mmap`, `lseek` and exec ask again, or do not ask twice |
| Record locks kept by the daemon | `FileSystem::advlock` and `drop_locks` |
| Space: `posix_fallocate`, `fspacectl`, `FIOBMAP2` | `allocate`, `punch`, `block_map` |
| How sequential a file's reads are | `IoFlags::sequence`, counted in `Opening::reads`, to `RegularNode::read_with` |
| A type name for each mount (`fusefs.sshfs`) | `FileSystem::subtype` |

Names expire, which the VFS name cache cannot express. So `fusefs` says its names are not cached there (`name_cache`), answers
`lookup_unlocked`, and keeps its own names with the time each runs out. `getcwd` asks the node (`vptocnp`).

`decides()` is true, as for ZFS: who may do what is the daemon's business, unless the mount says `default_permissions`. Even the
superuser is refused on another user's mount without `allow_other`, so the module checks this in its own operations as well,
since the generic walk does not ask on the superuser's behalf.

## 4. Waiting

A request waits in the thread that made it. By default only `SIGKILL` ends the wait; with the option `intr` any signal does, and
the daemon is told by INTERRUPT. `timeout=` bounds it, by default 60 seconds; 0 is no limit.

- **Lookups wait with no vnode lock held**, so a daemon that does not answer holds up those who ask it, and nobody else who
  walks past the mount point. Operations that FreeBSD does under the vnode's lock (write, setattr, create, rename) hold it here
  too. `load` never waits: a lookup's reply already carries the attributes.
- **Threads of the kernel's own wait at most 10 seconds**, whatever the mount says. The laundry thread and the syncer pass over a
  session that owes an answer; its pages stay dirty for `fsync`, `msync`, the last close, or a later round. The page daemon
  never writes these pages itself.
- **A vnode is reclaimed under a directory's lock only if its own is free** (`Vnode::try_reclaim`), since the daemon chooses which
  file an answer names. Otherwise the lookup fails with `ESTALE`.

Open: a daemon that shows two directories as each other's children can set two `rmdir` calls waiting for each other, as on FreeBSD.

## 5. Cached data

A regular file has a memory object from its first open, whose pager is the daemon. Reads fill it in whole blocks of 64 KiB, more
of them at once for a sequential reader. A write goes into it a block at a time, with the rest of the block read first where the
file has one. Written through, the exact bytes are sent before they are cached. Written back, whole pages are sent up to the
file's end, by runs as a sequential writer goes on, and by the syncer after 30 seconds.

What was read is cached only if nothing changed meanwhile: `Data::stamp` moves at each write and each invalidation, and
`Object::offer` refuses a page read before that. If the server says a file has another size than the kernel knew, clean pages
go and dirty ones stay.

## 6. Testing

- `cargo test -p fusefs-engine`: the messages and every decision about them.
- `cargo xtask --remote kyua --only sys/fs/fusefs`: FreeBSD's own suite, a mock daemon with 47 programs. They pass as on 15.2,
  but for one case of `write`, `WriteBack.mmap_direct_io`. It expects zeros where a program stored data in a mapping, which is a
  fault of FreeBSD's.

`ctl` needs the CAM target layer and stays listed as unsupported.

## 7. Differences from FreeBSD

They are listed in [deviations](../overview/deviations.md).
