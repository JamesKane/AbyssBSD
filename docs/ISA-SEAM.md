# What `kernel/` uses of the architecture crates

- Status: **the list (backlog X22, step 1), and the six contracts of step 2: the page tables, the trap frame, the traps,
  user memory with floating point, interrupts with timers, and CPU start.** Step 3 (the process core) is not started.
- Date: 2026-12-25. Sections 1 to 4 describe commit e7e6af37, before the contracts; sections 7 to 12 say what they changed.
- Touches: [ARCHITECTURE.md](ARCHITECTURE.md) §3, [ADR-0017](adr/0017-rv64-reference-board-bpi-sm10.md),
  RELEASE2-BACKLOG.md X22

## 1. Summary

- The kernel names **274 items** of `arch-x86_64` and `arch-aarch64` (functions, types, constants, fields, enum
  variants), from 46 of its 161 source files. **63 exist on both.** 34 files use `arch/hal`.
- The page table, trap entry, user memory and CPU control functions really are mirrored: of 36 functions, constants
  and type aliases that both sides have and the kernel uses on both, only three differ in type (section 3).
- **Interrupt controllers and timers share nothing** at the level of the `arch` crates. Their common interface
  exists already, one level up, in `kernel/src/intc.rs` and `time.rs`.
- **The trap frame is what ties processes to an architecture.** Six files outside the per-architecture ones read or write its
  registers by name (section 4). X22's step 3, moving the process core out, has to settle that first.
- The kernel also has **360 `target_arch` conditions** in 43 files. **32 of them have an "otherwise" that is
  arm64's or x86's answer**, so a third architecture would compile and get it without a word (section 4).

## 2. By concern

Counted without the in-kernel tests, `bench.rs` and `stress.rs`. "Sites" are places in the source; `hal` items are
included.

| Concern | On both | x86 only | arm64 only | Sites | Files | Mostly in |
|---|---:|---:|---:|---:|---:|---|
| Page tables, TLB, caches | 11 | 2 | 10 | 48 | 8 | `mm/mod.rs`, `mm/space.rs`, `smp.rs`, `mm/dma.rs` |
| Traps, faults, backtraces | 25 | 21 | 26 | 116 | 10 | `signal/trap.rs`, `mm/space.rs`, `panic.rs` |
| User state: registers, FP, TLS, copies | 23 | 27 | 17 | 419 | 19 | `ptrace.rs`, `syscall/`, `signal/`, `proc.rs` |
| Interrupt controllers | 0 | 19 | 18 | 59 | 4 | `intc.rs`, `its.rs` |
| Timers and counters | 0 | 9 | 8 | 22 | 4 | `intc.rs`, `time.rs`, `timecounter.rs` |
| CPU start, power calls | 4 | 14 | 16 | 46 | 4 | `smp.rs` |
| CPU control: masking, idle, CPU number | 25 | 2 | 1 | 320 | 35 | everywhere; nearly all `hal` |
| CPU identity, features, model registers | 2 | 8 | 5 | 40 | 11 | `hwpstate_amd.rs`, `coretemp.rs`, `idregs.rs` |
| I/O ports | 0 | 10 | 0 | 47 | 8 | `pciio.rs`, `beep.rs`, `console.rs` |

(`semihosting_exit`, for ending a run in QEMU, is the one item in no group.)

The items, leaving out fields and variants:

**Page tables, TLB, caches.**
Both: `mmu::{Format, flush_all, flush_page, install_kernel_tables, max_leaf, sync_new_mappings, with_tables}`,
`user::{USER_END, activate, flush_page}`, `cpu::flush_cache_range`.
x86: `user::flush_user`, `cpu::phys_addr_bits`.
arm64: `mmu::{disable_lower_half, flush_range, replace_live, while_breaking}`, `user::{ASIDS, flush_asid}`,
`cache::{clean_to_poc, invalidate_to_poc, sync_icache, sync_icache_ranges}`.

