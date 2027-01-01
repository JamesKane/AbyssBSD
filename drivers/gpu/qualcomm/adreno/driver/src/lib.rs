// SPDX-License-Identifier: BSD-2-Clause
//! `msm`: Qualcomm's Adreno 690, the graphics processor of the SC8280XP (ACPI `QCOM0636`, on
//! the Radxa Dragon Q8B).
//!
//! Firmware leaves the whole of it without power. So far the driver can bring up the domain
//! that holds the management unit, the graphics clock controller and the graphics SMMU
//! (`dev.msm.N.power`), program that SMMU for the core and the management unit
//! (`dev.msm.N.smmu`), and start the management unit from its firmware and ask it for the
//! core's highest level (`dev.msm.N.gmu`, which does the other two as well;
//! `dev.msm.N.gmu_status` says how it went). It does each only when its sysctl is written, never
//! at attach: a wrong access to this hardware resets the machine, and a driver that did that at
//! attach would keep an installed kernel from starting.
//!
//! The ACPI device stands for the display and the video codec as well; this driver takes of
//! its resources only the graphics processor's. The global clock controller's registers and the
//! SMMU's are in none of them, and are mapped by address; the SMMU's fault interrupts are added
//! to the device by the platform description.
//!
//! Behavior reference: the clean-room specification in
//! `~/Projects/OS/chinese-wall/specs/adreno-a690` (chapters 01 and 02); Arm IHI 0062 for where an SMMU's
//! context banks are. FreeBSD has no driver.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod unit;

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use abi::errno::Errno;
use adreno::power::{self, GLOBAL_WINDOWS, Io, Reg};
use adreno::smmu;
use adreno::{gmu, gmu_fw, hfi};
use bus::{
    AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, IrqLine, MmioGrant, StartCx, StopCx,
    StopReason,
};
use devtree::ids::AcpiId;
use pt::indirect::Tables;
use regs::Bytes;
use sched::{Sleepable, Thread, WaitQueue};
use sync::SpinLock;
use vm::dma::{Coherency, DmaCoherent, DmaConstraints, DmaTag};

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

/// Of the device's memory resources: the core, the domain controller's part for it, and the
/// block that sequences the management unit's power requests.
const CORE_WINDOW: usize = 2;
const DOMAINS_WINDOW: usize = 4;
const SEQUENCER_WINDOW: usize = 7;

/// The core's level asked for once the unit runs: the highest, 690 MHz. There is no governor.
const LEVEL: u32 = 8;

/// What the worker is asked.
const ASK_NOTHING: u32 = 0;
const ASK_START: u32 = 1;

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
    tables: [PageTables; 2],
    /// The management unit's buffers are in its table.
    unit_mapped: bool,
}

