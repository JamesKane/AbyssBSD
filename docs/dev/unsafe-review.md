# The `unsafe` review

Status: reference

For every source file with `unsafe` code under `arch`, `boot`, `drivers`, `kernel`, `lib`, `modules`, `platform` and `sys`, this document states what that code relies on. Read a file's section before changing it, and keep the section true.

## 1. The check

`docs/dev/unsafe-review.tsv` has one line per file: path, digest of its `unsafe` code, number of sites, the commit it was reviewed at, and who reviewed it. The digest covers every `unsafe` block, function, implementation and `extern` block, and every `global_asm!`, without comments and with white space folded. A change of comments or safe code leaves it unchanged, but safe code can still break an `unsafe` argument, so review the whole diff.

```sh
cargo xtask unsafe-review                  # what is stale, unrecorded or without a section
cargo xtask unsafe-review --record PATH[,PATH] --commit <commit> --by "<who>"
```

`cargo xtask check` fails on a stale or missing line, on a line for a file with no `unsafe` code, and on a file with no section here. A section is a heading that is exactly `### <path>`. The procedure is in the skill `unsafe-review` (`.claude/skills/unsafe-review/`). When a change alters an invariant, correct the file's section; do not append a dated note.

A review is reading only. Nothing is run under Miri or a model checker.

### 1.1 Rules that recur

| Rule | What it requires |
|---|---|
| `Sleepable::assume` | The caller is in thread context with no spin lock held. Keep the token a local. Drop-time uses rely on a convention the types do not check. |
| `Plain`, byte views | `repr(C)`, no implicit padding (pads are explicit fields), no invalid bit patterns. `plain::plain!` checks both; no `unsafe impl` by hand. |
| Contract traits (`Platform`, `MsiPlatform`, `PageOps`, `PageSource`, `DmaMemory`, `DmaBuf`, `Paging`) | `unsafe trait`: the address or ownership promise is the implementer's. |
| Module stand-ins (`kernel/src/exports.rs`) | Same signature and effect as what they stand for. |
| Memory others may write (pages, device-shared RAM) | Reach it by address (`PageBytes`, `copy_shared`, volatile), never through `&[u8]` or `&mut [u8]`. |
| Host tests | Test threads may block; test doubles that lend no page address say so. |

## 2. Open hazards

None is known to be a memory error that current code can reach unless stated.

| Hazard | Where |
|---|---|
| A leaked `sched::Current` lends a `&'static Thread` that can outlive the thread. Closing it means lending to a closure at about 400 call sites; `cargo xtask check` flags only the direct forms. | `sys/sched/src/lib.rs` |
| An object frees a page only if no page table maps it. The object does not know the tables; test kernels count and check. | `sys/vm/src/object.rs`, `kernel/src/mm/` |
| `revoke_all` may drop an address space's last `Arc` under a file's lock; a clean page the page daemon has taken but not unmapped is not seen by a concurrent cut; `lend_page` on a pager file lends a page held past the end. | `sys/vm/src/object.rs` |
| A `SpinLock` holder allocating a user page would reclaim with interrupts off. The paging thresholds do not count reserved frames as free. | `sys/vm`, reservations |
| On x86 a CPU acknowledges a flush before reloading, so a speculative walk may meet an old table (FreeBSD does the same). | superpage promotion |
| A CPU that checks in after being given up as lost reads its start block from the heap before its vectors are set. | `kernel/src/smp/mod.rs` |
| A panic's console force does not cover a CPU that did not stop or an NMI report already printing. | `kernel/src/console.rs` |
| Kernel stack overflow on arm64 is not checked at trap entry. | `arch/aarch64/src/trap.rs` |
| A call that only `stop` would end stalls a module's detach (revocation precedes `stop`); documented at `publish_dev`. A module's bus driver deletes children through a sequence that passes over one that is attaching. | `sys/bus`, `kernel/src/kld.rs` |
| `zfs_resume_fs`'s `VERIFY` on a damaged pool stops the machine, as FreeBSD's does. `prune::renamed` can run a teardown on the sync thread. | `modules/zfs` |
| Not a memory error: a FUSE daemon that shows two directories as each other's children can set two `rmdir` calls waiting for each other, as on FreeBSD. | `modules/fusefs`, `sys/vfs/src/ops.rs` |

## 3. Architecture code (`arch/`)

### arch/io/src/lib.rs
- Invariants: `read` and `write` are one volatile access to a pointer the caller vouches for: mapped, aligned, and with an effect on the device that is wanted. The fences around it on riscv64 have no effect of their own.

### arch/mem/src/lib.rs
- The `mv` moves: each pointer aligned to its size and inside a range the caller may
  touch; `memcpy`/`memset`: the C contracts (readable source, writable destination, no overlap);
  the misaligned-source path reads whole aligned words that hold the range's first and last bytes
  (never crosses a page, done in assembly so not a Rust-level out-of-bounds read on the kernel
  target); loops are inline assembly so the compiler cannot turn them back into `memcpy` calls.

### arch/aarch64/src/backtrace.rs
- Every frame record read lies wholly inside the caller's `low..high` (8-aligned, `fp + 16 <= high` with a checked add), which the caller vouches is ordinary memory where mapped; the reads go through `fixup::probe_read`, whose one load has a fixup entry, so an unmapped record ends the walk. `walk` is `walk_within` over the upper half, so a user address is never read. The chain must rise (`next > fp`), so the walk ends.

### arch/aarch64/src/cache.rs
- `CTR_EL0` reads have no side effects; `DC CVAU/CVAC/CIVAC`, `IC IVAU/IALLU(IS)` and barriers change no memory contents.
- The operations by address take a translation fault on an unmapped address (a fatal data abort in the kernel). `sync_icache`, `sync_icache_ranges`, `prepare_code`, `clean_to_poc` and `invalidate_to_poc` are safe and take any `usize`, so the range must be mapped.

### arch/aarch64/src/clock.rs
- Reads of the virtual counter and writes to this CPU's own virtual timer; no memory
  effects.

### arch/aarch64/src/context.rs
- `abyss_context_switch` saves and loads exactly the AAPCS64 callee-saved set plus sp
  at the `hal::Context` word offsets (13 of 16 words); soft-float kernel, so no FP registers live;
  a new context enters `abyss_thread_start` with x19 = entry, x20 = argument, x29 = 0, sp 16-byte
  aligned.

### arch/aarch64/src/cpu.rs
- System-register reads and writes without memory effects.
- `TPIDR_EL1` points at this CPU's `CpuLocal` (static for CPU 0, a leaked `CpuBlock` for the others) from `init_*cpu` on; only the CPU whose `TPIDR_EL1` points at a block touches it, CPU 0's included. `interrupt_nest(0)` alone may load a word of another CPU's, after a move: an aligned load in assembly, whose answer counts only if it is 0.
- `with_local` makes its `&mut CpuLocal` with IRQs and FIQs masked (`daifset #3`).
- `SP_EL0` holds the running thread, which starts with a `hal::ThreadLocal` and outlives its run. `set_current_thread` is an `unsafe fn` private to the crate, called under `hal::set_current_thread`'s contract.
- `semihosting_exit` declares `x0` as `inout`, since the call returns a result there if it returns.
- `write_debug_reg` writes `DBG{B,W}{V,C}R<n>_EL1` only for `n` below the counts in `ID_AA64DFR0_EL1`, and only with `MDSCR_EL1.MDE` clear (`load_debug` turns it off first and on last). Control fields are validated by `set_dbregs` (EL0 only, unlinked, no kernel addresses). `KDE` stays clear (`init_cpu` clears it), so EL1 takes no debug exceptions. `set_mde` read-modify-writes `MDSCR_EL1` with interrupts masked, so it cannot interleave with `sync_step`. The OS lock is open.

### arch/aarch64/src/crypto.rs
- C-ABI assembly routines using only x0-x10 and v0-v7, v16-v19 (caller-saved);
  callers (sys/crypto) hold a kernel FP/SIMD section and pass round keys of `rounds + 1` blocks
  and whole 16-byte blocks. (`rounds` of 10/12/14 only: `rounds == 1` would make the round loop's
  counter wrap; not reachable from the key schedules.)
- `rounds` is 10, 12 or 14; `rounds == 1` would wrap the round loop's counter. The key schedules cannot produce it.

### arch/aarch64/src/entry.rs
- `_start`/`abyss_ap_start` run position-independent under an identity map or with
  the MMU off, interrupts masked, touching only scratch registers and x19-x23 until the stack is
  set; EL2 state is programmed before `eret` to EL1h; the jump to the linked address goes through
  a relocated `.quad` read after the MMU is on; `start` runs once on the boot CPU.
- The MMU-off window does make data accesses (literal pool loads, the AP's `ApBoot`). They are right only because the loader cleans the image to the point of coherency (`cache::prepare_code`) and `smp` cleans the `ApBoot` (`clean_to_poc`).

### arch/aarch64/src/fixup.rs
- Every `(fault, fixup)` pair the assembly emits lies between the linker's `__start_abyss_extable` and `__stop_abyss_extable`, 8-byte aligned and relocated by the loader.
- `abyss_probe_read_u64`'s one load is covered by an entry and returns `{value, faulted}` in x0/x1 (a 16-byte `repr(C)` aggregate).
- `probe_read` is an `unsafe fn`: the fixup covers unmapped addresses only. A mapped device register is read (side effects), and an external abort arrives as an SError that no fixup covers.
- `abyss_probe_exec` keeps the stack 16-aligned across `blr`, and both exits pop the frame it pushed. A fetch abort is recognised by `address == elr` with the link register in the table.

### arch/aarch64/src/fpu.rs
- The save area is `area_size()` bytes, 16-byte aligned, laid out for the boot CPU's SVE vector length `VL`. Every CPU is set to that length through `ZCR_EL1` and checked; one that cannot have it panics at its start. A longer length would overrun the area on each switch out.
- The soft-float kernel never uses V, Z or P registers, so the blocks need no clobber lists.
- `CPACR_EL1.ZEN` holds "this thread started SVE" and is saved and restored with the area.
- `save` loads `p0` again after storing the first-fault register: callers keep running on the registers without a `restore`.
- `fork_area` writes one word inside an area nobody else has. `drop_state` initializes and loads the running thread's own area with interrupts masked, so no switch saves over it or loads half of it. SVE state in a child's area is never seen: SVE traps until it starts, which clears it.

### arch/aarch64/src/gic.rs
- `GICD` holds the distributor window `init_distributor`'s caller mapped for good; `gicd()` asserts that it is set.
- `find_redistributor`, `processor_number` and `enable_private` are `unsafe fn`: a `gicr` argument maps a redistributor's two 64 KiB frames.
- Register indices are bounds-checked by `regs` (`at` asserts `i < N`); the CPU-interface system registers exist on a GICv3 system.

### arch/aarch64/src/lib.rs
- The `abyss_*` hooks are defined once by `kernel_hooks!` with the signatures declared here (Rust ABI on both sides). The `abyss_hal_*` functions match `hal`'s `*Fn` types (checked by the `const _` lines) and pass the hal's contracts through.
- `Racy<T>` is `Sync` on the promise that each use documents its discipline. Its one use is `cpu::CPU0`, which only the CPU whose `TPIDR_EL1` points at it touches.
- `abyss_hal_load_debug` turns its pointer into a `&[u64; 65]` over the `DEBUG_WORDS` words the scheduler passes from a `[u64; 65]`.

### arch/aarch64/src/mmu.rs
- TTBR/TCR changes touch only the half the caller vouches is unused or correctly
  mapped; TLB invalidations and barriers change no memory; `with_tables` runs with interrupts
  disabled, restores TTBR0/TCR and `SP_EL0` (the running thread) after the firmware call.
- The range invalidations (`sys` c8, c2) are undefined on a CPU without them. `RANGES` is 1 only while every CPU that reached `init_cpu` has them, and a CPU without them sees its own mark; `idregs::tlb` makes their operands.

### arch/aarch64/src/smp.rs
- `ap_start` gets a live `ApStart` and a `CpuBlock` dedicated to this CPU, at kernel addresses, with interrupts masked.
- PSCI calls follow SMCCC with the function's effects vouched for by the caller. `psci_call` declares `x4` to `x17` clobbered, since SMCCC 1.0 lets the callee change them.
- `psci_cpu_on` is an `unsafe fn`: it starts a CPU executing at the caller's physical entry with the caller's context.
- `secure_call` has `x0` to `x7` as operands and `x8` to `x17` as clobbers, which covers every SMCCC version. Its `dsb` orders this CPU's stores only. The caller vouches for the monitor's existence, the effects and the memory named.

### arch/aarch64/src/trap.rs
- The vectors run on `SP_EL1` with interrupts masked, save a whole 304-byte `TrapFrame` (a multiple of 16) and restore it on exit. Entries from EL0 swap `SP_EL0` (user stack pointer and running thread from the `TPIDR_EL1` block).
- `dispatch` and every hook return with interrupts masked, so nothing clobbers `ELR_EL1`/`SPSR_EL1` between restore and `eret`.
- A `frame.spsr` from a user-supplied context is filtered by the kernel (`signal::prepare_context` rejects M, AArch32 and DAIF changes; `ptrace` takes only `PSR_SETTABLE_64`).
- The entry stores `slot` and `step` as a pair at offset 288. `step` is set with interrupts masked from the CPU's bit before anything else runs there; every way to EL0 goes through `user_return`, which sets that bit from the frame. The step's own exception does not set `step` (else an unwanted step trap recurs forever).
- A cache maintenance fault is decoded as a read; only `svc #0` is a system call.
- Limit: entry does not check `SP_EL1`. A kernel stack overflow into the guard page faults again inside the vector until a frame is written below the guard.

### arch/aarch64/src/user.rs
- User memory is touched only by `LDTR`/`STTR` (EL0 permissions, so a kernel address faults; every user page has AP[1] set). Compare-and-swap uses exclusives, which run with the kernel's rights: the caller checks the range below `USER_END`, and PAN is lifted and restored on every exit, the fault exit included.
- Each such instruction has an `abyss_extable` entry whose fixup uses no stack and returns through x30.
- `address` removes bits 56 to 63 (top-byte tags) and keeps bit 55, so no kernel-half address passes for a user one.
- `enter_user` jumps to the common exit path with sp at the frame and interrupts masked. The frame must be 16-byte aligned (`TrapFrame` asks only for 8): it becomes `SP_EL1`, and a misaligned one is a stack alignment fault.
- System register writes (CNTKCTL, SCTLR.MSCEn/SPAN, TCR.E0PD1, MDSCR.SS, TPIDR_EL0, TTBR0) change only EL0's view.

### arch/riscv64/loader/src/lib.rs
- Invariants: boot services give 1:1 addresses. While `has_sv48` tries a mode, interrupts are off and the scratch table maps all below 2^47 where it is, which the loader and all RAM are. An unsupported mode leaves `satp` unchanged. `enter` is called after boot services ended, with the entry of a loaded kernel.

### arch/riscv64/src/backtrace.rs
- Invariants: every read goes through `probe_read`, so an unmapped record ends the walk. The caller vouches that `low..high` is ordinary memory where it is mapped; `walk` covers the whole upper half and is only for the caller's own or the interrupted stack. A chain must ascend, and ends after 64 records.

### arch/riscv64/src/clock.rs
- Invariants: `rdtime` and `fence r, i` have no effect on memory. `stimecmp` is written only after `use_compare(true)`, which the kernel calls when every hart has Sstc; otherwise the write is an illegal instruction.

### arch/riscv64/src/context.rs
- Invariants: `abyss_context_switch` saves and loads `s0`-`s11`, `ra` and `sp` in `hal::Context`'s first 14 words, under `hal::switch`'s contract (interrupts masked, both contexts valid). `tp` belongs to the CPU and is not switched. `init` gives a new thread a 16-byte aligned stack, and `abyss_thread_start` never returns.

### arch/riscv64/src/cpu.rs
- Invariants: in the kernel `tp` points at this CPU's `CpuLocal` for good (`init_boot_cpu`, `init_cpu`), and the compiler never uses it. A field is read in one instruction, so a preemption cannot split finding the block from reading it; it is changed only with interrupts masked. The thread pointer is null or a live thread that starts with a `ThreadLocal`. `STACK_OFFSET` and `SCRATCH_OFFSET` are shared with the trap entry. `pmu_read` needs `mcounteren` set by the firmware.

### arch/riscv64/src/crypto.rs
- Invariants: the symbols are for the linker only; `available` is false, and a call is a breakpoint trap.

### arch/riscv64/src/entry.rs
- Invariants: `_start` runs once, in S-mode with interrupts off, under tables that map RAM 1:1 and the kernel's half. `abyss_ap_start` runs with translation off, after a `fence.i`, and reads `ApBoot` at fixed offsets; the fetch after `satp` faults into `stvec`, which holds the 4-byte aligned virtual address of label 6. The two address words are relocated by the loader. Nothing may trap before `trap::init_cpu`.

### arch/riscv64/src/fixup.rs
- Invariants: the linker script brackets `abyss_extable`, an array of address pairs relocated by the loader and never written after. The probe's load has an entry, and its faults are never given to the VM. `probe_exec`'s callee either returns or faults at its own address with `ra` naming the call. Callers of `probe_read` keep it off registers whose read has an effect.

### arch/riscv64/src/fpu.rs
- Invariants: the kernel is soft-float, so the registers are the running thread's whenever `sstatus.FS` is on, and the trap exit takes `FS` from the CPU. A save area is `area_size` bytes, 8-byte aligned, and its last word says whether the thread has started the unit; `restore` loads registers only then. `init_area`'s state is "not started", so code that may use the unit in the kernel (the firmware) calls `start` after `Simd::load_initial`.

### arch/riscv64/src/imsic.rs
- Invariants: `siselect`, `sireg` and `stopei` reach only this CPU's interrupt file; interrupts are masked between selecting and accessing a register. `init_cpu` runs after the trap vector is installed, and clears the enable bits up to the identity it is given, which must be the file's highest. `claim` orders the claim before every later access.

### arch/riscv64/src/lib.rs
- Invariants: the `abyss_*` hooks are defined once by `kernel_hooks!` with the declared signatures, and the `hal` hooks are checked against its `*Fn` types; each passes its caller's contract on. `Racy` has one use, `cpu::CPU0`, touched only by the CPU whose `tp` points at it.

### arch/riscv64/src/mmu.rs
- Invariants: every table loaded maps the kernel's half as the current one does. There are no address space tags: `activate` drops all translations that are not global. A flush reaches this CPU only; other CPUs are called, or reached through the firmware for the kernel's new mappings and for code. The entry format never needs break-before-make. `with_tables` runs with interrupts masked and puts `tp` back. Cache operations run only where every hart has Zicbom, on mapped memory.

### arch/riscv64/src/sbi.rs
- Invariants: the firmware follows SBI 2.0 and changes only `a0` and `a1`. Questions, fences and the timer change no memory of the kernel's; a failed remote fence is a panic. `hart_start` makes earlier writes visible; its caller vouches for the entry point and its argument.

### arch/riscv64/src/smp.rs
- Invariants: `ApBoot`'s fields are at the offsets the entry assembly reads. `ApStart` and the CPU block are alive and this CPU's alone, for good. `ap_start` runs once, with interrupts masked, and sets the block before the trap vector.

### arch/riscv64/src/trap.rs
- Invariants: `sscratch` is 0 in the kernel and the CPU's block in user mode, and nothing between an exit's write of it and `sret` can fault. `TrapFrame`'s layout is the assembly's (288 bytes). The entry clears `SUM`, and the exit takes it from the frame and `FS` from the CPU. The exit's `sc.d` drops any reservation. `sstatus` in a user frame comes only from the CPU or `UserFrame::user`. An overflowing kernel stack is written below its guard page before the fatal report.

### arch/riscv64/src/user.rs
- Invariants: the caller has checked that the range is in the user half: with `SUM` set these accesses would reach kernel memory too. Every user access has an entry in the fix-up table, and both fix-ups clear `SUM`, whose mask is in `t6`. The copy reads whole aligned words that hold a byte of the range, so it stays in the range's pages. `enter_user`'s frame is at the top of the thread's kernel stack, with interrupts masked. The code slices are bracketed by symbols in read-only data.

### arch/hal/src/fpstate.rs
- A contract only (traits); no code of its own.

### arch/hal/src/lib.rs
- `extern "Rust"`/`extern "C"` hooks: the one linked arch crate defines each symbol with the declared signature (the arch crates check theirs against the `*Fn` types).
- `switch`, `set_cpu_local`, `set_current_thread`, `fpu::*`, `crypto::*`, `user::*`: the caller's contract passes straight through to the arch routine.
- `critical::exit`: `HANDLER` only ever holds a `fn()` (`set_preempt_handler`).
- arm64 LSE atomics: `LSE` is true only when every CPU has FEAT_LSE. `atomic::cpu_has_lse` is safe and must be called truthfully: a wrong call traps as an undefined instruction in every contended lock.
- `irq::enable` and `wait_for_interrupt` are safe but open the interrupt window. Every "interrupts masked while the reference lives" argument (per-CPU data, `set_kernel_stack`, `switch`) relies on no safe code calling them inside such a region.
- `user::load_debug`/`clear_debug` forward to the arch hooks under the hal's contract (interrupts masked, a state the kernel validated); only the scheduler's switch-in and `set_current_debug` call them.
- `mem::freeze` is an empty assembly block declared able to write memory through its pointer: the bytes count as initialized. It holds only for ordinary kernel memory that no other agent changes.
- `mem::copy_shared`/`fill_shared` are assembly, for memory that a program may write concurrently. The one live reference allowed to the destination is the one the pointer was made from; the ranges do not overlap, or the destination is the lower.
- `Context::frame_pointer_racy` projects with `&raw const` (no reference) and reads once, volatile.
- On riscv64 `dma::write_barrier` and `read_barrier` name device accesses besides memory, as arm64's cover them.

### arch/hal/src/mmu.rs
- Declarations only. Each `unsafe fn`'s contract is what the kernel upholds and both implementations rely on.
- Contracts an implementation must keep: without address space tags, `activate` drops every user translation itself; `deactivate` and `with_tables` require the space's translations gone (its tables may be freed next); a TLB that caches invalid entries is not supported (`CACHES_INVALID` is refused at build time); `activate` is a full barrier where flushes are not broadcast; the flushes of one CPU need the caller to stay on it.

### arch/hal/src/uaccess.rs
- The traits hold the contract the arch crates' functions had; no code. "In the user half" is of the address
  without the marks the CPU can be told to ignore.
- "In the user half" is judged of the address without the tag bits the CPU can be told to ignore.

### arch/setjmp/src/lib.rs
- `global_asm` only: the registers the C ABI saves, in 64 bytes (x86_64), 104 (aarch64) and 112 (riscv64) of the C's `jmp_buf`.
- The frame that called `setjmp` is still live on the same thread at `longjmp`, and no Rust frame with a destructor or a held guard is between.

### arch/x86_64/mem/src/lib.rs
- `memcpy`/`memmove`/`memset`/`memcmp`/`bcmp`: the C contracts (`n` readable/writable bytes);
  every load and store, the overlapping head and tail words included, lies inside `[p, p+n)`.
- `forward`/`backward`: each word is read before anything that could overlap it is written;
  `rep movsb`/`rep stosb` rely on DF clear (the ABI; trap and syscall entry do `cld`).

### arch/x86_64/src/apic.rs
- x2APIC MSRs exist once `init_cpu` enabled the mode on this CPU. In xAPIC mode `XAPIC_BASE` is the uncached window `init` was given, mapped for good; `init` asserts a nonzero window when the CPU has no x2APIC, so `None` is valid only with x2APIC. Nothing here runs before `init`.
- `send_init` and `send_startup` are `unsafe fn` with the start-up contract.
- `IoApic`: the window from `IoApic::new` is exclusively the object's. The index/data pair is not atomic, so callers serialize (the kernel uses a `SpinLock`).
- `icr_gap`: `HOOK` only holds a `fn()`.

### arch/x86_64/src/backtrace.rs
- As arch/aarch64/src/backtrace.rs: every record read is 8-aligned and wholly inside the caller's `low..high`, read through `fixup::probe_read`, whose load has a fixup entry that the trap handler honours for a page fault and for a general protection fault (a non-canonical frame pointer); `walk` covers the upper half only; the chain must rise.

### arch/x86_64/src/clock.rs
- `rdtsc` and `rdtscp` read and change only their registers; `rdtscp` runs only where CPUID has it.
- The asm is assumed to access memory (no `readonly`), so the compiler keeps it after earlier loads, as the CPU does.

### arch/x86_64/src/context.rs
- `abyss_context_switch`: `hal::switch`'s contract (interrupts masked, `to` saved by it or
  built by `init`, its stack mapped and unused elsewhere); only callee-saved registers, `rsp`
  and the resume address are kept (RFLAGS is not).
