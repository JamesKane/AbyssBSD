#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Captures stage Z2's ground truth on a FreeBSD 15.1 machine with ZFS (docs/storage/zfs.md §14):
# pools to mount on AbyssBSD with FreeBSD's listings of them, the system calls of mounting and of
# changing a mounted dataset, access control lists under each property, and fsx's results.
#
#     ssh abyss-build sh -s -- /var/tmp/abz2-capture /path/to/fsx.c [section...] < tests/zfs/capture-z2.sh
#
# The sections are pop, gz, zil, work (the traces, access control lists and fsx) and log; these by
# default. A further one, ask, makes no pool: it asks FreeBSD about the image of pop kept before
# (POP_IMG, its abz2pop.img.zst), imported read-only from a copy.
#
# The machine has pools of its own, so, as Z1's capture.sh: the pools are on memory disks over
# files in the output directory, under names beginning "abz2"; every create and import takes -R,
# which keeps mount points under the output directory and the pool out of zpool.cache; nothing is
# imported by scanning; only the memory disks this script attached are detached.
set -eu

out=$1
fsx_c=$2
shift 2
sections=${*:-pop gz zil work log}
want() { case " $sections " in *" $1 "*) return 0 ;; esac; return 1; }
pop=abz2pop     # populated: what a mount must list as FreeBSD does
gz=abz2gz       # gzip-compressed
zil=abz2zil     # an intent log left to replay
work=abz2work   # traces, access control lists, fsx
log=abz2log     # an intent log with clones and a directory-form attribute, left to replay
# Only the chosen sections' pools are checked for and cleaned up: another capture may hold the rest.
pools=
for sec in pop gz zil work log; do
    if want $sec; then eval "pools=\"\$pools \$$sec\""; fi
done
if want ask && ! want pop; then pools="$pools $pop"; fi
mds=

[ -e "$out" ] && { echo "$out exists; give a new directory" >&2; exit 1; }
for p in $pools; do
    ! zpool list -H "$p" >/dev/null 2>&1 || { echo "a pool named $p exists" >&2; exit 1; }
done
mkdir -p "$out/trace" "$out/img" "$out/alt" "$out/acl"

