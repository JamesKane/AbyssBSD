# OpenZFS: the Solaris contracts, and where they land natively

Status: **proposed design**, 2026-12-17. No code changes. It builds on [ZFS.md](ZFS.md) §4–§5 and
[ZFS-Z2.md](ZFS-Z2.md) §4 and does not restate them. Paths are on branch `zfs-z2`.

## 0. Scope

This document stays inside [ADR-0038](adr/0038-openzfs.md): decision 1 (upstream OpenZFS, not a
rewrite) and decision 3 (upstream `.c` files are not changed). So every remap below happens in
exactly two places: **our headers** (`contrib/openzfs-abyss/include/os/abyss`: types, macros, inline
functions) and **the Rust that the headers' names resolve to** (`modules/zfs/spl`, `modules/zfs/src`).
The portable C keeps calling Solaris-shaped names; what changes is how little of Solaris stands
behind them.

If the aim is a Rust reimplementation of the pool, object store or cache, that reverses decision 1,
raises a licence question (OpenZFS is under the Common Development and Distribution License; a
translation is a derivative) and is a different document. §6 describes the one place where
Rust-native types can sit on top of the C without that: a typed face for our own Rust callers.
Nothing here asks the owner to reverse a decision; §8 lists what does need one.

Provenance: contracts below are described in our own words from reading OpenZFS's callers and its
user-space headers, citing `file:function`. Neither `module/os/linux` nor the GPL-only FreeBSD
headers were opened (ADR-0038 decision 3).

## 1. Where the Solaris sits

OpenZFS 2.4.2 as FreeBSD 15.1 imports it, by what the code is for (lines, `module/zfs` unless noted):

| Layer | Files | Lines | What it is | Solaris surface |
|---|---|---|---|---|
| Pool and devices | `spa*`, `vdev*`, `metaslab`, `space_map`, `zio*` | ~83,000 | Pool config, allocation, the I/O pipeline, redundancy, labels | Heavy: locks, condition variables, task queues, `kstat`, `zthr` |
| Object store | `dmu*`, `dnode*`, `dbuf*`, `arc` | ~40,000 | Transactions, objects, buffers, the cache | Heavy: `kmem_cache`, `refcount`, `abd`, `aggsum` |
| Datasets | `dsl_*`, `zap*`, `sa`, `bpobj`, `ddt*`, `brt` | ~40,000 | Snapshots, clones, properties, directories | Mostly locks and `nvlist` |
| Intent log, ioctl, scripts | `zil`, `zfs_ioctl`, `zcp*`, `zfs_fm`, `zfs_fuid`, `zfs_replay` | ~21,000 | Crash replay, the `/dev/zfs` surface, channel programs | `cred_t`, `nvlist`, the user/kernel copy; `zfs_replay` and `zfs_fuid` name vnodes |
| Libraries | `nvpair`, `avl`, `zcommon`, `icp`, `lua`, `zstd`, `unicode` | not counted | Self-contained code | Almost none: they are the Solaris libraries |
| FreeBSD's layer | `module/os/freebsd` (not compiled) | ~33,000 | vnode operations, `spl`, GEOM, sysctl | **Replaced by Rust**, ~7,800 lines at Z1, ~20,000 with Z2's `zpl/` |

