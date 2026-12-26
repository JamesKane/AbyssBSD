# The process core as a crate

Status: built (`sys/process`: signal dispositions and queues, stops and single-threading, relations and life, groups and
sessions)

What the process code in `kernel/` consists of, which part of it can be a crate with tests on the host, and
in what order to move it. The aim is the one `sys/umtx`, `sys/event` and `sys/vm` meet already: the rules in
a crate that knows neither the kernel nor the architecture, and the kernel around it.

Behavior reference: FreeBSD's `sys/kern/kern_fork.c`, `kern_exit.c`, `kern_proc.c`, `kern_sig.c`,
`kern_thread.c`, `kern_prot.c`, `sys_procdesc.c`.

## 1. What there is

75 files of `kernel/src` name `Process`.

| Part | Where | Uses | Movable |
|---|---|---|---|
| Relations: parents, children, reapers, orphans of a debugger, groups, sessions; life, from `fork` until reaped | `Family` in `sys/process/src/family.rs`; `proc.rs` keeps it in one lock, signals and wakes | nothing | In the crate |
| Stops and single-threading | `Job` in `sys/process/src/job.rs`; `proc.rs` parks, interrupts and wakes the threads | `lib/base/abi` only | In the crate |
| Pending signals and dispositions | `Queue`, `Signals`, `ThreadSignals` in `sys/process/src/signal.rs` | `lib/base/abi` only | In the crate |
| Whom a signal goes to, what the next one does | `send_as`, `next` in `signal/mod.rs` | the above, `ptrace`'s flags | Later: tracing has to be settled first |
| `fork`, `exec`, the resources `exit` gives back | `create`, `fork_with`, `exec`, `load_image`, `exit` | about 20 modules: files, memory, credentials, ktrace, timers, AIO, terminals, jails | No |
| Accessors of what a process owns | most of the rest | the owner of each thing | No |

Only what is in the crate has unit tests. The rest is tested by booting (`tests/user/`, kyua).

## 2. When a stop starts

When its signal is sent, as in `tdsendsignal`, if stopping is what the signal does: `Process::begin_stop`, called by `send_as`.

- **Threads in a sleep that a signal can end are held where they are** and count as stopped at once (`sig_suspend_threads`). So
  `kill(pid, SIGSTOP)` and `kill(pid, SIGCONT)` in a row, to a sleeping process, are a stop and a continue, and the parent hears of
  both. A held thread that is woken does not go on before the hold ends (`UserThread::asleep`); one that is not sleeps on.
- **The others are interrupted**, and park at the boundary or where they would sleep. The parent hears once the last has.
- A sleep that defers stops (`sleep_deferring`, FreeBSD's `sigdeferstop`) is not held: its thread has what others need.
- While one thread wants to be alone (`thread_single`) none is held: they have to come to the boundary.
- A thread takes a stop signal itself only if the signal had to wait: it was blocked, or the process is a `vfork` child whose parent
  waits (`P_PPWAIT`). A traced process's signals go to its debugger.

`tests/user/jobnews.c` checks this, here and on FreeBSD 15.2.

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
      Leaving,     // it has begun to exit: nobody traces it any more
      Exiting,     // its status is set, and `NOTE_EXIT` told
      Announcing,  // it has left its children; its parent is being told
      Zombie,      // a wait finds it
  }
  ```

  Beside its life it has who holds its zombie: its parent, its descriptors, or both. A reaped process is not in it. Its
  operations are FreeBSD's: `fork`, `exit`, `wait` and `collect`, `attach`, `detach`, `describe` and `close` for descriptors,
  the reaper's. Each changes everything at once and returns **what the kernel is to do after unlocking**: whom to signal,
  whom to wake, which processes are gone. A parent's `NOTE_EXIT` and `SIGCHLD` are sent without the lock; a wait that comes before
  the zombie does finds it `Exiting` or `Announcing`, and waits for it even with `WNOHANG`, as each is told once only.
  Debuggers can make a cycle of parents, so every walk along them has an end of its own. A group is
  a map entry with its members, there until the last is reaped, and its number and its session's are given to no new process
  as long. It is orphaned by an event, as on FreeBSD (`orphanpg`): its last member with a parent in another group of the
  session leaves, or that parent exits; a new session's group is not. In the crate.
- **`Job`**: what stops a process or holds its threads, and what its parent has yet to hear. `suspension` says what a thread
  must do, `changed` whom to tell once one has parked or left, `single` whether to wait for the others. In the crate.
- **`Signals`** and its queues, with the count of what a process may queue, and what a process and one of its threads have
  between them: what is ready, and which signal is taken next. In the crate.

What hot paths read without a lock (`suspending`, `traced`, `capmode`, `space_id`) stays in `Process`. A copy of the life, for
`is_zombie` and `has_exited`, is written in one place, with the family locked.

A signal to a group and a `fork` in it exclude each other by a gate the kernel keeps (`GroupHold`, for `pg_killsx`): `fork`
restarts if its process has a signal to handle, so its child is among the members that are signalled or is not made.

**Tests.** Unit tests for each rule, FreeBSD's names in them, and one that runs random operations on a few processes and checks
after each:
- every process is in the list of its parent and no other, and none is lost or gone twice;
- a zombie that nobody holds is gone, and one that somebody holds is not;
- whoever has come to be able to collect a zombie is told;
- a process's reaper is one, and is not the process itself;
- a process is in one group, no group is empty, and the numbers in use are those that name something.

## 4. Order

| Step | What | Checked by |
|---|---|---|
| 1 (built) | `Signals` and its queues in `sys/process` | unit tests; `tests/user/signals.c`, `sigqueues.c` |
| 2 (built) | `Job` in `sys/process` | unit tests; `threads`, `ptrace`, `jobnews`, kyua's `ptrace_test` |
| 3 (built) | `Family` with `Life`: relations, groups and sessions, the family's half of `exit`, `wait_child`, `ProcDesc` | unit tests, the random one; `pdfork`, `pdopen`, `exitrace`, `procstate`, `jobnews`, `kinship`, kyua's `sys/kern` |

Each step can be merged by itself.

**Cost.** Nothing here is on the system call path. `fork`, `exec` and `exit` are measured by the process suite, and have to stay
within the 2% bound. `exit` walks the groups of the process and its children, not all processes.

**Left out.** Tracing (`ptrace.rs`, 2,392 lines) reaches into all three; it keeps using them through `Process`. Moving `send_as`
and `next` is a decision of its own.
