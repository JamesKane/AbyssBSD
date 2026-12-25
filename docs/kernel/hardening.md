# Hardening

Status: partly built

What protects the kernel from user programs and its own mistakes, what proves each protection is on,
and what stock FreeBSD does on the reference machines. The `unsafe` record is
[unsafe-review.md](../dev/unsafe-review.md).

## 1. What is on, and the test that fails without it

| Protection | Where | Test |
|---|---|---|
| The kernel cannot run user pages (SMEP; on arm64 user pages are privileged execute-never) | `arch/x86_64/src/user.rs`, `lib/cpu/pt` | `kernel_cannot_touch_or_run_user_pages` calls into a mapped user page (`probe_exec`); the call must fault |
| The kernel cannot read or write user pages outside a copy routine (SMAP, PAN) | `arch/x86_64/src/user.rs` (`CR4.SMAP`, `stac`/`clac` in copies, `clac` at every trap entry), `arch/aarch64/src/user.rs` (`PSTATE.PAN`) | same test, `probe_read`, where the CPU has the feature |
| No kernel mapping is writable and executable | `kernel/src/mm/mod.rs`; the direct map is never executable | `no_kernel_mapping_is_writable_and_executable` walks every leaf |
| Kernel address randomization: 256 slots 2 MiB apart, seeded from the firmware | `boot/loader-efi` | boot cases `*-kaslr` boot three times and require differing slides; `kaslr_slide_is_aligned` |
| A bad return to user mode does not fault in the kernel with user state (`iretq` to a non-canonical address) | `arch/x86_64/src/trap.rs` (as `doreti_iret_fault`) | `tests/user/badrip.c` |
| NMI, double fault and machine check find the per-CPU pointer whatever was loaded | `arch/x86_64/src/trap.rs`, `gdt.rs` (stored above each handler stack) | `nmis_are_taken_and_returned_from` |

## 2. Kernel addresses visible to unprivileged programs

The slide hides where the image is. FreeBSD does not move its kernel and shows addresses freely.

| Interface | FreeBSD | AbyssBSD |
|---|---|---|
| `dmesg` (unprivileged read on both) | boot messages with addresses | No message has the image address or slide (only test kernels print them). The loader prints the slide on the firmware console, not the message buffer; panic reports have addresses |
| `kldstat` | image address | link address, without the slide |
| `kern.proc.*` `kinfo_proc` | `ki_paddr`, `ki_addr`, ..., `ki_wchan` | only `ki_wchan`, without the slide if inside the image; others zero |
| `kern.proc.filedesc`, `vmmap`, `*.pcblist` | socket, pipe, object addresses | heap addresses, as the tools compare them |
| `/dev/mem`, `/dev/kmem` | 0640 `root:kmem` | same |

Heap addresses are in the direct map, at a fixed address on both. Visibility of other users' processes
and sockets follows `security.bsd.see_other_uids`, `see_other_gids`, `see_jail_proc`.

## 3. Speculative execution mitigations

Read from stock FreeBSD on the reference machines:

| Setting | Intel i7-12700KF and AMD X870E | AbyssBSD |
|---|---|---|
| `machdep.mitigations.flush_rsb_ctxsw` | 1 | 1: the return stack buffer is filled on every switch where the CPU has SMEP (`arch/x86_64/src/context.rs`); tunable `machdep.mitigations.cpu_flush_rsb_ctxsw` |
| `ibrs.active` | 0 | 0, read-only; no code to enable it |
| `ssb`, `mds`, `taa`, `rngds`, `zenbleed` | off or not applicable | not built |
| `vm.pmap.pti` | 0 (1 in a bhyve guest, which hides `RDCL_NO`; the performance harness sets 0) | 0, read-only; no page-table isolation |

The Orange Pi 6 Plus (Cortex-A720/A520): stock applies no mitigation (its firmware calls are for
Cortex-A57/A72/A73/A75, ThunderX2 and CPUs without SSBS), and neither does AbyssBSD.

**Consequence.** On a CPU that needs page-table isolation (Intel before the `RDCL_NO` generations,
including the Mac Pro 2013's Ivy Bridge-EP), stock turns it on and AbyssBSD cannot: a user program can
read kernel memory through Meltdown. MDS buffer clearing cannot be turned on either. Both are in
[deviations.md](../overview/deviations.md). Sysctl captures are in `tests/corpus/*/freebsd/`.

## 4. Compiler protections

Stable Rust 1.99 has no stack protector or branch protection option (both are nightly `-Z` flags), so
the kernel and loader have no stack canaries, pointer authentication or branch target identification.
FreeBSD's arm64 kernel uses pointer authentication where present and its amd64 kernel has canaries.
User programs keep what they were built with; the kernel reports no pointer authentication features to
them. Revisit when a stable compiler has the options.

## 5. Memory safety

No known open memory-safety defect. The `unsafe` review's findings and fixes are in
[unsafe-review.md](../dev/unsafe-review.md).

### 5.1 Rules the types do not carry

| Rule | Check |
|---|---|
| No page table maps a page an object frees (`Object::free_range`, `Evicted::free`, and the rest) | Test kernels count user page-table entries per frame (`mm::mapped`) and panic on freeing a mapped page |
| `sched::Current` lends a `&'static Thread` that must not leak | `cargo xtask check` forbids naming the type or keeping `sched::current()` outside the scheduler |

Shared page contents are reached as `vm::object::PageBytes` (address and length), copied in assembly,
because a write or a store through a shared mapping can change them at any time. `sendfile` lends
pages by address under its own hold (`mbuf::Seg::Pages`), never as `&[u8]`.
`tests/user/sendrace.c` races `sendfile` with writes, mapped stores, `msync` and truncation.

### 5.2 Open defects

| Defect | Kind |
|---|---|
| `panthor` takes two locks in an order the witness reports | Possible deadlock, not memory safety |
| The first `swaymsg output enable` after a disable fails (amd, komeda) | Error return |
| The Orange Pi 6 Plus sometimes does not come back from reboot (also with stock FreeBSD, after PSCI `SYSTEM_RESET`) | Firmware; not reproducible here |
| The X870E stayed dark after one reboot, once, with no log | Unknown; needs the persistent log at the next sighting |

QEMU 10.1 and 10.2 can send a guest's device access to the wrong device (seen as external aborts and
`nvme0` controller fatal status on arm64); tests need QEMU 11 or later
([build-and-test.md](../dev/build-and-test.md)). A failed `nvme` attach or detach disables the
controller, waits, and turns bus mastering off before freeing its queues
(`nvme_failed_attach_turns_the_controller_off`). A frame larger than a page probes each page, so no
frame steps over a kernel stack's guard page.
