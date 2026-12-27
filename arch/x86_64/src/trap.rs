// SPDX-License-Identifier: BSD-2-Clause
//! The IDT, trap entry stubs, and exception decoding.
//!
//! Every vector has a 16-byte stub that pushes a dummy error code (unless
//! the CPU pushed one), then the vector number, and jumps to a common path
//! that saves the general registers into a [`TrapFrame`] and calls
//! [`dispatch`]. A fault at an address listed in the fixup table resumes at
//! its fixup; everything else is reported to the kernel as fatal.

use core::arch::{asm, global_asm};
use core::fmt;

use crate::Racy;
use crate::gdt::{IST_DEBUG, IST_DOUBLE_FAULT, IST_MACHINE_CHECK, IST_NMI, KERNEL_CS};

/// Registers saved on trap entry, in stack order. The layout is shared with
/// the assembly below.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
#[allow(missing_docs)]
pub struct TrapFrame {
    pub r15: u64,
    pub r14: u64,
    pub r13: u64,
    pub r12: u64,
    pub r11: u64,
    pub r10: u64,
    pub r9: u64,
    pub r8: u64,
    pub rbp: u64,
    pub rdi: u64,
    pub rsi: u64,
    pub rdx: u64,
    pub rcx: u64,
    pub rbx: u64,
    pub rax: u64,
    pub vector: u64,
    pub error: u64,
    pub rip: u64,
    pub cs: u64,
    pub rflags: u64,
    pub rsp: u64,
    pub ss: u64,
}

/// `PSL_C`: a system call failed.
const RFLAGS_CARRY: u64 = 1;
/// `PSL_T`: trap after each instruction.
const RFLAGS_TRAP: u64 = 1 << 8;
/// `PSL_I`: interrupts enabled.
const RFLAGS_INTERRUPTS: u64 = 1 << 9;

impl hal::frame::UserFrame for TrapFrame {
    const REG_ARGS: usize = 6;
    const INDIRECT_REG_ARGS: usize = 5;
    const CAN_STEP: bool = true;
    const SIGRETURN_ENDS_CALL: bool = false;

    fn user(entry: u64, sp: u64, arg: u64) -> Self {
        Self {
            rdi: arg,
            rip: entry,
            cs: u64::from(crate::gdt::USER_CS),
            rflags: RFLAGS_INTERRUPTS,
            rsp: sp,
            ss: u64::from(crate::gdt::USER_DS),
            ..Self::default()
        }
    }

    #[inline]
    fn set_pc(&mut self, pc: u64) {
        self.rip = pc;
    }

    #[inline]
    fn sp(&self) -> u64 {
        self.rsp
    }

    #[inline(always)]
    fn call_number(&self) -> u64 {
        self.rax
    }

    #[inline(always)]
    fn reg_args(&self) -> [u64; hal::frame::MAX_ARGS] {
        [
            self.rdi, self.rsi, self.rdx, self.r10, self.r8, self.r9, 0, 0,
        ]
    }

    #[inline]
    fn indirect_call(&self) -> (u64, [u64; hal::frame::MAX_ARGS]) {
        (
            self.rdi,
            [self.rsi, self.rdx, self.r10, self.r8, self.r9, 0, 0, 0],
        )
    }

    /// Past the return address.
    #[inline]
    fn stack_args(&self) -> u64 {
        self.rsp.wrapping_add(8)
    }

    #[inline(always)]
    fn set_result(&mut self, value: u64) {
        self.rax = value;
        self.rflags &= !RFLAGS_CARRY;
    }

    #[inline]
    fn set_error(&mut self, number: u32) {
        self.rax = u64::from(number);
        self.rflags |= RFLAGS_CARRY;
    }

    #[inline]
    fn second_result(&self) -> u64 {
        self.rdx
    }

    #[inline]
    fn set_second_result(&mut self, value: u64) {
        self.rdx = value;
    }

    /// `syscall` is 2 bytes; `rax` still holds the number.
    #[inline]
    fn restart_call(&mut self) {
        self.rip = self.rip.wrapping_sub(2);
    }

    /// The child's second value is 1 (`x86_set_fork_retval`), and it does
    /// not take the step along (`copy_thread`).
    fn fork_child(&mut self) {
        self.rax = 0;
        self.rdx = 1;
        self.rflags &= !(RFLAGS_CARRY | RFLAGS_TRAP);
    }

    /// A zero return address ends the unwinding.
    fn start_thread(&mut self, entry: u64, arg: u64, top: u64) -> Option<u64> {
        self.rbp = 0;
        self.rsp = top.wrapping_sub(8);
        self.rip = entry;
        self.rdi = arg;
        Some(self.rsp)
    }