(The `module/zfs` rows are the sums of the named files' `.c` lines; `module/zfs`, `zcommon`, `nvpair`, `avl` and the other libraries with headers come to 279,000.)

So the dependency has **three classes of Solaris**, and only the first is "cruft":

- **Class A, primitives the C calls and we implement**: locks, condition variables, memory, task
  queues, threads, statistics, time, credentials, parameters, assertions, atomics, the user-copy.
  About 40 distinct families, ~400 names. §3.
- **Class B, Solaris code that is the C's own and stays**: `rrwlock`, `zrlock`, `zthr`, `bqueue`,
  `multilist`, `btree`, `range_tree`, `avl`, `list`, `nvpair`, `refcount`, `aggsum`. They sit
  above class A, and are compiled from upstream. §5.
- **Class C, the operating-system layer**: already Rust (ADR-0038 decision 5). §6 is about its
  edge with the C.

## 2. Rules for every remap

1. **Storage is the C's.** `kmutex_t`, `krwlock_t`, `kcondvar_t` and `rmslock` sit by value in C
   structures (`znode_t`, `zfsvfs_t`, `dnode_t`, `arc_buf_hdr_t`, `spa_t` and so on), so each is
   opaque `uint64_t` words with the kernel's raw lock inside: 64, 96 and 48 bytes, asserted at build
   (`lock.rs:25`–`27`). A native primitive must therefore be **constructible in place, never moved,
   explicitly destroyed**, and its size is part of the layout table (ZFS.md §3). A native
   `Mutex<T>` that owns its data cannot stand behind these names; the raw forms
   (`sched::lock::RawMutex`, `RawSx`, `RawCv`) are the right target and already used.
2. **Sleepability is a contract, not a type.** Every C lock call is made by a thread that may sleep
   (`lock.rs:30`). Completion paths that cannot sleep are handled in the vdev (ZFS.md §5.4), not by
   weakening the primitive. A primitive that may wait takes `&Sleepable` on the Rust side; the
   C-facing shim asserts it.
3. **Failure is part of the name.** `KM_SLEEP` never returns null; `KM_NOSLEEP` may; `taskq_dispatch`
   returns 0 or a task id; `cv_timedwait` returns -1 on timeout. The shim keeps the exact answers
   (ZFS.md §5.2) and the Rust implementation underneath may use `Result`.
4. **Errors cross as numbers.** Each remap that has a Rust `Errno` converts at the export, once.
5. **The witness does not see ZFS's locks.** ZFS holds more than the 16 locks a thread's list
   holds, in orders no levels describe, so they are `new_untracked` classes
   (`lock.rs:19`–`21`). Sleeping where it is forbidden is still caught. Keep that; do not let
   "native" mean "witnessed" for these.
6. **Debug-only checks stay debug-only** and match ZFS's own (the read-held table of `lock.rs:100`).
7. **One table.** Every name the C leaves undefined is classed implement, refuse or nothing to do
   (ZFS.md §5.7, `spl/src/stubs.rs`). A remap changes a row's native target, not the table's shape.

## 3. The families

Counts are uses in `module/zfs`, `zcommon`, `nvpair` and `avl` `.c` files by a regular expression on
the call names: **a ranking of weight, not the inventory** (macros and assertions inflate some).
The inventory is the build's undefined-name list and the table of §5.7. "Today" is `file` on
`zfs-z2`.

| Family | Uses (files) | How OpenZFS relies on it | Today | Native target | Gap | Stage |
|---|---|---|---|---|---|---|
| **Mutex** `mutex_*` | 2,122 (75) | By value in structures; non-recursive; owner query for assertions (`MUTEX_HELD`); held across `cv_wait`; never held across a user fault | Out-of-line C calls to `lock.rs` over `sched::lock::RawMutex` | `sched::lock::RawMutex` | An out-of-line call per lock. Fast path (compare-and-swap) could be inline in the header over the same layout; needs the layout of `RawMutex` frozen as an interface | Z5, if the performance suite shows it |
| **Reader–writer** `rw_*`, `rms_*` | 325 (24) | Sleepable; `RW_READER` held while sleeping on I/O; `rw_tryupgrade` and `rw_downgrade`; owner query | `lock.rs:168`–`300` over `RawSx` | `RawSx` | `rw_tryupgrade` always fails (callers allow it). Real upgrade would need a kernel change; no measurement asks for it. Writer-waits-bars-readers behavior is tested at step 3 | Done |
| **Condition variable** `cv_*` | 289 (35) | Always with the mutex of the same structure; timed waits in ticks (absolute) or nanoseconds; `_sig` forms return 0 on a signal; `_io` and `_idle` forms only change accounting | `lock.rs:303`–`400` over `RawCv` | `RawCv` | None known. The accounting forms ignore load-average classes | Done |
| **Memory** `kmem_*`, `vmem_*` | 951 (97) | `KM_SLEEP` never fails and may wait forever; `kmem_free` is given the size; large buffers need not be contiguous | `mem.rs`: heap with waiting variant (`abyss_alloc_wait`); free trusts the size | `alloc` heap plus `sys/vm` slab and `vmem` | `KM_SLEEP` wait gives up after three page-daemon passes in the stock heap; fixed with the non-giving-up variant (ZFS.md §4). Above 64 KiB each block is mapped and unmapped anew: a Z5 cost | Z5 |
| **Object cache** `kmem_cache_*` | 178 (16) | Constructor and destructor on each object; reclaim callback under pressure; counts for the cache's size | `mem.rs:272`: keeps **no objects**; constructs on take, destroys on give back | `sys/vm::slab` | No object retention, so constructors run each time. Safe, slower for the cache-heavy objects (`dbuf`, `arc_buf_hdr`, `zio`, `dnode`). Reclaim callbacks are dropped. Either keep objects in a per-processor magazine over `slab`, or accept (Z5 will say) | Z5 |
| **Task queue** `taskq_*` | 166 (17) | First in, first out within priority; `TQ_FRONT`; `taskq_dispatch_ent` with caller-owned storage (no allocation, may be called where waiting is not allowed); delayed; `taskq_cancel_id`; `taskq_wait`; `taskq_member` | `taskq.rs`, `queue.rs`: own threads, intrusive list | `sched` threads plus a `sys/sched` work queue | Kernel work queues allocate per item and have no ordering or cancel; this is a second implementation of the same idea. Target: one `WorkQueue` in `sys/sched` with intrusive items, fixed thread count and cancellation, used by ZFS first and then by what else wants it | Optional, after Z5 |
| **Threads and thread-specific data** `thread_create`, `tsd_*` | 60 (15) | Threads end themselves; TSD survives across system calls (a command's pool name is consumed by the next call's history record); destructors at thread exit | `thread.rs`: `sched` thread plus a map | `sched::Thread`, `osd`-style hooks | Exit hook counts as a reference to the module's code (ZFS.md §4); done | Done |
| **Periodic thread** `zthr_*` | 281 (10) | ZFS's own (class B) over mutex, cv and `thread_create` | C, upstream | n/a | None | n/a |
| **Statistics** `kstat_*`, `wmsum_*`, `aggsum_*` | 954 (21) | Named statistics filled by the C and read as numbers; raw ones are message rings and lists of records; `wmsum` and `aggsum` are scalable counters | `kstat.rs`: sysctl nodes `kstat.zfs.*`; raw not shown. `aggsum` and `wmsum` are upstream C over atomics | `sysctl` tree, per-processor counters in `sync` | Raw kstat (history, dbgmsg, per-txg lists) unshown: `procfs.rs` appends but nothing displays them. A native "list of records" sysctl type would serve this and `dmesg`-style rings elsewhere | Z3 |
| **Time** | 211 (38) | `gethrtime` is monotonic nanoseconds; `ddi_get_lbolt` a tick count (here 1 ms: `zfs_hz` is 1000); `gethrestime` wall clock; delays | `time.rs` over `sched::WaitQueue` and `clock` | `sys/clock` | None known | Done |
| **Credentials and privilege** `cred_t`, `secpolicy_*`, zones | 108 (13) | A `cred_t *` is held and released by count; `CRED()` is the caller's; each `secpolicy_*` asks one privilege | `cred.rs`: the kernel's credential; privileges mapped to `security::Priv` | `security::Cred`, `Priv`, jail | `CRED()` outside a call into ZFS is the superuser's (on ZFS's own threads). No dataset can be given to a jail yet (`cred.rs:9`); `zone_*` is jail attach/detach: Z3 | Z3 |
| **User copy and `uio`** | 83 (5) | `zfs_uiomove` may fault; read and write run with pages already held (`MNTK_NO_IOPF` form) | `uio.rs`, `os/user.rs` | `vfs` read/write buffers, `copyin` | The `io_fault` path is done; `uio` is a C-layout struct with one Rust consumer: it could become a Rust cursor type with a C view when the znode code is Rust | Done |
| **Parameters** `ZFS_MODULE_PARAM*` | 335 (56) | A record in a section, bound to a variable, read at load from the environment, writeable by sysctl; some with a setter | `os/params.rs` and `params/setters.rs`: 337 records become `vfs.zfs.*` | `sysctl` | `loader.conf` is not read until S8 | S8 |
| **Print and panic** `cmn_err`, `printf`, `dprintf`, `zfs_dbgmsg` | 314 (47) | Variadic C; panics do not return; debug messages go to a ring | `print.rs`, `fmt.rs`: Rust defines C variadics | `klog`, `logring` | Debug ring not shown (raw kstat, above) | Z3 |
| **Assertions** `ASSERT*`, `VERIFY*` | 6,297 (125) | Debug build only for `ASSERT`; `VERIFY` always; a failure never returns | `debug.h`: macros to `spl_assert` and `spl_panic` | `panic!` machinery | None. They are the largest count and cost nothing in a release | Done |
| **Trace** `DTRACE_PROBE*`, `TP_*` | in the hundreds | Probes with arguments | Expand to nothing (`sdt.h`) | A future probe point mechanism | Decided with DTrace (ADR-0038: not decided) | open |
| **Atomics and barriers** | 153 (26) | Sequentially consistent adds, compare-and-swap that returns the old value; the barrier names | `atomic.h`: inline over compiler builtins | `core::sync::atomic` | None. Orderings are all sequentially consistent; weaker ones are a measured optimization. Not a Rust remap: the C does it itself | Done |
| **Device and `ddi_*`** | in `vdev_*`, `zfs_ioctl` | `ddi_copyin`/`copyout`, `ddi_strtoul`, `ddi_get_lbolt`, host id | `os/user.rs`, `os/system.rs`, `misc.rs` | `sys/*` | None known | Done |
| **Disks** `vdev_disk`, `bio`, `buf` | the disk vdev | Exclusive claim; request completion on a thread that cannot sleep; split at transfer limit; flush | `os/disk.rs` over `sys/storage` | `sys/storage` | Copies through reserved buffers: scatter lists are Z5 (ZFS.md §5.4) | Z5 |
| **Scatter buffers** `abd_*` | 1,306 (39) | Linear or scattered; iteration with a copy function; "borrow" a linear view | `os/abd.rs`: page-sized allocations | `vm` pages | Same: lend page runs to `storage` without a copy | Z5 |
| **Files** `zfs_file_*` | few | `zpool.cache`, file vdevs: read, write at offset, sync, size | `os/file.rs` | `vfs` kernel file API | None known | Done |

