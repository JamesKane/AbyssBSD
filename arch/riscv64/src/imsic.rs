// SPDX-License-Identifier: BSD-2-Clause
//! This CPU's interrupt file in the incoming message-signaled interrupt
//! controller (IMSIC; the RISC-V Advanced Interrupt Architecture, chapter 3).
//! A device, an interrupt router or another CPU interrupts this CPU by
//! writing an identity (1 to 2047) to a page of the file; what is pending,
//! enabled and next is reached through registers that only this CPU has.

use core::arch::asm;

/// `eidelivery`: whether the file interrupts the CPU.
const DELIVERY: u64 = 0x70;
/// `eithreshold`: identities at or above it do not interrupt; 0 for none.
const THRESHOLD: u64 = 0x72;
/// `eie0`: 64 enable bits in each even-numbered register.
const ENABLE: u64 = 0xc0;

/// Writes the interrupt file's register `which`.
fn write(which: u64, v: u64) {
    masked(|| {
        // SAFETY: `siselect` (0x150) and `sireg` (0x151) reach only this
        // CPU's interrupt file; interrupts are masked, so nothing selects
        // another register in between.
        unsafe {
            asm!("csrw 0x150, {}", "csrw 0x151, {}", in(reg) which, in(reg) v, options(nostack));
        }
    });
}

fn masked(f: impl FnOnce()) {
    let on = crate::cpu::save_disable_interrupts();
    f();
    if on {
        crate::cpu::enable_interrupts();
    }
}

/// Starts this CPU's file with every identity from 1 to `last`, the highest
/// it has, off, and the CPU's external and timer interrupts on.
pub fn init_cpu(last: u32) {
    write(DELIVERY, 0);
    for n in 0..=u64::from(last / 64) {
        write(ENABLE + 2 * n, 0);
    }
    write(THRESHOLD, 0);
    write(DELIVERY, 1);
    // SAFETY: the trap vector is in place; `sstatus.SIE` still decides.
    // STIE is bit 5, SEIE bit 9.
    unsafe { asm!("csrs sie, {}", in(reg) 1u64 << 5 | 1 << 9, options(nostack)) };
}

/// Lets `identity` interrupt this CPU, or stops it. One that arrives while
/// it is off stays pending.
pub fn set_enabled(identity: u32, on: bool) {
    let which = ENABLE + 2 * u64::from(identity / 64);
    let bit = 1u64 << (identity % 64);
    masked(|| {
        // SAFETY: as in `write`.
        unsafe {
            if on {
                asm!("csrw 0x150, {}", "csrs 0x151, {}", in(reg) which, in(reg) bit, options(nostack));
            } else {
                asm!("csrw 0x150, {}", "csrc 0x151, {}", in(reg) which, in(reg) bit, options(nostack));
            }
        }
    });
}

/// Takes the lowest identity that is pending and enabled, which is then no
/// longer pending.
#[must_use]
pub fn claim() -> Option<u32> {
    let v: u64;
    // The handler's loads come after the claim: with older ones, a message
    // sent between the two would be taken without what it announces.
    // SAFETY: `stopei` (0x15c) is this CPU's; any write to it claims what
    // the same instruction reads.
    unsafe {
        asm!("csrrw {}, 0x15c, zero", "fence iorw, iorw", out(reg) v, options(nostack));
    }
    u32::try_from(v >> 16 & 0x7ff).ok().filter(|&id| id != 0)
}
