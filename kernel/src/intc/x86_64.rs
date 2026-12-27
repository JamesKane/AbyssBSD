// SPDX-License-Identifier: BSD-2-Clause
//! The local APIC (x2APIC when available) on every CPU, and the I/O APICs,
//! masked until drivers claim inputs; legacy PICs are masked. The TSC is
//! calibrated against the ACPI PM timer.

use acpi_tables::madt::{self, MadtEntry};
use addr::PhysAddr;
use hal::CpuId;

use super::{Controller, Ids, Ipi, Source, hw_id, read_madt, set_hw_id};
use crate::arch::{self, apic};

const RESCHED_VECTOR: u8 = apic::IPI_BASE;
const CALL_VECTOR: u8 = apic::IPI_BASE + 1;

/// The APICs ([`Controller`]).
pub(crate) struct Machine;

impl Controller for Machine {
    /// Vectors, each CPU's own.
    const IDS: Ids = Ids {
        per_cpu: 256,
        end: 256,
        allocatable: 0x30..0xf0,
    };

    fn init_boot_cpu() {
        let madt = read_madt();
        if madt.as_ref().is_none_or(madt::Madt::pcat_compat) {
            apic::mask_legacy_pics();
        }
        let xapic_va = (!apic::x2apic_supported()).then(|| {
            crate::devices::map_reserved(PhysAddr::new(apic::xapic_phys()), 4096)
                .expect("xAPIC mapping")
                .get()
        });
        // SAFETY: boot CPU, interrupts masked, the xAPIC window (if any) is
        // mapped uncached for good.
        let mode = unsafe {
            let mode = apic::init(xapic_va);
            apic::init_cpu();
            mode
        };
        set_hw_id(CpuId::BOOT, u64::from(apic::id()));

        let mut ioapics = 0;
        for e in madt
            .iter()
            .flat_map(madt::Madt::entries)
            .filter_map(Result::ok)
        {
            if let MadtEntry::IoApic(io) = e {
                let Ok(va) =
                    crate::devices::map_reserved(PhysAddr::new(u64::from(io.address)), 4096)
                else {
                    kprintln!("irq: cannot map I/O APIC {}", io.id);
                    continue;
                };
                let phys = u64::from(io.address);
                // SAFETY: the window was just mapped for this I/O APIC alone.
                let io = unsafe { apic::IoApic::new(va.get(), io.gsi_base) };
                io.mask_all();
                IOAPIC_PHYS.lock().push(phys);
                ioapics += 1;
                IOAPICS.lock().push(io);
            }
        }

        arch::clock::init();
        let freq = calibrate_tsc();
        crate::time::init_clock(freq);
        // SAFETY: boot CPU, after `init_cpu`, interrupts masked.
        unsafe { apic::calibrate_timer(|| pm_wait_tsc(10_000_000).unwrap_or(freq / 100)) };
        apic::configure_timer();
        kprintln!(
            "irq: local APIC {mode:?} id {}, {ioapics} I/O APIC(s), timer {}",
            apic::id(),
            if apic::uses_tsc_deadline() {
                "TSC-deadline"
            } else {
                "one-shot"
            }
        );
    }

    fn init_cpu(_: CpuId) {
        // SAFETY: once per CPU, interrupts masked, after the boot CPU chose
        // the register interface.
        unsafe { apic::init_cpu() };
        apic::configure_timer();
    }

    #[inline]
    fn send(cpu: CpuId, ipi: Ipi) {
        let Some(id) = hw_id(cpu) else {
            return;
        };
        apic::send_ipi(u32::try_from(id).unwrap_or(0), vector(ipi));
    }

    /// The destination shorthand.
    #[inline]
    fn send_to_others(ipi: Ipi) -> bool {
        apic::send_ipi_all_but_self(vector(ipi));
        true
    }

