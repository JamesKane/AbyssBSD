# ZFS Z5: speed

Started 2026-12-18 on branch `zfs-z3f` (after Z3's follow-ups). Z2 and Z3 recorded creates and removals
at about 30 to 300 times FreeBSD's and called it Z5's first lead. This file keeps what the first
investigation found, and the plan that follows from it.

## 1. The first lead was the test, not the create path

Measured on `x86_64-kld` (release, QEMU, virtio disk) with the kernel profiler, the pool's counters
and temporary probes (all removed again):

- During the 2,000 creates the pool issued 3,370 cache flushes, about 1,700 transaction group
  syncs, 72,000 writes and 9 reads. The CPUs were about 80 % idle. No intent log record was written,
  no dirty-data throttle fired, memory was not short. The intent log, the throttle and the ARC are
  ruled out.
- Every sync was asked for by `dmu_tx_wait` (`txg_wait_synced_flags`), because the first
  `dmu_tx_assign` of each create failed with `ERESTART` in `dsl_dir_tempreserve_impl` (the counter
  `dmu_tx_quota` rose by 1,704).
- That check failed because `used + in-flight >= quota + quota/32` on every create: the speed test's
  pool `abz2pop` is 112 MiB, so OpenZFS's reserved ("slop") space is 56 MiB and the usable quota
  is 56.8 MB; the test's 32 MiB file plus the pool's own data was 40 MB used; and a create's in-flight
  estimate is 16 to 18 MB in each open transaction group (`dsl_dir_space_towrite`; no leaked
  reservation: the reserved part was 0). 40 + 18 is over 57, so each create waited for a whole sync
  (about 3.5 ms on this disk).
- With the 32 MiB file deleted before the create phase (nothing else changed): **2,000 creates in 126 ms,
  removal in 34 ms**, against about 7,000 ms each before. The same OpenZFS code runs on FreeBSD, so a
  pool in this state slows FreeBSD the same way; the recorded FreeBSD runs used a fresh 128 MiB pool
  with different numbers (quota about 64 MB). **The "300 times" of Z3 §11 was a difference of pool
  state, not of the create path.** **Shown on FreeBSD 15.2 itself (2026-12-18, the build server, the same `abz2pop` image on a
vnode-backed `md` device, `speed-main` three times):** 2,000 creates took 85.7 s, 254 s and 346 s,
and removal 173 s, 218 s and 264 s: the same function, on the same pool state, is slower there than
here (the `md` sits on that server's own file system, so the absolute numbers are not comparable; the
point is that stock FreeBSD does not do it in 30 ms on this pool). So the recorded gap was never a
property of our create path.

## 2. What Z5 measures, therefore

1. The same pool on both sides: a fresh pool on a disk large enough that the slop space does not decide
   (1 GiB or more, never 128 MiB), made by `zpool create` with defaults, on a virtio disk in bhyve for
   FreeBSD and in QEMU/KVM for ours; no run on a populated pool of the corpus.
2. A `zfs` suite in the existing perf harness (`cargo xtask --remote perf`, PERFORMANCE.md §6), so
   the gate is the component's geometric mean against stock FreeBSD 15.2 on the same machine, as every
   other component (ADR-0011, ADR-0014); single numbers are diagnostics.
3. Only then profile the gaps that remain, by the largest first, auditing the path against
   FreeBSD's design before any tuning.

## 2a. The suite and its first result (2026-12-18)

`cargo xtask --remote perf --suite zfs` (`ubench zfs`, tests/perf/ubench/ubench.c): a fresh pool made
by `zpool create` with its defaults on the 4 GiB scratch disk (`nda0`), mounted at `/bench`, then
p5's file-system measurements as `fs.zfs.*` (no cold read: unmounting does not empty ZFS's cache). On
AbyssBSD the module is `zfs.ko` from the memory disk (`UBENCH_ZFS_KO`), on FreeBSD its own. bhyve on
the build server, stock 15.2-RELEASE, **one run per side** (so no confidence yet):

