---
name: debug-kernel
description: Find the cause of an AbyssBSD kernel panic, hang, race, data corruption, lost wake-up or intermittent test failure. Use it when a boot case panics, times out or fails only sometimes, when a machine or VM hangs, when you have raw kernel addresses to symbolize, when a bug appears only on real hardware, and as soon as one or two explanations from reading the code have turned out wrong.
---

# Find a kernel bug

The slow hunts here had one thing in common: several plausible theories from reading code, each wrong, before
anything was measured. **After one or two failed theories, instrument.**

Everything found on the way is ours to fix, in any subsystem. If a failure left no useful log, that is a defect too.

## 1. Read what is there

- **Log:** `build/<arch>/boot-<case>.log`. Read from the first anomaly, not from the panic at the end. A panic and a
  fatal trap print a symbolized backtrace. Lines after `taking a deliberate fatal page fault` belong to a test.
- **A timed-out case** ends with each CPU's registers and return addresses, raw. Symbolize them:

  ```sh
  .claude/skills/debug-kernel/scripts/symbolize.py build/x86_64/boot-x86_64.log target/ktest/x86_64-unknown-none/debug/out/kernel
  ```

  Use the kernel that booted: `target/[ktest/]<target>/<profile>/out/kernel`, not rebuilt since. A rebuilt one
  gives names that look right and are not; the script warns when the kernel is newer than the log. A return
  address is the instruction after the call, so its line can be the next statement's.
- **Physical machine:** `PREVLOG.TXT`, `LOGRING.TXT` and the serial log (skill `hardware-run`).

## 2. Make sure of what you are testing

- Did the build take the change? A failed patch or a stale server mirror has left the old kernel under test. Put a
  line in the log that proves which one runs.
- Does the unchanged commit do it too? Run it beside, before blaming the change. Kernel tests run in link order, so an
  unrelated change can expose a test that leaves state behind.
- Do both kernels fail, ours and stock FreeBSD? Then suspect the test, the emulator or the machine.
- QEMU below 11 has a race on aarch64 device access (`docs/dev/build-and-test.md` §7).

## 3. Reproduce it in minutes

- Replay the exact seed or test alone (skill `verify-change` has the command), then add a concurrent stressor.
- Force the state you would otherwise wait for: a small memory, a throttled disk
  (`-drive ...,throttling.bps-write=N`), a CPU list, `abyss.verifier.faults=N`. Do not load the host to provoke it:
  the test must show the defect on an idle machine.
- Write down the rate ("1 in 100"). Without it, "it passed" after a fix means nothing.

## 4. Narrow it down

- **Disable the suspect path.** If the failure stays, the theory is dead. If it goes, disable half of the path.
- **Bisect** when an older commit is good: a script and `git bisect run`, in a scratch worktree.
- **Corruption:** compare what is cached, what is on the disk after a remount, and what was written. That says
  which layer to look at.
- **An event timeline** finds what nothing else does. Keep a ring of events for the *one object* that goes wrong (one
  page, one file, one connection): what happened, on which CPU, when, with which value. Dump it at the moment of
  failure. Look for the event that is missing as much as for the wrong one.
- **Printing changes timing.** Record into memory and print afterwards.

## 5. Look inside a hang

- **Which threads wait for what?** A temporary kernel thread that prints each thread's state and wait channel answers
  most hangs.
- **A machine that still answers over ssh** (amd64): `procstat` and `ps` show no kernel threads. A CPU at 98% system in
  `top -P` that no process explains is one. `scripts/live_threads.py` names the thread on each busy CPU and its stack,
  through our `/dev/mem`, which reaches RAM only; never do this on FreeBSD. A panic would not help: the dump is text, with
  the panicking CPU's stack alone. Before you call such a fault intermittent, ask whether your own command caused it.
- **QEMU:** `ABYSS_QEMU_GDB=1` gives a test VM a gdb stub on `localhost:1234`, a port other sessions may be using.
  Images are relocated: `add-symbol-file KERNEL -o SLIDE`, with the slide from the log. For aarch64
  `set architecture aarch64` first. Read; do not change a CPU's registers.
  `cargo xtask run --gdb` starts stopped and without the slide.
- **QEMU's monitor:** `ABYSS_QEMU_EXTRA="-monitor unix:$TMPDIR/mon,server,nowait"`, then `info registers -a`,
  `info pic`, `xp`.
- **bhyve:** `doas bhyvectl --vm=NAME --inject-nmi --cpu=N` makes that CPU print its backtrace and go on. Make sure
  that the VM is yours.
- Reading QEMU's source to diagnose QEMU is allowed. Nothing learned there goes into our code.

## 6. Only on real hardware

QEMU does not show missing barriers, cache maintenance, or DMA and interrupts from a chip that was not stopped.

- A device that reads all ones, or `init exited on signal 10` on Arm: suspect ordering first. Arm does not order
  accesses to different devices without a barrier, even after a read back. An access removed elsewhere may have been
  the delay that hid it.
- A failure to attach after a change in attach order: suspect reset against bus mastering.
- Runs cost restarts. Add every log line you might want before the next one.

## 7. Fix and prove it

1. State the cause as a sequence of events, and check that it explains **every** observation, the rate included. If it
   does not, say that the cause is not proven.
2. Compare with how FreeBSD handles the same case (skill `freebsd-parity`). Many of these were a rule of its design
   that ours had lost.
3. Write a deterministic test that fails without the fix. See it fail.
4. Run the reproducer long enough for the rate you wrote down: at 1 in 100, some 300 clean runs.
5. Take out the instrumentation, or keep the part that would have answered the question at once.

If it cannot be reproduced any more, do not close it as fixed: improve what it logs, and record it in
`docs/overview/deviations.md`, "Defects seen once and not reproduced".
