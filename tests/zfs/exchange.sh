#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# FreeBSD 15.1 imports a pool AbyssBSD made (docs/ZFS.md §8 steps 6 to 8): zdb's account of
# its objects, then mounting, access control lists, a new file and a scrub.
#
#     dir=/var/tmp/abz1-exchange
#     ssh abyss-build mkdir -p $dir && scp pool.img abyss-build:$dir/pool.img
#     ssh abyss-build sh -s -- $dir disk < tests/zfs/exchange.sh
#
# The image is build/<arch>/zfs-blank-<arch>-kld.img after an <arch>-kld case run with the
# kenv variable abyss.test.zfs_keep (tests/user/kld.c, zfs_disk_pool): set to "disk", it
# leaves the pool "abzdisk" on the disk, with a child compressed with lz4; set to "file", the
# pool "abzfile", made on a 96 MiB file and copied to the disk's start. The second argument
# says which.
#
# With "gzip", the image is build/<arch>/zfs-freebsd-gzip-<arch>-kld.img after a run with
# abyss.test.zfs_keep=gzip (ABYSS_BOOT_EXTRA): FreeBSD's gzip pool, holding abz2gz/again, which
# AbyssBSD received and compressed with gzip-9 (zfs_freebsd_gzip); FreeBSD scrubs it and sends it,
# which must give the sum of its own copy (tests/corpus/zfs/abz2gz-recv-md5.txt).
#
# With "enc", the image is the blank disk after a run with abyss.test.zfs_keep=enc: the pool
# abzenc, with an aes-256-gcm dataset, an aes-128-ccm one and a third that began with a
# passphrase and was rekeyed to the raw key in the file enc.key (tests/corpus/zfs/z3/enc.key),
# which must be next to pool.img. FreeBSD loads the keys, mounts, checks the files' contents and
# scrubs.
#
# The machine has pools of its own, so: a disk pool's image is put on a memory disk and a
# file pool's image is a file alone in a directory, the pool is imported from that alone,
# under a name beginning "abz1", with -R (which keeps mount points under the directory) and
# cachefile=none; only this script's pool is exported and only its memory disk detached.
set -eu

dir=$1
kind=$2
case $kind in
disk|file|gzip|enc) ;;
*) echo "usage: exchange.sh dir disk|file|gzip|enc" >&2; exit 1 ;;
esac
pool=abz1ours
# A send stream names its dataset, so the gzip pool keeps its own name for the sums to compare.
[ $kind = gzip ] && pool=abz2gz
md=

! zpool list -H $pool >/dev/null 2>&1 || { echo "a pool named $pool exists" >&2; exit 1; }
mkdir -p "$dir/alt"

cleanup() {
    if zpool list -H $pool >/dev/null 2>&1; then doas zpool export $pool || return 0; fi
    if [ -n "$md" ]; then doas mdconfig -d -u "$md" || true; fi
}
trap cleanup EXIT

if [ $kind = gzip ]; then
    md=$(doas mdconfig -a -t vnode -f "$dir/pool.img")
    doas zpool import -N -o cachefile=none -R "$dir/alt" -d /dev/$md $pool
    zfs get -H -o name,value compression,compressratio $pool/again
    doas zpool scrub -w $pool
    zpool status -v $pool
    echo "$pool/again@capture sends $(doas zfs send $pool/again@capture | md5)"
    echo "FreeBSD's copy sends 9ea7eb4b6bde6d71115fccc49c02ee8d"
    exit 0
fi

if [ $kind = enc ]; then
    md=$(doas mdconfig -a -t vnode -f "$dir/pool.img")
    doas zpool import -N -o cachefile=none -R "$dir/alt" -d /dev/$md abzenc $pool
    zfs list -r -o name,encryption,keyformat,keystatus,encryptionroot $pool
    for d in gcm ccm pass; do
        doas zfs load-key -L file://$dir/enc.key $pool/$d
        doas zfs set mountpoint=/$d $pool/$d
        n=0
        while [ $n -lt 150 ]; do
            [ "$(cat "$dir/alt/$d/d/f$n")" = "file$n" ] || { echo "BAD $d/d/f$n"; exit 1; }
            n=$((n + 1))
        done
        echo "$d: 150 small files read, random is $(doas md5 -q "$dir/alt/$d/random")"
        ls -la "$dir/alt/$d"
    done
    echo "made by FreeBSD" | doas tee "$dir/alt/gcm/fromfreebsd" >/dev/null
    doas zpool scrub -w $pool
    zpool status -v $pool
    exit 0
fi

if [ $kind = disk ]; then
    md=$(doas mdconfig -a -t vnode -f "$dir/pool.img")
    search=/dev/$md
else
    search=$dir/file
    mkdir -p "$search"
    head -c 100663296 "$dir/pool.img" >"$search/vdev"
fi

echo "== zdb"
doas zdb -e -p "$search" -dddd abz$kind

echo "== import"
doas zpool import -N -o cachefile=none -R "$dir/alt" -d "$search" abz$kind $pool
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