    /// It is the FS base.
    #[inline]
    fn set_thread_pointer(&mut self, _: u64) {}

    fn set_step(&mut self, on: bool) -> bool {
        let was = self.rflags & RFLAGS_TRAP != 0;
        if on {
            self.rflags |= RFLAGS_TRAP;
        } else {
            self.rflags &= !RFLAGS_TRAP;
        }
        on && !was
    }

    /// All of it is in the frame's flags.
    #[inline(always)]
    fn sync_step(&self) {}
}

global_asm!(
    r#"
    .section .text.trap, "ax"

    .macro abyss_save
    push rax
    push rbx
    push rcx
    push rdx
    push rsi
    push rdi
    push rbp
    push r8
    push r9
    push r10
    push r11
    push r12
    push r13
    push r14
    push r15
    .endm

    .macro abyss_restore
    pop r15
    pop r14
    pop r13
    pop r12
    pop r11
    pop r10
    pop r9
    pop r8
    pop rbp
    pop rdi
    pop rsi
    pop rdx
    pop rcx
    pop rbx
    pop rax
    .endm

    .macro abyss_vectors paranoid, debug, common
    .set vector, 0
    .rept 256
    .balign 16
    .if vector == 8 || (vector >= 10 && vector <= 14) || vector == 17 || vector == 21 || vector == 29 || vector == 30
    .else
    push 0
    .endif
    push vector
    .if vector == 2 || vector == 8 || vector == 18
    jmp \paranoid
    .elseif vector == 1
    jmp \debug
    .else
    jmp \common
    .endif
    .set vector, vector + 1
    .endr
    .endm

    .balign 16
    .global abyss_trap_vectors
abyss_trap_vectors:
    abyss_vectors abyss_trap_paranoid, abyss_trap_debug, abyss_trap_common

    /*
     * NMI, double fault, machine check: they can arrive anywhere, even
     * between `syscall` and its `swapgs`, so in kernel mode the privilege
     * level does not say which GS is live. Nor does the base's value say
     * whose it is: user mode sets its own with `wrgsbase`, to any
     * address. So each of these vectors' stacks holds this CPU's kernel
     * GS base above its top (`gdt::load`; FreeBSD keeps its per-CPU
     * pointer there the same way, `nmi_stack`), and the live base is
     * compared with it. From user mode the user's GS is live whatever
     * its value. These have no error code of their own (a double fault's
     * is 0); the slot records whether to swap back.
     *
     * The stack here: rdx, rcx, rax, the vector, the error code, and the
     * five words the CPU pushed below the word that holds the base.
     */
abyss_trap_paranoid:
    push rax
    push rcx
    push rdx
    test byte ptr [rsp + 48], 3
    jnz 5f
    mov ecx, {gs_base}
    rdmsr
    shl rdx, 32
    or rax, rdx
    cmp rax, [rsp + 80]
    mov eax, 0
    je 1f
5:  swapgs
    mov eax, 1
1:  mov [rsp + 32], rax
    pop rdx
    pop rcx
    pop rax
    jmp abyss_trap_saved

    /*
     * The debug exception. A `mov ss` or `pop ss` delays it by one
     * instruction, so a `syscall` right behind one takes it at the entry
     * point, in kernel mode, on the user's stack pointer and GS. It has
     * its own stack (IST) for that, and from kernel mode it is handled
     * as the paranoid vectors are. From user mode (a single step, or a
     * breakpoint a debugger set) the frame moves to the thread's kernel
     * stack, where the trap goes on as any trap from user mode does: it
     * may sleep there, for the debugger's stop. rax is kept below the
     * frame while it moves.
     */
abyss_trap_debug:
    test byte ptr [rsp + 24], 3
    jz abyss_trap_paranoid
    swapgs
    mov gs:[{scratch}], rsp
    mov rsp, gs:[{kstack}]
    mov [rsp - 64], rax
    mov rax, gs:[{scratch}]
    push qword ptr [rax + 48]
    push qword ptr [rax + 40]
    push qword ptr [rax + 32]
    push qword ptr [rax + 24]
    push qword ptr [rax + 16]
    push qword ptr [rax + 8]
    push qword ptr [rax]
    mov rax, [rsp - 8]
    jmp abyss_trap_saved

abyss_trap_common:
    /* From user mode: switch to the kernel's GS. */
    test byte ptr [rsp + 24], 3
    jnz 7f
    /*
     * From the `iretq` below, which could not load the user frame it was
     * given (a return address that is no address, from `sigreturn`, a
     * new thread's entry, or a `syscall` at the very top of user memory):
     * the user's GS is live already, in kernel mode. Back to the
     * kernel's; `dispatch` makes this the user's trap (FreeBSD's
     * `doreti_iret_fault`).
     */
    push rax
    lea rax, [rip + abyss_iretq]
    cmp rax, [rsp + 24]
    jne 6f
    mov rax, [rsp + 48]
    test byte ptr [rax + 8], 3
    jz 6f
    pop rax
7:  swapgs
    jmp abyss_trap_saved
6:  pop rax
abyss_trap_saved:
    abyss_save
    mov rdi, rsp
    cld
    /*
     * A trap inside the copy routines' window (`stac`) must not run its
     * handler, nor a thread it switches to, with the kernel free to touch
     * user pages (FreeBSD clears `PSL_AC` on every entry). `iretq` puts
     * the interrupted code's flag back.
     */
    cmp byte ptr [rip + {smap}], 0
    je 8f
    clac
8:  call {dispatch}
    .global abyss_trap_exit
abyss_trap_exit:
    abyss_restore
    /* The paranoid vectors swap back if they swapped. */
    cmp qword ptr [rsp], 2
    je 3f
    cmp qword ptr [rsp], 8
    je 3f
    cmp qword ptr [rsp], 18
    je 3f
    /* A debug exception from kernel mode came in as the paranoid ones do. */
    cmp qword ptr [rsp], 1
    jne 9f
    test byte ptr [rsp + 24], 3
    jz 3f
    /* Back to user mode: the user's GS. */
9:
    test byte ptr [rsp + 24], 3
    jz 2f
    cmp byte ptr [rip + {isolated}], 0
    jne abyss_isolated_exit
    swapgs
2:  add rsp, 16
    .global abyss_iretq
abyss_iretq:
    iretq
3:  cmp qword ptr [rsp + 8], 0
    je 2b
    swapgs
    jmp 2b

    /*
     * `syscall`: rcx = user rip, r11 = user rflags, interrupts masked by
     * SFMASK. Builds the same frame a trap from user mode does.
     */
    .global abyss_syscall_entry
abyss_syscall_entry:
    swapgs
    mov gs:[{scratch}], rsp
    mov rsp, gs:[{kstack}]
    push {user_ds}
    push qword ptr gs:[{scratch}]
    push r11
    push {user_cs}
    push rcx
    push 0
    push {syscall_vector}
    abyss_save
    mov rdi, rsp
    cld
    call {syscall_dispatch}
    /* A frame `sysret` cannot restore takes the trap path. */
    test eax, eax
    jnz abyss_trap_exit
    abyss_restore
    add rsp, 16
    /* rip, cs, rflags, rsp, ss */
    mov rcx, [rsp]
    mov r11, [rsp + 16]
    mov rsp, [rsp + 24]
    swapgs
    sysretq

    /*
     * The same with page table isolation (`isolate`): user mode runs on
     * tables with no kernel memory but this section, the IDT and each
     * CPU's block (its GS data, GDT, TSS, and the stacks the CPU switches
     * to by itself). Every way in loads the kernel's tables before it
     * touches anything else, and every way out leaves them last.
     */
    .balign 16
    .global abyss_isolated_vectors
abyss_isolated_vectors:
    abyss_vectors abyss_isolated_paranoid, abyss_isolated_debug, abyss_isolated_common

    /* To the tables of the next entry, whose first load may flush. */
    .macro abyss_user_tables
    mov gs:[{scratch}], rax
    mov rax, gs:[{user_next}]
    mov cr3, rax
    mov rax, gs:[{user_keep}]
    mov gs:[{user_next}], rax
    mov rax, gs:[{scratch}]
    .endm

abyss_isolated_debug:
    test byte ptr [rsp + 24], 3
    jz abyss_isolated_paranoid
    jmp 7f

    /*
     * From user mode the CPU is on its block's entry stack: the frame
     * moves to the thread's kernel stack. So it does from an `iretq`
     * that could not return to user mode: the one below, or for an NMI
     * the one all others use. That one's own frame, still on the entry or
     * interrupt stack, `dispatch` reads first of all.
     */
abyss_isolated_common:
    test byte ptr [rsp + 24], 3
    jnz 7f
    push rax
    lea rax, [rip + abyss_isolated_iretq]
    cmp rax, [rsp + 24]
    je 4f
    lea rax, [rip + abyss_iretq]
    cmp rax, [rsp + 24]
    jne 3f
    mov rax, [rsp + 48]
    test byte ptr [rax + 8], 3
    jnz 4f
3:  pop rax
    jmp abyss_trap_saved
4:  pop rax
7:  swapgs
    push rax
    mov rax, gs:[{kernel_tables}]
    mov cr3, rax
    mov rax, rsp
    mov rsp, gs:[{kstack}]
    push qword ptr [rax + 56]
    push qword ptr [rax + 48]
    push qword ptr [rax + 40]
    push qword ptr [rax + 32]
    push qword ptr [rax + 24]
    push qword ptr [rax + 16]
    push qword ptr [rax + 8]
    mov rax, [rax]
    jmp abyss_trap_saved

    /*
     * As `abyss_trap_paranoid`, and either tables may be loaded: what was
     * is kept in r12 meanwhile, and put back.
     */
abyss_isolated_paranoid:
    push rax
    push rcx
    push rdx
    test byte ptr [rsp + 48], 3
    jnz 5f
    mov ecx, {gs_base}
    rdmsr
    shl rdx, 32
    or rax, rdx
    cmp rax, [rsp + 80]
    mov eax, 0
    je 1f
5:  swapgs
    mov eax, 1
1:  mov [rsp + 32], rax
    pop rdx
    pop rcx
    pop rax
    abyss_save
    mov r12, cr3
    mov rax, gs:[{kernel_tables}]
    mov cr3, rax
    mov rdi, rsp
    cld
    cmp byte ptr [rip + {smap}], 0
    je 8f
    clac
8:  call {dispatch}
    mov cr3, r12
    jmp abyss_trap_exit

    /* The registers are the user's; the frame leaves the thread's stack. */
abyss_isolated_exit:
    mov gs:[{scratch}], rax
    mov rax, gs:[{entry_stack}]
    add rsp, 16
    pop qword ptr [rax - 40]
    pop qword ptr [rax - 32]
    pop qword ptr [rax - 24]
    pop qword ptr [rax - 16]
    pop qword ptr [rax - 8]
    lea rsp, [rax - 40]
    mov rax, gs:[{scratch}]
    abyss_user_tables
    swapgs
    .global abyss_isolated_iretq
abyss_isolated_iretq:
    iretq

    .balign 16
    .global abyss_isolated_syscall_entry
abyss_isolated_syscall_entry:
    swapgs
    mov gs:[{scratch}], rsp
    mov rsp, gs:[{kernel_tables}]
    mov cr3, rsp
    mov rsp, gs:[{kstack}]
    push {user_ds}
    push qword ptr gs:[{scratch}]
    push r11
    push {user_cs}
    push rcx
    push 0
    push {syscall_vector}
    abyss_save
    mov rdi, rsp
    cld
    call {syscall_dispatch}
    test eax, eax
    jnz abyss_trap_exit
    abyss_restore
    add rsp, 16
    mov rcx, [rsp]
    mov r11, [rsp + 16]
    mov rsp, [rsp + 24]
    abyss_user_tables
    swapgs
    sysretq
    "#,
    dispatch = sym dispatch,
    syscall_dispatch = sym syscall_dispatch,
    gs_base = const crate::cpu::MSR_GS_BASE,
    smap = sym crate::user::SMAP,
    scratch = const crate::gdt::SCRATCH_OFFSET,
    kstack = const crate::gdt::KSTACK_OFFSET,
    isolated = sym crate::isolate::ON,
    kernel_tables = const crate::gdt::KERNEL_TABLES_OFFSET,
    user_next = const crate::gdt::USER_NEXT_OFFSET,
    user_keep = const crate::gdt::USER_KEEP_OFFSET,
    entry_stack = const crate::gdt::ENTRY_STACK_OFFSET,
    user_ds = const crate::gdt::USER_DS,
    user_cs = const crate::gdt::USER_CS,
    syscall_vector = const SYSCALL_VECTOR,
);

