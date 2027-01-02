# ZFS as Z3 leaves it (docs/storage/zfs.md §14): snapshots and `.zfs`, clones and
# promotion, send and receive by the files' sums, delegation, a dataset in a jail, a volume as a
# disk, and an encrypted dataset with its keys.
kldload zfs > /dev/null 2>&1
mdconfig -a -t malloc -s 192m -u 9
zpool create -f -m none -o ashift=12 diffy /dev/md9
mkdir m n

# Snapshots, as `.zfs` shows them, mounted by looking in and unmounted by name.
zfs create -o mountpoint=legacy diffy/s
mount -t zfs diffy/s $PWD/m
echo one > m/f
mkdir m/d
echo inner > m/d/g
zfs snapshot diffy/s@one
echo two > m/f
zfs snapshot diffy/s@two
show sh -c 'ls -a m/.zfs; ls m/.zfs/snapshot'
show sh -c 'cat m/.zfs/snapshot/one/f m/.zfs/snapshot/two/f m/.zfs/snapshot/one/d/g'
show sh -c 'mount -p | grep "diffy/s@" | wc -l | tr -d " "'
show sh -c 'echo x > m/.zfs/snapshot/one/f 2>&1'
show sh -c 'rm -f m/.zfs/snapshot/one/f 2>&1 < /dev/null'
show sh -c 'ls -ld m/.zfs/snapshot/one | cut -c1-10'

# Files by handle: a file, a directory, the control directories, a snapshot's file (whose handle
# names the snapshot too, and finds the file through the dataset while the snapshot is mounted).
show zfsprobe fh m/f
show zfsprobe fh m/d
show zfsprobe fh m/.zfs
show zfsprobe fh m/.zfs/snapshot
show zfsprobe fh m/.zfs/snapshot/one/f
show zfsprobe fhsnap m/.zfs/snapshot/one/d/g m
echo gone > m/h
show zfsprobe fhforge m/h
zfs set snapdir=visible diffy/s
show sh -c 'ls -a m | tr "\n" " "; echo'
zfs set snapdir=hidden diffy/s
show sh -c 'ls -a m | tr "\n" " "; echo'
show zfs destroy diffy/s@one
show sh -c 'mount -p | grep "diffy/s@" | wc -l | tr -d " "'
zfs rename diffy/s@two diffy/s@renamed
show sh -c 'ls m/.zfs/snapshot'
show sh -c 'cat m/.zfs/snapshot/renamed/f'
show zfs list -H -o name -t snapshot -r diffy/s

# A clone changes on its own; promoting it moves the origin.
zfs clone diffy/s@renamed diffy/c
zfs set mountpoint=legacy diffy/c
mount -t zfs diffy/c $PWD/n
echo clone > n/own
show zfs get -H -o name,property,value origin diffy/c
show zfs destroy diffy/s@renamed
zfs promote diffy/c
show zfs get -H -o name,property,value origin diffy/c diffy/s
show sh -c 'ls n; cat n/f'
umount n

# Streams, compared by what they carry (the files' sums), full and incremental and replicated.
echo three > m/f
zfs snapshot diffy/s@three
zfs send diffy/s@three | zfs receive -u -o mountpoint=legacy diffy/r1
zfs create diffy/rr
zfs send -R diffy/s@three | zfs receive -u -d diffy/rr
mount -t zfs diffy/r1 $PWD/n
show sh -c 'cat n/f n/d/g'
umount n
echo four > m/f
zfs snapshot diffy/s@four
zfs send -i @three diffy/s@four | zfs receive -F diffy/r1
show zfs list -H -o name -t snapshot -r diffy/r1
mount -t zfs diffy/r1 $PWD/n
show sh -c 'cat n/f'
umount n
show sh -c 'zfs send -i @three diffy/s@four | zfs receive diffy/r1 2>&1 | tail -1'
umount m

