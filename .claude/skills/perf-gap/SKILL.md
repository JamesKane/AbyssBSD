---
name: perf-gap
description: Measure AbyssBSD against stock FreeBSD and close a performance gap the way the owner wants it done. Use it when a perf suite or component misses the 2% bound, when someone asks why something is slow or how it compares with FreeBSD, before running cargo xtask perf or a benchmark on a board, before optimizing any kernel path, and when reading a kernel profile or a benchmark report.
---

# Close a performance gap

The gate is a component's geometric mean, not a single benchmark. The rules, suites and commands are in
`docs/dev/performance.md` (§8 lists causes found before: read it first) and `tests/perf/README.md`. This is the order
to work in; each step exists because skipping it cost days.

## 1. Is it worth doing?

- Read the phase's exit criteria. If the component already passes, or the exit does not need it, say so and name
  what does remain. The owner calls polishing single microbenchmarks wasted effort.
- Among real gaps take the **largest**, even when closing it means restructuring working code. That needs no
  separate permission. Do not step past it to a cheaper one.

## 2. Is the gap real?

- Same machine, same configuration, release builds, both sides in the same session, alternating.
  `cargo xtask --remote perf --suite pN --runs 3` does that in bhyve; the full ten runs are for a gate.
- Compare ratios only against the same FreeBSD release: the baseline moved from 15.1 to 15.2 (`docs/dev/performance.md`
  §2), and recorded results before that are against 15.1.
- Check that the server is quiet first (`xtask perf`, kyua, other sessions' VMs). Boot tests do not take the perf
  lock, and have skewed baselines.
- **Physical machines:** the scripts in `tests/perf/x870e/` and `tests/perf/board/`, with the skill `hardware-run`.
  Set `ABYSS_BOARD` (the machine) and `ABYSS_PEER` (the build server) from its `machines.md`; the scripts stop without them.
  Verify the clock by measuring it (`ubench clock`), not by reading `dev.cpu.N.freq`: stock reported a pinned
  3000 MHz while boosting past 5 GHz, and invalidated a set of results. The Orange Pi's default FreeBSD kernel has
  `WITNESS`: use the `NODEBUG` one.
- Some benchmarks have two levels that change from boot to boot. Compare over several boots before believing a
  few percent. On the Orange Pi's small cores, code layout alone moves times by 15 to 30%: count instructions there.

## 3. Compare the designs before touching anything

A gap of 1.3 or more has nearly always been a difference of design: a lock where FreeBSD reads under an epoch, a
list walked where FreeBSD hashes, work deferred where FreeBSD does it directly, a copy FreeBSD does not make.
Rounds of small tweaks came back as noise.

1. Trace the whole path in both kernels, from system call to return. Take FreeBSD's from the baseline release's tag
   (skill `freebsd-parity`), and read each function yourself: an audit's mistaken claim has been built on before.
2. List the differences: locks and atomics taken, allocations, copies, wake-ups, searches, context switches.
3. Rank them by what each could cost. Fix towards FreeBSD's design, largest first.

## 4. Measure to confirm, on both systems

A profile of ours says where our time goes, not which of it FreeBSD does not spend.

- **Split the benchmark:** other sizes, one process instead of two, half of the operation. Parts that do not add up
  mean a waiting effect, not path cost.
- **Count on both sides:** sleeps per operation (`getrusage`), locks, faults, interrupts.
- **Profile ours:** `cargo xtask --remote perf --suite p4 --abyss-only --prof --prof-cpu 1`.
  **Stock's:** `--freebsd-only --prof` (`p4` and `p5`).
- **A benchmark that used to be faster:** bisect with `--suite p4 --runs 1 --abyss-only`, about three minutes a step.

- **Count instructions, without the machine:** timings under QEMU's TCG vary twofold, but its count of instructions repeats to
  0.1%, for a kernel of any date (done on arm64 only so far). `ABYSS_QEMU_EXTRA="-icount shift=0,sleep=off" cargo xtask ubench
  --arch aarch64` prints them as ns. For where they go: a detached worktree for each kernel (skill `worktree`), `ubench.c`'s
  `suite_p4` cut to the one benchmark, `-qmp unix:SOCK,server=on,wait=off` added to the variable, and
  `scripts/count-insns.py`. It shows extra work, not cache, TLB or flush costs. Two settings of one kernel need no
  worktree: `ABYSS_UBENCH_CMDLINE="vm.pmap.superpages_enabled=0"` adds to the kernel's command line.
  **Stock's count:** `scripts/stock-arm64-qemu.sh` runs the same `ubench` binary on FreeBSD 15.2 on the build server
  (build it with clang against `build/dist/15.2-RELEASE/aarch64/sysroot`). Stock runs daemons and `-cpu max` turns on
  paths the boards lack, so a difference of a tenth is not a finding. `scripts/count-special.py` counts barriers, flushes,
  interrupt masking and atomics per operation in either kernel. The same count with a slower time means cost per
  instruction: only the board's counters show that. Sampling the program
  counter over QMP does not do: samples bunch where interrupts are unmasked.

Traps in a profile:

- Samples bunch on the first instruction after `sti`: that is time spent with interrupts masked before it. Right
  after a wake-up from idle under bhyve it is mostly idle time.
- A hot instruction after a `lock` prefix can be the skid of a cache miss. Remove it and measure before believing it.
- Under a hypervisor a wake-up costs its sender microseconds, so two-process benchmarks count wake-ups.
- Contended-mutex throughput gets *worse* when wake-ups or system calls get cheaper. Do not tune for it.

After two experiments that end in noise, stop tuning and go back to step 3.

## 5. Do not win by doing less

Keep the semantics, mitigations and defaults that FreeBSD has. If a faster way gives a different error or order, it
is a deviation, not an optimization.

## 6. Finish

- Rerun the component's suite, both sides, and any suite sharing the path. One benchmark's gain can be another's loss.
- Run the correctness checks for the change (skill `verify-change`). Fast paths have lost events and data before.
- Report the component's ratio before and after, the number of runs and the machine. Say when a result is within
  noise. A change with no measurable gain is taken out again.
- If the cause was of a new kind, add it to `docs/dev/performance.md` §8, in the same commit.
