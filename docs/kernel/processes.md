# Processes and the multi-user system

Status: built

What the kernel provides so that stock FreeBSD 15.x `/sbin/init` runs `rc` and reaches multi-user
`login:`: processes and threads, umtx, run-time linking, events, sockets, terminals, the security
model, the system boot and observability.

Behavior reference: FreeBSD's `sys/kern` and `sys/vm`, `libexec/rtld-elf`, `lib/libthr`,
`sbin/init`, `libexec/rc`.

## 1. Goals and non-goals

### 1.1 Goals

- **Unmodified base.** `base.txz` extracted onto the root file system boots multi-user: rtld, libc,
  libthr, `init`, `rc`, `devd`, `syslogd`, `cron`, `getty` and `login` with PAM, on the serial console
  and `ttyv0`. No program is patched or rebuilt. `/etc` is stock except what `bsdinstall` writes
  (`rc.conf` hostname, `fstab`).
- **The interfaces those programs reach**, at FreeBSD's semantics: system calls, sysctl nodes, ioctls,
  and every structure checked against FreeBSD's headers (§13).

### 1.2 Not built

- The MAC framework, `audit`, and `rctl`/`racct`: their calls answer as on a kernel without them.
- `ksem_*` (libc builds POSIX semaphores on umtx `SEM2` and files).
- `RB_REROOT` (§11.4).
- Linux and 32-bit ABIs (permanent).

## 2. Principles

1. **The source answers, the boot checks.** What a program needs is read from its FreeBSD source.
   The first use of anything unimplemented (system call, sysctl node, ioctl, `fcntl`, `procctl`,
   socket option, `sysarch`) is logged once per program (`first use: <kind> <what> by <program>`). The
   multi-user boot test fails on any such line not in `tests/multiuser/absent.txt`, which lists what
   FreeBSD lacks too and programs only probe.
2. **A process is its threads**, with FreeBSD's division of state (§4).
3. **One readiness source per object.** Everything a descriptor can wait for publishes through one
   type, `Notify`, that both `poll`/`select` and kqueue hang off (§7.2).
4. **Rights are types at the descriptor boundary.** A lookup states the Capsicum rights it needs.
   Privilege is a typed `priv_check`, never `euid == 0` (§10.1).
5. **The socket layer is protocol-neutral.** Nothing UNIX-specific is in the socket or buffer code.
6. **Host-testable cores** for parts with tricky state (umtx queues, knote states, socket buffers and
   the descriptor collector, rights algebra).

## 3. Crates

| Crate | Contents |
|---|---|
| `lib/base/abi` | Every structure and constant crossing the boundary, including Capsicum rights, jail parameters, kinfo and ktrace records, `umutex`/`ucond`/`urwlock`/`_usem2` |
| `lib/base/plain` | The promise that a record may be copied to and from a program as its bytes, which the compiler checks ([design](../designs/kernel-edge.md) §3) |
| `lib/data/elf` | ELF parsing and notes, fuzzed |
| `sys/process` | Signal dispositions, and the queues of signals waiting for delivery (§4.4); stops and single-threading; parents, children, debuggers, reapers, groups, sessions, a process's life until it is reaped, and what it has used ([design](../designs/process-core.md)) |
| `sys/umtx` | Keys, wait chains, mutex, condvar, rwlock and semaphore protocols, priority inheritance and protection, robust lists (§5) |
| `sys/event` | `Notify`, knotes, the kqueue state machine, `poll`/`select` collection (§7) |
| `sys/socket` | Sockets, socket buffers, control messages, UNIX domain, the in-flight rights collector (§8) |
| `sys/security` | Credentials and privilege (§10.1) |
| `sys/inet`, `sys/tcp` | Internet protocols ([networking.md](../net/networking.md)) |
| `sys/tty` | Line discipline and device layer (§9) |
| `sys/aio` | AIO bookkeeping (§7.6) |

The process, thread, credential, exec, jail, Capsicum and ktrace glue is in `kernel/src`.

## 4. Processes and threads

### 4.1 State

