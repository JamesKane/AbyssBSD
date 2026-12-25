// SPDX-License-Identifier: BSD-2-Clause
//! The registers a user thread entered the kernel with, and goes back
//! with: what the kernel's system call, process and debugger code needs of
//! an architecture's trap frame (docs/kernel/isa-seam.md §5, contract 2).
//!
//! Each `arch/<isa>` crate implements [`UserFrame`] on its `trap::TrapFrame`.
//! The registers themselves are named only by code that belongs to one
//! architecture: signal frames, `struct reg`, the emulated instructions.
//! Nothing here has a default that could be wrong for a new architecture:
//! it has to answer.
//!
//! Behavior reference: `cpu_fetch_syscall_args` (sys/<isa>/<isa>/trap.c),
//! `cpu_set_syscall_retval`, `cpu_fork`, `cpu_copy_thread` and
//! `cpu_set_upcall` (vm_machdep.c), `ptrace_single_step`.

/// The most arguments a system call takes.
pub const MAX_ARGS: usize = 8;

/// A frame made by an entry from user mode, or to go there for the first
/// time ([`Self::user`]).
pub trait UserFrame: Copy + Default {
    /// How many of a system call's arguments are in registers; the rest are
    /// words at [`Self::stack_args`].
    const REG_ARGS: usize;

    /// The same for `syscall(2)` and `__syscall(2)`, whose first argument is
    /// the call's real number.
    const INDIRECT_REG_ARGS: usize;

    /// Whether [`Self::set_step`] can. The kernel does not build where it
    /// cannot yet: `PT_STEP` would have to fail (riscv's
    /// `ptrace_single_step` returns `EOPNOTSUPP`).
    const CAN_STEP: bool;

    /// Whether `sigreturn` leaves the thread in no system call, which its
    /// return then reports to a tracer (`td_sa.code = -1`; arm64's does).
    const SIGRETURN_ENDS_CALL: bool;

    /// A frame that starts user code at `entry` with stack `sp` and `arg` as
    /// its first argument: interrupts on, every other register zero, no
    /// single step.
    #[must_use]
    fn user(entry: u64, sp: u64, arg: u64) -> Self;

    /// Goes on at `pc`.
    fn set_pc(&mut self, pc: u64);

    /// The user stack pointer.
    fn sp(&self) -> u64;

    /// The number in the system call's number register. This and the
    /// arguments hold until a result or an error is set, which may take the
    /// same registers.
    fn call_number(&self) -> u64;

    /// The first [`Self::REG_ARGS`] arguments; the rest are 0.
    fn reg_args(&self) -> [u64; MAX_ARGS];

    /// For an indirect call: the real number, and the first
    /// [`Self::INDIRECT_REG_ARGS`] arguments after it; the rest are 0.
    fn indirect_call(&self) -> (u64, [u64; MAX_ARGS]);

    /// Where the arguments that are not in registers are, a word each.
    /// Never read where all are in registers.
    fn stack_args(&self) -> u64;

    /// The system call succeeded with `value`. The second result register
    /// becomes what FreeBSD starts `td_retval[1]` as: amd64 leaves it
    /// alone, the others clear it.
    fn set_result(&mut self, value: u64);

    /// The system call failed with error `number`. The second result
    /// register stays.
    fn set_error(&mut self, number: u32);

    /// The second result register (`td_retval[1]`).
    fn second_result(&self) -> u64;

    /// Sets the second result register. [`Self::set_result`] may clear it,
    /// so a value that is to be seen is set after.
    fn set_second_result(&mut self, value: u64);

    /// Backs up to the system call instruction, for the call to be made
    /// again (`ERESTART`): the number and the arguments are as they were.
    /// The entry left the frame past that instruction (RISC-V's CPU does
    /// not: its trap code adds the 4 first).
    fn restart_call(&mut self);

    /// Makes a copy of a parent's frame its forked child's: the call
    /// returns 0 there, with the second value libc expects of a child. The
    /// parent's single step does not come along.
    fn fork_child(&mut self);

    /// Makes a copy of its creator's frame a new thread's, which starts in
    /// `entry(arg)` at `top`, the 16-byte aligned end of its stack, with
    /// nothing above it to unwind to. The caller stores a zero word at the
    /// address this returns, if any (a return address).
    #[must_use]
    fn start_thread(&mut self, entry: u64, arg: u64, top: u64) -> Option<u64>;

    /// Makes `base` the thread pointer of the new thread this frame is for,
    /// if that is a register of the frame (RISC-V's `tp`, which points 16
    /// bytes past it: `TP_OFFSET`). It is not on the others, where
    /// `hal::user::set_tls` sets it as the thread starts, and which leave
    /// the frame alone; that and `tls` then do nothing on RISC-V.
    fn set_thread_pointer(&mut self, base: u64);

    /// Turns single stepping (a debugger's, of user code) on or off. On, the
    /// thread traps after its next instruction, a system call too. Whether
    /// it does so again after that differs (amd64's flag stays set, arm64's
    /// step is over), so whoever wants one step turns it off at the trap,
    /// and whoever wants another turns it on again.
    ///
    /// Returns whether this armed it: false if the next instruction was to
    /// be stepped already.
    fn set_step(&mut self, on: bool) -> bool;

    /// The last thing before this frame goes back to user mode, on this
    /// CPU with interrupts masked: whatever of [`Self::set_step`] is the
    /// CPU's state and not the frame's.
    fn sync_step(&self);
}
