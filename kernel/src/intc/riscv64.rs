// SPDX-License-Identifier: BSD-2-Clause
//! The Advanced Interrupt Architecture's controllers: an interrupt file in
//! each CPU (the IMSIC), which devices and CPUs write messages to, and the
//! platform-level controllers (APLIC) that turn wired interrupts into such
//! messages. The timer's interrupt is the CPU's own.
//!
//! A file's identities are used as amd64's vectors are: each CPU gives out
//! its own (`irq::alloc_vector`). All are on from the start; an interrupt is
//! masked where it comes from.

use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use acpi_tables::madt::{self, MadtEntry};
use addr::PhysAddr;
use alloc::vec::Vec;
use hal::{CpuId, MAX_CPUS};
use regs::Mmio;

use super::{Controller, Ids, Ipi, Source, hw_id, read_madt, set_hw_id};
use crate::arch::{self, imsic};

/// The identities used: 0 is none, and more than these a file need not have.
const IDENTITIES: u32 = 256;
const RESCHED: u32 = 1;
const CALL: u32 = 2;

/// The IMSIC and APLIC ([`Controller`]).
pub(crate) struct Machine;

impl Controller for Machine {
    const IDS: Ids = Ids {
        per_cpu: IDENTITIES,
        end: IDENTITIES,
        allocatable: CALL + 1..IDENTITIES,
    };

    fn init_boot_cpu() {
        let madt = read_madt().expect("no MADT: cannot find the interrupt controllers");
        let file = madt
            .entries()
            .filter_map(Result::ok)
            .find_map(|e| match e {
                MadtEntry::Imsic(i) => Some(i),
                _ => None,
            })
            .expect("no IMSIC in the MADT (a machine with only a PLIC is not supported)");
        LAST.store(u32::from(file.identities), Ordering::Relaxed);
        let _ = LAYOUT.set(file);
        set_hw_id(CpuId::BOOT, arch::boot_hart());
        init_this_cpu(CpuId::BOOT);
        let mut aplics = Vec::new();
        for e in madt.entries().filter_map(Result::ok) {
            if let MadtEntry::Aplic(a) = e {
                match Aplic::new(&a) {
                    Ok(a) => aplics.push(a),
                    Err(e) => {
                        kprintln!("irq: cannot use the APLIC at {:#x}: {e}", a.physical_base);
                    }
                }
            }
        }
        crate::time::init_clock(arch::clock::frequency());
        let wired: u32 = aplics.iter().map(|a| a.sources).sum();
        kprintln!(
            "irq: IMSIC, {} identities per CPU; {} APLIC(s), {wired} interrupt lines",
            last_used(),
            aplics.len(),
        );
        let _ = APLICS.set(aplics);
    }

    fn init_cpu(cpu: CpuId) {
        init_this_cpu(cpu);
    }

    #[inline]
    fn send(cpu: CpuId, ipi: Ipi) {
        let file = FILE[cpu.index()].load(Ordering::Acquire);
        if file != 0 {
            // SAFETY: this CPU's interrupt file, mapped for good by
            // `init_this_cpu`.
            let regs = unsafe { Mmio::new(file as *mut u8 as usize, 4096) };
            // What the handler is to see goes before the message (`hal::io`).
            regs.write32(
                0,
                match ipi {
                    Ipi::Resched => RESCHED,
                    Ipi::Call => CALL,
                },
            );
        }
    }

    /// There is no such request.
    #[inline]
    fn send_to_others(_: Ipi) -> bool {
        false
    }

    #[inline]
    fn take(irq: arch::Interrupt, mut each: impl FnMut(Source)) {
        match irq.source {
            arch::trap::Source::Timer => each(Source::Timer),
            arch::trap::Source::External => {
                let cpu = hal::cpu_id();
                while let Some(id) = imsic::claim() {
                    match id {
                        RESCHED => each(Source::Ipi(Ipi::Resched)),
                        CALL => each(Source::Ipi(Ipi::Call)),
                        // None of these is on.
                        IDENTITIES.. => {}
                        id => {
                            each(Source::Device(id));
                            again(cpu, id);
                        }
                    }
                }
            }
            // Neither is turned on.
            arch::trap::Source::Software | arch::trap::Source::Other(_) => {}
        }
    }

