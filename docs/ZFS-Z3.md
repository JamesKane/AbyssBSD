# OpenZFS: stage Z3

Status: **design, reviewed** (2026-12-17; an independent agent, read-only, found the changes marked *review* below, taken in). It works out stage Z3 of [ADR-0038](adr/0038-openzfs.md)
after [ZFS-Z2.md](ZFS-Z2.md) (stage Z2, done 2026-12-17 on OpenZFS 2.4.4, FreeBSD 15.2). The
behavior reference is FreeBSD 15.2's `release/15.2.0` (`sys/contrib/openzfs/module/os/freebsd/zfs`),
not `../freebsd-src`'s HEAD. Rulings of the owner already made (2026-12-17): encryption is in Z3;
volumes are GEOM providers; speed gaps are Z5's.

## 1. What Z3 delivers

- **Snapshots, mounted.** The `.zfs` directory (`snapdir` visible and hidden), `.zfs/snapshot/NAME`
  mounting on lookup and unmounting after use or by `zfs unmount`, `zfs snapshot` and `zfs
  destroy` of a snapshot that is mounted, `zfs rename` of one, the snapshots' `st_dev` and
  `statfs`, and `mnt_time` (snapshot times).
- **Clones and streams.** `zfs clone`, `zfs promote`, `zfs send` and `zfs receive` in every form
  the tools offer (full, incremental, `-R`, `-p`, resumable `-s` and `-t`, embedded, compressed,
  large-block, `zfs diff`, `zfs bookmark`), all through `/dev/zfs` as Z1 and Z2 left it; Z3 tests
  and fixes them, since the portable code does the work.
- **Delegation and jails.** `zfs allow` and `unallow` (`dsl_deleg`, checked by the layer's
  `secpolicy_*` and `zfs_secpolicy_*` where FreeBSD's does), `zfs jail` and `unjail`, a dataset
  with `jailed=on` mounted and administered from inside the jail, and `allow.mount.zfs`.
- **Volumes.** `zfs create -V` makes a GEOM provider (`zvol/POOL/NAME` and `dev`/`geom`/`none`
  modes of `volmode`), with reads, writes, `BIO_DELETE`, flush, resize on `volsize`, `snapdev`
  providers for snapshots, `volblocksize`, sector sizes, and `zvol_busy`'s rule for unload.
- **Encryption.** `encryption=aes-128/192/256-ccm/gcm`, `keyformat` (raw, hex, passphrase),
  `keylocation`, `zfs load-key`, `unload-key`, `change-key`, mounting an encrypted dataset, raw
  send and receive, `zpool` and `zfs` with keys, and the dataset's and pool's encryption
  features; the stubs of `os/refused.rs` are replaced.

**Exit.** As ADR-0038 has it, with 15.2: FreeBSD's ZFS tests in its kyua suite (`cddl/usr.sbin/zfsd`
excluded) triaged as v1.0's were, and pools exchanged with FreeBSD 15.2 in both directions, 15.1's
kept as a test. In full, on both architectures:

1. `.zfs` and snapshot mounts list, read and unmount as FreeBSD's do (§3 ground truth), including
   `snapdir=hidden`, `zfs rename -r` and `destroy` under a mounted snapshot, and a forced unmount.
2. `pjdfstest`, `fsx` and the `kld` cases of Z2 still pass; `pjdfstest` on a snapshot is read-only.
3. A send of a populated dataset received on FreeBSD 15.2 and one received by us from FreeBSD give
   the same listing and `sha256` sums of the files (full, incremental, `-R`, resumed, raw
   encrypted); the stream bytes are compared only for the same snapshot sent twice by one side
   (raw streams carry fresh IVs), otherwise `zstreamdump`'s structure (*review*).
