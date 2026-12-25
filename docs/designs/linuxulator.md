# Linuxulator (Linux ABI personality)

Status: designed, not built

Runs unmodified 64-bit Linux binaries on `x86_64` and `aarch64` (later `riscv64`): an in-kernel Linux ELF64
personality modelled on FreeBSD's, in safe Rust, translating onto existing subsystems. Native FreeBSD processes
pay nothing on the syscall, VFS and signal paths.

`execve` recognizes a Linux ELF brand, switches the process to `Linux64`, gives it a VFS `altroot`
(`/compat/linux`) and a small vDSO, and translates at the syscall boundary onto `Process`, `UserThread`,
`sys/vfs`, `sys/umtx`, `sys/event`, sockets, netlink and `sys/drm`. Behaviour references: FreeBSD's
`sys/compat/linux/`, `sys/{amd64,arm64}/linux/`, `sys/compat/{linprocfs,linsysfs,lindebugfs}/`.

---

## 1. Goals and non-goals

### 1.1 Goals

| # | Goal |
|---|---|
| G1 | Unmodified 64-bit Linux binaries run on both ISAs: static musl/glibc tools, dynamic glibc userland under `/compat/linux`, Python, Go, Rust, Node, JVM, Wayland/Mesa clients |
| G2 | Native syscall dispatch, `namei`, `fork` and signal delivery stay within the 2% bound ([performance](../dev/performance.md)) |
| G3 | Translate, do not duplicate: futex on `sys/umtx`, `epoll` on `kqueue`, existing `eventfd`/`timerfd`/`inotify`/netlink, path redirection by `altroot` |
| G4 | Clean-room BSD-licensed Rust; FreeBSD and public Linux UAPI are the references; no GPL source ([licence rule](../dev/engineering.md)) |
| G5 | Generated syscall tables and host-checked `#[repr(C)]` layouts, as for `lib/base/abi` |
| G6 | Compile-time feature `linux64` ([module model](../drivers/modules.md)) |

### 1.2 Non-goals

| Excluded | Detail |
|---|---|
| 32-bit Linux (i386, arm32) | AbyssBSD is 64-bit only ([compatibility](../overview/compatibility.md)): no 32-bit tables, ioctl thunks or `PCB_32BIT` paths |
| LinuxKPI and Linux drivers | Userspace ABI only; drivers stay native Rust |
| Namespaces, cgroups v2, full `seccomp-bpf` JIT, `io_uring` | Not in the first version. Jails give isolation. Unsupported `clone`/`clone3` flags return `EINVAL` and log once |
| `linux_common.ko`, `linux64.ko` | Linked statically and reported as built in. See §13.2 |
| Silent stubs | Unimplemented syscalls return `-ENOSYS` and log once (`crate::firstuse`) |

---

## 2. Principles

1. **Personality is a typed value.** Each `Process` has an `Abi` enum, the counterpart of `p_sysent`. ABI
   behaviour branches only at defined seams (syscall entry/exit, `execve`, signals, traps, core dumps), never
   inside `sys/vm`, `sys/vfs` or `sys/tcp`.
2. **The native path stays cheap.** The check is one enum tag test. Native processes never touch Linux state and
   have no `altroot`.
3. **ABI definitions in `lib/linux-abi`** (no `unsafe`, host-tested); kernel glue in `kernel/src/linux/`.
4. **Call native subroutines** in `kernel/src/{proc,exec,fs,syscall,net,umtx,event}.rs`, as FreeBSD calls
   `kern_*`. Do not duplicate validation, locking or accounting.
5. **Both ISAs from the start.** Tables differ (`x86_64` keeps `open`, `fork`, `poll`; `aarch64` uses
   `asm-generic`), as do `stat`, signal frames and registers. CI builds and tests both.

---

## 3. Overview & Crates

