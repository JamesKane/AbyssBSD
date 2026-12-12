# ADR-0037: Modules are linked against the kernel's symbols

- Status: Accepted (the owner, 2026-12-12)
- Date: 2026-12-12

## Context

[ADR-0021](0021-driver-selection-and-modules.md) decision 3 has a module import no kernel symbols:
it calls the kernel through `kapi` traits, and decision 5 makes drivers written against them. The
GPU drivers were written against the kernel crates instead.
[ADR-0036](0036-release-2-loadable-modules.md) asked for a spike before building either way.

The spike (`spikes/boundary/README.md`, branch `spike/boundary`) linked `panthor`, unchanged, as a module with 78 undefined
symbols. Today's kernel (rustc's fat LTO) deletes many of them. Two ways of keeping them were
measured:

- **The linker does the LTO** (`-C linker-plugin-lto`) and is told the names: all 78 resolve, but the
  x86_64 kernel is 2.2% slower than today's on suite `p4`, and `syscall.getpid` fails the gate
  (1.050 of FreeBSD).
- **`#[used]` tables in the kernel crates**, with the build unchanged: 69 of 73 resolve, and the kernel
  performs as today's does on `p4` (geometric mean 1.002; every component passes).

## Decision

Replaces ADR-0021 decisions 3 and 5.

1. **A module imports kernel symbols by name.** It is still a position-independent image built with
   the kernel; the loader applies `RELATIVE`, `JUMP_SLOT` and `GLOB_DAT` relocations.
2. **Each kernel crate lists what modules may import from it** in a `#[used]` table. The build stays
   as it is, rustc's fat LTO included. `cargo xtask` fails the build when a module imports a symbol
   the kernel lacks. There is still no stable ABI and no third-party module.
3. **The linker does not do the LTO.** It was measured and fails the gate
   ([ADR-0014](0014-performance-parity-per-component.md)).
4. A module still holds no second copy of kernel state: xtask checks that a module defines no
   symbol of a crate that has statics, other than generic code instantiated for the module's types.

The build identity of ADR-0021 decision 4 is unchanged; the layout table is no longer needed for
types the two sides compile from the same build.

## Consequences

- Drivers move into modules with no change to their own source, and `sys/drm/kapi` and
  `sys/bus/kapi` are not written. ZFS's porting layer and `pf` call kernel crates directly.
- The tables are maintenance: a change to a module can need a new line in a kernel crate. Private
  items are named in their own crate, and a `Drop` implementation a module calls is `#[inline]`
  and calls a method that is named, as it cannot be.
- **A name is not enough.** Fat LTO may change the calling convention of a local function, or the
  layout of a local static, whose address never escapes; it had done so to most `Arc::drop_slow`s
  the spike resolved. A local symbol is exported only if a `#[used]` table holds it.
- **Private standard-library functions** cannot be named. `Arc::drop_slow` and the out-of-memory
  handler get **stand-ins**, kernel functions with the same signature and effect. `RawVec::grow_one`
  is exported as it is, since it writes its one argument; where function merging has folded it into
  an identical instantiation, a kernel *witness* function calls it and xtask reads the survivor from
  the kernel's relocations (`--emit-relocs`).
- The loader looks symbols up, so the kernel carries a table of the exported names: those its
  build's modules import.
- A debug build's module also has absolute 64-bit relocations against kernel functions, which the
  loader applies with the three of decision 1.