/// A management unit that runs.
struct Running {
    messages: gmu::Messages,
    version: gmu_fw::Version,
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
    sequencer: MmioGrant<Bytes>,
    domains: MmioGrant<Bytes>,
    core: MmioGrant<Bytes>,
    command_db: Option<MmioGrant<Bytes>>,
    /// The management unit's buffers, from its first start on.
    memory: SpinLock<Option<Arc<unit::Memory>>>,
    running: SpinLock<Option<Running>>,
    /// The sequencer has its one-time programming; lost with the domain's power.
    sequencer_set: AtomicBool,
    /// How the unit's last start or stop went.
    status: SpinLock<String>,
    /// What the worker is to do, and what wakes it.
    ask: AtomicU32,
    queue: WaitQueue,
    exit: AtomicBool,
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
        let r = self.power_held(on);
        self.changing.store(false, Ordering::Release);
        r
    }

    /// [`Device::set_power`], with `changing` held.
    fn power_held(&self, on: bool) -> Result<(), Errno> {
        let now = *self.power.lock();
        match (now, on) {
            (Power::On, true) | (Power::Off | Power::Failed(_), false) => Ok(()),
            (Power::On, false) => {
                // The SMMU loses what it was told with the domain's power.
                let _ = self.set_smmu(false);
                power::down(&self.clocks);
                self.sequencer_set.store(false, Ordering::Release);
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
        }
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
            // The management unit reaches its memory through it.
            self.stop_unit();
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
            unit_mapped: false,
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

impl Device {
    fn unit_regs(&self) -> unit::Regs<'_> {
        unit::Regs {
            window: &self.clocks.unit,
            sequencer: &self.sequencer,
            domains: &self.domains,
            core: &self.core,
        }
    }

    /// Puts the unit's buffers in its table, once per programming of the SMMU.
    fn map_unit(&self, memory: &unit::Memory) -> Result<(), &'static str> {
        // Out of the lock while it changes: mapping allocates. Nothing faults meanwhile, as
        // the unit does not run.
        let Some(mut t) = self.translating.lock().take() else {
            return Err("the SMMU does not translate");
        };
        let mut r = Ok(());
        if !t.unit_mapped {
            let table = &mut t.tables[0];
            let mut mem = TableMem {
                tag: &self.tag,
                pages: &mut table.pages,
            };
            for (at, pa, len, privileged) in memory.mappings() {
                let page = smmu::page(smmu::Map {
                    privileged,
                    read_only: false,
                    cached: false,
                });
                let (at, len) = (u64::from(at), u64::from(len).next_multiple_of(0x1000));
                if pt::indirect::map(&mut mem, table.root, smmu::VA_BITS, at, pa, len, page)
                    .is_err()
                {
                    r = Err("the unit's buffers could not be mapped");
                    break;
                }
            }
            t.unit_mapped = r.is_ok();
        }
        *self.translating.lock() = Some(t);
        r
    }

    /// Starts the management unit, with everything it needs first. Called with `changing`
    /// held, from the worker.
    fn start_unit(&self, s: &Sleepable) -> Result<String, String> {
        if let Some(r) = self.running.lock().as_ref() {
            return Ok(format!("running already, firmware {:#x}", r.version.0));
        }
        self.power_held(true)
            .map_err(|e| format!("no power: {e:?}"))?;
        self.set_smmu(true).map_err(|e| format!("no SMMU: {e:?}"))?;
        let image = drm::read_firmware(s, gmu_fw::NAME)
            .map_err(|e| format!("no firmware {}: {e:?}", gmu_fw::NAME))?;
        // Read in a statement of its own: the lock must be free again before it is taken to
        // store the buffers.
        let existing = self.memory.lock().clone();
        let memory = match existing {
            Some(m) => m,
            None => {
                let m = Arc::new(
                    unit::Memory::new(&self.tag).ok_or("no memory for the unit's buffers")?,
                );
                *self.memory.lock() = Some(Arc::clone(&m));
                m
            }
        };
        if let Err(e) = self.map_unit(&memory) {
            // A table half filled is not filled again: a new one next time.
            let _ = self.set_smmu(false);
            return Err(e.into());
        }
        let told = unit::told(self.command_db.as_ref()).ok_or("no levels for the unit")?;
        let io = self.unit_regs();
        if !self.sequencer_set.load(Ordering::Acquire) {
            gmu::setup(&io).map_err(|e| format!("sequencer setup: {e:?}"))?;
            self.sequencer_set.store(true, Ordering::Release);
        }
        memory.clear_queues();
        let queues = unit::Queues(&memory.queues);
        hfi::init(&queues, unit::QUEUES_AT);
        let start = gmu::Start {
            image: &image,
            queues_at: unit::QUEUES_AT,
            log_at: unit::LOG_AT,
            core_levels: &told.core,
            unit_levels: &told.unit,
            bus: told.bus,
        };
        let (mut messages, version) = gmu::start(&io, &*memory, &queues, &start).map_err(|e| {
            let mut head = [0u8; 48];
            memory.log_head(&mut head);
            format!(
                "start failed: {e:?}; alarms {:#x}, log {head:02x?}",
                gmu::take_alarms(&io)
            )
        })?;
        // The unit's interrupts stay masked: what they would report is read with the status.
        let level = gmu::set_level(&io, &queues, &mut messages, LEVEL);
        let text = format!(
            "running, firmware {}.{}.{} ({:#x}), levels from {}, level {LEVEL}: {level:?}; {} \
             reports, {} stale answers",
            version.major(),
            version.minor(),
            version.step(),
            version.0,
            told.from,
            messages.faults,
            messages.stale,
        );
        *self.running.lock() = Some(Running { messages, version });
        Ok(text)
    }

    /// Stops the management unit if it runs, by force if it does not go along. Called with
    /// `changing` held.
    fn stop_unit(&self) {
        let Some(mut was) = self.running.lock().take() else {
            return;
        };
        let Some(memory) = self.memory.lock().clone() else {
            return;
        };
        let (io, queues) = (self.unit_regs(), unit::Queues(&memory.queues));
        // The core was never started: the driver cannot yet.
        let how = match gmu::stop(&io, &queues, &mut was.messages, gmu::Core::Untouched) {
            Ok(()) => "stopped".into(),
            Err(e) => {
                gmu::force_off(&io, &queues, gmu::Core::Untouched);
                format!("forced off after {e:?}")
            }
        };
        self.log(format_args!("management unit {how}"));
        *self.status.lock() = how;
    }

    /// The unit's state for `gmu_status`: how its last change went, and, while it runs, what
    /// its masked interrupts would have reported.
    fn unit_status(&self) -> String {
        let mut text = self.status.lock().clone();
        if self.changing.swap(true, Ordering::Acquire) {
            return text;
        }
        if self.running.lock().is_some() && *self.power.lock() == Power::On {
            let io = self.unit_regs();
            let (alarms, events) = (gmu::take_alarms(&io), gmu::take_events(&io));
            text.push_str(&format!(
                "; alarms {alarms:#x}{}, events {events:#x}{}",
                if alarms & gmu::AO_WATCHDOG != 0 {
                    " (watchdog: dead)"
                } else {
                    ""
                },
                if events & gmu::TO_HOST_FAULT != 0 {
                    " (fault: dead)"
                } else {
                    ""
                },
            ));
        }
        self.changing.store(false, Ordering::Release);
        text
    }
}

