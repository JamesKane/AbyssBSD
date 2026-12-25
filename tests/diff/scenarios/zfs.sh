# ZFS in the ways pjdfstest does not reach (docs/storage/zfs.md §14): a legacy mount, live
# property changes, a default quota, project identifiers, `zfs upgrade`, rollback and
# `receive -F` of mounted datasets, block cloning, posix_fallocate. (Intent log replay is
# the `kld` case's: it needs a pool a crash left.)
kldload zfs > /dev/null 2>&1
mdconfig -a -t malloc -s 192m -u 8
zpool create -f -m none -o ashift=12 diffz /dev/md8
zfs set compression=off diffz
mkdir m
Z=$DIFFBIN/zfsprobe

# A legacy mount, as `mount -t zfs` makes it.
zfs create -o mountpoint=legacy diffz/a
mount -t zfs diffz/a $PWD/m
show sh -c 'mount -p | grep diffz/a'
show $Z iosize m

# Live properties: the block size a file system reports follows `recordsize`.
zfs set recordsize=16k diffz/a
show $Z iosize m
zfs set recordsize=64k diffz/a
show $Z iosize m
show zfs get -Hp -o name,property,value recordsize,atime,readonly diffz/a
zfs set atime=off diffz/a
show zfs get -Hp -o name,property,value atime diffz/a
show sh -c 'mount -p | grep diffz/a'
zfs set readonly=on diffz/a
show sh -c 'sh -c "echo x > m/ro" 2>&1'
zfs set readonly=off diffz/a
show sh -c 'echo x > m/rw && cat m/rw'

# A default quota: once the transaction group has accounted what was written, more is refused.
zfs set defaultuserquota=256k diffz/a
dd if=/dev/random of=m/q bs=128k count=4 > /dev/null 2>&1
zpool sync diffz
sleep 1
show sh -c 'sh -c "echo x >> m/q" 2>&1'
zfs set defaultuserquota=none diffz/a
show sh -c 'echo x >> m/q && echo appended'
rm m/q

# Project identifiers, as a file and a directory inherit them.
mkdir m/p
show zfs project -p 78 -s m/p
show zfs project -d m/p
echo data > m/p/f
show $Z project m/p/f
show zfs project -d m/p

# `zfs upgrade` of a mounted file system.
umount m
zfs create -o mountpoint=legacy -o version=3 diffz/old
mount -t zfs diffz/old $PWD/m
echo before > m/before
show zfs get -Hp -o name,property,value version diffz/old
zfs upgrade diffz/old > /dev/null
show zfs get -Hp -o name,property,value version diffz/old
echo after > m/after
show sh -c 'cat m/before m/after'
umount m

# Rollback of a mounted file system, an open file across it.
mount -t zfs diffz/a $PWD/m
echo one > m/r
zfs snapshot diffz/a@s
echo two > m/r
echo more > m/new
exec 3< m/r
zfs rollback diffz/a@s
show sh -c 'cat m/r; ls m/new 2>&1'
show sh -c 'cat <&3'
exec 3<&-

# `receive -F` of an incremental stream into a mounted file system.
rm -f m/new m/r m/q m/rw
zfs snapshot diffz/a@t
zfs create -o mountpoint=legacy diffz/b
zfs send diffz/a@t | zfs receive -F diffz/b
mkdir n
mount -t zfs diffz/b $PWD/n
echo local > n/local
echo changed > n/p-gone
echo new > m/after
zfs snapshot diffz/a@u
zfs send -i @t diffz/a@u | zfs receive -F diffz/b
show sh -c 'cat n/after; ls n/local 2>&1'
umount n

# Block cloning across the file systems of one pool, and posix_fallocate.
dd if=/dev/random of=m/big bs=128k count=2 > /dev/null 2>&1
show $Z clone m/big m/big2
show cmp m/big m/big2
show $Z fallocate m/fa 0 100000
show $Z fallocate m/fa 0 50
show $Z fallocate m/fa 200000 4096
show sh -c 'dd if=m/fa bs=4k count=1 2> /dev/null | od -An -tx1 | head -2'

umount m
zpool destroy diffz
mdconfig -d -u 8
