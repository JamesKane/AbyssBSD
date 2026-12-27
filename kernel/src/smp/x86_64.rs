// SPDX-License-Identifier: BSD-2-Clause
//! Starting CPUs with INIT and two start-up IPIs, through a trampoline page
//! below 1 MiB that all of them use, one after the other.
//!
//! Behavior reference: sys/x86/x86/mp_x86.c, sys/amd64/amd64/mp_machdep.c,
//! sys/x86/acpica/madt.c.

use alloc::alloc::{Layout, alloc_zeroed};
use alloc::boxed::Box;
use alloc::vec::Vec;

use hal::CpuId;

use super::Starter;
use crate::arch::{self, smp};

/// FreeBSD ignores CPUs with an ID above this (`madt_parse_cpu`). One that is
/// not there costs the wait for it and the CPUs after it.
const MAX_APIC_ID: u32 = 0x800;

/// INIT, SIPI, SIPI ([`Starter`]).
pub(crate) struct Machine;

impl Starter for Machine {
    /// By APIC ID, the boot CPU's core and package first. Firmware may
    /// describe a CPU by an APIC and by an x2APIC entry; and an ID the APIC
    /// cannot address would be cut to another CPU's (`madt_add_cpu`).
    fn in_number_order(ids: Vec<u64>, boot: u64) -> Vec<u64> {
        let boot = u32::try_from(boot).expect("an APIC ID");
        let mut apic: Vec<u32> = ids.iter().filter_map(|&i| u32::try_from(i).ok()).collect();
        apic.retain(|&id| {
            let reached = id <= arch::apic::max_id().min(MAX_APIC_ID);
            if !reached {
                kprintln!("smp: ignoring local APIC ID {id} (too high)");
            }
            reached
        });
        let (core_shift, package_shift) = crate::topology::apic_shifts();
        acpi_tables::cpu_order::freebsd_amd64_order(&mut apic, boot, core_shift, package_shift);
        apic.dedup();
        apic.into_iter().map(u64::from).collect()
    }

    unsafe fn start(cpu: CpuId, hw: u64, stack_top: u64) -> bool {
        /// The trampoline page and four table pages, below 1 MiB.
        static LOW: sync::Once<addr::PhysAddr> = sync::Once::new();
        if LOW.get().is_none() {
            let Some(low) = crate::mm::low_pages(5) else {
                kprintln!("smp: no free memory below 1 MiB for the trampoline");
                return false;
            };
            prepare_trampoline(low);
            let _ = LOW.set(low);
        }
        let Ok(apic) = u32::try_from(hw) else {
            return false;
        };
        let low = *LOW.get().expect("set above");
        let page = bootproto::layout::dmap(low).expect("low memory in the DMAP");
        // SAFETY: the per-CPU block is large, and made of integers, raw
        // pointers and arrays of them, of which all zeros are values.
        let block = unsafe { leak_zeroed::<arch::CpuBlock>() };
        crate::mm::isolation::add_cpu(arch::isolate::block(block));
        let start = Box::leak(Box::new(smp::ApStart { cpu: cpu.0, block }));
        let put = |off: usize, v: u64| {
            // SAFETY: the trampoline page is ours (reserved low memory, in the
            // DMAP); `off` is within its data area. No started CPU can still
            // read it: every earlier one checked in (the caller's contract), so
            // it runs on its own stack, past the trampoline.
            unsafe { ((page.get() + off as u64) as *mut u64).write_volatile(v) };
        };
        put(smp::DATA_STACK, stack_top);
        put(smp::DATA_ARG, core::ptr::from_mut(start) as u64);

        let vector = u8::try_from(low.get() >> 12).expect("below 1 MiB");
        // SAFETY: `apic` is a CPU that has not been started, so it runs no
        // kernel code, and `in_number_order`, which gave it, left out the IDs
        // above `max_id` (the caller's contract); and `vector` names the page the trampoline was
        // copied to above, identity mapped for the CPU's first instructions.
        unsafe {
            arch::apic::send_init(apic);
            crate::time::spin_ns(10_000_000);
            arch::apic::send_startup(apic, vector);
            crate::time::spin_ns(200_000);
            arch::apic::send_startup(apic, vector);
        }
        true
    }
}

