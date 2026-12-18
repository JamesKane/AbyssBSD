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
# With "vol", the image is the blank disk after a run with abyss.test.zfs_keep=vol: the pool
# abzv, with volumes (docs/ZFS-Z3.md §5.4). FreeBSD lists its nodes, reads the pattern volume's
# sum, mounts the snapshot v1@snap as UFS (clean under fsck_ffs, holding the file f), takes a
# snapshot of its own and writes a file system on a volume of ours.
#
# With "streams", the image is build/<arch>/zfs-streams-<arch>-kld.img after a run with
# abyss.test.zfs_keep=streams: five send streams of AbyssBSD's (in the order of xtask's slots: a
# compressed one, full, incremental, raw and replication, at multiples of 2 MiB) which FreeBSD
# receives; the files' sums are those FreeBSD's own streams give (tests/corpus/zfs/z3/streams).
# The raw stream's key is enc.key, next to pool.img.
#
# The machine has pools of its own, so: a disk pool's image is put on a memory disk and a
# file pool's image is a file alone in a directory, the pool is imported from that alone,
# under a name beginning "abz1", with -R (which keeps mount points under the directory) and
# cachefile=none; only this script's pool is exported and only its memory disk detached.
set -eu

dir=$1
kind=$2
case $kind in
disk|file|gzip|enc|vol|streams) ;;
*) echo "usage: exchange.sh dir disk|file|gzip|enc|vol|streams" >&2; exit 1 ;;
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

if [ $kind = streams ]; then
    # One scratch pool, on a file: the streams go in as FreeBSD's own would.
    truncate -s 96m "$dir/scratch"
    doas zpool create -f -m none -o cachefile=none -R "$dir/alt" abz1recv "$dir/scratch"
    pool=abz1recv
    cleanup() { doas zpool destroy -f $pool 2>/dev/null || true; }
    slot() { dd if="$dir/pool.img" bs=2m skip=$1 count=1 status=none; }
    check() {  # dataset, file, sum
        got=$(doas md5 -q "$dir/alt/m$$/$2")
        [ "$got" = "$3" ] && echo "ok $1 $2" || echo "BAD $1 $2: $got, want $3"
    }
    slot 2 | doas zfs receive -u $pool/full
    slot 3 | doas zfs receive -u $pool/full
    zfs list -r -t all -o name $pool/full
    doas zfs set mountpoint=/m$$ $pool/full
    check full text c44cd048776506c3cfbf941684aff1fd
    check full random d27db6ab6269e017f8d9557b521a815d
    check full holes d80d31242315838061aa8825f37cf635
    check full dir/added 2832e21254f4d3b0ed755a827d07ce58
    check full .zfs/snapshot/one/text 676ad5754bcdec2a27ebe6bc1799845f
    doas zfs unmount $pool/full
    slot 0 | doas zfs receive -u $pool/comp
    doas zfs set mountpoint=/m$$ $pool/comp
    check comp text 676ad5754bcdec2a27ebe6bc1799845f
    check comp holes d80d31242315838061aa8825f37cf635
    doas zfs unmount $pool/comp
    slot 5 | doas zfs receive -u -d $pool
    zfs list -r -t all -o name $pool/src
    doas zfs set mountpoint=/m$$ $pool/src
    check src text c44cd048776506c3cfbf941684aff1fd
    doas zfs unmount $pool/src
    slot 4 | doas zfs receive $pool/raw
    doas zfs load-key -L file://$dir/enc.key $pool/raw
    doas zfs set mountpoint=/m$$ $pool/raw
    check raw text eb774d9f10a3b2bd3ea3f8eeda8c14c4
    check raw random 3f8b9872941fabacb441fde915872467
    doas zfs unmount $pool/raw
    doas zpool scrub -w $pool
    zpool status -v $pool
    exit 0
fi

if [ $kind = vol ]; then
    md=$(doas mdconfig -a -t vnode -f "$dir/pool.img")
    doas zpool import -N -o cachefile=none -R "$dir/alt" -d /dev/$md abzv $pool
    zfs list -r -t all -o name,volsize,volblocksize,volmode,snapdev $pool
    ls -lR /dev/zvol/$pool
    for v in v1 w2 c1 sparse; do doas diskinfo /dev/zvol/$pool/$v; done
    echo "pat sums $(doas md5 -q /dev/zvol/$pool/pat), want 66f4af1177685aaaefc7ba2ed37d7f3c"
    # v1@snap is the volume as it was when ours snapshotted it: a UFS with the file f.
    doas zfs set snapdev=visible $pool/v1
    doas fsck_ffs -n /dev/zvol/$pool/v1@snap | tail -3
    mkdir -p "$dir/mnt"
    doas mount -r -t ufs /dev/zvol/$pool/v1@snap "$dir/mnt"
    echo "f holds: $(doas cat "$dir/mnt/f"), want volume"
    doas umount "$dir/mnt"
    doas zfs set snapdev=hidden $pool/v1
    # Ours was resized from 16m to 24m after the snapshot; a write and a new snapshot here.
    doas zfs snapshot $pool/pat@fromfreebsd
    doas newfs -U /dev/zvol/$pool/pat >/dev/null
    doas mount /dev/zvol/$pool/pat "$dir/mnt"
    echo "made by FreeBSD" | doas tee "$dir/mnt/f" >/dev/null
    doas umount "$dir/mnt"
    doas fsck_ffs -n /dev/zvol/$pool/pat | tail -3
    doas zpool scrub -w $pool
    zpool status -v $pool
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