/// The `vector` a frame built by `syscall` entry carries.
pub const SYSCALL_VECTOR: u64 = 256;

unsafe extern "C" {
    static abyss_trap_vectors: [[u8; 16]; 256];
    static abyss_isolated_vectors: [[u8; 16]; 256];
}

/// One interrupt gate.
#[repr(C)]
#[derive(Clone, Copy)]
struct Gate {
    offset_low: u16,
    selector: u16,
    ist: u8,
    attributes: u8,
    offset_mid: u16,
    offset_high: u32,
    reserved: u32,
}

const EMPTY_GATE: Gate = Gate {
    offset_low: 0,
    selector: 0,
    ist: 0,
    attributes: 0,
    offset_mid: 0,
    offset_high: 0,
    reserved: 0,
};

// Written on the boot CPU before interrupts and other CPUs, by
// `init_boot_cpu` and `use_isolated_vectors`; read only by the CPU.
static IDT: Racy<Idt> = Racy::new(Idt([EMPTY_GATE; 256]));

/// A page of its own: user mode's tables map it under isolation.
#[repr(C, align(4096))]
struct Idt([Gate; 256]);

/// The IDT's address and size, for those tables.
pub(crate) fn idt_span() -> (u64, u64) {
    (IDT.get() as u64, size_of::<Idt>() as u64)
}

