#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Captures stage Z3's ground truth on a FreeBSD 15.2 machine with ZFS (docs/storage/zfs.md §14): a pool
# with snapshots, a clone and bookmarks and the `.zfs` directory as FreeBSD lists it; send streams
# with the listings of what receives them; a pool with volumes; pools with encrypted datasets,
# their keys and a raw stream.
#
#     ssh abyss-build sh -s -- /var/tmp/abz3-capture [section...] < tests/zfs/capture-z3.sh
#
# The sections are snap, send, vol and enc; all by default.
#
# The machine has pools of its own, so, as capture-z2.sh: the pools are on memory disks over files
# in the output directory, under names beginning "abz3"; every create and import takes -R, which
# keeps mount points under the output directory and the pool out of zpool.cache; nothing is
# imported by scanning; only the memory disks this script attached are detached.
set -eu

out=$1
shift
sections=${*:-snap send vol enc}
want() { case " $sections " in *" $1 "*) return 0 ;; esac; return 1; }
snap=abz3snap   # snapshots, a clone, bookmarks, .zfs
send=abz3send   # the source of the send streams
recv=abz3recv   # where FreeBSD receives them, to list
vol=abz3vol     # volumes
enc=abz3enc     # encrypted datasets
pools=
for sec in snap send vol enc; do
    if want $sec; then eval "pools=\"\$pools \$$sec\""; fi
done
if want send; then pools="$pools $recv"; fi
mds=

[ -e "$out" ] && { echo "$out exists; give a new directory" >&2; exit 1; }
for p in $pools; do
    ! zpool list -H "$p" >/dev/null 2>&1 || { echo "a pool named $p exists" >&2; exit 1; }
done
mkdir -p "$out/img" "$out/alt" "$out/streams" "$out/trace"

cleanup() {
    [ "${finished:-}" ] || echo "capture-z3: stopped early; run it under sh -x to see where" >&2
    for p in $pools; do
        if zpool list -H "$p" >/dev/null 2>&1; then doas zpool export -f "$p" || true; fi
    done
    for md in $mds; do doas mdconfig -d -u "$md" || true; done
}
trap cleanup EXIT

attach() {
    truncate -s "${2:-128m}" "$out/img/$1.img"
    md=$(doas mdconfig -a -t vnode -f "$out/img/$1.img")
    mds="$mds $md"
}

detach() {
    doas mdconfig -d -u "$1"
    mds=$(echo "$mds" | sed "s/ $1\$//; s/ $1 / /")
}

keep() {
    zstd -19 -q "$out/img/$1.img" -o "$out/$1.img.zst"
    rm "$out/img/$1.img"
}

# listing DIR FILE: what a mount of DIR must show (as capture-z2.sh's).
listing() {
    {
        echo "# ls -loR"
        (cd "$1" && doas ls -loR .)
        echo "# sha256"
        (cd "$1" && doas find . -type f | sort | while read -r f; do doas sha256 -r "$f" | sed "s,  *\\./, ,"; done)
    } >"$2" 2>&1
}

# --- snapshots, a clone, bookmarks and .zfs ----------------------------------------------------
if want snap; then
attach $snap
snap_md=$md
doas zpool create -R "$out/alt" -O compression=off $snap "/dev/$snap_md"
top="$out/alt/$snap"
doas zfs create $snap/a
doas zfs create $snap/a/b
doas sh -c "
    cd '$top/a'
    jot -b 'first generation' 2000 >text
    mkdir d && echo one >d/f
    ln -s text link
    cd b && echo deep >deep
"
doas zfs snapshot -r $snap@s1
doas sh -c "
    cd '$top/a'
    echo two >d/f && echo new >added && rm link
    cd b && echo deeper >>deep