/// A zeroed `T` on the heap, leaked: for per-CPU blocks too large to
/// build on a kernel stack.
///
/// # Safety
///
/// `T` is not zero-sized, and all-zero bytes are a valid value of it.
unsafe fn leak_zeroed<T>() -> &'static mut T {
    let layout = Layout::new::<T>();
    // SAFETY: `T` is not zero-sized (the caller's contract).
    let p = unsafe { alloc_zeroed(layout) }.cast::<T>();
    assert!(!p.is_null(), "out of memory for a per-CPU block");
    // SAFETY: freshly allocated, never freed, and zeroed, which is a
    // value of `T` by the caller's contract.
    unsafe { &mut *p }
}

/// Copies the trampoline to `low` and builds its temporary page table
/// (the trampoline page identity mapped, plus the kernel's upper half) in
/// the four pages after it.
fn prepare_trampoline(low: addr::PhysAddr) {
    let dmap = |pa: addr::PhysAddr| bootproto::layout::dmap(pa).expect("low memory").get();
    let page = dmap(low);
    let code = smp::trampoline();
    assert!(code.len() <= smp::DATA_GDT, "trampoline overlaps its data");
    // SAFETY: the five low pages are reserved for us and mapped in the
    // DMAP; we are the only CPU touching them until the SIPI.
    unsafe {
        core::ptr::write_bytes(page as *mut u8, 0, 5 * 4096);
        core::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len());
        let w64 = |off: usize, v: u64| ((page + off as u64) as *mut u64).write_volatile(v);
        let w32 = |off: usize, v: u32| ((page + off as u64) as *mut u32).write_unaligned(v);
        for (i, d) in smp::TRAMPOLINE_GDT.iter().enumerate() {
            w64(smp::DATA_GDT + 8 * i, *d);
        }
        let base = u32::try_from(low.get()).expect("low memory");
        // GDT pointer: 16-bit limit, 32-bit base.
        ((page + smp::DATA_GDT_PTR as u64) as *mut u16).write_volatile(31);
        w32(
            smp::DATA_GDT_PTR + 2,
            base + u32::try_from(smp::DATA_GDT).expect("small offset"),
        );
        for (operand, target) in smp::jump_patches() {
            w32(operand, base + u32::try_from(target).expect("small offset"));
        }

        // Tables: PML4 at +1 page, then PDPT, PD, PT.
        let table = |i: u64| low + i * 4096;
        let pml4 = dmap(table(1)) as *mut u64;
        let kernel = dmap(crate::mm::kernel_root()) as *const u64;
        for i in 256..512 {
            pml4.add(i).write(kernel.add(i).read());
        }
        // Present | writable for the identity path; the trampoline page
        // itself is a 4 KiB leaf.
        let link = |pa: addr::PhysAddr| pa.get() | 0b11;
        let idx = |shift: u32| usize::try_from((low.get() >> shift) & 0x1ff).expect("index");
        pml4.add(idx(39)).write(link(table(2)));
        (dmap(table(2)) as *mut u64)
            .add(idx(30))
            .write(link(table(3)));
        (dmap(table(3)) as *mut u64)
            .add(idx(21))
            .write(link(table(4)));
        (dmap(table(4)) as *mut u64).add(idx(12)).write(link(low));

        w64(smp::DATA_TEMP_CR3, table(1).get());
        w64(smp::DATA_KERNEL_CR3, crate::mm::kernel_root().get());
        w64(smp::DATA_ENTRY, smp::abyss_ap_entry64 as *const () as u64);
    }
}
