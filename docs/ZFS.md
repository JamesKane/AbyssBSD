# OpenZFS: stage Z1

Status: **accepted design** (the owner, 2026-12-13), after review (Fable: build with changes). It works out
stage Z1 of [ADR-0038](adr/0038-openzfs.md); §2 lists where it asks that record to change.
FreeBSD paths are release/15.1.0's, under `sys/contrib/openzfs`.

## 1. What Z1 delivers

`kldload zfs` on either architecture, and stock `zpool` and `zfs` from FreeBSD 15.1 that:

- create a pool with no mount point (`zpool create -m none`), on a file and on a disk;
- `list`, `status`, `scrub`, `export`, `import` and `destroy` it;
- `zfs list`, `create`, `get` and `set`, with nothing mounted;
- import a pool that FreeBSD 15.1 made (an ordinary one, with `zpool import -N`);
- have FreeBSD import ours, give its root and a child dataset mount points, mount them, list them,
  read their access control lists, create a file, and scrub the pool;
- and `kldunload zfs`, leaving no memory, thread, device, sysctl or disk claim behind.

Not in Z1: mounting, volumes, snapshots (Z2, Z3), a ZFS root or preload (Z4), speed (Z5).

## 2. Changes made to ADR-0038

The survey behind this design (§10) and its review found these places where the record is wrong or
too loose. The owner accepted all five.

1. **Z1 writes some of the file system.** `zpool create` and `zfs create` call `zfs_create_fs`
   (`module/zfs/dsl_pool.c`), which lives in FreeBSD's layer: it builds the root directory, its
   system attributes, its access control list and the share directory. In FreeBSD that is
   `zfs_create_fs` (146 lines), the creation path of `zfs_mknode` (287), and the access control
   list functions under `zfs_acl_ids_create` (about 600). A pool exchanged with FreeBSD depends
   on every attribute of it, so this is Z2's care needed in Z1.
2. **Decision 10's unload rule.** FreeBSD's `zvol_busy` is true while any volume has a device
   node, open or not. The record, and [MODULES.md](MODULES.md) §5.4, say "a volume is open", and
   that an imported pool does not refuse: it does if it has such a volume. Proposed: FreeBSD's
   rule. (It first matters in Z3.)
3. **Z1's exit, exactly** (§1): no mount and no `-f` on our side; ours is exported before FreeBSD
   imports it; FreeBSD mounts what we created, which is the only test of item 1. `zfs list`,
   `create`, `get` and `set`, `destroy` and `kldunload` join the exit.
4. **What Z1 leaves out of pools.** `gzip` is deferred (§5.7): a pool that holds `gzip`
   blocks reads with errors until then, so `gzip` joins Z2's exit. Trim was to be deferred too,
   and was done in step 8.
5. **A lower cache ceiling for now.** Decision 6 sizes the cache as FreeBSD's, whose ceiling is
   memory less 1 GiB. Until the cache is shown to give memory back under pressure (§5.3), Z1's
   default is half of memory; FreeBSD's returns by Z5.

Found while building step 4 (2026-12-13), a correction of fact made in decision 8, which the owner
accepted (2026-12-14): the portable code does select four of the assembly functions it names, the
SHA-256 and SHA-512 block functions of both architectures, so those are real ones (the kernel's
own), not names that only satisfy the link.

## 3. Layout

| Where | What |
|---|---|
| `contrib/openzfs/` | 15.1's portable sources and `include/os/freebsd/zfs`, unchanged; CDDL |
| `contrib/openzfs-abyss/` | `include/os/abyss`: our headers, from Z0's, written properly; `zfs_context_os.h` and `freebsd_crypto.h` |
| `modules/zfs/` | `zfs.ko`'s entry and module context |
| `modules/zfs/spl/` | The porting layer: the C symbols FreeBSD's `spl` provides |
| `modules/zfs/os/` | What FreeBSD's `module/os/freebsd` provides |
| `contrib/freebsd/` | The self-contained C of FreeBSD's that ADR-0038 decision 7 imports, unchanged |
| `modules/zfs/c/` | Our own C: a memory stream for XDR, and the load-time `va_list` check |

General facilities the porting layer needs are **kernel API**, in the `sys/` crate they belong to,
not private to ZFS (§4).

**The C never imports from the kernel.** Every name the C objects leave undefined must be defined
by Rust linked into the same image; only Rust imports kernel exports, by mangled name. The build
fails on any other. So a C `panic` or `printf` can never bind to a kernel symbol with another
calling convention.