    /// The APLICs' sources.
    fn gsi_domain() -> &'static dyn ::irq::IrqDomain {
        &APLIC_DOMAIN
    }

    /// There is no ISA: as it is.
    fn isa_irq(irq: u8) -> (u32, ::irq::Trigger, ::irq::Polarity) {
        (u32::from(irq), ::irq::Trigger::Edge, ::irq::Polarity::High)
    }

    fn init_msi() {
        static MSI: ImsicMsi = ImsicMsi;
        pci::msi::set_platform(&MSI);
    }
}

/// The highest identity a file has.
static LAST: AtomicU32 = AtomicU32::new(0);

/// The highest identity this kernel uses.
fn last_used() -> u32 {
    LAST.load(Ordering::Relaxed).min(IDENTITIES - 1)
}

/// How the files' addresses are made up.
static LAYOUT: sync::Once<madt::Imsic> = sync::Once::new();
/// Each CPU's interrupt file (kernel virtual address), and its physical one.
static FILE: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(0) }; MAX_CPUS];
static FILE_PA: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(0) }; MAX_CPUS];

/// Finds this CPU's interrupt file and turns it on.
fn init_this_cpu(cpu: CpuId) {
    let hart = hw_id(cpu).expect("the CPU's hart ID");
    let pa = read_madt()
        .and_then(|m| {
            m.entries().filter_map(Result::ok).find_map(|e| match e {
                MadtEntry::RiscvIntc(r) if r.hart_id == hart => Some(r.imsic_base),
                _ => None,
            })
        })
        .filter(|&pa| pa != 0)
        .expect("no interrupt file for this CPU");
    let va = crate::devices::map_reserved(PhysAddr::new(pa), 4096).expect("IMSIC mapping");
    FILE_PA[cpu.index()].store(pa, Ordering::Relaxed);
    FILE[cpu.index()].store(va.get(), Ordering::Release);
    // Whatever the firmware had on goes off, the ones not used too.
    imsic::init_cpu(LAST.load(Ordering::Relaxed));
    for id in 1..=last_used() {
        imsic::set_enabled(id, true);
    }
}

/// An identity of `cpu`'s, if there is one left.
fn alloc(cpu: CpuId) -> Option<u32> {
    let id = ::irq::alloc_vector(cpu)?;
    if id > last_used() {
        ::irq::free_vector(cpu, id);
        return None;
    }
    Some(id)
}

/// `domaincfg`, with the bits for interrupts on and messages.
const DOMAINCFG: usize = 0x0;
const DOMAINCFG_IE: u32 = 1 << 8;
const DOMAINCFG_DM: u32 = 1 << 2;
/// `sourcecfg` of source 1 on, a word each, and `target`.
const SOURCECFG: usize = 0x4;
const TARGET: usize = 0x3004;
/// Writing a source's number: makes it pending (if it is a level, only while
/// that is active), not pending, enabled, not enabled.
const SETIPNUM: usize = 0x1cdc;
const CLRIPNUM: usize = 0x1ddc;
const SETIENUM: usize = 0x1edc;
const CLRIENUM: usize = 0x1fdc;

/// One APLIC's supervisor-level domain, in message mode (the RISC-V Advanced
/// Interrupt Architecture, chapter 4). Each register written here is one
/// source's alone, or acts on the source whose number is written.
struct Aplic {
    regs: Mmio,
    gsi_base: u32,
    sources: u32,
}

static APLICS: sync::Once<Vec<Aplic>> = sync::Once::new();
/// What an identity of each CPU's is for if it is a level: the global system
/// interrupt and one. Otherwise 0.
static LEVELS: [[AtomicU32; IDENTITIES as usize]; MAX_CPUS] =
    [const { [const { AtomicU32::new(0) }; IDENTITIES as usize] }; MAX_CPUS];

const fn source(first: usize, n: u32) -> usize {
    first + 4 * (n as usize - 1)
}

