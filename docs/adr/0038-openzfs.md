# ADR-0038: OpenZFS: upstream portable C in `zfs.ko`, its operating-system layer written in Rust

- Status: Accepted (the owner, 2026-12-13); decision 5 replaced the same day, after stage Z0; decisions 6,
  7 and 10 and the stages amended with stage Z1's design ([ZFS.md](../ZFS.md)); decision 8's
  account of the assembly corrected, accepted by the owner 2026-12-14; decision 7 and stages Z2 and
  Z3 amended with stage Z2's design ([ZFS-Z2.md](../ZFS-Z2.md)), accepted by the owner 2026-12-14
- Date: 2026-12-13
- Amends: [ADR-0002](0002-dependency-policy.md),
  [ADR-0003](0003-stable-rust-builtin-targets.md),
  [ADR-0007](0007-license-and-clean-implementation.md) and
  [ADR-0013](0013-vfs.md)

## Context

Release 2 includes OpenZFS with stock `zpool` and `zfs` ([RELEASE2.md](../RELEASE2.md) §2,
[ROADMAP.md](../ROADMAP.md) M-Z), loaded as `zfs.ko`
([ADR-0036](0036-release-2-loadable-modules.md)) and linked against the kernel's symbols
([ADR-0037](0037-symbol-linked-modules.md)). OpenZFS is C under the Common Development and
Distribution License. Today the kernel is Rust and BSD-2-Clause, with no C in any build of it.

FreeBSD 15.1 carries OpenZFS 2.4.2 in `sys/contrib/openzfs`, in two parts:

- **The portable code** (`module/zfs`, 137 files, about 200,000 lines, and the smaller `zcommon`,
  `icp`, `nvpair`, `avl`, `unicode`, `lua` and `zstd`): the pool, the object store, the cache and
  most of the file system's logic. Few of its files name a vnode: `zfs_replay.c` and
  `zfs_fuid.c` do.
- **FreeBSD's layer** (`module/os/freebsd`, 45 files, about 33,000 lines, and the headers in
  `include/os/freebsd`): the porting layer (`spl`), the file system's virtual file system
  operations, the disk provider, the cache's memory hooks and the control device.

Stock 15.1's amd64 `zfs.ko` imports **474 kernel symbols** (`nm -u`, 2026-12-13). Many are
FreeBSD's kernel internals: vnode operations (`VOP_*`, `vn_*`, `vfs_*`), the page cache
(`vm_object_*`, `vm_page_*`), the slab allocator (`uma_*`) and GEOM (`g_*`), and the code reads
the fields of the structures behind them. AbyssBSD has none of those structures. Its vnodes take
typed operations on locked nodes ([ADR-0013](0013-vfs.md)).

The vnode, page and mount types run through FreeBSD's layer rather than sitting at its edge. A
review of this record counted them in 102 of the 108 functions of `zfs_vnops_os.c`; 64 of those
functions carry the file system's behavior, not only the virtual file system's entry points.

A spike (`spikes/kmod` on `spike/boundary`, [MODULES.md](../MODULES.md) §11 question 8) linked C
into a module on both architectures. Its C was a few dozen lines standing in for OpenZFS, so it
says nothing about C of OpenZFS's size.

**Stage Z0** (`spikes/zfs` on `spike/zfs-z0`, 2026-12-13) then measured it. All 200 portable C
files of 15.1's build compile for x86_64 and aarch64 against headers of our own, with none
changed, and link with only relocations the loader applies. FreeBSD's layer does not divide where
this record first expected: of the two main file system files, 92 functions (5,700 lines) would
have stayed C, and 67 of them work on FreeBSD's vnode, name lookup, page or mount interfaces, by
at least 112 distinct names. The first form of decision 5 adapted that C against "a narrow
interface"; there is no narrow one.

## Decision

1. **Upstream OpenZFS, not a rewrite.** The on-disk format and pool behavior are defined by that
   code.

2. **The version is the userland's.** The import is `sys/contrib/openzfs` from FreeBSD's
   `release/15.1.0` tag, so that 15.1's `zpool`, `zfs` and libraries meet the same control
   requests and pool features they were built with. It moves when the binary interface target
   moves ([ADR-0004](0004-abi-target.md)), in a commit of its own.

   *Moved 2026-12-17 (B5, [BASELINE-15.2.md](../BASELINE-15.2.md) §4):* the import is now FreeBSD's
   `release/15.2.0`, OpenZFS 2.4.4 (`contrib/openzfs/IMPORT`, `tools/openzfs/import.sh`), for the
   baseline's move to 15.2.

