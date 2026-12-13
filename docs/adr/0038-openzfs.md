# ADR-0038: OpenZFS: upstream C in `zfs.ko`, on a porting layer of our own

- Status: Accepted (the owner, 2026-12-13)
- Date: 2026-12-13
- Amends: [ADR-0002](0002-dependency-policy.md),
  [ADR-0003](0003-stable-rust-builtin-targets.md),
  [ADR-0007](0007-license-and-clean-implementation.md) and
  [ADR-0013](0013-vfs.md)
- Decision 5 is provisional until stage Z0 has run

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

## Decision

1. **Upstream OpenZFS, not a rewrite.** The on-disk format and pool behavior are defined by that
   code.

2. **The version is the userland's.** The import is `sys/contrib/openzfs` from FreeBSD's
   `release/15.1.0` tag, so that 15.1's `zpool`, `zfs` and libraries meet the same control
   requests and pool features they were built with. It moves when the binary interface target
   moves ([ADR-0004](0004-abi-target.md)), in a commit of its own.

3. **Three places, and licence follows where a file came from.**

   | Directory | Holds | Licence |
   |---|---|---|
   | `contrib/openzfs/` | Upstream files, unchanged, with their licence and notice files | As upstream: the Common Development and Distribution License, with some files under BSD, MIT or Apache-2.0 terms |
   | `contrib/openzfs-abyss/` | Our C, laid out as an OpenZFS platform (`include/os/abyss`, `module/os/abyss`) | A derived file keeps the licence of the file it came from; a wholly new file is BSD-2-Clause |
   | `modules/zfs/` | The Rust side: the porting layer, the virtual file system adapter, the disk and control device | BSD-2-Clause, for code written to the interface. Rust translated from a file under another licence keeps that licence, and says so |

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

5. **The C does not see a FreeBSD kernel.** *Provisional until Z0.* Our headers give the portable
   code the porting layer's types (locks, condition variables, task queues, threads, memory,
   time, statistics), implemented in Rust over the kernel's own crates. FreeBSD's
   operating-system files are not compiled unchanged. In their place is a layer of ours in two
   parts:

   - **C, adapted from FreeBSD's**, for the functions that take znodes: what creating, removing,
     renaming and reading mean, permissions and access control lists, extended attributes, the
     `.zfs` directory and the intent log.
   - **Rust**, for the virtual file system's entry points and the paging operations, and for
     vnodes, mounts, pages, disks and devices.

   The interface between them is ours, and it is not small. The C needs to lock and unlock a
   vnode, to have one made or doomed for a znode, and to own the access check of its own files.
   Unchanged portable files assume some of this: `zfs_replay.c` unlocks the vnode that
   `zfs_create` returns. These are exceptions to ADR-0013's decision 4 (the generic layer owns
   locking and permission checks) as well as to decision 5 (one page cache).

   **Z0 decides whether this stands.** It reports the size of the adapted and rewritten C, what
   the interface holds, and which portable files would have to change. If a portable file must
   change, or the owner judges the carried C too large, another decision replaces this one.

6. **The kernel keeps one view of a file.** ZFS caches in its own cache as well as in the vnode's
   pages. The virtual file system gains what FreeBSD's `mappedread` and `update_pages` rest on, so
   that `read`, `write` and `mmap` agree (ADR-0013 decision 5). It also gains NFSv4 access control
   lists and a way for a file system to decide access itself: today a node's permissions are its
   mode, owner, group and flags. The cache is sized as FreeBSD's by default, gives memory back
   when the page daemon asks, and memory it frees returns to the system.