impl Aplic {
    fn new(a: &madt::Aplic) -> Result<Self, &'static str> {
        // The registers without the delivery control structures.
        const LEN: usize = 0x4000;
        if (a.size as usize) < LEN || a.sources > 1023 {
            return Err("bad size");
        }
        let va = crate::devices::map_reserved(PhysAddr::new(a.physical_base), LEN as u64)
            .map_err(|_| "no mapping")?;
        // SAFETY: the APLIC's registers, mapped for good just now.
        let regs = unsafe { Mmio::new(va.get() as *mut u8 as usize, LEN) };
        let a = Self {
            regs,
            gsi_base: a.gsi_base,
            sources: u32::from(a.sources),
        };
        a.regs.write32(DOMAINCFG, 0);
        for n in 1..=a.sources {
            a.regs.write32(CLRIENUM, n);
            a.regs.write32(source(SOURCECFG, n), 0);
        }
        a.regs.write32(DOMAINCFG, DOMAINCFG_IE | DOMAINCFG_DM);
        let on = a.regs.read32(DOMAINCFG);
        if on & DOMAINCFG_DM == 0 {
            return Err("it cannot send messages");
        }
        Ok(a)
    }

    /// Runs `f` on the APLIC serving `gsi` with the source's number.
    fn with<R>(gsi: u32, f: impl FnOnce(&Self, u32) -> R) -> Option<R> {
        let a = APLICS.get()?.iter().find(|a| {
            gsi.checked_sub(a.gsi_base)
                .is_some_and(|n| (1..=a.sources).contains(&n))
        })?;
        Some(f(a, gsi - a.gsi_base))
    }
}

/// Has a level that is still active interrupt again: its message was sent
/// when it became active, and there is not another until it is asked for.
fn again(cpu: CpuId, id: u32) {
    let v = LEVELS[cpu.index()][id as usize].load(Ordering::Relaxed);
    if v != 0 {
        Aplic::with(v - 1, |a, n| a.regs.write32(SETIPNUM, n));
    }
}

/// The number an APLIC knows `cpu` by: the bits of its file's address that
/// choose the hart and the group.
fn hart_index(cpu: CpuId) -> Option<u32> {
    let pa = FILE_PA[cpu.index()].load(Ordering::Relaxed);
    let l = LAYOUT.get().filter(|_| pa != 0)?;
    let field =
        |shift: u32, bits: u8| pa.checked_shr(shift).unwrap_or(0) & ((1 << bits.min(32)) - 1);
    let hart = field(12 + u32::from(l.guest_index_bits), l.hart_index_bits);
    let group = field(u32::from(l.group_index_shift), l.group_index_bits);
    u32::try_from(group << l.hart_index_bits.min(32) | hart)
        .ok()
        .filter(|&i| i < 1 << 14)
}

/// The APLICs, as one domain over global system interrupts.
struct AplicDomain;