**Traps, faults, backtraces.**
Both: `kernel_hooks!`, `TrapReport`, `Interrupt`, `PageFault`, `FaultAccess`, `trap::Trap` (the same name for two
different enums), `backtrace::{here, walk, walk_within}`, `cpu::frame_pointer`.
x86: `trap::{PageFaultCause, set_device_not_available}` in place of arm64's `trap::FaultStatus`.
arm64: `user::sync_step`.

**User state.**
Both: `trap::TrapFrame` (two different structs), `user::{init_cpu, enter_user, user_frame, sigcode, copy_from_user,
copy_to_user, load_u32, load_u64, store_u32, cas_u32, cas_u64}`, `fpu::{area_size, describe, init_cpu}`, `hal::fpu`,
`hal::user`.
x86: `trap::SYSCALL_VECTOR`, `user::{USER_CS, USER_DS, SIGF_UC, sigcode_pushed}`.
arm64: `user::debug_features`, `fpu::{set_started, start_sve, status_offsets, stop_sve, sve_started, vector_length,
vector_length_matches, vreg_offset}`.

**Interrupt controllers.** x86: `apic` (local APIC set-up, end of interrupt, inter-processor interrupts, `IoApic`).
arm64: `gic` (distributor, redistributor, shared and private interrupts, LPIs), `cpu::write_barrier`.

**Timers and counters.** x86: `apic::{calibrate_timer, configure_timer, set_deadline, timer_frequency,
uses_tsc_deadline, TIMER_VECTOR}`, `cpu::{timestamp, tsc_invariant, apic_timer_always_running}`. arm64:
`timer::{counter, counter_unordered, frequency, set_deadline, cancel_deadline}`, the activity counters in `cpu`.

**CPU start, power calls.** Both: `smp::ApStart` with its three fields. x86: the trampoline and its data offsets,
`apic::{send_init, send_startup}`, `CpuBlock`. arm64: `smp::{ApBoot, Conduit, entry_point, psci_*}`,
`cpu::CpuBlock`, `booted_at_el2`.

**CPU control.** Both: `cpu::{disable_interrupts, enable_interrupts, save_disable_interrupts, interrupts_enabled,
halt_forever, wake_idle}` and `hal`'s `irq`, `critical`, `interrupt`, `cpu_id`, `CpuId`, `MAX_CPUS`, `mem`. The
first four of `cpu` do what `hal::irq` does; the kernel uses either. x86: `cpu::{idle_method, set_idle_halt}`.

