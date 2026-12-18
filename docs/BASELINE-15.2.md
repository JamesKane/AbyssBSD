# Moving the baseline to FreeBSD 15.2

- Status: **Accepted** (the owner, 2026-12-16), with §6's decisions
- Follows: [ADR-0004](adr/0004-abi-target.md) (the target is 15.x), [RELEASE2.md](RELEASE2.md) §13
  item 6 (gate on whichever release is out when §5 starts)

FreeBSD 15.2-RELEASE is out (`release/15.2.0`, `188a89823921`). Everything here is pinned to
`release/15.1.0`: the identity the kernel reports, the headers the layouts are checked against, the
userland in every image, the recorded kyua and differential results, the imported OpenZFS, and the
stock side of every performance ratio. ADR-0004 needs no replacement, as 15.2 is 15.x.

The figures come from a diff of the two tags and from the release notes. Nothing has been built or
booted against 15.2 yet.

## 1. What changed

| Area | 15.1 to 15.2 | For us |
|---|---|---|
| System calls | Three new: `pdopenpid` (603), `pddupfd` (604), `pdptrace` (605). `ptrace` (26) and `clock_nanosleep` (244) are now allowed in capability mode | Small. The two flags change our kernel as soon as the table is regenerated |
| Structures | No size or offset change seen in the headers read; `kinfo_file` gains a member in its union. `abi-check` against 15.2 decides | Small |
| Constants | `CAP_PDDUPFD`, `CAP_PTRACE` and so a wider `CAP_ALL1`; `PT_SET_SC_RET`, `PT_GET_CHILDREN`, `PT_GET_ABI_NAME`; `RENAME_EXCHANGE`; `SFBSD_MNTPOINT`; `PD_PTRACE_CAP`; split-lock `sysarch` calls; `AF_MAX` 47 | `CAP_ALL1` is part of the switch, the rest with its feature |
| `libthr` | `pthread_cond_clockwait`, over `CVWAIT_UMTX_TIME` | Already served |
| `kqueue` | `NOTE_REAP`, `NOTE_PDSIGCHLD`, `NOTE_FORK` on process descriptors | The first two are already here; the third is to be checked |
| OpenZFS | 2.4.2 to 2.4.4. Of the files we import, 55 changed (+1,076, -360). `zfs_ioctl.h` and `fs/zfs.h` did not. The platform layer we write ourselves: +104, -58, mostly `zvol_os.c` and `zfs_vfsops.c` | §4 |
| Security advisories | 84, SA-26:19 to SA-26:104 (:47 and :48 were not issued). The release notes stop at :99; the last five, of 2026-12-01 and 02, are in 15.2.0 too. Those to :36 were fixed in 15.1.0 already | §3 |
| Test suite | 152 files under `tests/` (+11,586, -1,333) | New kyua baseline and triage |
| Compiler | clang 19.1.7 to 21.1.8 in the base system | Affects C built on the server |
| Stock kernel | Built with `-fstack-protector-strong`: about four times as many functions carry a canary | The stock side may get slower, which moves ratios our way with no work of ours. Results must say so |
| `rge(4)` | Now in the base system (RTL8125, 8126, 8127). `realtek-rge-kmod` is not available for 15.2 | The X870E's stock network driver, so p7's stock side, may change |
| Packages | Base packages are no longer a preview; the distribution sets are "legacy", to be off by default in 16.0 | `base.txz` still exists, so nothing breaks now. RELEASE2.md §8 gets more pressing |

## 2. Hazard: the build server

The server moved to 15.2-RELEASE on 2026-12-16, before the tree. It is now where a test program of
ours is tried on stock 15.2 first. What its upgrade could have changed:

- `abi-check` for amd64 compiled against **the server's own headers**, while aarch64 used 15.1's
  `base.txz`. The two would have checked different releases. The sound recorder was also built
  against the server's headers and libraries. **B1 pins both.**
- The server's bhyve, `makefs`, `newfs`, `fsck_ffs`, its kernel module makefiles and its compiler
  still change under recorded results. The guests boot pinned images, so they do not move with it.

## 3. The advisories

Our reference was `release/15.1.0` unpatched. Most advisories are faults in FreeBSD's own code, but
where we followed 15.1 we may have followed the fault, and a race in its design can be one in ours.
Each was checked against our implementation; nothing was ported. What a call answers was tried on
stock 15.2 first, with the programs named below. For a race, the question was whether ours lets go of
a lock and then acts on what it saw before.