"
doas zfs snapshot -r $snap@s2
doas zfs bookmark $snap/a@s1 $snap/a#bm1
doas zfs clone $snap/a@s1 $snap/clone
doas sh -c "echo clone-only >'$top/clone/clone-file'"
{
    echo "# zfs list -t all"
    zfs list -r -t all -o name,mountpoint,canmount,origin,written $snap
    echo "# bookmarks"
    zfs list -r -t bookmark -o name,createtxg $snap
} >"$out/$snap-zfs-list.txt" 2>&1
# snapdir=hidden, the default: .zfs is found by name and not listed.
{
    echo "# snapdir=hidden"
    doas zfs get -H -o value snapdir $snap/a
    echo "# ls -la a (no .zfs)"
    (cd "$top/a" && doas ls -la)
    echo "# ls -la a/.zfs"
    (cd "$top/a/.zfs" && doas ls -laio)
    echo "# ls -la a/.zfs/snapshot"
    (cd "$top/a/.zfs/snapshot" && doas ls -lao)
    echo "# stat of the entries"
    for e in .zfs .zfs/snapshot .zfs/shares .zfs/snapshot/s1; do
        doas stat -f "$e: %HT %p %u %g %z %l" "$top/a/$e" 2>&1 || true
    done
} >"$out/$snap-snapdir-hidden.txt" 2>&1
doas zfs set snapdir=visible $snap/a
{
    echo "# snapdir=visible"
    echo "# ls -la a (with .zfs)"
    (cd "$top/a" && doas ls -la)
    echo "# before a snapshot is entered: mount -p lists no snapshot"
    mount -p | grep "^$snap" || true
    echo "# ls -R a/.zfs/snapshot/s1 (mounts it)"
    (cd "$top/a/.zfs/snapshot/s1" && doas ls -loR .)
    echo "# mount -p while mounted"
    mount -p | grep "^$snap" || true
    echo "# df of the snapshot and of the dataset"
    df -k "$top/a/.zfs/snapshot/s1" "$top/a" | sed 's/  */ /g'
    echo "# st_dev of the dataset, a snapshot, its neighbour"
    doas stat -f "%d" "$top/a" "$top/a/.zfs/snapshot/s1" "$top/a/.zfs/snapshot/s2"
    echo "# the snapshot is read-only"
    doas sh -c "echo x >'$top/a/.zfs/snapshot/s1/new' 2>&1" || true
    doas sh -c "rm '$top/a/.zfs/snapshot/s1/text' 2>&1" || true
    echo "# s1 text sum, s2 text sum, d/f of each"
    doas sha256 -q "$top/a/.zfs/snapshot/s1/text" "$top/a/.zfs/snapshot/s2/text"
    cat "$top/a/.zfs/snapshot/s1/d/f" "$top/a/.zfs/snapshot/s2/d/f"
    echo "# unmount the snapshot, its dataset remains"
    doas umount "$top/a/.zfs/snapshot/s1"
    mount -p | grep "^$snap" || true
    echo "# rename a snapshot while it is mounted"
    ls "$top/a/.zfs/snapshot/s2/" >/dev/null
    doas zfs rename $snap/a@s2 $snap/a@s2renamed || echo "rename: $?"
    ls "$top/a/.zfs/snapshot"
    mount -p | grep "^$snap" || true
    echo "# destroy a snapshot while it is mounted"
    doas zfs destroy $snap/a@s2renamed || echo "destroy: $?"
    mount -p | grep "^$snap" || true
    echo "# .zfs/shares"
    (cd "$top/a/.zfs/shares" && doas ls -la) 2>&1 || true
    echo "# forced unmounts of a mounted snapshot"
    ls "$top/a/.zfs/snapshot/s1/" >/dev/null
    doas umount -f "$top/a/.zfs/snapshot/s1" 2>&1 || echo "umount -f: $?"
    ls "$top/a/.zfs/snapshot/s1/" >/dev/null
    doas zfs unmount -f "$snap/a@s1" 2>&1 || echo "zfs unmount -f: $?"
    mount -p | grep "^$snap" || true
    echo "# mount -f over a snapshot directory"
    doas mount -t zfs "$snap/a@s1" "$top/a/.zfs/snapshot/s1" 2>&1 || echo "mount over: $?"
    echo "# a file held open across the unmount"
    ls "$top/a/.zfs/snapshot/s1/" >/dev/null
    ( sleep 4 ) <"$top/a/.zfs/snapshot/s1/text" &
    sleep 1
    doas umount "$top/a/.zfs/snapshot/s1" 2>&1 || echo "umount busy: $?"
    wait
} >"$out/$snap-snapdir-visible.txt" 2>&1
doas zfs snapshot $snap/a@s2
{
    echo "# promote the clone"
    doas zfs promote $snap/clone
    zfs list -r -o name,origin $snap
} >"$out/$snap-promote.txt" 2>&1
doas zfs diff $snap/a@s1 >"$out/$snap-diff.txt" 2>&1 || true
listing "$top/clone" "$out/$snap-clone-listing.txt"
doas zpool export $snap
detach "$snap_md"
keep $snap
fi

