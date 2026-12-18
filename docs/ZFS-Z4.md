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
6. **Root import.** FreeBSD's `spa_import_rootpool` finds the pool by name from the loader's
   `vfs.root.mountfrom`. Ours: the kernel mounts the type `zfs` with `MNT_ROOTFS`; the module's
   mount function (`os/root.rs`) reads the labels of every disk, takes the newest label of the
   pool named, builds a root vdev around its top-level vdev, and imports it verbatim
   (`spa_import`, no cache file); the dataset then mounts as any other. The root is mounted
   read-write unless `vfs.root.mountfrom.options` says `ro`, as FreeBSD does for ZFS.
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

- Z4.1 `lib/fs/zfs-boot`: done (6 tests on FreeBSD-made pools; RAID-Z, several top-level
  vdevs and gzip/zstd/encrypted blocks are refused by name).
- Z4.2 loader: done. `boot/loader-efi/src/zfs.rs` scans `freebsd-zfs` partitions of the boot disk,
  chooses the boot environment (`bootfs`, else `ROOT/default`), reads the kernel, `loader.conf`
  and the `*_load` modules (and `zfs.ko` unless `zfs_load="NO"`), and hands the modules over in
  bootproto 5.
- Z4.3 kernel and module: the kernel preloads the modules before the root mount
  (`syscall::kld::preload`), `mount_root_from` knows `zfs:`, and the module imports the pool.
- Z4.4 xtask: `Root::ZfsTests` (makefs `-t zfs`, pool `abzroot`, boot environment
  `abzroot/ROOT/default`), case `ARCH-zfsroot`. PASS on both architectures (2026-12-18).

**Exit, item by item (QEMU):**

1. Reader: `cargo test -p zfs-boot`, 7 tests: single-disk pools FreeBSD 15.2 made (lz4, holes, links,
   embedded blocks, snapshots), a mirror opened with both sides and with either alone, named
   refusals (gzip, encrypted), 120 rounds of damaged images without a panic. Pools our `zfs.ko`
   wrote are read by the case below (the clone the loader boots was made by our module).
2. Loader: the case's log shows `pool abzroot ... boot environment ...`, the kernel, `loader.conf`
   and `zfs.ko` read from the pool; `vfs.root.mountfrom=zfs:...` on the command line chooses the
   environment.
3. Bootproto 5 carries the modules; `kld: preloaded zfs.ko` precedes `Trying to mount root`.
4. The kernel mounts `zfs:abzroot/ROOT/default` as root read-only (unless
   `vfs.root.mountfrom.options` says `rw`); the case's `mount` shows `(zfs, local, read-only`, then
   `mount -u -o rw /` makes it writable and a file is written and read back; `zpool list` shows
   the pool `ONLINE`. (A read-only root owns its objset for writing, which OpenZFS allows: the
   objset has no read-only flag; the mount flags keep it read-only.) Both architectures.
5. The case boots a `makefs`-made pool (FreeBSD 15.2 on the build server) to the shell, writes a
   file, clones `ROOT/default` to `ROOT/second` with our `zfs`, and activates it for one boot
   through `EFI/ABYSS/NEXTBOOT` on the ESP (the loader cannot write ZFS, so one-time settings
   live on the ESP; it deletes the file as it reads it); the second environment has the file, and
   the next reboot is back on `ROOT/default`. It then makes a pool with our own `zpool create` on
   the image's spare partition, fills it with `cp`, exports it, and boots it once through
   `NEXTBOOT` (root `zfs:abzpool2/ROOT/default`, marker file found). All on both architectures.
6. UFS cases are unchanged: `x86_64-nextboot` (UFS) passes on the new loader and kernel.
7. Time to the shell, QEMU on the build server: x86_64 13 to 22 s, aarch64 10 s (recorded, not gated).

Z4.5 (the X870E), 2026-12-18, with the owner's go: done. The machine was identified by the media
NVMe's serial number (24413C804394). The loader tries a `zfs:` root first when the settings ask for
one (a disk with a UFS root beside a pool otherwise boots the UFS one). The partition `abyssbench`
(`nda1p6`, regenerable benchmark scratch) became a `freebsd-zfs` partition with the pool `abzhw`
(`ROOT/default`, `bootfs`), made by the module on the machine, and filled with a copy of the AbyssBSD
root (without `/usr/obj`, `/usr/src`, `/usr/local`, `/opt`, the old kernels), plus the new kernel and
`zfs.ko`. Results on the real machine:

- stock FreeBSD 15.1 imports the pool read-only (ONLINE, no errors) and reads every file;
- `EFI/ABYSS/NEXTBOOT` (`vfs.root.mountfrom=zfs:abzhw/ROOT/default vfs.root.mountfrom.options=rw`)
  plus BootNext boots it twice: `abzhw/ROOT/default on / (zfs, local)`, `zfs.ko` preloaded, ssh up
  in about a minute, writes survive the reboot (read back through the module's own import);
- the boot after it returns to the UFS root (one-time activation), and a clean reboot of the ZFS
  root works.

Two things went wrong on the way. (1) `deploy --loader --reboot` without `--keep` leaves the old
kernel in `/boot/kernel`: a loader with bootproto 5 and a kernel that wants 4 stops silently after
"loader: starting the kernel" and the machine had to be power cycled. A loader change that changes
the bootproto version needs `--keep` (or both files copied) in one step. (2) A reset of the machine
once happened just after the copy, during the first unmount and export of the pool; the same
unmount and export worked later and the pool was intact. No log of it was saved: open.
