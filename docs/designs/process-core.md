# The process core as a crate

Status: proposed, not built

What the process code in `kernel/` consists of, which part of it can be a crate with tests on the host, and
in what order to move it. The aim is the one `sys/umtx`, `sys/event` and `sys/vm` meet already: the rules in
a crate that knows neither the kernel nor the architecture, and the kernel around it.

Behavior reference: FreeBSD's `sys/kern/kern_fork.c`, `kern_exit.c`, `kern_proc.c`, `kern_sig.c`,
`kern_thread.c`, `kern_prot.c`, `sys_procdesc.c`.

## 1. What there is

`kernel/src/proc.rs` has 3,769 lines, and `Process` 66 fields. 75 files of `kernel/src` name `Process`.

| Part | Where | Uses | Movable |
|---|---|---|---|
| Relations: parents, children, reapers, orphans of a debugger, groups, sessions | `Tree`, `setsid`, `setpgid`, `pgrp_orphaned` | pids and a few flags | Yes |
| Life: from `fork` to the last reference to a zombie | `exited`, `zombie`, `reaped`, `status`, `zref`, `pd_files`; part of `exit`, `wait_child`, `pdwait`, `ProcDesc` | the relations; whom to signal and wake | Yes |
| Stops and single-threading | `Job`, `suspension`, `park`, `single`, `begin_stop`, ... | thread ids and counts; wakes and interrupts threads | Yes |
| Pending signals and dispositions | `Queue`, `Signals`, `ThreadSignals` in `signal/mod.rs` | `lib/base/abi` only | Yes |
| Whom a signal goes to, what the next one does | `send_as`, `next` in `signal/mod.rs` | the above, `ptrace`'s flags | Later: tracing has to be settled first |
| `fork`, `exec`, the resources `exit` gives back | `create`, `fork_with`, `exec`, `load_image`, `exit` | about 20 modules: files, memory, credentials, ktrace, timers, AIO, terminals, jails | No |
| Accessors of what a process owns | most of the rest | the owner of each thing | No |

There are no unit tests for any of it: `sched` has 15, `event` 16, `umtx` 13, `vm` 154, processes none. They are
tested by booting (`tests/user/`, kyua).

## 2. What is wrong with it

**A process's state is five flags.** `exited`, `zombie`, `reaped`, `vforked` and the bits of `zref` change one by
one, partly without the tree locked, and about 40 places outside `proc.rs` choose which one to ask. `wait` takes a child as
soon as `exited` is set, before `exit` has moved the child's own children; FreeBSD's waits for `PRS_ZOMBIE`. No effect a
program can see is known: `NOTE_EXIT` was not lost in 3,000 rounds, nor with 200 µs added after `exited`. There is no state for a child that is not complete yet
(`PRS_NEW`, which FreeBSD's `pfind` does not return).

**Relations are not under one lock.** Groups and sessions are numbers in each process, changed without the tree's lock and
looked up by walking all processes: about 30 places call `all()`, which takes a reference to every process there is. Each
`exit` does so for each group it could orphan.

**Whom to tell is worked out from an earlier look at the tree.** `exit` reads its parent before it locks the tree. If the parent
exits in between, and it kept no zombies, the child is a zombie of init's that init is not told of. Found by reading; not
reproduced.

**It differs from FreeBSD.** A check program, `procstate`, passes on 15.2 and finds the following on ours (x86_64). It
joins `tests/user` with the fixes, as the boot tier runs every program there:

| Call | FreeBSD 15.2 | Ours |
|---|---|---|
| `wait6` without `WEXITED`, the only child a zombie | `ECHILD` | collects it |
| `wait6(P_UID)` (and, by reading, `P_GID` and `P_JAILID`) | selects by it | `EINVAL` |
| `wait6(P_SID)` | selects by it | `EINVAL` |
| Collecting a child with its `SIGCHLD` blocked | the signal is no longer pending | still pending |
| `setpgid` of a child that has called `execve` | `EACCES` | moves it |
| `setpgid` of a grandchild | moves it | `ESRCH` |
| Exit of a child whose parent ignores `SIGCHLD` | its zombie goes to the reaper | to init, whoever the reaper is |

## 3. Where to cut

**Not at `Process`.** Moving the structure would need a trait for each of the 20 or so modules it holds something of, and would test
nothing that is hard. FreeBSD's formats (`kinfo_proc`, sysctl) stay in the kernel for the same reason: they are functions over
the state, and are at the edge already (`kernel/src/kinfo`).

**At the rules.** A crate `sys/process`, using `abi` and `alloc`, without locks, sleeping or `unsafe`:

- **`Family<P>`**: every process by pid, with its relations and its life. The kernel keeps it in one lock, with `P` =
  `Arc<Process>`.

  ```rust
  enum Life {
      Embryo,                 // forked, not running yet: not found by pid
      Running,
      Exiting,                // P_WEXIT: takes no signals, not collected yet
      Zombie(Exit, Holders),  // by its parent, its descriptor, or both
  }
  ```

  A reaped process is not in it. Its operations are FreeBSD's: `fork`, `exit`, `collect`, `attach`, `detach`,
  `close_descriptor`, `setpgid`, `setsid`, the reaper's. Each changes everything at once and returns **what the kernel is to do
  after unlocking**: whom to signal and with what, whom to wake, which processes are gone. Groups and sessions are maps in it, so
  that finding one is no walk.
- **`Job`**: what stops a process or holds its threads, and what its parent has yet to hear. The same form: `park(tid)`,
  `stop(sig)`, `single(tid, mode)` say whether to wait, whom to interrupt, whom to tell.
- **`Signals`** and its queues, moved as they are.

What hot paths read without a lock (`suspending`, `traced`, `capmode`, `space_id`) stays in `Process`. A copy of the life, for
`is_zombie` and `has_exited`, is written in one place, with the family locked.

**Tests.** Unit tests for each rule, FreeBSD's names in them, and one that runs random operations on a few processes and checks
after each:
- every process has a parent that is there, and is in that parent's list and no other;
- a zombie that nobody holds is gone, and one that somebody holds is not;
- whoever could collect a child was told since it last looked;
- a process's reaper is the nearest one above it, and a debugger's detach gives a child back.

## 4. Order

| Step | What | Checked by |
|---|---|---|
| 0 | The seven differences of section 2, in place | `procstate` |
| 1 | `Signals` and its queues to `sys/process` | unit tests; `tests/user/signals.c` |
| 2 | `Job` | unit tests; `threads`, `ptrace`, kyua's `ptrace_test` |
| 3 | `Family` with `Life`, the largest: `Tree`, `zref`, the tree half of `exit`, `wait_child`, `ProcDesc`, groups and sessions | the random test; `pdfork`, `pdopen`, `exitrace`, `procstate`, kyua's `sys/kern` |

Each step can be merged by itself. Step 1 is small and shows whether the form fits. Step 3 is where the value is: it
replaces the flags and the walks.

**Cost.** Nothing here is on the system call path. `fork`, `exec` and `exit` are measured by the process suite, and have to stay
within the 2% bound; step 3 should make `exit` cheaper on a system with many processes.

**Left out.** Tracing (`ptrace.rs`, 2,392 lines) reaches into all three; it keeps using them through `Process`. Moving `send_as`
and `next` is decided after step 2.
