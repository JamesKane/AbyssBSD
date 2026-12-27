// SPDX-License-Identifier: BSD-2-Clause
//! Starting CPUs by asking the firmware (SBI's `hart_start`).
//!
//! Behavior reference: sys/riscv/riscv/mp_machdep.c.

use alloc::boxed::Box;
use alloc::vec::Vec;

use addr::VirtAddr;
use hal::CpuId;

use super::Starter;
use crate::arch::{self, smp};

/// SBI ([`Starter`]).
pub(crate) struct Machine;

impl Starter for Machine {
    /// In the MADT's.
    fn in_number_order(ids: Vec<u64>, _: u64) -> Vec<u64> {
        let mut once = Vec::with_capacity(ids.len());
        for id in ids {
            if !once.contains(&id) {
                once.push(id);
            }
        }
        once
    }

    unsafe fn start(cpu: CpuId, hw: u64, stack_top: u64) -> bool {
        let info = crate::boot::info();
        let block = Box::into_raw(Box::new(arch::cpu::CpuBlock::new()));
        let start = Box::into_raw(Box::new(smp::ApStart { cpu: cpu.0, block }));
        let boot = Box::into_raw(Box::new(smp::ApBoot {
            satp: arch::mmu::satp(crate::mm::kernel_root()),
            stack_top,
            arg: start as u64,
        }));
        let entry = info.kernel.phys.get() + (smp::entry_point() - info.kernel.virt.get());
        let boot_pa =
            bootproto::layout::dmap_to_phys(VirtAddr::new(boot as u64)).expect("heap in the DMAP");
        // `hart_start` makes the three blocks visible to the CPU, which
        // itself sees to it that it fetches the kernel's code.
        // SAFETY: `entry` is the physical address of the start-up entry point
        // in the loaded image, and `boot_pa` that of the `ApBoot` above, freed
        // only if no CPU has it.
        let r = unsafe { arch::sbi::hart_start(hw, entry, boot_pa.get()) };
        let Err(e) = r else { return true };
        kprintln!("smp: SBI hart_start for {hw} failed: {}", e.0);
        // Not supported, a bad argument, a bad address, or running already:
        // refused. After any other error the CPU may still come.
        let refused = matches!(e.0, -2 | -3 | -5 | -6);
        if refused {
            // SAFETY: the firmware refused, so no CPU was given any of the
            // three, and nothing here looks at them again.
            unsafe {
                drop(Box::from_raw(boot));
                drop(Box::from_raw(start));
                drop(Box::from_raw(block));
            }
        }
        !refused
    }
}