/// Fills and loads the IDT.
///
/// # Safety
///
/// Call once, on the boot CPU, after the GDT and TSS are loaded.
pub(crate) unsafe fn init_boot_cpu() {
    // SAFETY: per the caller's contract; the stubs are in our image.
    unsafe {
        fill(&raw const abyss_trap_vectors);
        load_idt();
    }
}

/// Points the IDT at the entry code for page table isolation.
///
/// # Safety
///
/// On the boot CPU before any other starts, with interrupts masked, and
/// this CPU's block ready for that code (`isolate::init_cpu`).
pub(crate) unsafe fn use_isolated_vectors() {
    let (old, new) = (
        &raw const abyss_trap_vectors,
        &raw const abyss_isolated_vectors,
    );
    // An NMI can come meanwhile. Either stub serves it now, and its gate
    // names one or the other: only the lowest part of the address differs.
    assert_eq!(old as u64 >> 16, new as u64 >> 16);
    assert_eq!(old as u64 >> 16, (new as u64 + 4095) >> 16);
    // SAFETY: per the caller's contract, and as above.
    unsafe { fill(new) };
}

/// # Safety
///
/// `vectors` are entry stubs that work now, and nothing uses the IDT
/// meanwhile, or its stubs do too and differ from them only in the lowest
/// 16 bits of their addresses.
unsafe fn fill(vectors: *const [[u8; 16]; 256]) {
    let idt = IDT.get();
    // SAFETY: per the caller's contract.
    unsafe {
        for (v, gate) in (*idt).0.iter_mut().enumerate() {
            let target = (&raw const (*vectors)[v]) as u64;
            let ist = match v {
                1 => IST_DEBUG,
                2 => IST_NMI,
                8 => IST_DOUBLE_FAULT,
                18 => IST_MACHINE_CHECK,
                _ => 0,
            };
            let [b0, b1, b2, b3, b4, b5, b6, b7] = target.to_le_bytes();
            *gate = Gate {
                offset_low: u16::from_le_bytes([b0, b1]),
                selector: KERNEL_CS,
                ist,
                // Present, 64-bit interrupt gate (interrupts off), DPL 0;
                // `int3` and `into` may come from user mode (DPL 3,
                // FreeBSD's `SEL_UPL` for `IDT_BP` and `IDT_OF`).
                attributes: if matches!(v, 3 | 4) { 0xee } else { 0x8e },
                offset_mid: u16::from_le_bytes([b2, b3]),
                offset_high: u32::from_le_bytes([b4, b5, b6, b7]),
                reserved: 0,
            };
        }
    }
}

