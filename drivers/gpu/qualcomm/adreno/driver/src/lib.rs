// SPDX-License-Identifier: BSD-2-Clause
//! `msm`: Qualcomm's Adreno 690, the graphics processor of the SC8280XP (ACPI `QCOM0636`, on
//! the Radxa Dragon Q8B).
//!
//! Firmware leaves the whole of it without power. So far the driver can bring up the domain
//! that holds the management unit, the graphics clock controller and the graphics SMMU
//! (`dev.msm.N.power`), and program that SMMU for the core and the management unit, with tables
//! that map nothing yet (`dev.msm.N.smmu`). It does each only when its sysctl is written, never
//! at attach: a wrong access to this hardware resets the machine, and a driver that did that at
//! attach would keep an installed kernel from starting.
//!
//! The ACPI device stands for the display and the video codec as well; this driver takes of
//! its resources only the graphics processor's. The global clock controller's registers and the
//! SMMU's are in none of them, and are mapped by address; the SMMU's fault interrupts are added
//! to the device by the platform description.
//!
//! Behavior reference: the clean-room specification in
//! `~/Projects/OS/chinese-wall/specs/adreno-a690` (chapter 01); Arm IHI 0062 for where an SMMU's
//! context banks are. FreeBSD has no driver.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use abi::errno::Errno;
use adreno::power::{self, GLOBAL_WINDOWS, Io, Reg};
use adreno::smmu;
use bus::{
    AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, IrqLine, MmioGrant, StartCx, StopCx,
    StopReason,
};
use devtree::ids::AcpiId;
use pt::indirect::Tables;
use regs::Bytes;
use sched::Sleepable;
use sync::SpinLock;
use vm::dma::{DmaCoherent, DmaConstraints, DmaTag};

/// Of the device's memory resources, the one with the management unit and, further in, the
/// graphics clock controller (01 §1).
const UNIT_WINDOW: usize = 3;
const CLOCK_CONTROLLER: usize = 0x3_0000;
const CLOCK_CONTROLLER_LEN: usize = 0x9000;

/// The graphics SMMU's registers: the whole of what firmware describes for it (`\\_SB.MMU1`).
const SMMU_LEN: u64 = 0x2_0000;
const SMMU_CR0: usize = 0x00;
const SMMU_ID0: usize = 0x20;
const SMMU_ID1: usize = 0x24;
const SMMU_ID2: usize = 0x28;

/// Of the device's interrupts, the SMMU's fault interrupts for the core's bank and the
/// management unit's: those the platform description adds after firmware's six.
const FAULT_LINES: [usize; 2] = [6, 7];

/// The registers the power sequence uses.
struct Clocks {
    /// The global clock controller's two windows, in [`GLOBAL_WINDOWS`]' order.
    global: [MmioGrant<Bytes>; 2],
    /// The management unit's window, for the graphics clock controller in it.
    unit: MmioGrant<Bytes>,
}

impl Clocks {
    fn global(&self, addr: u32) -> Option<(&MmioGrant<Bytes>, usize)> {
        GLOBAL_WINDOWS
            .iter()
            .zip(&self.global)
            .find_map(|(&(base, len), grant)| {
                let off = addr.checked_sub(base).filter(|&o| o < len)?;
                Some((grant, off as usize))
            })
    }

    fn graphics(off: u32) -> Option<usize> {
        let off = off as usize;
        (off + 4 <= CLOCK_CONTROLLER_LEN).then_some(CLOCK_CONTROLLER + off)
    }
}

impl Io for Clocks {
    fn read(&self, r: Reg) -> u32 {
        match r {
            Reg::Global(a) => self.global(a).map(|(g, off)| g.read32(off)),
            Reg::Graphics(o) => Self::graphics(o).map(|off| self.unit.read32(off)),
        }
        // A register outside the windows is not there.
        .unwrap_or(u32::MAX)
    }

    fn write(&self, r: Reg, v: u32) {
        match r {
            Reg::Global(a) => {
                if let Some((g, off)) = self.global(a) {
                    g.write32(off, v);
                }
            }
            Reg::Graphics(o) => {
                if let Some(off) = Self::graphics(o) {
                    self.unit.write32(off, v);
                }
            }
        }
    }

    fn delay_us(&self, us: u32) {
        bus::manager().delay_us(u64::from(us));
    }
}

/// The SMMU's registers.
struct Smmu(MmioGrant<Bytes>);

impl smmu::Io for Smmu {
    fn read(&self, at: u32) -> u32 {
        self.0.read32(at as usize)
    }