The six biggest counts (mutex, assertions, nvlist, abd, transaction, kstat) split cleanly. Two are
remaps with real work left (statistics, scatter buffers), two are done and cost-free (mutex,
assertions), and two belong in §5 (nvlist) and §6 (transactions).

## 4. What the table says

**Almost all of the Solaris-primitive remap is done.** The remaining native work is not "replace
locks" but three bounded items, each with a measurement behind it and none an interface change:

1. **Keep objects in `kmem_cache`** (`mem.rs`): a per-processor magazine over `sys/vm::slab`, so
   constructors and destructors run once per object, as the cache types
   (`dbuf_cache`, `arc_buf_hdr_t`) assume. The pressure contract stays (ZFS.md §5.3): the reclaim
   callback, now dropped, is what lets the page daemon ask a cache to shrink without going through
   the adaptive replacement cache.
2. **Show raw statistics and the debug ring** (`kstat.rs`, `procfs.rs`): the C already fills them.
   This needs one generic kernel facility, a sysctl whose value is a sequence of records, which
   `dmesg`-like rings elsewhere want too.
3. **Lend page runs end to end** (`abd.rs`, `disk.rs`): a scatter list in `sys/storage`. This is
   ZFS.md §5.4's own Z5 item.

Two more are optional and should wait for the performance suite (ADR-0014): inline lock fast
paths, and one `WorkQueue` in `sys/sched` in place of the module's own task queues.

