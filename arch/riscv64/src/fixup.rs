// SPDX-License-Identifier: BSD-2-Clause
//! Kernel accesses that may fault: a table of (instruction, fixup) address
//! pairs, consulted by the trap handler before it calls a fault fatal.

use core::arch::global_asm;

global_asm!(
    r#"
    .section .text.abyss_probe, "ax"
    /* a0 = address; value in a0, 1 in a1 if it faulted. */
    .global abyss_probe_read_u64
abyss_probe_read_u64:
    .global abyss_probe_read_fault
abyss_probe_read_fault:
1:  ld a0, 0(a0)
    li a1, 0
    ret
2:  li a0, 0
    li a1, 1
    ret

    /*
     * a0 = address to call. The code there returns, or cannot be fetched;
     * then the fault is at its address, with `ra` naming this call.
     */
    .global abyss_probe_exec
abyss_probe_exec:
    addi sp, sp, -16
    sd ra, 8(sp)
    sd s0, 0(sp)
    addi s0, sp, 16
    jalr a0
3:  li a0, 0
    j 5f
4:  li a0, 1
5:  ld ra, 8(sp)
    ld s0, 0(sp)
    addi sp, sp, 16
    ret

    .pushsection abyss_extable, "aw"
    .balign 8
    .quad 1b, 2b
    .quad 3b, 4b
    .popsection
    "#
);

/// The probe's result, in `a0` and `a1`.
#[repr(C)]
struct Probe {
    value: u64,
    faulted: u64,
}

unsafe extern "C" {
    fn abyss_probe_read_u64(addr: u64) -> Probe;
    fn abyss_probe_exec(addr: u64) -> u64;
    static abyss_probe_read_fault: u8;
}

/// One entry of the table.
#[repr(C)]
#[derive(Clone, Copy)]
struct Entry {
    fault: u64,
    fixup: u64,
}

unsafe extern "C" {
    static __start_abyss_extable: Entry;
    static __stop_abyss_extable: Entry;
}

/// Where to go on if the instruction at `pc` may fault.
pub(crate) fn lookup(pc: u64) -> Option<u64> {
    let start = &raw const __start_abyss_extable;
    let stop = &raw const __stop_abyss_extable;
    let len = (stop as usize - start as usize) / size_of::<Entry>();
    // SAFETY: the linker script brackets the section, an array of entries
    // relocated by the loader and never written after.
    let entries = unsafe { core::slice::from_raw_parts(start, len) };
    entries.iter().find(|e| e.fault == pc).map(|e| e.fixup)
}

/// Whether `pc` is [`probe_read`]'s load, whose faults are never the VM's to
/// resolve.
pub(crate) fn is_probe(pc: u64) -> bool {
    pc == (&raw const abyss_probe_read_fault) as u64
}

/// Where to go on if the code called from before `link` could not be fetched.
pub(crate) fn exec_fixup(link: u64) -> Option<u64> {
    lookup(link)
}

/// Calls the code at `addr`, or reports that it may not be executed.
///
/// # Safety
///
/// What `addr` names, if it is executable, must be a function without
/// arguments that is safe to call.
pub unsafe fn probe_exec(addr: u64) -> Result<(), Fault> {
    // SAFETY: per the contract; a fetch that faults is fixed up.
    let faulted = unsafe { abyss_probe_exec(addr) };
    if faulted == 0 { Ok(()) } else { Err(Fault) }
}

/// The access faulted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault;

/// Reads the word at `addr`, which may not be mapped.
///
/// # Safety
///
/// `addr` must not be a device register whose read has an effect.
pub unsafe fn probe_read(addr: u64) -> Result<u64, Fault> {
    if !addr.is_multiple_of(8) {
        return Err(Fault);
    }
    // SAFETY: a fault is fixed up; the caller vouches for the rest.
    let p = unsafe { abyss_probe_read_u64(addr) };
    if p.faulted == 0 {
        Ok(p.value)
    } else {
        Err(Fault)
    }
}