**CPU identity, features, model registers.** Both: `NAME`, `cpu::hardware_random`. x86: `cpu::{rdmsr, has_sse42,
crc32c_sse42}`, `fixup::{rdmsr_safe, wrmsr_safe}`, `context::{flush_rsb_ctxsw, set_flush_rsb_ctxsw}`, `user::has_smep`,
and `core::arch`'s `__cpuid`, called directly in five files. arm64: `cpu::{midr, mpidr, mpidr_el1, revidr,
id_register}`.

**I/O ports.** x86: `cpu::{inb, inw, inl, outb, outw, outl, PortBlock}`.

## 3. Where the mirror is not one

| Item | x86_64 | aarch64 |
|---|---|---|
| `user::activate` | `(root)` | `(root, asid)` |
| `user::flush_page` | `(va)` | `(va, asid)` |
| `fpu::describe` | `-> (&str, u64)` | `-> (&str, usize)` |

`USER_END` and `mmu::Format` differ in value, as they should. Nothing checks any of this: a function that is missing
or differs is found when the kernel is built for that architecture, at the place that calls it.

## 4. What a third architecture would meet

**Silent answers.** 13 conditions say `not(target_arch = "x86_64")` and 19 are `cfg!(...)`, which always has an
"otherwise". On RV64 each would take the existing answer. Some of those are right (aligned user words; the superpage
sysctl, whose name FreeBSD's riscv shares with arm64). These are not, going by FreeBSD's `sys/riscv`:

- `sysctl.rs:22`, `:28`: `hw.machine` and `hw.machine_arch` would say `arm64` and `aarch64`, not `riscv` and
  `riscv64`.
- `pciio.rs:198`: mappings would use arm64's memory attribute numbers; riscv's differ (`vm.h`).
- `syscall/mem.rs:559`, `:561`: `mincore` would report a 2 MiB page as size 2; it is 1 on riscv, as on amd64.
- `mm/space.rs:2344`: a fault on a mapping that has just become valid is looked at again on arm64 only.
  FreeBSD does so on riscv too (`pmap_fault`).

**Silent gaps.** A block for arm64 alone, with nothing for x86, is also skipped without an error. `sync_code`
(`mm/space.rs:378`) is the one that matters: it makes new code visible to instruction fetch on arm64, x86 needs
nothing, and RV64 needs `fence.i` on every CPU
(`pmap_sync_icache`).

The other way round, `smp.rs:430` and `:442` skip TLB shootdown calls on arm64 only. RV64, which has no broadcast,
would get x86's calls, which is right.

**Registers by name.** Outside the per-architecture code (`signal/{x86_64,aarch64}.rs`, `ptrace.rs`'s two
`machdep` modules, `signal/trap.rs`, `idregs.rs`), these files use fields of `TrapFrame`:

| File | What for |
|---|---|
| `syscall/mod.rs` | the number, the arguments, the return values, the restart |
| `proc.rs`, `syscall/proc.rs` | what a child sees from `fork`, the second return value |
| `syscall/thr.rs` | a new thread's entry, stack and argument |
| `syscall/sig.rs` | the stack pointer |
| `signal/mod.rs` | single stepping (arm64's `spsr`) |

About ten operations would cover them: get and set the program counter and the stack pointer, the system call's
number and arguments, set its result or its error, back up to restart it, prepare a child's frame, prepare a thread's
frame, single step.

## 5. Proposal for step 2

One small trait for each concern, declared in `arch/hal` and implemented by both crates on a type without data. The
calls stay direct and inlined, so nothing is paid on a hot path, but benchmarks have to confirm that for the system
call and fault paths. ARCHITECTURE.md §3's single `Arch` trait goes. In this order:

| # | Contract | Why here | Size |
|---|---|---|---|
| 1 | **Page tables** | The best mirrored, 48 sites in 8 files, and what RV64 needs first. Settles the address space number (`asid`), and gives `sync_code` and `flush_range` an x86 half that does nothing, so that RV64 must answer | S-M |
| 2 | **Trap frame** | The ten operations above; the `TrapFrame` fields become private to the per-architecture code. Needed for step 3 | M |
| 3 | **Traps** | Mostly `signal/trap.rs`: each architecture classifies its own trap into the signal, code and address, as FreeBSD's `trap.c` does per machine | S |
| 4 | **User memory and FP** | Already the same on both; only `fpu::describe` to settle | S |
| 5 | **Interrupts and timers** | Not in `arch`: declare what `intc.rs` and `time.rs` already offer the rest of the kernel (set up, send a call or a reschedule, the interrupt domain, read the counter, set a deadline), and split `intc.rs` by architecture | M |
| 6 | **CPU start** | `smp.rs`'s `arch_start` is the contract; its two versions move to files of their own | S |

Left alone: the I/O ports, model registers, `coretemp` and `hwpstate_amd` belong to x86, and `idregs` and `its` to
arm64. `hal` already covers CPU control; the four duplicates in `cpu` can go to `hal::irq` along the way.

With each contract, its share of the 32 silent answers becomes a value the architecture must give. Contract 1 shows
whether the rest is worth it: if it finds no difference and saves no condition, stop there. It did both (section 7).

## 6. How the list was made

Every public item of `arch/hal`, `arch/x86_64` and `arch/aarch64` was marked `#[deprecated]` in a throwaway
worktree, and the kernel compiled for both targets, with and without `ktest`. The compiler then reports each use with
its place, whatever the alias or import. It does not see:

- a type that is used but never named, nor its fields if they are in a tuple struct;
- `target_arch` conditions and `core::arch` calls, which were searched as text;
- the few other crates with `target_arch` conditions (10 files under `sys/` and `drivers/`, and `lib/base/abi`), which
  are outside this list. The loader also uses `arch-aarch64`, for its cache maintenance.

## 7. Contract 1 as built: `hal::mmu::Paging`

A trait in `arch/hal/src/mmu.rs`, implemented by both crates on `mmu::Mmu`, a type without data. The kernel names
that type; every call is direct.

**What it settled.**
- The address space number is a `SpaceTag`, which x86-64 takes and ignores (`TAGS` is 0). `activate`, the user
  flushes and the allocator are the same code on both.
- What differed is now a constant to be given: `TAGS`, `BROADCASTS` (do flushes reach every CPU), `ROOT_HOLDS_KERNEL`,
  `STALE_FAULTS`, `CACHES_INVALID`, `TRACKS_REFERENCES`, `CODE_NEEDS_SYNC`, `LARGE_PAGE_INDEX`.
- `sync_code` and break-before-make exist on both; on x86-64 they do nothing or are compiled out.

**What it saved.** 48 of the 406 lines of `kernel/src` that name `target_arch` (tests included), 8 of the 23 with
`cfg!`. The silent answers of section 4 for `mincore`, for faults on fresh mappings and for `sync_code` are gone. The
tunable's name in `mm/mod.rs` now names both architectures, so a third has to add its own. In `mm/`, what is left
is that name and the two helpers for starting CPUs (contract 6).

**What it changed.** On aarch64 a flush of several pages has one barrier before and one wait after, as FreeBSD's
`pmap_s1_invalidate_strided`, where each page had its own pair. Its speed is not measured (that needs the Orange Pi).

**What it costs.** Nothing that can be measured on amd64 (bhyve on the build server, 10 runs a side, against c9be556d):
page faults +0.2% (anonymous) and +0.5% (copy on write), `mmap` +0.3%, `fork` +0.2%, a context switch +0.2% (across
CPUs +1.6%, noisy), a TLB shootdown +0.3%; suite `p4` -0.1% overall, `p2` +0.9%, that from contended locks and other noisy ones it does not touch.

**What it found for RV64**, in the review of the contract's text:
- Its TLB may keep invalid entries (without Svvptc). FreeBSD's `pmap_fault` flushes and tries again, for kernel
  addresses too; the kernel here does not yet. `CACHES_INVALID = true` stops the build with that message.
- Tags without broadcast flushes do not work here: a CPU that has left a space is not called to flush it. RV64
  starts with `TAGS` 0, or the kernel learns to track that. Also stopped at build time.
- `activate` has to be a full barrier there, and to drop the last space's translations itself.

## 8. Contract 2 as built: `hal::frame::UserFrame`

A trait in `arch/hal/src/frame.rs`, implemented by both crates on `trap::TrapFrame` itself. Section 4's ten operations
became sixteen, with four constants.

The fields stay public: signal frames, `struct reg` and the emulated instructions are kernel code of one architecture
and need them. Generic code cannot use them, because it would not compile for the other architecture.

**What it saved.** 28 of the 365 lines of `kernel/src` that name `target_arch`. Decoding a system call is one function
where there were four, and the silent answer for `sigreturn` (`SIGRETURN_ENDS_CALL`) is gone.