## 5. Class B: Solaris that stays as C

These are ZFS's or Solaris's code, built on class A, and **remapping them would change formats or
duplicate working code for no gain**. They keep running over the remapped class A.

| Code | Why it stays |
|---|---|
| `nvpair`, `nvlist` (3,437 uses) | It *is* the format of pool labels and of every `/dev/zfs` request (`zfs_cmd_t` carries packed `nvlist`s). A Rust `nvlist` would be a second implementation of an on-disk and ioctl format |
| `avl`, `list`, `btree`, `range_tree` | Intrusive containers: nodes live inside structures the C and the layout table own. Rust collections do not give an intrusive node |
| `rrwlock`, `zrlock`, `zthr`, `bqueue`, `multilist`, `aggsum`, `refcount` | ZFS's own concurrency helpers, with behavior (re-entry, tracking holders) its code depends on |
| XDR, Skein, zlib, Lua, string functions | Imported C (ADR-0038 decision 7) |

The one exception to leave an eye on is **`refcount`**: in debug builds it records who holds a
reference, which is the kind of check a typed owner would give. It stays, because its callers pass
the references' owners as tags.

## 6. The edge with the Rust layer

Class C is the interesting design question, because the layer is Rust but its calls into the portable
core are the C's names, with the C's lifetimes by convention. A typed face for our own callers, in
Rust, over those same C functions, changes no header and no upstream file.