**Affected, and fixed:**

| Advisory | What ours did | Test |
|---|---|---|
| SA-26:31 arm64 | Did not repeat the broadcast translation flush, as 21 of Arm's CPUs need (`idregs::midr`, `arch/aarch64/src/mmu.rs`). None of our machines has one | Unit test of the list; `vfs` and `threads` on an emulated Neoverse-N1, which runs the code but has no fault |
| SA-26:39 `execve` | A traced set-id program got its ids; and a debugger or a `kern.proc` reader let in before the ids changed kept looking after (`ExecGate`, `kernel/src/proc.rs`) | `setid.c`, `ptrace_test` |
| SA-26:62 tty | `TIOCSCTTY` and `TIOCSPGRP` acted on a terminal that may have gone since it was checked; two threads could each take one | Reading |
| SA-26:66 jails | A descriptor lost its confinement beneath its directory in `renameat`, and its limits through `/dev/fd` on a `nodup` mount | `confine.c` |
| SA-26:80 inotify | A watch that ended could take away another that had its number by then; a watch outlived its directory unless it had asked for `IN_DELETE_SELF`; and devices under `/dev` told when they were read and written, which 15.2 stopped | `inotify_test`, unit test |
| SA-26:81 `O_RESOLVE_BENEATH` | Not its fault but one near it: a rename during the lookup let `..` out | `confine.c` |
| SA-26:91 `fdescfs` | No access check on a descriptor | `confine.c` |
| SA-26:93 urgent data | Not its fault (received buffers are never written) but two near it: the urgent byte was not counted in its segment, so it was sent again and came a second time, in the stream; and an acknowledgment arriving as it was queued sent it as ordinary data. A third, which 15.2 has too, lost a byte of the stream where a retransmission overlapped a queued segment with its urgent byte out (`sys/tcp/src/reass.rs`) | `oob.c`, `tcp_oob`, unit tests |
| SA-26:102 `listen` | Allowed on a socket once connected; and the state was not looked at again after the bind | Unit tests |
| SA-26:103 `ptrace` | A signal during a `PT_SC_REMOTE` call stopped the thread inside it, once more for each signal | `remote.c` |

**Found on the way, and fixed:** `fchroot` took a descriptor confined beneath its directory;
`O_CREAT | O_DIRECTORY` made a regular file; an `execve` or `sigreturn` made by `PT_SC_REMOTE` lost the
registers it set, and an `_exit` made so ended the process before its debugger had an answer
(`remote.c`); a refused second `SO_SPLICE` started the running one's limit again; sound's
synchronization groups were never freed and took a channel twice; `semctl(SETALL)` could act on a
set made anew; `msgrcv` overflowed for the most negative type; `ktimer_gettime` hid an error.

**Found by 15.2's own tests, and fixed:** the threads of a process that enter a jail, or `chroot`, at
once could end with the root of one and the credential of another, so an attach now holds the other
threads (`jail_thread`; 15.2 does this too, with no advisory); `funlinkat` took -1 for "no
descriptor", which is `FD_NONE`, -200 (`resolve_beneath_test`); `/dev/dsp` could be mapped to execute
from (`sound/mmap`).

**Not affected, in code we have:**

| Advisory | Why |
|---|---|
| :19, :50, :65, :85 | What sleeps on or watches an object is reference counted. `fork` copies a kqueue from a snapshot (`sys/event/src/kqueue.rs`, `fork_into`); a timer is disarmed under the lock, then drained |
| :21, :25, :28, :32 | The fixed behavior is what ours does: an empty `syscall(2)` is `EINVAL`, `thr_kill2` asks `can_signal`, `sigqueue` refuses in capability mode, a set-id program's randomization is reset before it is loaded |
| :26, :46, :67, :74 | A record is decrypted into memory of its own (`sys/ktls`); no padding end is `EBADMSG` |
| :27, :58, :71, :88 | The buffer never moves while open, and mapped memory is kept (`sys/sound/src/ring.rs`) |
| :37 | A device object computes its page from an address, with no list of them (`sys/vm/src/object.rs`, `device_page`) |
| :44, :63, :90, :95 | No large-page objects: `shm_create_largepage` is `ENOTTY`; no `ARM64_GUARD_PAGE` |
| :38, :53, :101, :104 | The jail's descriptors are held; `ktrace` is allowed in a jail as a privilege of its own; limits and process state are read under their locks |
| :42, :92, :94 | The checks were there (`confine.c`) |
| :51, :54, :64 | One lock is held across the copy; a sleeper knows its set by identity, not by number |
| :55 | The notes are cut or padded to the size measured, from one snapshot |
| :57, :83, :87, :100 | A read takes or peeks under one lock; a splice is undone by identity |
| :69, EN-26:27 | One path for both families; a stopped timer is left out of the next deadline |
| :77 | Messages grow as they are written |
| :34 | `CONS_HISTORY` has the same limit (`sys/vt/src/ioctl.rs`) |
| EN-26:30 | Lengths are `u64` to the end |