**What it found.** Writing down what a step has to do showed two defects, each now with a test that failed before
(`step_through` in `tests/user/ptrace.c`; stock 15.2 passes on amd64):
- amd64: a child forked while a debugger stepped its parent took the step along and died of `SIGTRAP`.
- arm64: a step ended at a system call, and the process ran on. The flag in `spsr` is clear once `svc` is done, and
  nothing else said that the thread was being stepped (FreeBSD's `PCB_SINGLE_STEP`). `TrapFrame::step` does.

**What else changed.** On arm64 a forked child keeps only the interrupt mask of the parent's flags (`cpu_fork`), not
just the carry cleared. After a bad pointer, `pdfork` and `pdrfork` leave the second result register alone, as on
FreeBSD.

**What it found for RV64:**
- FreeBSD has no single step there. `CAN_STEP = false` stops the build until `PT_STEP` can fail.
- The thread pointer is a register of the frame, where the kernel sets it apart (`hal::user::set_tls`). To be settled
  with contract 4.
- The entry has to move `sepc` past the `ecall` itself.
- `syscall/thr.rs`'s `fork_fpu` still asks for x86-64 by name. RV64 copies the creator's FP state too, and would
  silently not. Also contract 4's.

## 9. Contract 3 as built: `UserTrap`

A trait in `kernel/src/signal/trap.rs`, implemented on each arch crate's `TrapReport` in `signal/x86_64.rs` and
`signal/aarch64.rs`. It is in the kernel and not in `arch/hal` because the answers need the kernel: the saved FP
registers, the program's memory, the ID registers it is shown. Two operations:

- `number`: `si_trapno`.
- `classify`: settled (an instruction emulated, SVE started), a page the VM has not resolved, one step done, or a signal
  with its code and address. A broken machine is fatal there.

What follows from the answer is one function for every architecture. FreeBSD does the same split with one `trap.c` for
each machine.

**What it saved.** Only 8 of the 337 lines of `kernel/src` that name `target_arch`: there were few, but large. No silent
"otherwise" was among them.

**What it found.** Writing the answers down meant comparing them with FreeBSD's one by one. `tests/user/traps.c` now checks
them, and passes on stock 15.2 on both architectures. These were wrong:
- amd64: alignment checks never came (`CR0.AM` was off), so a program that sets the AC flag ran on.
- amd64: `CR0.NE` was never set. A CPU starts without it, and an x87 exception is then no trap. The first CPU has what the
  firmware left; the others start from INIT, and there such an exception hung a virtual machine under KVM. Firmware calls now start with clean FP registers (`fpu_kern_enter`), so that
  a program's pending exception does not trap in them.
- amd64: a denormal operand is `FPE_FLTUND` on FreeBSD, and a fault of the x87 stack `FPE_FLTSUB`.
- arm64: the memory copy and set instructions (FEAT_MOPS) killed the program with `SIGILL` if it moved between their three
  instructions to a CPU that does them the other way. They start again now.
- arm64: an unaligned access reported the address and not the instruction; an illegal state and an unknown exception were
  `SIGILL` and not `SIGBUS`; a failed branch target or pointer authentication had the wrong code; a trapped floating-point
  exception that does not say which it was had code 0.
- arm64: `svc` with a number other than 0 made a system call. It is `SIGILL`.
- arm64: cleaning the cache of a read-only page that was not there yet was taken for a write, and refused. By reading:
  QEMU's emulation does not fault there.
- Both: a trap that only a broken machine raises (a machine check, a double fault) became a signal on amd64. It is fatal
  now, as on FreeBSD and as it was on arm64.

**What it found for RV64:**
- The page fault answer takes any address, so its check of the address range has no place here: the VM says `SEGV_MAPERR`.
- The first FP instruction arrives as an illegal instruction; FreeBSD starts the FP state and runs it again, which is
  `Settled`.
- Access faults report the instruction's address with `BUS_ADRERR`, and an exception FreeBSD does not know panics.
- `TrapReport` itself (`pc`, `frame_pointer`, its text) and the backtrace functions are mirrored, not declared. A third
  architecture does not build without them, so they can wait.

## 10. Contract 4 as built: `hal::uaccess::UserMemory` and `hal::fpstate::FpUnit`

Two traits in `arch/hal`, implemented by each arch crate on a type without data (`user::Memory`, `fpu::Fpu`).

- `UserMemory`: the two copies and the five single-word accesses, which were mirrored already. New are the answers that
  were hidden: does a copy of nothing look at the address (`CHECKS_EMPTY`), which address does the CPU use for the one a
  program gives (`address`), and since which FreeBSD version may a program keep marks in the bits that are left out
  (`MARKS_SINCE`).
- `FpUnit`: turning the unit on, whether all CPUs save the same, what a new thread starts with (`THREADS_INHERIT`), and
  the boot message.

`hal::fpu::LAZY` has no "otherwise" any more: a third architecture does not build until it says. The scheduler's
`fpu_read`, `fpu_write` and `fpu_drop` now serve arm64 too, so signals, `exec` and core dumps ask one question. What a
forked child does not inherit is a hook (`hal::fpu::fork`), not an assembly call in `proc.rs`. `UserFrame` got
`set_thread_pointer`, for an architecture whose thread pointer is a register of the frame.

**What it saved.** 15 of the 329 lines of `kernel/src` that name `target_arch`, and five silent answers.

**What it found.** `tests/user/userstate.c` checks these; it passes on stock 15.2 on both architectures.
- arm64: **tagged addresses did not work at all.** FreeBSD has the CPU ignore an address's top byte for programs linked
  for 15.0 and later. Here every such access was a `SIGSEGV`, and every system call given such a pointer `EFAULT`,
  though a core dump said the byte was ignored. It is a property of the address space now (`TCR_EL1.TBI0`), set by
  `exec` and copied by `fork`; older programs still fault. Stock 15.2 fails if a page's first touch is through a tagged
  address. FreeBSD's main branch takes the tag off for the program's own faults (570b8b2575); here the kernel's are
  resolved too, so that a system call does not depend on whether the page is there.
- arm64: `exec` with no memory for an empty FP image left the old program's registers to the new one. No memory is
  needed now.
- arm64: a word that is not aligned was refused before it was tried. Plain loads and stores of such words work on
  FreeBSD; only a compare and swap may not.
- arm64: a thread made by `thr_create` started with SVE on if its creator had used it.
- `thr_new` with a bad thread pointer stores the thread's identifiers before it fails, as on FreeBSD.
- amd64: `poll` of no descriptors with an address in the kernel's half is `EFAULT`.
- `mprotect` outside the user half changes nothing and succeeds, and so does a length that rounds up to 0.

**What it found for RV64:**
- `tp` is a register of the frame, and points 16 bytes past the base `thr_new` gives (`TP_OFFSET`).
- `cpu_fork` and `cpu_copy_thread` copy the parent's FP state without saving the registers first (marked "RISCVTODO"
  there). Ours saves them.