3. **Three places, and licence follows where a file came from.**

   | Directory | Holds | Licence |
   |---|---|---|
   | `contrib/openzfs/` | Upstream files, unchanged, with their licence and notice files | As upstream: the Common Development and Distribution License, with some files under BSD, MIT or Apache-2.0 terms |
   | `contrib/openzfs-abyss/` | Our C headers: the porting types, and replacements for the two FreeBSD headers we do not use (`include/os/abyss`) | A derived header keeps the licence of the file it came from; a wholly new one is BSD-2-Clause |
   | `modules/zfs/` | All of ZFS's operating-system code, in Rust: the porting layer, and what FreeBSD keeps in `module/os/freebsd` | BSD-2-Clause |

   Only the files that FreeBSD's build of `zfs.ko` compiles, the headers they need, and the
   licence and notice files are imported, each listed with its licence in a manifest that
   `cargo xtask check` verifies against the tree. A file offered under the GPL or another licence
   is taken under the other one, and the check rejects a file offered only under the GPL.
   Changes to an upstream file are avoided; where one is needed, the file moves to
   `contrib/openzfs-abyss/`. No OpenZFS file is copied into the kernel or `lib/`, so the kernel
   stays BSD-2-Clause.

   **`include/os/freebsd/spl` is not imported.** Two of its headers, `sys/kstat.h` and
   `sys/sunddi.h`, are offered under the GPL only. They are never read. Ours are written from
   OpenZFS's user-space versions in `lib/libspl/include/sys`, which are under the Common
   Development and Distribution License. `module/os/linux` is not consulted.

4. **C is allowed for `zfs.ko` and nowhere else.** `cargo xtask` compiles it with clang for the
   kernel's own targets: GNU C, freestanding, position-independent, no red zone, general
   registers only, and **as `__FreeBSD__`**, without which the portable code takes other
   platforms' behavior (the `jailed` property, for one). The gating compiler is the build
   server's, FreeBSD's base clang, and 19 is the oldest accepted. Warnings in `contrib/` are not
   errors. The clang version is part of the module's build identity (MODULES.md §6.2). Clang is a
   build tool, not a dependency under ADR-0002; FreeBSD's base carries it, so a system can still
   build itself ([ADR-0031](0031-self-hosting-toolchain-rustup.md)). Policy checks reject C
   sources outside the two `contrib` directories. `zfs.ko` is built for x86_64 and aarch64;
   RV64 is not decided here.

5. **ZFS's operating-system layer is written in Rust.** Our headers give the portable C the
   porting layer's types (locks, condition variables, task queues, threads, memory, time,
   statistics), implemented in Rust over the kernel's own crates. Nothing in
   `module/os/freebsd` is compiled or adapted: the file system's operations, its znodes and
   mounts, names, permissions, access control lists, extended attributes, the `.zfs` directory,
   the disk provider, the volumes, the cache's memory hooks, encryption's use of the kernel's
   ciphers and the control device are all Rust in `modules/zfs`, with FreeBSD's files as the
   behavior reference. There is no FreeBSD kernel interface for C and no vnode interface for C.

   **What the portable C sees of it.** It calls into this layer (162 symbols at Z0, by where
   FreeBSD defines them) and reads fields of `znode_t` and `zfsvfs_t`. Those structures come from
   FreeBSD's platform headers, `include/os/freebsd/zfs`, imported unchanged as Z0 used them,
   except `zfs_context_os.h` and `freebsd_crypto.h`, which we replace. So the layer exports the
   symbols those headers declare, with C's calling convention, and its Rust declarations of the
   structures are checked against the C compiler's layout in the build. The few vnode operations
   portable files name themselves (`zfs_replay.c` unlocks the vnode `zfs_create` returns) are
   functions of ours in Rust behind those names.

   **Provenance** is the project's usual rule ([ADR-0007](0007-license-and-clean-implementation.md)):
   FreeBSD's layer is the behavior reference, not source to translate. On-disk formats, attribute
   order and structure layouts are interfaces and are reproduced exactly.