**No such code here:** fuse (:20), IPv6 source filters (:29), the Linux and 32-bit ABIs
(:30, :75, :86, :99, EN-26:16), libalias (:41), RACK and BBR (:43, :70, EN-26:33), audit (:45),
WireGuard (:52), `hwpmc` (:56), `mac_do` (:59), `ocs_fc` (:76), the NFS server and its TLS (:79,
EN-26:17), IPsec (:82), `vmm` (:84), microcode loading (EN-26:20), a watchdog device (EN-26:28).

**Elsewhere:** OpenZFS's (SA-26:40, EN-26:19, :32) are B5's. The rest are in programs, which come with
15.2's `base.txz` in B3.

15.2's own tests for these were run on our kernel under bhyve on 2026-12-16, with its `tests.txz`
fetched for the run: 473 passed, 8 did not, and 421 were skipped, 403 of them for
want of TLS offload and 15 of large pages. What still fails is not about an advisory:

| Test | Why | Where |
|---|---|---|
| `ptrace__proc_reparent`, `ptrace__procdesc_wait_child` | Need `PD_NOWAITPID`, which 15.2 added to `pdfork` (pass since B3) | B3 |
| `posixshm_test:accounting` | 15.2 counts a shared memory object's `st_blocks` in 512-byte units; 15.1's test expects pages, as ours answers | B3 |
| `resolve_beneath_test:getfhat_beneath` | The calls on file handles (`getfh`, `fhopen` and the rest) are not implemented | Open |
| `inotify_nullfs`, `_remove`, `_rename` | A watch does not reach through a nullfs to the layer below, nor back | Known; open |
| `ptrace__PT_KILL_competing_stop` | Depends on timing; left out of the comparison | Known |

B4 runs all of 15.2's tests.

## 4. OpenZFS

2.4.4 matters most: EN-26:32 is **data corruption** involving pending block frees, SA-26:40 is
several vulnerabilities, and EN-26:19 is races in volume devices. The 2.4.2 we import is
`release/15.1.0`'s, before all three.

Z2 is in progress on `zfs-z2`, steps 10 and 11 left. 2.4.4 is imported on that branch
**between them**, so that Z2's exit (pjdfstest, `fsx`, pools exchanged both ways) runs once, against
the version that ships. The exchange is then with 15.2, and an import of a 15.1 pool is kept as a
test. `contrib/freebsd` moves with it (one file changed, `xdr.c`).

Until then, no pool holding data anyone needs should be written by our `zfs.ko`.

## 5. Steps

Sizes are relative: S, M, L.