# Delegation: a user who may create and snapshot below one dataset, and no further.
zfs create diffy/dg
zfs allow -u nobody create,snapshot,mount diffy/dg
show zfs allow diffy/dg
show su -m nobody -c "zfs create diffy/dg/mine"
show su -m nobody -c "zfs snapshot diffy/dg/mine@a"
show su -m nobody -c "zfs create diffy/outside 2>&1"
show su -m nobody -c "zfs destroy diffy/dg/mine@a 2>&1"
zfs unallow -u nobody diffy/dg
show su -m nobody -c "zfs create diffy/dg/more 2>&1"

# A dataset in a jail: attached, seen from inside, administered there.
zfs create -o mountpoint=none diffy/j
zfs create -o mountpoint=none diffy/j/in
zfs set jailed=on diffy/j/in
jail -c name=zj path=/ host.hostname=zj persist allow.mount=1 allow.mount.zfs=1 enforce_statfs=1 > /dev/null 2>&1
show zfs jail zj diffy/j/in
show jexec zj zfs list -H -o name,jailed -r diffy/j/in
show jexec zj zfs create diffy/j/in/made
show jexec zj zfs create diffy/j/outside 2>&1
show jexec zj zfs snapshot diffy/j/in/made@s
show zfs list -H -o name -r diffy/j
show zfs unjail zj diffy/j/in
jail -r zj > /dev/null 2>&1

# A volume: its disk, a pattern through it, a file system on it, a snapshot as a disk.
zfs create -V 16m -o volblocksize=16k diffy/v1
zfs create -V 8m -o volmode=dev diffy/vd
zfs create -V 4m -o volmode=none diffy/vn
show sh -c 'ls /dev/zvol/diffy | tr "\n" " "; echo'
show diskinfo /dev/zvol/diffy/v1
yes 'zvol pattern' | dd of=/dev/zvol/diffy/v1 bs=64k count=16 iflag=fullblock 2> /dev/null
show sh -c 'dd if=/dev/zvol/diffy/v1 bs=64k count=16 2> /dev/null | sha256 -q'
newfs -U /dev/zvol/diffy/v1 > /dev/null
mount /dev/zvol/diffy/v1 $PWD/m
echo on-a-volume > m/f
umount m
show sh -c 'fsck_ffs -n /dev/zvol/diffy/v1 > /dev/null; echo $?'
zfs snapshot diffy/v1@s
zfs set volsize=24m diffy/v1
show diskinfo /dev/zvol/diffy/v1
zfs set snapdev=visible diffy/v1
show sh -c 'ls /dev/zvol/diffy | tr "\n" " "; echo'
show diskinfo /dev/zvol/diffy/v1@s
mount -r -t ufs /dev/zvol/diffy/v1@s $PWD/m
show cat m/f
umount m
zfs set snapdev=hidden diffy/v1
show zfs destroy diffy/v1
show sh -c 'exec 3< /dev/zvol/diffy/vd; zfs destroy diffy/vd 2>&1; exec 3<&-'

# Encryption: keys loaded, unloaded and wrong; a raw send of it.
printf '0123456789abcdef0123456789abcdef' > key
printf 'fedcba9876543210fedcba9876543210' > wrong
zfs create -o encryption=aes-256-gcm -o keyformat=raw -o keylocation=file://$PWD/key -o mountpoint=legacy diffy/e
mount -t zfs diffy/e $PWD/m
echo secret > m/f
umount m
show zfs get -H -o name,property,value encryption,keyformat,keystatus diffy/e
zfs unload-key diffy/e
show zfs get -H -o name,property,value keystatus diffy/e
show sh -c 'mount -t zfs diffy/e m 2>&1'
show sh -c 'zfs load-key -L file://$PWD/wrong diffy/e 2>&1'
show zfs load-key diffy/e
mount -t zfs diffy/e $PWD/m
show cat m/f
umount m
zfs snapshot diffy/e@one
zfs send -w diffy/e@one | zfs receive -u diffy/eraw
show zfs get -H -o name,property,value keystatus,encryptionroot diffy/eraw
show zfs load-key -L file://$PWD/key diffy/eraw
zfs set mountpoint=legacy diffy/eraw
mount -t zfs diffy/eraw $PWD/m
show cat m/f
umount m

zpool destroy -f diffy
mdconfig -d -u 9
