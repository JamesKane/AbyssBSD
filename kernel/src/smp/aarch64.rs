// SPDX-License-Identifier: BSD-2-Clause
//! Starting CPUs by asking the firmware (PSCI `CPU_ON`).
//!
//! Behavior reference: sys/arm64/arm64/mp_machdep.c, sys/dev/psci/psci.c.

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

use addr::VirtAddr;
use hal::CpuId;
use hal::mmu::Paging as _;

use super::Starter;
use crate::arch::{self, mmu::Mmu, smp};

/// PSCI ([`Starter`]).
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
        static IDENTITY: sync::Once<addr::PhysAddr> = sync::Once::new();
        let info = crate::boot::info();
        if IDENTITY.get().is_none() {
            let _ = IDENTITY.set(crate::mm::identity_table(
                info.kernel.phys,
                info.kernel.size,
            ));
        }
        let block = CPU_BLOCKS[cpu.index()].take();
        let start = Box::into_raw(Box::new(smp::ApStart { cpu: cpu.0, block }));
        let boot = Box::into_raw(Box::new(smp::ApBoot {
            kernel_root: crate::mm::kernel_root().get(),
            identity_root: IDENTITY.get().expect("set above").get(),
            stack_top,
            arg: start as u64,
        }));
        let boot_va = boot as usize;
        // The CPU reads this with its caches off.
        // SAFETY: the block just allocated, mapped.
        unsafe { Mmu::clean(boot_va as *const u8, size_of::<smp::ApBoot>()) };
        let boot_pa = bootproto::layout::dmap_to_phys(VirtAddr::new(boot_va as u64))
            .expect("heap in the DMAP");
        let entry = info.kernel.phys.get() + (smp::entry_point() - info.kernel.virt.get());
        // SAFETY: `entry` is the physical address of the start-up entry point
        // in the loaded image, and `boot_pa` that of the `ApBoot` above,
        // cleaned to the point of coherency and freed only if no CPU has it.
        let r = unsafe { smp::psci_cpu_on(psci_conduit(), hw, entry, boot_pa.get()) };
        if r != 0 {
            kprintln!("smp: PSCI CPU_ON for {hw:#x} failed: {r}");
            // SAFETY: the firmware refused, so no CPU was given any of the
            // three, and nothing here looks at them again.
            unsafe {
                CPU_BLOCKS[cpu.index()].give_back();
                drop(Box::from_raw(boot));
                drop(Box::from_raw(start));
            }
        }
        r == 0
    }
}

/// A started CPU's own block, in the kernel's image and not on the heap: the
/// exception entry from EL0 reads it before it has saved where it came from,
/// so a fault there cannot be tried again, and the direct map, where the
/// heap is, may be without an entry for a moment (`mmu::retry_fault`).
#[repr(align(128))]
struct BlockSlot {
    block: core::cell::UnsafeCell<arch::cpu::CpuBlock>,
    taken: AtomicBool,
}

// SAFETY: the block is reached only through the one reference `take` gives
// out.
unsafe impl Sync for BlockSlot {}

impl BlockSlot {
    #[allow(clippy::mut_from_ref, reason = "`taken` lets one caller have it")]
    fn take(&'static self) -> &'static mut arch::cpu::CpuBlock {
        assert!(
            !self.taken.swap(true, Ordering::AcqRel),
            "a CPU started twice"
        );
        // SAFETY: the only reference in use, as `taken` says.
        unsafe { &mut *self.block.get() }
    }

    /// Lets the next CPU given this number have the block.
    ///
    /// # Safety
    ///
    /// The reference `take` gave is not used any more: the CPU never ran.
    unsafe fn give_back(&self) {
        self.taken.store(false, Ordering::Release);
    }
}

static CPU_BLOCKS: [BlockSlot; hal::MAX_CPUS] = [const {
    BlockSlot {
        block: core::cell::UnsafeCell::new(arch::cpu::CpuBlock::new()),
        taken: AtomicBool::new(false),
    }
}; hal::MAX_CPUS];

/// How PSCI calls reach firmware: the FADT's `PSCI_USE_HVC`, else SMC.
pub(crate) fn psci_conduit() -> arch::smp::Conduit {
    crate::acpi::find(*b"FACP")
        .and_then(|t| acpi_tables::fadt::parse(&t).ok())
        .and_then(|f| f.arm_boot_arch())
        .map_or(arch::smp::Conduit::Smc, |a| {
            if a.psci_use_hvc() {
                arch::smp::Conduit::Hvc
            } else {
                arch::smp::Conduit::Smc
            }
        })
}
