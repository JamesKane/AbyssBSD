# The process core as a crate

Status: steps 1, 2 and 3a are built (`sys/process`: signal dispositions and queues, stops and single-threading, relations
and life); step 3b, groups and sessions, is proposed

What the process code in `kernel/` consists of, which part of it can be a crate with tests on the host, and
in what order to move it. The aim is the one `sys/umtx`, `sys/event` and `sys/vm` meet already: the rules in
a crate that knows neither the kernel nor the architecture, and the kernel around it.

Behavior reference: FreeBSD's `sys/kern/kern_fork.c`, `kern_exit.c`, `kern_proc.c`, `kern_sig.c`,
`kern_thread.c`, `kern_prot.c`, `sys_procdesc.c`.

## 1. What there is

75 files of `kernel/src` name `Process`.

| Part | Where | Uses | Movable |
|---|---|---|---|
| Relations: parents, children, reapers, orphans of a debugger; life, from `fork` until reaped | `Family` in `sys/process/src/family.rs`; `proc.rs` keeps it in one lock, signals and wakes | nothing | In the crate |
| Groups and sessions | `setsid`, `setpgid`, `pgrp_orphaned` | the relations | Yes |
| Stops and single-threading | `Job` in `sys/process/src/job.rs`; `proc.rs` parks, interrupts and wakes the threads | `lib/base/abi` only | In the crate |
| Pending signals and dispositions | `Queue`, `Signals`, `ThreadSignals` in `sys/process/src/signal.rs` | `lib/base/abi` only | In the crate |
| Whom a signal goes to, what the next one does | `send_as`, `next` in `signal/mod.rs` | the above, `ptrace`'s flags | Later: tracing has to be settled first |
| `fork`, `exec`, the resources `exit` gives back | `create`, `fork_with`, `exec`, `load_image`, `exit` | about 20 modules: files, memory, credentials, ktrace, timers, AIO, terminals, jails | No |
| Accessors of what a process owns | most of the rest | the owner of each thing | No |

Only what is in the crate has unit tests. The rest is tested by booting (`tests/user/`, kyua).

## 2. What is wrong with it

**Groups are found by walking.** Groups and sessions are numbers in each process, changed without the family's lock and
looked up by walking all processes: about 30 places call `all()`, which takes a reference to every process there is. Each
`exit` does so for each group it could orphan.

**A group is orphaned by a look, not an event.** `pgrp_orphaned` asks whether a member has a parent in another group of the
session now. FreeBSD marks a group when it loses the last such parent (`orphanpg`), so a new session's group is not orphaned,
and a terminal's stop stops its leader; ours is not stopped.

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
      Embryo,      // forked, not running yet: not found by pid
      Running,
      Exiting,     // its status is set
      Announcing,  // it has left its children; its parent is being told
      Zombie,      // a wait finds it
  }
  ```

  Beside its life it has who holds its zombie: its parent, its descriptors, or both. A reaped process is not in it. Its
  operations are FreeBSD's: `fork`, `exit`, `wait` and `collect`, `attach`, `detach`, `describe` and `close` for descriptors,
  the reaper's. Each changes everything at once and returns **what the kernel is to do after unlocking**: whom to signal,
  whom to wake, which processes are gone. A parent's `SIGCHLD` is sent without the lock; a wait that comes before the zombie
  does finds it `Announcing`, and waits for it even with `WNOHANG`, as a handler hears of it once only. In the crate, but for
  groups and sessions, which are to be maps in it, so that finding one is no walk.
- **`Job`**: what stops a process or holds its threads, and what its parent has yet to hear. `suspension` says what a thread
  must do, `changed` whom to tell once one has parked or left, `single` whether to wait for the others. In the crate.
- **`Signals`** and its queues, with the count of what a process may queue, and what a process and one of its threads have
  between them: what is ready, and which signal is taken next. In the crate.

What hot paths read without a lock (`suspending`, `traced`, `capmode`, `space_id`) stays in `Process`. A copy of the life, for
`is_zombie` and `has_exited`, is written in one place, with the family locked.

**Tests.** Unit tests for each rule, FreeBSD's names in them, and one that runs random operations on a few processes and checks
after each:
- every process is in the list of its parent and no other, and none is lost or gone twice;
- a zombie that nobody holds is gone, and one that somebody holds is not;
- whoever has come to be able to collect a zombie is told;
- a process's reaper is one, and is not the process itself.

## 4. Order

| Step | What | Checked by |
|---|---|---|
| 1 (built) | `Signals` and its queues in `sys/process` | unit tests; `tests/user/signals.c`, `sigqueues.c` |
| 2 (built) | `Job` in `sys/process` | unit tests; `threads`, `ptrace`, `jobnews`, kyua's `ptrace_test` |
| 3a (built) | `Family` with `Life`: relations, the family's half of `exit`, `wait_child`, `ProcDesc` | unit tests, the random one; `pdfork`, `pdopen`, `exitrace`, `procstate`, kyua's `sys/kern` |
| 3b | Groups and sessions in `Family` | the same, and kyua's job control cases |

Each step can be merged by itself.

**Cost.** Nothing here is on the system call path. `fork`, `exec` and `exit` are measured by the process suite, and have to stay
within the 2% bound; step 3b should make `exit` cheaper on a system with many processes.

**Left out.** Tracing (`ptrace.rs`, 2,392 lines) reaches into all three; it keeps using them through `Process`. Moving `send_as`
and `next` is a decision of its own.
