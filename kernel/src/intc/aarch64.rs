// SPDX-License-Identifier: BSD-2-Clause
//! The GIC, version 3: the distributor routing to the boot CPU, and one
//! redistributor per CPU; the virtual timer's PPI comes from the GTDT.

use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use acpi_tables::madt::MadtEntry;
use addr::PhysAddr;
use hal::{CpuId, MAX_CPUS};

use super::{Controller, Ids, Ipi, Source, hw_id, read_madt, set_hw_id};
use crate::arch::{self, gic};

const RESCHED_SGI: u8 = 0;
const CALL_SGI: u8 = 1;

/// The GIC ([`Controller`]).
pub(crate) struct Machine;

impl Controller for Machine {
    /// SGIs and PPIs; then SPIs, and the LPIs the ITS hands out.
    const IDS: Ids = Ids {
        per_cpu: 32,
        end: crate::its::LPI_END,
        allocatable: 0..0,
    };

    fn init_boot_cpu() {
        let madt = read_madt().expect("no MADT: cannot find the GIC");
        let gicd = madt
            .gic_distributor()
            .expect("no GIC distributor in the MADT");
        let gicd_va = crate::devices::map_reserved(PhysAddr::new(gicd.physical_base), 0x1_0000)
            .expect("GICD mapping");
        let mut regions = GICR_REGIONS.lock();
        for e in madt.entries().filter_map(Result::ok) {
            match e {
                MadtEntry::GicRedistributor(r) => {
                    let len = u64::from(r.length);
                    match crate::devices::map_reserved(PhysAddr::new(r.base), len) {
                        Ok(va) => regions.push((va.get(), len, r.base)),
                        Err(e) => kprintln!("irq: cannot map GICR at {:#x}: {e:?}", r.base),
                    }
                }
                // Without GICR structures, each GICC names its own frame.
                MadtEntry::GicCpuInterface(c) if c.gicr_base.is_some_and(|b| b != 0) => {
                    let base = c.gicr_base.unwrap_or(0);
                    if let Ok(va) = crate::devices::map_reserved(PhysAddr::new(base), 0x2_0000) {
                        regions.push((va.get(), 0x2_0000, base));
                    }
                }
                _ => {}
            }
        }
        drop(regions);
        let mpidr = arch::cpu::mpidr();
        // SAFETY: boot CPU, interrupts masked, the window is mapped for good.
        let lines = unsafe { gic::init_distributor(gicd_va.get(), mpidr) };
        set_hw_id(CpuId::BOOT, mpidr);
        init_this_cpu(CpuId::BOOT);

        crate::time::init_clock(arch::clock::frequency());
        kprintln!(
            "irq: GICv{} distributor (IIDR {:#010x}), {lines} interrupt lines, timer PPI {}",
            gicd.version,
            gic::distributor_iidr(),
            TIMER_PPI.load(Ordering::Relaxed)
        );
    }

    fn init_cpu(cpu: CpuId) {
        init_this_cpu(cpu);
    }

    #[inline]
    fn send(cpu: CpuId, ipi: Ipi) {
        if let Some(id) = hw_id(cpu) {
            gic::send_sgi(id, sgi(ipi));
        }
    }

    /// There is such a request (`IRM`), but every flush that would use it is
    /// broadcast without an interrupt.
    #[inline]
    fn send_to_others(_: Ipi) -> bool {
        false
    }

    #[inline]
    fn take(_: arch::Interrupt, mut each: impl FnMut(Source)) {
        let Some(id) = gic::ack() else {
            return;
        };
        if id == u32::from(RESCHED_SGI) {
            each(Source::Ipi(Ipi::Resched));
        } else if id == u32::from(CALL_SGI) {
            each(Source::Ipi(Ipi::Call));
        } else if id == TIMER_PPI.load(Ordering::Relaxed) {
            each(Source::Timer);
        } else {
            each(Source::Device(id));
        }
        gic::eoi(id);
    }

    /// The GIC's SPIs.
    fn gsi_domain() -> &'static dyn ::irq::IrqDomain {
        &GIC_SPI_DOMAIN
    }

    /// There is no ISA: as it is.
    fn isa_irq(irq: u8) -> (u32, ::irq::Trigger, ::irq::Polarity) {
        (u32::from(irq), ::irq::Trigger::Edge, ::irq::Polarity::High)
    }

    /// The ITS, if the machine has one.
    fn init_msi() {
        crate::its::init();
    }
}

const fn sgi(ipi: Ipi) -> u8 {
    match ipi {
        Ipi::Resched => RESCHED_SGI,
        Ipi::Call => CALL_SGI,
    }
}

