---
name: verify-change
description: Choose and run the smallest set of checks that covers a change to AbyssBSD (kernel, sys, lib, drivers, modules, loader, xtask, tests). Use it before running any cargo xtask test, boot case, kyua or perf run, whenever you are about to test, verify, or commit a code change, when a boot case fails or a run is taking long, and when deciding whether a merge needs testing. Also use it for docs-only changes, which need no build.
---

# Verify a change

The owner has stopped hour-long runs for small changes several times. Name the cases that can fail because of
this change, run those, and commit when they pass. Full tiers, full kyua and the full perf gate belong to the
exit of a phase (a pushed `exit/<name>` tag runs them).

## Decide what to run

1. `git diff --stat` (and `--cached`): what changed?
2. **Only `.md` files:** run nothing. Commit.
3. **Code:** always these two, then the row or rows of the table that match.

```sh
export TMPDIR=$PWD/build/tmp; mkdir -p "$TMPDIR"   # /tmp is RAM. In a worktree: ~/.cache/claude-tmp/<name>, as QEMU needs it short
cargo test -p <crate>                              # each crate touched
cargo xtask check                                  # fmt, clippy for host and every target, policy, unsafe review
```

`check` covers every architecture, so one boot architecture is usually enough. Boot aarch64 too for
`arch/aarch64`, memory ordering, cache or page table work, and anything the change treats differently there.
Boot riscv64 (Sv48) and riscv64-sv39 for `arch/riscv64` and the paging or address space code.

| Changed | Run |
|---|---|
| A pure crate in `lib/` | Its unit tests are the check; no boot. `mbuf`, `epoch`: also `cargo +nightly miri test -p mbuf -p epoch` |
| A kernel subsystem with a `#[ktest]` | `ABYSS_TEST_ONLY=<test path prefix> cargo xtask test --tier boot --case x86_64` |
| A system call or process behavior | The one program in `tests/user` (below) |
| `sys/vm`, `kernel/src/mm`, reclaim | `--case x86_64`; for memory pressure `x86_64-lowmem`, `x86_64-kld-lowmem` |
| `modules/`, `kernel/src/exports.rs`, `sys/kld`, `sys/module` | `--case x86_64-kld`, **and** `cargo xtask build --arch all`: every build fails on an import the kernel does not export, and each architecture has its own modules |
| `modules/zfs` | `x86_64-kld`; root on ZFS: `x86_64-zfsroot` * |
| `boot/` (loader) | `x86_64-warm-reset`, `x86_64-nextboot` *, `x86_64-kaslr` as they apply |
| `drivers/iommu`, DMA | `aarch64-smmu`, `aarch64-smmu-warm-reset` |
| Console, `sys/vt`, keyboard | `x86_64-console` |
| SD cards (`sys/mmc`, `drivers/block/sdhci`) | `x86_64-sdcard` |
| Sound | `x86_64-audio`, `x86_64-uaudio` |
| `sys/drm`, virtio-gpu | `x86_64-virtio-gpu` |
| Panic, dumps, watchdog | `x86_64-panic-reset`, the `x86_64-dump-*` case concerned, `x86_64-watchdog` |
| Network | `x86_64-net` *, one `cargo xtask --remote netdiff --scenario NAME`, or `kyua --only` |
| UFS | Its kernel tests; crash order: `cargo xtask crash-test --rounds N [--journal]` |
| What a base program prints | One differential scenario (skill `freebsd-parity`) |
| `installer/` | `x86_64-installer` * |
| `lib/base/abi` | `cargo xtask --remote abi-check`; system call table: `cargo xtask syscallgen --check` |
| `desktop/otorongo` | A submodule (Otorongo's repository): its own `CLAUDE.md` governs; here only the pointer moves |

\* Needs a FreeBSD host: `cargo xtask --remote test --tier boot --case NAME`. So does every `-bhyve-` case.

Every name `--case` takes is in `xtask/src/test.rs` (`BOOT_CASES` and `case_names`). It takes one name per run.

**One user program:**

```sh
cargo xtask run --arch x86_64 --ktest --cmdline \
  "abyss.test.only=kernel::tests::user_memory::user_test_programs_pass abyss.test.user=NAME"
cargo xtask --remote freebsd-usertests --arch x86_64 --test NAME    # the same program on stock FreeBSD
```

**Part of kyua:** `cargo xtask --remote kyua --only sys/kern/pipe` takes a directory, a program or a case.
`ABYSS_ATF="usr/tests/sys/kern/ptrace_test"` limits a shell case to those programs.

## Run it without losing time

- Say which cases you chose and why before a run of more than a few minutes. If no case would fail with the change
  reverted, it is not a check of the change.
- To answer a question ("which half leaks?"), design a probe of minutes. Long runs only confirm. No soaks.
- Put a long run in one background command and wait for its notification. No second shell to watch the first.
- Stop only what you started, by its task or PID. Other sessions run QEMU and bhyve here, and `pkill` by name has
  killed theirs. A remote run outlives the local command: stop its PIDs on the server too.
- Two worktrees using `--remote` overwrite each other. Give each `ABYSS_REMOTE_DIR=abyss/src-<name>`.
- After checking out an older revision, touch the changed files before `--remote`: the sync keeps file times and
  cargo then builds a mixture.

## Read the result honestly

- **"skipped" is not a pass.** A case that needs a FreeBSD host, `swtpm` or Vulkan prints `skipped` and exits 0.
  Look for `<case>: PASS`.
- A differential scenario is compared only under `--remote`; a local shell case can say PASS without comparing.
- `no memory disk`, or `xhci0 leaked grants` in a new worktree, means `build/dist` is missing: copy it from the
  main checkout.
- A failing case's log is in `build/<arch>/`. Read it before running the case again.
- An intermittent failure is a defect in the kernel or in the test. Find the cause, then leave a deterministic
  test. Do not rerun until green, and do not lengthen a timeout to hide it.
- A bug fix comes with a test at the lowest tier that can catch it. Break the code once and see the test fail.

## Then

Commit when the chosen checks pass: only your own paths, on the current branch, no push. When the owner says
"merge it", merge at once: a clean merge of tested work needs no new round, and a break can be bisected later.
In the report, name what ran, what passed, and what was not run.