/// Loads the (shared) IDT on this CPU.
///
/// # Safety
///
/// [`init_boot_cpu`] must have filled the IDT.
pub(crate) unsafe fn load_idt() {
    #[repr(C, packed)]
    struct Pointer {
        limit: u16,
        base: u64,
    }
    let ptr = Pointer {
        limit: crate::to_u16(size_of::<[Gate; 256]>() - 1),
        base: IDT.get() as u64,
    };
    // SAFETY: the IDT is filled and static.
    unsafe { asm!("lidt [{}]", in(reg) &raw const ptr, options(nostack)) };
}

/// An external or local-APIC interrupt, for the kernel's handler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Interrupt {
    /// The IDT vector (32 or above).
    pub vector: u8,
    /// Where it interrupted, its frame pointer, and whether that was
    /// user mode.
    pub pc: u64,
    pub fp: u64,
    pub from_user: bool,
}

/// Called from the common stub with interrupts disabled.
extern "C" fn dispatch(frame: &mut TrapFrame) {
    handle(frame);
    // Back to user mode: the kernel's last word, except after the
    // paranoid vectors, which may have interrupted anything.
    if frame.cs & 3 != 0 && !matches!(frame.vector, 2 | 8 | 18) {
        // SAFETY: defined by the kernel through `kernel_hooks!`. The trap
        // exit restores the whole frame, so a rewrite needs nothing more.
        let _ = unsafe { crate::abyss_user_return(frame) };
    }
}