/// The driver's thread: it does what needs a thread that may sleep, the unit's start, which
/// reads a file.
fn worker(d: &Arc<Device>, s: &Sleepable) {
    loop {
        let mut wake =
            || d.ask.load(Ordering::Acquire) != ASK_NOTHING || d.exit.load(Ordering::Acquire);
        bus::manager().wait_timeout(s, &d.queue, &mut wake, u64::MAX / 2);
        if d.exit.load(Ordering::Acquire) {
            return;
        }
        if d.ask.swap(ASK_NOTHING, Ordering::AcqRel) != ASK_START {
            continue;
        }
        if d.changing.swap(true, Ordering::Acquire) {
            *d.status.lock() = "not started: another change was under way".into();
            continue;
        }
        let text = match d.start_unit(s) {
            Ok(t) => t,
            Err(t) => t,
        };
        d.changing.store(false, Ordering::Release);
        d.log(format_args!("management unit: {text}"));
        *d.status.lock() = text;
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
    thread: SpinLock<Option<Arc<Thread>>>,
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
        // Firmware's own code names two small regions inside the core's registers (on the
        // Radxa Dragon Q8B at 0x3D23000 and 0x3D24000), which the driver does not use.
        let (core, domains, sequencer) = (
            cx.mmio_bytes_shared(CORE_WINDOW)?,
            cx.mmio_bytes(DOMAINS_WINDOW)?,
            cx.mmio_bytes(SEQUENCER_WINDOW)?,
        );
        bus::manager().log(format_args!(
            "msm{}: core {:#x} {:?}, domain controller {:#x} {:?}, sequencer {:#x} {:?}",
            cx.unit(),
            core.phys(),
            core.sharing(),
            domains.phys(),
            domains.sharing(),
            sequencer.phys(),
            sequencer.sharing(),
        ));
        // Firmware's table of power resources, where it may be mapped; there are the board's
        // values otherwise.
        let command_db = cx
            .mmio_bytes_at(unit::COMMAND_DB.0, unit::COMMAND_DB.1)
            .ok();
        // The SMMU's tables and the management unit's memory: below what the SMMU puts out,
        // and not cached by the CPU, as nothing that reads them looks in its caches.
        let tag = cx.dma_tag(DmaConstraints {
            addr_bits: 36,
            align: 0x1000,
            coherency: Coherency::NonCoherent,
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
                sequencer,
                domains,
                core,
                command_db,
                memory: SpinLock::new(None),
                running: SpinLock::new(None),
                sequencer_set: AtomicBool::new(false),
                status: SpinLock::new("not started".into()),
                ask: AtomicU32::new(ASK_NOTHING),
                queue: WaitQueue::new(),
                exit: AtomicBool::new(false),
            }),
            lines: SpinLock::new(lines),
            thread: SpinLock::new(None),
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        let lines: Vec<IrqLine> = core::mem::take(&mut *self.lines.lock());
        for (bank, line) in lines.into_iter().enumerate() {
            cx.interrupt(line, None, Some(fault_thread), bank)?;
        }
        let d = Arc::clone(&self.dev);
        let thread = sched::Builder::new("msm")
            .priority(sched::Priority::KERNEL)
            .spawn(move |s| worker(&d, s))
            .map_err(|_| AttachError::NoMemory)?;
        *self.thread.lock() = Some(thread);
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
            let (unit_show, unit_set, unit_status) = (
                Arc::clone(&smmu_dev),
                Arc::clone(&smmu_dev),
                Arc::clone(&smmu_dev),
            );
            let _ = t.add_writable(
                node,
                sysctl::Number::Auto,
                "gmu",
                "Whether the management unit runs (write 1 to start it, with the domain's power \
                 and the SMMU if they are off; 0 to stop it); gmu_status says how a start went",
                0,
                sysctl::Value::Int(Box::new(move || {
                    i32::from(unit_show.running.lock().is_some())
                })),
                sysctl::int_writer(move |v| match v {
                    0 => {
                        if unit_set.changing.swap(true, Ordering::Acquire) {
                            return Err(Errno::EBUSY);
                        }
                        unit_set.stop_unit();
                        unit_set.changing.store(false, Ordering::Release);
                        Ok(())
                    }
                    1 => {
                        *unit_set.status.lock() = "starting".into();
                        unit_set.ask.store(ASK_START, Ordering::Release);
                        unit_set.queue.wake_all();
                        Ok(())
                    }
                    _ => Err(Errno::EINVAL),
                }),
            );
            let _ = t.add_value(
                node,
                sysctl::Number::Auto,
                "gmu_status",
                "How the management unit's last start or stop went",
                sysctl::Value::Str(Box::new(move |out| {
                    out.push_str(&unit_status.unit_status())
                })),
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

    fn stop(&self, cx: &mut StopCx<'_>, _: StopReason) {
        // The thread first: a start under way finishes before what it uses goes.
        self.dev.exit.store(true, Ordering::Release);
        self.dev.queue.wake_all();
        let thread = self.thread.lock().take();
        if let Some(t) = thread {
            t.join(cx.sleepable());
        }
        // As firmware left it, for whatever starts next: the unit, the SMMU and the power, in
        // that order.
        let _ = self.dev.set_power(false);
    }
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<Msm>();