- `CHECKS_EMPTY` is false. The kernel reaches user memory only with `SUM` set; the compare and swap needs alignment.
- The FP unit is off, initial, clean or dirty in the frame's status register, which suits `LAZY`; the first instruction
  arrives as an illegal instruction (section 9).

## 11. Contract 5 as built: `hal::clock::Clock` and `Controller`

- `Clock`, in `arch/hal`, implemented on `clock::CpuClock`: the counter, with and without order, the CPU's one-shot timer
  on it, and what sysctl and libc are told of both. arm64's `cancel_deadline`, under a condition in `time.rs`, is
  `quiet` now: what to do after an interrupt when nothing more is wanted.
- `Controller`, in `kernel/src/intc/mod.rs`, implemented on `Machine` in `intc/x86_64.rs` and `intc/aarch64.rs`. It is in
  the kernel because the answers need the firmware's tables and the device mapper. Setting up a CPU, sending the two
  interprocessor interrupts, the domain of ACPI's interrupts, ISA's, messages, and `take`: acknowledge an interrupt, say
  what it is for, end it. What follows from the answer is one function for every architecture.

`intc.rs` was one file with 44 conditions; six are left, which choose the file and what else it offers. The I/O APICs' pins and windows and
the redistributors keep functions of their own: only code of the same architecture asks for them.

**What it saved.** 62 of the 314 lines of `kernel/src` that name `target_arch`.