- `abyss_thread_start`: `init` puts a 16-byte-aligned stack top in word 6, so the entry
  function is called with the ABI's alignment.

### arch/x86_64/src/cpu.rs
- `rdmsr`/`wrmsr`/`set_cr0`/`set_cr4`/port I/O are `unsafe fn` passing the caller's contract to one instruction. Register reads (`cr0`..`cr4`, `rdtsc`, `rbp`, flags) have no effects.
- `PortBlock` has a length, and every access checks the register number against it (`checked_add` on the port). `PortBlock::new`'s caller vouches that reading and writing every port of the block is acceptable to the device.
- `wait_for_interrupt` uses MONITOR/MWAIT only after `mwait_usable`; the monitored line is a static. It and `enable_interrupts` are safe, and their callers must be ready for interrupts.
- `flush_cache_range` (`unsafe`): the range is mapped and readable. `CLFLUSHOPT` only where CPUID leaf 7 reports it, with a fence before and after; `prefetchw`/`clflush`/fences change no data.
- `crc32c_sse42` is safe but only for a CPU with `has_sse42` (otherwise an undefined-instruction crash).
- `hardware_random` uses CPUID leaf 7 (RDSEED); a CPU whose maximum basic leaf is below 7 would answer with another leaf's data.

### arch/x86_64/src/crypto.rs
- The routines follow the System V convention with pointer and integer arguments only and
  clobber only caller-saved registers (rax, r9, r10, xmm0-15); bounds are the `hal::crypto`
  contracts (`16 * (rounds + 1)` key bytes, `16 * blocks` data bytes, 16-byte iv/ctr/y/h);
  the caller holds a kernel FP/SIMD section and checked `available`.

### arch/x86_64/src/entry.rs
- `_start`: the loader's contract (`rdi` BootInfo, `rsi` tables that map the kernel at its
  linked address and identity-map RAM); runs once on the boot CPU with interrupts off.
- `start`: GDT/TSS/GS, then the IDT, before anything uses them.
- `rsp % 16 == 8` at the entry of `start`, as the System V ABI requires at function entry. A `push` before the `call` misaligns every 16-byte local on the boot stack (undefined behaviour). The same holds for `ap_start` in `smp.rs`.

### arch/x86_64/src/fixup.rs
- `abyss_extable`: the linker puts every `(fault, fixup)` pair between `__start_abyss_extable` and `__stop_abyss_extable`; `lookup` reads only that range.
- `probe_read`, `rdmsr_safe`, `wrmsr_safe`: the one instruction that may fault has a table entry; a fixup leaves the stack as it was (leaf routines).
- `probe_read` is an `unsafe fn` (it loads from a device register, or from user memory on a CPU without SMAP). So is `backtrace::walk`, which reads no user address; `walk_within` keeps a walk of another thread's stack inside it.
- `abyss_probe_exec` aligns the stack at its `call` (`sub rsp, 8`); both exits undo it.
- Alignment checks: every instruction that accesses user memory, locked ones too, has an entry. Each fixup closes user access, leaves the stack as at the fault, and reports failure in the routine's return registers.

### arch/x86_64/src/fpu.rs
- `init_area`/`save`/`restore`: `area` is `area_size()` bytes, 64-byte aligned; CR0.TS is clear; a restored image is one `save`/`init_area` made, or one the kernel checked as XRSTOR does (`signal::fpu_image`).
- `XCR0`/`AREA_SIZE` are written by the boot CPU before any other CPU or thread reads them.
- `init_cpu`'s CR0 `NE` and `AM` add traps from user mode only: alignment is never checked in supervisor mode, the kernel does no x87 arithmetic, and save/restore raise no pending exception. Firmware calls load the initial FP state first.
- `load_call_store` (self-test only) writes xmm/ymm0-15 without declaring them clobbered and expects them to survive between blocks: true only because the kernel is soft-float.
- `fork_area` writes one word inside an area nobody else has.

### arch/x86_64/src/gdt.rs
- `load`: the block is `'static` and this CPU's alone; from then on the `GS` base is its `CpuLocal`, and every `gs:[off]` access matches the `offset_of!` assertions. `cpu_id` and the other `gs:` readers are safe but valid only after `load` on this CPU; nothing enforces that order (`start` loads the GDT first).
- Per-CPU counters change in one instruction; `set_kernel_stack` runs with interrupts masked.
- Kernel code always runs with the kernel's GS base (see `trap.rs`). Each interrupt stack holds the per-CPU pointer above it for the paranoid entry.
- Four interrupt stacks (16 KiB each, including `IST_DEBUG`) sit inside `CpuBlock` with no guard pages: an overflow runs into the next stack down, then the TSS, GDT and `CpuLocal`. The debug exception needs its own stack because `mov ss` before `syscall` delivers it in kernel mode on the user's stack pointer.
- `nmi_enter` moves the interrupt stack pointer while the handler runs; a nested NMI is dropped.
- Under page table isolation (`isolate.rs`) `rsp0` is the block's entry stack and stays so. `kernel_tables` maps the whole kernel whenever the isolated vectors are in use, as an NMI loads it at any moment: on a CPU started late from `load` on, on the boot CPU from `isolate::init_cpu` on; `set_tables` may be interrupted by one between its stores.

### arch/x86_64/src/isolate.rs
- `ON` and `PCID` are set once, by `enable`, before other CPUs and user mode run. `CR4.PCIDE` is set only while `CR3` has identifier 0 and after `CR4.PGE` is cleared; nothing sets `CR4.PGE` again.
- `enter_space`'s root is the first of a pair (`USER_ROOT` apart), noted before it is loaded and with no preemption between.
- Each flush of a user address marks identifier 1 to be dropped at the next return to user mode; kernel addresses need none, as what user mode's tables map of the kernel never changes.

### arch/x86_64/src/lib.rs
- `kernel_hooks!` and the `extern "Rust"` block: the kernel binary defines each hook once with the declared signature; `hal_hooks` definitions are checked against `hal::*Fn`.
- `Racy<T>` is `Sync` for any `T`: each use (`CPU0`, `IDT`) is written on the boot CPU before interrupts or other CPUs and read-only after. It is `pub(crate)`, so the unbounded impl cannot leak.
- `abyss_hal_load_debug` makes a `&[u64; 6]` over the first six of the `DEBUG_WORDS` (65) words it was given from a `[u64; 65]`.

### arch/x86_64/src/mmu.rs
- `install_kernel_tables`, `with_tables`: the caller's root maps the running code, stack and
  data at the same addresses; TLB flushes (`invlpg`, CR4.PGE toggle) change no mapping.
- `activate`'s root is a user space's, and under isolation the first of its two; `isolate` notes it before it is loaded.

### arch/x86_64/src/smp.rs
- The trampoline blob and its patch offsets are bounded by symbols in one read-only section.
- `ap_start`: the kernel leaked `ApStart` and its `CpuBlock` for this CPU alone; it runs once
  with interrupts masked.
- The stack top is aligned so that `rsp % 16 == 8` at `ap_start`'s entry (see `entry.rs`).