| Process (`struct proc`) | Thread (`struct thread`) |
|---|---|
| Address space, descriptors, cwd and root, credential, limits, process group and session, children, `P_*` flags, signal actions, process-wide pending set, ktrace vnode and mask, jail, `cpuset` default, rusage of exited threads | tid, signal mask, thread pending set, alternate stack, TLS base, user context, rusage, name, `cpuset`, rtprio, umtx state (robust lists, contested PI mutexes, inherited priority), `sigfastblock` word, system call in progress |

A user thread is a `sched::Thread` with a user part owned by its process. Thread IDs are allocated
as FreeBSD's `tid_alloc` does: from `NO_PID` (100000), the lowest free after the last given, bounded
by `kern.maxthread`, so a tid is never a pid.

### 4.2 Creation and exit

- `thr_new` builds a thread from `struct thr_param` (stack, TLS base, entry, argument, where to store
  the tid). `thr_create` is the old form.
- `thr_exit(state)` stores 1 at `state` and wakes it with `UMTX_OP_WAKE` (libthr joins on it), walks
  the robust lists (§5.4), and leaves. The last thread's `thr_exit` returns instead, and libthr calls
  `exit(0)`.
- `thr_kill`, `thr_kill2`, `thr_suspend`, `thr_wake`, `thr_set_name`, `thr_self`.
- `kern.threads.max_threads_per_proc` (1500) and `kern.maxthread` limit creation.

### 4.3 Single-threading

FreeBSD's `thread_single` as one operation:

| Mode | Use |
|---|---|
| Exit (`SINGLE_EXIT`) | Other threads are woken from interruptible sleeps and exit at the user boundary; uninterruptible sleeps finish first |
| Boundary (`SINGLE_BOUNDARY`) | Exec and core dumps: the others stop at the boundary; exec then makes them exit, a dump lets them go on |
| No exit (`SINGLE_NO_EXIT`) | Operations needing a quiet process |

`fork` copies only the calling thread; `vfork` suspends only it. A thread being single-threaded out
holds no sleepable lock at the boundary.

### 4.4 Signals

- A process signal goes to the process pending set and to one thread that does not block it (FreeBSD's
  `sigtd`); a thread-directed signal to that thread's set.
- `sigprocmask` is per thread; `sigwait` and friends take from both sets.
- A stop starts when its signal is sent: threads asleep are held where they are, the others park on their way out
  ([design](../designs/process-core.md), §2). It stops every thread; `SIGKILL` reaches threads in any sleep.

### 4.5 TLS and the user context

- amd64: FS and GS base are per thread. With FSGSBASE the kernel enables it for user mode; the switch
  saves with `rdfsbase`/`wrfsbase` (else MSRs) only when the incoming base differs.
  `sysarch(AMD64_SET_FSBASE, ...)` stays.
- arm64: `TPIDR_EL0` is saved per thread; `TPIDRRO_EL0` is 0. Signal context includes SVE.

### 4.6 Limits and accounting