```
 userland          Linux ELF64 binaries (glibc / musl under /compat/linux)
 boundary          syscall / svc #0 · Linux vDSO · signal frames · /proc, /sys, /dev/dri
 kernel/src/linux  dispatch · LinuxProcData · clone · futex · epoll · signal · socket · netlink · ioctl · vdso
 kernel shared     exec.rs · shared_page.rs · fs/{eventfd,inotify,shm,pseudofs}.rs · netlink · prison · timers
 native engines    sys/vfs (+ altroot) · sys/umtx · sys/event · sys/socket · sys/drm
 lib/linux-abi     syscall tables · #[repr(C)] structs · errno/signal/flag/ioctl translators
 tools/syscallgen  reads freebsd-src/sys/{amd64,arm64}/linux/syscalls.master
```

| Crate / module | Contents | Tested | `unsafe` |
|---|---|---|---|
| `lib/linux-abi` | Syscall tables for both ISAs; `stat`, `statx`, `sigaction`, `siginfo`, `ucontext`, `epoll_event`, `clone_args`, `termios`, `sockaddr`, `rusage`, …; errno/signal/flag converters; `_IOC` decoder | host, `abi-check` | forbidden |
| `tools/syscallgen` (extended) | `--abi linux-x86_64` and `linux-aarch64` | host, CI `--check` | forbidden |
| `sys/vfs` (extended) | `altroot` fallback in `namei.rs`; `pseudofs` helper | host, kernel | none added |
| `kernel/src/linux/` | Dispatch, emulation state, `clone`, `futex`, `epoll`, `signal`, `file`, `mmap`, `socket`, `netlink`, `ioctl`, `vdso`, `mib` | `#[ktest]`, QEMU | minimal (uaccess, sigframe) |
| `kernel/src/fs/{linprocfs,linsysfs,lindebugfs}.rs` | Pseudo-filesystems | kernel, QEMU | none |
| `arch/{x86_64,aarch64}` (extended) | Register fetch and return, `rt_sigframe`, embedded vDSO | QEMU, both | arch boundary |

---

## 4. ABI Personality & Process Lifecycle

### 4.1 `Abi` personality on `Process`

`Process` (`kernel/src/proc.rs`) and `UserThread` (`kernel/src/uthread.rs`) hold typed data where FreeBSD has
`p_sysent`, `p_emuldata` and `td_emuldata`:

```rust
pub(crate) enum Abi {
    FreeBsd64,
    #[cfg(feature = "linux64")]
    Linux64(Arc<LinuxProcData>),
}

pub(crate) struct LinuxProcData {
    state: Mutex<LinuxProcState>, // persona, ptrace_flags, oom_score_adj, so_timestamp*
    flags: AtomicU32,             // one-shot warning latches (requeue, epoll, futex_pi)
    // arch-specific state (e.g., x86_64 PKRU init state)
}

pub(crate) struct LinuxThreadData {
    pub(crate) em_tid: i32,                  // == p_pid for main thread, td_tid for siblings
    pub(crate) child_set_tid: Option<u64>,   // written in schedtail on first run
    pub(crate) child_clear_tid: Option<u64>, // zeroed + futex_wake(1) on thread exit
    pub(crate) robust_list: Option<u64>,     // walked on thread exit for dead owner cleanup
}
```

### 4.2 ELF branding and `execve` transitions

`kernel/src/exec.rs` requires `ELFOSABI_FREEBSD` today. It becomes a brand table checked in order:

| Brand | Match |
|---|---|
| FreeBSD ELF64 | `ELFOSABI_FREEBSD` or an `NT_FREEBSD_ABI_TAG` note |
| Linux ELF64 (`linux64`) | `ELFOSABI_LINUX`; or `ELFOSABI_NONE` with a GNU `NT_GNU_ABI_TAG` (Linux) or `PT_INTERP` of `/lib64/ld-linux-x86-64.so.2`, `/lib/ld-linux-aarch64.so.1`, `/lib/ld-musl-x86_64.so.1`, `/lib/ld-musl-aarch64.so.1` |

