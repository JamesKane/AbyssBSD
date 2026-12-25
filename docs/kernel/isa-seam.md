# The architecture contracts

Status: built

What `kernel/` uses of the architecture crates, and the contracts between them. All six are
built. The aim is that a third architecture (RV64) fails to
compile until it has answered every question, instead of silently getting x86-64's or arm64's answer.

## 1. Shape of a contract

One small trait per concern, declared in `arch/hal` and implemented by both crates on a type without
data (or on the frame type itself). Calls are static and inlined, so hot paths pay nothing. Where an
answer needs the kernel (saved registers, the program's memory, firmware tables), the trait is in
`kernel/`. What differs between architectures is a constant or method that must be given.

`hal` also declares the linked hooks for the things arch-neutral crates need: interrupt masking, CPU
number, per-CPU pointer, context creation and switching (`hal::Context`), idle wait, FP save areas
(`hal::fpu`), critical sections. On the host the hooks are inert, so `sys/*` unit tests run.

## 2. What the kernel names

The kernel also reaches, through the concrete arch crate's modules (which `arch-x86_64` and
`arch-aarch64` mirror name for name): page tables and caches, traps and backtraces, user state,
interrupt controllers, timers, CPU start and power calls, CPU control, CPU identity and model
registers, and I/O ports. Items left alone as belonging to one architecture: I/O ports, model
registers, `coretemp` and `hwpstate_amd` (x86); `idregs` and `its` (arm64).

Signatures that are not mirrored:

| Item | x86_64 | aarch64 |
|---|---|---|
| `user::activate` | `(root)` | `(root, asid)` |
| `user::flush_page` | `(va)` | `(va, asid)` |
| `fpu::describe` | `-> (&str, u64)` | `-> (&str, usize)` |