**What it found.** Saying what the counter promises showed that amd64's did not keep it: `counter` was a plain `rdtsc`, which
the CPU may run before an earlier load has its value. The time read after seeing another CPU's time could be before it.
On the build server's Intel CPU that was half of the readings of a test made to show it, by up to 342 cycles. FreeBSD reads the
timecounter with `rdtscp`, or behind a fence where there is none; so does the kernel now. A guest under KVM on an AMD CPU
does not show it. arm64's `isb` waits only for loads whose value has been branched on, which the contract now says and the
reader of the timehands does. Whether the CPUs' counters agree at all, which FreeBSD tests on amd64 (`test_tsc`), is still
taken for granted.

**What it found for RV64:**
- The timer's interrupt stays while the count is past the deadline, as arm64's: `quiet` sets it to the end of time. It is set
  by a call to the firmware, or by `stimecmp` where the CPU has it.
- There is one software interrupt for every interprocessor request, so the sender leaves a bit saying which, and one interrupt may be
  both of ours: `take` can call back more than once, and `send` gets the CPU's number, not only its hardware id.
- One firmware call interrupts a set of CPUs. `Controller` sends to one or to all others; a set costs a call for each, so it
  should get an operation for that then.
- `rdtime` is ordered with loads by `fence r, i` only. FreeBSD does without.
- The PLIC ignores the end of an interrupt that is not enabled, and `sys/irq` masks a level before `take` ends it: `mask`
  has to set the priority to 0 there, as FreeBSD's does.
- With messages (IMSIC), only the CPU itself reaches its enable bits, and the APLIC does not send a level again by itself
  when it is still there after the handler.
- FreeBSD's PLIC driver and its timer find themselves in the devicetree. With ACPI, the MADT describes the controllers and the
  RHCT the counter's frequency.

## 12. Contract 6 as built: `Starter`

In `kernel/src/smp/mod.rs`, implemented on `Machine` in `smp/x86_64.rs` and `smp/aarch64.rs`. Two operations:

- `in_number_order`: which of the firmware's CPUs to start, in the order FreeBSD numbers them;
- `start`: have one run `ap_main` on a given stack, or say that it was not started.

Allocating the stack, the wait, what a failure means for the CPUs after it, and `ap_main` were common already and stay so. The half in
the `arch` crates (`smp::ap_start`: from the CPU's first instruction to `ap_main`) has no trait: the kernel does not call it.

**What it saved.** 11 of the 257 lines of `kernel/src` that named `target_arch` by then. 246 are left, of 360 when the list was made.

**What it found.** Saying which CPUs `start` must not be asked for showed two that amd64 did not leave out. INIT resets the CPU it
reaches, whatever it is doing:
- A CPU the firmware lists twice, which it may do with an APIC and an x2APIC entry, was started again while it ran (arm64's firmware refuses that). With every entry doubled, a
  guest with 4 CPUs counted 7, of which 3 were dead.
- Without x2APIC, an ID over 254 was cut to eight bits, so 256 would have reset CPU 0. FreeBSD ignores those (`madt_add_cpu`).

On arm64, PSCI's answer was read as 64 bits, of which only 32 mean something.

A CPU that the firmware refuses no longer costs its stack, and the wait is FreeBSD's 5 seconds rather than 1.

**What it found for RV64:**
- `sbi_hsm_hart_start` is like PSCI's `CPU_ON`: a physical address, translation off, and one argument. arm64's file is the pattern, with
  its identity map.
- FreeBSD numbers the harts by rotating their IDs until the boot hart is 0.
- The firmware parser does not know the MADT's entry for a hart (RINTC), and `HwId` needs a variant for it. The entry also has the
  number of the hart's external interrupt controller, which `intc::init_ap` will want.
- The kernel cannot read its own hart ID: the loader has to hand the boot hart's over.
- The firmware may answer that a start failed without saying whether the hart may still come. `start` has only yes and no; it
  would need a third answer, treated like a CPU that did not check in.
