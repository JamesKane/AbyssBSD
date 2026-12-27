# Engineering Standards

Status: reference

The rules for code in this repository.

## 1. Language and toolchain

- **Languages:** the kernel, loader, modules and build tools are Rust, and these rules apply to them.
  **Swift is approved for userland applications** anywhere in the tree (SwiftPM, Swift 6.4, the rules
  of `desktop/otorongo/CLAUDE.md`: swift-testing, tests under a second, green on Linux and FreeBSD,
  formats parsed as bytes). Swift dependencies are listed in `desktop/otorongo/LICENSES.md` before
  they are added. `desktop/otorongo/` is Otorongo, a separate project held as a git submodule, with
  its own licence and its own `CLAUDE.md`, which governs it; `installer/` is ours, built over its
  packages. Where rules differ, the stricter wins.
- **Rust edition 2024 on a pinned stable toolchain** (`rust-toolchain.toml`). No nightly features.
  The pin moves deliberately, in its own commit. Allowing a nightly feature needs a written
  justification.
- **Built-in targets only:** no custom target JSON, no `-Zbuild-std`. Target limits are met with
  linker scripts and `-C` flags set by `xtask`. This is why the kernel has no stack canaries or
  branch protection ([hardening.md §4](../kernel/hardening.md#4-compiler-protections)).

  | Role | AMD64 | ARM64 | RV64 |
  |---|---|---|---|
  | Loader | `x86_64-unknown-uefi` | `aarch64-unknown-uefi` | `riscv64imac-unknown-none-elf` |
  | Kernel | `x86_64-unknown-none` | `aarch64-unknown-none-softfloat` | `riscv64imac-unknown-none-elf` |
  | Host tests | host triple | host triple | host triple |

  Rust has no UEFI target for RV64 with a prebuilt `core`: the loader is linked as a position-independent
  ELF, and `xtask/src/pe.rs` makes the PE image of it.

- Profiles: `panic = "abort"`. Debug builds are `opt-level = 1`, the kernel crate and module crates
  `2`. Release builds use fat LTO and one codegen unit and keep symbols (stripped at install).
- The kernel is built soft-float: FP/SIMD state belongs to user programs, saved and restored by the
  architecture layer.

## 2. Dependency policy

- **Kernel and loader:** `core`, `alloc` and the toolchain's `compiler_builtins` only.
- **Host tooling** (`xtask`, `tools/*`, tests): may use `std`.
- **Nothing from crates.io, any registry or git**, including build and dev dependencies. Every
  dependency is a `path =` inside the workspace; `cargo xtask check` rejects anything else.
- What would normally be imported (bitflags, registers, collections, CRC, hashing, ELF/GPT/FAT
  parsing, a test harness, argument parsing) is written here as small tested crates.

## 3. Types

### 3.1 Make illegal states unrepresentable

```rust
pub enum VnodeKind {
    Regular(RegularData),
    Directory(DirData),
    Symlink(SymlinkTarget),
    CharDevice(DeviceRef),
    Fifo(FifoRef),
    Socket(SocketRef),
}
```

not a `kind: u8` beside optional fields.

### 3.2 Newtypes for every unit and address space

`PhysAddr`, `VirtAddr`, `UserAddr`, `Pfn`, `Lba`, `ByteCount`, `Pid`, `Tid`, `Uid`, `Gid`, `Fd`,
`IrqNumber`, `CpuId`, `Nanoseconds`. Arithmetic exists only where it means something
(`VirtAddr + ByteCount`, never `PhysAddr + VirtAddr`). Conversions between address spaces are
explicit functions.

### 3.3 Typestate for lifecycles

```rust
impl Nvme<Reset>      { pub fn configure(self, cfg: &Config) -> Result<Nvme<Configured>, Error> }
impl Nvme<Configured> { pub fn enable(self) -> Result<Nvme<Ready>, Error> }
impl Nvme<Ready>      { pub fn submit(&self, cmd: Command) -> Result<Completion, Error> }
```

For device bring-up, CPU start, page-table construction, socket state machines and process
lifecycle.

### 3.4 Errors are values

- System call paths return `Result<T, Errno>`; `Errno` has FreeBSD's values.
- Subsystems have their own error enums, converted explicitly with `From`, never `as i32`.
- **No panics on untrusted input** (user space, disk, network, firmware, devices). Parsing returns
  `Result`. `unwrap`/`expect` only on invariants the code itself established, with a comment saying
  why.
- A panic means a kernel bug.

### 3.5 Ownership mirrors resource lifetime

Owned handles release in `Drop`. Reference counts avoid hidden allocation.

### 3.6 Allocation is fallible

Use `try_new`, `try_reserve` and fallible allocation. Infallible `alloc` APIs that abort on
out-of-memory are not used in kernel crates outside early boot and init code. This is a review rule:
no lint enforces it.

## 4. `unsafe` policy

1. `unsafe_op_in_unsafe_fn` is denied. Crates that do not need `unsafe` use
   `#![forbid(unsafe_code)]`: the default for driver crates and pure crates (under `lib/`, only
   `lib/base/regs`, `plain`, `export` and `ktest` contain `unsafe`).
2. Every `unsafe` block has a `// SAFETY:` comment stating the invariant relied on
   (`undocumented_unsafe_blocks` is denied).
3. Every `unsafe fn` documents its contract under `# Safety`.
4. `unsafe` sits behind safe abstractions in `arch/*`, `lib/base/regs`, `sys/vm`, `sys/sync` and the
   intrusive collections. Inline assembly only in `arch/*`.
5. Changes that add or modify `unsafe` need a second reviewer (or a written self-review), and Miri
   where the code is host-testable.
6. `cargo xtask unsafe-report` counts `unsafe` per crate; the count should fall relative to code
   size.
7. Every file with `unsafe` has a section in [unsafe-review.md](unsafe-review.md) and a digest in
   `unsafe-review.tsv`. `cargo xtask check` fails when code and digest differ: review again, update
   the section, and record with `cargo xtask unsafe-review --record`.

## 5. Concurrency

- Lock order is declared per lock class and checked by the witness in debug builds
  ([architecture.md §5.1](../overview/architecture.md#51-synchronization)).
- Interrupt-context code cannot sleep; context tokens enforce it.
- Atomics use the weakest correct `Ordering`, each non-`SeqCst` choice commented. Review concurrent
  code against ARM64's weak memory model; x86's ordering is no excuse.
- Per-CPU data is reached through guards that keep the thread on its CPU.
- Nothing outside the scheduler names `sched::Current` or keeps `sched::current()`
  (`cargo xtask check`).

## 6. Style

- `rustfmt` with the checked-in `rustfmt.toml`; `clippy -D warnings` for host crates and every
  kernel, loader and module target, with and without `ktest`.
- No `as` casts between integer types in new code; use `From`/`TryFrom` or `lib/base/abi` helpers.
- Public items are documented. Each module opens with its role and, where relevant, the FreeBSD files
  it reimplements (`//! Behavior reference: sys/kern/kern_umtx.c`).
- Limit generics on hot paths where they bloat code; use `&dyn Trait` for driver interfaces that are
  not performance-critical.
- Spell out acronyms such as KMS, DRM and CRTC in comments and documents; identifiers keep their
  names.
- `cargo xtask check` also requires an SPDX header as each source file's first line, and ABI
  layout coverage.

## 7. Clean implementation and licensing

- The project is **BSD-2-Clause**, with SPDX headers in every file. MIT- and ISC-licensed sources may
  be used as BSD ones: derived files carry `SPDX-License-Identifier: MIT` or `ISC`, keep the original
  copyright notice, and list the AbyssBSD Project's after it.
- **FreeBSD is a behavioral reference**: read it for semantics, ABI layouts and hardware quirks; do
  not transliterate it. ABI numbers, layouts and constants are interfaces and are reproduced exactly.
- Hardware knowledge comes from vendor specifications first (UEFI, ACPI, PCIe, NVMe, AHCI, xHCI,
  VIRTIO, Arm ARM, Intel SDM, AMD APM, GIC, SBSA/BSA, RISC-V); FreeBSD drivers for errata.
- **Never consult GPL-licensed code** (Linux, GPL ACPICA), anywhere in the repository. Drivers with no
  FreeBSD counterpart are written from clean-room specifications.

## 8. Version control and upstream

- Trunk-based development on `main`.
- Commit subjects are scoped by area (`vm: ...`, `arch/aarch64: ...`, `fs/ufs2: ...`).
- `main` builds for both architectures and passes the fast test tier. A change that builds on only
  one is not mergeable.
- **Upstream submissions** (FreeBSD, Mesa, libdrm, FFmpeg): `Signed-off-by` is the human author's
  only, never an assistant's. Read the project's policy on AI assistance first and follow it, and run
  its style checks (FreeBSD's `checkstyle9`). Never send GPL-derived code.

## 9. Working rules

- **A test that has never failed has not been shown to test anything.** Break the code on purpose and
  watch the suite notice before relying on a test. A defence's test sets up the state the attack
  needs, not only the call the attack makes.
- **A model of the work is not the work.** Run the thing: an install that reports success is not an
  install that boots, and a probe needs a positive control before its negative is believed.