    fn write(&self, at: u32, v: u32) {
        self.0.write32(at as usize, v);
    }

    // Only the fault address and a table base after a fault are read so, for the log: by
    // halves, which an SMMU allows of a read.
    fn read64(&self, at: u32) -> u64 {
        u64::from(self.read(at)) | u64::from(self.read(at + 4)) << 32
    }

    fn write64(&self, at: u32, v: u64) {
        self.0.write64(at as usize, v);
    }

    fn delay_us(&self, us: u32) {
        bus::manager().delay_us(u64::from(us));
    }
}

/// A set of page tables, in memory the SMMU reaches.
struct PageTables {
    pages: Vec<DmaCoherent<u64>>,
    root: u64,
}

struct TableMem<'a> {
    tag: &'a DmaTag,
    pages: &'a mut Vec<DmaCoherent<u64>>,
}

impl Tables for TableMem<'_> {
    fn alloc(&mut self) -> Option<u64> {
        let p = self.tag.coherent::<u64>(512).ok()?;
        let pa = p.bus_addr();
        // Below what the unit puts out, and a whole page: the tag saw to both.
        if pa >= smmu::REACH || pa & 0xFFF != 0 {
            return None;
        }
        self.pages.push(p);
        Some(pa)
    }

    // Every table address a walk meets is one `alloc` gave: a miss reads as empty.
    fn read(&self, table: u64, index: usize) -> u64 {
        let page = self.pages.iter().find(|p| p.bus_addr() == table);
        page.map_or(0, |p| p.read(index))
    }

    fn write(&mut self, table: u64, index: usize, desc: u64) {
        if let Some(p) = self.pages.iter().find(|p| p.bus_addr() == table) {
            p.write(index, desc);
        }
    }
}

impl PageTables {
    fn new(tag: &DmaTag) -> Option<Self> {
        let mut pages = Vec::new();
        let root = TableMem {
            tag,
            pages: &mut pages,
        }
        .alloc()?;
        Some(Self { pages, root })
    }
}

/// The SMMU while it translates.
struct Translating {
    unit: smmu::Unit,
    /// The management unit's table, and the core's upper one: held while the unit walks them.
    /// Their mappings come with the management unit's start.
    tables: [PageTables; 2],
}

/// Whether the always-on domain has power, as far as the driver made it so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Power {
    Off,
    On,
    /// And why.
    Failed(power::Error),
}

struct Device {
    unit: u32,
    clocks: Clocks,
    smmu: Smmu,
    /// Memory for the SMMU's tables.
    tag: DmaTag,
    translating: SpinLock<Option<Translating>>,
    /// Faults the SMMU reported.
    faults: AtomicU64,
    power: SpinLock<Power>,
    /// A change of power is under way.
    changing: AtomicBool,
    /// What was read once the domain was on.
    found: SpinLock<String>,
}

impl Device {
    fn log(&self, what: core::fmt::Arguments<'_>) {
        bus::manager().log(format_args!("msm{}: {what}", self.unit));
    }

    /// Switches the domain on or off. One change at a time.
    fn set_power(&self, on: bool) -> Result<(), Errno> {
        if self.changing.swap(true, Ordering::Acquire) {
            return Err(Errno::EBUSY);
        }
        let now = *self.power.lock();
        let r = match (now, on) {
            (Power::On, true) | (Power::Off | Power::Failed(_), false) => Ok(()),
            (Power::On, false) => {
                // The SMMU loses what it was told with the domain's power.
                let _ = self.set_smmu(false);
                power::down(&self.clocks);
                *self.power.lock() = Power::Off;
                self.log(format_args!("always-on domain off"));
                Ok(())
            }
            (Power::Off | Power::Failed(_), true) => match power::up(&self.clocks) {
                Ok(()) => {
                    *self.power.lock() = Power::On;
                    self.identify();
                    Ok(())
                }
                Err(e) => {
                    *self.power.lock() = Power::Failed(e);
                    self.log(format_args!("always-on domain not started: {e:?}"));
                    Err(Errno::EIO)
                }
            },
        };
        self.changing.store(false, Ordering::Release);
        r
    }

    /// Reads what tells that the domain is on and what the SMMU is. The domain must be on.
    fn identify(&self) {
        let c = &self.clocks;
        let text = format!(
            "domain {:#010x} status {:#010x} unit clock {:#010x}; SMMU CR0 {:#010x} ID0 {:#010x} \
             ID1 {:#010x} ID2 {:#010x}",
            c.read(Reg::Graphics(0x106C)),
            c.read(Reg::Graphics(0x1540)),
            c.read(Reg::Graphics(0x1098)),
            self.smmu.0.read32(SMMU_CR0),
            self.smmu.0.read32(SMMU_ID0),
            self.smmu.0.read32(SMMU_ID1),
            self.smmu.0.read32(SMMU_ID2),
        );
        self.log(format_args!("always-on domain on: {text}"));
        *self.found.lock() = text;
    }
}