# --- send streams ---------------------------------------------------------------------------------
if want send; then
attach $send
send_md=$md
attach $recv
recv_md=$md
doas zpool create -R "$out/alt" -O compression=lz4 $send "/dev/$send_md"
doas zpool create -R "$out/alt" -O compression=off $recv "/dev/$recv_md"
stop="$out/alt/$send"
doas zfs create $send/src
doas sh -c "
    cd '$stop/src'
    jot -b 'a stream carries this' 30000 >text
    dd if=/dev/random of=random bs=64k count=8 status=none
    truncate -s 2m holes && printf head | dd of=holes conv=notrunc status=none
    mkdir dir && ln -s ../random dir/link && mkfifo dir/fifo
    setextattr user color green random
    setfacl -a 0 u:nobody:read_data/write_data::allow random
"
doas zfs snapshot $send/src@one
doas sh -c "
    cd '$stop/src'
    echo added >dir/added && rm dir/link && printf tail >>text
"
doas zfs snapshot $send/src@two
doas zfs create $send/src/child
doas sh -c "echo child >'$stop/src/child/f'"
doas zfs snapshot -r $send/src@three
doas sh -c "zfs send $send/src@one >'$out/streams/full-one.zstream'"
doas sh -c "zfs send -i @one $send/src@two >'$out/streams/incr-one-two.zstream'"
doas sh -c "zfs send -R $send/src@three >'$out/streams/replication-three.zstream'"
doas sh -c "zfs send -c -L -e $send/src@one >'$out/streams/compressed-one.zstream'"
doas sh -c "zfs send $send/src@two | head -c 100000 >'$out/streams/cut.zstream'" || true
doas chown -R "$(id -u)" "$out/streams"
for s in "$out"/streams/*.zstream; do
    echo "$(basename "$s") $(md5 -q "$s") $(wc -c <"$s")"
done >"$out/streams/sums.txt"
doas zstreamdump <"$out/streams/full-one.zstream" | head -40 >"$out/streams/full-one.dump" 2>&1 || true
# What the other side shows once it has received them.
doas zfs receive -u $recv/full <"$out/streams/full-one.zstream"
doas zfs receive -u $recv/full <"$out/streams/incr-one-two.zstream"
doas zfs receive -u -d $recv <"$out/streams/replication-three.zstream" || true
doas zfs set mountpoint=/recvmnt $recv/full
listing "$out/alt/recvmnt" "$out/$send-received-listing.txt"
{
    zfs list -r -t all -o name,used $recv
} >"$out/$send-received-zfs-list.txt" 2>&1
doas zpool export $recv
detach "$recv_md"
doas zpool export $send
detach "$send_md"
rm -f "$out/img/$send.img" "$out/img/$recv.img"
fi

# --- volumes ----------------------------------------------------------------------------------------
if want vol; then
attach $vol
vol_md=$md
doas zpool create -R "$out/alt" $vol "/dev/$vol_md"
doas zfs create -V 16m -o volblocksize=8k $vol/v1
doas zfs create -V 8m -o volmode=dev $vol/vdev
doas zfs create -V 8m -o volmode=none $vol/vnone
doas zfs create -s -V 1g -o volblocksize=16k $vol/sparse
sleep 1
{
    echo "# ls /dev/zvol"
    ls -lR /dev/zvol/$vol 2>&1 || true
    echo "# diskinfo -v"
    doas diskinfo -v /dev/zvol/$vol/v1 2>&1
    echo "# geom provider (names only)"
    doas geom -t | grep -i zvol | sed 's/  */ /g' || true
    echo "# dd a pattern in and sum"
    yes 'zvol pattern' | head -c 16777216 | doas dd of=/dev/zvol/$vol/v1 bs=64k status=none
    doas dd if=/dev/zvol/$vol/v1 bs=64k status=none | md5 -q
    echo "# newfs and a file"
    doas newfs -U -b 4096 -f 512 /dev/zvol/$vol/v1 >/dev/null
    mkdir -p "$out/alt/volmnt"
    doas mount /dev/zvol/$vol/v1 "$out/alt/volmnt"
    doas sh -c "jot -b 'a file on a volume' 5000 >'$out/alt/volmnt/file'"
    doas sha256 -q "$out/alt/volmnt/file"
    doas umount "$out/alt/volmnt"
    doas fsck_ffs -n /dev/zvol/$vol/v1 | tail -3
    echo "# resize and snapdev"
    doas zfs set volsize=24m $vol/v1
    doas diskinfo /dev/zvol/$vol/v1
    doas zfs snapshot $vol/v1@snap
    doas zfs set snapdev=visible $vol/v1
    sleep 1
    ls /dev/zvol/$vol | sort
    doas diskinfo /dev/zvol/$vol/v1@snap
    doas zfs set snapdev=hidden $vol/v1
    echo "# destroy a volume that is open"
    ( doas sh -c 'exec sleep 3 </dev/zvol/'$vol'/vdev' ) &
    doas zfs destroy $vol/vdev || echo "destroy open: $?"
    wait
    echo "# delete"
    doas zfs get -H -o property,value volsize,volblocksize,volmode,refreservation $vol/v1
} >"$out/$vol-volumes.txt" 2>&1
doas zpool export $vol
detach "$vol_md"
keep $vol
fi