**Layouts are stated once.** Structures both sides see (`znode_t`, `zfsvfs_t`, the lock and task
types, XDR streams, label and control structures Rust reads) have their sizes and offsets in one table, from
which the build generates a C `_Static_assert` and a Rust `const` assertion. `zfs_cmd_t` and the
error numbers are also checked against FreeBSD's headers on the build server, as `abi-check` does.

## 4. Kernel changes

The kernel crate is a binary, so a module reaches only what a `sys/` crate or a `#[no_mangle]`
function exports. These are missing today (§10):

| Facility | Needed for | Change |
|---|---|---|
| Raw mutex and sleepable reader–writer lock (`SxLock`; `RwLock` holders may not sleep): no guards, initialized in C's storage | `mutex_*`, `rw_*`, `rms_*` | Unsafe API in `sys/sched`; downgrade, writer query, owner query; export the slow paths |
| Condition variable; timed and signal-interruptible waits | `cv_*`, 14 functions | New in `sys/sched` |
| Witness exemption | ZFS holds more than the 16 locks a thread may (`MAX_HELD`), in orders no levels describe | A class outside the cap and the order checks, still refused where sleeping is |
| Thread exit; a thread-exit hook | `thread_exit`; thread-specific data destructors, on kernel and user threads | Export `sched::exit`; a hook that counts as a reference to the module's code |
| Callouts and wall-clock time | delayed tasks, `gethrestime` | Move to `sys/`, or export |
| Allocation that waits | `KM_SLEEP` | The heap's wait gives up after three passes of the page daemon; add one that does not, for a caller that may sleep |
| Low-memory registration; free and total page counts | the cache's size (`arc_os.c`) | New in `sys/vm`: the hook runs on the page daemon and what it frees counts as a pass's progress; deregistered at unload |
| Disks for modules | the disk vdev | Export `sys/storage`: find, list, `strategy`, flush, size, sector, stripe; more than one removal listener |
| One rule for exclusive use of a disk | FreeBSD's `r1w1e1`: nothing else writes a pool's disk or its partitions | Move GEOM's open accounting from the kernel crate to `sys/storage`, used by mounts, `/dev` and ZFS |
| A control device with no driver, with per-open state | `/dev/zfs` | A module-published node whose calls are gated, as `DevNode`'s are; per-open state destroyed at unload (done at step 5) |
| Another descriptor's per-open state | `zfs_file_private`, the cleanup descriptor | Lookup by file |
| `copyin`, `copyout`; credentials, privilege, jail | ioctls, `secpolicy_*` | Export |
| File input and output from a kernel thread | file vdevs, `/etc/zfs/zpool.cache` | A small in-kernel file API over `vfs` |
| `sysctl` handlers and removal; loader environment; host id; random bytes | parameters, hostid | Export |
| Module context with load and unload handlers, and no driver | `zfs.ko` (and `pf`, S7) | MODULES.md §5.4; `module!` accepts no drivers |
| `setjmp`, `longjmp` | Lua, which the link needs | Assembly in `arch`, exported |

## 5. The porting layer and the operating-system layer

### 5.1 C's names

The string functions, number parsing, `sscanf`, `qsort`, XDR and Skein are FreeBSD's C (ADR-0038
decision 7). `printf`'s kind (`cmn_err`, `panic`, `snprintf`, `kmem_asprintf`, `sbuf_printf`,
`seq_printf`, `__dprintf`) is Rust, which defines C variadic functions on both targets (1.99),
with one formatter that host tests compare with C's on the formats OpenZFS uses. The memory
functions and `strlen` come from `compiler_builtins`. What is not written yet is a stub in
`modules/zfs/spl/src/stubs.rs` that panics with its name, grouped by what each is to become.

### 5.2 Locks, threads and tasks

- `kmutex_t`, `krwlock_t`, `kcondvar_t` are opaque storage with the kernel's lock in it. Mutexes
  do not recurse. `rw_tryupgrade` always fails, which callers allow (`libzpool` does the same).
- `cv_timedwait` takes an absolute tick, `cv_timedwait_hires` nanoseconds; a timeout returns -1,
  a signal 0 from the `_sig` forms.
- Task queues are written in the porting layer: a fixed number of threads each, first in first out
  within priority, `TQ_FRONT`, delayed tasks, `taskq_dispatch_ent` with no allocation,
  `taskq_cancel_id` (0, `EBUSY` or `ENOENT`), the waits, `taskq_member`.