impl Device {
    /// Has the SMMU translate for the core and the management unit, through tables that map
    /// nothing yet, or takes it out of use. Called with `changing` held.
    fn set_smmu(&self, on: bool) -> Result<(), Errno> {
        if *self.power.lock() != Power::On {
            return if on { Err(Errno::ENXIO) } else { Ok(()) };
        }
        let io = &self.smmu;
        if !on {
            // Out of use before its tables go.
            let Some(was) = self.translating.lock().take() else {
                return Ok(());
            };
            let r = smmu::reset(io, &was.unit);
            self.log(format_args!("SMMU out of use: {r:?}"));
            if r.is_err() {
                // It may still walk them: they are never freed.
                core::mem::forget(was);
                return Err(Errno::EIO);
            }
            return Ok(());
        }
        if self.translating.lock().is_some() {
            return Ok(());
        }
        let refused = |e: smmu::Error| {
            self.log(format_args!("SMMU not programmed: {e:?}"));
            Errno::EIO
        };
        let unit = smmu::identify(io).map_err(refused)?;
        if u64::from(unit.span()) > SMMU_LEN {
            return Err(refused(smmu::Error::Unexpected(
                "banks beyond its registers",
            )));
        }
        let (Some(for_unit), Some(kernel)) =
            (PageTables::new(&self.tag), PageTables::new(&self.tag))
        else {
            self.log(format_args!("no memory for the SMMU's tables"));
            return Err(Errno::ENOMEM);
        };
        let roots = (for_unit.root, kernel.root);
        let programmed = smmu::reset(io, &unit)
            .and_then(|()| {
                let t = smmu::Tables::Split { kernel: roots.1 };
                smmu::program(io, &unit, smmu::CORE_BANK, t)
            })
            .and_then(|()| smmu::program(io, &unit, smmu::UNIT_BANK, smmu::Tables::Single(roots.0)))
            .and_then(|()| smmu::attach_streams(io, &unit));
        if let Err(e) = programmed {
            let _ = smmu::reset(io, &unit);
            // Whether it still walks them is not known.
            core::mem::forget((for_unit, kernel));
            return Err(refused(e));
        }
        *self.translating.lock() = Some(Translating {
            unit,
            tables: [for_unit, kernel],
        });
        // The handlers are installed, and find the unit above.
        smmu::report_faults(io, &unit, smmu::CORE_BANK);
        smmu::report_faults(io, &unit, smmu::UNIT_BANK);
        self.log(format_args!(
            "SMMU translating: {} stream matches, {} banks at {:#x}; tables at {:#x} and {:#x}",
            unit.matches, unit.banks, unit.banks_at, roots.0, roots.1,
        ));
        Ok(())
    }

    /// One change of the SMMU at a time, and none during a change of power.
    fn request_smmu(&self, on: bool) -> Result<(), Errno> {
        if self.changing.swap(true, Ordering::Acquire) {
            return Err(Errno::EBUSY);
        }
        let r = self.set_smmu(on);
        self.changing.store(false, Ordering::Release);
        r
    }
}

/// A fault interrupt of the core's bank (`line` 0) or the management unit's, in its thread.
/// Nothing is read unless the unit translates, so not while it has no power.
fn fault_thread(m: &Msm, line: usize, _: &Sleepable) {
    let d = &m.dev;
    let translating = d.translating.lock();
    let Some(t) = translating.as_ref() else {
        return;
    };
    let bank = if line == 0 {
        smmu::CORE_BANK
    } else {
        smmu::UNIT_BANK
    };
    let tables = [t.tables[0].pages.len(), t.tables[1].pages.len()];
    smmu::take_faults(&d.smmu, &t.unit, bank, &mut |f| {
        d.faults.fetch_add(1, Ordering::Relaxed);
        d.log(format_args!(
            "SMMU fault in bank {bank}: {} at {:#x} ({}), stream {:#x}, block {:#x}, table \
             {:#x} ({tables:?} table pages)",
            f.kind(),
            f.address,
            if f.write { "write" } else { "read" },
            f.stream,
            f.source,
            f.table,
        ));
    });
}

/// `msm0`.
pub struct Msm {
    dev: Arc<Device>,
    /// The fault interrupts, until they have their handlers.
    lines: SpinLock<Vec<IrqLine>>,
}