/// The timer's interrupt ID.
static TIMER_PPI: AtomicU32 = AtomicU32::new(27);
/// Each CPU's redistributor (kernel virtual address).
static GICR: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(0) }; MAX_CPUS];
/// Each CPU's redistributor (physical address, for the ITS).
static GICR_PA: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(0) }; MAX_CPUS];
/// The redistributor regions, mapped: (virtual base, length, physical
/// base).
static GICR_REGIONS: sync::SpinLock<alloc::vec::Vec<(u64, u64, u64)>> =
    sync::SpinLock::new(alloc::vec::Vec::new());

/// CPU `cpu`'s redistributor: (kernel virtual, physical) address.
pub(crate) fn redistributor(cpu: CpuId) -> Option<(u64, u64)> {
    let va = GICR.get(cpu.index())?.load(Ordering::Relaxed);
    (va != 0).then(|| (va, GICR_PA[cpu.index()].load(Ordering::Relaxed)))
}

/// Wakes this CPU's redistributor and enables its timer interrupt.
fn init_this_cpu(cpu: CpuId) {
    let mpidr = arch::cpu::mpidr();
    let (gicr, pa) = GICR_REGIONS
        .lock()
        .iter()
        .find_map(|&(base, len, pa)| {
            // SAFETY: `GICR_REGIONS` holds only redistributor regions
            // from the firmware's table, each mapped for good at `base`
            // before it was pushed.
            unsafe { gic::find_redistributor(base, len, mpidr) }.map(|g| (g, pa + (g - base)))
        })
        .expect("no redistributor for this CPU");
    GICR[cpu.index()].store(gicr, Ordering::Relaxed);
    GICR_PA[cpu.index()].store(pa, Ordering::Relaxed);
    // SAFETY: the redistributor is mapped for good; interrupts are masked.
    unsafe { gic::init_cpu(gicr) };
    let gtdt = crate::acpi::find(*b"GTDT").and_then(|t| acpi_tables::gtdt::parse(&t).ok());
    let timer = gtdt.and_then(|g| g.virtual_el1());
    if let Some(t) = timer {
        TIMER_PPI.store(t.gsiv, Ordering::Relaxed);
    }
    let edge = timer.is_some_and(|t| t.flags.edge_triggered());
    // SAFETY: `gicr` is this CPU's redistributor, found above in a region
    // mapped for good.
    unsafe {
        gic::enable_private(gicr, TIMER_PPI.load(Ordering::Relaxed), edge);
        gic::enable_private(gicr, u32::from(RESCHED_SGI), true);
        gic::enable_private(gicr, u32::from(CALL_SGI), true);
    }
}

/// The GIC distributor, as a domain over shared peripheral interrupts
/// (the SPI's INTID is also its root id).
struct GicSpiDomain;

impl ::irq::IrqDomain for GicSpiDomain {
    fn name(&self) -> &'static str {
        "gic-spi"
    }

    fn connect(
        &self,
        spi: u32,
        trigger: ::irq::Trigger,
        polarity: ::irq::Polarity,
        cpu: CpuId,
    ) -> Result<u32, ::irq::IrqError> {
        if !(32..1020).contains(&spi) {
            return Err(::irq::IrqError::NoSuchInput);
        }
        if polarity == ::irq::Polarity::Both {
            return Err(::irq::IrqError::Unsupported);
        }
        let mpidr = hw_id(cpu).ok_or(::irq::IrqError::NoVector)?;
        gic::set_spi_enabled(spi, false);
        gic::configure_spi(spi, trigger == ::irq::Trigger::Edge);
        gic::route_spi(spi, mpidr);
        Ok(spi)
    }

    fn disconnect(&self, spi: u32, _cpu: CpuId, _root: u32) {
        gic::set_spi_enabled(spi, false);
    }

    /// `gic_v3_bind_intr`. Its root id is the machine's, not a CPU's.
    fn retarget(
        &self,
        spi: u32,
        from: ::irq::Place,
        cpu: CpuId,
        _: &mut dyn FnMut(u32) -> Result<(), ::irq::IrqError>,
    ) -> Result<u32, ::irq::IrqError> {
        gic::reroute_spi(spi, hw_id(cpu).ok_or(::irq::IrqError::NoVector)?);
        Ok(from.root)
    }

    fn mask(&self, spi: u32) {
        gic::set_spi_enabled(spi, false);
    }

    fn unmask(&self, spi: u32) {
        gic::set_spi_enabled(spi, true);
    }
}

static GIC_SPI_DOMAIN: GicSpiDomain = GicSpiDomain;
