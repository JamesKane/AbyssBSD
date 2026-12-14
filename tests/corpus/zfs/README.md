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