6. **The kernel keeps one view of a file.** ZFS caches in its own cache as well as in the vnode's
   pages. The virtual file system gains what FreeBSD's `mappedread` and `update_pages` rest on, so
   that `read`, `write` and `mmap` agree (ADR-0013 decision 5). It also gains NFSv4 access control
   lists and a way for a file system to decide access itself: today a node's permissions are its
   mode, owner, group and flags. The cache is sized as FreeBSD's by default, gives memory back
   when the page daemon asks, and memory it frees returns to the system. Until it is shown to give
   memory back under pressure, its default ceiling is half of memory, not FreeBSD's memory less
   1 GiB; FreeBSD's returns by Z5.

7. **What `zfs.ko` takes from outside OpenZFS.** FreeBSD's module imports these from its kernel.
   What stands alone is FreeBSD's C, **imported unchanged** (`contrib/freebsd`, by
   `tools/freebsd/import.sh`, each file under a BSD, ISC or public domain grant, or zlib's
   licence for FreeBSD's zlib) and compiled into the module; what touches this kernel is ours, in
   Rust. (Amended 2026-12-13: the first form of this decision wrote all of it in Rust. Amended
   2026-12-14: zlib's licence, which is permissive and asks that its notice stay and altered
   copies be marked, admitted by name; its files are imported unchanged.)

   | Need | From |
   |---|---|
   | String functions, number parsing, `scanf`, `qsort` | FreeBSD's `libkern` and `subr_scanf.c`, with `strpbrk` from its C library |
   | XDR, which pool labels are encoded with | FreeBSD's C library (`lib/libc/xdr`), which Oracle relicensed; the kernel's copies in `sys/xdr` keep Sun's licence, which limits redistribution. The memory stream is derived from the library's (`modules/zfs/c/xdr_mem.c`), for the kernel header's table of operations and the question `nvpair` asks of it |
   | Skein checksums | FreeBSD's `sys/crypto/skein` |
   | Deflate and inflate, for `gzip` compression | FreeBSD's zlib (`sys/contrib/zlib`), from stage Z2 |
   | `printf` and its kind | Rust, in the porting layer: FreeBSD's formatter is part of its console |
   | Ciphers (`crypto_os.c` uses `crypto(9)`; OpenZFS's build for FreeBSD compiles none) | `sys/crypto` and `lib/data/crypto`, with CCM added |
   | NFSv4 access control list helpers | The virtual file system, as decision 6 |
   | `setjmp` and `longjmp`, which the channel programs' Lua needs (destroying snapshots runs one) | Assembly of ours in `arch/` |
   | Module parameters, some 350 `ZFS_MODULE_PARAM` uses | The porting layer makes them `vfs.zfs.*` sysctls and loader tunables; their sections must survive the module's link |

8. **Vector instructions come after correctness.** The first build compiles OpenZFS's portable C
   implementations of checksums and parity, and none of its assembly. The portable code refers to
   some of the assembly by name all the same, so the Rust side defines those names. Most are never
   selected; four are (SHA-256 and SHA-512 on x86_64 and on aarch64), since OpenZFS takes its
   scalar assembly to run on every processor, and those four are the kernel's own SHA-2
   compression functions, checked at every load against FIPS 180's answers. Vectorized ones are
   added under a kernel vector-register section where the performance suite needs them.

9. **The boot loader reads pools with its own code.** `lib/zfs-boot` is Rust and BSD-2-Clause, as
   [INSTALLER.md](../INSTALLER.md) has it, with FreeBSD's `stand/libsa/zfs` as the behavior
   reference. It writes one thing: the boot environment block in the pool's labels, which a
   one-time boot environment (`bectl activate -t`) needs cleared once read. The files under
   `sys/cddl/boot/zfs` are a reference for the format only, and nothing is derived from them. A
   ZFS root preloads `zfs.ko` ([MODULES.md](../MODULES.md) step S8).

10. **Unload as FreeBSD's.** `kldunload zfs` answers `EBUSY` while a dataset is mounted, a volume
    has a device node (open or not), or fault injection is on. An imported pool alone does not
    refuse it, unless it has such a volume. The module
    context of MODULES.md §5.4 owns what ZFS registers, and also takes an unload handler: it may
    refuse, and it stops the C's own threads and caches before the framework drains what the
    module registered. `pf` will use the same context.

### Rejected

- **Adapting FreeBSD's C** to an interface of ours (this decision 5's first form). Z0 found the
  C bound to FreeBSD's vnodes far below its znode functions: rewriting those places would change
  them all and merge every upstream change into them by hand.