    #[inline]
    fn take(irq: arch::Interrupt, mut each: impl FnMut(Source)) {
        match irq.vector {
            // Not to be ended.
            apic::SPURIOUS_VECTOR => return,
            apic::TIMER_VECTOR => each(Source::Timer),
            RESCHED_VECTOR => each(Source::Ipi(Ipi::Resched)),
            CALL_VECTOR => each(Source::Ipi(Ipi::Call)),
            apic::ERROR_VECTOR => kprintln!("apic: error interrupt"),
            v => each(Source::Device(u32::from(v))),
        }
        apic::eoi();
    }

    fn gsi_domain() -> &'static dyn ::irq::IrqDomain {
        &IOAPIC_DOMAIN
    }

    /// After the MADT's interrupt source overrides.
    fn isa_irq(irq: u8) -> (u32, ::irq::Trigger, ::irq::Polarity) {
        let mut out = (u32::from(irq), ::irq::Trigger::Edge, ::irq::Polarity::High);
        let overrides = read_madt().into_iter().flat_map(|m| {
            m.entries()
                .filter_map(Result::ok)
                .collect::<alloc::vec::Vec<_>>()
        });
        for e in overrides {
            if let MadtEntry::InterruptSourceOverride(o) = e
                && o.bus == 0
                && o.source == irq
            {
                out.0 = o.gsi;
                if matches!(o.flags.trigger(), madt::Trigger::Level) {
                    out.1 = ::irq::Trigger::Level;
                }
                if matches!(o.flags.polarity(), madt::Polarity::ActiveLow) {
                    out.2 = ::irq::Polarity::Low;
                }
            }
        }
        out
    }

    /// Local APIC messages.
    fn init_msi() {
        static MSI: LapicMsi = LapicMsi;
        pci::msi::set_platform(&MSI);
    }
}

const fn vector(ipi: Ipi) -> u8 {
    match ipi {
        Ipi::Resched => RESCHED_VECTOR,
        Ipi::Call => CALL_VECTOR,
    }
}

static IOAPICS: sync::SpinLock<alloc::vec::Vec<apic::IoApic>> =
    sync::SpinLock::new(alloc::vec::Vec::new());

/// The I/O APICs' register windows (physical), in MADT order.
static IOAPIC_PHYS: sync::SpinLock<alloc::vec::Vec<u64>> =
    sync::SpinLock::new(alloc::vec::Vec::new());

/// The I/O APICs' register windows (physical addresses).
pub(crate) fn ioapic_windows() -> alloc::vec::Vec<u64> {
    IOAPIC_PHYS.lock().clone()
}

/// The interrupt pins the I/O APICs have: one past the highest GSI
/// (FreeBSD's `num_io_irqs` before the MSI range).
pub(crate) fn ioapic_pins() -> u32 {
    IOAPICS
        .lock()
        .iter()
        .map(|io| io.gsi_base + io.inputs)
        .max()
        .unwrap_or(16)
}

/// The TSC frequency, measured against the ACPI PM timer.
fn calibrate_tsc() -> u64 {
    let Some((read, mask)) = pm_timer() else {
        kprintln!("time: no ACPI PM timer; assuming a 1 GHz TSC");
        return 1_000_000_000;
    };
    // The median of five over 10 ms each.
    let mut samples = [0u64; 5].map(|_| {
        hal::clock::measure(
            arch::cpu::timestamp,
            &read,
            mask,
            PM_HZ,
            pm_ticks(10_000_000),
        )
    });
    samples.sort_unstable();
    samples[2]
}

/// The ACPI PM timer's rate.
const PM_HZ: u64 = 3_579_545;

fn pm_ticks(ns: u64) -> u32 {
    u32::try_from(PM_HZ * ns / crate::time::NANOS).unwrap_or(u32::MAX)
}

/// The ACPI PM timer: how to read it, and the mask it wraps at.
fn pm_timer() -> Option<(impl Fn() -> u32, u32)> {
    let fadt = crate::acpi::find(*b"FACP")?;
    let pm = acpi_tables::fadt::parse(&fadt).ok()?.pm_timer()?;
    if pm.block.space != acpi_tables::AddressSpace::Io {
        return None;
    }
    let port = u16::try_from(pm.block.address).ok()?;
    let mask = if pm.bits == 32 { u32::MAX } else { 0xff_ffff };
    // SAFETY: the FADT names this port as the PM timer; reads are
    // side-effect free.
    Some((move || unsafe { arch::cpu::inl(port) } & mask, mask))
}