cleanup() {
    [ "${finished:-}" ] || echo "capture-z2: stopped early; run it under sh -x to see where" >&2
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

# trace NAME COMMAND...: the command's output, its control calls (ZFS_IOC_TRACE) and its system
# calls with their arguments (truss decodes nmount's options).
trace() {
    name=$1
    shift
    echo "\$ $*" >"$out/trace/$name.txt"
    doas env ZFS_IOC_TRACE=1 truss -f -o "$out/trace/$name.truss" "$@" \
        >>"$out/trace/$name.txt" 2>&1 || {
        echo "$name failed:" >&2
        tail -5 "$out/trace/$name.txt" >&2
        exit 1
    }
    # Only the calls that say what the command asked of the kernel.
    doas grep -E 'nmount|unmount|ioctl\(.*ZFS|statfs|getfsstat' "$out/trace/$name.truss" \
        >"$out/trace/$name.calls" || true
    doas rm "$out/trace/$name.truss"
}

# listing DIR FILE: what a mount of DIR must show: ls -lo, every access control list and extended
# attribute, every file's sum.
listing() {
    (
        cd "$1"
        echo "# ls -loR"
        doas ls -loR . | sed '/^total /d'
        echo "# getfacl"
        doas find . -print0 | sort -z | doas xargs -0 getfacl -h 2>&1 || true
        echo "# lsextattr"
        doas find . -print0 | sort -z | doas xargs -0 lsextattr -h user 2>&1 || true
        doas find . -print0 | sort -z | doas xargs -0 lsextattr -h system 2>&1 || true
        echo "# sha256"
        doas find . -type f -print0 | sort -z | doas xargs -0 sha256 -r || true
        echo "# getconf"
        getconf -a .
        # Each dataset's st_dev (vn_fsid of its f_fsid) and the f_fsid itself (mount -v).
        echo "# st_dev"
        doas find . -type d -print0 | sort -z | doas xargs -0 stat -f '%d %N' || true
        echo "# fsid"
        mount -v | grep " $(realpath .)" || true
    ) >"$2"
}

# keep POOL: the exported pool's image, compressed beside the listings.
keep() {
    zstd -19 -q "$out/img/$1.img" -o "$out/$1.img.zst"
    rm "$out/img/$1.img"
}

# --- a populated pool ---------------------------------------------------------------------------
if want pop; then
attach $pop
pop_md=$md
doas zpool create -R "$out/alt" $pop "/dev/$pop_md"
doas zfs create -o xattr=dir $pop/xdir
doas zfs create -o compression=gzip $pop/gz
top="$out/alt/$pop"
for d in "$top" "$top/xdir"; do
    doas sh -c "
        cd '$d'
        jot -b 'the quick brown fox jumps over the lazy dog' 20000 >text
        dd if=/dev/random of=random bs=64k count=8 status=none
        truncate -s 4m holes && printf head | dd of=holes conv=notrunc status=none
        printf middle | dd of=holes bs=1 seek=2097152 conv=notrunc status=none
        mkdir -p dir/sub && ln -s ../random dir/link && ln random dir/hard
        mkfifo dir/fifo
        setextattr user color green random
        setextattr user empty '' text
        setextattr system acl-free yes random
        chmod 4750 dir/sub && chown nobody:wheel dir/sub
        chflags nodump,uarchive text
        setfacl -a 0 u:nobody:read_data/write_data::allow random
        setfacl -a 0 g:operator:write_data::deny text
        setfacl -m everyone@:read_data:file_inherit/dir_inherit:allow dir
        touch dir/inherited && mkdir dir/inheriteddir
        touch -t 200001020304.05 random
    "
done
doas sh -c "cd '$top/gz' && jot -b 'gzip me gzip me gzip me' 50000 >text &&
    dd if=/dev/random of=random bs=64k count=4 status=none"
doas zfs snapshot -r $pop@first
listing "$top" "$out/$pop-listing.txt"
doas zpool export $pop
detach "$pop_md"
keep $pop

fi
# --- a gzip pool ---------------------------------------------------------------------------------
if want gz; then
# 160 MiB, a size the -kld cases' other disks do not have (tests/user/kld.c finds each by it).
attach $gz 160m
gz_md=$md
doas zpool create -R "$out/alt" -O compression=gzip-9 $gz "/dev/$gz_md"
doas zfs create -o compression=gzip-1 $gz/fast
doas sh -c "cd '$out/alt/$gz' && jot 200000 >numbers && cp numbers fast/numbers &&
    dd if=/dev/random of=random bs=128k count=4 status=none"
doas zpool export $gz
doas zpool import -R "$out/alt" -d "/dev/$gz_md" $gz
listing "$out/alt/$gz" "$out/$gz-listing.txt"
doas zfs get -rHp -o name,property,value compression,compressratio,used $gz >"$out/$gz-props.txt"
# A send decompresses every block: its stream's sum is what reading the pool must give. Sent
# twice, to show the stream is the same each time.
doas zfs snapshot -r $gz@capture
for i in 1 2; do
    for ds in $gz $gz/fast; do
        echo "$ds@capture $(doas zfs send $ds@capture | md5)"
    done
done >"$out/$gz-send-md5.txt"
doas zpool export $gz
detach "$gz_md"
keep $gz

fi
# --- an intent log to replay (the ZFS test suite's slog_replay method) --------------------------
if want zil; then
attach $zil 256m
zil_md=$md
doas zpool create -R "$out/alt" -O sync=always $zil "/dev/$zil_md"
doas sh -c "cd '$out/alt/$zil' && mkdir base && echo before >base/old && ln -s old base/oldlink"
doas zpool sync $zil
doas zpool freeze $zil
doas sh -c "
    cd '$out/alt/$zil'
    jot 30000 >written
    dd if=/dev/random of=random bs=32k count=4 status=none
    mkdir made made/deeper && touch made/file
    ln written made/hard && ln -s ../written made/sym
    mv base/old base/renamed && rm base/oldlink
    truncate -s 100000 written && truncate -s 1m random
    chmod 600 made/file && chown nobody made/file
    setextattr user replayed yes made/file
    setfacl -a 0 u:nobody:read_data::allow made/file
    printf punch | dd of=random bs=1 seek=500000 conv=notrunc status=none
"
doas zpool export $zil
detach "$zil_md"
cp "$out/img/$zil.img" "$out/img/$zil-replayed.img"
keep $zil      # before replay: what AbyssBSD must replay
md=$(doas mdconfig -a -t vnode -f "$out/img/$zil-replayed.img")
mds="$mds $md"
doas zpool import -R "$out/alt" -d "/dev/$md" $zil
listing "$out/alt/$zil" "$out/$zil-listing.txt"
doas zpool export $zil
detach "$md"
rm "$out/img/$zil-replayed.img"

fi
# --- an intent log with TX_CLONE_RANGE and TX_MKXATTR -------------------------------------------
if want log; then
# 224 MiB: a size of its own, as gz's.
attach $log 224m
log_md=$md
doas zpool create -R "$out/alt" -O sync=always $log "/dev/$log_md"
doas zfs create -o xattr=dir $log/xdir
l="$out/alt/$log"
# What is cloned must be on the disk before the freeze: a dirty block is copied instead.
doas sh -c "cd '$l' && dd if=/dev/random of=source bs=1000 count=400 status=none &&
    dd if=/dev/random of=over bs=128k count=2 status=none && echo plain >xdir/file"
doas zpool sync $log
doas zpool freeze $log
doas sh -c "
    cd '$l'
    cp source cloned
    cp source xdir/cloned
    cp source over
    setextattr user color blue xdir/file
    setextattr system kept yes xdir/file
    touch done
"
doas zpool export $log
detach "$log_md"
cp "$out/img/$log.img" "$out/img/$log-replayed.img"
keep $log
md=$(doas mdconfig -a -t vnode -f "$out/img/$log-replayed.img")
mds="$mds $md"
# The records themselves, to show the clones were logged as clones.
doas zdb -iii -e -p "/dev/$md" $log 2>&1 | grep -oE 'TX_[A-Z_]+' | sort | uniq -c >"$out/$log-records.txt" || true
doas zpool import -R "$out/alt" -d "/dev/$md" $log
(
    cd "$l"
    doas find . -type f -print0 | sort -z | doas xargs -0 sha256 -r
    doas find . -type f -print0 | sort -z | doas xargs -0 stat -f '%z %Sp %u %g %N'
    for ns in user system; do
        doas find . -type f | sort | while read -r f; do
            for n in $(doas lsextattr -qh $ns "$f"); do
                echo "$f $ns $n=$(doas getextattr -qh $ns "$n" "$f")"
            done
        done
    done
) >"$out/$log-listing.txt" 2>&1
doas zpool sync $log
doas zpool get -Hp -o property,value bcloneused,bclonesaved $log >>"$out/$log-listing.txt"
doas zpool export $log
detach "$md"
rm "$out/img/$log-replayed.img"

fi
# --- FreeBSD's answers about the kept pop image --------------------------------------------------
if want ask; then
zstd -dq "$POP_IMG" -o "$out/img/ask.img"
md=$(doas mdconfig -a -t vnode -o readonly -f "$out/img/ask.img")
mds="$mds $md"
doas zpool import -N -o readonly=on -o cachefile=none -R "$out/ask" -d "/dev/$md" $pop
doas mkdir -p "$out/ask"
cat >"$out/seek.c" <<'C'
#include <sys/types.h>
#include <errno.h>
#include <fcntl.h>
#include <inttypes.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>
/* Every stretch of data and hole of each file, up to the answer that ends them. */
int
main(int argc, char **argv)
{
	for (int i = 1; i < argc; i++) {
		int fd = open(argv[i], O_RDONLY), whence = SEEK_DATA;
		off_t end = lseek(fd, 0, SEEK_END), at = 0;

		printf("%s size %jd:", argv[i], (intmax_t)end);
		for (int n = 0; n < 64; n++) {
			off_t to = lseek(fd, at, whence);

			printf(" %s(%jd)=", whence == SEEK_DATA ? "data" : "hole", (intmax_t)at);
			if (to < 0) {
				printf("%s", errno == ENXIO ? "ENXIO" : strerror(errno));
				break;
			}
			printf("%jd", (intmax_t)to);
			at = to;
			whence = whence == SEEK_DATA ? SEEK_HOLE : SEEK_DATA;
		}
		printf("\n");
		close(fd);
	}
	return (0);
}
C
cc -O2 -o "$out/seek" "$out/seek.c"
doas zfs mount $pop
doas zfs mount $pop/xdir
(
    cd "$out/ask/$pop"
    echo "# seek"
    doas "$out/seek" holes xdir/holes text random xdir/text xdir/random
    for ns in user system; do
        echo "# $ns"
        doas find . | sort | while read -r f; do
            if names=$(doas lsextattr -qh $ns "$f" 2>&1); then
                for n in $names; do echo "$f $n=$(doas getextattr -qh $ns "$n" "$f" 2>&1)"; done
            else
                echo "$f: $names"
            fi
        done
    done
) >"$out/$pop-asked.txt" 2>&1
doas zpool export $pop
detach "$md"
rm "$out/img/ask.img" "$out/seek" "$out/seek.c"
doas rm -rf "$out/ask"

fi
# --- traces, access control lists, fsx -----------------------------------------------------------
if want work; then
attach $work 512m
work_md=$md
trace zpool-create-work zpool create -R "$out/alt" $work "/dev/$work_md"
w="$out/alt/$work"
doas zfs create $work/fs
trace zfs-unmount zfs unmount $work/fs
trace zfs-mount zfs mount $work/fs
trace zfs-set-readonly zfs set readonly=on $work/fs
mount -p | grep "^$work" >"$out/trace/mount-p-readonly.txt" || true
trace zfs-set-readwrite zfs set readonly=off $work/fs
trace zfs-set-atime zfs set atime=off $work/fs
mount -p | grep "^$work" >"$out/trace/mount-p.txt" || true
df -k "$w/fs" | sed 1d | awk '{print $1, $6}' >"$out/trace/df.txt"
getconf -a "$w/fs" >"$out/trace/getconf.txt"
doas zfs create -o mountpoint=legacy $work/legacy
doas mkdir "$out/legacy"
trace mount-legacy mount -t zfs $work/legacy "$out/legacy"
trace umount-legacy umount "$out/legacy"
doas sh -c "echo one >'$w/fs/f'"
doas zfs snapshot $work/fs@one
doas sh -c "echo two >'$w/fs/f' && echo extra >'$w/fs/g'"
trace zfs-rollback-mounted zfs rollback $work/fs@one
cat "$w/fs/f" >"$out/trace/rollback-result.txt"
ls "$w/fs" >>"$out/trace/rollback-result.txt"
doas sh -c "zfs send $work/fs@one >'$out/stream'"
doas zfs create $work/recv
doas sh -c "echo other >'$w/recv/h'"
doas sh -c "ZFS_IOC_TRACE=1 zfs receive -F $work/recv <'$out/stream'" >"$out/trace/zfs-receive-mounted.txt" 2>&1 ||
    echo "receive: failed" >>"$out/trace/zfs-receive-mounted.txt"
ls "$w/recv" >>"$out/trace/zfs-receive-mounted.txt"
doas rm "$out/stream"

# Access control lists: chmod under each aclmode, new files under each aclinherit, each acltype.
for mode in discard groupmask passthrough restricted; do
    doas zfs create -o aclmode=$mode $work/mode-$mode
    d="$w/mode-$mode"
    {
        doas touch "$d/f"
        doas setfacl -a 0 u:nobody:read_data/write_data::allow "$d/f"
        doas setfacl -a 0 g:operator:execute::deny "$d/f"
        echo "# chmod 640"
        doas chmod 640 "$d/f" 2>&1 || echo "chmod: failed"
        doas getfacl "$d/f"
        echo "# chmod 755"
        doas chmod 755 "$d/f" 2>&1 || echo "chmod: failed"
        doas getfacl "$d/f"
    } >"$out/acl/aclmode-$mode.txt" 2>&1
done
for inh in discard noallow restricted passthrough passthrough-x; do
    doas zfs create -o aclinherit=$inh $work/inherit-$inh
    d="$w/inherit-$inh"
    {
        doas mkdir "$d/top"
        doas setfacl -a 0 u:nobody:read_data/execute:file_inherit/dir_inherit:allow "$d/top"
        doas setfacl -a 0 g:operator:write_data:file_inherit:deny "$d/top"
        doas setfacl -a 0 everyone@:execute:file_inherit/inherit_only:allow "$d/top"
        doas sh -c "umask 022; touch '$d/top/file'; mkdir '$d/top/dir'"
        doas install -m 755 /dev/null "$d/top/exec"
        for f in top top/file top/dir top/exec; do doas getfacl "$d/$f"; done
    } >"$out/acl/aclinherit-$inh.txt" 2>&1
done
for t in nfsv4 posix off; do
    doas zfs create -o acltype=$t $work/type-$t
    d="$w/type-$t"
    {
        doas touch "$d/f"
        echo "# getconf"
        getconf ACL_NFS4 "$d/f"
        getconf ACL_EXTENDED "$d/f"
        echo "# getfacl"
        doas getfacl "$d/f" 2>&1 || echo "getfacl: failed"
        echo "# setfacl"
        doas setfacl -a 0 u:nobody:read_data::allow "$d/f" 2>&1 || echo "setfacl: failed"
        doas getfacl "$d/f" 2>&1 || echo "getfacl: failed"
    } >"$out/acl/acltype-$t.txt" 2>&1
done

# fsx, built here from FreeBSD's source, with the seeds and counts AbyssBSD's runs use.
cc -O2 -o "$out/fsx" "$fsx_c"
doas zfs create $work/fsx
{
    for run in "20000 7" "100000 1" "100000 2" "100000 3" "1000000 6"; do
        set -- $run
        echo "# fsx -q -N $1 -S $2"
        if doas "$out/fsx" -q -N "$1" -S "$2" "$w/fsx/fsx.data" 2>&1 | tail -3; then :; fi
        doas rm -f "$w/fsx/fsx.data" "$w/fsx/fsx.data.fsxgood" "$w/fsx/fsx.data.fsxlog"
    done
} >"$out/fsx.txt" 2>&1
rm "$out/fsx"

trace zfs-unmount-forced zfs unmount -f $work/fs
doas zpool export $work
detach "$work_md"
rm "$out/img/$work.img"

fi

finished=1
cleanup
trap - EXIT
rmdir "$out/img"
doas rm -rf "$out/alt" "$out/legacy"
[ -e "$out/acl" ] && rmdir "$out/acl" 2>/dev/null || true
doas chown -R "$(id -u):$(id -g)" "$out"
uname -r >"$out/release.txt"
sysctl -n vfs.zfs.version.module >>"$out/release.txt"
zpool list -H -o name
ls -lR "$out" || true
