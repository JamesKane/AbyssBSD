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
| windowserver: `WindowServerCoreTests` (D6) | crashed about 1 run in 10 in parallel; cause found and fixed (below) |
| apps | all pass after the pty spawn fix below |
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

## Second cause: Otorongo's pty spawn (not ours)

After the fix the Terminal test still failed about 5% of runs: the child exited 0, the screen was empty. `ktrace` at
the full default level hid it (0 of 950 runs); `ktrace -t c` caught it. The child wrote 36 bytes and exited, then the
parent's first `read` of the master returned 0. A temporary log in the terminal layer showed the output being flushed
by the leader's revoke in `session_ended`, with the parent's own slave descriptor still open (it closes it a few
milliseconds after `pdfork`, later on a busy machine). A revoke flushes unread output whoever still has the slave open
(`ttydev_close` with `FREVOKE`).

A C probe that delays the parent's `close(s)` loses output on **stock FreeBSD 15.2** too (92 of 300 runs at 5 ms, 300
of 300 at 30 ms), so it is not a kernel bug. Fix in `oto_pty_spawn`: the child waits on a pipe until the parent has
closed the slave. 0 failures in 300 runs, against about 5%; the platform and apps packages pass.

This is also the likeliest reading of the "known" `swift6` errata search: none matched; the cause was ours to find, in
Otorongo.

## D6: the window server test crash

Reproduced on our kernel (about 1 run in 10; 0 in 40 with `--no-parallel`). Core dumps in `lldb` all showed the same
fault: `wlr_buffer_try_from_resource` calling through a clobbered entry of wlroots' global list of buffer-resource
interfaces. Filtering showed the serialized `Wlroots` suite alone never crashed (0 in 60); adding `XWaylandTests` made
half the runs crash (21 in 40). It and `SkeletonTests` bring up wlroots outside the serialized suite. Moved both in:
0 crashes in 100 runs. A test bug, not a kernel or compositor one, and the same on FreeBSD's own kernel.

## Left for D1

aarch64 (no `swift6` package exists for it; D2a), the `integration` package, the runtime-only package (D8a), and the
WindowServer on our DRM, libinput and seatd (D3).