- **A FreeBSD-shaped vnode interface for the adapted C**: vnode lock and reference calls, the
  name-lookup structure and some vnode fields, over our vnodes. It would have kept the files
  close to upstream. The owner chose the Rust layer instead: its size is small beside the
  500,000 lines the project already carries.
- **A FreeBSD kernel interface for C**, to compile `module/os/freebsd` unchanged. About 150 of
  the 474 imports are the virtual file system, virtual memory and GEOM, with their structures. It
  would be a second compatibility layer of the kind
  [ADR-0025](0025-graphics-abi-and-native-drivers.md) refused for graphics.
- **OpenZFS as a user-space server.** The sibling project Cortland runs `libzpool` in a process
  with a file system layer of its own. It fits that microkernel; here it would give up FreeBSD's
  behavior and the performance gate.

### Stages

Each ends on both architectures.

| Stage | Work | Exit |
|---|---|---|
| **Z0** (done 2026-12-13) | Spike: compile the whole portable set against our headers; try FreeBSD's file system files against the interface | Met, but for stack depth, which is a lower bound from direct calls (7 KiB of 16). Decision 5 replaced |
| **Z1** | The porting layer, the module context (before S7, which planned it with `pf`), the disk provider, the cache's hooks, `/dev/zfs`, `zfs.ko`; the structure layout check, and `zfs_cmd_t` and the error numbers against FreeBSD's; stack depth measured; the creation of a file system, which `zpool create` and `zfs create` need | Stock `zpool create -m none`, `status`, `scrub`, `export`, `import` and `destroy`, and `zfs list`, `create`, `get` and `set`, work in QEMU; a pool made by FreeBSD 15.1 imports; FreeBSD mounts a pool made here, and scrubs it; `kldunload` leaves nothing behind. Scrub speed is recorded, not gated |
| **Z2** | Mounted datasets: the file system layer in Rust, the page cache, access control lists; what a mounted dataset reaches of the rest (suspend and resume for rollback and receive, quotas, `zfs upgrade`, block cloning); the virtual file system's changes for them ([ZFS-Z2.md](../ZFS-Z2.md) §4) | FreeBSD's `fsx` and `pjdfstest` pass as they do on FreeBSD; `gzip` pools read (in full: ZFS-Z2.md §1). Sequential and small-file speed are recorded, not gated |
| **Z3** | Snapshots' mounting, clones' promotion, send and receive as features, volumes, `.zfs`, jails, delegation, encryption | The ZFS tests of FreeBSD's kyua suite triaged as v1.0's were; pools exchanged with FreeBSD 15.1 in both directions |
| **Z4** | ZFS root: `lib/zfs-boot`, the preload | An installed ZFS root boots in QEMU and on the X870E |
| **Z5** | Performance | A ZFS component in the suite, passing [ADR-0014](0014-performance-parity-per-component.md) on both architectures |

## Consequences

- The tree holds a quarter of a million lines of C that the project's rules on `unsafe`, types and
  panics do not reach. It parses on-disk data in the kernel, including disks someone else wrote.
  That is FreeBSD's exposure too.
- The operating-system layer is ours to write and keep: FreeBSD's is 45 files and about 33,000
  lines, some of them porting code the kernel's crates already cover. The six files of the file
  system itself are about 16,700 lines, and the 20 files the portable code calls into about
  25,000. How much Rust that comes to is not known. A change upstream to `module/os/freebsd` is read and ported, not merged.
- The porting layer and the file system layer are each an `unsafe` boundary with C, under the
  usual `// SAFETY:` review.
- Behavior that lives in FreeBSD's layer (what `zfs(8)` properties do to a mounted file system,
  on-disk attributes, permission rules) has to be reproduced and shown by tests: pools exchanged
  with FreeBSD, `pjdfstest`, and the kyua ZFS tests.
- A binary distribution carries a notices file, as the BSD, MIT and Apache terms require, and says
  where the source of the files under the Common Development and Distribution License is.
- Release 2's installer can offer ZFS after Z4, and encrypted ZFS only with `geom_eli` as well.
- If Release 2's userland becomes 16.0 ([RELEASE2.md](../RELEASE2.md) §13), whether 16.0's tools
  work with a 2.4.2 module has to be checked before the import moves.
- DTrace, also under the Common Development and Distribution License, is not decided here.
