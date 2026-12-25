#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Captures stage Z1's ground truth on a FreeBSD 15.1 machine with ZFS (docs/storage/zfs.md §14):
# the ioctls each zpool and zfs command makes, pool images to import on AbyssBSD, and
# zdb's account of a new pool's objects.
#
#     ssh abyss-build sh -s -- /var/tmp/abz1-capture < tests/zfs/capture.sh
#
# The machine has pools of its own, so: the pools are on memory disks over files in the
# output directory, under names beginning "abz1"; every create and import takes -R, which
# keeps mount points under the output directory and the pool out of zpool.cache; nothing
# is imported by scanning; only the memory disks this script attached are detached.
set -eu

out=$1
ord=abz1ord     # an ordinary pool: default mount points, data to scrub
bare=abz1bare   # as `zpool create -m none` leaves one
mds=

[ -e "$out" ] && { echo "$out exists; give a new directory" >&2; exit 1; }
for p in $ord $bare; do
    ! zpool list -H "$p" >/dev/null 2>&1 || { echo "a pool named $p exists" >&2; exit 1; }
done
mkdir -p "$out/trace" "$out/img" "$out/alt"

cleanup() {
    for p in $ord $bare; do
        if zpool list -H "$p" >/dev/null 2>&1; then doas zpool export "$p" || true; fi
    done
    for md in $mds; do doas mdconfig -d -u "$md" || true; done
}
trap cleanup EXIT

attach() {
    truncate -s 128m "$out/img/$1.img"
    md=$(doas mdconfig -a -t vnode -f "$out/img/$1.img")
    mds="$mds $md"
}

# trace NAME COMMAND...: the command's output and its ioctls.
trace() {
    name=$1
    shift
    echo "\$ $*" >"$out/trace/$name.txt"
    doas env ZFS_IOC_TRACE=1 "$@" >>"$out/trace/$name.txt" 2>&1 || {
        echo "$name failed:" >&2
        tail -5 "$out/trace/$name.txt" >&2
        exit 1
    }
}

attach $bare
bare_md=$md
trace zpool-create zpool create -R "$out/alt" -m none $bare "/dev/$bare_md"
doas zdb -e -p /dev -dddd $bare >"$out/zdb-new-pool.txt" 2>&1 || echo "zdb of the new pool failed" >&2
trace zpool-list zpool list $bare
trace zpool-status zpool status $bare
trace zfs-create zfs create $bare/child
trace zfs-list zfs list -r $bare
trace zfs-get zfs get all $bare/child
trace zfs-set zfs set compression=lz4 atime=off $bare/child
trace zpool-scrub zpool scrub -w $bare
trace zpool-export zpool export $bare
trace zpool-import zpool import -R "$out/alt" -N -d "/dev/$bare_md" $bare
trace zpool-destroy zpool destroy $bare

attach $ord
ord_md=$md
doas zpool create -R "$out/alt" $ord "/dev/$ord_md"
doas zfs create -o compression=lz4 $ord/data
top="$out/alt/$ord"
doas sh -c "
    jot -b 'the quick brown fox jumps over the lazy dog' 20000 >'$top/data/text'
    dd if=/dev/random of='$top/random' bs=64k count=8 status=none
    mkdir '$top/dir' && ln -s ../random '$top/dir/link' && ln '$top/random' '$top/dir/hard'
    setextattr user color green '$top/random'
    setfacl -m u:nobody:read_data::allow '$top/data/text'
"
(cd "$top" && doas sha256 -r random data/text) >"$out/ord-sha256.txt"
doas zfs snapshot $ord/data@first
doas zpool export $ord
doas zpool import -R "$out/alt" -N -d "/dev/$ord_md" $ord
trace zpool-scrub-ordinary zpool scrub -w $ord
doas zpool status $ord >"$out/ord-status.txt"
doas zpool export $ord

cleanup
trap - EXIT
for p in $bare $ord; do
    # `zpool destroy` leaves the destroyed pool's image; only the ordinary one is kept.
    [ "$p" = $ord ] && zstd -19 -q "$out/img/$p.img" -o "$out/$p.img.zst"
    rm "$out/img/$p.img"
done
rmdir "$out/img"
doas rm -rf "$out/alt"
uname -r >"$out/release.txt"
sysctl -n vfs.zfs.version.module >>"$out/release.txt"
zpool list -H -o name
ls -l "$out" "$out/trace"