- The kernel's `SxLock` bars new readers once a writer waits. Step 3 tests that no portable path
  takes a read hold twice behind a waiting writer (`rrwlock` handles its own re-entry).
- Thread-specific data lasts across system calls (a command's pool name is consumed by the next
  call's history record) and runs destructors at thread exit and at key destruction.

### 5.3 Memory

`kmem_cache` is constructors, destructors and counts over the kernel heap, which already caches per
processor up to 8 KiB; larger requests are mapped pages, so linear buffers need no contiguous
memory (above 64 KiB each is mapped and unmapped anew, a cost for Z5). ABD scatter buffers are
arrays of page-sized allocations.

The contract under memory pressure, without which the cache can starve the whole kernel:

- `KM_SLEEP` waits until it succeeds. Without it, an allocation may fail.
- The low-memory hook runs on the page daemon and blocks only there, as `arc_lowmem` does: other
  callers may hold the cache's locks.
- Eviction is followed by a drain of the heap's caches, and the pages it returns count as the
  daemon's progress. Today only clean file pages count.
- **The path that frees memory does not allocate**: each disk vdev has its request and copy buffers
  reserved (a request is a boxed closure today).
- The cache is sized from the page counts, with the lower ceiling of §2 item 5.

### 5.4 The disk vdev

After `vdev_geom.c`: paths under `/dev/`; open by path, and on load require the labels to match or
taste every disk for the pool's and vdev's identifiers; exclusive write claim; ashift from sector
and stripe size; flush, with `ENOTSUP` when the disk has none; removal requests the vdev's removal
and never closes inline.

**Completion.** A disk's completion callback must not sleep, and `zio_interrupt` takes locks that
do. The callback puts the finished request on a list under a spin lock, and a thread of the pool
calls `zio_interrupt`.

**Copies.** `IoBuf` owns a `Vec` or lends a page run; an ABD is neither. Z1 copies through the
vdev's reserved buffers (§5.3), split at the disk's transfer limit. A scatter list in `sys/storage` is Z5's, with the
other costs of this path; scrub speed is recorded in Z1, not gated.

### 5.5 `/dev/zfs`

FreeBSD's: `_IOWR('Z', n, zfs_iocparm_t)`, interface version 15, the `zfs_cmd_t` copied in, and
**copied out even when the call fails**. Each open has its own minor, on-exit list and event
cursor. The handlers are OpenZFS's (`zfsdev_ioctl_common`). `vfs.zfs.version.ioctl` and
`.module` exist, or `libzfs` refuses to run; `zfs_max_nvlist_src_size_os` is not zero.

### 5.6 Parameters

The 337 records in the `set_zfs_params` section become `vfs.zfs.*` sysctls, found between the
section's bounds. `loader.conf` is not read today: a boot-time value comes from the kernel command
line until S8, and `sysctl.conf` sets the rest.

### 5.7 What is written and what refuses

Every one of the 390 names (399 on aarch64) is listed in a table as **implement**, **refuse** or
**nothing to do**, starting from Z0's lists; the build fails on a name the table does not class.
The table below is by file, and leaves out what spans them: the `kstat_*` and `procfs_list_*`
statistics (published as `kstat.zfs.*` sysctls, as FreeBSD does), the policy, zone and `uio`
functions, `event_os`, `dmu_os` and `zfs_ioctl_compat`, and the C `module_init` records
(`zcommon`, `zstd`), which run before `zfs_kmod_init`.

| FreeBSD file | Z1 |
|---|---|
| `vdev_geom`, `abd_os`, `kmod_core`, `zfs_file_os`, `arc_os` | Whole (without the root pool's label read and direct I/O) |
| `sysctl_os`, `spa_os`, `vdev_label_os`, `zfs_debug`, `zfs_ioctl_os` | What the calls of §1 reach |
| `zfs_znode_os`, `zfs_acl`, `zfs_vfsops` | Creation of a file system (§2), `zfs_init` and `zfs_fini`; the rest refuses |
| `zvol_os` | Init and fini; a volume is created with no device node until Z3 |
| `zfs_vnops_os`, `zfs_dir`, `zfs_ctldir`, `zfs_racct` | Refuse or do nothing: nothing is mounted |
| `zio_crypt`, `crypto_os`, `hkdf` | Errors: creating an encrypted dataset fails cleanly (Z3) |

With nothing mounted: finding a mounted file system answers `ESRCH` (`EINVAL` for an objset that
is not one), no file system is held or busy, and temporary mount properties answer `ESRCH`.

**Compression and checksums.** A compressor that fails is safe (the block is stored as it is), and
a decompressor that fails is an I/O error: so `gzip`, and zlib with it, can wait. A checksum cannot
fail, so Skein, which `zfs set checksum=skein` selects, is in from the start.

### 5.8 Unload

A module with no binding has nothing to count calls into it, so the order is written here:

1. The busy check (a mounted dataset, a volume's device node, fault injection): `EBUSY`.
2. Revoke `/dev/zfs` and wait for the calls inside it.
3. Deregister the low-memory hook and the disk removal listener, waiting for a call in either.
4. `zfs_kmod_fini`.
5. Join every module thread. A thread signals its waiter and then calls `thread_exit` from module
   code, so the kernel keeps the module mapped while a thread that began in it has not exited
   (`sched::threads_from`, which C's threads are recorded in as Rust's are).
6. The ledger: allocations, threads, callouts, sysctls, thread-specific data destructors, disk
   claims, completion callbacks. Anything left keeps the module mapped and names its holder.

## 6. Building

`cargo xtask build` compiles the portable C with clang for the two module targets: freestanding,
position independent, no compiler headers, no red zone or vector registers, as Z0's `build.sh`.
Changes to `xtask/src/module.rs`:

- `link()` takes objects as well as libraries.
- `check_state` accepts the C objects' variables as the module's own.
- A debug `zfs.ko` also compiles the C with `ZFS_DEBUG`, its assertions on. Z0 never built that
  form, so step 2 does.
- The Rust side references the bounds of `set_zfs_params`, or `--gc-sections` drops the section.
- `BuildId` covers `contrib/` and the clang version (ADR-0038 decision 4).
- The undefined-name rule of §3.
- The export table is 64 KiB for all modules, of which today's use 9 to 15 KiB.

A licence notices file joins the distribution.

## 7. Stack

An ioctl runs on the caller's 16 KiB kernel stack, and Z0 found a direct chain of 7 KiB from
release frames, indirect calls not counted. ZFS's own threads get 32 KiB. From step 5 on, a debug
kernel with debug C records each stack's high water mark, on both architectures. If an ioctl comes
within 4 KiB of the end, the owner rules before step 7: larger stacks for user threads' kernel
side. Running those calls on a ZFS thread instead is not a way out, since a call's thread-specific
data, copies, credentials and signals are its caller's.

## 8. Order of work

A thin path first, and the hard things early. Each step ends with both architectures building and
its tests passing; from step 2, a `kldunload` with the ledger check ends every test.

| Step | Work | Shown by |
|---|---|---|
| **1. Ground truth** | On the build server: `ZFS_IOC_TRACE=1` for each command of §1; 15.1 pool images (ordinary, exported); labels and `zfs_cmd_t` offsets | Traces and images in the test corpus |
| **2. Build** | `contrib/` imported; C compiled, release and debug, and linked with stubs into `zfs.ko`; the symbol table of §5.7; the module context; a variadic function run on both targets | `kldload`, `kldunload` |
| **3. Porting layer** | §5.1 to §5.3 and their kernel changes | Host tests of the semantics in §5.2 and the formatter; a test module in QEMU for locks, waits, task queues, thread exit at unload |
| **4. Start and stop** | `zfs_kmod_init` and `zfs_kmod_fini` for real: cache, ABD, the kmem caches, task queues, kstats; no device yet | Load and unload in a loop with nothing left over |
| **5. `/dev/zfs`** | §5.5, parameters, version sysctls | `zpool list` answers "no pools available"; first stack marks |
| **6. A file vdev** | `zfs_file_*`, file system creation, history | `create`, `get`, `set`, `scrub`, `destroy` on a file pool; FreeBSD imports and mounts it; a run with little memory |
| **7. Disks** | §5.4, the storage changes, `zpool.cache` | Export and import; the FreeBSD images import and ours mount there; a disk removed |
| **8. The exit** | What the loops find | §1 whole, on both architectures; load–create–export–unload in a loop, also with little memory |

The Z1 exit is step 8. No hardware is needed.

**Step 3 is done** (2026-12-13). The layer is `modules/zfs/spl`; its formatter and task list have
host tests, and `ktest_spl.ko` (`modules/ktest-spl`), which links the layer with C that uses it,
is loaded and unloaded twice by the `x86_64-kld` and `aarch64-kld` boot cases. What it settled
beyond §5:

- The locks are `RawMutex`, `RawSx` and `RawCv` in `sys/sched`; the C headers' sizes are asserted
  on both sides.
- Delayed tasks are timed waits of the queue's own threads, so callouts stayed where they are.
- `taskq_wait_id` of a delayed task not yet due takes it off, and it never runs, as FreeBSD's
  drain (`taskqueue_drain_timeout`) stops its callout (ruled by the owner 2026-12-14; step 3 had
  it wait for the task to run). FreeBSD leaks the entry there; ours is freed. No portable code
  waits for a delayed task.
- A debug build writes each allocation's size before it and checks it at the free (not for blocks
  aligned to a page), and panics on a read lock of a lock the thread already reads.
- A low-memory hook runs on the page daemon, which cannot wait for itself: a `KM_SLEEP`
  allocation there, or a wait for a thread that is waiting for memory, never ends. `arc_lowmem`
  (step 4) must be written so.
- **Not yet shown**: §5.2's "no portable path takes a read hold twice behind a waiting writer".
  No portable path runs until step 4, so that panic is what will show it, in steps 4 to 8.
- **Nor shown** (at step 3): a signal ending a `_sig` wait or `mutex_enter_interruptible` (only what each
  answers is tested on the host), and thread-specific data's destructors on a user thread. Both
  need a user thread inside a call, which `/dev/zfs` brings at step 5.

**Step 4 is done** (2026-12-13). `zfs_kmod_init` and `zfs_kmod_fini` run at every load and
unload, with no device: the buffer and object caches, the task queues and threads and the
statistics objects are made and torn down. The `x86_64-kld` and `aarch64-kld` boot cases load
and unload `zfs.ko` ten times; every unload passes the ledger, and the kernel heap's count of
live allocations and of the pages of its large ones (`vm.heap_live` and `vm.heap_pages`,
sysctls of ours) are the same after the last eight as before them. The operating-system layer is in `modules/zfs/src/os`. What it settled:

- A load also checks the SHA-2 block functions (ADR-0038 decision 8): a wrong one would write
  pools FreeBSD cannot read.
- The cache's default ceiling is half of memory (decision 6). Its low-memory hook runs on the page
  daemon and waits for eviction there, as `arc_lowmem` does; the porting test has the daemon run
  it with the cache up. It has not run with anything to evict.
- **Open, for step 6**: eviction allocates with waiting in places (`arc_hdr_realloc` and the
  second-level cache's headers in `arc.c`, `arc_prune_async`'s dispatch). With the heap
  exhausted, the daemon would wait in the hook for a thread that is waiting for the daemon.
  Nothing is evicted until there are pools.
- **For step 5**: `procfs_list_t`'s `pl_private` is the C's own, so a list's statistic is to be
  kept elsewhere; a statistic has no default `ks_update` yet.
- Left for later steps, and doing nothing until then: `/dev/zfs` (step 5); publishing the
  statistics, the message ring and the parameters as sysctls (step 5); the file system's znodes
  and the busy checks (step 6).
- Not kept: the `abdstats` statistics. Not written, outside Z1: the buffers over another's pages
  that direct input and output use.

**Step 5 is done** (2026-12-13). `/dev/zfs` answers: stock `zpool list` and `zpool status` say "no
pools available", `zfs list` says "no datasets available", and the `x86_64-kld` and `aarch64-kld`
boot cases, debug and release, send every request number with an empty command, as an ordinary
user and as the superuser, make a call from a thread that then exits, and unload the module with
the node open. What it settled:

- A character device may keep state for each open behind the unload gate (`sys/bus/src/devnode.rs`);
  revoking drops the opens' states, then the node's.
- A file open across the unload answers an ioctl with `ENOTTY` and closes, as FreeBSD's does once
  devfs has doomed the destroyed node's vnode (`devfs_delete`'s `vgone`, then `vn_ioctl`).
- The C keeps a credential as its address, and the kernel counts it (`abyss_cred_retain`,
  `abyss_cred_release`): a release kernel exports no `Arc` of it to a module.
- The statistics are `kstat.zfs.*` sysctls from each `kstat_install` to its `kstat_delete`, and the
  ledger counts them. The parameters are `vfs.zfs.*`, placed by the scope each record names, typed
  as FreeBSD types them, and set before `zfs_kmod_init` from the kernel environment. The names
  FreeBSD keeps at `vfs.zfs` itself (`arc_max`, the `l2arc_*` ones and so on) are there too, and
  are tunables. A value for `arc.min` set before the cache is made stays for `arc_init` to apply,
  where FreeBSD's handler writes back zero over it.
- **Against the server's pools**: its `sysctl.conf` sets `vdev.min_auto_ashift` to 12, so a pool
  it makes has larger blocks than ours, which has OpenZFS's default of 9.
- **Stack** (§7): a debug build prints each new most an ioctl uses of the caller's 16 KiB. With no
  pool: about 5,100 bytes on x86_64 and 6,500 on aarch64. The deep paths come with pools, at step 6.
- **Against FreeBSD** (`tests/corpus/zfs/sysctl-*.txt`): every parameter record is there, with
  FreeBSD's types, and `reference_tracking_enable` and `reference_history`, which its build
  leaves out. 52 `vfs.zfs` names are not, all declared by hand in FreeBSD's code rather than by a
  record: the cache's state sizes (`mru_size` and the like), `arc_free_target` and
  `arc_no_grow_shift` (`arc_os.c`); `dbgmsg_enable` and `dbgmsg_maxsize` (`zfs_debug.c`); the
  volume's (`zvol_os.c`); the disk vdev's (`vdev_geom.c`); and `sysctl_os.c`'s older names
  (metaslab, removal, condense, scan and `zfetch.max_*` among them). Each comes with the code
  that has its variable, or when something asks for it.
- **Not shown**: the raw statistics and lists (`dbufs`, `dbgmsg`, the import's progress, the
  checksum and parity benchmarks); `abdstats`; and `arcstats.other_size`, which FreeBSD has from
  building with its 11.x compatibility.
- **For step 6**, all from reading, none reachable with no pool:
  - `zfs_file_get` finds no descriptor, so a command with a stream or a cleanup descriptor fails
    with `EBADF`.
  - A pool's statistics have `/` in their module's name (`zfs/<pool>`), which FreeBSD splits
    into nodes, and `dataset`'s have a string; neither is done.
  - OpenZFS frees some statistics' data before `kstat_delete` (`spa_iostats_destroy`,
    `ddt_table_free`), so a `sysctl` reading them as a pool goes would read freed memory. FreeBSD
    has the same order; ours is to close it before pools exist.
  - A signal ending a wait inside an ioctl is still not shown (no call waits without a pool), nor
    an unload with a call waiting: revoking the node waits for calls in it without limit.
  - Thread-specific data's destructors on a user thread are still not shown: no call with an
    empty command leaves a value behind it. The first successful call on a named pool sets one
    (`zfs_allow_log_key`), so `zpool create` shows it.
  - The unload's busy check (§5.8 item 1) answers no, and is not atomic against calls; with
    mounts and fault injection it must be.
  - There is no default `ks_update`, and a timer statistic panics (no caller).
  - A command's name and value list is allocated before its privilege is checked, as FreeBSD's
    is, with up to about a fifth of memory.

