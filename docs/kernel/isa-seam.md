# The architecture contracts

Status: built

What `kernel/` uses of the architecture crates, and the contracts between them. All six are
built, on AMD64, ARM64 and RV64. The aim is that a new architecture fails to compile until it has
answered every question, instead of silently getting another's answer.

## 1. Shape of a contract

One small trait per concern, declared in `arch/hal` and implemented by each crate on a type without
data (or on the frame type itself). Calls are static and inlined, so hot paths pay nothing. Where an
answer needs the kernel (saved registers, the program's memory, firmware tables), the trait is in
`kernel/`. What differs between architectures is a constant or method that must be given.

`hal` also declares the linked hooks for the things arch-neutral crates need: interrupt masking, CPU
number, per-CPU pointer, context creation and switching (`hal::Context`), idle wait, FP save areas
(`hal::fpu`), critical sections. On the host the hooks are inert, so `sys/*` unit tests run.

## 2. What the kernel names

The kernel also reaches, through the concrete arch crate's modules (which the
`arch-*` crates mirror name for name): page tables and caches, traps and backtraces, user state,
interrupt controllers, timers, CPU start and power calls, CPU control, CPU identity and model
registers, and I/O ports. Items left alone as belonging to one architecture: I/O ports, model
registers, `coretemp` and `hwpstate_amd` (x86); `idregs` and `its` (arm64).

Signatures that are not mirrored:

| Item | x86_64 | aarch64 | riscv64 |
|---|---|---|---|
| `user::activate` | `(root)` | `(root, asid)` | `(root)` |
| `user::flush_page` | `(va)` | `(va, asid)` | `(va)` |
| `fpu::describe` | `-> (&str, u64)` | `-> (&str, usize)` |

