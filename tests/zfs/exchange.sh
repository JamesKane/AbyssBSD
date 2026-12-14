#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# FreeBSD 15.1 imports a pool AbyssBSD made on a disk (docs/ZFS.md §8 steps 6 and 7): zdb's
# account of its objects, then mounting, access control lists, a new file and a scrub.
#
#     dir=/var/tmp/abz1-exchange
#     ssh abyss-build mkdir -p $dir && scp pool.img abyss-build:$dir/pool.img
#     ssh abyss-build sh -s -- $dir < tests/zfs/exchange.sh
#
# The image is build/x86_64/zfs-blank-x86_64-kld.img after the x86_64-kld case run with the
# kenv variable abyss.test.zfs_keep=1 (tests/user/kld.c, zfs_disk_pool), which leaves the pool
# "abzdisk", with a child abzdisk/a compressed with lz4, exported on it.
#
# The machine has pools of its own, so: the image is put on a memory disk, and the pool is
# imported from that disk alone, under a name beginning "abz1", with -R (which keeps mount
# points under the directory) and cachefile=none; only this script's pool is exported and only
# its memory disk detached.
set -eu

dir=$1
pool=abz1ours
md=

! zpool list -H $pool >/dev/null 2>&1 || { echo "a pool named $pool exists" >&2; exit 1; }
mkdir -p "$dir/alt"

cleanup() {
    if zpool list -H $pool >/dev/null 2>&1; then doas zpool export $pool || return 0; fi
    if [ -n "$md" ]; then doas mdconfig -d -u "$md" || true; fi
}
trap cleanup EXIT

md=$(doas mdconfig -a -t vnode -f "$dir/pool.img")

echo "== zdb"
doas zdb -e -p "/dev/$md" -dddd abzdisk

echo "== import"
doas zpool import -N -o cachefile=none -R "$dir/alt" -d "/dev/$md" abzdisk $pool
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