`fs.zfs` geometric mean **1.835** (gate 1.02), 15 benchmarks: `fsync` 154.5 (3.23 ms against 21 us),
`rand_read` 3.09, `seq_read.warm` 2.36, `readdir` 1.87, `create` 1.54, `open_close` 1.50,
`extract` 1.45, `seq_write` 1.39, `unlink` 1.30, `rename` 1.09, `stat.hit` 1.03, `find` 1.01,
`rand_write` 1.00, `stat.miss` 0.90, `fsx` 0.70. `fsync` alone is a factor of 1.4 of the mean: the
largest gap goes first (audit its path against FreeBSD's design, then the cached reads).

**Fix 1 (2026-12-18): fsync.** bhyve's NVMe controller reports no volatile write cache. FreeBSD's `nda`
then leaves `DISKFLAG_CANFLUSHCACHE` off and GEOM answers every `BIO_FLUSH` with `EOPNOTSUPP` without a
device command; ours sent the flush, which bhyve serves with a host `fsync` (~3 ms). `DiskInfo` has
`can_flush` now; the NVMe driver sets it from the controller's VWC bit; a refused flush is not an error
to the buffer cache (`ffs_use_bio_flush`). Rerun (1 run): `fsync` 154.5 -> 1.33, geometric mean
1.835 -> **1.401**. Next by size: `rand_read` 3.05, `seq_read.warm` 2.36, `readdir` 1.90, `create` 1.60.

**Fix 2 (2026-12-18): large blocks kept for reuse.** The kernel heap serves every block over 4 KiB with
pages mapped fresh and unmapped on free (with a TLB shootdown to every CPU); OpenZFS allocates and
frees a 128 KiB buffer for each record it decompresses or compresses, and a random 4 KiB read of a
compressed record that the dbuf cache no longer holds does exactly that. The profile of the read
benchmarks had `map_fresh`, `unmap_and_free` and `cross_call` in the lead. The porting layer's
allocator (`modules/zfs/spl/src/mem.rs`) now keeps freed blocks of 4 KiB to 256 KiB (by size and
alignment, at most 8 MiB of a kind and 64 MiB in all) and hands them out again; the page daemon's
hook, `kmem_cache_reap_now` and the module's stop give them back (FreeBSD's UMA caches and
`uma_reclaim`). Rerun (1 run): `rand_read` 3.05 -> 1.24, `seq_read.warm` 2.36 -> 1.31, `seq_write`
1.39 -> 1.02, `rand_write` 1.51 -> 1.20, geometric mean 1.401 -> **1.216**. Next by size: `readdir` 1.90,
`create` 1.8, `open_close` 1.47, `extract` 1.42, `fsync` 1.40, `unlink` 1.31, `seq_read.warm` 1.31.
Still open from the audit: the default ARC maximum is half of memory here and
`max(5/8, memory - 1 GiB)` in FreeBSD (`arc_default_max`), which it should follow.

**Fix 3 (2026-12-18): the uncontended unlock.** `RawMutex` and `RawSx` (what C code's `mutex_exit` and
`rw_exit` are) counted each unlock in and out (two atomic additions around it) so that a lock may be
freed as soon as it is released. The profile of `readdir` had `RawSx::unlock` at 21% and `read` at 9%.
An uncontended release is one atomic exchange after which nothing of the lock is touched, so it is not
counted now; a release that has sleepers to wake is counted from before it lets go (the mutex's
contested unlock, the writer's slow release, and the reader's with a sleeper in sight), and a sleeper
that registers between the look and the subtraction of a reader's release cannot run before that
release wakes it, which is counted. Rerun (1 run): geometric mean 1.216 -> **1.126**: `create` 1.8 ->
1.39, `readdir` 1.90 -> 1.72, `unlink` 1.31 -> 1.19, `extract` 1.42 -> 1.23, `rename` 1.17 -> 1.00.
Next by size: `readdir` 1.72, `open_close` 1.40, `create` 1.39, `fsync` 1.31, `seq_read.warm` 1.24,
`extract` 1.23, `unlink` 1.19.

