# The process core as a crate

Status: step 1 of three is built (`sys/process`: signal dispositions and queues); the rest is proposed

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
| Pending signals and dispositions | `Queue`, `Signals`, `ThreadSignals` in `sys/process/src/signal.rs` | `lib/base/abi` only | In the crate |
| Whom a signal goes to, what the next one does | `send_as`, `next` in `signal/mod.rs` | the above, `ptrace`'s flags | Later: tracing has to be settled first |
| `fork`, `exec`, the resources `exit` gives back | `create`, `fork_with`, `exec`, `load_image`, `exit` | about 20 modules: files, memory, credentials, ktrace, timers, AIO, terminals, jails | No |
| Accessors of what a process owns | most of the rest | the owner of each thing | No |

Only the signal queues and dispositions have unit tests. The rest is tested by booting (`tests/user/`, kyua).

## 2. What is wrong with it

**A process's state is six flags.** `exited`, `zombie`, `collectable`, `reaped`, `vforked` and the bits of `zref` change
one by one, partly without the tree locked, and about 40 places outside `proc.rs` choose which one to ask. There is no state for
a child that is not complete yet (`PRS_NEW`, which FreeBSD's `pfind` does not return).

**Relations are not under one lock.** Groups and sessions are numbers in each process, changed without the tree's lock and
looked up by walking all processes: about 30 places call `all()`, which takes a reference to every process there is. Each
`exit` does so for each group it could orphan.

**The order is kept by hand.** `exit` changes the tree, unlocks it, posts `SIGCHLD`, sets `collectable` and looks its parent
up again to wake it, as the parent can change at each step. FreeBSD holds `proctree_lock` and the parent's lock over all of it.
`tests/user/procstate.c` checks what a program sees of this, on FreeBSD too; nothing checks the steps in between.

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
- **`Signals`** and its queues, with what a process and one of its threads have between them: what is ready, and which
  signal is taken next. In the crate.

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
| 1 (built) | `Signals` and its queues in `sys/process` | unit tests; `tests/user/signals.c` |
| 2 | `Job` | unit tests; `threads`, `ptrace`, kyua's `ptrace_test` |
| 3 | `Family` with `Life`, the largest: `Tree`, `zref`, the tree half of `exit`, `wait_child`, `ProcDesc`, groups and sessions | the random test; `pdfork`, `pdopen`, `exitrace`, `procstate`, kyua's `sys/kern` |

Each step can be merged by itself. Step 3 is where the value is: it
replaces the flags and the walks.

**Cost.** Nothing here is on the system call path. `fork`, `exec` and `exit` are measured by the process suite, and have to stay
within the 2% bound; step 3 should make `exit` cheaper on a system with many processes.

**Where signals differ from FreeBSD.** The rules of step 1 are those the kernel had; compared with 15.2's `kern_sig.c`, they
differ in these, all from reading:

| Ours | FreeBSD |
|---|---|
| `exec` leaves an ignored `SIGCHLD` ignored | It goes back to its default (`execsigs`), so a program started that way can collect its children |
| `SIGCONT` is dropped when sent, unless caught | It is never in `ps_sigignore`: a blocked one waits, for `sigwait` and `sigpending` |
| The limit on queued signals is each queue's, and counts a child's `SIGCHLD`, timers and AIO | It is the process's, its threads' queues included, and these have a place of their own (`KSI_EXT`) |
| A child's `SIGCHLD` has `si_uid` 0 | The child's real user (`sigparent`) |
| `sigaction` takes any flags and gives them back | Unknown ones with a handler are `EINVAL`; `SA_SIGINFO` goes without a handler, `SA_NOCLD*` for all but `SIGCHLD`; a signal never set reports `SA_RESTART` |
| A `SIGSTOP` the debugger hands on is queued twice, so that the debugger would see it again | Once (`sq_kill`) |
| A terminal's stop sent to an orphaned group is dropped also while blocked, and cancels a pending `SIGCONT` | It waits if blocked; a dropped one cancels nothing (`tdsendsignal`) |

**Left out.** Tracing (`ptrace.rs`, 2,392 lines) reaches into all three; it keeps using them through `Process`. Moving `send_as`
and `next` is decided after step 2.
