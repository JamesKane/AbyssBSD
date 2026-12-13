# ADR-0038: OpenZFS: upstream C in `zfs.ko`, on a porting layer of our own

- Status: Proposed
- Date: 2026-12-13
- Amends, when accepted: [ADR-0002](0002-dependency-policy.md),
  [ADR-0003](0003-stable-rust-builtin-targets.md) and
  [ADR-0007](0007-license-and-clean-implementation.md)

## Context

Release 2 includes OpenZFS with stock `zpool` and `zfs` ([RELEASE2.md](../RELEASE2.md) §2,
[ROADMAP.md](../ROADMAP.md) M-Z), loaded as `zfs.ko`
([ADR-0036](0036-release-2-loadable-modules.md)) and linked against the kernel's symbols
([ADR-0037](0037-symbol-linked-modules.md)). OpenZFS is C under the Common Development and
Distribution License. Today the kernel is Rust and BSD-2-Clause, with no C in any build of it.

FreeBSD 15.1 carries OpenZFS 2.4.2 in `sys/contrib/openzfs`, in two parts:

- **The portable code** (`module/zfs`, 137 files, about 200,000 lines, and the smaller `zcommon`,
  `icp`, `nvpair`, `avl`, `unicode`, `lua` and `zstd`): the pool, the object store, the cache and
  most of the file system's logic.
- **FreeBSD's layer** (`module/os/freebsd`, 45 files, about 33,000 lines, and the headers in
  `include/os/freebsd`): the porting layer (`spl`), the file system's virtual file system
  operations, the disk provider, the cache's memory hooks and the control device.

Stock 15.1's amd64 `zfs.ko` imports **474 kernel symbols** (`nm -u`, 2026-12-13). Many are
FreeBSD's kernel internals: vnode operations (`VOP_*`, `vn_*`, `vfs_*`), the page cache
(`vm_object_*`, `vm_page_*`), the slab allocator (`uma_*`) and GEOM (`g_*`), and the code reads
the fields of the structures behind them. AbyssBSD has none of those structures. Its vnodes take
typed operations on locked nodes ([ADR-0013](0013-vfs.md)).

A spike (`spikes/kmod` on `spike/boundary`, [MODULES.md](../MODULES.md) §11 question 8) linked C
into a module on both architectures, with C standing in for OpenZFS.

## Decision

1. **Upstream OpenZFS, not a rewrite.** The on-disk format and pool behavior are defined by that
   code.

2. **The version is the userland's.** The import is `sys/contrib/openzfs` from FreeBSD's
   `release/15.1.0` tag, so that 15.1's `zpool`, `zfs` and libraries meet the same control
   requests and pool features they were built with. It moves when the binary interface target
   moves ([ADR-0004](0004-abi-target.md)), in a commit of its own.

3. **Three places, two licences.**

   | Directory | Holds | Licence |
   |---|---|---|
   | `contrib/openzfs/` | Upstream files, unchanged | As upstream: the Common Development and Distribution License, with some files under BSD or MIT terms |
   | `contrib/openzfs-abyss/` | Our C: the headers that replace FreeBSD's, and the files adapted from `module/os/freebsd` | The licence of the file each is derived from; new files under the Common Development and Distribution License |
   | `modules/zfs/` | The Rust side: the porting layer, the virtual file system adapter, the disk and control device | BSD-2-Clause |

   Only files that FreeBSD's build of `zfs.ko` compiles, and the headers they need, are imported,
   each listed with its licence in a manifest that `cargo xtask check` verifies against the tree.
   A file offered under the GPL or a BSD licence is taken under the BSD one. Changes to an upstream
   file are avoided; where one is needed, it moves to `contrib/openzfs-abyss/`. No OpenZFS file is
   copied into the kernel or `lib/`, so the kernel stays BSD-2-Clause.

4. **C is allowed for `zfs.ko` and nowhere else.** `cargo xtask` compiles it with clang for the
   kernel's own targets: freestanding, position-independent, no red zone, general registers only.
   The clang version is part of the module's build identity (MODULES.md §6.2). Clang is a build
   tool, not a dependency under ADR-0002; FreeBSD's base carries it, so a system can still build
   itself ([ADR-0031](0031-self-hosting-toolchain-rustup.md)). Policy checks reject C sources
   outside the two `contrib` directories.