/// The kernel's handler for #NM (`DeviceNotAvailable`): loads the running
/// thread's FP/SIMD state and returns whether it did (0 until set).
static NM_HANDLER: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// Sets the handler for #NM, which FreeBSD calls `fpudna`: with CR0.TS set
/// for a thread whose FP/SIMD registers are not loaded, its first such
/// instruction traps here, from user mode or the kernel.
pub(crate) fn set_device_not_available(handler: fn() -> bool) {
    NM_HANDLER.store(handler as usize, core::sync::atomic::Ordering::Release);
}

fn device_not_available() -> bool {
    let h = NM_HANDLER.load(core::sync::atomic::Ordering::Acquire);
    if h == 0 {
        return false;
    }
    // SAFETY: stored from a `fn() -> bool` by `set_device_not_available`.
    let handler = unsafe { core::mem::transmute::<usize, fn() -> bool>(h) };
    handler()
}

unsafe extern "C" {
    /// The `iretq` that returns from every trap.
    fn abyss_iretq();
    /// The one that returns to user mode under page table isolation.
    fn abyss_isolated_iretq();
}

fn handle(frame: &mut TrapFrame) {
    if frame.vector == 7 && device_not_available() {
        return;
    }
    if let Ok(vector) = u8::try_from(frame.vector)
        && vector >= 32
    {
        // SAFETY: defined by the kernel through `kernel_hooks!`.
        unsafe {
            crate::abyss_interrupt(Interrupt {
                vector,
                pc: frame.rip,
                fp: frame.rbp,
                from_user: frame.cs & 3 != 0,
            });
        }
        return;
    }
    let trap = Trap::decode(frame);
    // The processor never clears `DR6`: read and clear it for every debug exception.
    let dr6 = if frame.vector == 1 {
        crate::user::take_dr6()
    } else {
        0
    };
    if frame.cs & 3 == 0
        && (frame.rip == abyss_iretq as *const () as u64
            || frame.rip == abyss_isolated_iretq as *const () as u64)
        && !matches!(trap, Trap::Nmi)
    {
        // The return to user mode faulted on the frame it was given: the
        // registers are the user's already, and the frame is where the
        // stack pointer was. This is that frame's trap, taken as if in
        // user mode at the address it could not return to (the entry
        // code has put the kernel's GS back).
        // SAFETY: the stack pointer at `iretq` points at the five words
        // it pops, on this thread's kernel stack, above this frame, or
        // under isolation on this CPU's entry stack or (from an NMI) an
        // interrupt stack. Nothing uses those before interrupts are
        // enabled but one more NMI in the latter case: it would replace
        // the words with others as valid to read, and this be fatal as a
        // kernel fault.
        let failed = unsafe { (frame.rsp as *const [u64; 5]).read() };
        if failed[1] & 3 != 0 {
            [frame.rip, frame.cs, frame.rflags, frame.rsp, frame.ss] = failed;
        }
    }
    let user = frame.cs & 3 != 0;
    if !user && trap == Trap::Debug && dr6 & 0xf != 0 && crate::user::debug_armed() {
        // A watchpoint on a user address, hit by the kernel's own access (a system call copying
        // to a buffer the debugger watches), or deferred to the `syscall` entry point by a
        // `mov ss` (which is why this vector has a stack of its own): FreeBSD's
        // `user_dbreg_trap` ignores these. The kernel sets no breakpoints of its own, so a
        // hit with none armed is a fault, reported below.
        return;
    }
    if trap == Trap::Nmi {
        let report = TrapReport {
            frame: *frame,
            trap,
            cr3: crate::cpu::cr3(),
            user_gs: false,
            dr6: 0,
        };
        // A second NMI inside this one (see `nmi_enter`) is dropped: the
        // first one's report is still being written.
        // SAFETY: the NMI handler, before and after everything in it
        // that can fault.
        if unsafe { crate::gdt::nmi_enter() } {
            // SAFETY: defined by the kernel through `kernel_hooks!`.
            unsafe { crate::abyss_nmi(&report) };
            // SAFETY: as above.
            unsafe { crate::gdt::nmi_leave() };
        }
        return;
    }
    let fixup = (!user).then(|| crate::fixup::lookup(frame.rip)).flatten();
    if let Trap::PageFault { address, cause } = trap {
        if !user && cause.fetch && address == frame.rip {
            // The kernel jumped to code it may not run. `probe_exec`'s
            // call left its return address on the stack: drop it and
            // resume at its fixup.
            // SAFETY: a trap from kernel mode in long mode saves the
            // interrupted stack pointer, which pointed at the return
            // address the `call` had just pushed on a kernel stack; a
            // corrupt one fails the lookup at worst after a nested fault
            // that is fatal as this one would have been.
            let ret = unsafe { (frame.rsp as *const u64).read() };
            if let Some(fixup) = crate::fixup::exec_fixup(ret) {
                frame.rip = fixup;
                frame.rsp += 8;
                return;
            }
        }
        let fault = hal::PageFault {
            address,
            access: if cause.fetch {
                hal::FaultAccess::Execute
            } else if cause.write {
                hal::FaultAccess::Write
            } else {
                hal::FaultAccess::Read
            },
            user,
            in_copy: fixup.is_some() && !crate::fixup::is_probe(frame.rip),
            interrupts_enabled: frame.rflags & (1 << 9) != 0,
        };
        // SAFETY: defined by the kernel through `kernel_hooks!`.
        if unsafe { crate::abyss_page_fault(&fault) } {
            return;
        }
    }
    // The kernel gets no ordinary alignment checks (they are user mode's):
    // this one is a locked access across two cache lines, where the machine
    // traps those (split-lock detection). Only the compare-and-swaps on
    // user memory have a fixup; any other is fatal.
    if matches!(
        trap,
        Trap::PageFault { .. } | Trap::GeneralProtection { .. } | Trap::AlignmentCheck
    ) && let Some(fixup) = fixup
    {
        frame.rip = fixup;
        return;
    }
    let mut report = TrapReport {
        frame: *frame,
        trap,
        cr3: crate::cpu::cr3(),
        user_gs: false,
        dr6,
    };
    if user {
        // SAFETY: defined by the kernel through `kernel_hooks!`.
        unsafe { crate::abyss_user_trap(&report, frame) };
        return;
    }
    // A kernel-mode trap should run on the kernel's GS; if it does not (a
    // bug on a user-mode boundary), fix it so the report can be printed,
    // and say so.
    // SAFETY: reading GS_BASE; kernel bases are upper-half addresses.
    if unsafe { crate::cpu::rdmsr(crate::cpu::MSR_GS_BASE) } >> 63 == 0 {
        // SAFETY: GS holds a user base, so the kernel's is the swapped
        // one; nothing returns to the trapped code.
        unsafe { asm!("swapgs", options(nostack)) };
        report.user_gs = true;
    }
    // SAFETY: defined by the kernel through `kernel_hooks!`.
    unsafe { crate::abyss_fatal_trap(&report) }
}