(The paging contract's `SpaceTag` covers the address space number for the callers that go through it.)
Nothing checks mirrored names except building for that architecture.

## 3. Silent answers a third architecture would get

Conditions written `not(target_arch = "x86_64")` or `cfg!(...)` have an "otherwise" that RV64 would
take without an error. Each contract removes its share. Known wrong ones for RV64, going by FreeBSD's
`sys/riscv`:

| Place | Would answer | RV64 needs |
|---|---|---|
| `sysctl.rs`: `hw.machine`, `hw.machine_arch` | `arm64`, `aarch64` | `riscv`, `riscv64` |
| `pciio.rs` mapping attributes | arm64's memory attribute numbers | riscv's (`vm.h`) |
| `syscall/thr.rs` `fork_fpu` | copies only on x86-64 | copy the creator's FP state |

A block for one architecture with nothing for the others is also skipped silently; `sync_code` for new
instructions was such a case and is now part of the paging contract.

## 4. Registers by name

Signal frames, `ptrace.rs`'s machine modules, `signal/trap.rs` and `idregs.rs` are per-architecture
code and use `TrapFrame` fields directly. Generic code cannot, because it would not compile for the
other architecture: it goes through `UserFrame`.

## 5. Contracts

| # | Contract | Declared in | Implemented on | State |
|---|---|---|---|---|
| 1 | Page tables, TLB, caches | `arch/hal/src/mmu.rs` (`Paging`) | `mmu::Mmu` | Built |
| 2 | Trap frame | `arch/hal/src/frame.rs` (`UserFrame`) | `trap::TrapFrame` | Built |
| 3 | Traps from user mode | `kernel/src/signal/trap.rs` (`UserTrap`) | `TrapReport` | Built |
| 4 | User memory and FP | `arch/hal/src/uaccess.rs` (`UserMemory`), `fpstate.rs` (`FpUnit`) | `user::Memory`, `fpu::Fpu` | Built |
| 5 | Interrupts and timers | `arch/hal/src/clock.rs` (`Clock`), `kernel/src/intc/mod.rs` (`Controller`) | `clock::CpuClock`, `intc::Machine` | Built |
| 6 | CPU start | `kernel/src/smp/mod.rs` (`Starter`) | `smp::Machine` | Built |

### 5.1 Paging

The address space number is a `SpaceTag`, which x86-64 takes and ignores (`TAGS` is 0), so
`activate`, user flushes and the allocator are the same code on both. Constants each architecture must
give: `TAGS`, `BROADCASTS` (do flushes reach every CPU), `ROOT_HOLDS_KERNEL`, `STALE_FAULTS`,
`CACHES_INVALID`, `TRACKS_REFERENCES`, `CODE_NEEDS_SYNC`, `LARGE_PAGE_INDEX`. `sync_code` and
break-before-make exist on both and compile out on x86-64. On aarch64 a flush of several pages has
one barrier before and one wait after, as FreeBSD's `pmap_s1_invalidate_strided`.

For RV64:
- Its TLB may keep invalid entries (without Svvptc). FreeBSD's `pmap_fault` flushes and retries, for
  kernel addresses too; this kernel does not. `CACHES_INVALID = true` stops the build.
- Tags without broadcast flushes do not work: a CPU that has left a space is not called to flush it.
  RV64 starts with `TAGS` 0, or the kernel learns to track that. Stopped at build time.
- `activate` must be a full barrier and drop the last space's translations itself.

### 5.2 Trap frame

`UserFrame` covers what generic code needs of a saved frame: program counter and stack pointer,
system call number and arguments, setting a result or error, backing up to restart, preparing a
child's and a new thread's frame, the thread pointer (`set_thread_pointer`), single step. Fields stay
public for per-architecture code.

Behavior it keeps: on arm64 a forked child keeps only the interrupt mask of the parent's flags; after
a bad pointer, `pdfork` leaves the second result register alone; a step that ends at a system call
still stops (`TrapFrame::step` records it, since `svc` clears the flag in `spsr`); a child of a
stepped parent does not inherit the step.

For RV64: FreeBSD has no single step (`CAN_STEP = false` stops the build until `PT_STEP` can fail);
the thread pointer is a frame register; the entry must move `sepc` past `ecall` itself.

### 5.3 Traps from user mode

`UserTrap` has two operations: `number` (`si_trapno`) and `classify`, which answers: settled (an
instruction emulated, SVE started), a page the VM has not resolved, a step done, or a signal with its
code and address; a broken machine (machine check, double fault) is fatal there. What follows is one
function for all architectures. `tests/user/traps.c` checks the answers and passes on stock FreeBSD
15.2.

Rules that must not be undone:
- amd64: `CR0.AM` and `CR0.NE` are set (else alignment checks never arrive and x87 exceptions hang a
  VM); firmware calls start with clean FP registers so a program's pending exception does not trap in
  them.
- arm64: the memory copy and set instructions (FEAT_MOPS) restart if a thread moves CPU between their
  three instructions; cache maintenance on a not-yet-present read-only page is not a write.

For RV64: the page fault answer takes any address (the VM says `SEGV_MAPERR`); the first FP
instruction arrives as an illegal instruction and is `Settled`; access faults report the instruction
address with `BUS_ADRERR`; an unknown exception panics. `TrapReport` and the backtrace functions are
mirrored, not declared.

### 5.4 User memory and floating point

`UserMemory` is the two copies and five single-word accesses, plus three answers: whether a copy of
nothing checks the address (`CHECKS_EMPTY`), which address the CPU uses for a program's
(`address`), and since which FreeBSD version programs may keep marks in ignored address bits
(`MARKS_SINCE`). `FpUnit` is turning the unit on, whether all CPUs save the same, what a new thread
inherits (`THREADS_INHERIT`) and the boot message. `hal::fpu::LAZY` has no default. A forked child's
state is prepared by `hal::fpu::fork`. `tests/user/userstate.c` checks this.

Rules:
- arm64: for programs linked for FreeBSD 15.0 and later the CPU ignores an address's top byte
  (`TCR_EL1.TBI0`, a property of the address space set by `exec`, copied by `fork`), and the
  kernel's own accesses resolve such addresses too, so a system call does not depend on whether the
  page is present. Older programs fault.
- arm64: unaligned plain loads and stores work; only compare-and-swap needs alignment. A thread from
  `thr_create` does not start with SVE on because its creator used it.

For RV64: `tp` points 16 bytes past the base `thr_new` gives; FreeBSD's `cpu_fork` copies FP state
without saving registers first, and ours saves them; `CHECKS_EMPTY` is false; user memory needs `SUM`.

### 5.5 Interrupts and timers

`Clock`: the counter (ordered and unordered), the one-shot timer on it (`quiet` when nothing more is
wanted), and what sysctl and libc are told. `Controller`: set up a CPU, send the two interprocessor
interrupts, the domain of ACPI's interrupts, ISA's, messages, and `take` (acknowledge, name the
source, end). `intc/x86_64.rs` and `intc/aarch64.rs` implement it.

The counter must be ordered with earlier loads. amd64 reads with `rdtscp` or behind a fence: a plain
`rdtsc` let the time read after seeing another CPU's time be before it. arm64's `isb` waits only for
loads whose value has been branched on, which the timehands reader does. Whether the CPUs' counters
agree at all (FreeBSD's `test_tsc`) is assumed, not tested.

For RV64: the timer interrupt stays pending past the deadline (`quiet` sets the far future), by SBI or
`stimecmp`; one software interrupt carries every IPI, so the sender records which and `take` may call
back twice, and `send` needs the CPU number; one SBI call can interrupt a set of CPUs, so `Controller`
should get that operation; `rdtime` orders with loads only via `fence r, i`; the PLIC ignores
end-of-interrupt for a disabled source, so `mask` must set priority 0; with IMSIC only the CPU reaches
its enable bits and APLIC does not resend a level by itself; with ACPI, MADT describes the controllers
and RHCT the counter frequency.

### 5.6 CPU start

`Starter` has two operations: `in_number_order` (which of the firmware's CPUs to start, each once, in the
order FreeBSD numbers them) and `start` (have one run `ap_main` on a given stack, or say that it was not
started). The stack, the wait, what a failure means for the CPUs after it, and `ap_main` are common. The
half in the `arch` crates, from the CPU's first instruction to `ap_main` (`smp::ap_start`), has no trait:
the kernel does not call it.

Rules that must not be undone:
- amd64: INIT resets the CPU it reaches, whatever it is doing. An APIC ID that the firmware lists twice is
  started once, and one that the APIC cannot address (over 254 without x2APIC) or over FreeBSD's
  `MAX_APIC_ID` is left out.
- arm64: PSCI's status is the low 32 bits of `x0`.

For RV64: `sbi_hsm_hart_start` is like PSCI's `CPU_ON` (physical address, translation off, one argument),
so arm64's file is the pattern. FreeBSD rotates the hart IDs until the boot hart is 0. The firmware parser
does not know the MADT's entry for a hart (RINTC); `HwId` needs a variant for it, and `intc::init_ap` will
want the interrupt controller number it holds. The kernel cannot read its own hart ID, so the loader has
to hand the boot hart's over. The firmware may answer that a start failed without saying whether the hart
may still come: `start` then needs a third answer, treated like a CPU that did not check in.