5. **The C does not see a FreeBSD kernel.** Our headers give the portable code the porting
   layer's types (locks, condition variables, task queues, threads, memory, time, statistics),
   implemented in Rust over the kernel's own crates. FreeBSD's operating-system files are
   **adapted, not compiled unchanged**: the file system's semantics (names, permissions, access
   control lists, extended attributes, the `.zfs` directory, the intent log) stay in C as FreeBSD
   wrote them, and what touches vnodes, pages, disks and devices is rewritten against a narrow C
   interface of ours that the Rust side implements. Rust owns vnodes, mounts, pages and disks; C
   owns znodes and everything below them.

   Rejected:

   - **A FreeBSD kernel interface for C**, to compile `module/os/freebsd` unchanged. It would be
     a second compatibility layer of the kind [ADR-0025](0025-graphics-abi-and-native-drivers.md)
     refused for graphics, with FreeBSD's vnode and page structures laid over ours.
   - **The file system layer rewritten in Rust** over the object store. It would have to define
     the portable code's C structures from the outside, and reproduce behavior that
     `zfs(8)` properties and on-disk attributes depend on.
   - **OpenZFS as a user-space server.** The sibling project Cortland runs `libzpool` in a process
     with a file system layer of its own. It fits that microkernel; here it would give up
     FreeBSD's behavior and the performance gate.

6. **The kernel keeps one view of a file.** ZFS caches in its own cache as well as in the vnode's
   pages. The virtual file system gains what FreeBSD's `mappedread` and `update_pages` rest on, so
   that `read`, `write` and `mmap` agree (ADR-0013 decision 5). The cache is sized as FreeBSD's by
   default, gives memory back when the page daemon asks, and memory it frees returns to the
   system.

7. **Vector instructions come after correctness.** The first build compiles the portable C
   implementations of checksums, parity and ciphers, and no assembly. Vectorized ones are added
   under a kernel vector-register section where the performance suite needs them.

8. **The boot loader reads pools with its own code.** `lib/zfs-boot` is Rust, read-only and
   BSD-2-Clause, as [INSTALLER.md](../INSTALLER.md) has it, with FreeBSD's `stand/libsa/zfs` as
   the behavior reference. A ZFS root preloads `zfs.ko` ([MODULES.md](../MODULES.md) step S8).

9. **Unload as FreeBSD's.** `kldunload zfs` answers `EBUSY` while a pool is imported. The module
   context of MODULES.md §5.4 owns what ZFS registers; `pf` will use the same one.

### Stages

Each ends on both architectures.

| Stage | Work | Exit |
|---|---|---|
| **Z0** | Spike: compile the portable code against our headers; try `zfs_vnops_os.c` and `zfs_znode_os.c` against the narrow interface | A count of what the headers and the interface must provide, and of upstream files that would have to change. Decision 5 is confirmed or replaced |
| **Z1** | The porting layer, the disk provider, `/dev/zfs`, `zfs.ko` | Stock `zpool create`, `status`, `scrub`, `export` and `import` work in QEMU; a pool made by FreeBSD 15.1 imports |
| **Z2** | Mounted datasets: the file system layer and the page cache | FreeBSD's `fsx` and `pjdfstest` pass as they do on FreeBSD |
| **Z3** | Snapshots, clones, send and receive, volumes, `.zfs`, access control lists, jails, delegation, encryption | The ZFS tests of FreeBSD's kyua suite triaged as v1.0's were; pools exchanged with FreeBSD 15.1 in both directions |
| **Z4** | ZFS root: `lib/zfs-boot`, the preload | An installed ZFS root boots in QEMU and on the X870E |
| **Z5** | Performance | A ZFS component in the suite, passing [ADR-0014](0014-performance-parity-per-component.md) on both architectures |

## Consequences

- The tree holds a quarter of a million lines of C that the project's rules on `unsafe`, types and
  panics do not reach. It parses on-disk data in the kernel, including disks someone else wrote.
  That is FreeBSD's exposure too.
- The adapted operating-system files are ours to carry: each OpenZFS update is merged into them by
  hand. How many lines that is, Z0 measures.
- A binary distribution must offer the source of the files under the Common Development and
  Distribution License; the repository is that source.
- The porting layer's Rust is an `unsafe` boundary with C, under the usual `// SAFETY:` review.
- Release 2's installer can offer ZFS after Z4, and encrypted ZFS only with `geom_eli` as well.
- If Release 2's userland becomes 16.0 ([RELEASE2.md](../RELEASE2.md) §13), whether 16.0's tools
  work with a 2.4.2 module has to be checked before the import moves.
- DTrace, also under the Common Development and Distribution License, is not decided here.