### arch/x86_64/src/trap.rs
- Entry stubs and `TrapFrame` share one layout; `dispatch`/`syscall_dispatch` get `rsp` as the frame with the stack 16-byte aligned (22 words pushed).
- Traps swap GS by the saved CS's privilege. NMI, double fault, machine check and kernel-mode debug traps (interrupt stacks) compare `IA32_GS_BASE` with the per-CPU pointer stored above their stack, write it when they differ and restore it on exit. A user's GS base says nothing: with `FSGSBASE` user mode sets any value.
- A fault at `abyss_iretq` with a user frame under it swaps GS and becomes the user's fault: `iretq` with a non-canonical `rip` faults at CPL 0 (user code can produce such a `rip`).
- Vector 1 enters through `abyss_trap_debug` on its interrupt stack. From user mode it swaps GS and moves the hardware frame to the thread's kernel stack with interrupts masked. A kernel-mode hit on a user address is ignored only if `DR7` has a breakpoint enabled (`debug_armed`).
- `syscall` entry masks interrupts by SFMASK across `swapgs` and the stack switch; `sysretq` only for an untouched frame with user CS/SS and `rip < USER_END`.
- Trap entry runs `cld`, then `clac` where the CPU has SMAP, so a handler (and a switch from it) does not run with SMAP off.
- A fault in kernel mode resumes only at the fixup of its exact instruction; any other alignment check is fatal. Handlers run with AC clear; the interrupted value returns with the frame.
- `IDT` is written on the boot CPU before interrupts and other CPUs; `NM_HANDLER` only holds a `fn() -> bool`.
- The isolated stubs touch only `.text.trap` and this CPU's block until `CR3` holds `kernel_tables`, and after it holds user mode's. A trap from user mode, or from either `iretq` that could not return there (`abyss_isolated_iretq`, and `abyss_iretq` for an NMI's return), copies its frame to the thread's kernel stack. The interrupt stacks' entry keeps the `CR3` it found in `r12` and puts it back. Both sets of stubs lie in one 64 KiB, so a half-written gate still names one of the two.
- A second NMI within the few instructions after an NMI's `iretq` to user mode faulted (`rip` at the end of user memory) overwrites that frame on the NMI stack, and the fault is then fatal, with isolation or without.

### arch/x86_64/src/user.rs
- `abyss_user_copy*`, `abyss_user_*32/64*`: every instruction touching memory has an `abyss_extable` entry whose fixup closes the SMAP window and returns "faulted"; they are leaf routines using only caller-saved registers. The caller checks the user range lies below `USER_END` and vouches for the kernel side. They sit in `.abyss_usercopy` on pages of their own (for speed, not safety).
- `init_cpu`: SMEP, SMAP and FSGSBASE only where CPUID has them; STAR, LSTAR and SFMASK match the GDT and `abyss_syscall_entry` (or its isolated twin). It is safe to call but has a rule: once on each CPU as it starts, interrupts masked, on the kernel's tables.
- `tls2`/`set_tls2`: interrupts masked across `swapgs`...`swapgs`; an NMI between relies on the paranoid entry. `set_tls2`'s value is canonical and a user address.
- `enter_user`: `frame.cs`/`ss` are the user selectors and `frame.vector` is not 2, 8 or 18 (those exits do not decide `swapgs` by the selector, so user mode could be entered on the kernel's GS).
- `sigcode`/`test_program` slices are bounded by symbols in read-only data.
- `load_debug` writes `DR7` zero, then `DR0`-`DR3` and `DR6`, then `DR7`, so nothing is armed while an address changes. It relies on `set_dbregs` having rejected upper halves of `DR6`/`DR7` (a `#GP`), general detect, I/O breakpoints and enabled addresses in the kernel half, and on `DR6` being masked to the four hit bits. `take_dr6` reads and zeroes `DR6` in the `#DB` handler. All with interrupts masked; no memory is touched.

## 4. Scheduler and locks (`sys/sched`)

### sys/sched/src/context.rs
- `Sleepable::assume` and `IrqCx::assume` are unsafe constructors whose callers vouch
  for the context; the tokens are neither `Send` nor `Sync`.

### sys/sched/src/fpu.rs
- A thread's save area is `hal::fpu::area_size()` bytes at `hal::fpu::ALIGN`, written
  by the CPU switching it out and read by the one switching it in (ordered by `on_cpu`). State
  changes happen on the thread's own CPU with interrupts masked (kernel SIMD sections: preemption
  off). `LIVE` means CR0.TS is clear and the registers are the thread's.
- `FpuArea::new` fails while there is no initial image, so every area can be filled from it.
- `materialize` (and `Thread::fpu_area`) are `unsafe fn`: the target thread is off CPU and stays off.
- `simd_load_initial` is called through a `Simd` (TS clear, preemption off, former register contents saved or nobody's); the initial area never changes once published.

### sys/sched/src/lib.rs
- Per-CPU blocks are leaked and never freed. Their `Cell`s are touched only by the owning CPU with interrupts masked. `PerCpu` is `Sync` because what other CPUs use (`runq`, `need_resched`, `current_prio`, `capacity`, `smt`, `halted`) is locked or atomic; `fpu_ts` is touched with preemption off, by no interrupt handler.
- `PerCpu::current` owns one strong reference to the running thread. A thread's `context`, `tls`, `space` are written by itself or by the CPU switching it out, and read by the CPU switching it in after `on_cpu` clears. The outgoing thread stays alive across `hal::switch` through a queue or `outgoing`. Once `finish_switch` clears `on_cpu`, the thread belongs to whichever CPU runs it next.
- `current()` returns a `Current`, neither `Send` nor `Sync` (but `Copy`): a leaked one still lends a `&'static Thread` (see §2). `cargo xtask check` flags the direct forms that keep it.
- `slice_deadline`, `tick`, `init_cpu` and `run_idle` are `unsafe fn`: interrupts masked.
- `set_owner`, `with_owner` and `with_address_space` are `unsafe fn`. `set_owner` masks interrupts around the replace (the statistics clock reads the owner from an interrupt). The owner is always the kernel's one type. No borrow from `with_owner` and no reference made from `owner_at` may be live when the returned old value is dropped.
- `set_address_space` is `unsafe`: every space passed is the one type (`kernel`'s `AddressSpace`), and no borrow from `with_address_space` or `address_space_at` is live when the old one returned is dropped.
- `load_space` drops the previously loaded space only after the outgoing thread's `on_cpu` is cleared: the drop may wake the `kmem` thread, which waits for `on_cpu`.
- `debug`: read at switch-in with the thread claimed (another writer needs it off CPU, under the lock the switch-in takes); loaded, or the CPU cleared if the last thread's was loaded. `set_current_debug` returns the old state so it is freed with interrupts enabled. A kernel thread keeps what the CPU has.
- `wait_out` assumes a thread that may sleep, as the yield it replaces did.

### sys/sched/src/list.rs
- A thread is on at most one list; its `Link` is touched only under that list's
  owner lock; the list owns one strong reference per thread (`Arc::into_raw`/`from_raw` paired in
  `push_back`/`unlink`).
- `push_back` on a thread already on a list panics with its state (`try_lock`, so no deadlock).

### sys/sched/src/lock/contention.rs
- Slot pointers are only stored from `&'static LockClass`. A module's classes are not static for the kernel's life: `forget` clears their slots before the module is unmapped, and `take` reads a class only under `NAMES`, which `forget` holds.

### sys/sched/src/lock/mod.rs
- `set_reporter` is `unsafe`: the reporter runs while the lock-order checker holds the current thread's list of held locks, so it takes and releases no tracked lock. The kernel's (`threads::init`) prints and symbolizes under `sync` spin locks only.

### sys/sched/src/lock/mutex.rs
- The guard proves the owner word names the running thread, which gives exclusive
  access to the value. With the contested bit set under the waiter lock, the owner cannot release
  (its unlock needs that lock), so it is alive. Mutexes on a thread's contested list are held by
  it, so alive.
- A thread may be freed once it unlocks and exits, so an owner read from a lock word is dereferenced only inside a section of the `OWNERS` epoch, with interrupts masked (`OwnersSection`); `Thread`'s drop waits for every section. `propagate` runs in one and reads the next owner while it holds the blocked thread's lock. The spinning look at whether the owner runs dereferences nothing: it asks `sched::running` by the address.

### sys/sched/src/lock/rw.rs
- A read guard exists only while the word counts its hold with no writer bit; a
  write guard only while the writer bit is set by its thread; `Sync` needs `T: Send + Sync`,
  `Send` needs `T: Send`; guards are neither.
- A reader that finds the count's top bit set gives its count back and panics, so the 16-bit count never carries into the owner field.
- `writer_running` loads the word again and asks `sched::running` by the owner's address; it dereferences nothing.
- The word drops the address's low four bits: `Thread` is 16-aligned, which a constant assertion in the file checks.
- `is_write_mine` reads the owner word only.

### sys/sched/src/lock/witness.rs
- `Thread::held` is touched only by the thread itself, always with interrupts masked (`with_held`), since an interrupt handler may take a `try_lock`. Lock classes are statics. Debug builds only (`ENABLED`).
- `with_held`'s closures must not come back into the checker: `violation` calls the installed reporter, which must take no tracked lock.

### sys/sched/src/runq.rs
- The pointer comes from iterating the same queue a moment before, under the same
  `&mut self`; the queue's reference keeps the thread alive.

### sys/sched/src/thread.rs
- `context`, `tls`, `space`, `owner`: see `lib.rs`. `held` is the thread's own. `wchan` is dereferenced only under `abort`, which a sleeper takes before it leaves an interruptible sleep. The FP/SIMD area is allocated and freed with one layout.
- `Thread`'s drop waits (spinning) in `OWNERS.synchronize`. A waker can hold the last reference and drop it in an interrupt handler; this is safe only because every `OWNERS` section masks interrupts. A last reference must not go while holding an `inner` or run-queue lock.
- `OWNERS` is a `sched::lock::Epoch`, whose `enter` masks interrupts from the depth change to the publication.
- `with_saved_stack` holds the stack's lock across the closure (`reap` takes the stack under it before freeing), reads the frame pointer once, volatile, and the walk is bounded to the stack. Boot and idle threads have no stack and give `None`.
- `while_asleep` holds the thread's scheduler lock while it is off CPU (sleeping or queued); a switch-in takes that lock before loading anything of the thread. The closure does not sleep. A stopped thread is not thereby off CPU (wake-ups run it), so register accesses go through this.
- `fpu_area` is `unsafe`: the thread is off CPU and stays off.
- `wmesg` may point into a module. It is set and cleared under `inner`'s lock, and while it is set the sleeper is inside the module's call, so the module cannot go. `report` copies it under that lock; no reference leaves it.
- `debug` is written by the thread itself with interrupts masked, or by another only while this one is off CPU and held there (`debug_state`, `set_debug_state`).

## 5. Subsystems (`sys/`)

### sys/acpi/src/opregion.rs
- Host test: `Sleepable::assume` on a test thread that may block.

### sys/bufcache/src/tests.rs
- Host test: `Sleepable::assume` on a test thread.

### sys/bus/src/driver.rs
- MMIO: `Platform` is an `unsafe trait`; `map_device` mapped at least `B::SIZE` (or `len`) bytes, unmapped only by the grant's drop. Only `map_range` makes a `Mapped`, and each becomes one grant. A range the driver names itself (`mmio_bytes_at`) is refused if `Platform::is_ram` says it touches RAM.
- Interrupt shims: the boxed `IrqShim`, the driver instance and the binding's serializer and `Calls` live until detach has removed the handler synchronously (a failed start is detached too).
- Binding: the instance is a leaked `Box` freed once at detach. `Send`/`Sync` rest on `Driver: Send + Sync` and one thread running start or detach; suspend, resume and lost take `&self` with the binding out of its node, so none runs beside them.
- An attach that succeeds vouches for the DMA memory it dropped. The instance is dropped only once its device has stopped, and otherwise kept with its grants and its module pinned. An attach that fails and leaves a device running calls `AttachCx::still_running`.

### sys/bus/src/gate.rs
- `new_zeroed().assume_init()`: `Gate` is `PerCpuCounter` (an array of `AtomicI64`) and an `AtomicBool`, for which all-zero is the open gate (see `sys/sync/src/percpu.rs`).
  Test: `Sleepable::assume` on a host thread.

### sys/bus/src/gpio.rs
- `Sleepable::assume` in `GpioPins::on_drop` (only `drop` calls it) and in a host test. That the drop is in thread context is the driver model's rule (instances and grants are dropped only by attach failure or detach), not something the types enforce.

### sys/bus/src/i2c.rs
- Host test: `Sleepable::assume`.

### sys/bus/src/manager.rs
- `DmaOwner::stopped` is called when the bus's `Quiesce` hook returned `Ok`, or, without a hook, when the driver did not say `still_running`.
- Trusted though safe to write: `Quiesce::quiesce`, whose `Ok` frees memory (`pci::PciChild`: bus mastering off, read back; `virtio::VirtioDevice`: a reset that reads back as done; `pci::slot` decides from the port above for a function that does not answer); and `StopCx::has_stopped` in drivers holding lent buffers, after which `Mapped::unmap` returns them. A `Mapped` dropped or given up (`keep`) never returns its buffer.
- Drivers turn bus mastering on only after resetting a device, which could still hold addresses of memory freed since.

### sys/bus/src/platform.rs
- `Platform` is an `unsafe trait`: `map_device`/`map_device_wc` return only a live mapping of the `len` bytes at `pa` asked for, mapped until `unmap_device`, and `is_ram` is true of all RAM the kernel uses. The manager and the register grants read and write there unchecked. The file has no `unsafe` block.

### sys/bus/src/powered.rs
- `regs` is read by whoever has a hold, or by the one thread that has `change` locked while the phase is rising or falling; it is written only by `close`, once the phase is `Closed` and the last hold is gone. The orderings are `holds.rs`'s, checked in `tools/modelcheck/tests/holds.rs`.
  `Sync`: the other fields may be shared as they are.
  Tests: `Sleepable::assume` on a host thread.
- `close` waits for the last hold without `change` locked (a holder may ask for another hold meanwhile).
- Supplies are dropped last to first, and one driver's several newest first.
- Only `AttachCx::powered` makes one, and the binding (or failed attach) closes it, so the last reference is never dropped in an interrupt handler. A second `sleep_when_idle` is refused.

### sys/bus/src/provider.rs
- `Sleepable::assume` in the `on_drop` of `ClockHandle`, `ResetHandle`, `PowerVote` and in a host test. Thread context at drop is the same convention as in `gpio.rs`.

### sys/bus/src/sysctl.rs
- `Sleepable::assume` in sysctl handlers: the kernel calls node handlers from the syscall path with no spin lock held (the tree in sys/sysctl has no lock of its own; the claim is about its caller in kernel/).

### sys/cpufreq/src/lib.rs
- `Sleepable::assume` in a sysctl writer, as sys/bus/src/sysctl.rs.

### sys/crypto/src/lib.rs
- The `hal::crypto` routines run only inside `sched::simd()` sections (`Gcm::with`, `Cbc::with`, `with_engine`), on engines built only when `accelerated()`; key pointers come from `Aes::round_keys` (`16 * (rounds + 1)` bytes) or the 240-byte decryption schedule; block counts are `len / 16`.
  The engine reference cannot leave `with` (the closure is generic over its lifetime).

### sys/drm/src/tests.rs
- Host tests: `Sleepable::assume`; `HeapPages` lends no address and has no page tables (`unmap` is a no-op).

### sys/epoch/src/tests.rs
- Test: objects published through an `AtomicPtr` are freed only by a deferred call after a grace period; the last one after the readers are joined.

### sys/event/src/kqueue.rs
- `NoteCell`: the note is reached only through `Knote::note_mut`, which takes `&mut Held` of the knote's own kqueue (asserted by pointer), so one `&mut Note` exists per held lock; `Note` is plain data, so `Sync` is justified.

### sys/gpio/src/acpi_space/tests.rs
- Host test: `Sleepable::assume`.

### sys/gpio/src/tests.rs
- Host test: `Sleepable::assume`.

### sys/iicbus/src/acpi_space/tests.rs
- Host test: `Sleepable::assume`.

### sys/iicbus/src/iic/tests.rs
- Host test: `Sleepable::assume`.

### sys/iicbus/src/lib.rs
- None: the word appears only in a comment and the `forbid(unsafe_code)` attributes.

### sys/inet/src/pcbhash.rs
- Bucket lists: nodes are linked and unlinked under the table's lock; a reader walks them inside a network-epoch section, and an unlinked node (which keeps its `next`) is freed only through `net::view::defer_drop`, after a grace period.

### sys/inet/src/state.rs
- `new_state` writes every field of a fresh `Arc<State>` allocation in place before `assume_init`; a `const` pattern naming every field keeps the list complete.

### sys/iommu/src/domain.rs
- Page-table frames come from `DmaMemory::alloc` (exclusive, mapped at `virt`), are reached only under the domain's table lock or in `Drop`, and are freed only in `Drop`, when the unit no longer walks them (its driver cleared the stream entry first).
- Range arithmetic is bounded before use (`map` rejects ranges past `reach`; `identity_map` and `reserve` clip to 48 bits).
- `remove`: an entry that could not be cleared counts as unconfirmed, never as gone.

### sys/iommu/src/lib.rs
- None: the word appears only in the crate documentation.

### sys/irq/src/lib.rs
- Lines live from `install` until the last handler's `remove`; the list of lines is
  only followed under `LINES`. Dispatch marks the line in its CPU's `RUNNING` slot, fences and
  re-checks the slot; `remove` unlinks, fences, then waits for every mark naming the line, so one
  side always sees the other (this also holds for removing one handler of a shared line,
  where the slot stays set and dispatch re-reads the chain after its fence). An interrupt thread
  is joined before its entry and line are freed.
- `bind` follows a line after dropping `LINES`: it set the line's `moving` under it, and `remove`
  starts only once that is clear. During a move two slots may have the line; `move_to` clears one of
  them before `moving`, whatever the domain answers, so `place` names the only one `remove` must clear.
- Several handlers of a line may be removed at once. `removers` counts them; the last, which frees the
  line, waits until it is alone, and the others do not touch the line after they are counted out.

### sys/mbuf/src/chain.rs
- A chain owns its nodes (`head`..`tail` through `next`); every node pointer followed is one of them. `hint` is null or a node of this chain (`pop_front` clears it when it pops that node; `split_off`, `take` and `replace` start with null).
- `Send`/`Sync` as `Mbuf`; `&Chain` only reads and bumps atomic counts.
- `Mbuf::from_raw` also accepts a linked node that is wrapped so as not to be dropped.
- `first` and `Segments` follow only live nodes of the borrowed chain; `first` is empty for a head of pages, and `pullup` moves bytes into an mbuf of its own before lending a slice.

### sys/mbuf/src/mbuf.rs
- An `Mbuf` owns its node (an `MSIZE` buffer from the mbuf zone, 16-aligned); `data .. data + len` lies in its inline area, its cluster or its `Pages`.
- `M_EXT` set means the union's `ext` is live; a cluster's count is in the `mref` node, allocated until the last reference goes. Writable means not read-only and count 1, so `&mut` slices alias nothing.
- A `Pages` mbuf's data lies within the `PageBytes` that `Pages::bytes` gave `with_pages`, which stays mapped, readable and writable while the `Arc<dyn Pages>` in each referring node lives. Such a node is always `M_EXT | M_EXTPG | M_RDONLY`: never writable, no non-empty slice is made over it, and `Node::seg` gives only `PageBytes`. Its `mref` is not counted on, may dangle, and is never dereferenced.
- Every other mbuf's data is inline or cluster storage that nothing writes while borrowed.
- `fill` and `prepend` pass exactly the bytes they hand out to `hal::mem::freeze` before any slice covers them. A byte the caller does not write is old heap contents on the wire: a caller's defect, not undefined behaviour.

### sys/mbuf/src/tests.rs
- Buffers are returned to their zone once. The test `Pages` lends a leaked boxed slice by the pointer made from its one exclusive reference, which also makes its `Send`/`Sync` sound.

### sys/mbuf/src/zone.rs
- Layouts: each zone's size is a nonzero multiple of 16 (the five statics; `alloc`/`free` are `pub(crate)`); a buffer is freed to the zone it came from.
  Per-CPU credit is plain atomics changed in a critical section, so nothing there is memory-unsafe.

### sys/mmc/src/tests.rs
- Host tests run on OS threads that may block (`Sleepable::assume`).

### sys/module/src/lib.rs
- `abyss_module_entry` and the allocator-marker stand-in are `no_mangle`, one of each in a module's image.
- The `extern` block matches the kernel's definitions, and both sides are one build.
- `Forward` is the kernel's heap, so a block may be allocated on one side and freed on the other. `realloc` and `alloc_zeroed` are the trait's defaults.
- Nothing unwinds across the boundary. A declaration's `'static` data holds only while the module is mapped.

### sys/module/src/pnp.rs
- `Metadata`, `PnpInfo` and `Pointers` hold raw pointers, which the kernel never follows: they are read from the module's file by `kldxref` and xtask. Sharing them shares the pointer values; following one needs `unsafe` of its own.
- `Pointers` has a public field, so safe code can put any pointer in one; its `Sync` promises nothing about what is pointed at.
- `set_modmetadata_set` holds only the array of record pointers `pnp_records!` puts there, once in a module's image, in FreeBSD's layout.

### sys/net/src/link_tests.rs
- Test: `read_unaligned` of an `RtMsghdr` from a reply that holds a whole header.

### sys/net/src/rtsock.rs
- `read_unaligned` of an `RtMsghdr` (integers, no padding) after `msg.len() >= HDR` is checked.

### sys/net/src/tests.rs
- Test: as link_tests.rs.

### sys/net/src/view.rs
- `Published<T>`'s pointer is never null; a `T` is freed only by a call deferred past a grace period after it was unpublished, once, and `get` borrows it for the lifetime of a section, which only `enter` makes, so it is one of the network epoch's.
  `T: Send + Sync + 'static`: readers on every CPU share it (`AtomicPtr<T>` is `Sync` for any `T`, so the bound is what says so), and it is dropped on whichever CPU runs the call. It is a `View` or a hook's filters (`Arc<dyn Filter>` with `Filter: Send + Sync`).
- `get` takes a `Section`, a type of its own, so no other epoch's section serves.
- `Epoch::drain` waits for running deferred calls, not only for an empty queue, so a module's code or a filter's destructor is not unmapped under one.

### sys/pci/src/config.rs
- `Ecam::new`'s contract: `va` maps the segment's window for `first_bus..=last_bus`; `addr_of` checks segment, bus, slot, function, offset below 4096 and alignment to the access width before every volatile access.

### sys/pci/src/msi.rs
- `MsiPlatform` is an `unsafe trait`: `map` returns a mapping of `n * 16` bytes (`enable_msix` checks `offset + len <= bar.size` first). The table is written only at entries below `n`, and unmapped by `remove` once its last entry is gone.
- Table writes run in sections of the `TABLES` epoch (`sys/epoch`, preemptible), entered before the input is looked up; `remove` takes the inputs out under the lock and waits before it unmaps. So `remove` is called in thread context with preemption on and no spin lock held, else it can spin forever.
- `retarget` and `raise` run in such a section too, and write only the entry of their own input.
- `sleep` ends every such write to a function's table before it returns; `restore`, in a section and under the domain's lock, is the first to write again. The caller has the function decode its memory by then.

### sys/pci/src/tests.rs
- Tests: an `Ecam` over a 2 MiB heap buffer; reads of a leaked fake MSI-X table.

### sys/sync/src/lib.rs
- Each lock gives its guard exclusive access to `value` (ticket or flag held);
  `Sync`/`Send` for the locks need `T: Send`. `Once`: the value is written once under `SETTING`
  and read only after `SET` is seen with Acquire. The stored hook pointers are only ever function
  pointers of the transmuted type.
- The guards are not `Send` (a `PhantomData<*const ()>` field), since a guard restores per-CPU state, and `Sync` only for `T: Sync`.

### sys/sync/src/percpu.rs
- A row is atomics only, for which zeroed bytes are a valid value.

### sys/usb/src/lib.rs
- None: the word appears only in a comment and the `forbid(unsafe_code)` attributes.

### sys/usb/src/ugen/fs/tests.rs
- Host test: `Sleepable::assume`.

### sys/v4l2/src/tests.rs
- Host tests: `Sleepable::assume`; `HeapPages` lends no address and has no page tables (`unmap` is a no-op).

### sys/vfs/src/cache.rs
- Bucket lists are changed under the bucket's lock and read under it or inside a section of the cache's epoch; an unlinked node keeps its `next` and is freed only by `free_after_grace`, after `EPOCH.synchronize`.
  What `Reader::find` returns borrows the reader's section.
  `Retired: Send`: an unlinked node belongs to its retirer; `Entry` holds only `Weak<Vnode>` and bytes.

### sys/vfs/src/lockf.rs
- Host test: `Sleepable::assume`.

### sys/vfs/src/mount.rs
- `Opening` is dropped only where a `VnodeUse` may be: in thread context, with no spin or preemption-disabling lock held. Its close always sleeps, as it may wait for a file system's server.
- A covered directory names the mounted root by a pointer with no count. The root's memory stays, through the mount's table or `late_root`, until the name is withdrawn and the readers' section has ended. `going` keeps it during an unmount too, which may yet fail.

### sys/vfs/src/namei.rs
- Lockless walk: a vnode is peeked through a pointer whose allocation stays for the epoch section (a held `Arc`, a cache entry's `Weak`, or a mount's published root).
  `Here::Root`: the mount's table holds a strong reference to a published root until unmount has cleared `mounted_root` and waited out the readers (`cache::synchronize`).
- A mount's root vnode is never reclaimed by `Vnode::inactive`, even unlinked; it goes at unmount.

### sys/vfs/src/tests.rs
- Host test: `Sleepable::assume`.

### sys/vfs/src/vnode.rs
- `Peek::of` reads only `Copy` fields set at creation and atomics, through raw field pointers, of a vnode whose allocation stays (its value may be dropped; a drop leaves those bytes).
- `VnodeUse::release` is the drop's body, `unsafe` because it must run exactly once (by the drop, or by the kernel's module stand-in).
- `Sleepable::assume` in `VnodeUse::drop`: use references are dropped in thread context. That is a convention; one dropped under a spin lock or in an epoch section would forge the token.

### sys/virtio/src/lib.rs
- None: the word appears only in a comment and the `forbid(unsafe_code)` attributes.

### sys/virtio/src/tests.rs
- Test: a fake `DmaMemory`, a bump allocator over a leaked arena whose allocations are disjoint and never reused.

### sys/vm/src/dma.rs
- `reclaim` and `to_spare` hand out nothing: that a block is exclusive rests on `alloc` and `alloc_within` alone. `coherent` and `DmaPool::new` may reclaim, and so sleep where their caller may, with no lock of the pool's held; bounce pages never do.
- `DmaMemory` (unsafe trait): `alloc` gives exclusive, mapped, contiguous memory below `below`; `alloc_within` the same at or above `above` (its default refuses a floor it cannot honour). `virt`/`phys` translate within it, and `free` takes what either returned. Every allocation of a translated tag (`coherent`, bounce pages, pool chunks) asks for the domain's floor.
- `FixedWindow::map` maps one physically contiguous run wholly inside the window, checked without overflow; `new` is checked.
- `DmaCoherent`: `n` elements in `bytes` of zeroed memory (size computed with checked arithmetic), page-aligned base, accesses index- or offset-checked and volatile; freed, after the IOMMU unmap, at drop.
- `DmaBuf` (unsafe trait): each range is readable while the buffer lives and writable while mapped for the device to write; `Mapped` owns the buffer meanwhile.
- `copy_to_slice`/`copy_from_slice` are plain copies through `&self`: callers serialize CPU access to a range, as the device hand-over requires. In uncached memory they are volatile copies by aligned words (`load_words`, `store_words`), within the range just checked.
- Bounce pages hold `total()` bytes, copied range by range; for a device that does not snoop the buffer is copied in whatever the direction (it is readable by the `DmaBuf` contract). A buffer such a device writes is bounced when a range starts or ends inside a cache line (`DmaMemory::cache_line`). Pool buffers are disjoint pieces of chunks the pool frees at drop (`PoolBuf` borrows the pool).
- `heap_range` cuts a mapped heap block at page boundaries wherever it starts; a range never crosses a page of mapped heap memory.
- `copy_from_page` checks the range without overflow and copies a source that may change only with `hal::mem::copy_shared`.
- `give_back`: memory a domain translated is freed only on `Reach::Gone`, kept on `Unconfirmed`, left to the owner on `Remains`. Memory no device was told of is freed directly.

### sys/vm/src/dma/owner.rs
- A `Block` is memory from `DmaMemory::alloc`/`alloc_within` that nothing uses any more, consumed once: by `free`, by `quarantine`, or by waiting in `held` (quarantined if it cannot be noted).
- `Unsettled` blocks are freed only by `stopped`, an `unsafe fn` whose caller answers for the device; `NotStopped` is final.
- Memory is freed or counted outside the phase's spin lock.

### sys/vm/src/dma/tests.rs
- `Short` hands out zeroed `std` allocations at their own addresses and frees them with the same size and an alignment of 4096. It does not look at `below`: only tags without a limit, asking for a page's alignment, may get memory from it.
- Tests: fake `DmaMemory` over a leaked arena with a page bitmap; buffers and bounce pages are arena bytes the test reserved. `alloc_within` hands out arena pages inside the window; `NoFloor` hands out nothing. The owners are the tests' own, with no device; `Counted` passes on arena ranges, so moving or leaking it moves nothing. A test writes as the device would into the bounce page of a mapping it holds.

### sys/vm/src/map/tests.rs
- Host tests. `Pages` and `Blocks` lend no address; `HeldPages` lends a page's boxed bytes (from `as_mut_ptr`), which stay until `free` removes the box. `unmap` is a no-op; a host thread may sleep (`sleeper`). The test memories lend no address for cache-type purposes.

### sys/vm/src/object.rs
- `PageOps` is an `unsafe trait`: a page's address is fixed and valid for the whole page while it is allocated. `access` gives a `PageBytes` (address and length), never a slice: user mappings, writes on other CPUs and truncation may change a page, so no `&[u8]` or `&mut [u8]` is made over one. `alloc_filled` alone takes a slice, over a page nothing else has yet. `PageBytes::new` also requires that no reference to the bytes be live. Copies go by `hal::mem::copy_shared`/`fill_shared`.
- A page-to-page copy goes through a small buffer, one `access` at a time (never nested).
- `PageRun`: each range is part of a page of `object`, held by `Arc` (so `truncate` and `collapse` keep it). The frame stays allocated because the run counts in `io` (reclaim, swap-out and `free_range` stand off), or, for `lend_page`, because someone besides `Inner::lent` holds that page's `Arc<()>`.
- A hold begins only under the object's lock, on a page present and not on its way out. Every path that takes a page out of an object others hold asks under that lock or never picks a held page; a loan found over is followed by an acquire fence. A writer short of memory counts its own transfer guard before freeing pages behind it (`drop_clean_behind`).
- `free_range` tests `io` under the object's lock. `free_range` and `Evicted::free` rely on no page table mapping the frames; an object does not know its page tables, so this is a rule (checked in test kernels), as for `truncate`, `deallocate` and the last drop.
- Cut-off pages leave a held object under its lock, are unmapped through `PageOps::unmap` (with the caller's `Sleepable`, no map lock held), then freed; one a transfer or loan may reach is kept as an orphan until the last guard and loan go. `PageOps::write_protect` (`remove_write_in`) is for writing pages back, never for freeing them: whoever frees them after unmaps them first.
- `FreshPages`: pages allocated to the value alone until taken or freed at drop; slices hold it by `Arc`. `IoBuf` as `DmaBuf`; `copy_from` takes `&mut self`.
- Frames looked up outside the object's lock are used only under its transfer count (`Object::io()`, taken before the lookup).
- `write_run` with no memory goes through one kept spare page (`SparePage`), whose holder's `&mut` is tied to it; other writers sleep for it; a write that comes back through the page on the same thread fails and leaves its run dirty. A walk assumes a `Sleepable` here and in `wait_walked`: it runs in thread context with nothing held that forbids sleeping, as the pager's own write sleeps. `SparePage::take` builds its guard only when the page is the caller's to own.
- Reservations (`PageOps::reserve_block`, `reservations`, `claim`, `release_reserved`): a reserved block is `PAGES` aligned frames nothing else holds; `claim` and `release_reserved` are unsafe and act only on unused frames; `claim` writes the whole frame before it is inserted. A reservation may start before its object's index 0 or reach past its mapping (`least_run`): a frame's place in the block is still below `PAGES`, and those frames are never claimed. `reservations` names one table of this memory alone, and `free` passes every page through its `unclaim`.
- A write-combined object holds only `alloc_combining` frames and returns each through `free_combining`; no object takes its pages over. A frame's cache type is found by frame (`attr_of`), under one lock hold.

### sys/vm/src/object/reserv.rs
- While a block has a reservation, a frame is claimed exactly while its bit is set; bits change under the block's lock. `break_if` takes the reservation out under that lock and releases only clear bits' frames. `unclaim` (unsafe) takes only a page being freed, and says to release the whole block only when it forgot the reservation with no bit set.
- Lock order: an object's lock, a block's slot, the queue's (or the physical allocator's). The queue lock is let go before a block's is taken from it. The queue is a list through the places and never allocates. The block stays one buddy allocation while it lasts (`release_block`, `split_block` under the block's lock).

### sys/vm/src/object/tests.rs
- Host tests. `Memory::page_ptr` lends the page's heap box, which does not move until `free` and covers the page; lent pointers are used only while the page is allocated, and no `access` reference to that page is formed while one is in use. `Frames` with `fixed` set lends a dangling address on purpose, outside the trait's contract: nothing reads or writes through it; with `first_bytes` it lends no address, and `access` works on a copy.
- `unmap` is a no-op (no page tables). `Frames::free` does nothing, so no test with it catches an early free. `claim`/`release_reserved` panic on a double claim or release. `sleeper` makes the token on a host thread.

### sys/vm/src/slab.rs
- `alloc_mapped`, `alloc_mapped_aligned`, `reclaim`, `wait_more` and `at_last` are called with no heap lock held and no magazine borrowed; all but `at_last` may sleep where the caller may.
- `PageSource` (unsafe trait): blocks are exclusive, writable, aligned to their size. `alloc_pages`/`free_pages` must not come back into the heap on this CPU (they run while its magazines are borrowed). The mapped functions are part of the contract: `free_mapped` is called with heap locks held.
- Slabs: a header at the block's start, found from an object by masking with the slab size; lists and headers only under the class's lock; the free list runs through free objects' first word (classes are 16-aligned).
- A slab may be mapped from single pages (`map_slab`, with no heap lock held) and freed under a class's lock in any context (`free_mapped` links it and wakes the `kmem` thread). An object may lie outside the direct map and across two pages that are not neighbours.
- Magazines: a CPU's two are touched only by that CPU, in thread context inside a critical section with interrupts on; interrupt handlers go straight to the classes. The cached counts are atomics outside the cells. Depot lists only under the depot's lock; `count <= capacity(size) <= MAG_SLOTS`.
- Class choice depends only on the layout (and the heap's fixed zones), so `dealloc` finds the class `alloc` used. Large blocks are aligned to their size; mapped ones are not and are recognised by `is_mapped`.

## 6. Kernel (`kernel/`)

### kernel/src/acpi.rs
- Firmware tables: only ranges the memory map calls ACPI or runtime kinds are read (mapped in the direct map for the kernel's life); the kernel never writes or allocates them. Other RAM is refused.

### kernel/src/acpi_bus.rs
- AML region accesses: `va_of` gives a mapping (the direct map for RAM, a kept device mapping otherwise) covering the access within one page; wide accesses only when aligned; a width other than 1, 2, 4 or 8 is refused.
- AML may name any RAM address, kernel memory included: it is trusted firmware code, as on FreeBSD. Ports are those AML declares.

### kernel/src/acting.rs
- A thread has at most one entry in `ACTING`, put in and taken out only by its own `run_as`, which never nests (it asserts so).
- The entry's count is neither replaced nor dropped while `f` runs, so a borrow made with `f`'s token stays valid.
- Code under `run_as` uses only the token `f` was given, or one made beneath it, never that of the thread's loop. This is a convention: a closure could capture the outer one, and the two callers shadow it.
- Whatever a job can reach decides by `fs::cred`, `cred_arc` or `priv_check`; no `Process::current()` does not mean the superuser.
- A nested `run_as` asserts in every build.

### kernel/src/aio.rs
- `space::install` runs only in a worker's own loop and in the jobs it calls, which hold no borrow of a space.

### kernel/src/beep.rs
- PIT counter 2 and port B belong to the speaker; `ACQUIRED` and the beep lock
  serialise the port writes.

### kernel/src/bench.rs
- Raw allocations freed with the same layout or leaked; the HPET block mapped in
  `run` for good; `Fire` is declared before its pinned `Timer`, which drains on drop.

### kernel/src/boot.rs
- The loader's handoff and its tables are boot data in the DMAP, never reclaimed;
  the header is validated before the rest is read.
- `NOTE` is read-only plain data in a section of its own, which nothing in the kernel refers to.
- `phys_bytes` is an `unsafe fn`: it makes a `&'static [u8]` over a range checked only to start in the direct map. Callers pass boot data the handoff names, or a range checked against the memory map.

### kernel/src/console.rs
- The serial port's registers and framebuffer are mapped by the loader for good; the early console's pixel slice is dropped before `vt` gets the framebuffer; the log ring is RAM in the direct map with the console its only user.
- `vt` holds the framebuffer as `FramePixels` (raw pointer and length), never a reference. `put` returns before forming a pointer when nothing is inside.
- The absent-port probe makes an 8-port block; `PortBlock::new`'s contract covers all of them.
- The console lock is forced only on the panic path, once the other CPUs are stopped. An NMI's report (`panic::in_nmi_report`) never forces it: it waits up to 100 ms, then drops its text. `panic` and `fatal_trap` clear that flag first. Not covered: a CPU that did not stop in time, or a report already printing when the panic begins.
- `PanicMessages::read` forces the lock when `try_lock` fails, only on the panic path's `dump`, on the CPU that won `PANICKING`, after `stop_others` with interrupts off. Its text may be torn.

### kernel/src/coretemp.rs
- Thermal MSRs read or cleared with the fault-tolerant accessors, on the CPU the
  sensor belongs to.

### kernel/src/devctl.rs
- `Sleepable::assume` in test code, which runs in threads.

### kernel/src/devices.rs
- `is_ram` is by the loader's memory map, the one the allocator and the DMAP are made from.
- Port I/O for drivers: the port was computed by the bus from a resource it granted.

### kernel/src/devstat.rs
- The statistics pages are freshly allocated, zeroed, never freed, and only accessed
  as `AtomicU64`.

### kernel/src/exports.rs
- `EXPORTS` is in `.abyss_exports`, which `kernel.ld` keeps read-only and `cargo xtask` overwrites after linking; readers take it through `black_box` (the compiler sees zeros).
- `abyss_module_alloc`/`abyss_module_dealloc` pass `GlobalAlloc`'s contract through; signatures match the hand-written `extern` block of `module::module!` (one build).
- `drop_slow` does what `Arc::drop_slow` does (strong count zero, the caller synchronized, `this` unused after), drops the value once and releases the weak reference. It relies on the pinned standard library's `Arc` layout; `panic = "abort"` covers the library's unwind guard.
- A `drop_slow!` stand-in's symbol name and type are the same, or end in the same name (asserted at compile time). For a `dyn Fn` the assertion says little (`arc_limit`), so that pair is matched by reading. Re-exported types are named by their defining path.
- `io_guard_drop` stands for `IoGuard`'s drop: it relies on `IoGuard` having no field that needs dropping.
- `mount_busy_drop` stands for `vfs::mount::Busy`'s drop in the same way: its one field is a reference.
- Vnode stand-ins (`Arc<Vnode>`, `VnodeUse`'s drop, `Mount::vget`, `Mount::cached`) have the generic's signature and call exactly its body; `VnodeUse`'s calls `release` only (no extra `drop_in_place`). Each is listed in `keep!`.
- `alloc_error`: `size` and `align` are a valid `Layout`'s. `arc_from_slice` stands for the private `Arc<[u8]>::copy_from_slice`; its own symbol differs, so it cannot call itself.
- Witnesses are read for the one call they make and never run.
- A module's credential pointer is an `Arc`'s from `into_raw`; `abyss_cred_retain`/`release` require a count held; `abyss_current_cred` returns one count the caller gives back once. A module sees the process's credential, else the one its thread acts with, else the superuser's. Copies check the user range.
- `abyss_sleep` and `abyss_sleep_deferring` are safe functions over safe ones. A sleep's name may lie in a module's memory: see `sys/sched/src/thread.rs`.

### kernel/src/mib.rs
- The one site, in `reclaim_vnode`, runs at the end of `sysctl(2)`, in the calling thread, with the tree unlocked (`sysctl::WriteFn`), and lends the process without a lock.

### kernel/src/firmware.rs
- Runtime services run under the firmware table with interrupts off, FP state
  saved, one at a time (`RUNTIME` lock); every pointer passed is kernel memory with the length
  the service is told.
- `get_variable`, `next_variable_name` and `set_variable` return `EINVAL` when `name` holds no NUL (within the room for `next_variable_name`).
- `call` loads the initial FP state before entering firmware, so a program's pending x87 exception cannot trap in the kernel.

### kernel/src/firmware_call.rs
- The SiP call's only memory effect is on the SCMI shared-memory window its arguments name. The call is refused if the 128-byte window overlaps memory that is the kernel's to use (firmware memory in the direct map is allowed: the Orange Pi's window is such).
- `Monitor::smc` is private and is handed only to `qcom_scm::start`'s four functions, which issue six fixed calls. One of them, which opens a context bank's table base of the graphics SMMU to the graphics processor, names no memory: its arguments are the bank's number and masks. What that processor then reaches is bounded, as before, by the tables the graphics driver gives it. The image's memory is whole pages of reserved regions, none of them sensitive, so in no mapping of the kernel's; the driver's `load` unmaps it (a duty the trait states) before the call that gives it away, and unmapping waits for the stores. Once that call was made, nothing is loaded there again.
- `Metadata` is a buddy block below 4 GiB, zeroed before a reference to it exists, cleaned, and freed once, after the last call made has returned. It assumes the firmware does not protect those pages from the CPU, as the FreeBSD port's driver does on the same board.

### kernel/src/fs/cd9660.rs
- `Sleepable::assume`: pagers fill in thread context with no map lock held.

### kernel/src/fs/devfs.rs
- `Sleepable::assume` in test code.

### kernel/src/fs/fifo.rs
- `Sleepable::assume` in `Drop for FifoFile`: an open file's last reference is
  dropped in thread context with no spin lock held.

### kernel/src/fs/kfile.rs
- A handle is an `Arc<File>` from `into_raw`: `abyss_file_get`/`abyss_file_open` give one count, `abyss_file_close` takes it back, every other call borrows it while the caller holds that count.
- A module's buffer is non-null and at most `isize::MAX` bytes for the call; paths are bounded strings; a path opens only a regular file; a descriptor names whatever its process has open.
- `abyss_file_open` and `abyss_file_unlink` return `ENOENT` until the namespace exists (a root pool import must not reach it).

### kernel/src/fs/mod.rs
- `Sleepable::assume` on the boot thread and at process creation. The descriptor table is read without its lock only when `p` is the caller's own process, with one thread and an unshared table.

### kernel/src/fs/msdosfs.rs
- `Sleepable::assume`: node operations and pagers run in thread context.

### kernel/src/fs/ufs.rs
- `Sleepable::assume`: node operations run in thread context under vnode locks.

### kernel/src/geom_kern.rs
- `kinfo::sleepable()` in the GEOM sysctl handlers (`kern.geom.conftxt` and the like): a sysctl handler runs in the requesting thread with no spin lock held, and the token stays a local of the closure.

### kernel/src/gopkms.rs
- The loader's framebuffer mapping lasts for good; the copy is clamped to it. The console holds it as a raw pointer and length, so no reference aliases this write.

### kernel/src/hwpstate.rs
- MPERF/APERF read only after CPUID leaf 6 says they exist, with interrupts off on the
  core being measured.

### kernel/src/hwpstate_amd.rs
- CPPC MSRs exist per CPUID and change only the core's performance controller.

### kernel/src/hwpstate_intel.rs
- The only registers reachable are `cpufreq::intel_hwp::Msr`'s five, which change
  only the core's performance controller; the fault-tolerant accessors survive one that is
  missing (`IA32_HWP_REQUEST_PKG` faults on the i3-8100T).

### kernel/src/intc/aarch64.rs
- Interrupt controller windows are mapped for good before use; per-CPU setup runs once per CPU with interrupts masked; `IrqCx::assume` only in the one dispatcher.

### kernel/src/intc/mod.rs
- The interrupt controller sites are divided among this file, `intc/x86_64.rs` and `intc/aarch64.rs`; their invariants are under `intc/aarch64.rs`.

### kernel/src/intc/riscv64.rs
- Invariants: each interrupt file and APLIC is mapped for good before its address is published (`FILE`, Release/Acquire). APLIC register offsets come from a source number checked against `sources` (at most 1023). `LEVELS` is indexed by a claimed identity below 256; higher ones are off and ignored. `ImsicMsi::map` returns the kernel mapper's own mapping, which stays until `unmap`. `raise` writes to a CPU's published file as `send` does.

### kernel/src/intc/x86_64.rs
- See `intc/aarch64.rs`.

### kernel/src/its.rs
- The ITS control frame is mapped for good. The LPI configuration and pending tables belong to the GIC from `enable_lpis` on and are never freed once a redistributor has their addresses.

### kernel/src/kinfo/file.rs
- `Sleepable::assume` through `kinfo::sleepable`: a `sysctl` handler runs in the thread that asked, with no spin lock held; the token stays a local.

### kernel/src/kinfo/misc.rs
- `Sleepable::assume` through `kinfo::sleepable`: a `sysctl` handler runs in the thread that asked, with no spin lock held; the token stays a local.

### kernel/src/kinfo/mod.rs
- `zeroed<T: Plain>` relies on all zeros being a value of a `Plain` type.
- `sleepable()` is an `unsafe fn` returning an owned `Sleepable`: each caller says why it is in thread context, and keeps the token a local.

### kernel/src/kinfo/stack.rs
- `walk_within` gets the two ends of the thread's own kernel stack, which `with_saved_stack` keeps from being freed while the closure runs; the thread may change it meanwhile.

### kernel/src/kinfo/vm.rs
- `Sleepable::assume` through `kinfo::sleepable`: a `sysctl` handler runs in the thread that asked, with no spin lock held; the token stays a local.

### kernel/src/kld.rs
- The entry point is in the mapped text, where the file's `e_entry` says; that the function there is `module!`'s is the superuser's word, as for any code they load.
- `ModuleDecl` is read only inside a mapped region, aligned; `build`, its first field in every build, before anything else, and the rest only when it is this build's. The slices and strings it holds are trusted as the code is.
- No reference into the image outlives the load but what the device manager holds between `add_drivers` and `remove_drivers`: names and the like are copied (`bus::intern`).
- A file goes into the table before its drivers are added. Unloading unmaps in pieces without allocating under the kernel map's lock.

### kernel/src/main.rs
- `Sleepable::assume` in `kmain` after it became a thread, interrupts on, no locks.
- `mm::isolation::init`: once, on the boot CPU, interrupts masked, after `mm::init` and before `user::init_cpu`, other CPUs and any space.

### kernel/src/md.rs
- `boot::phys_bytes` over the loader's memory disk: the range is boot data the loader's handoff names, RAM in the DMAP that the memory map keeps from the allocator and that is only read after boot.

### kernel/src/memdev.rs
- `/dev/mem` reads stay within one page of RAM (direct map) or of a firmware table (temporary device mapping), never device memory.
- No slice is made over live RAM. The copy allows overlap (the reader's own stack buffer can be the source) and accepts that the owner may write meanwhile.

### kernel/src/mm/combining.rs
- The `unsafe` code is the tests': the words are of blocks the test allocated, used only as atomics until the workers are joined.

### kernel/src/mm/dma.rs
- `reclaim` is called with neither `PHYS` nor `UNCACHED` held, and sleeps only where `pageout::may_wait` allows.
- `DmaMemory`: blocks are buddy blocks, exclusive until freed, reached through the
  DMAP; `free` recomputes the order from the size, which is right because `vm::dma` always passes a
  size that is a multiple of the alignment, and the buddy
  allocator rejects a wrong order. Cache flushes take a mapped DMAP range. `cache_line` is the
  architecture's write-back granule.
- `uncache` (`unsafe`: once at most for an allocation, before anyone else has it) retypes the block; `UNCACHED` remembers it, and `free` gives it to the buddy allocator only once it is write-back again on every CPU. Where the other CPUs cannot be waited for it stays in the table, marked idle, until a later call.
- `alloc_within` takes a buddy block inside `[above rounded up to a page, min(below, top of RAM))` under the physical allocator's lock; `free` recomputes the same order from the size.

### kernel/src/mm/heap.rs
- `alloc_pages` runs with magazines borrowed and a class's lock held: it never sleeps or enters the heap. `alloc_mapped`, `reclaim` and `wait_more` may sleep, where the caller may, and are called with no heap lock held; `at_last` sets only the thread's `no_wait`.
- `PageSource`: buddy blocks through the direct map, size-aligned physically and virtually; mapped blocks come from and go back to `kmem` with the same page-rounded size, are the caller's alone between, and are not promised zeroed. Slabs mapped from single pages come from the kernel zone while it has any.
- `heap_reclaim` and the last resort of a fault short of memory give up `kmem`'s kept blocks; the periodic trim leaves them (4.2 MiB at most), so a use after free of one does not fault.
- The test kernel's hooks in `alloc_pages` and the mapped allocations (`NO_BLOCKS`, `STARVED`) only make them return `None` sooner: they read atomics and the clock, take no lock and never enter the heap.
- The test kernel's `GlobalAlloc`, `Trapped`, panics once when `NO_ALLOC` is set (a dump may not allocate) and otherwise passes every call to `HEAP` unchanged; the flag is cleared before the panic.

### kernel/src/mm/held.rs
- A frame with a hold is not freed: `PageOps::free`, the one way an object's write-back page is freed, asks `held::defer`, and the last hold's end frees it. A hold begins only with the page mapped and the mapping table's lock held, on a page of an ordinary object (`Object::is_ordinary`), so before whoever frees it has taken the last mapping away (an address space going with its mappings takes no lock: its last reference orders the two). `HOLDS` is raised before a frame's count and lowered after it.

### kernel/src/mm/isolation.rs
- `init`: once on the boot CPU, before other CPUs and any space. The shared root's entries do not change after the first space has copied them (`TAKEN`), and its tables are never freed.
- User mode sees what it must and no more because every write of a root entry in `lib/cpu/pt` goes through `link_table`, and because `.text.trap`, the IDT and each `CpuBlock` are whole pages that hold nothing else (`kernel.ld`, `align(4096)`).
- Page-table frames are touched under `SHARED`'s lock, or are a new root nobody else has; the kernel test walks a running space's under that space's lock.

### kernel/src/mm/kmem.rs
- A request that fails part way was given to nobody: its mapped part, whole pages from the block's start, goes on the pending list as a freed block does, and only the addresses never mapped are freed at once.
- A block from `alloc` is mapped read-write, page-aligned, a multiple of 4096, with any contents (zeroing is `alloc_zeroed`'s). Given to `free` with its size it has one owner: a slot of `KEPT` (moved only under that leaf lock), where it stays mapped, or the pending list.
- A queued block is at least one mapped page and no one's, so its first bytes hold the list node; the list is push and take-all only (no ABA); `drain` reads a node before unmapping it.
- `unmap_and_free` notes frames on the stack in pieces: growing a `Vec` under the kernel map's lock could need that lock again.

### kernel/src/mm/mod.rs
- A page of kernel virtual memory that was mapped, for however short a time and whoever held the map's lock, may be in any CPU's TLB: its frame is freed only after a shootdown (`unmap_and_free`). `map_frames` therefore undoes nothing itself.
- Per-CPU page magazines: used only by their CPU, inside a critical section, never from an interrupt handler (`alloc_pages_for`/`free_pages` test `hal::interrupt::active()` first).
- Page-table frames are RAM in the direct map, used under the lock of their table (the kernel map's, or `AddressSpace::tables`). No reference to the live kernel root is made without the kernel map's lock: a new space copies the kernel half through a raw pointer (`copy_kernel_half`).
- `install_kernel_tables`: the new table maps image, direct map and console at the addresses in use.
- `new_user_table`/`free_user_root`: under page table isolation a user root is a pair of frames, allocated and freed as one; whether it is on does not change once a space exists.
- The `VmPage` array is frames `carve` reserved, never handed out again; every entry is written through the raw pointer before the slice is made.
- Test kernels count, per frame below the top of RAM, the user page-table entries that map it and panic when a frame an object frees is still mapped. `/dev/mem`-style mappings are not counted.
- `set_direct_map_cache`/`link_live`: the frames are the caller's alone; no type changes until every split is made; the cache flush follows the end of every CPU's use of the old translations (an empty second shootdown, since a CPU acknowledges before it flushes). A `/dev/mem` mapping that touched the frames before is not retyped.
- `reservation_table` is null, or the table `reservations_from_env` leaked, stored once with release ordering.

### kernel/src/mm/pageout.rs
- `wait_for_heap` and `wait_longer` make a `Sleepable` only after `may_wait`: the daemon was started, there is a current thread and it is not the daemon, preemption and interrupts are enabled, `no_wait` is clear. `heap_class` proves none of that: it says `Waiting` with locks held too.
- `DAEMON` and `LAUNDRY_THREAD` are set once, each by its own thread, which never exits. Only the NMI report follows them; elsewhere they are compared with the caller's own thread.
- A low-memory hook must not deregister itself or another: deregistration waits for the daemon.

### kernel/src/mm/run.rs
- Invariants: a run is one block of the buddy allocator, `take`'s alone from the allocation until `give`; it is zeroed
  through the direct map, which maps all of it writable, before anyone else has its address.
- `give` takes only a block the list of runs holds, so a wrong frame frees nothing. Its one caller is `sys/drm`'s
  `reclaim_runs`, with the frames of run owners that were dropped: an owner is held by the buffer's object, which
  lives as long as the buffer and every mapping of its pages, so nothing maps a run that is given back. That no
  device reads it any more is the driver's to keep: it holds the buffer while its display or graphics processor may.

### kernel/src/mm/space.rs
- Object pages are RAM reached through the direct map, fresh ones used by no one else. A resolved page stays its object's while the map lock from `resolve` is held (the daemon's `revoke_all` takes each map lock before pages are freed).
- `resolve` also returns device-object pages, which have no direct-map address: `debug_rw` and `peek` refuse a mapping with a device object in its chain.
- A user mapping or another CPU may write a page during any kernel access, so pages are reached by address (`PageBytes`), never by slice, except a page nothing else has yet (`alloc_filled`).
- `with_current`: the thread's space is always this type (`sched::set_address_space` is called only from `install`) and lives until the thread sets another. `install` is `unsafe`: the caller is not inside `with_current`'s closure or any borrow the scheduler lent. The tests' `enter`/`leave` helpers are safe wrappers called only from a test's top level.
- `activate`: a root whose upper half is the kernel's (x86; under page table isolation the first of its pair) or a lower-half table with its own ASID (arm64). `cred_entered` in `resolve_fault` only for a fault from user mode. `timestamp` takes the caller's `&Sleepable`.
- `place` is the only way from a program's address to a place in a space (it handles tagged addresses). The tagged-address setting is made before a space is first loaded and copied to a forked child before it runs.
- `KernelPages::unmap` forwards to `revoke_all`, which takes each map lock and flushes before returning; its callers hold no map lock. `write_protect` does the same through `write_protect_all` and leaves the pages mapped for reading: it is not enough to free them.
- `KernelPages` reservations: `claim` zeroes or copies the whole frame through the direct map on a frame only its caller knows; `free` takes only an unmapped page and keeps one a reservation covers out of the buddy allocator (test kernels panic otherwise); `user_page` takes reservations back only with preemption enabled. `alloc_combining` frames are in no object and no page table.
- `AddressSpace::hold`: the pages pushed are translations of the locked table for an entry whose objects are ordinary.
- Test kernels: an ending space counts its entries out and leaves the registry itself (no pruning of dead entries), and `revoke_all` ends by waiting, sleeping between looks, for one that is ending.

### kernel/src/net/bpf.rs
- The callout's argument is the boxed `Weak<Desc>`, declared after the callout so
  dropped after it drains; ioctl structures are integers filled from at most `arg.len()` bytes.

### kernel/src/net/sysctl.rs
- `arp::Stat` is `repr(C)` and all `u64`, so its bytes are initialised.

### kernel/src/panic.rs
- `arch::backtrace::walk`: the frame pointer is the caller's own, or that of the kernel code a trap or NMI on this CPU interrupted. A trapped context's register may hold anything, and the walk then reads whatever mapped upper-half address it names (possibly a device register).
- Both `panic` paths claim `PANIC_CPU` by compare-and-exchange. Once a panic has begun, an NMI on another CPU prints nothing. An NMI report taken inside a lock-owner epoch section on its CPU leaks the thread and process references it takes, since dropping the last would spin forever in `Thread::drop`.

### kernel/src/pci.rs
- Each ECAM window is mapped for the MCFG entry's buses, never unmapped, reserved
  from drivers.

### kernel/src/pciio.rs
- One access of a checked width (1, 2, 4, 8; aligned; inside the BAR) through a
  mapping made for it; ports only inside an I/O BAR no driver holds.

### kernel/src/power.rs
- fixed-hardware registers the FADT names, through ports or a fresh device mapping.

### kernel/src/proc.rs
- A new thread's `Start` box is owned by whoever holds `arg` (freed by the spawner
  if the thread never started, by `enter` otherwise); TLS registers and the FP image are the
  thread's own; `enter_user` runs last with everything owned moved or dropped.
- `vm_account` follows `vmacct`: null, or a `&'static UserInfo` its only store put there (accounts are leaked, never freed); stored with release, read with acquire.

### kernel/src/prof.rs
- `arch::backtrace::walk` twice: from the frame pointer of the kernel code this CPU's profiling interrupt arrived in (not walked for user mode), and from the calling thread's own frame; in both the stack walked is this CPU's and does not change under the walk.

### kernel/src/ptrace.rs
- Requests are serialized by `trace.busy`, and only a request (or the debugger's exit) ends a traced stop (a third party's `SIGKILL` does not). Having `busy`, `ptrace` checks again that the thread is still the process's.
- `with_frame` reads the frame whole through the pointer with the thread list's lock held, runs the closure on the copy and writes it back (unconditionally). It is sound only because the owner does not run.
- Stopped is not off CPU (wake-ups run a parked thread). FPU areas and TLS registers of another thread are accessed only through `parked`, which uses `Thread::while_asleep`. For the calling thread (a core dump) the live registers and thread pointers are read.
- `read_dbregs`/`write_dbregs` use `debug_state`/`set_debug_state` inside `parked`, `sched::set_current_debug` for the thread's own; `debug_hit` and `clear_dbregs` set only the running thread's. Stored states come from `machdep::set_dbregs`, which checks what the hardware routines rely on.

### kernel/src/qemu.rs
- Port 0xf4 is `isa-debug-exit`, present whenever the flag is set.

### kernel/src/shared_page.rs
- The page is never freed (its object is shared and kept). Only the holder of `WRITER` writes the time keeping. Readers use the generation as a seqlock and load and store the words atomically, a word at a time (no reference to a slot). `read` leaves at once a slot being written (generation 0) and reads the generation before the counter.

### kernel/src/signal/mod.rs
- `FpuImage`: one allocation of `hal::fpu::area_size()` bytes at `hal::fpu::ALIGN`, owned by the image; the per-CPU cache hands a pointer to one owner at a time (atomic swap or compare-exchange); every image has the one size.
- `load`: the image was checked to load without a fault (`prepare_context` masks MXCSR, rejects XSTATE_BV bits outside XCR0 and the compacted format, zeroes the header). A new thread has not started SVE and may not have an SVE context.
- `set_tls`/`set_tls2`: addresses below `USER_END`. `cred_entered` in `user_return_work`: after the entry's handler has returned.

### kernel/src/smp/aarch64.rs
- `ApBoot`, `ApStart` and the block slot are the CPU's for good, unless the firmware refuses `CPU_ON`: then no CPU has their addresses and they are freed. A `BlockSlot` gives out one reference (`taken`); it is in the image, not on the heap, because entry from EL0 reads it before saving state.

### kernel/src/smp/mod.rs
- `start_cpus` runs once (it asserts so), on the boot CPU, and asks for each CPU once, one after the other. A number and a stack are used again only if the CPU was not started; after one that did not check in, nothing is started and its stack is kept (it may still come up and read the trampoline).

### kernel/src/smp/riscv64.rs
- Invariants: `entry` is the physical address of `abyss_ap_start` in the loaded image, which is physically contiguous. The three boxes are in the direct map and are freed only for an SBI error that says the hart was refused; after any other the CPU counts as started.

### kernel/src/smp/x86_64.rs
- INIT goes to no CPU that runs: `in_number_order` gives each ID once, and none above `apic::max_id`, which would be cut to another's. The per-CPU block is zeroed and leaked (all-zero is valid for `CpuBlock`). The low trampoline pages are reserved and touched by one CPU until the start-up IPI, and rewritten only once the last CPU started has checked in.
- Under isolation the block is in user mode's shared tables before the CPU starts; that it is leaked keeps those mappings valid.

### kernel/src/softclock.rs
- The list links and `func` are touched only under `LIST`'s lock; a callout is
  pinned and leaves the list (and its handler finishes) before it is dropped.
- `drain` sets a flag under the list's lock that makes `reset` do nothing (FreeBSD's `cc_exec_waiting`), then waits for the handler, so a handler cannot re-arm a callout being dropped.

### kernel/src/sound.rs
- `Sleepable::assume` in the writer of `kern.abyss.snd_aggregate` (a sysctl writer: thread context, the tree's lock dropped), which makes and destroys device nodes.
- `Sleepable::assume` in `DspOpen`'s drop: the last reference to an open file goes in a thread that may sleep (descriptors are dropped after the table's lock; a UNIX socket's in-flight ones are taken out of its buffers first). The wait is bounded and interruptible.

### kernel/src/statclock.rs
- `sched::with_owner` in the statistics clock's interrupt: the closure only reads the owner and never calls `set_owner`, which masks interrupts around its write.

### kernel/src/stress.rs
- FP stress threads are spawned with FP state; the buffers have the sizes
  `load_call_store` documents.

### kernel/src/swap.rs
- `Sleepable::assume`: `write` is called only by the page daemon. `read` and `read_pages` are called only through `Object::swap_in` (a thread resolving a fault or looking up a page, map unlocked, holding at most sleepable vnode locks and the `io` count) or from `swapoff`. No spin lock or object lock is held, `TABLE` is released before any transfer, and every transfer `read_pages` starts is waited for before it returns. Buffers rest on `FreshPages`/`FreshSlice`.

### kernel/src/symbols.rs
- `boot::phys_bytes` over the loader's symbol and string tables: boot data the handoff names, RAM in the DMAP kept from the allocator and only read after boot.

### kernel/src/syscall/event.rs
- Byte views of `Vec<Pollfd>`, `Vec<u64>`, `[Kevent]`
  whose lengths are the vectors' own; the `MaybeUninit<Kevent>` array is viewed only as far as it
  was written (`room`), and `Kqueue::collect` returns at most `out.len()`.

### kernel/src/syscall/io.rs
- `files.get_unlocked()` when the process has one thread and its table is unshared. Other processes do lock and read the table (`kern.proc.filedesc`, `kcmp`), so the invariant is that no other thread writes it, and `with_file`'s closure never touches it.

### kernel/src/syscall/kld.rs
- Each module range was built by the loader from pages it allocated as boot data, which the kernel's allocator is never given; `phys_bytes` returns an empty slice for a start outside the direct map. The file is only read: `kld::map` copies it.
- The loader is trusted to build the module table; no range is checked against the memory map.

### kernel/src/syscall/misc.rs
- `set_tls`/`set_tls2` with a value checked below
  `USER_END`, on a user thread.

### kernel/src/syscall/mod.rs
- `Sleepable::assume` at a system call and at a trap from user mode (the thread came
  from user mode, holding nothing); `cred_entered` first thing in the entry, before any borrow of
  the credential; `remote` copies the current thread's own entry frame.

### kernel/src/syscall/path.rs
- `copy_in_str_uninit` initialized the first `n + 1` bytes of the buffer it returns
  `n` for.

### kernel/src/syscall/sendfile.rs
- A TCP `sendfile` lends the file's page to the mbuf (`lend_page`, reached by address as `PageBytes`), held until the data is acknowledged. A page written meanwhile goes out as it then is, as in FreeBSD.

### kernel/src/tests.rs
- A test that takes a block straight from `kmem` owns it until it frees it, once, with the same size.
- Test code in threads: pages and stacks the test owns, through the DMAP; device
  registers mapped for the test; `IrqCx::assume` only with interrupts masked; one deliberate
  fault on the guard page to end the run.
- `probe_read` of a user address is used only where the CPU has SMAP, PAN or `sstatus.SUM`, so it faults.
- A test that detaches a driver over its own page frees it only after both bindings are detached and their granted ranges are back.

### kernel/src/threads.rs
- A stack's handle is the `Box<KernelStack>` from `alloc_stack`, freed once by the
  scheduler; FP setup once per CPU before FP threads run there.

### kernel/src/time.rs
- A timer's state is touched only under its CPU's queue lock; no reference to it is live across `remove`. `CpuQueue::st` is `unsafe` with a caller-bounded lifetime.
- Timers are pinned and leave the queue before they are dropped; `drain` looks at `running` under the same lock hold as the removal and loops, so a callback never outlives its timer. A waiter is declared before its timer.
- `reprogram` asserts interrupts are masked (debug kernels); `rearm` is safe and relies on it.

### kernel/src/timers.rs
- Each handler's argument is the heap object owning the callout (an `Arc<KqTimer>`, `Arc<Timerfd>` or `Arc<PosixTimer>`, a boxed `Timers`), which drains the callout before the rest goes; `Callout::drain` stops a handler re-arming it. `PosixTimer`'s handler holds a reference of its own, as sending the signal may lead to the timer's removal; a `KqTimer`'s holds the knote, which holds the timer. A handler that lets go of the last reference to its own object uses nothing of it afterwards.
- A callout is armed from outside its handler (`go_on`, a new setting, a forked copy) only with the timer's state locked and by one that holds a reference to its owner, so the drain as the owner goes finds nobody but the handler left to arm it. The callout is the owner's first field: it is drained before the others go.

### kernel/src/tty/info.rs
- `kinfo::sleepable()` in `status_line`: its one caller is `Tty::info`, which runs in thread context with no spin lock held (terminal input given a `Sleepable`, a pseudo-terminal write, an ioctl); the token stays a local.

### kernel/src/tty/mod.rs
- `Sleepable::assume`: drivers attach, and files open and close, in thread context.

### kernel/src/tty/pts.rs
- `Sleepable::assume` in `Drop for Master`: files close in thread context.

### kernel/src/uaccess.rs
- `Plain` (`lib/base/plain`): no padding goes out, any bytes that come in are a value.
- Every user range is checked against `USER_END` with overflow-checked arithmetic before an `arch::user` routine touches it, without its tag; a range cannot reach the tag bits. A word not aligned is tried and its fault lands on the fixup.
- A buffer is initialized only after a copy that returned `Ok`; the copy takes a raw pointer (`copy_in_raw`), never a slice over uninitialized bytes. `copy_out_raw` checks the whole user range first.

### kernel/src/uthread.rs
- The thread's owner (`sched::owner_at`) is its `UserThread` (`sched::set_owner` is `unsafe` with the one type), alive until the thread calls `set_owner(None)`.
- `OwnCred` is read and replaced only by its own thread; `renew` runs with interrupts masked. A credential borrowed through `current_cred` is freed only at the next kernel entry (`cred_entered`, at the four entry points before any borrow) or kept in `retired` when renewed within an entry. That the borrow ends by then rests on an owned `Sleepable` coming only from `unsafe` functions or private helpers that bind it to a local.
- Raw credential pointers come from `Arc::into_raw` and are taken back exactly once.
- `current_ruid` copies one field of the calling thread's own credential within the statement.

### kernel/src/vtcons.rs
- The driver's framebuffer is mapped write-combining for `stride × height` pixels and is the driver's for good; the byte size is computed with `checked_mul`, `false` on overflow.

## 7. Loader (`boot/`)

### boot/efi/src/devpath.rs
- `from_ptr`: the caller vouches for a firmware device path that stays put while boot
  services run; the walk stops at the End Entire node or after 64 KiB. `nodes()` indexes without
  re-checking because both constructors validated every node length (the field is private).

### boot/efi/src/file.rs
- `File` owns one open `EFI_FILE_PROTOCOL` handle, closed exactly once (`delete`
  forgets `self` first); its lifetime is tied to the `SystemTable`, so it cannot outlive boot
  services. Buffers passed to firmware are live slices with their true lengths; the path buffer is
  zero-filled and at most 255 units, so it is always NUL-terminated.

### boot/efi/src/lib.rs
- A `SystemTable` exists only while boot services run (`from_raw` contract; `exit_boot_services` consumes it), so `bs()` and every boot-service call is valid.
- `SystemTable` and `RuntimeTable` hold raw pointers, and every field and function pointer is read by value through them (firmware may rewrite its tables during a call). `ConfigurationTables::next` re-reads the array and copies one entry, borrowing the `SystemTable`.
- Firmware pointers (console, protocols, configuration tables, vendor string) are trusted as conforming. Out-parameters are locals; `HandleBuffer` frees its pool once.
- `read_blocks`/`write_blocks` take a Block I/O pointer the caller vouches for and a slice for the length.

### boot/efi/src/raw.rs
- `repr(C)` layouts and `unsafe extern "efiapi"` function-pointer types only; no
  unsafe code runs here. Offsets are held by `Slot` fields and checked against EFI 1.10 sizes at
  compile time in lib.rs.

### boot/efi/src/tests.rs
- host-only fake firmware: the out-pointers come from the safe layer under test, and
  the fake tables are leaked and live forever.

### boot/loader-efi/src/devices.rs
- Firmware identity-maps all memory while boot services run; ACPI table addresses and
  lengths come from firmware and the parser bounds its reads by the lengths it validated. Graphics
  Output Protocol mode pointers are null-checked.

### boot/loader-efi/src/handoff.rs
- `prepare` allocates `INFO_SPACE + regions + cmdline + env` bytes of page-aligned
  boot data; `finish` writes only inside it (the region count is capped at `capacity`), and only
  entries below `n` (already written) are read.

### boot/loader-efi/src/heap.rs
- The pool pointer is stored one word below the aligned block, inside the
  over-allocation (`size + align + HEADER`, checked add); the table pointer is non-null only
  between `enable` and `disable`, so nothing calls a boot service after `ExitBootServices`.

### boot/loader-efi/src/kernel.rs
- File and image buffers are freshly allocated identity-mapped pages at least as long
  as the slice made over them and never freed; segment copies and relocations are bounds-checked
  slice writes (a malformed ELF panics, no out-of-bounds write); head and tail slack pages are
  unused when freed.

### boot/loader-efi/src/logring.rs
- `region(addr)` and `recover` are `unsafe fn`: the address has `PAGES` pages allocated by `tracked::log_ring` (an address from the EFI variable is used only if firmware grants `AllocatePages` there), and the caller holds no other reference.

### boot/loader-efi/src/main.rs
- `st` is the entry point's live system table; the second `from_raw` after `boot`
  fails is made only when boot services were not exited (an exit failure halts). Both
  `SYSTEM_TABLE` copies are cleared before `ExitBootServices`, so the panic handler and the heap
  make no boot-service call afterwards. `jump` transmutes the entry address of a loaded,
  relocated, bounds-checked image. On riscv64 `arch_riscv64_loader::enter` takes its place, with one
  table that holds the 1:1 mappings too.

### boot/loader-efi/src/paging.rs
- page-table frames are fresh identity-mapped pages from `alloc_frame`, zeroed before
  use; `frame()` borrows `&mut self`, so two frame references never coexist. On riscv64 a fresh page is lent to
  `has_sv48` as a scratch table; all RAM is below `DMAP_SIZE` by then.

### boot/loader-efi/src/rng.rs
- The RNG protocol pointer is the one firmware returned; RDRAND is used only after
  CPUID reports it.

### boot/loader-efi/src/smbios.rs
- Entry point and structure table addresses come from the firmware's configuration
  tables; lengths are fixed by the anchor (0x18 or 0x1f) or capped at 1 MiB; identity-mapped and
  not written while the loader runs.

### boot/loader-efi/src/tests.rs
- in-firmware test; `efi_main` stored the live table before running tests.

### boot/loader-efi/src/tracked.rs
- Pages freed on a full range set were allocated by the caller a moment before and
  never used.

### boot/loader-efi/src/ufs.rs
- `bio` is the firmware's Block I/O protocol for a handle it listed, live while boot
  services run; read buffers are real slices (the destination slice is bounds-checked against the
  allocated pages, so bad on-disk block maps panic or fail, never overrun).
  The one write (`replace_start`) is of a whole sector from an aligned buffer, at a sector
  `read_into` has just read and so found to be inside the partition.

### boot/loader-efi/src/zfs.rs
- The pages are firmware-allocated boot data, identity mapped and referred to only by `read_node`; the slice is exactly what was allocated.
- `Part::read` asks `read_into` for whole blocks at block-aligned offsets into an aligned buffer, and refuses a read past the partition.

## 8. Libraries (`lib/`)

### lib/base/abi/src/drm.rs
- none

### lib/base/export/src/lib.rs
- `Keep`: the addresses are never written, and dereferencing one needs `unsafe` of its own.
- `standin!` declares an `unsafe fn` under a name a module imports; that it has that import's signature and effect is the writer's to ensure, as its documentation says.
- `witness!` wraps the caller's `$body` in `unsafe`. This is sound only because a witness is never run; its address is only kept.

### lib/base/ktest/src/lib.rs
- The `ktest` link section holds only `Option<&'static Test>` statics (the macro and
  the markers), so the bytes between the linker's bounds are initialised values of that type;
  linker padding is zero, which is `None`.

### lib/base/plain/src/lib.rs
- `Plain` is implemented for integers, arrays of `Plain` types, `Padding` (`repr(transparent)` over `[u64; N]`), and by
  `plain!` for a struct whose fields' types are all `Plain` and add up to its size, in a constant (for a generic struct, once
  for each type listed).
- The fields the macro was given are the struct's: a function takes the struct apart with each named once and its type
  written out, so neither a field nor a struct that a `cfg` leaves out can lend its size or its name.
- `bytes_of` and `bytes_of_mut` rely on that alone; the slices borrow the value.

### lib/base/regs/src/block.rs
- `Width::read`/`write` are volatile accesses to a pointer the caller vouches for. `register_block!` checks each register's offset, alignment and extent against `B::SIZE` at compile time; `Reg::new` and `RegArray::new` check them too, in the macro's constants.

### lib/base/regs/src/lib.rs
- `Mmio::block`/`Mmio::new` are `unsafe`: `[base, base+len)` is mapped device memory while the value and its copies are used. Untyped accesses check alignment and bounds at run time with `checked_add` (device-reported offsets reach them). Each access is `arch_io`'s.

### lib/base/regs/src/shared.rs
- `DeviceShared` is implemented only for integers, arrays of `DeviceShared`, and
  `repr(C)` structs whose fields are all `DeviceShared` with no padding (checked at compile time
  by the macro).

### lib/data/demangle/src/tests.rs
- none

### lib/data/demangle/src/v0.rs
- none

## 9. Drivers and platforms (`drivers/`, `platform/`)

### drivers/bus/i2c/cdnc-i2c/src/lib.rs
- none

### drivers/bus/i2c/cdnc-i2c/src/tests.rs
- Host tests run on OS threads that may block (`Sleepable::assume`).

### drivers/bus/i2c/geni-iic/src/tests.rs
- Host tests run on OS threads that may block (`Sleepable::assume`).

### drivers/block/sdhci/src/tests.rs
- Host tests run on OS threads that may block (`Sleepable::assume`).
- The simulated controller's memory is a leaked arena; every access is checked against its size, and allocations are
  disjoint pages of it. Addresses past it are the heap's own, which the mapping code copies from while the owner lends
  them.

### drivers/gpio/tlmm/src/tests.rs
- Host tests run on OS threads that may block (`Sleepable::assume`).

### drivers/gpio/cdns-gpio/src/lib.rs
- none

### drivers/gpio/cdns-gpio/src/tests.rs
- Host tests may block (`Sleepable::assume`).

### drivers/gpu/arm/linlondp/src/card_tests.rs
- Host tests may block (`Sleepable::assume`). `HeapPages` lends no address and has no page tables (`unmap` is a no-op).

### drivers/gpu/cix/sky1-usbdp-phy/src/lib.rs
- none

### drivers/gpu/cix/sky1-usbdp-phy/src/tests.rs
- Host tests may block (`Sleepable::assume`).

### drivers/gpu/intel/drmn/src/card_tests.rs
- Host tests may block (`Sleepable::assume`); `HeapPages` lends no address (the default `page_ptr`), and has no page tables to unmap from.

### drivers/iommu/smmu/src/lib.rs
- none

### drivers/iommu/smmu/src/tests_dma.rs
- Host test arena: a leaked 64 MiB buffer; `DmaMemory` allocations are disjoint pages of it tracked by a bitmap; single-threaded. `bytes` and `fill` check the whole range against the arena.

### drivers/iommu/smmuv2/src/tests_dma.rs
- Host test arena: a leaked 1 MiB buffer; `DmaMemory` allocations are disjoint pages of it tracked by a bitmap, below `below`; each test has its own, used on one thread. `entry` reads aligned words checked against the arena, as the simulated unit walks tables.

### drivers/time/rx8803/src/lib.rs
- none

### drivers/time/rx8803/src/tests.rs
- Host tests may block (`Sleepable::assume`).

### drivers/usb/rts5453/src/lib.rs
- none

### drivers/usb/rts5453/src/tests.rs
- Host tests may block (`Sleepable::assume`).

### platform/cix/sky1/audss/src/tests.rs
- Host tests may block (`Sleepable::assume`).

### platform/cix/sky1/clk/src/lib.rs
- none

### platform/cix/sky1/clk/src/tests.rs
- Host tests may block (`Sleepable::assume`).

### platform/cix/sky1/reset/src/lib.rs
- none

### platform/cix/sky1/reset/src/tests.rs
- Host tests may block (`Sleepable::assume`).

## 10. Modules (`modules/`)

### modules/ktest-fs/src/fs.rs
- `Pager::fill`/`write_back` may sleep by the trait's contract: the VM calls them only in a thread, never under a spin lock, with interrupts masked, or from an interrupt. The `Sleepable` made is a local, used only for `data`'s sleeping lock.
- No thread holds that lock while a copy may fault on a page its pager must fill: the file system asks for copies that do not fault (`no_fault_io`).

### modules/ktest-spl/src/context.rs
- The C test is run once, and its unload once after a run that passed (the flag is taken down by the first).
- The low-memory hook is deregistered, which waits for the page daemon, before load returns.

### modules/fusefs/src/file/data.rs
- `page_out` and `fetch` are reached only through `Pager::write_back` and `fill`, which run in thread context with no spin lock, preemption-disabling lock or map lock held: page fault, page cache, laundry thread, syncer, `fsync`, unmount, reclaim. The page daemon never writes these pages.
- `size` and `stamp`, read under the object's spin lock, only load atomics.
- Pages that a program may have mapped are reached by copies only; a slice is made only of a fresh page nobody else knows.
- Offsets and lengths from the daemon are untrusted: checked before they are kept, and summed with saturation.

### modules/fusefs/src/kernel.rs
- The `extern` block's signatures are those of `kernel/src/exports.rs` and `kernel/src/fs/kfile.rs`, written by hand on both sides of one build; a handle's pointer type differs (`*const ()` for `*const File`), its value does not. The items declared `safe` touch only what they are lent.
- `cred` takes over the count that `abyss_current_cred` holds for its caller.
- `with_device` closes its handle once, after the last use. The file is open while `f` looks its session up, so the address that names the session cannot meanwhile become another's.

### modules/pf/src/context.rs
- The five kernel functions are declared with their signatures in `kernel/src/exports.rs`; the three declared safe touch only a lent slice or read the calling process's settings.
- A user address stays a number the kernel checks; the buffer beside it is lent to that call alone.
- Unload takes the ways in away first (`/dev/pf`, the netlink family), stops each stack's filter, and waits until only its own list holds it (freeing what is due), so no packet is inside and no hook's list awaits freeing.
- `wait` is reached only from `/dev/pf` ioctls and netlink requests, in threads (asynchronous transfer threads too) that hold no spin lock and are in no epoch; the purge thread never waits for a turn. Whoever has a turn asks for no other and touches no user memory.
- Unload goes on only after every request has left; the `net.pf` settings go before the kernel waits for sysctl calls under way (`drain_handlers`), and only then is the module unmapped.
- Registering the netlink family is the last load step that can fail, and only the family can start a filter.

### modules/zfs/spl/src/fmt.rs
- The `va_list` holds what the format says; `%s` is read no further than its NUL or precision.
- An unknown conversion takes no argument, so later ones would be misread (no OpenZFS format is known to have one).

### modules/zfs/spl/src/kstat.rs
- A statistic is one block of the ledger (`kstat_t` first, its mutex after), freed with the sizes it was made with; offsets agree with `os_layer.c`'s asserts, as do the `Kstat` layout and the named record's size and value offset.
- Every caller that changes `ks_data` or `ks_data_size` uses a virtual statistic, whose data is not freed here. A statistic's nodes are removed, under the tree's write lock, before its data is freed or it is deleted.
- No reference to the statistic is live across `ks_update`, which writes it. There is no default `ks_update`; a timer statistic panics (no caller).

### modules/zfs/spl/src/lock.rs
- The C storage is at least as large as the lock in it (asserted on both sides). A caller may sleep.
- Destroying waits for late unlocks and woken waiters; whoever signals a condition variable another may destroy holds its mutex.
- A debug build's read-hold table keeps the hold of a lock another thread releases, and may then panic a later reader. An exiting thread's holds are dropped. The lock-order witness does not record these locks.

### modules/zfs/spl/src/mem.rs
- A free gives the allocation's size (a debug build checks it for blocks below page alignment). `malloc` keeps the size in a header. `kmem_cache_free(null)` does nothing.
- `allocate` and `release` use the same size and alignment.
- A size near `isize::MAX` panics instead of returning null. `kmem_strfree` takes the size from `strlen`, so a string made with an interior NUL would be freed with the wrong layout.
- The pool of kept large blocks: a kept block is a whole heap block of its layout, at least a page, on one list at most, its first word the next pointer; `take` rewrites the debug header and zeroes for `KM_ZERO`. Count and cap are checked under the pool's lock; nothing allocates or frees with it held. `close_pool` (module stop) keeps nothing, and the drain runs after the module's threads are gone.

### modules/zfs/spl/src/misc.rs
- A buffer is zeroed before it is a slice. `utsname` is a constant C only reads.

### modules/zfs/spl/src/print.rs
- C's strings are NUL-terminated and live for the call. Output is made whole before it is copied out, bounded by the caller's size.
- Formatting allocates, so printing where a thread may not wait can panic when memory is short.

### modules/zfs/spl/src/procfs.rs
- The lock and list are made inside C's `procfs_list_t`; records are appended under the caller's lock; node offset and size are asserted in `os_layer.c`. Installing a list leaves `pl_private`, which the C sets before and reads in its clear callbacks.

### modules/zfs/spl/src/queue.rs
- Each `unsafe fn` requires its entry valid and on the named list, under the list owner's lock. `Entry` is as large as C's `taskq_ent_t`.

### modules/zfs/spl/src/stubs.rs
- A stub is only called or has its address taken, and never returns.
- Each variable is at least as large and aligned as the C type of that name; nothing else in the module defines these names, and Rust reads none.
- `set_cpus` runs at load before any C that reads the count (`hz` starts at 1000): OpenZFS divides by both.
- `vdev_disk_ops` is `const` in C; zeroed it would match an empty vdev type, so it is defined with the disk vdev.

### modules/zfs/spl/src/taskq.rs
- A queue's state is reached only under its lock. A task's words are read before the lock is dropped, so it may queue itself again. `taskq_empty_ent` reads one word through the pointer (a worker may be writing the entry). `taskq_wait_id` frees a delayed task not yet due, under the lock.
- A `TQ_SLEEP` dispatch waits when memory is short. Each worker removes itself from its queue's list.
- A queue is freed once its workers have left it. Nothing waits on or cancels in a queue being destroyed, and C passes no null queue.
- Known: a task that queues itself with a delay while its queue is destroyed leaks its entry; a worker still holds `&Taskq` past its last use while `destroy` frees the queue.

### modules/zfs/spl/src/thread.rs
- A thread's start is freed before its function runs. `kpreempt_disable`/`enable` are paired by the C.
- A thread stays listed until its thread-specific data's destructors have run (so a join cannot return first). `tsd_destroy` takes the key's pointer.
- Known: `tsd_destroy` does not wait for a destructor running in another thread's exit; if `stop` gives up on threads still running, their destructors never run.

### modules/zfs/spl/src/time.rs
- A `timestruc_t` C passes is written, not read.

### modules/zfs/spl/src/uio.rs
- `struct uio` and `zfs_uio_t` have every member at the C's offset, asserted in `os_layer.c`, here and in `zpl/sys.rs`.
- A `UIO_USERSPACE` `struct uio` is always the ZPL's: `uio_abyss` is a live `Transfer` for the call that made it, and the C keeps none past it.
- A user-space move clamps to the residual, then moves residual and offset by exactly what the transfer reports; a short copy answers `EFAULT` keeping what moved; an empty move returns at once, a null transfer is `EFAULT`; a null vector array with no vectors and a null base on skip are guarded.
- `zfs_uiocopy` copies through a private copy of the vectors. Copies stay within the residual count.

### modules/zfs/spl/src/va.rs
- Callers pass exactly `pairs` pairs of an `int` and a `long`; both sides are in `va_check.c`. A `VaList` passed in is valid for the call.

### modules/zfs/src/context.rs
- `modules/zfs/c/va_check.c` defines `zfs_abyss_va_check` as `int (void)`, touching only its locals; Rust and C agree on `va_list` layout and passing, and the call checks it.
- ZFS starts and stops around the porting layer in `zfs_modevent`'s order; a start that failed is not stopped again.
- The unload's busy check (`busy()`: mounted file systems or volume providers) is not atomic against new users.

### modules/zfs/src/os/abd.rs
- `abd_t` is read through two words at asserted offsets and the union's offset and size the C hands over, so debug and release builds both fit.
- The sizes a structure and its pages are freed with are recomputed from flags, size and offset and agree with allocation on every path. The zero buffer's pages are not freed one by one.

### modules/zfs/src/os/arc.rs
- The page daemon's hook does nothing until the cache has finished starting (a flag); `arc_fini` deregisters it first, which waits for the daemon to leave.
- The hook asks the C how far the cache is over target and waits in bounded steps, ending when nothing more goes, so the daemon and the eviction thread (which may allocate) cannot wait on each other forever.

### modules/zfs/src/os/control.rs
- A `zfs_cmd_t` is a zeroed heap block of C's `sizeof`, filled by `copyin`, copied out whatever the call answered, freed once on every path.
- Each open's state is made once and destroyed once, at close or at the node's revocation. `Send`/`Sync` rest on OpenZFS's own locking, as in FreeBSD.
- The legacy interface version is not checked, as in FreeBSD without legacy support.

### modules/zfs/src/os/create.rs
- The transaction, object set and handles are the C's, live for the call; layouts read are asserted in `os_layer.c`.
- `Template` holds pointers into caller values and buffers: `new` is `unsafe`, and `add` ties each value's lifetime to it, so the C reads them while they live.
- `sa_bulk_attr_t` is one Rust type for both users, its size asserted.

### modules/zfs/src/os/cred.rs
- A `cred_t *` is a credential's address, counted by the kernel. A call holds a count across the handler and clears the thread's value before giving it back; calls do not nest. The superuser's credential lasts forever. The accessors rely on the C holding a count, as in FreeBSD.
- `current_has` and `deleg_allows` take a count and give it back on every path; `dsl_deleg_access` is declared as in `dsl_deleg.h` and gets a NUL-terminated copy of the dataset name (an interior NUL would truncate it).

### modules/zfs/src/os/crypto.rs
- A cipher session is a `Box` made once by `abyss_aead_new` and freed once by `abyss_aead_free`. Vectors are readable and writable for their lengths, which are checked to sum to `aad + data + 16` before any slice is made; `iovcnt` is checked before a slice of `iov`; a zero-length write-back is skipped; a tag mismatch writes nothing back.
- The `crypto` crate has `forbid(unsafe_code)`.
- Not wiped: the by-value copies of the HMAC state on the stack in `Mac::finish`, and the ciphers' expanded key schedules. CCM's limit is 2^24 - 1 bytes with a 12-byte nonce, so ZFS's record size must stay below it.

### modules/zfs/src/os/disk.rs
- `vd` is a live `vdev_t` through each vdev operation. `vdev_tsd` is null or the open's `Box<Open>`, which only `detach` takes (from close or the vdev's freeing), with no I/O to come. `vdev_op_fini` detaches a disk a reopen kept whose open never came.
- `vd` outlives the claim's watcher and the vdev's thread: `detach` gives the claim up first (waiting for a watcher call), then waits for the thread.
- A zio lives until `zfs_abyss_zio_done`, called once; one slot holds it, and a slot's buffer is one thread's at a time, within the zio's size. The thread consumes the one `Arc` made for it; `detach` returns only when no completion holds the queue.
- `vdev_path` is copied before it can be freed; a successful label read returns a whole label.
- Two claims of one owner on a disk and its partition do not both hold; a read-only disk is not opened to write; data is not copied under a spin lock.
- The `cred_t *` of `zfs_abyss_disk_open` is taken and not read; prototypes match `vdev_open_func_t`.

### modules/zfs/src/os/file.rs
- A `zfs_file_t *` is a kernel handle; the C gives buffers of the stated length and writable result pointers. The `cred_t *` of `zfs_file_open` is taken and not read; prototypes match `zfs_file.h`.

### modules/zfs/src/os/params.rs
- The records are the section between the linker's bounds, read as `struct zfs_param`; each variable is accessed as an atomic of its record's width, a string's as `char *`. Nodes are removed, and writers waited for, before ZFS stops.

### modules/zfs/src/os/params/setters.rs
- A handler's signature is `SYSCTL_HANDLER_ARGS`; `sysctl_handle_string` bounds and terminates what it copies; C variables are declared with their widths. A buffer the C writes is passed as writable.
- `arc.min` set before the cache is made is not written back as zero. A longer write than the number takes its first bytes, as `sysctl_handle_int` does.

### modules/zfs/src/os/refused.rs
- Each symbol is defined once and is compatible with the C declaration; no stub reads its arguments, and each return type is the prototype's (dropping arguments is sound in both architectures' C convention). `zfsvfs_update_fromname`'s two names are non-null C strings.
- Stubs with outputs (`zio_crypt_decode_params_bp`, `zio_crypt_decode_mac_bp`, `zio_crypt_decode_mac_zil`) zero them.
- Refusals must not be reachable as panics: `dmu_recv_begin`, `dmu_send` and `dmu_send_obj` are wrapped to refuse raw streams before a `VERIFY` on a refusing function.

### modules/zfs/src/os/root.rs
- The label buffer is at least C's `vdev_phys_t` size, which the C reads only as bytes; the pool name is NUL-terminated; the C frees its nvlists on every path.

### modules/zfs/src/os/sha2.rs
- The C gives eight state words and whole blocks apart from each other; a block is read as bytes at any alignment. Names and signatures are OpenZFS's for its assembly; every load checks results against FIPS 180's.

### modules/zfs/src/os/spa.rs
- Only exported names and calls into the kernel and porting layer; no pointer is read.

### modules/zfs/src/os/stack.rs
- A debug build paints the calling thread's stack below every live frame, 512 bytes under a local, which the call's frames are assumed to fit in (not checked in the disassembly); an interrupt has returned before the next write.

### modules/zfs/src/os/system.rs
- Calls into volume start and stop and object type registration, once per load. `zfs_init`/`zfs_fini` also start and stop the pruner.

### modules/zfs/src/os/unmounted.rs
- Each symbol is defined once in the link and matches the C's declaration; an out pointer is written only as the C contract says.

### modules/zfs/src/os/user.rs
- A user address stays a number the kernel checks. `copyinstr` zeroes its destination before making a slice. Kernel-to-kernel copies are chosen by a flag only the kernel sets.

### modules/zfs/src/os/zlib.rs
- `Stream` is zlib's `z_stream` on LP64 (asserted in Rust and `os_layer.c`); a stream is not moved between initializer and end (zlib keeps its address).
- `zcalloc` gives 16-byte alignment and keeps the exact size in its header for `zcfree`; null on failure or above the allocator's limit; `zcfree(null)` does nothing.
- Lengths fit zlib's 32-bit counts or the call is refused. Every successful initializer reaches its end; `*dest_len` is written only on success; return codes are `spl_zlib.c`'s.

### modules/zfs/src/os/zvol.rs
- A `Provider` is made by `abyss_zvol_provider_new`, owned by the volume's `zvol_state_os`, withdrawn (`abyss_zvol_provider_withdraw`: the disk goes and calls inside end) and then freed once (`abyss_zvol_provider_remove`), only after every deferred task counted in `zso_busy` has ended (withdraw, wait, clear and free).
- A `Request` is a `Box` leaked to C and taken back once by `abyss_zvol_request_done`; the data pointer is the Rust side's until then.
- `Queues::zv` is the volume's address; the disk's gate guarantees no queue call after withdrawal.
- `zvol_abyss_closed` dispatches with `TQ_NOSLEEP` (its caller may not sleep); a failed dispatch loses the close, so the volume stays open until its next request or hold.
- `zvol_os_rename_minor` drops `zv_state_lock` around the provider rename; a racing destroy is assumed excluded by dataset locking. A rename between a volume's insertion and its provider's setting skips the provider.

### modules/zfs/src/zpl/acl.rs
- `zfs_zaccess`, `zfs_zaccess_rwx` and `access` take a live znode and `Cred`, which is the porting layer's `cred_t*`.
- The stored list is read as a slice of exactly the size reported, freed with that size; every field read is bounds-checked, so a damaged list ends the walk. The C refuses (`EIO`) more than 1024 entries. Only version 1 is read in the FUID form. A `mode_t` is 16 bits.
- The list slot's lock is never held across a sleeping call; a losing reader's list is dropped after the lock. The kept list is let go wherever FreeBSD replaces `z_acl_cached`.
- `zaccess_delete`, `sticky_remove_access` and `zaccess_rename` follow their FreeBSD counterparts; credentials and znodes are live for the call.

### modules/zfs/src/zpl/aclset.rs
- `zfs_aclset_common` writes the list inline (at most `ZFS_ACE_SPACE`, checked) or to its own object; the locator hands back the encoded list in one piece, `Locate` living across the update. A stored version other than the FUID form's is kept as version 0.
- `VSecAttr` mirrors `vsecattr_t`; `vsec_2_aclp` reads at most `MAX_ACL_ENTRIES` entries of at most `sizeof (ace_object_t)`, unaligned. Replay records sit in `zil_replay`'s buffer.
- `zfs_setacl` follows FreeBSD's order; the transaction is aborted only before assignment and committed after; `fuidp` domains are freed on every path. `AclIds` frees its domains once; `ids_create` frees them on early return.
- `chmod_setattr`/`chown_setattr` follow their C counterparts.

### modules/zfs/src/zpl/aclvop.rs
- `zfs_getacl` allocates `max(size, 1)` bytes and records it in `vsa_aclentsz`; `get` frees exactly that once and reads at most `min(count * 12, vsa_aclentsz)` in whole entries.
- Entries from the pool are checked (count in `1..=ACL_MAX_ENTRIES`, known type) before use, `EINVAL` otherwise. `aces_from_acl` writes every byte of each 12-byte entry; the buffer outlives `zfs_setsecattr`. `KM_SLEEP` is the shim's value.

### modules/zfs/src/zpl/ctldir.rs
- A `Ctl` lives in a vnode of the mount whose `Zfs` frees the `zfsvfs_t` only after the mount is gone, so its pointers are valid; every entry point holds `Entered` while reading them. A snapshot mounted by a lookup holds the covered vnode, which holds an `Arc<Mount>` of the parent.
- `Namespace::mount` refuses (`EBUSY`) a covered vnode whose mount is being unmounted, both under the mount list's lock. `load` refuses an inode that is not the canonical `CTL` form.
- A snapshot's vnode keeps the name it was loaded with, so a name-cache hit after a rename may mount the old name.

### modules/zfs/src/zpl/dir.rs
- `zfs_create`, `zfs_mkdir`, `zfs_symlink`, `zfs_link`, `zfs_make_xattrdir` have FreeBSD's prototypes and order; record types, object types, attribute indices and timestamp states are asserted in `os_layer.c`.
- Attribute lists given to `sa_replace_all_by_template`/`sa_bulk_update` point at locals or identifiers that live until the call returns. Znodes are reached through raw places while C writes them.
- Every exit of `mknode` after the object is allocated frees it (and handle and znode) in the same transaction. A create's optional attributes are copied before any reference to the `vattr_t`.

### modules/zfs/src/zpl/fs.rs
- The `zfsvfs_t` lives as long as its mount's `Zfs`; `end` (teardown, objset pointer cleared under its lock, disown) runs once, at unmount or at drop. A mount the VFS could not attach is force-unmounted, or ended by drop.
- `zfs_vfs_ref` runs under the objset's user-pointer lock, which the unmount takes to clear the pointer before the `Flags` go; `Flags::hold` and `begin_going` are a sequentially consistent pair, so no hold survives into teardown.
- `Entered` holds the teardown lock as a reader for an operation and fails once unmounted; `load_guard` enters for a vnode load before the VFS's load lock is taken and is dropped after it.
- `no_fault_io` (`MNTK_NO_IOPF`): every read and write reaches the file system through `io_fault`.
- `vnode_ioctl` takes the vnode lock itself (`Mount::vnode_ioctl`'s contract); `project_ioctl` may sleep in `dmu_tx_assign` there.
- `handle` and `by_object` read a znode's members with its vnode locked and live; `by_handle`'s caller keeps the mount busy, and the mount of a snapshot it goes on to is kept busy by itself. A handle's numbers come from a program: the object number is at most 48 bits, so it is never a control directory's inode, and the C's `zfs_zget` path checks that it is a file's.
- `Zfs::set_read_only`/`make_writable` need a mounted `zfsvfs_t` owning its objset; an objset has no enforced read-only flag, and writes are gated by the mount flags, `spa_writeable` and `z_issnap`. The incompatible encryption version is checked on the way to read-write.

### modules/zfs/src/zpl/prune.rs
- `arc_add_prune_callback`/`remove` match `arc.c`; the callback is registered at `zfs_init` and removed at `zfs_fini`, which waits for a prune under way.
- It runs on the cache's prune task queue (a thread that may sleep), takes the prune mutex (level 335) before any vnode lock (340), with no spin or preemption lock across `Mount::prune`. Reclaim calling `arc_prune_async` only queues.
- Known: `renamed` makes a strong reference of each mount on the transaction sync thread; if an unmount drops the last other one meanwhile, teardown runs there and waits for a sync.

### modules/zfs/src/zpl/rename.rs
- `zfs_rename` has FreeBSD's prototype; `TX_RENAME` and flags are asserted.
- The node operation runs with both directories and files locked by the VFS, under the mount's rename lock when the directories differ, which keeps the tree's shape still for `rename_check`.
- `rename_check` climbs by `zfs_zget` uses, never locks or takes a caller-locked vnode, is bounded by a path's depth (`ELOOP`), and releases every use on the release queue. Name lookups run entered, left before the rename enters again.

### modules/zfs/src/zpl/setattr.rs
- `zfs_setattr`/`zfs_space` have FreeBSD's prototypes; `XoptAttr`/`XVattr` mirrors and record types and flags are asserted on both sides.
- A caller's `vattr_t` is read as `xvattr_t` only with `AT_XVATTR`; `fix` sets the return map's self-pointer before every hand-off, and the mirror does not move after.
- Bulk attributes point at locals outliving `sa_bulk_update` or at fields of the held znode, through raw pointers; the vector is not read after a push.
- `attrzp` is held from `zfs_zget` to `zrele` on every path; the transaction is aborted before assignment and committed after. Both ACLs are read before the transaction. Directory entries are checked to be one 64-bit integer (`ENXIO`). `Ranged` unlocks on drop, after `pager_setsize`; `extend` before the commit.
- The vnode is write-locked, so `z_acl_cached` is one thread's; after `sa_add_projid` the caller frees the list. `project_ioctl` checks the 28-byte argument before indexing.
- The C's `zfs_acl_node_read` rejects (`EIO`) an on-disk size over 1024 entries, or over the inline field with no external object.

### modules/zfs/src/zpl/sys.rs
- Every mirrored structure (`zfsvfs_t`, `znode_t`, `zfs_locked_range_t`, `dmu_object_info_t`, `sa_bulk_attr_t`, placeholder vnode and mount, `struct uio`, `zfs_uio_t`, `vattr_t`, `xoptattr_t`, `xvattr_t`, `vsecattr_t`) has each member at the C's offset and size: `os_layer.c` asserts the numbers against the C declarations and `sys.rs` the same numbers of the mirrors, on both architectures. Unread members are opaque bytes of their size and alignment.
- `z_use_hold` is a C `boolean_t` at offset 288, asserted in C.
- `Bulk::of` reads the attribute table, made by `sa_setup` with `ZPL_END` entries before any znode exists.
- Every extern matches the C or spl prototype (`zfs_panic_recover` is variadic, called with three 64-bit numbers for three `%llu`; `krw_t`'s writer is 0). `Emit` matches.

### modules/zfs/src/zpl/unlink.rs
- `zfs_remove`/`zfs_rmdir` have FreeBSD's prototypes; record types, `Z*` flags and `ZFS_NO_OBJECT` are asserted.
- `link_destroy` reaches znodes through raw places; bulk places live until the update returns; link counts are clamped before lowering and directory counts wrap as C's.
- `rmnode` runs only from reclaim, on a znode nothing else reaches, the file system live; on failure the file stays in the unlinked set and the handle goes with the znode; the object is deleted under its hold, the box freed by its node. An unlinked file's dirty pages are not written back.
- ZAP walk callbacks get a pointer valid for the walk only and may remove entries.
- The drain runs without entering the file system: at mount before the mount is attached and before replay, and from the release queue, which unmount's teardown waits for.
- Freeing an attribute directory takes the teardown's inactive lock again, nested; teardown takes it for writing only after every vnode is reclaimed.

### modules/zfs/src/zpl/xattr.rs
- Every call admits, enters (`enter_verify`), then takes the file's attribute lock as writer; guards drop in reverse order, attribute files before their directory, inside the entry.
- `z_xattr_cached` is read and changed only under that lock; `zfs_sa_set_xattr` does not replace it, and a failed change frees it after clearing the field.
- The attribute directory is reached only through the file's `ZPL_XATTR` under that lock, which stands for the directory and file vnode locks that `dir::create`, `setattr::vop` and `unlink::remove` document.
- Nvlist values are copied out under the lock. The file itself, as the attribute `..`, is held by the caller's locked vnode, not by a reference of its own (a last drop would lock the vnode again).
- An attribute file's size from the pool is reserved fallibly (`ENOMEM`); a pool not writable is `EROFS`.

### modules/zfs/src/zpl/zfsvfs.rs
- `zfsvfs_create_impl` and `zfsvfs_free` have the whole `zfsvfs_t` to themselves (before publication, after its last user).
- Once property callbacks are registered they run on other threads, so no reference to the whole structure is made: members are read and written through the pointer (plain stores the C reads unlocked, as on FreeBSD). `zfs_resume_fs` makes a `&mut` only while callbacks are unregistered and the teardown locks are held.
- Callbacks reach the mount's flags through the placeholder mount's first word; they are unregistered (`dsl_prop_unregister_all` waits for running ones) before the `Flags` go. `zfs_resume_fs` registers them again with the mount's saved options.
- Every error path disowns the objset and frees the `zfsvfs_t` exactly once. `teardown(.., false)` returns `Ok` only with both teardown locks held for writing, and resume or end unlocks once.
- A null `z_sa_hdl` means a znode that could not be read again; every entry point checks it (`enter_verify`).
- `replay` runs from `Zfs::mounted` after the drain, on a writable pool, the mount the caller's alone; the read-only flag, `z_replay` and `z_use_namecache` are restored after. A log with a record this layer refuses is detected first (`zfs_abyss_zil_unreplayable`) and the mount refused, the log kept.
- `zfs_abyss_owned_objset` `VERIFY`s as FreeBSD's does.
- `report_left` reads a znode that stays on the list only under `z_znodes_lock`: a znode is freed after it left the list under that lock.

### modules/zfs/src/zpl/znode.rs
- `ZBox` is `repr(C)`, znode first and vnode next (`zbox()` and `vn_has_cached_data` recover it by offsets); one allocation that does not move, `z_vnode` and `v_data` pointing into it. Its object and ACL slots are written in place before use and dropped once in `free_box`.
- A znode is made under its object's hold with no other znode for the object, and freed (by the node's `Drop`) after its attribute handle is let go under the same hold and the teardown-inactive lock and it leaves the file system's list. The node is its only owner; the VFS drops a node only by reclaim, and every vnode is reclaimed before teardown, which waits for the list to empty.
- A made znode is marked under its object's hold after the transaction commits and taken by exactly one load; after marking, the creator reaches it only through the handle under the hold. `alloc` with a handle sets its user pointer and destroys it on failure.
- `zfs_zget` returns a znode only with a vnode use taken (before reading the znode's state, under the hold) or with the vnode exclusively locked by the caller; a doomed one is let go and retried; an unlinked one is `ENOENT`, and its use goes to the release queue, never dropped inside the C caller.
- Members other threads write are read in place (`rd!`), with no reference to the whole `zfsvfs_t` or znode.
- `ZPager`'s box pointer is good while a call is inside the pager: reclaim detaches (waiting for calls) before emptying the object slot, and never holds the slot's lock across the wait. Only reclaim drops a node.
- `mappedread` runs under `zfs_read`'s range lock, each piece within its page, through raw pointers. `Transfer`, `CUio` and `ZfsUio` are locals that outlive `zfs_read`; reads go through `io_fault`. Sizes from the pool are bounded (symlinks by `MAXPATHLEN`); a zero block size is `EIO`.
- A write's copies move at most the residual, with user faults taken without file system locks held.
- A put (`zfs_abyss_putpages`) takes the block range lock, then per page the slot lock only to clone the object reference; its page is allocated before the range lock and transaction. `vn_flush_cached_data` does nothing (the VFS pushes pages first; nesting an entry would deadlock an unmount).
- A file's stamp moves before any change to its bytes reaches its pages (`update_pages`, shrink, `pager_purge`); the VM compares it under the object's lock as a filled page goes in, and a stale fill yields and retries.
- `clone_range` is called with both vnodes locked (taken in turn, `locked_pair`); pieces are at most 1 GiB.
- `kernel_io`/`zfs_write_simple` use one kernel vector of the caller's buffer, alive across `zfs_read`/`zfs_write`.