**Fix 4 (2026-12-18): modules copy with the kernel's `memcpy`.** `abyss.prof` now lists the addresses no
kernel symbol holds (a module's; `kld: NAME at BASE` gives its load address when the profiler is on),
which a script resolves against the `.ko` with `nm`. Of `readdir`'s samples the largest single
function was the module's own `memcpy`, 20% of all: the toolchain's, which does every copy as three
`rep movs` string instructions (arch/x86_64/mem/src/lib.rs says why the kernel has its own). A module
linked the toolchain's; the arch mem crates are now among the stateless crates each module links
(`PURE`), so zfs.ko (and every module) has the kernel's `memcpy`, `memmove`, `memset` and `memcmp`.
Rerun (1 run): geometric mean 1.126 -> **1.049**; `readdir` 1.72 -> 1.13, `create` 1.39 -> 1.24, `find`
1.01 -> 0.88, `open_close` 1.40 -> 1.26, `stat.hit` 0.98 -> 0.87. Next: `open_close` 1.26, `seq_read.warm`
1.26, `create` 1.24, `seq_write` 1.18, `extract` 1.18, `rand_write` 1.14, `rand_read` 1.13, `readdir` 1.13.

**Fix 5 (2026-12-18): a vnode's last use asks `unlinked`, not for every attribute.** `Vnode::inactive`
read all of a file's attributes (three system-attribute lookups for a ZFS file) to learn whether its
link count was zero; `Node::unlinked` says it, and a znode answers from its own `z_links`
(FreeBSD's `zfs_inactive` reads `z_unlinked`). `open_close` 1.26 -> 1.17.

**State after fix 5 (3 runs, the build server's bhyve, stock 15.2-RELEASE): `fs.zfs` geometric mean
1.039** (gate 1.02; first measure 1.835). By ratio: `fsync` 1.29, `seq_read.warm` 1.24, `create` 1.23,
`open_close` 1.17, `extract` 1.15, `readdir` 1.14, `rand_read` 1.14, `rand_write` 1.13, `unlink` 1.11,
`seq_write` 1.07 (noisy); wins: `fsx` 0.59, `find` 0.89, `stat.hit` 0.89, `stat.miss` 0.90, `rename` 0.91.
Leads, by their profiles: (1) `fsync`: the completion of a disk request goes through one more thread
than FreeBSD's (the disk's queue thread, then the zio taskq); (2) `create`: `RawMutex::lock/unlock` are
20% of it and the heap's refill 6% (the C's `kmem_cache` keeps no objects); (3) `seq_read.warm`:
mutexes 7.5% and `UserIo::copy_out` 4% around a copy of 46%. The default ARC maximum still differs
from FreeBSD's (`arc_default_max`).

**Fix 6 (2026-12-18): `ZNode::perm` reads the znode's own fields.** The access check at every path
component asked `Node::perm`, whose default reads the whole attribute set (three system-attribute
lookups); a znode now answers from `z_mode`, `z_uid`, `z_gid`, `z_pflags` as FreeBSD's access check
does. `open_close` 1.18 -> 1.06; `fs.zfs` 1.035 (3 runs). Same VM, same VFS: UFS `open_close` 0.98 and
`readdir` 0.67, so what is left is in the module (`readdir` 1.13 not yet traced).

**Fix 7 (2026-12-18): `arc_default_max` as FreeBSD's.** The larger of 5/8 of memory and all but 1 GiB
(it was half). `seq_read.warm` 1.26 -> 1.23.

**Fix 8 (2026-12-18): large buffers from the direct map.** A power-of-two buffer from 16 KiB (OpenZFS's
zio buffers, the 128 KiB records) is taken as contiguous pages of the direct map when the heap has a
block now (`Heap::allocate_contiguous`: no wait, no reclaim), else the mapped path as before; the
free is the same. The mapped path costs a 4 KiB translation per page, to map, to unmap and to touch.
`rand_write` 1.14 -> 0.90. (Tried first by aligning such buffers past a page, which forces contiguous
pages and waits for them: the kld case hung on a fragmented heap; reverted.)

**State after fix 8: `fs.zfs` geometric mean 1.017 (6 runs; 1.008 and 1.013 in two 3-run runs), gate
1.02: met, with little margin.** Left, by ratio: `fsync` 1.27, `create` 1.24, `seq_write` noisy,
`seq_read.warm` 1.20, `extract` 1.11, `readdir`/`rand_read` 1.13, `unlink` 1.10, `open_close` 1.06.
Tried and dropped: waking a taskq worker after unlocking its queue (no change).

## 3. Open

- A scheduler panic, twice in about 45 release runs of `x86_64-kld` (never in 400 pool
  import/export cycles, not more often with the host CPUs loaded): `thread vdev_validate` / `vdev_open
  already on a list (state Dead, on_cpu false, this list holds 1)`, from `sched::finish_switch` on a
  secondary CPU's idle thread, right after a `zpool export`. The second run's message says the thread was
  pushed at `sys/sched/src/lib.rs:1671` (the zombie list) before and now again at the same line: a dead
  thread went through `finish_switch` twice, with nothing reaping it in between. Ruled out by reading:
  `make_runnable` (refuses a dead thread), `wake_all`/mutex `unlock_slow` (their local lists hold sleeping
  threads only), the list code (`unlink` clears the link), the taskq and `spl_thread_exit` paths (one exit).
  The panic now prints the last push site and four counters (`Thread::dbg`: switches away while dead and
  their CPU, queues for reaping and their CPU), so the next occurrence says whether `switch_away` ran
  twice for the thread (it would then have been current on two CPUs) or `finish_switch` ran twice for one
  switch. Logs: `~/.cache/abyss-z3f/sched-panic-1.log`, `loop-8.log`.
- Z3's leftovers that belong to speed: the stack copies of HMAC state, key schedules, `kmem_cache`
  object retention, scatter lists (ZFS-NATIVE.md §4).