impl core::fmt::Debug for Msm {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Msm")
            .field("power", &*self.dev.power.lock())
            .finish_non_exhaustive()
    }
}

impl Driver for Msm {
    const NAME: &'static str = "msm";
    const IDS: Ids = Ids::Acpi(&[AcpiId::new("QCOM0636")]);

    fn describe(_: &Ident) -> String {
        "Qualcomm Adreno 690".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        // Mapped, and not touched: nothing here has power yet.
        let unit = cx.mmio_bytes(UNIT_WINDOW)?;
        if unit.len() < CLOCK_CONTROLLER + CLOCK_CONTROLLER_LEN {
            return Err(AttachError::Device("management unit window too small"));
        }
        let [a, b] = GLOBAL_WINDOWS;
        let global = [
            cx.mmio_bytes_at(u64::from(a.0), u64::from(a.1))?,
            cx.mmio_bytes_at(u64::from(b.0), u64::from(b.1))?,
        ];
        let smmu = Smmu(cx.mmio_bytes_at(smmu::BASE, SMMU_LEN)?);
        // The SMMU's tables: below what it puts out.
        let tag = cx.dma_tag(DmaConstraints {
            addr_bits: 36,
            align: 0x1000,
            ..DmaConstraints::UNLIMITED
        })?;
        let lines = alloc::vec![cx.irq(FAULT_LINES[0])?, cx.irq(FAULT_LINES[1])?];
        Ok(Self {
            dev: Arc::new(Device {
                unit: cx.unit(),
                clocks: Clocks { global, unit },
                smmu,
                tag,
                translating: SpinLock::new(None),
                faults: AtomicU64::new(0),
                power: SpinLock::new(Power::Off),
                changing: AtomicBool::new(false),
                found: SpinLock::new(String::new()),
            }),
            lines: SpinLock::new(lines),
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        let lines: Vec<IrqLine> = core::mem::take(&mut *self.lines.lock());
        for (bank, line) in lines.into_iter().enumerate() {
            cx.interrupt(line, None, Some(fault_thread), bank)?;
        }
        let unit = self.dev.unit;
        let smmu_dev = Arc::clone(&self.dev);
        let (show, set, found) = (
            Arc::clone(&self.dev),
            Arc::clone(&self.dev),
            Arc::clone(&self.dev),
        );
        bus::manager().sysctl(cx.sleepable(), &mut |t| {
            let Some(node) = bus::device_node(t, Self::NAME, unit) else {
                return;
            };
            let (show, set, found) = (Arc::clone(&show), Arc::clone(&set), Arc::clone(&found));
            let _ = t.add_writable(
                node,
                sysctl::Number::Auto,
                "power",
                "Whether the always-on domain has power (write 1 to switch it on, 0 off)",
                0,
                sysctl::Value::Int(Box::new(move || i32::from(*show.power.lock() == Power::On))),
                sysctl::int_writer(move |v| match v {
                    0 => set.set_power(false),
                    1 => set.set_power(true),
                    _ => Err(Errno::EINVAL),
                }),
            );
            let (smmu_show, smmu_set, faults) = (
                Arc::clone(&smmu_dev),
                Arc::clone(&smmu_dev),
                Arc::clone(&smmu_dev),
            );
            let _ = t.add_writable(
                node,
                sysctl::Number::Auto,
                "smmu",
                "Whether the graphics SMMU translates (write 1 to program it, 0 to take it out of \
                 use); the always-on domain must have power",
                0,
                sysctl::Value::Int(Box::new(move || {
                    i32::from(smmu_show.translating.lock().is_some())
                })),
                sysctl::int_writer(move |v| match v {
                    0 => smmu_set.request_smmu(false),
                    1 => smmu_set.request_smmu(true),
                    _ => Err(Errno::EINVAL),
                }),
            );
            let _ = t.add_value(
                node,
                sysctl::Number::Auto,
                "smmu_faults",
                "Faults the graphics SMMU reported",
                sysctl::Value::Ulong(Box::new(move || faults.faults.load(Ordering::Relaxed))),
            );
            let _ = t.add_value(
                node,
                sysctl::Number::Auto,
                "found",
                "What was read when the always-on domain came on",
                sysctl::Value::Str(Box::new(move |out| out.push_str(&found.found.lock()))),
            );
        });
        Ok(())
    }

    fn stop(&self, _: &mut StopCx<'_>, _: StopReason) {
        // As firmware left it, for whatever starts next. A change under way has the registers.
        let _ = self.dev.set_power(false);
    }
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<Msm>();