Each `RLIMIT_*` is enforced where FreeBSD enforces it: `NPROC` at fork (per real uid and jail),
`NOFILE` at descriptor allocation, `DATA` and `AS` in the map, `STACK` as it grows, `FSIZE` with
`SIGXFSZ`, `CPU` with `SIGXCPU` then `SIGKILL`, `CORE`, `MEMLOCK`, and `SWAP`
([memory.md §6](memory.md#6-reservations-and-per-user-limits)). `getrusage` and `wait6` sum per-thread
time. Login classes are recorded on the credential.

## 5. umtx

All of FreeBSD 15's `_umtx_op` operations, in `sys/umtx`, host-tested against a model.

### 5.1 Keys

A **private** key is (address space, address); a **shared** key is (memory object, offset), found by
a write lookup of the map, holding the object while in use. A shared key is used when the object
(flags such as `USYNC_PROCESS_SHARED`) or the operation says so and the word is in a shared mapping,
else a private one, as `umtx_key_get` decides.

### 5.2 Queues

Keys hash to a fixed array of chains, each a sleepable lock and a list of queues, one per key with
waiters. A chain's `busy` mark serializes operations that read and write user memory around a sleep
(a fault may sleep), so the user word is never read under a spin lock. A waiter is queued before the
word is compared, so no wake is lost.

### 5.3 Mutexes

- **Normal:** the contested bit, sleep, handoff on unlock.
- **Priority inheritance:** each contested mutex records its owner; a blocked thread lends priority
  along the chain through the scheduler's lent-priority interface (the one turnstiles use). Chains are
  walked with a bound; cycles are `EDEADLK`.
- **Priority protection:** ceilings, `UMTX_OP_SET_CEILING`, privilege for ceilings above the caller's
  priority.

### 5.4 Robust mutexes

`UMTX_OP_ROBUST_LISTS` registers three list heads per thread. At thread exit or exec, the kernel walks
each list with a bound, marks owned mutexes `UMUTEX_RB_OWNERDEAD` and wakes one waiter. A mutex not
made consistent becomes `UMUTEX_RB_NOTRECOV` on unlock. Shared robust mutexes work across processes.

### 5.5 Condvars, rwlocks, semaphores, shared memory

`CV_WAIT`/`SIGNAL`/`BROADCAST` (any clock), reader/writer locks with writer preference flags,
`SEM2_WAIT`/`WAKE`, `NWAKE_PRIVATE`, `UMTX_OP_SHM` (an anonymous shared object per key for
process-shared pthread objects, freed with the key's object), absolute, relative and minimum
timeouts.

### 5.6 POSIX and System V IPC

- `shm_open2` (`SHM_ANON`, so `memfd_create`, with seals), `shm_unlink`, `shm_rename`: memory objects
  in a per-jail table. `SHM_LARGEPAGE` is not built.
- System V shared memory, semaphores and message queues, with FreeBSD's `kern.ipc` default limits.

## 6. Run-time linking

### 6.1 Dynamic executables

`ET_DYN` executables load at a random base when `kern.elf64.aslr.pie_enable` says so, the
`PT_INTERP` interpreter at another. The auxiliary vector carries `AT_BASE`, `AT_ENTRY`, `AT_PHDR`,
`AT_PHENT`, `AT_PHNUM`, `AT_EXECPATH`, `AT_EHDRFLAGS`, `AT_BSDFLAGS`, `AT_HWCAP`/`2`, `AT_OSRELDATE`,
`AT_CANARY`, `AT_PAGESIZES`, `AT_TIMEKEEP`, `AT_STACKPROT`, `AT_ARGC`/`ARGV`/`ENVC`/`ENVV`,
`AT_PS_STRINGS`, `AT_FXRNG`, `AT_KPRELOAD`, `AT_USRSTACKBASE`/`LIM`. Running `ld-elf.so.1` directly
works. `NT_FREEBSD_FEATURE_CTL` sets ASLR, `PROT_MAX` and stack-gap opt-outs per binary.

### 6.2 What rtld needs from the VM

- `MAP_GUARD` reservations replaced by `MAP_FIXED`, `MAP_EXCL`, `MAP_ALIGNED_SUPER`, `PROT_MAX`.
- RELRO: `mprotect` splitting entries, with private pages staying private copies.
- Grow-down `MAP_STACK` regions up to `RLIMIT_STACK` (`MAXSSIZ`), with
  `security.bsd.stack_guard_page` and the stack gap.
- `ETXTBSY` for a text file opened for writing; text shared through the file's page cache object.

### 6.3 The rest

`utrace` goes to ktrace (§12.2). `kern.elf64.*`, `kern.osreldate`, `kern.ps_strings`,
`kern.usrstack` and `kern.proc.auxv` are served. `dlopen` of PAM modules is ordinary loading.

## 7. Descriptors and events

### 7.1 Files

Descriptor kinds: vnode, pipe, FIFO, device, process descriptor, socket, kqueue, pty master, shared
memory, timerfd, eventfd. Each implements one operations trait (`read`, `write`, `ioctl`, `stat`,
`poll`, `kqfilter`, `close`, `fill_kinfo`). Descriptors carry their Capsicum rights (§10.3).
`/dev/fd/0`-`2` are in devfs, and `fdescfs` mounts.

### 7.2 `Notify`

Each object's `Notify` holds the threads in `poll`/`select` on it and the attached knotes. The object
calls `notify` with its own lock held; knote filters run then and only read state. Waiters re-collect
after waking. This keeps the event layer a leaf of every object's lock order.

It also holds whom the object signals, once a program has asked (`event::Sigio`: the owner `F_SETOWN`
names, and `O_ASYNC`): a notification then sends `SIGIO` as well, after the lock. An object nobody has
asked pays nothing, as the owner counts as one more waiter. `notify_quietly` is for the changes FreeBSD
does not signal. The kernel supplies the owners (`kernel/src/signal/sigio.rs`): a process or a group,
neither kept alive, so a later one of the same number is never signalled. Terminals, `/dev/sysmouse`,
`bpf`, `tun` and the log devices hold a `Sigio` of their own and say when it sends; `hidraw` holds the
one process that asked.

### 7.3 poll and select

`poll`, `ppoll`, `select`, `pselect` collect state, register if nothing is ready, and sleep once;
the `p` forms swap the signal mask atomically. Errors and end-of-file results follow FreeBSD per
object type.

### 7.4 kqueue

- `kqueue`, `kqueuex` (`KQUEUE_CLOEXEC`, `KQUEUE_CPONFORK`), `kevent`, with FreeBSD's knote states
  and flags, as a state machine in `sys/event`.
- Filters: `EVFILT_READ`, `WRITE`, `EMPTY`; `VNODE` (the VFS raises the `NOTE_*`); `PROC` (`EXIT`,
  `FORK`, `EXEC`, `TRACK`); `PROCDESC`; `SIGNAL`; `TIMER`; `USER`; `FS`; `AIO`, `LIO`.
- A kqueue is pollable and nests. Closing a descriptor detaches its knotes; `fork` drops kqueues
  unless `KQUEUE_CPONFORK`.

### 7.5 Timers and clocks

`setitimer`, POSIX timers (`SIGEV_SIGNAL`, `SIGEV_THREAD_ID`), `timerfd`, `eventfd`,
`clock_nanosleep` with `TIMER_ABSTIME`, `settimeofday`, `clock_settime`, `adjtime`, `ntp_adjtime`
(privileged, securelevel-limited), `clock_getcpuclockid2`.

While a process is stopped, by a signal or its debugger, its interval timers, POSIX timers and `EVFILT_TIMER`s fire
once more at most: the next expiry is worked out, but the callout stays unarmed (`held`). When it continues, what came
due is told or counted before its threads are woken (`timers::go_on`). An expiry decides under the timer's lock, and
the stop ends before `go_on` takes that lock, so no timer is left behind. A `timerfd` goes on, as FreeBSD's does. A
POSIX timer's overruns are counted until its signal is delivered.

The clock is disciplined as FreeBSD's: `ntp_adjtime`/`ntp_gettime` drive the PLL/FLL and leap-second
state machine (kern_ntptime.c); `adjtime` slews at 500 ppm (5000 ppm while more than a second is
left). Each windup crossing a second hands it to the discipline and rescales the counter. Kernel
timers stay on the raw counter, lengthened while the clock runs slow. `CLOCK_TAI` needs `ntpd`'s TAI
offset (`EINVAL` without one).

### 7.6 Asynchronous I/O

`aio_*` and `lio_listio`. Bookkeeping is in `sys/aio`, I/O in `kernel/src/aio.rs`. Files and disks go
to `aiodN` kernel threads that borrow the requester's address space. Only regular files and
directories on local file systems, and disks given whole sectors, are safe there; anything else is
`EOPNOTSUPP` unless `vfs.aio.enable_unsafe`. Sockets have a queue per buffer worked without blocking
by `soaiodN` threads. Completion is by signal or kevent; exit and exec cancel what waits and wait for
what runs.

## 8. Sockets

### 8.1 The socket layer

A `Socket` has a typed state, send and receive buffers, generic `SO_*` options and a protocol, which
implements FreeBSD's `pr_*` operations and flags (`PR_ATOMIC`, `PR_ADDR`, `PR_CONNREQUIRED`,
`PR_RIGHTS`). The system calls know only this layer. Buffers follow FreeBSD's water marks and
`kern.ipc.maxsockbuf`. Readiness goes through `Notify`.

### 8.2 UNIX domain

- Stream, seqpacket and datagram, bound in the file system or from `socketpair`. Connect checks write
  permission on the vnode and queues on the listener within its backlog.
- Stream and seqpacket sends append to the **peer's** receive buffer, limited by its space.
- Control messages `SCM_RIGHTS`, `SCM_CREDS`, `SCM_CREDS2`, timestamps; options `LOCAL_PEERCRED`,
  `LOCAL_CREDS`, `LOCAL_CREDS_PERSISTENT`, `LOCAL_CONNWAIT`.

### 8.3 Passing descriptors

A descriptor in flight holds its file and rights. Cycles are found by a mark-and-sweep collector over
in-flight UNIX sockets, run when one closes (FreeBSD's `unp_gc`). In-flight limits apply, and
receiving past `RLIMIT_NOFILE` truncates with `MSG_CTRUNC`.

### 8.4 Internet sockets and loopback

`AF_INET`, `AF_INET6`, routing sockets and netlink are described in
[networking.md](../net/networking.md). `lo0` is attached at boot and configured as `rc.d/netif`
leaves it (`127.0.0.1/8`, `::1`, `fe80::1%lo0`), so programs that run before `rc` find it.

## 9. Terminals

### 9.1 The device layer

The line discipline sits on a device (FreeBSD's `ttydevsw`): open, close, outwakeup, inwakeup, ioctl,
param, modem, free. UARTs, `vt` windows and pseudo-terminals are devices; writers wait on queue space.
Deviation: the console UART's output is written as it is queued, so only `^S` makes its writers wait.

### 9.2 Pseudo-terminals

`posix_openpt` returns a master and creates `/dev/pts/N`, owned by the real user, group `tty`, mode
0620. There is no `/dev/ptmx` (as on FreeBSD's GENERIC). `grantpt`, `unlockpt`, `ptsname` are master
ioctls. Packet mode, window size and `SIGWINCH`, and end of file and `POLLHUP` on last close follow
FreeBSD.

### 9.3 Revocation and the console

- `revoke(2)`: a revoked vnode's files fail with `ENXIO` or read end of file. A session leader's exit
  revokes the controlling terminal's other descriptors.
- `/dev/console` and kernel messages follow `boothowto` (`RB_SERIAL`, `RB_MULTIPLE`).
- The console UART is `ttyu0` (with `.init`/`.lock` and `cuau0`), so `getty` runs on it from the stock
  `/etc/ttys`.
- Ctrl-Alt-Del, Ctrl-Alt-Backspace and the power button send `init` FreeBSD's signals.

## 10. Credentials and security

### 10.1 Privilege

`priv_check(cred, Priv)` with FreeBSD's `PRIV_*` numbers: the superuser policy
(`security.bsd.suser_enabled`), the jail policy (§10.4) and securelevel (§10.5).
`security.bsd.see_other_uids`, `see_other_gids`, `see_jail_proc`, `unprivileged_proc_debug` and
`hardlink_check_*` are honored.

### 10.2 Set-id execution

A set-id exec changes effective and saved ids and marks `P_SUGID` (for `issetugid` and rtld), unless
the mount is `nosuid`, the process is traced, or `PROC_NO_NEW_PRIVS` is set. Descriptors 0-2 are
opened on `/dev/null` if closed. `setlogin` belongs to the session; `setcred` is supported.

### 10.3 Capsicum

- Each descriptor carries FreeBSD's `filecaps` (rights, ioctl list, `fcntl` mask). Lookups state the
  rights needed; lacking them is `ENOTCAPABLE`. Limit calls only narrow. Rights travel with `dup`,
  `fork` and `SCM_RIGHTS`.
- `cap_enter` sets capability mode on the credential: calls not `CAPENABLED` in `syscalls.master` fail
  with `ECAPMODE` (generated table), lookups are relative only with no `..` above the start, and
  sysctl is limited to capability-safe nodes. `PROC_TRAPCAP_CTL` sends `SIGTRAP` instead; ktrace
  records `KTR_CAPFAIL`.
- It is on the boot path: `syslogd`, `dumpon`, `savecore`, `logger` and many tools enter capability
  mode, often through `libcasper` helpers over `SCM_RIGHTS` socket pairs.

### 10.4 Jails

- A prison tree under `prison0`, each with id, name, root vnode, host and domain name, securelevel,
  `enforce_statfs`, `children.max`, `allow.*`, `persist`, `devfs_ruleset`.
- `jail`, `jail_set`, `jail_get`, `jail_attach`, `jail_remove` and jail descriptors.
- VNET jails have their own network stack ([networking.md](../net/networking.md)).
- Isolation: process visibility, paths that never leave the root, `statfs` filtering, hostname
  sysctls, the jail privilege policy.
- Not built: hierarchical jail resource limits; jail descriptors take no `kevent`; System V IPC is
  shared with the host ([deviations.md](../overview/deviations.md)).

### 10.5 Securelevel

`kern.securelevel` only rises at run time. At 1: system immutable and append-only flags cannot be
cleared, mounted disks' raw devices cannot be written, `/dev/mem` and `/dev/io` refuse writes. At 2:
no disk device opens for writing while mounted and the clock cannot step backwards. At 3 as FreeBSD.

### 10.6 Process control

`procctl` with FreeBSD 15's commands: the reaper set, `TRACE_CTL`, `TRAPCAP_CTL`, `PDEATHSIG_CTL`,
`ASLR_CTL`, `PROTMAX_CTL`, `STACKGAP_CTL`, `NO_NEW_PRIVS_CTL`, `WXMAP_CTL`, `LOGSIGEXIT_CTL`,
`SPROTECT`, and their status queries.

### 10.7 ACLs and extended attributes

UFS2 extended attributes (`di_extb`) with POSIX.1e and NFSv4 ACLs in them, so `getfacl`, `setfacl`
and `tar --acls` work on a mount with `acls` or `nfsv4acls`.

## 11. The system: init, rc and services

### 11.1 Boot

The kernel runs `init` from `init_path` (`/sbin/init:/sbin/oinit:/sbin/init.bak:/rescue/init`) as
pid 1 with `/dev/console` on 0-2. `boot -s` (`RB_SINGLE`) makes init ask for a shell. The loader's
environment is the kernel environment (`kenv(2)`). With no init to execute, the kernel starts
`/rescue/sh` where FreeBSD panics; `abyss.shell=1` asks for it. The kernel mounts only the root; `rc`
mounts the rest from `fstab`.

### 11.2 What rc needs

| Area | Scripts | Kernel |
|---|---|---|
| File systems | `fsck`, `root`, `mountcritlocal`, `tmp`, `var`, `cleanvar` | `fsck -p` on the read-only root (raw reads of a mounted disk), `mount -u -o rw /`, `mount -a`, tmpfs, the ESP on `/boot/efi` |
| Devices | `devfs`, `devd`, `devmatch`, `kldxref`, `moused` | devfs rules (`DEVFSIO_*`), `/dev/devctl`, `/dev/devctl2`, `kldstat`/`kern.module_path` |
| System state | `hostid`, `random`, `adjkerntz`, `sysctl`, `hostname`, `dumpon`, `savecore`, `ldconfig`, `motd`, `dmesg`, `utx` | `kern.hostuuid`, `/dev/random`, `machdep.adjkerntz`, `kern.msgbuf`, `DIOCSKERNELDUMP` ([dumps.md](dumps.md)) |
| Services | `syslogd`, `newsyslog`, `cron`, `virecover`, `sendmail` | UNIX sockets, `/dev/klog`, kqueue, Capsicum and `libcasper`, `setlogin`, loopback INET sockets (`syslogd -s` needs them) |
| Network | `netif`, `routing`, `netoptions`, `defaultroute` | `lo0`, netlink and interface ioctls, the `net.*` sysctls, `kern.features.inet`/`inet6` |
| Logins | `init` with `/etc/ttys` | `getty` on `ttyu0` and `ttyv0`-`7`, `login` with PAM, `setusercontext`, `utmpx` |

### 11.3 devd and devctl

`/dev/devctl` is a single-reader queue of FreeBSD's event lines from the driver model, with the
`hw.bus.devctl_queue` limit and disable sysctl. `/dev/devctl2` serves `devctl(8)`'s ioctls.

### 11.4 Shutdown

`reboot(2)` with `RB_HALT`, `RB_POWEROFF`, `RB_POWERCYCLE`, `RB_NOSYNC`: the kernel syncs, unmounts
every file system (UFS2 left clean) and powers off or resets through ACPI or PSCI. `shutdown -p`,
`halt`, `reboot` and Ctrl-Alt-Del work. `RB_REROOT` is `EOPNOTSUPP`, so `reboot -r` fails. Device
I/O does not hold the descriptor's offset lock (FreeBSD's `FOF_NOLOCK`), so a console write is not
held behind a read sleeping on the same descriptor.

## 12. Observability

### 12.1 Process information

`kern.proc` (threads, sizes, wait channel, CPU estimates, login, class, jail, terminal),
`kern.proc.filedesc`, `vmmap`, `kstack`, `rlimit`, `umask`, `osrel`, `sigtramp`, `auxv`, `ps_strings`,
`cwd`, `groups`, `env`, `args`, `sigfastblk`, so `ps`, `top`, `procstat` and `fstat` work. Also
`vm.stats.*`, `vm.vmtotal`, `vm.loadavg`, `kern.cp_time(s)`, `vm.swap_info`, and the `^T` line.

### 12.2 ktrace

`ktrace(2)` records `SYSCALL`, `SYSRET`, `NAMEI`, `GENIO`, `PSIG`, `CSW`, `USER`, `STRUCT`,
`STRUCT_ARRAY`, `SYSCTL`, `PROCCTOR`/`DTOR`, `CAPFAIL`, `FAULT`, `FAULTEND`; unmodified `kdump` reads
them. A record made where the thread may sleep is written at once; otherwise (signals, context
switches, capability failures, faults) it is queued on the process and written on the way back to
user mode. No `KTR_EXTERR`.

### 12.3 ptrace

Attach, detach, `TRACE_ME`, continue and step, `TO_SCE`/`TO_SCX`, `LWPINFO`, LWP lists, registers
(general, FP, XSAVE), `PT_IO`, `VM_ENTRY`, `FOLLOW_FORK`, system call arguments and results,
suspend and resume, enough for `truss` and kyua's `ptrace_test`. Core dumps are written for signals
that dump.

## 13. ABI checking

`cargo xtask abi-check` ([compatibility.md §2.2](../overview/compatibility.md#22-structure-layouts))
covers every structure that crosses the boundary. A type without a check fails there and in
`cargo xtask check`:

- Every `#[repr(C)]` type in `lib/base/abi` is named in a layout (generic arguments count), is a part
  checked through a containing C type, or mirrors a declaration private to a FreeBSD source file,
  listed with that file.
- A `#[repr(C)]` type outside `lib/base/abi` that is copied to or from user memory is a violation.

## 14. Testing

| Level | What |
|---|---|
| Host | umtx protocols against a model, kqueue states, socket buffers and the rights collector, ELF fuzzing |
| Kernel | Single-threading under load, signals to threads, umtx across processes, every kqueue filter, `SCM_RIGHTS`, ptys, revoke, set-id, capability mode, jails |
| User | `tests/user/*.c`, static and dynamic, each passing on stock FreeBSD too |
| Boot | `<arch>-multiuser`: all of `base.txz` boots to `login:` on serial and `ttyv0`, logs in, checks daemons, pty, `procstat`, `logger`, cron, shuts down; `fsck_ffs` is clean and the first-use log holds nothing outside `absent.txt`. `freebsd-multiuser` runs the same script on FreeBSD |
| Compat | kyua per case against FreeBSD in bhyve, expected failures listed with reasons. Not under QEMU (emulation takes days and measures the emulator); arm64 results come from the Orange Pi against FreeBSD on the same board |
| Differential | Programs and their `ktrace` output on both systems |

The kyua target for `kern/`, `lib/libc/`, `bin/`, `usr.bin/` is at least 95% of the cases FreeBSD
passes on the same machine, every other failure listed.

## 15. Performance

Each component is gated on its geometric mean ([performance.md](../dev/performance.md)); workloads are
in [tests/perf/README.md](../../tests/perf/README.md) (suite `p6`).

| Component | Benchmarks |
|---|---|
| `boot` | Loader handoff to first serial `login:`, and `rc` alone |
| `thr` | Mutex and condvar ping-pong and contention (normal, PI, process-shared), rwlock, create/join, semaphores |
| `event` | `kevent` on pipes (1 and 1000), `EVFILT_USER`, `EVFILT_TIMER`, `poll`/`select` on 1000 |
| `unix` | Stream and seqpacket latency and bandwidth, datagram rate, `SCM_RIGHTS`, connect/accept rate |
| `pty` | Raw and canonical throughput, a relay |
| `exec` | Dynamic exec with 1 and 10 libraries, an `rc.subr` shell script |

kyua's wall time is recorded, not gated.