# --- encrypted datasets --------------------------------------------------------------------------------
if want enc; then
attach $enc
enc_md=$md
doas zpool create -R "$out/alt" $enc "/dev/$enc_md"
# The key: the bytes 0 to 31.
i=0
while [ $i -lt 32 ]; do
    printf "\\$(printf %03o $i)"
    i=$((i + 1))
done >"$out/enc.key"
doas zfs create -o encryption=aes-256-gcm -o keyformat=raw -o keylocation="file://$out/enc.key" $enc/gcm
doas zfs create -o encryption=aes-128-ccm -o keyformat=raw -o keylocation="file://$out/enc.key" $enc/ccm
doas sh -c "
    cd '$out/alt/$enc/gcm'
    jot -b 'sealed text' 20000 >text
    dd if=/dev/random of=random bs=64k count=4 status=none
    mkdir d && echo inside >d/f
    cd '$out/alt/$enc/ccm' && jot -b 'ccm text' 5000 >text
"
doas zfs snapshot -r $enc@one
{
    zfs get -H -o name,property,value encryption,keyformat,keystatus,keylocation,pbkdf2iters $enc/gcm $enc/ccm
    zpool get -H -o property,value feature@encryption $enc
} >"$out/$enc-properties.txt" 2>&1
listing "$out/alt/$enc/gcm" "$out/$enc-gcm-listing.txt"
listing "$out/alt/$enc/ccm" "$out/$enc-ccm-listing.txt"
doas sh -c "zfs send -w $enc/gcm@one >'$out/streams/raw-gcm-one.zstream'"
doas chown "$(id -u)" "$out/streams/raw-gcm-one.zstream"
md5 -q "$out/streams/raw-gcm-one.zstream" >"$out/streams/raw-gcm-one.md5"
# Unloaded: the datasets do not mount and say why.
doas zfs unmount $enc/gcm
doas zfs unload-key $enc/gcm
{
    zfs get -H -o name,value keystatus $enc/gcm
    doas zfs mount $enc/gcm 2>&1 || echo "mount without key: $?"
    doas zfs load-key $enc/gcm
    doas zfs mount $enc/gcm
    zfs get -H -o name,value keystatus $enc/gcm
    echo "# a wrong key"
    doas zfs unmount $enc/gcm
    doas zfs unload-key $enc/gcm
    head -c 32 /dev/zero >"$out/wrong.key"
    doas zfs load-key -L "file://$out/wrong.key" $enc/gcm 2>&1 || echo "load wrong: $?"
} >"$out/$enc-keys.txt" 2>&1
doas zpool export $enc
detach "$enc_md"
keep $enc
fi

finished=1
echo "captured in $out"