(The paging contract's `SpaceTag` covers the address space number for the callers that go through it.)
Nothing checks mirrored names except building for that architecture.

## 3. Silent answers

A condition written `not(target_arch = "x86_64")`, or `cfg!(...)` with an "otherwise", gives a new
architecture another's answer without an error; so does a block for one architecture with nothing for the
others. Each contract removes its share. In what remains, name every architecture (`any(target_arch =
"aarch64", target_arch = "riscv64")`), so that the next one fails to compile. `cfg!` needs an extra look,
since both arms always compile: `hw.machine`, the mapping attributes of `pciio.rs` and the FP state a new
thread copies (`syscall/thr.rs`) are examples of answers that differ on each.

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

The address space number is a `SpaceTag`, which x86-64 and RV64 take and ignore (`TAGS` is 0), so
`activate`, user flushes and the allocator are the same code on all. Constants each architecture must
give: `TAGS`, `BROADCASTS` (do flushes reach every CPU), `ROOT_HOLDS_KERNEL`, `STALE_FAULTS`,
`CACHES_INVALID`, `TRACKS_REFERENCES`, `CODE_NEEDS_SYNC`, `LARGE_PAGE_INDEX`. `sync_code` and
break-before-make exist on both and compile out on x86-64. On aarch64 a flush of several pages has
one barrier before and one wait after, as FreeBSD's `pmap_s1_invalidate_strided`.

RV64:
- Its TLB may keep invalid entries. For user memory a stale fault is answered by a flush and a retry
  (`STALE_FAULTS`), as in FreeBSD's `pmap_fault`. For kernel memory `CACHES_INVALID` has `sync_new_mappings`
  reach every CPU through the firmware before the mapping is used: a fault on a CPU's own stack could not
  be handled.
- `TAGS` is 0. Tags without broadcast flushes need the kernel to know which CPUs may hold a space's
  translations after leaving it.
- `activate` is a full barrier and drops the last space's translations itself; global ones stay.
- New code is made visible to every CPU by the firmware's remote `fence.i` (`sync_code`).
- Device accesses are ordered by neither Rust's fences nor its atomics, which name only memory. So every
  register access goes through `arch/io` (`regs::Mmio`, `hal::io`), which fences it on both sides there and
  is a plain volatile access elsewhere. Do not reach a register with `read_volatile`.

### 5.2 Trap frame

`UserFrame` covers what generic code needs of a saved frame: program counter and stack pointer,
system call number and arguments, setting a result or error, backing up to restart, preparing a
child's and a new thread's frame, the thread pointer (`set_thread_pointer`), single step. Fields stay
public for per-architecture code.

Behavior it keeps: on arm64 a forked child keeps only the interrupt mask of the parent's flags; after
a bad pointer, `pdfork` leaves the second result register alone; a step that ends at a system call
still stops (`TrapFrame::step` records it, since `svc` clears the flag in `spsr`); a child of a
stepped parent does not inherit the step.

RV64: `CAN_STEP` is false, as FreeBSD has no single step there: `PT_STEP` and its kin fail with
`EOPNOTSUPP`. The thread pointer is a frame register, and the entry moves `sepc` past `ecall` itself.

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

RV64: the page fault answer takes any address (the VM says `SEGV_MAPERR`); the first FP instruction
arrives as an illegal instruction and is `Settled`; access faults report the instruction address with
`BUS_ADRERR`; an unknown exception panics. `TrapReport` and the backtrace functions are mirrored, not
declared.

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

RV64: `tp` points 16 bytes past the base `thr_new` gives; a fork saves the FP registers before it copies
their state, where FreeBSD's `cpu_fork` copies without saving; `CHECKS_EMPTY` is false; user memory is
reached with `sstatus.SUM` set for the access alone.

### 5.5 Interrupts and timers

`Clock`: the counter (ordered and unordered), the one-shot timer on it (`quiet` when nothing more is
wanted), and what sysctl and libc are told. `Controller`: set up a CPU, send the two interprocessor
interrupts, the domain of ACPI's interrupts, ISA's, messages, and `take` (acknowledge, name the
source, end). `intc/x86_64.rs` and `intc/aarch64.rs` implement it.

The counter must be ordered with earlier loads. amd64 reads with `rdtscp` or behind a fence: a plain
`rdtsc` let the time read after seeing another CPU's time be before it. arm64's `isb` waits only for
loads whose value has been branched on, which the timehands reader does. Whether the CPUs' counters
agree at all (FreeBSD's `test_tsc`) is assumed, not tested.

RV64: MADT describes the controllers and RHCT the counter's frequency. The timer interrupt stays pending
past the deadline, so `quiet` sets the far future, by `stimecmp` where every CPU has Sstc and by SBI
otherwise. Ordering the counter with loads takes `fence r, i`. Only the Advanced Interrupt Architecture is
supported: each CPU's interrupt file (IMSIC) gives out identities as amd64's vectors are, two of them for
the interprocessor interrupts. The platform's controller (APLIC) turns wired interrupts into messages; it
does not resend a level that is still active, so the handler's end asks for it. Only the CPU itself
reaches its file's enable bits, so they are all on, and an interrupt is masked at its source. A machine
with only a PLIC is refused at boot.

### 5.6 CPU start

`Starter` has two operations: `in_number_order` (which of the firmware's CPUs to start, each once, in the
order FreeBSD numbers them) and `start` (have one run `ap_main` on a given stack, or say that it was not
started; a start whose outcome is unknown counts as started, and the CPU as one that did not check in). The stack, the wait, what a failure means for the CPUs after it, and `ap_main` are common. The
half in the `arch` crates, from the CPU's first instruction to `ap_main` (`smp::ap_start`), has no trait:
the kernel does not call it.

Rules that must not be undone:
- amd64: INIT resets the CPU it reaches, whatever it is doing. An APIC ID that the firmware lists twice is
  started once, and one that the APIC cannot address (over 254 without x2APIC) or over FreeBSD's
  `MAX_APIC_ID` is left out.
- arm64: PSCI's status is the low 32 bits of `x0`.

RV64: `sbi_hsm_hart_start` is like PSCI's `CPU_ON` (physical address, translation off, one argument), and
arm64's file is the pattern. CPUs are started in MADT's order after the boot hart, which the loader names
in the handoff, since the kernel cannot read its own hart ID.
