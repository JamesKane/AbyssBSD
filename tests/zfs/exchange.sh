#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# FreeBSD 15.1 imports a pool AbyssBSD made (docs/ZFS.md §8 step 6): zdb's account of its
# objects, then mounting, access control lists, a new file and a scrub.
#
#     dir=/var/tmp/abz1-exchange
#     ssh abyss-build mkdir -p $dir && scp pool.img abyss-build:$dir/pool.img
#     ssh abyss-build sh -s -- $dir < tests/zfs/exchange.sh
#
# The pool's image comes from the x86_64-kld guest with a spare disk and
# abyss.test.zfs_disk (tests/user/kld.c, zfs_give_away), named "tank", with a child
# tank/a compressed with lz4.
#
# The machine has pools of its own, so: the pool is imported under a name beginning "abz1",
# with -R (which keeps mount points under the directory and the pool out of zpool.cache) and
# -d naming a directory that holds its file alone; only this script's pool is exported. It
# is not put on a memory disk, as ZFS.md §8's rule says of test pools: it is a pool on a
# file, and FreeBSD opens such a vdev only if it is an ordinary file.
set -eu

dir=$1
pool=abz1ours

! zpool list -H $pool >/dev/null 2>&1 || { echo "a pool named $pool exists" >&2; exit 1; }
mkdir -p "$dir/alt" "$dir/vdev"
mv "$dir/pool.img" "$dir/vdev/pool.img"

cleanup() {
    if zpool list -H $pool >/dev/null 2>&1; then doas zpool export $pool || true; fi
}
trap cleanup EXIT

echo "== zdb"
doas zdb -e -p "$dir/vdev" -dddd tank

echo "== import"
doas zpool import -N -o cachefile=none -R "$dir/alt" -d "$dir/vdev" tank $pool
zpool status $pool
zfs list -r -o name,used,compression,mountpoint $pool

echo "== mount"
doas zfs set mountpoint=/root $pool
# Setting it mounted the pool's dataset and its child.
mount | grep "$pool"
ls -laio "$dir/alt/root" "$dir/alt/root/a"
getfacl "$dir/alt/root" "$dir/alt/root/a"
echo "made by FreeBSD" | doas tee "$dir/alt/root/a/file" >/dev/null
cat "$dir/alt/root/a/file"
ls -lo "$dir/alt/root/a"
getfacl "$dir/alt/root/a/file"

echo "== scrub"
doas zpool scrub -w $pool
zpool status -v $pool
