# Performance

Status: partly built

The performance bound AbyssBSD is held to against stock FreeBSD, how it is measured, the benchmark
suites, the tooling and the current results. Workloads and the output format are specified in
`tests/perf/README.md`.

## 1. The bound

Each component a phase's suite measures is, overall, **no more than 2% slower** than stock FreeBSD
15.2 on the same machine and configuration. The goal is to be faster. The baseline release is set
by one constant (`OSRELEASE`), which `xtask` uses, and each report names it.

For each benchmark, normalize so that larger means slower (elapsed time, latency, or the inverse of
throughput):

```
ratio(b)        = median(AbyssBSD) / median(FreeBSD)        for each benchmark b
component ratio = geometric mean of ratio(b) over the component's benchmarks
pass  ⇔  component ratio ≤ 1.02
```

- A component is a benchmark name's first part (`malloc`, `vm`, `ctxsw`), or for file systems its
  first two (`fs.ufs`, `fs.tmpfs`).
- Benchmarks are diagnostics. Each report shows every ratio with a 95% bootstrap confidence
  interval and a verdict: a win is below 1.00 with the whole interval below 1.00; above 1.02 is
  reported as slower. No single benchmark gates. A loss on a workload-level benchmark is worth
  investigating even when its component passes.
- Latency benchmarks report p50 and p99.
- A benchmark that produces no number fails its component.
- A component's suite includes workload-level benchmarks (an archive extracted, a tree walked, a
  random I/O mix), not only microbenchmarks, so one fixed cost of tens of nanoseconds does not
  decide a component.
- Suites are cumulative. A regression past the bound fails the build, as a kyua regression does.
- Changing a bound, excluding a benchmark or changing a suite's makeup needs the owner's ruling,
  stating the cause and the cost.

## 2. Baseline and fairness

The comparison must be like for like.

| Rule | Detail |
|---|---|
| Same machine, same configuration | Same host, VMM, firmware, vCPU count and pinning, memory size and devices. Only the kernel (and, where it must differ, the loader) changes |
| Same userland | The baseline release's `base.txz` and identical benchmark binaries on both sides. From P4 on, benchmarks are unmodified FreeBSD binaries |
| Release builds | FreeBSD: the release's stock `GENERIC` kernel (no `INVARIANTS`, no `WITNESS`). AbyssBSD: `--release`, with the runtime witness and debug assertions compiled out. A debug-against-debug comparison may be added but never replaces this |
| Same security posture | Speculative-execution mitigations, SMEP, SMAP, PAN, KASLR and W^X match FreeBSD's defaults on that CPU |
| Same semantics | No winning by doing less. `fsync` reaches stable storage, the same TCP options are negotiated, page zeroing and ASLR stay on, and FreeBSD's default tunables apply on both sides |
| Same state | Each benchmark declares cold or warm caches, and both sides are prepared the same way |

Ratios against different FreeBSD releases are not comparable.

## 3. Method

- **Interleave** runs (FreeBSD, AbyssBSD, FreeBSD, …) so host drift affects both sides. At least 10
  runs per side. Microbenchmarks run enough inner iterations that one run lasts at least 1 second.
- **Noise rule.** A benchmark whose coefficient of variation on the FreeBSD side exceeds 1% cannot
  resolve 2%; the report marks it noisy. Fix the benchmark (more iterations, pinning, an idle
  host), not the bound.
- **Hosts.** The build server runs nothing else during a gating run. vCPUs are pinned to host cores
  (`bhyve -p`, or `taskset` for QEMU/KVM), and P-cores and E-cores are never mixed in one VM. On
  physical machines, frequency scaling and turbo are left as the firmware sets them, except where a
  script pins one clock for both sides (§6.2).
- **Records.** Every run stores the raw samples, both kernels' revisions, the host and VMM
  configuration and the CPU microcode version.

## 4. Platforms

| Phases | amd64 | aarch64 |
|---|---|---|
| P2 to P6 | Gating: bhyve on the build server (i7-12700KF, P-cores only) | Recorded, not gating: QEMU TCG on x86 says nothing about real performance |
| P8 on | Gating: bhyve, and bare metal on the Ryzen 9 7900X / X870E | Gating: bare metal on the Orange Pi 6 Plus |

On bare metal the baseline is the same release on the same machine. If that release cannot run on a
reference machine, the closest FreeBSD release that does is used, and the report names it. On the
X870E the baseline install lives only on the media NVMe (see `CLAUDE.md` and
[platforms](../hardware/platforms.md)). The X870E's stock system is FreeBSD 15.1 and is to be
upgraded to 15.2. On the Orange Pi the three core classes are measured separately (each benchmark
pinned to one class) and together.