| Step | What | Size | Needs |
|---|---|---|---|
| **B1** One version. **Done 2026-12-16** | One constant for the release, used by everything that spelled it out (below); `abi-check` uses a pinned sysroot on both architectures. Still 15.1: no behavior changes | S | Nothing |
| **B2** Advisory audit. **Done 2026-12-16** | §3. A fix or a "not affected" for each, with 15.2's own tests where there is one | M to L | Nothing |
| **B3** The switch. **Done 2026-12-17** | The constant to 15.2; the system call table and layouts regenerated; `CAP_ALL1`; `ptrace` and `clock_nanosleep` in capability mode (`tests/user/capsicum.c` asserts 15.1's refusal); a shared memory object's `st_blocks` in 512-byte units; 15.2's `base.txz`, `tests.txz` and images. Exit: multi-user boot on both architectures, `abi-check` clean, the programs of `tests/user` also pass on stock 15.2 | M | B1 |
| **B4** New recordings. **Done 2026-12-17** | kyua's baseline on stock 15.2, the differential runs, `tests/corpus/freebsd`, and the triage of `known-failures.txt` (169 lines) again | M | B3 |
| **B5** OpenZFS 2.4.4 | §4 | M | Z2 step 10; not B3. **Done 2026-12-17** on `zfs-z2` (a6b6dfc9, 9cd494d9) |
| **B6** What 15.2 added. **Done 2026-12-17** | `pdopenpid` and `pddupfd` (15.2's kyua uses them), `pdptrace` and debugging in capability mode, the new `ptrace` requests, `RENAME_EXCHANGE`, `security.bsd.unprivileged_kenv_read`, `kern.ipc.tls.rx_enable` | M | B3 |
| **B7** Performance | Stock 15.2 on every machine, all ratios measured again | L | B3; a milestone exit |

Candidates for later, not part of this: `ntsync(4)`, which Wine and Proton use
([WINDOWS-GAMES.md](WINDOWS-GAMES.md)); split-lock control; wider `mac_do`.

**B1, 2026-12-16.** The release is written once, `freebsd_release!` in `lib/base/abi/src/sysctl.rs`.
What the kernel reports, the files and images `xtask` fetches, the compiler targets, the headers
`abi-check` reads and the recordings compared against all follow it. What B3 changes besides:

- `base.txz`'s two SHA-256 sums in `xtask/src/base.rs`;
- `tools/syscallgen/freebsd-15.2.0/`, with the new list, and `tests/kyua/freebsd/`'s recording (B4),
  which the name of the release selects.

`tools/openzfs/import.sh` and `tools/freebsd/import.sh` keep tags of their own, as OpenZFS moves
before the rest (B5). They read `../freebsd-src`, which has only 15.1's tag. Fixtures in unit tests
(`lib/data/elf`, `lib/base/textdump`, `sys/sysctl`) are data, and stay.

**B3, 2026-12-16: the switch itself.** The release is 15.2: its `base.txz`, `tests.txz` and VM
images (the server's `~/abyss/perf/dist` lists both releases' sums), its system call list
(`tools/syscallgen/freebsd-15.2.0`), `CAP_ALL1` with `CAP_PDDUPFD` and `CAP_PTRACE`,
`NOTE_PCTRLMASK` with `NOTE_SIGNAL` and `NOTE_REAP` (our own `NOTE_REAP` hint now reaches the
filter), and `PD_ALLOWED_AT_FORK` with `PD_NOWAITPID` and `PD_PTRACE_CAP`. In capability mode
`ptrace` serves `PT_TRACE_ME` and `PT_CLEARSTEP` on the caller's own thread
(`ptrace_check_allowed`), under `security.bsd.allow_ptrace` (which 15.1 had too, and we lacked)
and `security.bsd.allow_ptrace_in_cap_mode`; `clock_nanosleep` is allowed; and a sysctl not
marked for it fails with `ECAPMODE`, not `EPERM` (not in §1: found by running `capsicum.c` on
stock 15.2). A shared memory object's `st_blocks` counts 512-byte units. `abi-check` holds
against 15.2's headers; both architectures boot multi-user.

Running `tests/user` on stock 15.2 found more. Fixed: `aslr` assumed what neither release does
(`AT_USRSTACKBASE` is the page above the randomized stack top, which our kernel now
reports too); `misccalls` used flag 0x2 as an invalid `renameat2` flag, which is 15.2's
`AT_RENAME_EXCHANGE`; five tests printed one `strerror` buffer twice. Two tests failed on our
kernel only after the switch, both test bugs: `jailnet` passed an `int` where its variadic helper
reads a `size_t` (garbage on arm64), and `setid`'s race found no window when every program of the
boot tier shares one CPU.

B3's exit items, all done (`pdfork`, `sound` and `kpreload` passed on stock 15.1, not on 15.2):

- ~~`pdfork`~~ **done**: 15.2's process descriptors hold a zombie by references
  (`p_zombieref`): unless `PD_NOWAITPID` (or `kern.pdfork_implicit_nowaitpid`), the parent gets
  `SIGCHLD` and `wait` reaps the child, and `pdwait` reports the status after that. The kernel
  now keeps the same references (`zref` in `kernel/src/proc.rs`, after `proc_reap`,
  `proc_to_reap`, `procdesc_exit`, `procdesc_close` and `proc_reparent`). `tests/user/pdfork`
  checks 15.2's behavior and passes on stock 15.2 and on both architectures. `pdwait` sleeps on
  the target, not its parent, and a signal, stop or continue posts `NOTE_PDSIGCHLD` on the
  descriptor (`procdesc_jobstate`). 15.2's own
  `sys/kern/{pdwait,pdrfork,procdesc,ptrace_test,reaper,waitpid_nohang,pdeathsig}` and
  `sys/capsicum` pass on amd64, except the `pdopenpid`/`pddupfd` cases (B6) and the known
  timing case `ptrace__PT_KILL_competing_stop`.
- ~~`sound`~~ **done**: the failures were `snd_dummy` answering as 15.2's does. Stock 15.2's sound
  behavior was recorded again (`freebsd-record --sound`; the differences are listed in
  `tests/corpus/freebsd/sound/README.md`) and ours now matches. Every mixer has bass and treble.
  A write to a control the mixer lacks fails `EINVAL`. `dev.pcm.N.eq` and `eq_preamp` replace
  `buffersize`, and `hw.snd.vpc_mixer_bypass` is gone. `snd_dummy` has two hardware channels
  each way, and engines are numbered by them. `devd` hears `SND CONN` for a new default unit
  (`pcm_hotswap`). The `hw.snd` descriptions are 15.2's text now (several were never
  FreeBSD's). 15.2's own `sys/sound` tests pass (12 of 12), and the recorder's `soundreq` and
  `soundflow` give 15.2's output on our kernel. Left: the software equalizer itself
  (`feeder_eq`). `dev.pcm.N.eq` stays 0 and refuses 1; 15.1 had it too, behind a hint we never
  honored.
- ~~`kpreload`~~ **done** (amd64, dynamic): a defect in stock 15.2, not in ours. Its signal
  trampoline's call frame information now names DWARF registers 49 to 59 (64a73d1b6d), but its
  libunwind still refuses numbers above 32, so no unwinder walk gets past a signal handler.
  FreeBSD's main branch raised the limit in ff3877b6a4, which 15.2 does not have. Our trampoline
  keeps 15.1's registers, and 15.2's unwinder walks through it; with register 49 added, ours fails
  with the same message. The test allows this one failure on a stock 15.2 kernel only. The
  registers can be added once the base system's libunwind takes them.
- ~~`sysinfo`~~ **done**: the test was wrong, and so was our kernel (nothing new in 15.2). A route
  added by routing socket through one of the host's own addresses is not a gateway route
  (`fill_addrinfo`), so FreeBSD leaves the test's default route through 127.0.0.1 out of the
  `RTF_GATEWAY` dump; ours listed it. Probing 15.2 found more, all fixed: `route(8)` (netlink)
  does make a gateway route of it, only gateway routes share a prefix, blackhole and reject routes
  always go through `lo0`, and `RTM_CHANGE` looks for the interface again only for a gateway
  route. The new differential scenario `routes` holds both ways to FreeBSD 15.2's output.
- ~~`pipes`, `swapres`, `misccalls`, `intrcnt`~~ **done**: each failed now and then in the full run
  on stock 15.2, and each time the test assumed too much; nothing changed in our kernel. Stock
  cannot grow the only pipe of the system past 32 KiB (`vm_map_findspace` gives up below the one
  entry of `pipe_map`), so `pipes` holds a second one. `vm.swap_reserved` is the whole system's, so
  `swapres` takes its figures again when something else moved them. A sleep on a quiet arm64 system
  can end with no interrupt taken (`cpu_activeclock` runs with interrupts masked), so `intrcnt`
  keeps a processor busy. User and system time are split by clock ticks (`calcru1`), so `misccalls`
  allows a child's total to be a little below its own children's.

All 135 programs of `tests/user` pass on stock 15.2. The last full runs were three rounds on amd64
and six on arm64, whose one failure, `misccalls`, was then fixed; 60 rounds of these four programs
pass on both. `freebsd-usertests --repeat N` runs several rounds, and a round that hangs leaves
every kernel stack in the console's log.

The `x86_64-shell` case ran on 2026-12-17 for the first time since the switch: every dynamic user
test passes on our kernel. Its comparison with FreeBSD's test results was not reached (a check for
the loader's old wording stopped it, now fixed), and its recordings are still 15.1's. New to triage
in B4 from that run: `unix_passfd` `peek_gc` (no `net.local.recycled`), `jailmeta:keyvalue`,
`jail_lookup_root:jail_root`, `jail_basic_test` (`basic`, `nested`, `setaudit`), and
`ptrace__PT_ATTACH_no_EINTR` (skipped: no `debug.ptrace_attach_transparent`).

### B4, 2026-12-17

kyua's baseline is stock 15.2's (`tests/kyua/freebsd/`). AbyssBSD's full run against it has no
unlisted failure: 98.6% of FreeBSD's passes in the supported areas, 97.4% in `sys/kern`. What the
suite turned up and was fixed: `..` leaving a jail through a `chroot` inside it, waits that missed
their event (`pdwait`, `NOTE_REAP`, a late CPU limit), root held to its process limit, a program
named after the link it ran through, reaped processes still found by `kill` and the process list,
and a yes-or-no setting read as an integer. Each has a program in `tests/user`, and passes on stock.
The cases 15.2 adds that AbyssBSD does not have yet are listed: `pdopenpid` and `pddupfd` (B6),
`getfhat`, unionfs.

The differential scenarios and the device recordings (`bhyve`, `usb`, `rman`) are stock 15.2's;
`bhyve` and `usb` came out as 15.1's. Under bhyve, 15.2's `nvme0` takes five interrupts where
15.1's took three, which the comparison leaves to the driver. The network scenarios give a jail's
interfaces back before removing it, and `tunbridge` hides interface numbers: stock keeps a removed
jail's loopback index until its connections leave `TIME_WAIT`.

Comments that record what 15.1 was seen to do stay as they are: they say when a fact was checked.
Old results under `tests/perf` stay too.

### B6, 2026-12-17

What 15.2 added is in, as its source has it; `tests/user/pdopen.c` covers each piece and passes on
stock 15.2 and on AbyssBSD (both architectures), and `sys/kern/procdesc` passes, its 16 new cases
included.

- **`pdopenpid`:** a process may have several descriptors. Closing one not made with `PD_DAEMON`
  kills it even while another stays open; only the last close reparents or reaps, and only it
  wakes the pollers. A descriptor that could not be handed out (no room) leaves the process be.
- **The right to debug:** a process descriptor holds `CAP_PTRACE` only with `PD_PTRACE_CAP`,
  from `pdfork` too.
- **`pddupfd`:** another process's file, for whoever may debug it, closed on exec. A kqueue is
  not passable: `pddupfd` and `SCM_RIGHTS` refuse it.
- **`pdptrace`:** debugging in capability mode, through a descriptor with the right.
- **`ptrace`:** `PT_SET_SC_RET` (answer a call at its entry without making it),
  `PT_GET_CHILDREN`, `PT_GET_ABI_NAME`.
- **`RENAME_EXCHANGE`:** the swap is tmpfs's; UFS and the others answer `EOPNOTSUPP`, as
  FreeBSD's do.
- **`security.bsd.unprivileged_kenv_read`:** off, reading the kernel environment needs privilege,
  which a jail does not grant. `kern.ipc.tls.rx_enable` came with B4's settings.
- **Not on the list, found in 15.2's changes:** `stat` and `fstat` mark a file system's root
  with `SFBSD_MNTPOINT`.
- **Fixed on the way:** `pdkill` refused signal 0, which FreeBSD has always allowed.

15.2's `kern_renameat` also answers `EBUSY` when a lookup's parent is not a directory, which its
comment says a `nullfs` mount over a regular file can cause. AbyssBSD answers `EBUSY` to a rename
whose source or target has anything mounted on it, files included (`sys/vfs/src/ops.rs`). No path
that reaches 15.2's check by another route was found, and 15.2 has no test for it.

### Performance (B7)

Ratios against 15.1 and 15.2 are not comparable, so a series starts again. The runs belong to the
next milestone exit, not to the switch.

- **bhyve guests:** new images only.
- **X870E:** its stock FreeBSD has to be upgraded. The machine has no serial console, and its
  network driver is among the things that change, so this is done with someone at the machine.
- **Orange Pi 6 Plus:** its stock side is 16-CURRENT with 15.1's userland and tests. The board is
  shared with another project, so it waits until it is free.
- **Graphics:** `drm-kmod` from the packages built for 15.2.

## 6. Decisions

The owner, 2026-12-16:

1. **The build server** stays on 15.1 until B1 is in.
2. **OpenZFS 2.4.4** is imported between Z2's steps 10 and 11.
3. **Order:** B1, then B2 beside Z2, then B3 and B4.
4. **What v1.0 claims** stays measured against 15.1; it is not run again.