7. **What `zfs.ko` takes from outside OpenZFS.** FreeBSD's module imports these from its kernel,
   and none of them is compiled from C here:

   | Need | From |
   |---|---|
   | Ciphers (`crypto_os.c` uses `crypto(9)`; OpenZFS's build for FreeBSD compiles none) | `sys/crypto` and `lib/data/crypto`, with CCM added |
   | Skein checksums | Added to `lib/data/crypto` |
   | XDR, which pool labels are encoded with | Rust, in `lib/data`; needed from Z1 |
   | Deflate and inflate, for `gzip` compression | Rust, in `lib/data` |
   | NFSv4 access control list helpers | The virtual file system, as decision 6 |
   | `setjmp` and `longjmp`, which the channel programs' Lua needs (destroying snapshots runs one) | Assembly of ours in `arch/` |
   | Module parameters, some 350 `ZFS_MODULE_PARAM` uses | The porting layer makes them `vfs.zfs.*` sysctls and loader tunables; their sections must survive the module's link |

8. **Vector instructions come after correctness.** The first build compiles OpenZFS's portable C
   implementations of checksums and parity, and none of its assembly. Vectorized ones are added
   under a kernel vector-register section where the performance suite needs them.

9. **The boot loader reads pools with its own code.** `lib/zfs-boot` is Rust and BSD-2-Clause, as
   [INSTALLER.md](../INSTALLER.md) has it, with FreeBSD's `stand/libsa/zfs` as the behavior
   reference. It writes one thing: the boot environment block in the pool's labels, which a
   one-time boot environment (`bectl activate -t`) needs cleared once read. The files under
   `sys/cddl/boot/zfs` are a reference for the format only, and nothing is derived from them. A
   ZFS root preloads `zfs.ko` ([MODULES.md](../MODULES.md) step S8).

10. **Unload as FreeBSD's.** `kldunload zfs` answers `EBUSY` while a dataset is mounted, a volume
    is open, or fault injection is on. An imported pool alone does not refuse it. The module
    context of MODULES.md §5.4 owns what ZFS registers, and also takes an unload handler: it may
    refuse, and it stops the C's own threads and caches before the framework drains what the
    module registered. `pf` will use the same context.

### Rejected

- **A FreeBSD kernel interface for C**, to compile `module/os/freebsd` unchanged. About 150 of
  the 474 imports are the virtual file system, virtual memory and GEOM, with their structures;
  the porting layer has to provide most of the rest either way. It would be a second
  compatibility layer of the kind [ADR-0025](0025-graphics-abi-and-native-drivers.md) refused for
  graphics.
- **The file system layer rewritten in Rust** over the object store. It would have to define the
  portable code's C structures from the outside, and reproduce behavior that `zfs(8)` properties
  and on-disk attributes depend on. Z0 reopens this if the carried C proves as large.
- **OpenZFS as a user-space server.** The sibling project Cortland runs `libzpool` in a process
  with a file system layer of its own. It fits that microkernel; here it would give up FreeBSD's
  behavior and the performance gate.

### Stages

Each ends on both architectures.

| Stage | Work | Exit |
|---|---|---|
| **Z0** | Spike: compile the whole portable set against our headers, as `__FreeBSD__`; try the znode functions of `zfs_vnops_os.c` and `zfs_znode_os.c` against the interface | Both architectures compile; the relocation kinds are ones the loader applies; stack depth is checked against the kernel's four pages; the size of the carried C and the interface are reported. Decision 5 is confirmed or replaced |
| **Z1** | The porting layer, the module context (before S7, which planned it with `pf`), the disk provider, `/dev/zfs`, `zfs.ko` | Stock `zpool create -m none`, `status`, `scrub`, `export` and `import` work in QEMU; a pool made by FreeBSD 15.1 imports. Scrub speed is recorded, not gated |
| **Z2** | Mounted datasets: the file system layer, the page cache, access control lists | FreeBSD's `fsx` and `pjdfstest` pass as they do on FreeBSD. Sequential and small-file speed are recorded, not gated |
| **Z3** | Snapshots, clones, send and receive, volumes, `.zfs`, jails, delegation, encryption | The ZFS tests of FreeBSD's kyua suite triaged as v1.0's were; pools exchanged with FreeBSD 15.1 in both directions |
| **Z4** | ZFS root: `lib/zfs-boot`, the preload | An installed ZFS root boots in QEMU and on the X870E |
| **Z5** | Performance | A ZFS component in the suite, passing [ADR-0014](0014-performance-parity-per-component.md) on both architectures |

## Consequences

- The tree holds a quarter of a million lines of C that the project's rules on `unsafe`, types and
  panics do not reach. It parses on-disk data in the kernel, including disks someone else wrote.
  That is FreeBSD's exposure too.
- The adapted operating-system files are ours to carry: each OpenZFS update is merged into them by
  hand. A review put the layer near 15,000 lines; Z0 measures it.
- A binary distribution carries a notices file, as the BSD, MIT and Apache terms require, and says
  where the source of the files under the Common Development and Distribution License is.
- The porting layer's Rust is an `unsafe` boundary with C, under the usual `// SAFETY:` review.
- Release 2's installer can offer ZFS after Z4, and encrypted ZFS only with `geom_eli` as well.
- If Release 2's userland becomes 16.0 ([RELEASE2.md](../RELEASE2.md) §13), whether 16.0's tools
  work with a 2.4.2 module has to be checked before the import moves.
- DTrace, also under the Common Development and Distribution License, is not decided here.