/// Called from the `syscall` entry with interrupts masked. Returns nonzero
/// if the frame must go back through `iretq` rather than `sysret`.
extern "C" fn syscall_dispatch(frame: &mut TrapFrame) -> u64 {
    // SAFETY: defined by the kernel through `kernel_hooks!`.
    unsafe { crate::abyss_syscall(frame) };
    // SAFETY: as above.
    let rewritten = unsafe { crate::abyss_user_return(frame) };
    // `sysret` loads rcx and r11 from rip and rflags (a rewritten frame,
    // such as a signal handler's, may set them), and faults in kernel
    // mode on a non-canonical rip (so would run the fault on the user's
    // stack).
    let plain = !rewritten
        && frame.rip < crate::user::USER_END
        && frame.cs == u64::from(crate::gdt::USER_CS)
        && frame.ss == u64::from(crate::gdt::USER_DS);
    u64::from(!plain)
}

/// How a page fault happened (the error code).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageFaultCause {
    /// The page was present (a protection violation).
    pub present: bool,
    /// A write.
    pub write: bool,
    /// From user mode.
    pub user: bool,
    /// An instruction fetch.
    pub fetch: bool,
    /// A reserved bit was set in a table entry.
    pub reserved_bit: bool,
}

/// A decoded trap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum Trap {
    DivideError,
    Debug,
    Nmi,
    Breakpoint,
    Overflow,
    BoundRange,
    InvalidOpcode,
    DeviceNotAvailable,
    DoubleFault,
    InvalidTss { selector: u64 },
    SegmentNotPresent { selector: u64 },
    StackFault { selector: u64 },
    GeneralProtection { selector: u64 },
    PageFault { address: u64, cause: PageFaultCause },
    X87,
    AlignmentCheck,
    MachineCheck,
    Simd,
    Virtualization,
    ControlProtection { code: u64 },
    Reserved(u8),
    Interrupt(u8),
}

