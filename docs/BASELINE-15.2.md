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
| Security advisories | 79, SA-26:19 to SA-26:99, of which about half concern kernel code whose behavior we reproduce | §3 |
| Test suite | 152 files under `tests/` (+11,586, -1,333) | New kyua baseline and triage |
| Compiler | clang 19.1.7 to 21.1.8 in the base system | Affects C built on the server |
| Stock kernel | Built with `-fstack-protector-strong`: about four times as many functions carry a canary | The stock side may get slower, which moves ratios our way with no work of ours. Results must say so |
| `rge(4)` | Now in the base system (RTL8125, 8126, 8127). `realtek-rge-kmod` is not available for 15.2 | The X870E's stock network driver, so p7's stock side, may change |
| Packages | Base packages are no longer a preview; the distribution sets are "legacy", to be off by default in 16.0 | `base.txz` still exists, so nothing breaks now. RELEASE2.md §8 gets more pressing |

## 2. Hazard: the build server

The server runs 15.1 and has a `pre-15.2` boot environment from 2026-12-16, so its own upgrade looks
imminent. If it moves before the tree does:

- `abi-check` for amd64 compiled against **the server's own headers**, while aarch64 used 15.1's
  `base.txz`. The two would have checked different releases. The sound recorder was also built
  against the server's headers and libraries. **B1 pins both.**
- The server's bhyve, `makefs`, `newfs`, `fsck_ffs`, its kernel module makefiles and its compiler
  still change under recorded results. The guests boot pinned images, so they do not move with it.

## 3. The advisories

Our reference was `release/15.1.0` unpatched; 15.1 has had eight patch levels since. Most advisories
are faults in FreeBSD's own code. Some change what a call answers, and where we followed 15.1 we may
have followed the fault. Each is checked against our implementation; nothing is ported.

**Behavior, check first:**

| Advisory | Subject |
|---|---|
| SA-26:25 | `thr_kill2` without a permission check |
| SA-26:28 | `sigqueue` in capability mode |
| SA-26:21 | `ptrace(PT_SC_REMOTE)` validation |
| SA-26:32 | `procctl` turning off address randomization for set-user-ID programs |
| SA-26:42, :81 | `unlinkat` and `AT_RESOLVE_BENEATH`; `O_RESOLVE_BENEATH` and Capsicum at mount roots |
| SA-26:92, :94 | Directory permission in `open`; `tmpfs` and the set-group-ID bit |
| SA-26:91 | `fdescfs` access checks |
| SA-26:53, :66, :69 | `ktrace` in jails, jail root escapes, IPv6 UDP past a jail's loopback |
| EN-26:27, :30 | TCP timers overflowing; the return value of large reads |

**Races and arithmetic, which Rust does not rule out:** `execve` (:39), `kqueue` (:50, :65, :85),
System V semaphores (:54, :64), `unix` sockets (:57, :83), socket splice (:87), tty (:62), POSIX
shared memory (:44, :63), sound (:27, :58, :71, :88), kernel TLS (:26, :46, :67, :74), netlink
(:77), inotify (:80), TCP out-of-band data (:93), arm64 page tables (:31, :95), VM (:37, :90).

15.2 brings tests for part of this: `resolve_beneath_test`, tmpfs `setgid_test`, `fdescfs_test`,
`execve_overflow`, `jail_thread`, `tcp_oob`. They run on our kernel before anything else moves.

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
| **B2** Advisory audit | §3. A fix or a "not affected" for each, with 15.2's own tests where there is one | M to L | Nothing |
| **B3** The switch | The constant to 15.2; the system call table and layouts regenerated; `CAP_ALL1`; `ptrace` and `clock_nanosleep` in capability mode (`tests/user/capsicum.c` asserts 15.1's refusal); 15.2's `base.txz`, `tests.txz` and images. Exit: multi-user boot on both architectures, `abi-check` clean, the programs of `tests/user` also pass on stock 15.2 | M | B1 |
| **B4** New recordings | kyua's baseline on stock 15.2, the differential runs, `tests/corpus/freebsd`, and the triage of `known-failures.txt` (169 lines) again | M | B3 |
| **B5** OpenZFS 2.4.4 | §4 | M | Z2 step 10; not B3 |
| **B6** What 15.2 added | `pdopenpid` and `pddupfd` (15.2's kyua uses them), `pdptrace` and debugging in capability mode, the new `ptrace` requests, `RENAME_EXCHANGE`, `security.bsd.unprivileged_kenv_read` | M | B3 |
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

Comments that record what 15.1 was seen to do stay as they are: they say when a fact was checked.
Old results under `tests/perf` stay too.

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