Transitions follow `linux_on_exec` and `linux_common_execve`:

| Transition | Action |
|---|---|
| FreeBSD → Linux | Allocate both Linux structs (`em_tid = pid`); set `altroot` to `compat.linux.emul_path`; map the vDSO; add Linux `AT_*` auxv; cap unlimited soft `RLIMIT_NOFILE` at 1024 and `RLIMIT_STACK` at 8 MiB (`compat.linux.default_{openfiles,stacksize}`), so programs that loop to `RLIMIT_NOFILE` do not stall |
| Linux → Linux | Reset `persona`, `oom_score_adj`, `em_tid`, `child_*_tid`, `robust_list`; keep `altroot` |
| Linux → FreeBSD | Clear `altroot`; drop Linux data |

### 4.3 `fork`, `vfork`, `clone`, and `clone3`

As `linux_fork.c`, two paths:

- **Process (`CLONE_THREAD` clear):** `Process::fork` with `CLONE_VM` (shared address space), `CLONE_FILES`,
  `CLONE_FS`, `CLONE_SIGHAND`, `CLONE_VFORK`, `CLONE_PARENT` and a translated `exit_signal`. Copies process data,
  new thread data (`em_tid = child.pid`), applies `stack` and `CLONE_SETTLS` (`FSBASE` or `TPIDR_EL0`), handles
  `CLONE_PARENT_SETTID`.
- **Thread (`CLONE_THREAD` set):** needs a non-null user stack; creates a native `UserThread`, sets TLS and
  stack, returns `em_tid = tid`.
- **First run:** write `em_tid` to `child_set_tid`.
- **Thread exit:** walk `robust_list` (set `FUTEX_OWNER_DIED`, wake); then write 0 to `child_clear_tid` and
  `futex_wake(addr, 1)`, so `pthread_join` wakes.

---

## 5. Syscall Dispatch, Calling Convention & Errno

### 5.1 Dispatch without penalizing native processes

`kernel/src/syscall/mod.rs` branches on `Abi`. `FreeBsd64` uses the existing `SYSENT`. `Linux64` goes to
`kernel/src/linux/syscall.rs`, which decodes with Linux's convention, indexes
`linux_abi::syscall::SYSENT[nr]` and returns in Linux's convention.

### 5.2 Calling convention differences

| Aspect | FreeBSD 64-bit | Linux 64-bit |
|---|---|---|
| `x86_64` entry | `syscall`: `rax`; `rdi, rsi, rdx, r10, r8, r9` | Same |
| `x86_64` return | `rax` value (CF=0) or `+errno` (CF=1); `rcx`/`r11` clobbered | `rax` value or `-errno` (`-4095..-1`); CF unused; all registers but `rcx`/`r11` preserved |
| `aarch64` entry | `svc #0`: `x8`; `x0..x7` | `svc #0`: `x8`; `x0..x5` |
| `aarch64` return | `x0` value (C=0) or `+errno` (C=1); `x1` written | `x0` value or `-errno`; C unused; `x1..x7` preserved |
| `ERESTART` | Rewind PC by the instruction length (2 or 4) | Same; `x86_64` restores `orig_rax` |

### 5.3 Code generation & errno translation

- `tools/syscallgen` reads the two `syscalls.master` files and emits
  `lib/linux-abi/src/syscall/{x86_64,aarch64}.rs`; `syscallgen --check` runs in CI.
- `lib/linux-abi::errno` has `bsd_to_linux` (negative Linux errno) and `linux_to_bsd` over `const` tables. Tests
  require every live FreeBSD `Errno` to map to a non-zero Linux one.
- Unimplemented calls return `ENOSYS` (`-38`) and log once per `(process, syscall)`.

---

## 6. Path Resolution: VFS Altroot

The design follows FreeBSD's `pwd_altroot`, in `sys/vfs/src/namei.rs`:

