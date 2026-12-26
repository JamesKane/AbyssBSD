# The process core as a crate

Status: steps 1 and 2 of three are built (`sys/process`: signal dispositions and queues, stops and single-threading);
step 3 is proposed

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
| Stops and single-threading | `Job` in `sys/process/src/job.rs`; `proc.rs` parks, interrupts and wakes the threads | `lib/base/abi` only | In the crate |
| Pending signals and dispositions | `Queue`, `Signals`, `ThreadSignals` in `sys/process/src/signal.rs` | `lib/base/abi` only | In the crate |
| Whom a signal goes to, what the next one does | `send_as`, `next` in `signal/mod.rs` | the above, `ptrace`'s flags | Later: tracing has to be settled first |
| `fork`, `exec`, the resources `exit` gives back | `create`, `fork_with`, `exec`, `load_image`, `exit` | about 20 modules: files, memory, credentials, ktrace, timers, AIO, terminals, jails | No |
| Accessors of what a process owns | most of the rest | the owner of each thing | No |

Only what is in the crate has unit tests. The rest is tested by booting (`tests/user/`, kyua).

## 2. What is wrong with it

**A process's state is six flags.** `exited`, `zombie`, `collectable`, `reaped`, `vforked` and the bits of `zref` change
one by one, partly without the tree locked, and about 40 places outside `proc.rs` choose which one to ask. There is no state for
a child that is not complete yet (`PRS_NEW`, which FreeBSD's `pfind` does not return).

**Relations are not under one lock.** Groups and sessions are numbers in each process, changed without the tree's lock and
looked up by walking all processes: about 30 places call `all()`, which takes a reference to every process there is. Each
`exit` does so for each group it could orphan.

**A group is orphaned by a look, not an event.** `pgrp_orphaned` asks whether a member has a parent in another group of the
session now. FreeBSD marks a group when it loses the last such parent (`orphanpg`), so a new session's group is not orphaned,
and a terminal's stop stops its leader; ours is not stopped.

**The order is kept by hand.** `exit` changes the tree, unlocks it, posts `SIGCHLD`, sets `collectable` and looks its parent
up again to wake it, as the parent can change at each step. FreeBSD holds `proctree_lock` and the parent's lock over all of it.
`tests/user/procstate.c` checks what a program sees of this, on FreeBSD too; nothing checks the steps in between.

**A stop starts when a thread takes the signal, not when it is sent.** `tdsendsignal` marks the process stopped at once, and
counts each thread in an interruptible sleep as stopped where it is. Ours stops once a thread has looked at its signals. Read
in FreeBSD's source, not compared by a program yet, two things follow:
- `kill(pid, SIGSTOP)` and `kill(pid, SIGCONT)` in a row, to a sleeping process, are a stop and a continue there, and the
  parent hears of the continue. Here the second often cancels the first, and the parent hears nothing.
- A process whose only thread waits for its `vfork` child is stopped within a second there, and here when the wait is over.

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
- **`Job`**: what stops a process or holds its threads, and what its parent has yet to hear. `suspension` says what a thread
  must do, `changed` whom to tell once one has parked or left, `single` whether to wait for the others. In the crate.
- **`Signals`** and its queues, with the count of what a process may queue, and what a process and one of its threads have
  between them: what is ready, and which signal is taken next. In the crate.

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
| 1 (built) | `Signals` and its queues in `sys/process` | unit tests; `tests/user/signals.c`, `sigqueues.c` |
| 2 (built) | `Job` in `sys/process` | unit tests; `threads`, `ptrace`, `jobnews`, kyua's `ptrace_test` |
| 3 | `Family` with `Life`, the largest: `Tree`, `zref`, the tree half of `exit`, `wait_child`, `ProcDesc`, groups and sessions | the random test; `pdfork`, `pdopen`, `exitrace`, `procstate`, kyua's `sys/kern` |

Each step can be merged by itself. Step 3 is where the value is: it
replaces the flags and the walks.

**Cost.** Nothing here is on the system call path. `fork`, `exec` and `exit` are measured by the process suite, and have to stay
within the 2% bound; step 3 should make `exit` cheaper on a system with many processes.

**Left out.** Tracing (`ptrace.rs`, 2,392 lines) reaches into all three; it keeps using them through `Process`. Moving `send_as`
and `next` is a decision of its own.