**On the build server**, which has pools and files of its own, steps 1, 6 and 7 run by this rule:
`zpool list` first; test pools on memory disks, with names nothing there uses; `zpool import` with
`-o cachefile=none` (or our pool is imported at the server's next boot) and `-R` a scratch
directory (or its mount points land on the server's own); never `zpool import -a`; afterwards
`zpool export` and `mdconfig -d`.

**Step 6 is done** (2026-12-14). Stock `zpool` and `zfs` make a pool on a file, make a data set,
set and get a property, scrub, read the history, export, import, snapshot and destroy, in the four
`kld` boot cases (`x86_64-kld`, `aarch64-kld` and their `-lowmem` forms). What it settled:

- A module reaches a file by path (`kernel/src/fs/kfile.rs`): regular files, by absolute path,
  with the calling thread's credential. `zfs_file_*` is `modules/zfs/src/os/file.rs`.
- A new file system is written by `os/create.rs`. FreeBSD 15.1's `zdb` shows the same objects,
  entries, attribute layouts and root directory as in a pool it made itself; only the order within
  hashed directories differs, and block sizes where the pools' sector sizes did.
- **The exchange** (`tests/zfs/exchange.sh`): FreeBSD imports the exported pool, mounts both data
  sets, reads their ACLs, creates a file and scrubs without error. It imports from the file
  itself, not from a memory disk over it as §8's rule has for test pools: the pool is on a file
  vdev, which FreeBSD opens only if it is an ordinary file. The other guards stand (a name nothing
  uses, `cachefile=none`, `-R`, and `-d` naming a directory with that file alone).
- Refused, answering an error: a pool on a disk (step 7: the disk vdev's open answers `ENXIO`),
  an encrypted data set (outside Z1), mounting and what needs a mounted file system (Z2). The
  encryption refusal is made before the command reaches the sync thread, where a failure is a
  panic (`--wrap` of `dsl_crypto_params_create_nvlist`).
- `zfs send` and `receive` through a regular file work, though they are not in §1. A raw stream,
  either way and whatever the data set, is refused (`--wrap` of `dmu_recv_begin`, `dmu_send` and
  `dmu_send_obj`): it needs the encryption code. FreeBSD allows a raw send of a data set that is
  not encrypted; this refuses that too. A send and a receive through pipes work: the limit to
  regular files is on opening by path, not on a caller's descriptor.
- `curproc` is `p0` for every process, so `zfs_proc_is_caller` takes any caller naming the right
  descriptor for the sender of a stream whose progress it asks.
- `zpool`'s events are not kept: `zfs_file_private` answers nothing, so the events and clean-up
  descriptors answer `EBADF`. Volumes make no device nodes.
- Lua runs channel programs with `setjmp` and `longjmp` from `arch/setjmp`.
- A pool's statistics are `kstat.zfs.<pool>.*`. OpenZFS frees two statistics' data before it
  deletes them (`spa_stats_destroy`, `ddt_unload`); their sysctls are taken away first (`--wrap`).
  The data set statistics come with mounting (Z2), and their string value with them.
- **Stack** (§7): the most an ioctl used is 9,232 bytes on x86_64 and 9,744 on aarch64.
- **Little memory**: the `-lowmem` cases run the same test in a 512 MiB guest with 180 MiB of
  managed memory (debug; a release build has more), with the pool's file on the case's disk
  rather than in `tmpfs`. The test raises the cache's target to 96 MiB (within the 128M `arc.max`
  an earlier part of it wrote), receives 48 MiB of data, takes memory until the kernel kills the
  process, finds the target at its floor of 40 MiB, and scrubs the pool without error.
- **A kernel fault this found**, with no ZFS in it: reading a file larger than memory killed the
  reader, or hung the machine. `read` kept its transfer open while it waited for a page, so the
  page daemon left all of that file's pages alone (`sys/vfs/src/pagecache.rs`). It now frees the
  pages behind it and waits with no transfer open, and short of memory drops them at the end of
  each read too, without which the same file still fails. `page_cache_larger_than_memory` reads
  one file of twice the memory. A swapped page read back still waits with the transfer open.
- **Not shown**: the cache evicting much data. Nothing here puts file data in it: a receive's
  blocks do not stay cached, nor what a send or a scrub reads, and nothing is mounted. It comes with Z2, or step 8's loops.
  The open item of step 4 (the page daemon waiting on an eviction that waits for memory) is as
  before: FreeBSD's code has the same shape, and no run has hit it. (Settled at Z2's step 9.3:
  the daemon's wait is bounded, ZFS-Z2.md §5.5.)

**Step 7 is done** (2026-12-14). Pools on disks: `zpool create`, `export`, `import` (by search and
by `zpool.cache`), `scrub`, a mirror losing a disk, and the 15.1 image of step 1 imported. A pool
made here was imported, mounted and scrubbed by FreeBSD 15.1 (`tests/zfs/exchange.sh`). The four
`-kld` boot cases run it (`abyss.test.zfs_disks`). What it settled, and where it departs from §5:

- The vdev is Rust (`modules/zfs/src/os/disk.rs`), one thread for each vdev rather than each pool.
  It waits and completes on buffers reserved at the open, 16 of 128 KiB.
- A claim (`sys/storage/src/hold.rs`) does what GEOM's access counts do for it: it, a write open, a
  mount and a partition table with uncommitted edits hold each other off, down and up the
  partitions. It is told of a withdrawn disk (§5.8's "disk removal listener"). Claiming to write
  spoils the partition table, and the last close has it tasted again. `spoil` and `retaste` now
  exclude each other, as GEOM's one event thread did for them.
- A removed disk is noticed at the next transaction group. Growth and trim were not taken up
  until step 8; a physical path is not reported, as FreeBSD takes one from SES enclosures,
  which we have none of.
- A release build inlines into a module what it calls of the kernel's, private parts and all. The
  vdev waits through `sched::wait_for`, which takes its condition by reference, and the kernel
  keeps and stands in for the rest (`kernel/src/exports.rs`).
- A kernel fault it found: `aio` on a disk answered `EFAULT` for buffers not yet touched, having
  looked at them under a spin lock. `zpool import` reads labels that way.
- Guest stack marks: 9,312 bytes (`x86_64`) and 10,640 (`aarch64`) of 16,384.
- The vdev's claim spoils a table even while a partition is open for reading, as FreeBSD's
  `g_part_spoiled` does.
- What else step 7's review left open (a read-only mount refused under a claim, claims of a disk
  and its partition refusing each other, a nested table written under a claim, `set_table`
  outside the taste lock, a claim of a spoiled partition, a disk queue's allocating list) was
  closed in step 8.

**Step 8 is done** (2026-12-14), and with it stage Z1. What step 7 left: disks held as GEOM's access counts hold them,
trim, growth, and the loops and exchanges that show them. What it settled:

- Disks are held by GEOM's access counts (`sys/storage/src/hold.rs`): node opens, mounts, swap,
  claims and tables refuse each other as FreeBSD's providers do.
- Trim: a delete request on every disk driver, `DIOCGDELETE`, the disk vdev and the file vdev.
  tmpfs gives deallocated pages back; elsewhere zeros are written only over data, as
  `vop_stddeallocate` does. A kernel file deallocates as `fo_fspacectl` does: a regular file,
  shared memory, `ENODEV` for any other, and no `FWRITE` check (only the system call's
  `fget_write` makes one). What a trimmed range reads afterwards is the device's to decide, as
  `BIO_DELETE` promises nothing: QEMU frees the space on a Linux host and not on FreeBSD, so
  `disks_trim` asks only that each sector read as before or as zeros.
- `autoexpand`: a claim is told of its disk's new size (`mdconfig -r`, `gpart resize`). A driver
  that does not notice its device's capacity changing (FreeBSD's `virtio_blk` does) reports
  nothing. FreeBSD takes the growth up in GEOM's event thread; here a task on `system_taskq`
  does, since the vdev's close waits for the report. An unload stops those tasks and waits for
  them before `zfs_kmod_fini`, which takes down what they use.
- A disk's largest transfer and delete are whole sectors (at least one sector for a transfer),
  and so are a disk node's pieces; past `maxphys`, a disk whose sectors do not divide it answers
  `EINVAL`, as `physio` and `g_io_check` do. `md` deletes any length at once, being no
  `geom_disk`. The differential scenario `mdsector` (3 KiB and 1 MiB sectors) shows it; before,
  a 3 KiB-sector disk failed its reads and writes, and a 1 MiB-sector one its trim.
- The four `-kld` cases run load, create (file and disk), export, import, destroy and unload
  twelve times; a signal ending a wait in an ioctl; an unload waiting for a call; and growth.
  They pass in debug and release builds on both architectures, as does the boot tier.
- FreeBSD 15.1 imported, mounted, wrote to and scrubbed disk and file pools made by both
  architectures (`tests/zfs/exchange.sh`).
- The changed `unsafe` code was reviewed twice (`docs/unsafe-review.tsv`).

Left:

- **The cache under memory exhaustion is not shown, and Z1 cannot show it**: nothing is mounted,
  and no command leaves file data in the cache (it stays near 4 MiB). Step 4's open item goes
  to Z2.
- The busy check is not atomic against calls, as FreeBSD's `zfs_busy` is not.

## 9. Risks

- **File system creation** (§2) is behavior reproduced from reading, and a mistake shows only when
  a pool is mounted. Guard: FreeBSD mounts ours from step 6 on, and a new pool's objects are
  compared with FreeBSD's for the same command, with `zdb -dddd`.
- **Semantics the C assumes** (lock and wait return values, task queue ordering) fail as rare
  hangs. Guard: step 3's tests before any ZFS code runs on them.
- **A module panic is a kernel panic**, and the C has assertions. Release builds compile them out,
  as FreeBSD's do; a debug `zfs.ko` with them on is how Z1 is tested.
- **The kernel changes of §4 are wide** (locks, disks, devices). Each is general and is tested
  without ZFS.

## 10. What this rests on

Two surveys on 2026-12-13: this kernel as of `77089095`, and FreeBSD 15.1's ZFS and `zpool`.
Z0's spike (`spikes/zfs` on `spike/zfs-z0`) gave the symbol and stack figures. Already present and
not listed above: `kern.geom.confxml`, `DIOCGSECTORSIZE`, `DIOCGMEDIASIZE` and `DIOCGFLUSH` on
disks, `lio_listio` (which `zpool import` reads labels with; it is to be tested on a disk node),
and `modfind` of a loaded module. `open` heeds `O_EXCL` only with `O_CREAT`, so `libzfs`'s exclusive
open of `/dev/zfs` and the library's second open both work. The kernel writes
`/etc/zfs/zpool.cache` and never reads it (`rc.d/zpool` imports from it), so loading the module
needs no file access.