- `Process` gains `altroot: Option<VnodeUse>` beside `cwd` and `root` (`None` for FreeBSD processes).
- For an absolute path (not `AT_FDCWD`-relative, no `AT_BENEATH` or `NO_ALTROOT`) with an `altroot`:
  1. Look up from `altroot`.
  2. Success, or any error but `ENOENT` (`EACCES`, `ENOTDIR`, `ELOOP`), is final.
  3. On `ENOENT`, look up from `root`. For creation (`O_CREAT`, `mkdir`, `mknod`), create in the real root unless
     the parent exists under `altroot`.
- An absolute symlink met under `altroot` follows the same rule, so links stay inside `/compat/linux` while
  `/etc/resolv.conf` and `/tmp` fall back to the host.
- Native cost: one branch on absolute lookups.

---

## 7. vDSO & Shared Page

The vDSO builds on `kernel/src/shared_page.rs` (`abi::vdso::Timekeep`, four lockless `Timehands` slots).

1. A freestanding `linux-vdso.so.1` per ISA, in `arch/*/linux_vdso/`, included with `include_bytes!`:

| ISA | Symbols |
|---|---|
| `x86_64` | `__vdso_clock_gettime`, `__vdso_gettimeofday`, `__vdso_time`, `__vdso_getcpu`, the trampoline `linux_rt_sigcode` |
| `aarch64` | `__kernel_clock_gettime`, `__kernel_gettimeofday`, `__kernel_clock_getres`, `__kernel_rt_sigreturn` |

2. At boot it is copied into a read-only VM object, `R_*_RELATIVE` relocations applied, and
   `kern_timekeep_base` pointed at the shared page's `Timekeep`.
