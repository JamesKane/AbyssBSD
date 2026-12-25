# FreeBSD Userland Compatibility Contract

Status: built

The kernel is judged by one question: **does unmodified FreeBSD userland run correctly on it?** This
says which interfaces it provides and how that is proven. Deliberate differences are in
[deviations.md](deviations.md).

## 1. Target

| Item | Value |
|---|---|
| Binary target | FreeBSD 15.x-RELEASE `base.txz` for amd64 and arm64 (the tree is pinned to 15.2) |
| Reference source | `../freebsd-src` (16.0-CURRENT). 16-CURRENT syscalls and sysctls are adopted when cheap. The target moves to 16.x after 16.0-RELEASE |
| Why 15.x | A release's ABI is fixed, and a real FreeBSD of the same version is the oracle |
| ABIs | Native ELF64 only: `amd64`, `aarch64`, later `riscv64`. No 32-bit; no `COMPAT_FREEBSD*` calls older than what 15.x libc can make |
| `kern.ostype` (`uname -s`) | `FreeBSD`. Build systems and scripts choose code paths by it (`bsd.compiler.mk`, autotools, CMake, ports' `OPSYS`), so it stays |
| `kern.osrelease`, `kern.osreldate` | The targeted userland's |
| Where AbyssBSD is named | `kern.version` (`uname -v`), the boot banner, `kern.abyss.version`, `kern.ident` (`uname -i`, `ABYSSBSD`), and the kernel file's `what(1)` string (`... ABYSSBSD (AbyssBSD x.y.z)`), so `freebsd-version -k` finds the release |

## 2. Interface surfaces

The ABI is more than the system call table. Each surface has an owner and tests.

### 2.1 System calls

- FreeBSD 15.2's `syscalls.master` has 606 slots, 414 of them live. It is kept in
  `tools/syscallgen/freebsd-15.2.0/`. Only live slots that current libc can reach are implemented.
  The list also says which calls capability mode allows, so it must be the target's.
- `tools/syscallgen` generates `lib/base/abi/src/syscall/generated.rs`, so numbers cannot drift. Edit
  the generator, not the file.
- **Calling convention:**
  - amd64: `syscall`, number in `rax`, arguments in `rdi, rsi, rdx, r10, r8, r9`; errors set CF and
    return errno in `rax`.
  - arm64: `svc #0`, number in `x8`, arguments in `x0..x7`; errors set PSTATE.C and return errno in
    `x0`. A number other than 0 in the `svc` is `SIGILL`.
  - `syscall(2)` and `__syscall(2)` indirection is supported.
- Groups, in the order they were needed: static `/rescue` programs; dynamic multi-user (process,
  credential, file, UNIX socket, kqueue, `thr_*`, `_umtx_op`, `cap_*`, `procctl`, `jail_*`, `kenv`,
  `reboot`, mount, `ptrace`, `posix_openpt`); networking and daemons (INET/INET6 sockets,
  `sendfile`, AIO; `sctp_*` is `ENOSYS`).

### 2.2 Structure layouts

Every structure crossing the boundary (`stat`, `dirent`, `siginfo_t`, `ucontext_t`, `kevent`,
`rusage`, `termios`, `sockaddr_*`, `kinfo_proc`, `kinfo_file`, netlink messages and others) is
`#[repr(C)]` in `lib/base/abi` with size and offset assertions.

`cargo xtask abi-check` checks them against FreeBSD:

1. `lib/base/abi::layout::LAYOUTS` lists each mirrored struct with sizes and offsets from the Rust
   definitions.
2. `abi-check` turns them into C11 `_Static_assert`s on `sizeof`, `_Alignof`, `offsetof` and field
   sizes, for both architectures.
3. The C is compiled with `-fsyntax-only` on the build server against the targeted release's headers
   from each architecture's `base.txz`, whatever the server runs. Nothing runs, so no arm64 machine
   is needed. A mismatch fails CI.

Every `#[repr(C)]` type must be covered
([processes.md §13](../kernel/processes.md#13-abi-checking)).

### 2.3 sysctl

- **Needed to boot:** `kern.osreldate`, `kern.ostype`, `kern.osrelease`, `kern.version`,
  `kern.arandom`, `kern.usrstack`, `kern.ps_strings`, `kern.proc.pathname`, `hw.pagesize`,
  `hw.pagesizes`, `hw.ncpu`, `hw.machine`, `hw.machine_arch`, `kern.smp.cpus`, `vm.overcommit`,
  `kern.hostname`, `kern.maxfiles`, `kern.iov_max`, `kern.ngroups`, `user.*`, `security.bsd.*`.
- **For tools:** `kern.proc.*` (`ps`, `top`, `procstat`), `vm.stats.*`, `kern.cp_times`,
  `kern.boottime`, `kern.geom.*` (subset), `net.*`, `dev.*`, `kern.devname`.
- Fixed OID numbers match FreeBSD's; dynamic nodes are assigned at run time and found with
  `sysctl.name2oid`.

### 2.4 ioctls and devices

| Area | Provided |
|---|---|
| tty, pty | `TIOC*`, window size, controlling terminal, `posix_openpt` to `/dev/pts/N` |
| Console | `/dev/console`, `/dev/ttyv*`, `/dev/ttyu*`, the `vt(4)` ioctls `kbdcontrol`/`vidcontrol` use (subset) |
| Disks | `DIOCGMEDIASIZE`, `DIOCGSECTORSIZE`, `DIOCGIDENT` and what `newfs`, `fsck_ffs`, `gpart show`, `mount` need |
| Standard nodes | `/dev/null`, `zero`, `random`, `urandom`, `full`, `mem`/`kmem` (restricted), `klog`, `devctl`, `fd/*`, `stdin`/`out`/`err` |
| Network | the `SIOC*` ioctls `ifconfig` uses, and netlink |

### 2.5 Process image and runtime

- ELF: FreeBSD brand, `PT_INTERP`, `PT_GNU_STACK`, `PT_GNU_RELRO`, `PT_TLS`, and the
  `NT_FREEBSD_FEATURE_CTL` note.
- The auxiliary vector as FreeBSD builds it
  ([processes.md §6.1](../kernel/processes.md#61-dynamic-executables)).
- **Shared page:** signal trampoline (on amd64 inside the vdso rtld loads as `[vdso]`),
  `vdso_timehands`, and the fxrng generation counter.
- TLS: amd64 `FSBASE` (`sysarch`, `wrfsbase`); arm64 `TPIDR_EL0`.
- Signal frames exactly as in `sys/<arch>/include/{signal,ucontext,frame}.h`.
- Threads: `thr_new` and the `_umtx_op` operations `libthr` uses.

## 3. Verification

| Layer | Method |
|---|---|
| Struct layout | `cargo xtask abi-check` |
| Syscall numbering | Generated from the target's `syscalls.master`; the unit tier fails if the table differs from what the generator makes |
| Behavior | FreeBSD's own test suite (`kyua`, `/usr/tests`) on AbyssBSD, per case against FreeBSD's results |
| Differential | `tests/diff/`: the same program and inputs on AbyssBSD and FreeBSD; output, exit status and `ktrace` traces compared, with known nondeterminism normalized |
| Boot | Scripted boots to `/rescue/sh`, single-user and multi-user `login:` |
| Real world | `pkg install`, and building AbyssBSD on AbyssBSD |

Procedures: [build-and-test.md](../dev/build-and-test.md).

## 4. Policy

- **FreeBSD semantics win**, including errno choices and edge cases, unless doing so is a security
  defect. Each deliberate deviation is listed in [deviations.md](deviations.md).
- **No silent stubs.** An unimplemented syscall, ioctl or sysctl returns the documented errno
  (`ENOSYS`, `ENOTTY`, `ENOENT`) and logs once with the caller's name. A stub that falsely reports
  success needs a tracking issue.
- **Additive extensions** go under `kern.abyss.*` or new system call numbers in a range above
  FreeBSD's table. FreeBSD numbers are never repurposed.

## 5. Supported subsystems

The release criterion ("at least 90% of the kyua suite passes for supported subsystems, and every
failure is triaged") means:

- **A subsystem is unsupported only if a document already excludes it:** the non-goals or scope in
  [vision.md](vision.md), or a row of [deviations.md](deviations.md). A failing test is never a
  reason to call its subject unsupported. A subject not written yet is supported, and its failures
  are fixed or listed with a reason and date.
- Unsupported parts are written down by directory, program or case in `tests/kyua/unsupported.txt`,
  each with what excludes it. It lists security event auditing, GEOM classes outside the mesh,
  writing BSD disklabels, netgraph, ZFS, UFS1, FreeBSD's C kernel test modules, and parts of `pf`
  (ALTQ, divert, pflow, pfsync, dummynet, SCTP).
- **Everything else is supported** and one rate covers it: of the cases FreeBSD passes outside that
  list, how many pass here. `cargo xtask kyua` prints it and fails below 90%. The `kern/`,
  `lib/libc/`, `bin/` and `usr.bin/` areas each require 95%, with no unlisted failure
  ([processes.md §14](../kernel/processes.md#14-testing)).
- **Triaged** means each case FreeBSD passes that does not pass here is unsupported, listed with its
  reason in `tests/kyua/known-failures.txt`, or fixed. At a release exit no failure is left outside
  those.

Open: OpenZFS is built, but the ZFS entries are still in `unsupported.txt`.