/// Busy-waits `ns` on the ACPI PM timer and returns the TSC ticks taken.
fn pm_wait_tsc(ns: u64) -> Option<u64> {
    let (read, mask) = pm_timer()?;
    let want = pm_ticks(ns);
    let start = read();
    let tsc0 = arch::cpu::timestamp();
    while read().wrapping_sub(start) & mask < want {
        core::hint::spin_loop();
    }
    Some(arch::cpu::timestamp() - tsc0)
}

/// Interrupts a CPU at a device's vector, as the device would.
fn send_vector(at: ::irq::Place) {
    if let Some(dest) = hw_id(at.cpu).and_then(|id| u32::try_from(id).ok())
        && let Ok(v) = u8::try_from(at.root)
    {
        apic::send_ipi(dest, v);
    }
}

/// The I/O APICs, as one domain over global system interrupts.
struct IoApicDomain;

impl IoApicDomain {
    /// Runs `f` on the I/O APIC serving `gsi` with the input's pin.
    fn with<R>(gsi: u32, f: impl FnOnce(&apic::IoApic, u32) -> R) -> Option<R> {
        let ioapics = IOAPICS.lock();
        let io = ioapics
            .iter()
            .find(|io| (io.gsi_base..io.gsi_base + io.inputs).contains(&gsi))?;
        Some(f(io, gsi - io.gsi_base))
    }
}

impl ::irq::IrqDomain for IoApicDomain {
    fn name(&self) -> &'static str {
        "ioapic"
    }

    fn connect(
        &self,
        gsi: u32,
        trigger: ::irq::Trigger,
        polarity: ::irq::Polarity,
        cpu: CpuId,
    ) -> Result<u32, ::irq::IrqError> {
        if polarity == ::irq::Polarity::Both {
            return Err(::irq::IrqError::Unsupported);
        }
        let dest = hw_id(cpu)
            .and_then(|id| u32::try_from(id).ok())
            .ok_or(::irq::IrqError::NoVector)?;
        let vector = ::irq::alloc_vector(cpu).ok_or(::irq::IrqError::NoVector)?;
        let v = u8::try_from(vector).map_err(|_| ::irq::IrqError::NoVector)?;
        let routed = Self::with(gsi, |io, pin| {
            io.route(
                pin,
                v,
                dest,
                trigger == ::irq::Trigger::Level,
                polarity == ::irq::Polarity::Low,
                true,
            );
        });
        if routed.is_none() {
            ::irq::free_vector(cpu, vector);
            return Err(::irq::IrqError::NoSuchInput);
        }
        Ok(vector)
    }

    fn disconnect(&self, gsi: u32, cpu: CpuId, root: u32) {
        Self::with(gsi, |io, pin| io.set_masked(pin, true));
        ::irq::free_vector(cpu, root);
    }

    /// `ioapic_assign_cpu`.
    fn retarget(
        &self,
        gsi: u32,
        _: ::irq::Place,
        cpu: CpuId,
        publish: &mut dyn FnMut(u32) -> Result<(), ::irq::IrqError>,
    ) -> Result<u32, ::irq::IrqError> {
        use ::irq::IrqError;
        // The end of the last interrupt, which FreeBSD gives 100 us to
        // arrive.
        let until = crate::time::now_ns() + 1_000_000;
        while Self::with(gsi, |io, pin| io.is_level(pin) && io.awaits_end(pin))
            .ok_or(IrqError::NoSuchInput)?
        {
            if crate::time::now_ns() > until {
                return Err(IrqError::Busy);
            }
            core::hint::spin_loop();
        }
        // The entry holds an 8-bit destination.
        let dest = hw_id(cpu)
            .and_then(|id| u8::try_from(id).ok())
            .ok_or(IrqError::NoVector)?;
        let vector = ::irq::alloc_vector(cpu).ok_or(IrqError::NoVector)?;
        let v = u8::try_from(vector).map_err(|_| IrqError::NoVector)?;
        if let Err(e) = publish(vector) {
            ::irq::free_vector(cpu, vector);
            return Err(e);
        }
        Self::with(gsi, |io, pin| io.redirect(pin, v, u32::from(dest)));
        Ok(vector)
    }

    fn retire(&self, _: u32, old: ::irq::Place) {
        ::irq::free_vector(old.cpu, old.root);
    }

    /// An edge on a masked pin is lost.
    fn raise(&self, gsi: u32, at: ::irq::Place) {
        if Self::with(gsi, |io, pin| !io.is_level(pin)) == Some(true) {
            send_vector(at);
        }
    }

    fn mask(&self, gsi: u32) {
        Self::with(gsi, |io, pin| io.set_masked(pin, true));
    }

    fn unmask(&self, gsi: u32) {
        Self::with(gsi, |io, pin| io.set_masked(pin, false));
    }
}