4. A volume made by us is read by FreeBSD (`dd`, `newfs`, `fsck`, `zfs snapshot`), and one made by
   FreeBSD, read, written and `newfs`ed by us, with `UFS` mounted on it and `fsck_ffs` clean (UFS
   on a disk of the disk class is v1.0's, shown for `md`; a volume is such a disk).
5. An encrypted dataset made by us loads with FreeBSD's key and mounts there, and the other way;
   wrong keys are refused as FreeBSD refuses them; `change-key` and raw receive agree.
6. Delegation and jail scenarios as FreeBSD gives them (differential scenarios, §3).
7. Module lifetime as Z2's `zfs_busy` and Z1's `zvol_busy` rule, by the same cases: unload is
   refused while a snapshot is mounted or a volume node exists, and the loop of loads leaves nothing.
8. Stack within 12 KiB on the new paths (§7); the `unsafe` review of what Z3 changes; the link
   map of §5.9 of Z2 again.
9. Speed is recorded, not gated (Z5's); the numbers of Z2 §12 step 11 are measured again.

## 2. Changes asked of ADR-0038

1. The Z3 row's exit says 15.1; it is 15.2 now (BASELINE-15.2.md §4), with 15.1's pools kept as a test.
2. Volumes are GEOM providers (owner's ruling); the row's "volumes" gets that sentence.
3. Encryption is in Z3 as the row says; `geom_eli` for the installer is a separate piece, Release 2's.

## 3. Ground truth (step 1)

On the build server (15.2, `doas`), by new sections of `tests/zfs/capture-z2.sh` or a
`capture-z3.sh` of its habits (pools on memory disks under `abz3*`, `-R` under the output
directory, only its own disks detached):
- a populated pool with snapshots, a clone, bookmarks, `.zfs` listings (`ls -loR .zfs`), `st_dev`
  of each snapshot, `getconf`, `mount -p` while snapshots are mounted, `statfs`;
- traces (`ZFS_IOC_TRACE`, `truss`) of mount and unmount of snapshots, `zfs promote`, `send`,
  `receive`, `allow`, `jail`, `create -V`, `load-key`;
- send streams (`zstreamdump`) and their sums, full and incremental, `-R`, resumable;
- a volume pool: `geom provider list` text, `diskinfo`, `dd` sums, `newfs`, UFS files;
- an encrypted pool: `zfs get encryption,keyformat,keystatus`, the key files, a raw send, the
  ciphertext's sums after `scrub`;
- jail and delegation scenarios as `tests/diff` scenarios (they run on stock 15.2 and ours);
- the kyua ZFS tests as they run on stock 15.2 (the B4 baseline of `tests/kyua/freebsd`); the
  ones that need what we do not offer (`zfs jail` with `vimage`, `sharenfs`, a second machine) are
  named and excluded with their reasons at this step, not at the end (*review*);
- the forced and plain unmounts of a snapshot (`umount -f`, `zfs unmount -f`, `mount -f` over it)
  and `zfs rename`, `destroy` of a mounted one (*review*).

## 4. Kernel changes

K1. **Mounting on lookup** (*review*: the lock order is the risk, §8). FreeBSD's `zfsctl_snapdir_lookup` mounts a snapshot on the vnode it
found (`zfsctl_snapshot_mount` makes a mount with `vfs_domount`) and the lookup then crosses it.
`sys/vfs/src/namei.rs` mounts only on directories by `mount(2)`; it gets a file system's hook,
`FileSystem::cross(&self, vnode) -> Option<Arc<Vnode>>`, used where `namei` meets a node the file
system marks as an automount point, and an unmount by timeout or `zfs unmount` through it
(`begin_unmount` and `unmount_aborted` exist, `mount.rs`). The mount table's lock is not held
across the file system's mount; two lookups of one snapshot meet FreeBSD's `zfs_snapshot_lock` and
`sd_lock` (one mounts, the other waits and crosses), and a lookup of a snapshot being unmounted
gets `EBUSY` as FreeBSD's does.
K2. **Mount times.** `Mount::time` (FreeBSD's `mnt_time`) for `st_birthtime` of `.zfs` entries.
K3. **Virtual disks from a module.** `sys/storage` registers a `Disk` with `DiskQueues`, and
`Disk::resize` exists; `mdisk.rs` is the kernel's own, not exported. A module needs to register and
remove a disk of a fixed name with its own queue, an open count `zvol_busy` can ask, `candelete`,
`physpath` and rotation attributes, and `FIOSEEKDATA`; `Disk::driver_ioctl` serves `DIOCGMEDIASIZE`,
`DIOCGSECTORSIZE`, `DIOCGDELETE`, `DIOCGSTRIPE*`, `DIOCGFLUSH` and `DIOCGATTR` (*review*). Exported
to modules as the others.
K4. **GEOM's topology lock.** Z2 left it out; volumes need `spa_namespace` and GEOM-free open
paths to agree (§5.4).
K5. **Ciphers** (*review*). `lib/data/crypto` has AES (128, 192, 256-bit keys), GCM with a fixed
12-byte nonce on contiguous buffers, CBC, HMAC, SHA-1, SHA-256, SHA-512, ChaCha. It gets AES-CCM
written from scratch (counter mode and CBC-MAC, ZFS's 13-byte nonce and 16-byte tag), GCM and CCM
over scatter lists (an ABD's chunks), checked against known-answer vectors and against vectors
FreeBSD 15.2's own `zio_crypt` tests give. The C `hkdf.c` is compiled already; PBKDF2 is `libzfs`'s,
userland.
K6. **Jails** (*review*). `jail.rs` parses `allow.mount` and `allow.mount.NAME` and `cred` carries the
prison; missing is the prison-to-dataset association (FreeBSD's `zfs_jail`: `PR_ALLOW_MOUNT_ZFS`,
the attached datasets), the registration of `zfs_ioc_jail` and `zfs_ioc_unjail` (`system.rs`), the
visibility rule (`zfs list` and snapshot iteration show a jail only what is attached to it), the
`jailed` checks in `zfs_secpolicy_*`, and `mount(2)` of ZFS from a jail by a delegated user.
K7. **Credentials.** `secpolicy_*` already map to our privilege checks (Z2); delegation adds
`zfs_secpolicy_*` decisions the C makes, which need `cred_t` queries for jail and uid.

Each change is shown by a test of the kernel alone before ZFS uses it, as Z2's K1 to K9.

## 5. The layer

### 5.1 `.zfs` and snapshots

Entry points to write: `zfsctl_create`, `zfsctl_destroy`, `zfsctl_root_lookup`, `zfsctl_is_node`,
`zfsctl_snapshot_unmount` (today 0), `zfsctl_snapshot_rename` and `_remove`, the expiry task
(`zfs_expire_snapshot`, `z_snap_defer_time`), and the stubs of `os/unmounted.rs` that need bodies
once mounts exist: `zfs_ioctl_update_mount_cache`, `zfs_get_temporary_prop`,
`zfs_get_vfs_flag_unmounted`, `zfs_racct_*`; `zfsvfs_update_fromname` follows renames of mounted
snapshots. `zfs rename`, `destroy_snaps` and `recv` (`dsl_dataset_rename_snapshot`) all reach these,
so snapshots come before streams. A snapshot mount's `fsid` and `st_dev` follow `zfsctl_snapshot_*`.

FreeBSD's `zfs_ctldir.c` (1,371 lines): `zfsctl_root`, `.zfs/snapshot`, `.zfs/shares`, the
`snapdir` node types and their vnode operations (lookup, readdir, getattr, access, readlink for
nothing, `reclaim`). We write them in Rust as nodes of the same file system, with `z_ctldir` and
`z_show_ctldir` as `Zfsvfs` already declares. A snapshot mount is a `Zfs` whose `zfsvfs` has
`dmu_objset_is_snapshot`: Z2's `register_callbacks` refuses it (`EOPNOTSUPP`); Z3 allows it, read
only, with the snapshot's own `st_dev`. Mount, unmount and expiry follow `zfsctl_snapshot_*`.
Open items carried: `prune::renamed`'s last-reference drop and the cache purge under the teardown
lock are redone here, since renames of mounted snapshots run through the same list.

### 5.2 Clones, promotion, send and receive

Portable C. The platform pieces are `zfs_ioc_*` entry points already served, the file descriptors
(`zfs_file_*` on our `File`), `zfs_suspend_fs` and `zfs_resume_fs` (Z2 step 10), and the
`kstat`s. Z3's work is tests: the §3 streams in both directions, resumable and raw ones, and
whatever the tests turn up in the layer. Sends of mounted datasets rely on `zfs_get_data`.

### 5.3 Delegation and jails

`dsl_deleg.c` is compiled; what was stubbed or refused is `zfs_secpolicy_*`'s cred side and the
`zfs jail` ioctl (`zfs_ioc_jail`, `zfs_ioc_unjail`). Pieces: the jail attach (K6), the mount
privilege test for a delegated mount, `zfs_jailed` in `zfsvfs_create` and the `jailed` property
callback, `zfs_ioctl_os.c`'s `zfs_ioc_nextboot` (not ours, Release 2's nextboot) left out.

### 5.4 Volumes

The stubs of `os/unmounted.rs` to replace (*review*): `zvol_os_is_zvol` (also `zpool create`'s
device check), `create_minor`, `remove_minor`, `rename_minor` (in step with `zfs rename -r`),
`set_capacity`, `set_disk_ro`, `update_volsize`, `zvol_os_free`, and `zvol_set_volmode` and
`zvol_set_snapdev` driving them for every child. A pool whose device is a volume of itself, or
swap on one, is refused (`EINVAL`), as FreeBSD refuses it.

`zvol_os.c` (1,668 lines) is the reference; the portable `zvol.c` is compiled. The layer
implements `zvol_os_*` in Rust over K3: a `Disk` per volume named `zvol/POOL/NAME`, with `volmode`
(`geom`: a provider; `dev`: a device node only; `none`), requests mapped as `zvol_os_read_zv`,
`write`, `BIO_DELETE` to `zvol_os_delete`, `BIO_FLUSH` to the intent log, the `DIOC*` ioctls the
disk class serves, `volsize` growth by resize, `snapdev=visible` providers for snapshots,
`volthreading` (`zvol_request_sync` and the threads), `zvol_busy` for unload (Z1's rule now has a
body), and `zfs destroy` of a volume with open nodes (`EBUSY`).

### 5.5 Encryption

`dsl_crypt.c` and `hkdf.c` are compiled; **`zio_crypt.c` is not** (`files.txt`), and `os/refused.rs`
stubs the whole family (`zio_crypt_*`, `crypto_mac*`, and `crypto_mech2id`, which answers
"invalid"). Step 2 rules between (a) compiling `zio_crypt.c` with a Rust `crypto_os` under it (the
ICP-style `crypto_mech2id`, `crypto_encrypt`, `crypto_mac_init`, `_update` and `_final` calls that
FreeBSD's `crypto_os.c` gives) and (b) writing its functions in Rust. Proposed: (a), since `zio_crypt.c`
is upstream's portable code and the contract is small. Either way these exist over K5: `crypto_mac*` (HMAC-SHA512 and SHA-256), `zio_crypt_key_init`, `key_wrap`, `key_unwrap`,
`zio_do_crypt_data` and `_abd` (AES-CCM and GCM over ABDs, with the IV, salt and MAC placed in
the block pointer as `zio_crypt_encode_*` define: our stubs for those return too), `zio_crypt_do_hmac`,
`zio_crypt_do_objset_hmacs`, `zio_crypt_generate_iv*`, `zio_crypt_do_indirect_mac_checksum_abd`.
The encoders stubbed as `nothing!` today are written. Keys stay in memory only as FreeBSD's
(`zc_key` with a wrapped copy), are zeroed on `unload-key`, and are never logged. Random numbers
come from the kernel's. Mounting asks `dsl_crypto_key_*`; reads of an unloaded dataset fail as
FreeBSD's (`EACCES` at mount, `ENOKEY`-like errors the C picks).

## 6. Stack

Z2's rule stands (12 KiB of 16 KiB on every path named, debug kernels). New paths measured: a
snapshot mount from `lookup`, a volume request through `zvol_os_write` to the DMU, an encrypted
read and write through the cipher on the I/O pipeline's taskq threads (not the caller's), `send`
and `receive` ioctls. A path over it goes to the owner at once.

## 7. Order of work

Encryption comes before streams, because raw streams and the layer on ciphertext (§8) need it
(*review*).

1. **Ground truth** (§3), on the server. Shown by the corpus and scenarios.
2. **K5 and encryption** (§5.5). Known-answer vectors; an encrypted pool of FreeBSD's mounts and
   reads here and ours there, keys loaded, unloaded, wrong; pjdfstest and `fsx` on an encrypted dataset.
3. **K1, K2: mount on lookup and times.** `ktest_fs` with an automount point.
4. **Snapshots and `.zfs`** (§5.1). FreeBSD's `.zfs` listings, mount and unmount, `snapdir`, rename and destroy under a mounted snapshot.
5. **Clones, promote, streams** (§5.2). The sums of §3 both directions, resumable, raw.
6. **Jails and delegation** (K6, K7, §5.3). Differential scenarios.
7. **K3, K4, volumes** (§5.4). A volume made by each side read by the other; `newfs` and `fsck_ffs`.
8. **The exit** (§1): kyua triage, the exchanges, the `unsafe` review, the link map, stack marks.

Between steps: the `kld` matrix and pjdfstest of Z2 keep passing; docs-only steps do not build.

## 8. Risks

- **Mount on lookup crosses the VFS's locks.** `namei`'s mount table is a spin lock and the
  lookup holds the parent's locks. Guard: K1's own test, FreeBSD's order (`vfs_busy` before the
  mount, `zfs_snapshot_lock`), and `EBUSY` for a lookup of a snapshot going away.
- **GEOM's topology lock** (K4), which Z2 left out: a volume's disk can deadlock with
  `spa_namespace_lock` in `zfs destroy` or `rename` of an open volume. Guard: `zvol_state_lock`
  order as `zvol_os.c`'s, and a test that destroys and renames volumes under I/O.
- **A pool on a volume of itself, swap on a volume.** Re-enters the DMU on the allocation path.
  Refused, as FreeBSD's `zvol_os_is_zvol` check does.
- **Keys outside their buffers.** Keys must not reach crash dumps (DUMP.md) or swap: the dump
  skips the key allocations (`zc_key`), they are zeroed on unload, and the console is grepped.
- **Raw sends across architectures.** x86_64 and aarch64 pools both ways, little-endian, shown.
- **The exit needs the build server up** (it is down while it runs AbyssBSD on the Z690: CI notes).
- **A volume's I/O re-enters the DMU from a bio path.** Guard: the volume's `Disk` queue has its own
  threads (`zvol_request_sync` off), as `md`'s does.
- **Ciphers on the I/O path under pressure.** Guard: the key schedule is made at key load, never
  in the pipeline; the pipeline's memory comes from the ABDs it already has.
- **Wrong key material in a log.** Guard: the stubs' tracing never prints a buffer; tests grep the
  console for the test keys.
- **Streams from other versions.** Guard: the kyua tests and 15.1's pools kept as a test.
- **Encrypted pools and the pjdfstest/fsx runs.** Guard: Z2's exit runs again on an encrypted
  dataset (`encryption=aes-256-gcm`), so the layer's paths are tested with ciphertext under them.

## 9. Decisions asked of the owner

Already ruled (2026-12-17): encryption in Z3; volumes as GEOM providers; speed is Z5's.

a. **How the exit shows encryption.** Proposed: both ways with 15.2 (a dataset each side made,
   loaded and mounted on the other), not ours alone.
b. **Automount lifetime.** FreeBSD unmounts a snapshot after `zfs_expire_snapshot` (300 s by
   default, `vfs.zfs.expire_snapshot`). Proposed: the same, driven by a task of ours, tested with
   a lowered value.
c. **`.zfs/shares`.** FreeBSD makes the directory and nothing else (no shares on FreeBSD).
   Proposed: the same, an empty directory.

## 10. Review

Not yet. As Z2's: an independent read-only agent reads this and its findings are taken in before
the status changes to "accepted design".

## 11. Progress

**Step 1, ground truth (2026-12-17).** `tests/zfs/capture-z3.sh` ran on FreeBSD 15.2 (OpenZFS 2.4.4);
its output is `tests/corpus/zfs/z3/` (snapshots and `.zfs`, streams, volumes, encryption).

**Step 2, encryption (2026-12-17), done on x86_64 and aarch64 (debug kld case).**
Decision 5.5: option (a). FreeBSD's `zio_crypt.c` and `hkdf.c` (`module/os/freebsd/zfs`) are imported
unchanged (`tools/openzfs/import.sh`; the portable `hkdf.c` asked the illumos framework and is out of
the list). Under them: `modules/zfs/c/crypto_os.c` (FreeBSD's `freebsd_crypto.h` contract over plain
pointers) and `modules/zfs/src/os/crypto.rs` (AES-GCM, AES-CCM, HMAC-SHA-512 from `lib/data/crypto`).
AES-CCM (`lib/data/crypto/src/ccm.rs`, 12-byte nonce, 16-byte tag) is checked against OpenSSL's
answers. Deviation from K5: a call's scattered buffers are gathered into one, worked on and written
back, not streamed; speed is Z5's. The stubs and the refusals of encrypted datasets and raw streams
are gone. The kld case reads FreeBSD's gcm and ccm datasets (right key, wrong key, no key), makes
raw-key and passphrase datasets, runs fsx on each, unloads and loads keys, rekeys, scrubs and sends
raw. FreeBSD 15.2 read the pool AbyssBSD made (150 files per dataset, file sums equal, scrub clean:
`tests/zfs/exchange.sh enc`). Left of step 2: release builds, pjdfstest on an encrypted dataset.


**Steps 3 and 4, K1 and `.zfs` (2026-12-17), done on x86_64 and aarch64 (debug kld case).**
`Node::automount`, `FileSystem::cross` and `FileSystem::before_unmount` (`sys/vfs`; a host test with
a file system of two directories shows a lookup mount once and again after an unmount). K2 is not
needed: `.zfs`'s times are the root's creation time and `dmu_objset_snap_cmtime`, read by the layer.
`modules/zfs/src/zpl/ctldir.rs` makes `.zfs` (stat inode 1), `.zfs/snapshot` (2) and a directory per
snapshot (its object number); their vnode inodes are above 2^62, because objects 1 and 2 are files in
some datasets (the first try met object 2 and hung an unmount; FreeBSD keys its vnodes by parent too).
A lookup that crosses a snapshot's directory mounts `dataset@snapshot` read only (`ro,nosuid,noatime,
nfsv4acls`, a device number of its own, `z_parent` the dataset); `zfsctl_snapshot_unmount` (destroy,
rename, receive) and `before_unmount` (the dataset's own unmount) take the snapshots down. `snapdir`
hides the name only. Differences from FreeBSD: the entries `readdir` lists carry the vnode inodes,
not the stat numbers; `.zfs` has no access list (FreeBSD's `ls` shows `+`).

**Step 5, clones and streams (2026-12-17), done on x86_64 and aarch64.** FreeBSD's streams
(`tests/corpus/zfs/z3/streams`, packed by xtask on a disk of 12 MiB) are received here: full,
incremental (needs its base), compressed, replication, raw (key loaded after) and a cut one (refused,
nothing left; with `-s` a resume token); a stream of ours cut and resumed with `send -t`; a clone
promoted. File sums are those of FreeBSD's own receive. Left of "both directions": streams sent by
AbyssBSD received on FreeBSD (`tests/zfs/exchange.sh`).

**Step 6, jails (2026-12-17), done on x86_64 and aarch64.** `Jail::zone_datasets/zone_attach/
zone_detach` (the prison keeps the list, as FreeBSD's OSD does), `zone_dataset_*` and the
`zfs jail`/`unjail` requests (`os_layer.c`), `allow.mount.zfs`. A jail sees what is attached, what is
below it, and the parents read only; creates, snapshots and mounts below, not beside or above. The
same commands on FreeBSD 15.2 gave the same answers (`create` in the parent: permission denied).
Left: `mount(2)` of ZFS by a delegated user who is not root (`vfs.usermount`), and the
`zfs.mount_snapshot` jail parameter.

**Step 7, volumes (2026-12-17), done on x86_64 and aarch64 (debug `kld`).** `modules/zfs/c/zvol_os.c`
(FreeBSD's `zvol_os.c` without GEOM and `cdev`) and `src/os/zvol.rs` make each volume a disk of
`sys/storage` named `zvol/POOL/NAME`: `volmode=geom` is tasted for partition tables, `dev` is not,
`none` has no node. Reads, writes, `BIO_DELETE` and `BIO_FLUSH` go through the volume taskqs to the
DMU. The volume's objset is owned while its disk is held: `DiskQueues::holds_changed` (new) is called
on the first hold, which may be refused, and on the last release; a worker settles the close, and a
request that arrives with no hold opens the volume for itself (a taste read, `gpart`). Resize
(`volsize`), rename, `snapdev` snapshot nodes, clones, destroy of an open volume refused ("dataset is
busy"), and `kldunload` refused while a volume has a provider. `sys/storage` got `publish_provider`
(no devstat entry), a real `DIOCGSTRIPESIZE`, a table commit that lets the disk go (an edited table
counts as a hold), and a `retaste` that reads through a hold of its own. Tested: the numbers of
FreeBSD's `diskinfo` and `geom` for the same commands (`abz3vol-volumes.txt`), FreeBSD's volumes
read by ours (`abz3vol`: UFS mounted, its file's sum, `snapdev`), ours written and read back,
`newfs`, `fsck_ffs`, `gpart`, rename, clone, `zpool create` on a volume refused (size).
Differences: `gpart` works on a `volmode=dev` volume here (FreeBSD refuses it).

**Exchanges (2026-12-17).** `tests/zfs/exchange.sh vol`: FreeBSD 15.2 imports the pool of volumes of
ours, reads the sums, runs `fsck_ffs` and mounts the snapshot's UFS, writes one of its own and
scrubs. `exchange.sh streams`: five streams of ours (full, incremental, compressed, replication,
raw) receive on 15.2 with the sums of 15.2's own streams. `zfs send -R` needed the cleanup descriptor
(`zfs_file_private`, via `CharDevice::identity`), which closed Z2's note on `EBADF`.

**Step 8, the exit (2026-12-17/18).**
- *Exit 1, 2, 7:* the `kld` case (snapshots and `.zfs`, streams, jails, volumes, encryption, the Z2 matrix) passes on x86_64 and aarch64, debug and release; `kldunload` is refused while a volume has a provider (checked in the volume test) or a snapshot is mounted, and the loops of loads of Z2 leave nothing behind.
- *Exit 3, 4, 5:* `tests/zfs/exchange.sh` has `enc` (Z3 step 2), `vol` and `streams`: FreeBSD 15.2 reads our volumes (sums, `fsck_ffs`, the UFS in a snapshot, a file system of its own on a volume of ours), and receives five of our streams (full, incremental, compressed, replication, raw with the key) with the sums its own streams give; ours receives FreeBSD's streams and mounts its volumes (the corpus `abz3vol`, `abz3enc`, `streams`). `zfs send -R` needed `zfs_file_private` (the cleanup descriptor), done.
- *Exit 8:* stack high-water marks on the paths the case runs: at most 11.5 KiB of the 16 KiB stack (`ioctl 0x2` on aarch64), inside the 12 KiB limit. The `unsafe` review of the module's new and changed code (zvol, ctldir, crypto, the identity of an open, the changed kernel exports) is in docs/UNSAFE-REVIEW.md: the reading found one race in volume removal (the provider freed before the tasks that use it ended) and one in `Namespace::mount` against an unmount of its parent, both fixed, and two empty-vector cases in the cipher. Release builds of both kernels pass the link check (`export::keep`; stand-ins for `Arc<Live>`, `Arc<Entry>`, `Arc<dyn Jail>` and `FsRef`'s drop).
- *Exit 2:* `cargo xtask --remote pjdfstest` on both architectures: 230 scripts and 11,417 tests on a ZFS dataset (as on tmpfs, UFS and UFS with NFSv4 lists), FreeBSD 15.2's baseline line for line. `fsx` runs in every `kld` case, as in Z2.
- *Exit 6, and 3 to 5 again:* the differential scenario `tests/diff/scenarios/zfs3.sh` (snapshots and `.zfs`, clone and promote, full, incremental and replication streams by the files' sums, `zfs allow` with a delegated user, a dataset in a jail, a volume as a disk with `newfs` and a snapshot node, an encrypted dataset with wrong, unloaded and loaded keys and a raw receive) was recorded on stock FreeBSD 15.2 (x86_64, aarch64) and matches line for line on AbyssBSD (`x86_64-shell` and `aarch64-shell`, `--quick`, `ABYSS_DIFF=zfs3`). `exchange.sh enc` was run again: 15.2 loads the keys, reads the 150 small files and the random file of each of our three encrypted datasets, and scrubs clean.
- *Link map* (release `zfs.ko`, `llvm-objdump`, both architectures): callers exist of the stubbed names `seq_printf` (the statistics `show` functions, never installed), `abd_free_linear_page` and `abd_alloc_from_pages` (page-backed buffers, which nothing makes), `zfs_uio_get_dio_pages_alloc` (direct I/O, refused), and `zfs_acl_xform` (version 0 access lists, refused in `os_layer.c`); on aarch64 also `zfs_sha256_block_armv8`/`neon` (selected only where `zfs_sha256_available()` is 0). Z2's classing stands; `zfsctl_*` and `zvol_os_*` are now real code, and the encryption stubs are gone.
- *Both architectures, the rest of §1:* `exchange.sh` `vol`, `streams` and `enc` were run on the aarch64 images too (the server reads them: same byte order): the volume's pattern sum, `fsck_ffs` and the snapshot's UFS agree, the five streams receive with the expected sums, 15.2 loads the keys of our encrypted datasets, and every scrub is clean. The `kld` case now also forces the unmount of a mounted snapshot with a file open on it (`umount -f`; the node is gone, and the next lookup mounts it again) and tries the calls `pjdfstest` makes on a read-only file system (`chmod`, `chown`, `truncate`, `rename`, `symlink`, `link`, `mkfifo`, `rmdir`, `utimes`, `chflags`) on a snapshot, each ending `EROFS`.
- *Speed, recorded (Z2 §12 step 11's function again; Z5's to improve):* AbyssBSD, x86_64 under KVM on a virtio disk: sequential write and `fsync` 464 ms, cached read 20 ms, 2,000 creates 9,131 ms, their reads 36 ms, removal 8,766 ms. aarch64, emulated: 1.9 s, 91 ms, 32.6 s, 240 ms, 31.2 s. FreeBSD 15.2 on the build server over memory, three runs: 18 to 76 ms, 2 to 9 ms, 30 to 34 ms, 9 to 13 ms, 14 to 22 ms. As in Z2 the first is not comparable (a disk against memory). Creates and removal are about 300 times FreeBSD's here; Z2 recorded FreeBSD at 270 to 410 ms for them (about 30 times), and this run's FreeBSD numbers are lower (30 ms) for a reason not looked into, so the ratio is not read as a change in ours, whose times are the same as Z2's. Unchanged in kind, Z5's first lead.
- *Where the other §1 items are shown (both architectures, in `kld`, unchanged by this stretch and passing in its last runs):* item 3, FreeBSD's streams received by us (the `abzs` disk: compressed, full, incremental, `-R` into `-d`, raw encrypted and mounted after loading the key, a cut stream refused, resumed with `receive -s` and finished, `receive -A`) with the files' sums those of FreeBSD's own, and ours received by FreeBSD (`exchange.sh streams`, both architectures). Item 4, FreeBSD's volume pool `abz3vol` read, written, `newfs`ed and `fsck_ffs -n` clean by us, UFS mounted on it and on its snapshot node, and ours read by FreeBSD (`exchange.sh vol`, both architectures). Item 5, FreeBSD's `abz3enc` (wrong key refused, `load-key`, mount of `gcm` and `ccm`, `unload-key`), `change-key`, and `send -w | receive` mounted, and ours loaded by FreeBSD (`exchange.sh enc`, both architectures). Item 7, `zfs.ko` unload refused (`EBUSY`) while a dataset (and with it its snapshots) is mounted and while a volume has a node, and the loop of loads leaving nothing. Unload with a snapshot mounted is checked on its own too (`kld`, in the snapshot case: `kldunload` ends `EBUSY` with `abz2pop@s1` mounted), on both architectures. Item 8, the `unsafe` review of the Z3 changes (three read-only review agents over `zvol.rs`, `ctldir.rs`, `crypto.rs` and the mount change; two races and two empty-vector cases found and fixed, the notes left open are listed in `UNSAFE-REVIEW.md`) is recorded in `docs/unsafe-review.tsv` (commits 476f0eb7 and 906019da; `cargo xtask check` reports no stale entry).
- *Kyua:* `cargo xtask --remote kyua --only cddl,sys/cddl` on AbyssBSD: 104 broken (the same 104 `sys/cddl/zfs` cases that are all `broken` on stock 15.2), 7 passed and 1 skipped as on FreeBSD, 0 unlisted failures. FreeBSD's ZFS test suite is therefore not usable as a comparison, as in Z2; the scenarios above and the `kld` case are the cover.
- *Closed after the exit (2026-12-18, branch `zfs-z3f`):* a delegated user's `mount(2)`/`unmount(2)` of ZFS (`vfs.usermount`, `MNT_USER`, `zfs allow` mount permission; `kld` checks on both arches), the `zfs.mount_snapshot` jail parameter, a stale name after a snapshot rename, and the wiping of cipher key schedules and HMAC state in C's space (stack copies of the HMAC state are still not wiped; Z5). *Not defects, same as OpenZFS and FreeBSD:* CCM refuses a payload above 2^24 - 1 bytes with a 12-byte nonce (`ccm.c`, `maxValue = (1ULL << (q * 8)) - 1`, so a 16 MiB record cannot be CCM-encrypted anywhere), and `volthreading` is stored by the portable code (`zv_threading`) but only Linux's `zvol_os.c` reads it; FreeBSD's does not, and neither does ours.
- *Left, none of them gates:* `pjdfstest` on a snapshot, wiping of keys with volatile stores (the compiler may drop the stores before the free), a lookup that hits a stale name after a snapshot rename, an inode check in `ctldir`, and the speed numbers (Z5). ``pjdfstest` itself needs a writable file system, so a snapshot's read-only answers are the `kld` checks above and `zfs3`.
