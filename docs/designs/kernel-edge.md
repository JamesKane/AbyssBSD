# FreeBSD's formats at the kernel's edge

Status: survey; nothing of the proposal in §4 is built

FreeBSD's record formats (`kinfo_proc`, the `sysctl` encodings) are to be functions over the kernel's state: made when
someone asks, by code nothing else in the kernel depends on. This is how far that holds in `kernel/`, and what is worth
changing.

Behavior reference: FreeBSD's `sys/kern/kern_proc.c` (`fill_kinfo_*`, `pgrp_calc_jobc`).

## 1. What there is

`kernel/src` is 177 files and 108,000 lines, 10,200 of them the tests in `tests.rs`.

| Part | Lines | State |
|---|---|---|
| Process, file, memory and stack records: `kinfo/` | 2,800 | At the edge: filled from a `&Process` when asked. Four things point the wrong way (§2) |
| Network `sysctl` tree: `net/sysctl.rs` | 2,500 | At the edge: 176 registrations over state in `sys/net` and `sys/inet`. Connection lists are made in `sys/inet/src/export.rs`, from a copy taken under the table's lock |
| Other `sysctl` nodes | in 38 files | Each beside the state it shows, as `SYSCTL_PROC` is in FreeBSD |
| Record layouts | `lib/base/abi` | A crate without dependencies, checked against FreeBSD's headers by `abi-check` |

`Process` holds nothing that exists only to be printed, but for the program's name (`image`), which `ps` and core dumps
show.

## 2. What points the wrong way

| What | Where | Why it is wrong |
|---|---|---|
| Resource accounting: `Usage`, `process_usage`, `exit_usage`, `reaped`, `getrusage` | `kinfo/mod.rs`, used by `proc.rs`, `wait6`, `getrusage`, the terminal's status line | It is the process's state (`p_ru`, `p_cru`), and `wait6` is not a report. The process code depends on the report code for it |
| Who owns a memory object: `note_file`, `note_shm`, `Owner` | `kinfo/vm.rs`, called by `fs/mod.rs` and `fs/shm.rs` | Files record state in the report code whenever one is mapped |
| `sleepable()`, which makes a sleep token | `kinfo/mod.rs`, used by `geom_kern.rs` and `tty/` | General, and `unsafe` |
| `kern.msgbuf`, `kern.logsigexit` | `prison.rs` | Neither has to do with jails |

`Plain`, the promise that a record has no padding and no invalid values, is made in `kernel/` by 121 `unsafe impl`s, nearly
all for types of `lib/base/abi`. Whether it holds is a property of the layout, which the compiler can check where the type is
declared.

## 3. Fields of `kinfo_proc` that are always zero

Read in FreeBSD's source, not compared by a program. [Deviations](../overview/deviations.md) lists `ki_cow`; the kernel
addresses are left out on purpose.

| Field | FreeBSD gives | Shown by |
|---|---|---|
| `ki_fibnum` | The process's routing table, which `Process::fib` holds | `ps -o fib` |
| `ki_jobc` | Members of its group whose parent is in another group of the session | `ps -o jobc` |

`ki_swrss` is zero on FreeBSD 15.2 too: nothing sets `vm_swrss`.

## 4. What to change

1. **Fill `ki_fibnum` and `ki_jobc`**, with a test that also runs on FreeBSD. `ki_jobc` is a count over `Family`, so its rule goes
   into `sys/process` with a unit test.
2. **Turn the four dependencies of §2 round:** accounting to a module beside `proc.rs`, its sums (`ruadd`, `Usage` to
   `Rusage`) to `sys/process`; an object's owner to `mm/`; `sleepable` beside `Sleepable`'s other makers; the two nodes to
   the console and the signal code. Nothing a program sees changes.
3. **`Plain` in `lib/base/abi`**, implemented by a macro that checks at compile time that the fields' sizes add up to the
   type's and that each field is itself `Plain`. The `unsafe impl`s in `kernel/` become one, in the macro.

Not worth it: a crate for the fillers. They read some 20 modules of `kernel/`, so it would need a trait for each, and
what can go wrong in them is a wrong field, which a run beside FreeBSD finds and a unit test does not. The same holds for the
`sysctl` registrations.