3. `execve` maps the shared page (read-only) and the vDSO (read-execute) and sets `AT_SYSINFO_EHDR`.
4. Optional legacy `vsyscall` page at `0xffffffffff600000`: a fault at one of its three 1024-byte slots
   (`gettimeofday`, `time`, `getcpu`) pops the return address and calls the handler (FreeBSD's `linux_vsyscall`).

---

## 8. Signals & Signal Frames

Linux differs in signal numbers (`SIGUSR1/2`, `SIGCHLD`, `SIGCONT`, `SIGSTOP`, `SIGTSTP`, `SIGURG`, `SIGIO`,
`SIGSYS`, realtime 32–64), `sigset_t` width (64 vs. 128 bits), `SA_*` flags, `siginfo_t`, `si_code` and frames.

- **Translation (`lib/linux-abi::signal`):** `linux_to_bsd_sig`, `bsd_to_linux_sig`, sigset and `sigaction`
  converters, `bsd_to_linux_siginfo`. glibc and musl reserve 32–34.
- **Delivery:** `kernel/src/signal/` builds the frame by `proc.abi()`.

| ISA | Linux `rt_sigframe` | Registers |
|---|---|---|
| `x86_64` | `pretcode` (`sa_restorer` or vDSO), `l_ucontext` with `l_sigcontext`, XSAVE area, `l_siginfo` | `rdi, rsi, rdx` = signal, `&si`, `&uc` |
| `aarch64` | `l_siginfo`, `l_ucontext` with `fpsimd_context`, optional `esr_context` | `x0..x2`, `x29`, `sp`, `lr = __kernel_rt_sigreturn` |

`rt_sigreturn` validates and restores registers, FP state and mask, and returns `EJUSTRETURN` so the exit path
leaves `rax`/`x0` alone.

---

## 9. Synchronization, Events & Special Descriptors

| Linux interface | Backing | Notes |
|---|---|---|
| `futex` (`WAIT`, `WAKE`, `*_BITSET`, `REQUEUE`, `CMP_REQUEUE`, `WAKE_OP`, PI lock/unlock/trylock, robust lists) | `sys/umtx` (`wait.rs`, `pi.rs`, `robust.rs`) | Same `UmtxKey` (private or VM object + offset) and queues as `_umtx_op`. `FUTEX_CLOCK_REALTIME` and monotonic map to umtx timeout clocks |
| `epoll_*` | `kqueue` | An epoll fd is a kqueue. `IN`/`OUT` → `EVFILT_READ`/`WRITE`; `ET` → `EV_CLEAR`; `ONESHOT` → `EV_DISPATCH`; `data` in `udata`/`ext[0]`. `epoll_event` is packed on `x86_64`, aligned on `aarch64` |
| `eventfd`, `eventfd2` | `kernel/src/fs/eventfd.rs` | Translate `EFD_*` |
| `timerfd_*` | `kernel/src/timers.rs` | Translate clock IDs (including `CLOCK_BOOTTIME`) and `TFD_*` |
| `signalfd`, `signalfd4` | File over `EVFILT_SIGNAL`, or a `SignalFd` | `read` returns `signalfd_siginfo` |
| `inotify_*` | `kernel/src/fs/inotify.rs`, `sys/vfs/src/inotify.rs` | Translate `IN_*` |
| `memfd_create`, `/dev/shm` | `kernel/src/fs/shm.rs` | `SHM_ANON` objects with Linux seals; tmpfs on `/dev/shm` |
| `pidfd_open`, `pidfd_send_signal` | `ProcDesc` | FreeBSD process descriptors |

---

## 10. Networking, Netlink & Ioctl / Device Translation

### 10.1 Sockets & Netlink

- **Sockets (`linux/socket.rs`):** translate address families (`AF_INET6` 10 vs. 28; `AF_NETLINK` 16 vs. 38),
  `SOCK_*`, `MSG_*`, socket options (`SOL`, `SO`, `IP`, `IPV6`, `TCP`) and ancillary data (`SCM_RIGHTS`,
  `SCM_CREDENTIALS` ↔ `SCM_CREDS2`, `SO_TIMESTAMP*`), then call the native socket code.
- **Netlink (`linux/netlink.rs`):** the native engine (`kernel/src/net/netlink.rs`) with a translation hook for
  `rtnetlink` families (`rtmsg`, `ifaddrmsg`, `ndmsg`, `ifinfomsg`), interface flags and `NLMSG_ERROR` errnos,
  as FreeBSD's `linux_netlink.c`.

### 10.2 Ioctls & Device Numbering

Linux's `_IOC` layout differs from FreeBSD's. `linux/ioctl.rs` decodes the request and dispatches by range
through a typed table:

| Range | Handling |
|---|---|
| TTY (`0x5400..=0x54FF`) | `TCGETS`/`TCSETS*` (keeps `VSTATUS` if `compat.linux.preserve_vstatus=1`), `TIOCGWINSZ`, `TIOCGPGRP`/`SPGRP`, `TIOCGPTN`, `TIOCSPTLCK`, `FIONREAD`, `FIONBIO` |
| Sockets (`0x8900..=0x89FF`) | `SIOCGIFCONF`, `IFFLAGS`, `IFADDR`, `IFHWADDR`, `IFINDEX`, `IFMTU`; interface names as FreeBSD gives them, or mapped if configured |
| DRM (Direct Rendering Manager; type `'d'`) | Convert `_IOC` encoding and forward to `sys/drm`; numbers and structs are identical ([graphics](../graphics/overview.md)) |
| evdev (type `'E'`) | Forward to `sys/evdev` |

`stat` reports Linux major/minor numbers, which glibc, `libdrm` and Mesa inspect:

| Path | Number |
|---|---|
| `pts/N` | 136:N |
| `dri/cardN`, `renderDN` | 226:N |
| `null`, `zero` | 1:3, 1:5 |
| `random`, `urandom` | 1:8, 1:9 |
| `tty`, `ptmx` | 5:0, 5:2 |

---

## 11. Pseudo-filesystems & Jails

- **`pseudofs` helper:** a read-only virtual tree over `VnodeOps` (like `pseudofs(9)`): static and per-PID
  directories, symlinks, generated files.
- **`linprocfs`** (`/compat/linux/proc`): `cpuinfo`, `meminfo`, `uptime`, `loadavg`, `stat`, `version`, `mounts`,
  `filesystems`, `cmdline`, `sys/kernel/{osrelease,ostype,pid_max,random/uuid}`; per process (`<pid>`, `self`):
  `exe`, `cmdline`, `environ`, `status`, `stat`, `statm`, `maps`, `auxv`, `limits`, `cwd`, `root`, `fd/`,
  `fdinfo/`, `task/`, `oom_score_adj`, `mountinfo`.
- **`linsysfs`** (`/compat/linux/sys`): `devices/system/cpu/{online,possible,present,cpuN/topology}`,
  `class/drm/cardN/device/{vendor,device,subsystem_vendor,subsystem_device,uevent}` (Mesa and Vulkan discovery),
  `class/net/<if>`, `bus/pci/devices`.
- **`lindebugfs`** (optional, `sys/kernel/debug`): a stub tree.
- **Jails:** each has `LinuxPrisonData` (`osname="Linux"`, `osrelease="6.x.y"`, `oss_version`), shown by
  `compat.linux.*`, `uname` and `/proc/sys/kernel/osrelease`.

---

## 12. Verification, Testing & Performance

| Layer | Method |
|---|---|
| Layouts | `abi-check` extended to `lib/linux-abi` against Linux UAPI / FreeBSD headers, both ISAs |
| Tables and translators | Host tests (errno bijection, signals, `_IOC` round trips, flags); `syscallgen --check` |
| `altroot`, `pseudofs` | Host tests in `sys/vfs`: hits, fallbacks, symlinks, `O_CREAT`, native `None` |
| `#[ktest]` | Linux data lifecycle, futex wait/wake/requeue/PI, epoll, vDSO relocation |
| Workloads | musl and glibc binaries, LTP subsets, Go/Rust/Python scripts in QEMU on both ISAs, compared with FreeBSD 15.1's Linuxulator |
| Performance | P4/P5/P7 suites with `linux64` on: at most 2% (target 0%) change for native processes |

---

## 13. Phasing & Open Questions

### 13.1 Rollout

| Stage | Work | Exit criterion |
|---|---|---|
| L1 | Personality seam, `linux-abi` and `syscallgen`, brand, `altroot`, minimal calls (`write`, `exit_group`, `brk`, `mmap`, `arch_prctl`/`set_tid_address`, `clock_gettime`, `uname`) | Static musl hello and busybox on both ISAs in QEMU |
| L2 | Dynamic loader, vDSO, threads, futex, signals | A glibc shell and a pthread/futex/signal stress suite pass on both |
| L3 | epoll, `eventfd`/`timerfd`/`signalfd`/`inotify`, sockets and rtnetlink, TTY ioctls, `linprocfs`, `linsysfs` | Linux `curl`, `python3` and a Go HTTP server run |
| L4 | DRM and evdev ioctls, `/sys/class/drm`, dma-buf, memfd, Wayland socket interop | A Linux Wayland/Mesa client (`kmscube`, `vkcube`, `foot`) renders on the native compositor |

### 13.2 Open questions

1. Is `linux64` on by default after L2, or opt-in per platform crate? Should it become a
   [loadable module](../drivers/modules.md)?
2. Reported `compat.linux.osrelease`: newer glibc, Go and Rust gate `clone3`, `statx`, `rseq`, `faccessat2`,
   `openat2` on it. `6.6.0` (LTS) matches current distributions and bounds the syscall set.
3. `rseq`: keep `-ENOSYS` (glibc 2.35+ falls back) or implement minimal registration in L2?
4. Expose FreeBSD interface names (FreeBSD's default) or `ethN` aliases?
5. Build the vDSO from Rust and minimal assembly in `xtask`/`build.rs` with the pinned toolchain, avoiding a C
   cross-compiler ([engineering](../dev/engineering.md))?
