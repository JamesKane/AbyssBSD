# OpenZFS ground truth (docs/ZFS.md §8, step 1)

Made by `tests/zfs/capture.sh` on FreeBSD 15.1 amd64 (`release.txt`), 2026-12-13.

- `trace/`: each command of Z1's exit with `ZFS_IOC_TRACE=1`: its ioctls and their name/value lists.
- `zdb-new-pool.txt`: `zdb -dddd` of a pool fresh from `zpool create -m none`, to compare ours with.
  `tests/zfs/exchange.sh` prints the same of a pool of ours.
- `abz1ord.img.zst`: an ordinary 128 MiB pool on one disk, exported: default mount points, a
  dataset with `compression=lz4` and a snapshot, a symbolic and a hard link, an extended attribute
  and an access control list. `ord-sha256.txt` has its files' sums, `ord-status.txt` its status
  after a scrub.

The `zfs_cmd_t` and label offsets of §3 are not here: the build checks them against FreeBSD's
headers.

For step 5, read from the running 15.1 amd64 server (2026-12-13):

- `sysctl-vfs-zfs.txt`: `sysctl -at vfs.zfs`, each name with its type.
- `sysctl-kstat-misc.txt`: the names of `sysctl -aN kstat.zfs.misc`.

## Stage Z2 (docs/ZFS-Z2.md §3, step 1)

Made by `tests/zfs/capture-z2.sh` on FreeBSD 15.1 amd64, 2026-12-14 (`z2/release.txt`).

- `abz2gz.img.zst`: a 160 MiB pool, `compression=gzip-9` with a child at `gzip-1`, holding
  numbers and random bytes, with a recursive snapshot `@capture`. `abz2gz-listing.txt` lists it as
  mounted; `abz2gz-props.txt` has its compression and ratios; `abz2gz-send-md5.txt` the sums of
  `zfs send` of each snapshot, twice (a send decompresses every block, and its stream is the same
  each time); `abz2gz-recv-md5.txt` the sums after the root's stream is received again with
  `gzip-9`, `off` and `lz4`. The `-kld` cases attach a fresh copy (`tests/user/kld.c`,
  `zfs_freebsd_gzip`).
- `z2/abz2pop.img.zst`: a populated 128 MiB pool to mount: files, holes, a FIFO, symbolic and
  hard links, user and system extended attributes, file flags, NFSv4 access control lists with
  inheritance, a set-user-ID directory, set times; the same in a child with `xattr=dir`, and a
  `gzip` child; a recursive snapshot. `z2/abz2pop-listing.txt` is what a mount of it must show:
  `ls -loR`, `getfacl`, `lsextattr` of both namespaces, `sha256` of every file, `getconf -a`.
- `z2/abz2zil.img.zst`: a pool with `sync=always`, frozen (`zpool freeze`) before a series of
  writes, links, renames, removals, truncations, owners, modes, attributes and an access control
  list, then exported: its intent log holds them all, to replay at import.
  `z2/abz2zil-listing.txt` is the pool as FreeBSD left it after replaying.
- `z2/abz2log.img.zst`: a 224 MiB pool frozen as `abz2zil`, its logs holding three
  `TX_CLONE_RANGE` (a file cloned within its dataset, to the child `xdir`, and over another file)
  and a `TX_MKXATTR` (the child is `xattr=dir`), to replay at mount. `z2/abz2log-listing.txt` is
  the pool as FreeBSD left it after replaying, with the blocks shared;
  `z2/abz2log-records.txt` counts the record types `zdb -iii` names (two of each are the names
  of its summaries).
- `z2/abz2pop-asked.txt`: FreeBSD's answers about `abz2pop`, read-only: the data and holes
  `lseek` finds in its files, and each path's extended attributes.
- `z2/trace/`: each command's output (`.txt`) and its system calls that ask of the kernel
  (`.calls`: `nmount`, `unmount`, ZFS `ioctl`s, `statfs`), from `truss -f` and `ZFS_IOC_TRACE`:
  mounting and unmounting (and forced), a legacy `mount -t zfs`, `readonly` and `atime` changed on
  a live mount, rollback and `receive -F` of a mounted dataset; `mount -p`, `df` and `getconf -a`
  of a dataset.
- `z2/acl/`: `getfacl` after `chmod` under each `aclmode`, of new files and directories under each
  `aclinherit`, and `getconf` and `setfacl` under each `acltype`.
- `z2/fsx.txt`: fsx, built from FreeBSD's source, on a mounted dataset with the seeds and counts
  AbyssBSD's runs use: all pass.

`tests/pjdfstest/freebsd-zfs.txt` is pjdfstest's result on a new pool of 15.1's defaults
(`cargo xtask --remote pjdfstest --baseline --fs zfs`).

## Stage Z3 (docs/ZFS-Z3.md §3, step 1)

Made by `tests/zfs/capture-z3.sh` on FreeBSD 15.2 amd64 (OpenZFS 2.4.4), 2026-12-17 (`z3/release.txt`).

- `z3/abz3snap.img.zst`: a pool with a dataset and a child, snapshots `s1` and `s2` (recursive), a
  bookmark, a clone and a promotion. `abz3snap-zfs-list.txt` lists it; `abz3snap-snapdir-hidden.txt`
  and `abz3snap-snapdir-visible.txt` are `.zfs` as FreeBSD shows it (`ls`, `stat`, `mount -p`,
  `df`, `st_dev`, read-only refusals, rename and destroy of a mounted snapshot, forced unmounts, a
  file held open); `abz3snap-promote.txt`, `abz3snap-diff.txt` and `abz3snap-clone-listing.txt`.
- `z3/streams/`: `full-one`, `incr-one-two`, `replication-three` (`-R`), `compressed-one`
  (`-c -L -e`), `cut` (a stream cut short) and the raw stream of the encrypted dataset, each
  `zstd`-compressed, `sums.txt` for the uncompressed streams, `full-one.dump` (`zstreamdump`).
  `abz3send-received-listing.txt` and `-zfs-list.txt` are what FreeBSD shows after receiving them.
- `z3/abz3vol.img.zst` and `abz3vol-volumes.txt`: volumes (`volmode` default, `dev` and `none`, a
  sparse one), `diskinfo`, `geom`, a pattern's sum, a UFS on one, a resize, `snapdev`, a destroy of
  an open volume.
- `z3/abz3enc.img.zst`: datasets `gcm` (`aes-256-gcm`) and `ccm` (`aes-128-ccm`) with the raw key
  `enc.key` (the bytes 0 to 31); `abz3enc-properties.txt`, `abz3enc-keys.txt` (mount without a key,
  load, a wrong key) and the listings.

## Z4 (the loader's reader, `lib/fs/zfs-boot`)

- `abz4mir-1.img.zst`, `abz4mir-2.img.zst`: the two sides of a mirror pool `abz4mir` that FreeBSD 15.2
  made (`zpool create -o ashift=12 abz4mir mirror ...`, 64 MiB each) holding `rand` (200,000
  random bytes), `small` and `d/cat`; `abz4mir-sha256.txt` has their digests. The reader opens it
  with both sides and with either alone.
