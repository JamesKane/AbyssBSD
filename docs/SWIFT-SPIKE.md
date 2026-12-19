# Swift on AbyssBSD: spike results (backlog D1)

Date: 2026-12-18. Scope: x86_64 only, under QEMU with KVM (8 CPUs, 12 GB). aarch64 is not done (D2, D2a).

## Setup

A release image (`--root board`, 10 GB free) booted as a guest. Inside it, stock FreeBSD's `swift6` 6.4.0 package
(21 packages, 3 GB), then the package list from `desktop/otorongo/tools/ci/packages.txt`, and Otorongo's tree under
a user account. Build products live on a tmpfs, because the guest root had 2 GB free.

## Results

| Check | Result |
|---|---|
| `pkg install swift6`, `swiftc` compile and run of a Foundation program | works |
| 32-case battery (Foundation, JSON, ICU, `FileManager`, `flock`, `mmap`/`shm_open`, `Process`/`posix_spawn`, sysctl, threads, locks, Dispatch queues, barriers, timers, read/process sources, kqueue vnode/proc/timer, unix sockets with `SCM_RIGHTS`, TCP loopback, `getaddrinfo`, signals, `sigaltstack`, 256 MB touch, run loop, async/await, actors, task groups) | 32 of 32 pass |
| `fatalError` | symbolized backtrace, `SIGILL`, exit in 0.1 s; no hang |
| Otorongo `tools/dev test`: platform, ipc, services, coregraphics, text, appearance, devtools, appkit, samples, shell | all pass |
| windowserver: live sessions, shutdown, privileged peer | pass |
| windowserver: `WindowServerCoreTests` (D6) | passed 8 of 8 direct runs and 6 of 6 `swift test` runs after one earlier signal 11; not diagnosed |
| apps | one test fails intermittently, see below |
| integration | not run |

The Dispatch signal-source case that first failed was a test race (a signal sent right after `resume()`, which
libdispatch registers asynchronously). A raw `kqueue` `EVFILT_SIGNAL` test in C gives identical results on AbyssBSD
and on stock FreeBSD 15.2.

Swift's FreeBSD `Glibc` module lacks `sysctl`, `sysctlbyname`, `CTL_KERN` and the `CMSG_*` macros; Otorongo needs
shims (it has them). That is the toolchain's, not ours.

## Kernel bug found and fixed

Otorongo's Terminal test `theProgramIsToldWhatItTalksTo` failed 1 run in 20. A C reproduction (`pdfork`, a pty slave
opened first, `setsid`, `TIOCSCTTY`, exec) lost the child's slave about 1 run in 1000 on AbyssBSD and never on
stock FreeBSD 15.2: `TIOCSCTTY` returned `ENOTTY`, `fstat` `EBADF`, the master `EIO`.

Cause: `tty::session_ended` (a session leader exiting) took the terminal off its session, then revoked the node by
name. In between, the parent's close of the master freed the terminal and its number; the next `posix_openpt`
got `pts/0` again, and the exiting leader revoked the new terminal's node. FreeBSD revokes the vnode the leader
took the terminal through. Fix: the session keeps the terminal until the revoke is done (`kernel/src/tty/mod.rs`).
7097 failures in 20000 cycles of the probe before, 0 after.

## Open

After the fix the Terminal test still fails about 2% of runs (3 in 140): the child exits with status 0, the screen
is empty, `isRunning` is false. Not reproduced by the C probes (with or without a kqueue thread on the master, or a
delayed first read), so it may be in the session's read path rather than the kernel. Next: record the master's
reads and the child's writes with `ktrace` in the failing case.

## Left for D1

aarch64 (no `swift6` package exists for it; D2a), the `integration` package, the runtime-only package (D8a), and the
WindowServer on our DRM, libinput and seatd (D3).