impl ::irq::IrqDomain for AplicDomain {
    fn name(&self) -> &'static str {
        "aplic"
    }

    fn connect(
        &self,
        gsi: u32,
        trigger: ::irq::Trigger,
        polarity: ::irq::Polarity,
        cpu: CpuId,
    ) -> Result<u32, ::irq::IrqError> {
        use ::irq::{IrqError, Polarity, Trigger};
        let mode = match (trigger, polarity) {
            (_, Polarity::Both) => return Err(IrqError::Unsupported),
            (Trigger::Edge, Polarity::High) => 4,
            (Trigger::Edge, Polarity::Low) => 5,
            (Trigger::Level, Polarity::High) => 6,
            (Trigger::Level, Polarity::Low) => 7,
        };
        let index = hart_index(cpu).ok_or(IrqError::NoVector)?;
        let id = alloc(cpu).ok_or(IrqError::NoVector)?;
        let found = Aplic::with(gsi, |a, n| {
            a.regs.write32(CLRIENUM, n);
            a.regs.write32(source(SOURCECFG, n), mode);
            // A source that is not wired up stays inactive.
            if a.regs.read32(source(SOURCECFG, n)) != mode {
                return false;
            }
            a.regs.write32(CLRIPNUM, n);
            a.regs.write32(source(TARGET, n), index << 18 | id);
            true
        });
        if found != Some(true) {
            ::irq::free_vector(cpu, id);
            return Err(IrqError::NoSuchInput);
        }
        let level = if trigger == Trigger::Level {
            gsi + 1
        } else {
            0
        };
        LEVELS[cpu.index()][id as usize].store(level, Ordering::Relaxed);
        Ok(id)
    }

    fn disconnect(&self, gsi: u32, cpu: CpuId, root: u32) {
        Aplic::with(gsi, |a, n| {
            a.regs.write32(CLRIENUM, n);
            a.regs.write32(source(SOURCECFG, n), 0);
        });
        LEVELS[cpu.index()][root as usize].store(0, Ordering::Relaxed);
        ::irq::free_vector(cpu, root);
    }

    fn retarget(
        &self,
        gsi: u32,
        from: ::irq::Place,
        cpu: CpuId,
        publish: &mut dyn FnMut(u32) -> Result<(), ::irq::IrqError>,
    ) -> Result<u32, ::irq::IrqError> {
        use ::irq::IrqError;
        let index = hart_index(cpu).ok_or(IrqError::NoVector)?;
        let id = alloc(cpu).ok_or(IrqError::NoVector)?;
        if let Err(e) = publish(id) {
            ::irq::free_vector(cpu, id);
            return Err(e);
        }
        let level = LEVELS[from.cpu.index()][from.root as usize].load(Ordering::Relaxed);
        LEVELS[cpu.index()][id as usize].store(level, Ordering::Relaxed);
        // One that came while the source was off is still pending in it. A
        // message the APLIC sent just before is taken to have arrived: it
        // is not waited for (the specification's way is one more message,
        // by `genmsi`, to the same hart).
        Aplic::with(gsi, |a, n| {
            a.regs.write32(source(TARGET, n), index << 18 | id);
        });
        Ok(id)
    }

    fn retire(&self, _: u32, old: ::irq::Place) {
        LEVELS[old.cpu.index()][old.root as usize].store(0, Ordering::Relaxed);
        ::irq::free_vector(old.cpu, old.root);
    }

    fn mask(&self, gsi: u32) {
        Aplic::with(gsi, |a, n| a.regs.write32(CLRIENUM, n));
    }

    /// An active level becomes pending when it is enabled. (An edge that came
    /// meanwhile is pending already.)
    fn unmask(&self, gsi: u32) {
        Aplic::with(gsi, |a, n| {
            a.regs.write32(SETIENUM, n);
            if a.regs.read32(source(SOURCECFG, n)) >= 6 {
                a.regs.write32(SETIPNUM, n);
            }
        });
    }
}

static APLIC_DOMAIN: AplicDomain = AplicDomain;

/// Message-signalled interrupts: a write of the identity to the target CPU's
/// interrupt file.
struct ImsicMsi;

// SAFETY: `map` returns what the kernel's device mapper returned for the
// same `pa` and `len`, a mapping that stays until `unmap` hands it back.
unsafe impl pci::msi::MsiPlatform for ImsicMsi {
    fn compose(&self, _: pci::PciAddress, cpu: CpuId) -> Option<(u64, u32, u32)> {
        let pa = FILE_PA[cpu.index()].load(Ordering::Relaxed);
        if pa == 0 {
            return None;
        }
        let id = alloc(cpu)?;
        Some((pa, id, id))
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
        let file = FILE[at.cpu.index()].load(Ordering::Acquire);
        if file != 0 {
            // SAFETY: that CPU's interrupt file, mapped for good by
            // `init_this_cpu`.
            let regs = unsafe { Mmio::new(file as *mut u8 as usize, 4096) };
            regs.write32(0, at.root);
        }
    }

    /// None: no RISC-V IOMMU is driven.
    fn doorbell(&self, _: pci::PciAddress) -> Option<u64> {
        None
    }

    fn map(&self, pa: u64, len: u64) -> Option<usize> {
        let va = crate::mm::map_device(PhysAddr::new(pa), len).ok()?;
        usize::try_from(va.get()).ok()
    }

    fn unmap(&self, va: usize, len: u64) {
        crate::mm::unmap_device(addr::VirtAddr::new(va as u64), len);
    }
}