What the `zpl` code calls most (from step 9's modules):

| C family | Convention the Rust now follows by hand | Typed face |
|---|---|---|
| `dmu_tx_create`, `dmu_tx_hold_*`, `dmu_tx_assign`, `dmu_tx_commit` / `dmu_tx_abort` (1,568 uses in the C; every mutation in `zpl/`) | Hold, then assign, then commit or abort; after a failed assign you must abort; no holds after assign; the tx is not shared | `Tx<Open>` → `Tx<Assigned>` typestate; `Drop` aborts an open one, `commit(self)` consumes. Holds exist only on `Tx<Open>` |
| `dmu_buf_hold*`, `dbuf` release | A hold must be released with the same tag | A guard that releases on drop, carrying the tag |
| `zfs_znode`'s `z_lock`, `ZFS_ENTER` / `ZFS_EXIT` | Enter before use, exit on every path; teardown rendezvous | A scope guard returned by `enter()`; failing to exit becomes a compile error |
| `sa_handle`, `sa_bulk_*` | Handle lifetime ends before the znode's; bulk arrays declared by field | A handle type borrowed from the znode |
| `zap_*` | Names, integer sizes and counts passed with conventions | Typed `lookup`, `add`, `update`, `remove` taking `&Tx<Assigned>` for mutations |
| `spa_config_*`, `rrw_*` | Enter with a tag, exit with the same | Guards |

Rules for it:

1. It is a **Rust-only layer in `modules/zfs`**, not a crate: its authority is the C's layouts and
   lock orders, which are the module's.
2. It adds **no new behavior**. A call through it makes the same C call in the same order as the
   hand-written one; the proof is the existing tests (pjdfstest, the intent-log replay cases), unchanged.
3. It lands **one family at a time, starting with the transaction**: it has the most call sites
   in `zpl/` and a rule (hold, assign, then commit or abort) that a type can state exactly.
4. It does not replace the C's names that the *C* calls into Rust (§3); those stay `extern "C"`.

## 7. Order

1. **This document accepted** (or the owner redirects scope, §8).
2. `Tx` typestate over the `zpl/` write paths (§6): the family with the most unsafe, the most holds
   and the best existing tests (pjdfstest, the intent-log replay cases).
3. Object-retaining `kmem_cache` (§4 item 1) with the pressure case of Z2's `ktest_fs` unchanged.
4. Raw statistics and the debug ring (§4 item 2), once Z3's `zfs events` and `zpool history` ask.
5. Scatter lists (§4 item 3) with Z5.
6. The optional two, only if Z5's component shows them.

Each ends on both architectures and keeps the build's name-class table exact.

## 8. Decisions asked of the owner

- **a.** Is the scope above (remap behind the existing C ABI, a typed Rust face on top, no
  reimplementation) what was meant? If a reimplementation of any layer is the goal, it needs a
  decision that amends ADR-0038 decision 1 and a licensing review first.
- **b.** `kmem_cache` object retention: acceptable to wait for Z5's measurement, or wanted before?
- **c.** Is a `Tx` typestate in `modules/zfs` right, or should it wait for the znode code to be
  entirely Rust, which it already is in Z2? (Proposed: now.)

## 9. What was not verified

- Counts are regular-expression ranks, not call-graph facts.
- That `rw_tryupgrade` never succeeding costs nothing on the hot paths is ZFS.md's claim and
  `libzpool`'s practice; it is not measured here.
- The claim that kernel work queues allocate per item is from the porting layer's own design notes
  (ZFS.md §5.2), not re-read in `sys/sched` today.
- How many call sites in `zpl/` each §6 family has was not counted; the transaction's 1,568 is the C's count.