impl Trap {
    fn decode(f: &TrapFrame) -> Self {
        let e = f.error;
        match f.vector {
            0 => Self::DivideError,
            1 => Self::Debug,
            2 => Self::Nmi,
            3 => Self::Breakpoint,
            4 => Self::Overflow,
            5 => Self::BoundRange,
            6 => Self::InvalidOpcode,
            7 => Self::DeviceNotAvailable,
            8 => Self::DoubleFault,
            10 => Self::InvalidTss { selector: e },
            11 => Self::SegmentNotPresent { selector: e },
            12 => Self::StackFault { selector: e },
            13 => Self::GeneralProtection { selector: e },
            14 => Self::PageFault {
                address: crate::cpu::cr2(),
                cause: PageFaultCause {
                    present: e & 1 != 0,
                    write: e & 2 != 0,
                    user: e & 4 != 0,
                    reserved_bit: e & 8 != 0,
                    fetch: e & 16 != 0,
                },
            },
            16 => Self::X87,
            17 => Self::AlignmentCheck,
            18 => Self::MachineCheck,
            19 => Self::Simd,
            20 => Self::Virtualization,
            21 => Self::ControlProtection { code: e },
            v => {
                let v = u8::try_from(v).unwrap_or(u8::MAX);
                if v < 32 {
                    Self::Reserved(v)
                } else {
                    Self::Interrupt(v)
                }
            }
        }
    }
}

impl fmt::Display for Trap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::PageFault { address, cause } => write!(
                f,
                "page fault at {address:#018x}: {} {} in {} mode{}",
                if cause.present {
                    "protection violation on"
                } else {
                    "unmapped"
                },
                if cause.fetch {
                    "instruction fetch"
                } else if cause.write {
                    "write"
                } else {
                    "read"
                },
                if cause.user { "user" } else { "kernel" },
                if cause.reserved_bit {
                    " (reserved bit set)"
                } else {
                    ""
                },
            ),
            Self::GeneralProtection { selector } => {
                write!(f, "general protection fault (selector {selector:#x})")
            }
            other => write!(f, "{other:?}"),
        }
    }
}

/// Everything known about a fatal trap, for the kernel to report.
#[derive(Clone, Copy, Debug)]
pub struct TrapReport {
    /// The saved registers.
    pub frame: TrapFrame,
    /// What happened.
    pub trap: Trap,
    /// The page-table root the handler ran on (under page table isolation the
    /// kernel's, whichever was loaded when the trap came).
    pub cr3: u64,
    /// The trap came from kernel mode but GS held the user's base (a bug
    /// on a user-mode boundary); the handler swapped it back.
    pub user_gs: bool,
    /// `DR6` as the debug exception (vector 1) found it, which the handler cleared: the
    /// breakpoint or watchpoint that hit (bits 0 to 3) and a finished single step (bit 14).
    pub dr6: u64,
}

impl TrapReport {
    /// The interrupted instruction.
    pub fn pc(&self) -> u64 {
        self.frame.rip
    }

    /// The interrupted code's frame pointer, for a backtrace.
    pub fn frame_pointer(&self) -> u64 {
        self.frame.rbp
    }
}

impl fmt::Display for TrapReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let r = &self.frame;
        writeln!(
            f,
            "trap {}: {} (error {:#x}) on cpu {}",
            r.vector,
            self.trap,
            r.error,
            crate::gdt::cpu_id()
        )?;
        if self.user_gs {
            writeln!(f, "  (in kernel mode with the user's GS)")?;
        }
        let regs = [
            ("rax", r.rax),
            ("rbx", r.rbx),
            ("rcx", r.rcx),
            ("rdx", r.rdx),
            ("rsi", r.rsi),
            ("rdi", r.rdi),
            ("rbp", r.rbp),
            ("rsp", r.rsp),
            ("r8", r.r8),
            ("r9", r.r9),
            ("r10", r.r10),
            ("r11", r.r11),
            ("r12", r.r12),
            ("r13", r.r13),
            ("r14", r.r14),
            ("r15", r.r15),
            ("rip", r.rip),
            ("rflags", r.rflags),
            ("cs", r.cs),
            ("ss", r.ss),
            ("cr3", self.cr3),
        ];
        for row in regs.chunks(3) {
            for (name, v) in row {
                write!(f, "  {name:>6} {v:#018x}")?;
            }
            writeln!(f)?;
        }
        Ok(())
    }
}