static IOAPIC_DOMAIN: IoApicDomain = IoApicDomain;

/// Message-signalled interrupts on amd64: a fixed, edge-triggered message
/// at the target CPU's local APIC (physical destination mode).
struct LapicMsi;

// SAFETY: `map` returns what the kernel's device mapper returned for the
// same `pa` and `len`, a mapping that stays until `unmap` hands it back.
unsafe impl pci::msi::MsiPlatform for LapicMsi {
    fn compose(&self, _: pci::PciAddress, cpu: CpuId) -> Option<(u64, u32, u32)> {
        // The address holds an 8-bit destination; larger APIC IDs need
        // interrupt remapping (P7).
        let dest = u8::try_from(hw_id(cpu)?).ok()?;
        let vector = ::irq::alloc_vector(cpu)?;
        Some((0xfee0_0000 | (u64::from(dest) << 12), vector, vector))
    }

    fn release(&self, _: pci::PciAddress, cpu: CpuId, root: u32) {
        ::irq::free_vector(cpu, root);
    }

    fn move_to(
        &self,
        from: pci::PciAddress,
        _: ::irq::Place,
        cpu: CpuId,
    ) -> Option<pci::msi::Moved> {
        let (addr, data, root) = self.compose(from, cpu)?;
        Some(pci::msi::Moved::Message { addr, data, root })
    }

    fn raise(&self, at: ::irq::Place) {
        send_vector(at);
    }

    /// None: the interrupt address range is not DMA to DMAR or AMD-Vi
    /// (both deferred, docs/drivers/iommu.md §9).
    fn doorbell(&self, _: pci::PciAddress) -> Option<u64> {
        None
    }

    fn map(&self, pa: u64, len: u64) -> Option<usize> {
        let va = crate::mm::map_device(addr::PhysAddr::new(pa), len).ok()?;
        usize::try_from(va.get()).ok()
    }

    fn unmap(&self, va: usize, len: u64) {
        crate::mm::unmap_device(addr::VirtAddr::new(va as u64), len);
    }
}

/// The SCI's GSI, trigger, and polarity: ISA interrupt `irq` after any
/// override, defaulting (and conforming) to level, active low, as ACPI
/// defines the SCI.
pub(crate) fn sci_irq(irq: u8) -> (u32, ::irq::Trigger, ::irq::Polarity) {
    let mut out = (u32::from(irq), ::irq::Trigger::Level, ::irq::Polarity::Low);
    let Some(m) = read_madt() else {
        return out;
    };
    for e in m.entries().filter_map(Result::ok) {
        if let MadtEntry::InterruptSourceOverride(o) = e
            && o.bus == 0
            && o.source == irq
        {
            out.0 = o.gsi;
            if matches!(o.flags.trigger(), madt::Trigger::Edge) {
                out.1 = ::irq::Trigger::Edge;
            }
            if matches!(o.flags.polarity(), madt::Polarity::ActiveHigh) {
                out.2 = ::irq::Polarity::High;
            }
        }
    }
    out
}
