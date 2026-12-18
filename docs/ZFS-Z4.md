# OpenZFS: stage Z4 (ZFS root)

Status: **design** (2026-12-18). Stage Z4 of [ADR-0038](adr/0038-openzfs.md), after
[ZFS-Z3.md](ZFS-Z3.md). It is also steps I.2 of [INSTALLER.md](INSTALLER.md) §10 (without GELI,
which waits for `geom_eli`) and S8 of [MODULES.md](MODULES.md) §10. The behavior reference is
FreeBSD 15.2: `stand/libsa/zfs` for the loader, `sys/contrib/openzfs/module/os/freebsd/zfs/spa_os.c`
(`spa_import_rootpool`) and `sys/kern/vfs_mountroot.c` for the kernel.

## 1. What Z4 delivers

An installed system whose root is a ZFS dataset boots: the loader finds the pool, lists its boot
environments, reads the kernel, `loader.conf` and `zfs.ko` from the chosen one, hands the kernel
`zfs.ko` as a preloaded module and `vfs.root.mountfrom=zfs:POOL/ROOT/BE`; the kernel loads the
module, imports the pool, mounts the dataset as root, and `init` runs from it.

**Exit.** As ADR-0038 has it: an installed ZFS root boots in QEMU on both architectures, and on the
X870E. The X870E half is run only after the owner's go (CLAUDE.md: AbyssBSD writes only to that
machine's second NVMe, and the root steps go through a script the owner runs); until then Z4 is
*done in QEMU*. In full:

1. `lib/fs/zfs-boot` reads pools FreeBSD 15.2 made (single disk and mirrors; `lz4`, `lzjb`, `zle`
   and uncompressed; fletcher4, SHA-256 and the label checksums) and pools our `zfs.ko` made:
   lists `ROOT/*`, reads `bootfs`, resolves paths and symbolic links, reads files of every block
   shape (holes, indirect levels, embedded data). It refuses what it cannot read (RAID-Z,
   `gzip`/`zstd`/dedup'ed blocks, unknown required features) with a named error, never panics on
   bad input, and is fuzzed.
2. `loader-efi` scans `freebsd-zfs` partitions, picks the pool by `bootfs` (or the newest), lists
   the environments, and boots the kernel from the chosen one as it does from UFS today, with
   `loader.conf` honored from the pool (`zfs_load="YES"` and the other `*_load` lines).
3. The bootproto carries preloaded modules (S8); the kernel loads them before it mounts the root.
4. The kernel mounts `zfs:POOL/DATASET` as root (`vfs.root.mountfrom`), read-only first, then
   `mount -u` makes it writable as `rc` does for UFS; `zpool import` finds the pool as imported,
   and `zpool status` shows it.
5. An xtask-built installed image (a pool made by FreeBSD 15.2 on the build server, filled from
   the same tree as the UFS image) boots to the shell and runs the existing shell case on both
   architectures; a second case boots a pool made by our own `zpool`; a third boots a second boot
   environment chosen through the loader's variable, and a one-time activation.
6. A UFS system carries no ZFS code and no module: the UFS cases are unchanged.
7. Speed is recorded for the boot (time to the shell), not gated.

## 2. Decisions

1. **Where the reader lives.** `lib/fs/zfs-boot` (the ADR says `lib/zfs-boot`; `lib/fs` is where
   `ufs`, `fat` and `cd9660` are). `no_std` with `alloc`, `forbid(unsafe_code)`, BSD-2-Clause, the
   block device a trait (an image on the host, the firmware's Block I/O in the loader).
2. **Written from the format**, with `stand/libsa/zfs` as a behavior reference (BSD-licensed, and
   the OpenZFS documentation of the on-disk format). Nothing is transliterated.
3. **What it reads.** Vdev trees of one disk, mirrors (first child that reads and checksums), and
   a root at `ROOT/BE`. No RAID-Z in the first version (FreeBSD's loader reads it; the installer's
   first layout is a single disk). Compression `lz4` (the installer's default), `lzjb`, `zle`,
   off; `zstd` and `gzip` are refused as a named error.
4. **No writes.** Not even the boot environment block: a one-time activation (`bectl activate -t`)
   is read and acted on, and its clearing is the first thing `zfs.ko` does after the import
   (which FreeBSD's `loader` does itself; ours cannot yet).
5. **Preload** (MODULES.md S8): the loader reads the files named by `*_load` from the root
   dataset (`/boot/kernel/zfs.ko`, as FreeBSD names modules), puts them in memory, and the
   bootproto lists them (`name`, address, length). The kernel's module loader takes a buffer.
6. **Root import.** FreeBSD's `spa_import_rootpool` imports by the pool's guid (the loader passes
   `vfs.zfs.boot.guid`... through `vfs.root.mountfrom` and the environment); ours is
   `zfs.ko`'s `abyss_zfs_mountroot(pool, dataset)`, which opens the disks by name, imports the pool
   read-write (as the kernel will use it), and returns a mount for the namespace.
7. **GELI**: not here (`geom_eli`); the X870E's encrypted layout waits.

## 3. Steps

| Step | Work | Exit |
|---|---|---|
| **Z4.1** | `lib/fs/zfs-boot`: labels, uberblocks, block pointers, checksums, the compressions, the block tree, the MOS, the DSL, ZAP (micro and fat), the ZPL (system attribute and old znodes), paths; host tests against FreeBSD-made pools (`tests/corpus/zfs`) and a fuzz target | Lists `abz1ord`'s datasets, resolves paths in it, and every file's `sha256` is `ord-sha256.txt`'s |
| **Z4.2** | `loader-efi`: the partition scan, the pool and boot-environment choice, kernel and `loader.conf` from the pool, `*_load` modules, the bootproto's module table (version 5) | A host test of the choice; the loader boots the UFS cases unchanged and the memory-disk cases |
| **Z4.3** | Kernel: load the preloaded modules before the root; `abyss_zfs_mountroot`; root `mount -u` writable; the unmount at shutdown and the pool's export | A test root pool in QEMU boots to the shell (both architectures) |
| **Z4.4** | xtask: the ZFS root image (FreeBSD builds the pool), the cases above, the boot environment case; docs; the speed record | The §1 exit, in QEMU |
| **Z4.5** | The X870E: the owner's go, the second NVMe | The machine boots a ZFS root |

## 4. Progress

(Appended as steps finish.)