## 5. Benchmark suites by phase

Until P4 there is no userland to share, so benchmarks run inside the kernel. The FreeBSD side is a
kernel module, `tests/perf/kbench`, which implements the same workloads with FreeBSD's kernel APIs.
It is test code that only runs on FreeBSD.

| Suite | Measures |
|---|---|
| **p2** core kernel | Context switch (same and cross CPU); mutex, rw and sx lock at 1, 2, 4 and 8 threads; zone allocator (cache hit and miss, 1 and 8 threads); page alloc and free; callouts; IPI round trip and TLB shootdown; wakeup latency |
| **p3** devices and storage | MSI-X to handler latency; virtio-blk and NVMe 4 KiB random reads at queue depth 1 and 32 and sequential bandwidth, in kernel on both sides; AML namespace load and `_STA`/`_CRS` evaluation. Read-only |
| **p4** first userspace | `tests/perf/ubench` as static binaries: `getpid`, `read`/`write` on `/dev/null` and `/dev/zero`, `fork`+`exit`+`wait4`, `execve` and `vfork`+`execve`, page faults (anonymous touch, copy on write), `mmap`/`munmap`, signal delivery and `sigreturn`, pipe latency and bandwidth |
| **p5** VFS and file systems | `stat`/`open`/`close` (name cache and negative hits), `getdirentries`, create/unlink/rename storms, UFS2 sequential and random I/O (cold and warm), `fsync`, extracting a tree onto UFS2 and tmpfs (`/usr/share` and `/usr/include` as an uncompressed tar), `find` over it, fsx runtime |
| **vt** | Console text output in bhyve against FreeBSD's `vt_efifb` with the same framebuffer and font: a large file to a visible window, a scrolling stream of short lines, frequent color changes, output to a hidden window ([USB, input and vt](../devices/usb-input-vt.md)) |
| **p6** multi-user | `boot` (loader handoff to `login:`, and `rc` alone), `thr` (`_umtx_op` through `libthr`: mutexes, condvars, rwlocks, semaphores, create and join), `event` (`kqueue`, `poll`, `select`), `unix` (UNIX sockets), `pty`, `exec` (dynamic `execve` and an `rc.subr` shell workload). kyua suite wall time is a diagnostic. `p6.thr`, `p6.event`, `p6.unix` and `p6.pty` run one part with the static `ubench` alone ([processes](../kernel/processes.md)) |
| **p7** networking | `tcp`, `udp` and `sendfile` (plain and kernel TLS), over loopback and virtio-net with the build server as peer, or the physical NICs. `p7.pf` and `p7.pfoff` run it with `pf` loaded ([pf](../net/pf.md)); `p7.wg` runs `iperf3` through a `wg` tunnel ([interfaces](../net/interfaces.md)) |
| **p11** self-hosting | `build` (AbyssBSD built on each system, clean and incremental), `kbuild` (FreeBSD's `buildkernel`), `fs.suj` (journaled UFS2 metadata), `swap` (swap throughput). Parts run as `p11.build`, `p11.kbuild`, `p11.suj`, `p11.swap`. Idle power and wake latency are recorded where they can be and do not gate |
| **zfs** | The ZFS comparison ([ZFS](../storage/zfs.md)) |
| **snd**, **diag** | Sound, and AbyssBSD-side diagnostics. `diag` is for investigation and does not gate |

## 6. Tooling

### 6.1 `cargo xtask perf` (bhyve)

```
cargo xtask --remote perf [--suite NAME] [--runs N] [--prepare]
                          [--freebsd-only [--prof] | --abyss-only [--prof [--prof-cpu N] [--prof-thread NAME]]]
```

The default suite is `p2` and the default run count 10. It boots each system in an identical bhyve
VM (vCPUs pinned one per P-core; suite `p7` uses 4 vCPUs, the others 8), alternating them, applies
the rules above, writes raw samples, console logs, host facts and a report to
`~/abyss/ci/perf/<time>-<rev>/`, and exits non-zero if a component is over the bound or a benchmark
is missing. It takes CI's lock, so it never overlaps a CI run. `--prepare` only builds the images.
The FreeBSD side is the release's VM image with `kbench.ko` built against that release's sources,
both checked against its published SHA-256 sums.

Both guests boot with `vm.pmap.pti=0`. Stock FreeBSD on the bare i7-12700KF runs without
page table isolation (PTI) because the CPU reports `RDCL_NO`, but bhyve does not pass that register
through, so a default guest would turn PTI on (`getpid` 240 ns against 67 ns on the host). PTI is
the only mitigation whose default this changes. The FreeBSD guest logs `vm.pmap.pti`, `hw.ibrs_active` and
`hw.mds_disable_state` before each run.

| Option | Effect |
|---|---|
| `--freebsd-only` | Records FreeBSD's numbers alone, for a suite AbyssBSD cannot run yet. With `--prof`, userland suites run under DTrace's profile provider |
| `--abyss-only` | Runs AbyssBSD alone, for investigating |
| `--abyss-only --prof` | Boots with `abyss.prof`, the sampling profiler (`kernel/src/prof.rs`; every CPU every 100 µs), and prints per benchmark: hottest functions, their callers, and disk wait time by call chain with each CPU's busy samples |
| `--prof-cpu N` | Only CPU N's samples by function. `ubench` binds to CPU 1, so `--prof-cpu 1` leaves out other threads |
| `--prof-thread NAME` | Only samples of threads of that name (such as `netisr`) |
| `ABYSS_PERF_CMDLINE` | Extra words on AbyssBSD's command line, to measure a switch against the same run without it (not for milestone runs) |

Multi-user suites (`p6`, `p7`) take `--prof` too; each result line ends a report. Under the
profiler `ubench` runs each create/rename/unlink storm phase 30 rounds with only that phase
sampled (`kprof pause` and `kprof resume`).

`cargo xtask ubench [--arch A] [--runs N] [--bhyve]` runs the `p4` suite on AbyssBSD alone, in QEMU
or bhyve.

`cargo xtask perf --platform x870e|opi6p --dir DIR [--rev REV]` builds the report from the logs of
the physical-machine scripts, by the same rules.

Not built: `--compare <rev>` to compare two AbyssBSD revisions, and `--suite all`.

### 6.2 X870E

Scripts in `tests/perf/x870e/` run on the workstation: `p2-x870e.sh WORKDIR RUNS` for the
in-kernel suites and `perf-x870e.sh WORKDIR RUNS SUITE...` for `p4` to `p7`, `p11` and `boot`.
Both sides run at 3000 MHz (stock at a fixed P-state, AbyssBSD with `abyss.bench.pin_perf=88`),
alternate which goes first, and keep logs as `WORKDIR/<side>-<run>.log`; rerunning resumes.
`ABYSS_BOARD` is the machine's address and `ABYSS_PEER` the build server's (`p7`'s far end).
AbyssBSD's scratch disk for `p5` is the GPT partition `abyssbench` on the media NVMe; `p5` refuses
a disk that starts with a partition table. The script headers list the inputs needed from the
build server's `~/abyss/perf`.

### 6.3 Orange Pi 6 Plus

Ask before using the board. Scripts are in `tests/perf/board/`.

**Baseline.** The board cannot run stock FreeBSD 15, so the baseline is its own FreeBSD
16.0-CURRENT built without debugging options, `GENERIC-HMP-IOMMU-NODEBUG`. It is installed on the
Crucial disk as `/boot/kernel.nodebug` and booted one boot at a time with `nextboot -k`; the
default kernel (which has `WITNESS` and `INVARIANTS`, not allowed in a baseline) stays. One fix is
applied, `rge-transmit-leak.patch`: FreeBSD's `rge_transmit_if` leaked each frame refused at a full
queue, so `p7`'s UDP sending exhausted the mbuf clusters; only `if_rge.ko` is rebuilt.

**Userland suites (`p4`, `p5`, `p6`).** `perf-run.sh SUITE...`, on the board as root, runs each
suite once per core class through `UBENCH_CPUS`:

| Class | CPUs |
|---|---|
| `big` | 0, 1, 10, 11 (A720 at 2.6 and 2.5 GHz) |
| `mid` | 6 to 9 (A720 at 2.3 and 2.2 GHz) |
| `little` | 2 to 5 (A520) |
| `all` | `ubench`'s own CPUs 0 to 7 |

Both kernels run the same userland, AbyssBSD's root; FreeBSD mounts it read-only and runs the
suites chrooted. Both get a fresh tmpfs `/tmp`, every cluster at its highest frequency with
`powerd` stopped, FreeBSD's idle held at C1 (WFI, the only idle state AbyssBSD has), `cron`
stopped, and a quiet start (no `periodic` running, load under 0.3). `p5` formats the Samsung's
`abyssbench` partition (`nda1p4`) through `UBENCH_DISK`. Inputs are in the `kyuawork` partition's
`perf/`: `ubench`, `ubench-p6`, the arm64 `fsx`, `tree.tar` and `perf-run.sh`.

**`p7`** (`p7-run.sh`): the bhyve benchmarks per core class, `iperf3` on the class's CPUs, NIC
interrupts where each kernel binds them. It also needs `iperf3` and `libiperf.so.0` from the arm64
`iperf3` package. The far end is the build server on the LAN (`PERF_PEER`, from `ABYSS_PEER`;
`ABYSS_BOARD` is the board; both must be set), with `iperf3 -s` and `ubench p7.peer` started under
CI's lock for each run. The link is 1000BASE-T, so bulk throughput is capped by the wire.

**Driver.** `perf-board.sh WORKDIR RUNS SUITE...`, on the workstation, runs `RUNS` times per
system, alternating and rebooting between. Each log is `WORKDIR/<side>-<run>.log`; rerun to resume.
FreeBSD's side is a golden set in `golden/` (`p4-p5-p6`, `p2`, `p7`), each with a `MANIFEST`
(suites, kernel, checksum of the `/mnt/perf` inputs), so only AbyssBSD's side costs board time.
The scripts refuse a set whose inputs changed; `ABYSS_GOLDEN=refresh` re-records FreeBSD's side
(do that when its kernel, `ubench`, `kbench.ko` or the userland changes, as the checksum does not
cover the kernel), and `ABYSS_GOLDEN=0` ignores it.

**`p2`.** `p2-board.sh WORKDIR RUNS`, with the board's serial adapter (`/dev/ttyUSB0`). FreeBSD
runs `kbench.ko` on the NODEBUG kernel (`kbench-run.sh`). AbyssBSD boots once per class with
`abyss.bench=p2 abyss.bench.reboot abyss.bench.cpus=<coordinator>,<class>` on
`EFI/ABYSS/CMDLINE` of the Samsung's `abyssefi` (set from FreeBSD, restored to `CMDLINE.noprof`),
reads results from serial, and resets into FreeBSD. The coordinator is off the class.

## 7. Code layout

Where the kernel's functions lie in its image changes what small cores measure. On the Cortex-A520
a first-level instruction-cache miss costs 75 to 145 cycles (no private second-level cache; on the
A720 a miss costs next to nothing). The release kernel is one link-time-optimized unit, so any
change moves every function: the same source linked in three orders ran `dup`+`close` in 840 to
985 ns on an A520 and a byte through a UNIX socket in 2400 to 3500, with the A720 times unchanged.

Ordering hot functions with lld's `--symbol-ordering-file` gained nothing beyond noise on any core
class over the full suites, so the kernel is linked as it comes. A single little-core benchmark can
move by tens of percent for no reason in a change: judge it by its component, or by instructions
executed (PMU event `0x08`).

## 8. Known causes of gaps

Look for these first when a gap opens.

- **A lock or lookup on every call.** A short system call is about 70 ns; an uncontended lock taken
  and dropped is 10 to 15 ns. Read per-call state (single-threaded process, limits, file offset,
  pending work) from an atomic the owner keeps current, and keep the work behind it out of line.
  Find a moved single-process benchmark with `git bisect run` over
  `--suite p4 --runs 1 --abyss-only` (about three minutes a step).
- **Structure copies on x86_64.** Without SSE, LLVM copies anything over 64 bytes with `rep movsq`,
  whose start-up is about 30 cycles. `.cargo/config.toml` raises the plain-move limit to 128 bytes
  (`-max-store-memcpy=16`).
- **A TLB shootdown for nothing.** Mapping a page again and flushing it interrupts every CPU that
  runs the process. A lookup that only needs a name (a umtx key) takes it from the map entry
  (`vm::fault::locate`), as `vm_map_lookup` does, and leaves the page and its mapping alone.
- **Wake-ups under a hypervisor.** Waking a halted CPU costs the sender about 5 µs in bhyve, so a
  two-process benchmark measures wake-ups per transfer. A pipe wakes the other side before a large
  copy; a socket's waiter spins briefly when spinning has lately paid off.
- **Reading a profile.** Samples gather on the instruction after `sti`: that is time spent with
  interrupts masked before it (after idle wake-up in bhyve, late ticks delivered together).
- **Counting locks.** Where a path matches FreeBSD's design and is still behind, count the locks on
  each side. An uncontended interrupt-masking spin lock is 8 to 10 ns. FreeBSD's way out: a flag
  under a lock already held that says somebody waits (`KQ_SLEEP`, `PIPE_WANTR`).
- **A wake-up under a lock is not always a cost.** Contended umtx operations wake their waiter
  under the chain lock. Moving the wake-up past the unlock made the priority-inheritance mutex 20
  to 40 times slower, because spinners went to sleep instead.
- **Measure both systems the same way before changing ours.** A profile says where our time goes,
  not which of it FreeBSD avoids. Run the benchmark at other sizes, and count events (such as
  sleeps per operation, from `getrusage`) on both sides.
- **Some benchmarks are faster on a slower kernel.** A contended mutex's throughput is highest when
  one thread keeps it. The loser of a race for the mutex holds off before retrying.
- **Allocator per-CPU cache size** sets how soon a buffer freed on another CPU comes back; a small
  one returns it while still hot in that CPU's cache.
- **A search repeated from the top.** Calls often look where the last one did (`mmap` then
  `munmap`). Remember the position and check it against the entries, as FreeBSD's splay tree root
  does.
- **Masked interrupts on arm64.** Saving, setting and restoring the mask costs more than a page's
  allocation does otherwise. What only reads a word of the CPU's own (`hal::interrupt::active`, asked for each
  page and statistic) reads it unmasked, and checks an answer that a move to another CPU could have made
  wrong. x86_64 needs no mask for it, so its numbers do not show the mistake.
- **A guarded look where FreeBSD reads.** A thread spinning on a held mutex asks whether the owner runs. FreeBSD reads
  the owner's thread structure, which is never freed; ours entered an epoch section with interrupts masked for
  each look, and on the A520s two threads then got 46% of one thread's throughput. The answer now comes from a
  table by the thread's address (`sched::running`).
- **A store just before a barrier.** arm64's `dsb ishst` waits for the stores before it. A preemption count
  stored ahead of a broadcast TLB flush, which needs no pin there, cost 10 to 16 ns of its 320.
- **A buffer sized for the worst case.** Exec read the first 64 KiB of every program, twice, to parse headers that
  fit in a page: 67k instructions and 60k cycles of clearing and copying in an exec of 300k cycles, and the L2 cache
  refilled behind it. Under QEMU it showed only as `memcpy` calls. Read what FreeBSD reads (a page), and more only
  when the headers point further.
- **A busy thread left on a slow core.** Placing a thread on the fastest idle CPU when it wakes does nothing for one
  that never sleeps. Over the A720s and A520s together, one `iperf3` stream ran at the A520s' rate in three runs of
  five. FreeBSD's `hmp` scheduler moves a busy thread up from its clock tick; so does ours now. A result that falls on
  two levels, one of them a slower core class's, is this.
- **A path too long for the A520's instruction cache.** One byte sent through IP output to loopback takes 10 to
  14 µs on an A520 and 1.3 to 1.7 µs on an A720; a pipe write that wakes a reader takes 2.6 and 1.2. Nothing in the
  path stands out in a profile: every function is slow, the first user instructions after the call are too, and 16 KiB
  more of user code between the calls adds 6 µs to each. Stock's path is no shorter. Time such a path on the A520s by
  its parts (`wcost` and `lcold` in `tests/perf/board/probes`) before looking for a lock or a flush.
- **A peer that never sleeps.** Between a client on an A720 and an echo on an A520, `tcp.rr.lo` is the echo's own
  time. Stock's echo finds the next byte waiting when it comes back to `read`, and never sleeps; ours, which has less
  left to do after it queues its answer, is back sooner, sleeps, and pays for the wake-up: 35 µs against 29, with each
  side's CPU time the same or less. An echo that polls takes 25 µs on ours. Count each side's voluntary switches
  (`getrusage`; `rrprobe` there prints them) before reading a round trip as path cost.
- **Stale server builds.** After checking out an older revision (a bisect), touch the tree's files
  before the next `--remote` run: rsync keeps their times, and cargo then builds a mixture.

## 9. Current results

X870E, against stock FreeBSD, CPUs pinned at 3000 MHz, on the v1.0 release. All components pass.
Raw reports are in `tests/perf/x870e/results/`. These suites ran
3 times a side (boot 10), below the 10 of §3, which was accepted for that release only.

| Suite | Component ratios |
|---|---|
| p2 | callout 0.994, ctxsw 0.675, ipi 0.712, malloc 0.700, mtx 0.732, page 0.367, rw 0.522, sx 0.550, tlb 0.938, wakeup 0.871 |
| p3 | aml 0.128, blk 0.999, dma 0.714, gate 0.222, intr 0.233 |
| p4–p6 | event 0.754, exec 0.911, fs.tmpfs 0.973, fs.ufs 0.779, io 0.878, pipe 0.809, proc 0.952, pty 0.561, sig 0.897, syscall 0.888, thr 0.548, unix 0.515, vm 0.932 |
| boot | boot 0.855 |
| p7 | sendfile 1.001, tcp 0.816, udp 0.994 |
| p11 | build 1.003, fs.suj 0.791, kbuild 1.018, swap 0.896 |

The closest gate is `kbuild` (its two confidence intervals reach 1.021 and 1.022).

Orange Pi 6 Plus, kernel `5cb9c994` against the recorded FreeBSD 16.0-CURRENT runs (§6.3), 5 runs against 3,
not the 10 of §3 (`tests/perf/board/results/2026-12-31-5cb9c994.txt`). Every component passes on every core class:

| Component | big | mid | little | all |
|---|---|---|---|---|
| callout | 0.461 | 0.162 | 0.269 | 0.178 |
| ctxsw | 0.924 | 0.877 | 0.728 | 0.835 |
| event | 0.537 | 0.582 | 0.568 | 0.531 |
| exec | 0.802 | 0.781 | 0.727 | 0.786 |
| fs.tmpfs | 0.500 | 0.478 | 0.638 | 0.476 |
| fs.ufs | 0.490 | 0.491 | 0.562 | 0.497 |
| io | 0.247 | 0.246 | 0.357 | 0.246 |
| ipi | 0.718 | 0.747 | 0.626 | 0.738 |
| malloc | 0.352 | 0.353 | 0.519 | 0.353 |
| mtx | 0.481 | 0.645 | 0.866 | 0.699 |
| page | 0.260 | 0.249 | 0.352 | 0.250 |
| pipe | 0.736 | 0.689 | 0.684 | 0.402 |
| proc | 0.842 | 0.883 | 0.760 | 0.874 |
| pty | 0.698 | 0.712 | 0.800 | 0.809 |
| rw | 0.499 | 0.524 | 0.565 | 0.533 |
| sendfile | 0.423 | 0.377 | 0.843 | 0.373 |
| sig | 0.964 | 0.963 | 0.602 | 0.963 |
| sx | 0.495 | 0.519 | 0.561 | 0.526 |
| syscall | 0.570 | 0.572 | 0.723 | 0.572 |
| tcp | 0.432 | 0.423 | 0.473 | 0.475 |
| thr | 0.600 | 0.594 | 0.581 | 0.591 |
| tlb | 0.997 | 0.991 | 0.986 | 0.991 |
| udp | 0.376 | 0.373 | 0.528 | 0.385 |
| unix | 0.393 | 0.381 | 0.564 | 0.551 |
| vm | 0.670 | 0.669 | 0.452 | 0.658 |
| wakeup | 0.565 | 0.927 | 0.841 | 0.938 |

The closest is `tlb`, one broadcast flush: 321 ns against 322 on the big cores. `mtx` on the A520s, a lock two or
four CPUs contend for, is 27.9 against 32.3 ns with two and 27.7 against 30.6 with four. `proc.exec` is level with
stock on the A720s (1.02 on the big cores, 1.03 on the mid ones) and 0.75 on the A520s. Large mappings cost here
more than these benchmarks gain by them: without (`vm.pmap.superpages_enabled=0`, kernel `a448976c`,
`2026-12-28-a448976c.txt`), `vm.fault.cow` takes 0.68 of the time on the big cores, `vm.fault.anon` 0.85 and
`proc.exec` 0.91. Slower inside passing components: loopback `tcp.lo.s4` 1.03 to 1.13 on one core class,
`tcp.connect.lo` 1.08 to 1.12 on the A720s, and over all cores `tcp.rr.lo.p50` 1.22, where our echo on an A520 sleeps between round trips and stock's does
not (§8). The table's kernel left a busy
thread on an A520 while an A720 idled; since busy threads move up, over all cores `tcp.lo.s4` is 0.95 and `tcp.lo.s1`
0.64, for 1.32 and 1.75 (one run). `thr.mutex.pshared.t8` is 1.29 on the big cores and 1.48 on the mid ones, its runs on
two levels (112 and 167 ns); on the A520s `open_close` 1.34 on tmpfs and 1.16 on UFS, and `sx.wr.t2` 1.27.
