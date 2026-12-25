---
name: freebsd-parity
description: Establish what FreeBSD 15.2 really does and make AbyssBSD match it, using the right source, a stock FreeBSD run and a recorded comparison. Use it when implementing or changing a system call, sysctl, ioctl, driver behavior, errno, ordering or program output, when a kyua or differential test disagrees with stock, when someone asks "what does FreeBSD do here", before claiming that FreeBSD behaves some way, and when adding a row to docs/overview/deviations.md.
---

# Match FreeBSD

FreeBSD's names and behavior are the contract. A difference that `docs/overview/deviations.md` does not list is a
bug. "It is arguably better this way" is not a reason to differ: users would report it as a bug.

## 1. Read the right source

`../freebsd-src` is checked out at 16-CURRENT, which differs from the 15.2 target in behavior, constants and
tests. Its `release/15.2.0` tag is local, so read that:

```sh
F=$(dirname "$(git rev-parse --path-format=absolute --git-common-dir)")/../freebsd-src   # right in a worktree too
git -C "$F" show release/15.2.0:sys/kern/sys_pipe.c
git -C "$F" grep -n 'if_simloop(' release/15.2.0 -- sys/net
git -C "$F" diff release/15.2.0 main -- sys/net/if_loop.c        # is 16 different here?
```

`release/15.1.0` is there too, for the older baselines. Take a test's source from the tag of the userland that ran
it: line numbers and even the test's logic differ between releases.

- **Read the function itself before relying on a claim about it**, including one from an audit, an agent, a memory
  note or your own recollection. One such claim (that loopback returns `ENOBUFS` when its queue is full; it returns
  0) cost a wrong design and a revert.
- Follow the callers as far as the answer needs: which lock is held, which error reaches user space, what order.
- FreeBSD is a reference for behavior and design, not text to transliterate.
- **Licences:** `contrib/`, `sys/contrib/` and `sys/gnu/` are not all BSD. Check each file's header. Never read GPL
  code, and never justify behavior by what Linux does. For hardware FreeBSD has no driver for, follow
  `docs/drivers/writing-drivers.md` §6; the clean-room specifications are the last resort.
- Before writing generic code, look for it in this tree and then in FreeBSD's permissively licensed C.

## 2. Ask a running FreeBSD

Reading says what should happen. A stock run settles it. All of these run on the build server:

| Question | Command |
|---|---|
| What does this sequence of calls return? | A program in `tests/user/`: `cargo xtask --remote freebsd-usertests --arch x86_64 --test NAME` |
| What does this base program print? | A script in `tests/diff/scenarios/`: `cargo xtask --remote freebsd-diff --scenario NAME` |
| What goes on the wire? | `tests/net/scenarios/`: `cargo xtask --remote netdiff --freebsd --scenario NAME` |
| Does FreeBSD's own test pass there? | `tests/kyua/freebsd/` has the recorded results |
| Are sizes, offsets and constants right? | `cargo xtask --remote abi-check` |

Write the program so that it passes on stock FreeBSD first. A test that only AbyssBSD has passed records our
guess.

`uname -s` says `FreeBSD` on both systems by design. `uname -v` tells them apart.

## 3. Compare

Run the same thing on AbyssBSD:

- **User program:** the one-program command in the skill `verify-change`.
- **Scenario:** `ABYSS_DIFF=NAME cargo xtask --remote test --tier boot --case x86_64-bhyve-shell --quick`. Under a
  local run the comparison does not happen, though the case may pass.
- **Recordings** are made in the server's mirror. Copy them back and commit them with the scenario
  (`docs/dev/build-and-test.md`, "Differential tests of command output").
- **kyua:** `cargo xtask --remote kyua --only <program or case>`.

Never edit a recording by hand to make a comparison pass. If the difference is noise between two machines, fix
the normalizer and record both sides again.

## 4. When they differ

1. **We are wrong:** fix it, and keep the program or scenario as the regression test.
2. **We differ on purpose, or the feature is not there yet:** add a row to `docs/overview/deviations.md` in the
   matching section (what, FreeBSD, AbyssBSD, why), in the same commit. "Why" is a technical reason or the phase
   that will close it. A deviation that changes what programs see, beyond a missing feature, is the owner's
   decision: ask.
3. **We just closed a listed difference:** remove its row, and any line in `tests/kyua/known-failures.txt` or
   `tests/diff/known-differences.txt`. Stale rows have needed several clean-up passes.
4. **FreeBSD is wrong:** record it in `~/Projects/OS/freebsd-bugs` by its README. Anything with a security angle
   goes only in that repository's git-ignored `private/`, and is not described or hinted at in this repository,
   its commits or its documents. Reporting to FreeBSD is the owner's decision.

In the code and the commit message, cite the FreeBSD file and function that the behavior follows.
