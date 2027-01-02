// SPDX-License-Identifier: BSD-2-Clause
//! `msm`: Qualcomm's Adreno 690, the graphics processor of the SC8280XP (ACPI `QCOM0636`, on
//! the Radxa Dragon Q8B).
//!
//! Firmware leaves the whole of it without power. So far the driver can bring up the domain
//! that holds the management unit, the graphics clock controller and the graphics SMMU
//! (`dev.msm.N.power`), program that SMMU for the core and the management unit
//! (`dev.msm.N.smmu`), and start the management unit from its firmware and ask it for the
//! core's highest level (`dev.msm.N.gmu`, which does the other two as well;
//! `dev.msm.N.gmu_status` says how it went), and start the 3D core: its microcode, its ring,
//! the zap shader that lets it leave its secure mode, and one submission with no commands of a
//! process's, to see that the command processor runs (`dev.msm.N.core`, which does all of the
//! above; `dev.msm.N.core_status`). It does each only when its sysctl is written, never at
//! attach: a wrong access to this hardware resets the machine, and a driver that did that at
//! attach would keep an installed kernel from starting.
//!
//! The ACPI device stands for the display and the video codec as well. Of the codec there is
//! its power, switched by hand ([`video`], `dev.msm.N.video`). The global clock controller's
//! registers and the SMMU's are in none of the device's resources, and are mapped by address;
//! the SMMU's fault interrupts are added to the device by the platform description.
//!
//! Behavior reference: the clean-room specification in
//! `~/Projects/OS/chinese-wall/specs/adreno-a690` (chapters 01 to 03); Arm IHI 0062 for where an SMMU's
//! context banks are. FreeBSD has no driver.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod display;
mod engine;
mod render;
mod unit;
mod video;

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, VecDeque};
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use abi::errno::Errno;
use adreno::power::{self, GLOBAL_WINDOWS, Io, Reg};
use adreno::smmu;
use adreno::{core3d, gmu, gmu_fw, hfi, ring};
use bus::{
    AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, IrqLine, MmioGrant, StartCx, StopCx,
    StopReason,
};
use devtree::ids::AcpiId;
use pt::indirect::Tables;
use qcom_scm::{Call, Peripheral, image};
use regs::Bytes;
use sched::lock::{LockClass, Mutex};
use sched::{Sleepable, Thread, WaitQueue};
use sync::SpinLock;
use vm::dma::{Coherency, DmaCoherent, DmaConstraints, DmaTag};

/// Of the device's memory resources, the display subsystem's.
const DISPLAY_WINDOW: usize = 0;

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
/// The 3D core's interrupt.
const CORE_LINE: usize = 3;
/// The display subsystem's interrupt.
const DISPLAY_LINE: usize = 0;
/// The video codec's interrupt.
const VIDEO_LINE: usize = 5;
/// How long frames are counted for to learn how long one lasts, in nanoseconds, and what a
/// frame is taken to last where none is counted: a sixtieth of a second.
const MEASURE_NS: u64 = 250_000_000;
const ASSUMED_FRAME_NS: u64 = 16_666_667;
/// How many interrupts of the display in a row may be for nothing the driver knows.
const STRAY_INTERRUPTS: u64 = 64;
/// The shortest frame believed, in nanoseconds: 500 a second.
const SHORTEST_FRAME_NS: u64 = 2_000_000;
/// Of its memory resources, the zap shader's memory, which the platform description adds
/// after firmware's ten.
const ZAP_WINDOW: usize = 10;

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
/// The unit, then the core.
const ASK_CORE: u32 = 2;
/// The video codec's power, on and off.
const ASK_VIDEO_ON: u32 = 3;
const ASK_VIDEO_OFF: u32 = 4;
/// The video codec's rails, and nothing of the codec.
const ASK_VIDEO_RAILS: u32 = 5;
/// The memory the video codec shares with its firmware, through the main SMMU, and nothing
/// of the codec.
const ASK_VIDEO_MEMORY: u32 = 6;
/// The video codec's firmware, with all that comes before it.
const ASK_VIDEO_FIRMWARE: u32 = 7;
/// One picture decoded from a test stream, by a firmware that runs.
const ASK_VIDEO_DECODE: u32 = 8;
const ASK_VIDEO_DECODE_LAST: u32 = 10;
/// The test streams, under the firmware directory, that `video=5`, `6` and `7` decode: one
/// H.264 picture with its parameter sets, sixty small ones, thirty large ones.
const TEST_STREAMS: [&str; 3] = ["test/one.h264", "test/many.h264", "test/hd.h264"];

/// How long the test submission may take, in milliseconds.
const SUBMISSION_MS: u32 = 1000;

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

/// A set of page tables, in memory the SMMU reaches: each table by its address.
pub(crate) struct PageTables {
    pub(crate) pages: BTreeMap<u64, DmaCoherent<u64>>,
    pub(crate) root: u64,
}

pub(crate) struct TableMem<'a> {
    pub(crate) tag: &'a DmaTag,
    pub(crate) pages: &'a mut BTreeMap<u64, DmaCoherent<u64>>,
}

/// The render side's lock: taken before the device's spin locks, and held while memory is
/// allocated.
static RENDER_LOCK: LockClass = LockClass::new("msm render", 412);

/// How often the worker looks at a ring that has submissions in it, in nanoseconds, and how
/// many looks in a row a submission that still moves may take.
const WATCH_NS: u64 = 500_000_000;
const GRANTS: u32 = 3;

impl Tables for TableMem<'_> {
    fn alloc(&mut self) -> Option<u64> {
        let p = self.tag.coherent::<u64>(512).ok()?;
        let pa = p.bus_addr();
        // Below what the unit puts out, and a whole page: the tag saw to both.
        if pa >= smmu::REACH || pa & 0xFFF != 0 {
            return None;
        }
        self.pages.insert(pa, p);
        Some(pa)
    }

    // Every table address a walk meets is one `alloc` gave: a miss reads as empty.
    fn read(&self, table: u64, index: usize) -> u64 {
        self.pages.get(&table).map_or(0, |p| p.read(index))
    }

    fn write(&mut self, table: u64, index: usize, desc: u64) {
        if let Some(p) = self.pages.get(&table) {
            p.write(index, desc);
        }
    }
}

impl PageTables {
    pub(crate) fn new(tag: &DmaTag) -> Option<Self> {
        let mut pages = BTreeMap::new();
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
    /// The core's buffers are in its upper table.
    core_mapped: bool,
    /// The lower half of the core's bank is open: a process's table was written to it.
    lower: bool,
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
    command_db: Option<Vec<u8>>,
    /// The video codec, where firmware describes its registers.
    video: Option<video::Video>,
    /// The display subsystem's registers, where firmware describes them.
    display: Option<MmioGrant<Bytes>>,
    /// The display pipeline taken over from firmware, while the card shows on it.
    pipeline: SpinLock<Option<qcom_dpu::Pipeline>>,
    /// The monitor's identification, once read, and whether the side channel is in use.
    edid: SpinLock<Option<Vec<u8>>>,
    side_channel_busy: AtomicBool,
    /// Frames counted while one is timed: how many, and when the first and the last began;
    /// and how many of the display's interrupts in a row were for nothing known.
    frames: [AtomicU64; 4],
    /// The management unit's buffers, from its first start on.
    memory: SpinLock<Option<Arc<unit::Memory>>>,
    running: SpinLock<Option<Running>>,
    /// The sequencer has its one-time programming; lost with the domain's power.
    sequencer_set: AtomicBool,
    /// How the unit's last start or stop went.
    status: SpinLock<String>,
    /// The core's buffers, from its first start on, and the host's side of its ring.
    engine: SpinLock<Option<Arc<engine::Memory>>>,
    ring: SpinLock<ring::Ring>,
    /// Whether the core's registers were used since the unit started, and how that went. The
    /// core's interrupt reads them only while this says `Started`, and under this lock.
    core_state: SpinLock<gmu::Core>,
    core_status: SpinLock<String>,
    /// The core's interrupts: every kind seen, and how many said that a submission finished.
    core_interrupts: AtomicU32,
    fences: AtomicU64,
    /// The zap shader: its name for this board, its memory until the image is in it, and
    /// whether the secure world was asked to take it.
    zap_name: Option<String>,
    zap_window: SpinLock<Option<engine::Window>>,
    zap_asked: AtomicBool,
    /// The render side: the files' tables and buffers; the submissions in the ring, oldest
    /// first; what wakes those who wait for one; and what closed files and handles left to do.
    gpu: Mutex<render::Gpu>,
    pending: SpinLock<VecDeque<render::Pending>>,
    done: WaitQueue,
    wakers: SpinLock<Vec<Arc<dyn vfs::event::Wake>>>,
    closed: SpinLock<VecDeque<render::Closed>>,
    open_files: AtomicU32,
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
            core_mapped: false,
            lower: false,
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
        let told = unit::told(self.command_db.as_deref()).ok_or("no levels for the unit")?;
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

    /// Puts the core's buffers in the upper table of its bank, once per programming of the
    /// SMMU.
    fn map_core(&self, memory: &engine::Memory) -> Result<(), &'static str> {
        // As in `map_unit`: nothing walks the table while the core does not run.
        let Some(mut t) = self.translating.lock().take() else {
            return Err("the SMMU does not translate");
        };
        let mut r = Ok(());
        if !t.core_mapped {
            let table = &mut t.tables[1];
            let mut mem = TableMem {
                tag: &self.tag,
                pages: &mut table.pages,
            };
            for (at, pa, len, how) in memory.mappings() {
                // The table is indexed by what is below the bit that selects it.
                let (at, len) = (at - smmu::KERNEL_BASE, len.next_multiple_of(0x1000));
                let page = smmu::page(how);
                if pt::indirect::map(&mut mem, table.root, smmu::VA_BITS, at, pa, len, page)
                    .is_err()
                {
                    r = Err("the core's buffers could not be mapped");
                    break;
                }
            }
            t.core_mapped = r.is_ok();
        }
        *self.translating.lock() = Some(t);
        r
    }

    /// Starts the 3D core and has it run one submission with no commands in it. The unit
    /// runs. Called with `changing` held, from the worker.
    fn start_core(&self, s: &Sleepable) -> Result<String, String> {
        if *self.core_state.lock() == gmu::Core::Started {
            return Ok("running already".into());
        }
        if self.running.lock().is_none() {
            return Err("the management unit does not run".into());
        }
        let existing = self.engine.lock().clone();
        let memory = match existing {
            Some(m) => m,
            None => {
                let file = drm::read_firmware(s, engine::MICROCODE)
                    .map_err(|e| format!("no microcode {}: {e:?}", engine::MICROCODE))?;
                let m = Arc::new(engine::Memory::new(&self.tag, &file)?);
                *self.engine.lock() = Some(Arc::clone(&m));
                m
            }
        };
        if let Err(e) = self.map_core(&memory) {
            return Err(e.into());
        }
        // Read before the core's power is held, not while.
        let zap = match (&self.zap_name, self.zap_asked.load(Ordering::Acquire)) {
            (Some(name), false) => {
                drm::read_firmware(s, name).map_err(|e| format!("no zap shader {name}: {e:?}"))
            }
            (None, false) => Err("no zap shader is known for this board".into()),
            (_, true) => Err("asked of the secure world before".into()),
        };
        let mut world = World {
            dev: self,
            s,
            zap,
            notes: String::new(),
        };
        let io = self.unit_regs();
        // A copy: the start waits, and no lock is held meanwhile. `changing` keeps others out.
        let mut ring = *self.ring.lock();
        // From here the core's interrupt may read its registers: it is unmasked on the way.
        *self.core_state.lock() = gmu::Core::Started;
        let started = core3d::start(&io, &mut ring, &*memory, &engine::AT, &mut world);
        let notes = world.notes;
        if let Err(e) = started {
            let touched = !matches!(e, core3d::Error::Hold(_));
            if touched {
                // Whatever of it runs is stopped, and says nothing more.
                if gmu::hold(&io, gmu::Hold::Core).is_ok() {
                    core3d::halt(&io);
                    gmu::release(&io, gmu::Hold::Core);
                }
            }
            *self.core_state.lock() = if touched {
                gmu::Core::Hung
            } else {
                gmu::Core::Untouched
            };
            *self.ring.lock() = ring;
            return Err(format!(
                "not started: {e:?};{notes} interrupts {:#x}",
                self.core_interrupts.load(Ordering::Relaxed)
            ));
        }

        if !self.pending.lock().is_empty() {
            // A restart with submissions to run again: their numbers are the next ones.
            *self.ring.lock() = ring;
            return Ok(format!("running;{notes} submissions wait to run again"));
        }
        // One submission with nothing of a process's in it: the counters, and the fence.
        let seq = ring.next_sequence();
        let packets = ring::submission(seq, engine::BOOKKEEPING_AT, None, &[]);
        let fences = self.fences.load(Ordering::Relaxed);
        let put = ring.put(&*memory, &packets);
        *self.ring.lock() = ring;
        if put.is_err() {
            return Err(format!("started;{notes} no room in the ring"));
        }
        core3d::kick(&io, &ring, &*memory);
        let mut waited = 0;
        while !ring::Ring::finished(&*memory, seq) && waited < SUBMISSION_MS {
            bus::manager().sleep_ms(s, 1);
            waited += 1;
        }
        let [cycles, cycles_end, ticks, ticks_end] = memory.statistics(seq);
        let seen = self.fences.load(Ordering::Relaxed) - fences;
        let text = format!(
            "{notes} submission {seq}: fence {}, after {waited} ms, {seen} fence interrupts, {} \
             cycles of the command processor, {} ticks of 19.2 MHz; interrupts {:#x}",
            ring::Memory::fence(&*memory),
            cycles_end.wrapping_sub(cycles),
            ticks_end.wrapping_sub(ticks),
            self.core_interrupts.load(Ordering::Relaxed),
        );
        if ring::Ring::finished(&*memory, seq) {
            Ok(format!("running;{text}"))
        } else {
            Err(format!("started, but the submission did not finish;{text}"))
        }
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
        // The core's interrupt reads nothing from here on.
        let core = core::mem::replace(&mut *self.core_state.lock(), gmu::Core::Untouched);
        let engine = self.engine.lock().clone();
        let mut core_note = "";
        if core == gmu::Core::Started {
            let ring = *self.ring.lock();
            if let Some(m) = engine.as_ref()
                && core3d::wait_idle(&io, &ring, &**m).is_err()
            {
                core_note = ", the core not at rest";
            }
            core3d::quiet(&io);
        }
        let how = match gmu::stop(&io, &queues, &mut was.messages, core) {
            Ok(()) => format!("stopped{core_note}"),
            Err(e) => {
                gmu::force_off(&io, &queues, core);
                format!("forced off after {e:?}{core_note}")
            }
        };
        if let Some(m) = engine.as_ref() {
            // The command processor stores its read pointer anew after the next start.
            ring::Memory::set_shadow(&**m, 0);
        }
        if core != gmu::Core::Untouched {
            *self.core_status.lock() = "stopped with the management unit".into();
        }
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

/// What the secure world does for a start of the core, and what came of it.
struct World<'a> {
    dev: &'a Device,
    s: &'a Sleepable,
    /// The zap shader's file, or why there is none to load.
    zap: Result<Vec<u8>, String>,
    notes: String,
}

impl World<'_> {
    /// Hands the zap shader to the secure world, which authenticates it. Asked once in the
    /// driver's life: an image it has taken stays.
    fn zap(&mut self) -> String {
        let file = match core::mem::replace(&mut self.zap, Err(String::new())) {
            Ok(f) => f,
            Err(why) => return why,
        };
        let Some(secure) = qcom_scm::secure() else {
            return "no Secure Channel Manager".into();
        };
        // Taken in its own statement: the lock is not held while the image is loaded.
        let window = self.dev.zap_window.lock().take();
        let Some(window) = window else {
            return "its memory is not the device's".into();
        };
        let image = match image::parse(&file, window.0.len() as u64) {
            Ok(i) => i,
            Err(e) => {
                let why = format!("not an image: {}", e.0);
                *self.dev.zap_window.lock() = Some(window);
                return why;
            }
        };
        let memory = (window.0.phys(), image.len);
        let mut window = Some(window);
        self.dev.zap_asked.store(true, Ordering::Release);
        let r = secure.start(
            self.s,
            Peripheral::Gpu,
            &image.metadata,
            memory,
            // Unmapped before the secure world owns it.
            &mut || {
                if let Some(w) = window.take() {
                    image::load(&image, &w);
                }
            },
        );
        match r {
            Ok(()) => "authenticated".into(),
            Err(e) => format!("{e:?}"),
        }
    }
}

impl core3d::Secure for World<'_> {
    fn allow_table_switches(&mut self, bank: u8) {
        let how = match qcom_scm::secure() {
            None => "no Secure Channel Manager".into(),
            Some(w) => match w.available(self.s, Call::AllowTableSwitches) {
                Ok(true) => format!("{:?}", w.allow_table_switches(self.s, bank)),
                no => format!("not a call of this firmware ({no:?})"),
            },
        };
        self.notes.push_str(&format!(" table switches: {how};"));
    }

    fn load_zap(&mut self) {
        let how = self.zap();
        self.notes.push_str(&format!(" zap shader: {how};"));
    }
}

/// The driver's thread: it does what needs a thread that may sleep, the unit's start, which
/// reads a file.
fn worker(d: &Arc<Device>, s: &Sleepable) {
    // What the ring's fence and the command processor's place were at the last look, and how
    // many looks in a row found the fence where it was.
    let mut seen: Option<(u32, [u32; 6])> = None;
    let mut grants = 0;
    loop {
        let watching = !d.pending.lock().is_empty();
        let mut wake = || {
            d.ask.load(Ordering::Acquire) != ASK_NOTHING
                || d.exit.load(Ordering::Acquire)
                || d.video.as_ref().is_some_and(video::Video::wants_thread)
                || (!watching && (!d.closed.lock().is_empty() || !d.pending.lock().is_empty()))
        };
        let limit = if watching { WATCH_NS } else { u64::MAX / 2 };
        let woken = bus::manager().wait_timeout(s, &d.queue, &mut wake, limit);
        if d.exit.load(Ordering::Acquire) {
            return;
        }
        d.settle(s);
        if let Some(video) = &d.video {
            video.attend(s);
        }
        // The memory of scan-out buffers that have gone.
        drm::gem::reclaim_runs(s);
        if watching && !woken {
            watch(d, s, &mut seen, &mut grants);
        } else if !watching {
            seen = None;
            grants = 0;
        }
        let ask = d.ask.swap(ASK_NOTHING, Ordering::AcqRel);
        if let (ASK_VIDEO_RAILS, Some(video)) = (ask, &d.video) {
            let text = match video::Video::rails(s) {
                Ok(()) => "rails raised; the codec is as it was".into(),
                Err(why) => format!("rails not raised: {why}"),
            };
            d.log(format_args!("video codec: {text}"));
            *video.status.lock() = text;
            continue;
        }
        if let (ASK_VIDEO_MEMORY, Some(video)) = (ask, &d.video) {
            let text = video.memory(s);
            d.log(format_args!("video codec: {text}"));
            continue;
        }
        if let (ASK_VIDEO_FIRMWARE, Some(video)) = (ask, &d.video) {
            let name = qcom_iris::boot::FIRMWARE;
            let file = drm::read_firmware(s, name).map_err(|e| format!("no {name}: {e:?}"));
            let text = video.run(s, file);
            d.log(format_args!("video codec: {text}"));
            continue;
        }
        if let (ASK_VIDEO_DECODE..=ASK_VIDEO_DECODE_LAST, Some(video)) = (ask, &d.video) {
            let name = TEST_STREAMS[(ask - ASK_VIDEO_DECODE) as usize];
            let file = drm::read_firmware(s, name).map_err(|e| format!("no {name}: {e:?}"));
            let text = video.decode(s, file);
            d.log(format_args!("video codec: {text}"));
            continue;
        }
        if let (ASK_VIDEO_ON | ASK_VIDEO_OFF, Some(video)) = (ask, &d.video) {
            let text = video.set(s, ask == ASK_VIDEO_ON);
            d.log(format_args!("video codec: {text}"));
            continue;
        }
        if ask != ASK_START && ask != ASK_CORE {
            continue;
        }
        if d.changing.swap(true, Ordering::Acquire) {
            let busy: String = "not started: another change was under way".into();
            if ask == ASK_CORE {
                *d.core_status.lock() = busy;
            } else {
                *d.status.lock() = busy;
            }
            continue;
        }
        let unit = d.start_unit(s);
        let core = (ask == ASK_CORE).then(|| match &unit {
            Ok(_) => d.start_core(s).unwrap_or_else(|t| t),
            Err(_) => "not started: the management unit did not start".into(),
        });
        d.changing.store(false, Ordering::Release);
        // A unit that ran already keeps the report of its start.
        let again = matches!(&unit, Ok(t) if t.starts_with("running already"));
        let text = unit.unwrap_or_else(|t| t);
        d.log(format_args!("management unit: {text}"));
        if !again {
            *d.status.lock() = text;
        }
        if let Some(text) = core {
            d.log(format_args!("core: {text}"));
            *d.core_status.lock() = text;
        }
    }
}

/// One look at a ring with submissions in it (03 §8.1): finishes what is done, in case an
/// interrupt was lost, and restarts a graphics processor that neither finished a submission
/// nor moved within the one it is in.
fn watch(d: &Arc<Device>, s: &Sleepable, seen: &mut Option<(u32, [u32; 6])>, grants: &mut u32) {
    d.complete();
    let Some(engine) = d.engine.lock().clone() else {
        return;
    };
    if d.pending.lock().is_empty() {
        *seen = None;
        *grants = 0;
        return;
    }
    let now = {
        let state = d.core_state.lock();
        if *state != gmu::Core::Started {
            return;
        }
        (
            ring::Memory::fence(&*engine),
            core3d::progress(&d.unit_regs()),
        )
    };
    let stuck = match *seen {
        Some((fence, place)) if fence == now.0 => {
            if place != now.1 && *grants < GRANTS {
                *grants += 1;
                false
            } else {
                true
            }
        }
        _ => {
            *grants = 0;
            false
        }
    };
    *seen = Some(now);
    if !stuck {
        return;
    }
    d.log(format_args!(
        "the graphics processor hangs: fence {}, command processor at {:x?}",
        now.0, now.1
    ));
    if d.changing.swap(true, Ordering::Acquire) {
        return;
    }
    d.recover(s);
    d.changing.store(false, Ordering::Release);
    *seen = None;
    *grants = 0;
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

/// The display subsystem's interrupt, in its thread.
fn display_thread(m: &Msm, _: usize, s: &Sleepable) {
    let d = &m.dev;
    let (Some(window), Some(p)) = (&d.display, *d.pipeline.lock()) else {
        return;
    };
    let io = display::Regs(window);
    let ev = p.interrupt(&io);
    // An interrupt that is nothing the driver knows would come again at once, for ever: after
    // a few in a row the display processor's are all turned off, and frames are timed.
    if ev == qcom_dpu::Events::default() {
        if d.frames[3].fetch_add(1, Ordering::AcqRel) == STRAY_INTERRUPTS {
            p.quiet(&io);
            d.log(format_args!(
                "the display's interrupt came {STRAY_INTERRUPTS} times for nothing: its \
                 interrupts are off"
            ));
        }
        return;
    }
    d.frames[3].store(0, Ordering::Release);
    // A DisplayPort controller's interrupts have no handler yet: one that raises any has
    // them turned off, or the line would stay raised.
    for n in 0..qcom_dpu::regs::DISPLAYPORT.len() {
        if ev.others & (1 << (qcom_dpu::regs::MDSS_INTR_DISPLAYPORT_SHIFT as usize + n)) != 0 {
            qcom_dpu::quiet_displayport(&io, n);
            d.log(format_args!(
                "DisplayPort controller {n} raised an interrupt: its interrupts are off"
            ));
        }
    }
    if ev.frame {
        let now = sched::now_ns();
        display::count_frame(d, now);
        let render = m.render.lock().clone();
        if let Some(display) = render.as_ref().and_then(|r| r.1.as_ref()) {
            display.frame(s, now);
        }
    }
}

/// The video codec's interrupt, in its thread.
fn video_thread(m: &Msm, _: usize, _: &Sleepable) {
    if let Some(video) = &m.dev.video {
        video.interrupt();
    }
}

/// The 3D core's interrupt, in its thread. Its registers are read only while the core is
/// started, which the lock held here keeps true for as long.
fn core_thread(m: &Msm, _: usize, _: &Sleepable) {
    let d = &m.dev;
    let (seen, error) = {
        let state = d.core_state.lock();
        if *state != gmu::Core::Started {
            return;
        }
        let io = d.unit_regs();
        let seen = core3d::take_interrupts(&io);
        let error = (seen & core3d::INT_CP_ERROR != 0).then(|| core3d::command_error(&io));
        (seen, error)
    };
    if seen == 0 {
        return;
    }
    d.core_interrupts.fetch_or(seen, Ordering::Relaxed);
    if seen & core3d::INT_FENCE != 0 {
        d.fences.fetch_add(1, Ordering::Relaxed);
        d.complete();
    }
    if seen & !core3d::INT_FENCE != 0 {
        d.log(format_args!(
            "core interrupt {seen:#x}{}{}{}; command processor {error:x?}",
            if seen & core3d::INT_HANG != 0 {
                " (hang)"
            } else {
                ""
            },
            if seen & core3d::INT_BUS_ERROR != 0 {
                " (bus error)"
            } else {
                ""
            },
            if seen & core3d::INT_OUT_OF_BOUNDS != 0 {
                " (out of bounds)"
            } else {
                ""
            },
        ));
    }
}

/// `msm0`.
pub struct Msm {
    dev: Arc<Device>,
    /// The fault interrupts, until they have their handlers.
    lines: SpinLock<Vec<IrqLine>>,
    /// The core's, until it has its own.
    core_line: SpinLock<Option<IrqLine>>,
    /// The video codec's interrupt, until it has its handler.
    video_line: SpinLock<Option<IrqLine>>,
    display_line: SpinLock<Option<IrqLine>>,
    /// The card's driver side, for the display's interrupt.
    render: SpinLock<Option<Arc<render::Render>>>,
    card: SpinLock<Option<Arc<drm::card::Card>>>,
    thread: SpinLock<Option<Arc<Thread>>>,
    /// The video decoder's node for programs.
    decoder: SpinLock<Option<Arc<v4l2::Unit>>>,
    /// The video encoder's.
    encoder: SpinLock<Option<Arc<v4l2::Unit>>>,
}

impl core::fmt::Debug for Msm {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Msm")
            .field("power", &*self.dev.power.lock())
            .finish_non_exhaustive()
    }
}

impl Msm {
    /// Takes over the display pipeline firmware left running, if there is one the driver can
    /// go on with: reads it, turns its interrupts off but the frame's, and times a frame.
    fn take_display(&self, cx: &mut StartCx<'_, Self>) -> Option<display::Display> {
        let d = &self.dev;
        let window = d.display.as_ref()?;
        let io = display::Regs(window);
        let pipeline = match qcom_dpu::adopt(&io) {
            Ok(p) => p,
            Err(e) => {
                d.log(format_args!("no display: {e}"));
                return None;
            }
        };
        pipeline.quiet(&io);
        *d.pipeline.lock() = Some(pipeline);
        let line = self.display_line.lock().take();
        let mut frame = None;
        if let Some(line) = line
            && cx.interrupt(line, None, Some(display_thread), 0).is_ok()
        {
            pipeline.frame_interrupt(&io, true);
            let waited = WaitQueue::new();
            bus::manager().wait_timeout(cx.sleepable(), &waited, &mut || false, MEASURE_NS);
            pipeline.frame_interrupt(&io, false);
            // Frames that come faster than any display's are an interrupt that does not
            // clear: timed frames, then, and the interrupt left off.
            frame = display::frame_ns(d).filter(|&ns| ns >= SHORTEST_FRAME_NS);
            if frame.is_none() {
                pipeline.quiet(&io);
            }
        }
        let mode = display::mode_of(&pipeline.timing, frame.unwrap_or(ASSUMED_FRAME_NS));
        d.log(format_args!(
            "display: {}x{}, {} kHz ({}), pipe {} on interface {}",
            mode.hdisplay,
            mode.vdisplay,
            mode.clock_khz,
            match frame {
                Some(ns) => format!("a frame lasts {ns} ns"),
                None => "no frame interrupt: 60 Hz assumed".into(),
            },
            pipeline.pipe().name,
            pipeline.interface,
        ));
        // The monitor's identification, for programs that ask what is connected.
        let said = display::identify(d);
        if d.edid.lock().is_none() {
            d.log(format_args!(
                "the monitor's identification was not read: {}",
                said.lines().last().unwrap_or_default()
            ));
        }
        match display::Display::new(d, pipeline, mode, frame.is_some()) {
            Ok(display) => Some(display),
            Err(e) => {
                d.log(format_args!("no display: {e:?}"));
                *d.pipeline.lock() = None;
                None
            }
        }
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
        // The power manager's driver has it where there is one.
        let command_db = qcom_rpmh::table().or_else(|| {
            let db = cx
                .mmio_bytes_at(unit::COMMAND_DB.0, unit::COMMAND_DB.1)
                .ok()?;
            Some((0..db.len()).map(|i| db.read8(i)).collect())
        });
        let video = match video::Video::new(cx) {
            Ok(v) => Some(v),
            Err(why) => {
                bus::manager().log(format_args!("msm{}: no video codec: {why}", cx.unit()));
                None
            }
        };
        // Firmware's display runs there; mapped, and read only when asked.
        let display = cx.mmio_bytes_shared(DISPLAY_WINDOW).ok();
        // The SMMU's tables and the management unit's memory: below what the SMMU puts out,
        // and not cached by the CPU, as nothing that reads them looks in its caches.
        // By physical address: the graphics SMMU is this driver's own, and the display's
        // stream firmware lets pass. The main SMMU translates the video codec's alone.
        let tag = cx.dma_tag_pass_through(DmaConstraints {
            addr_bits: 36,
            align: 0x1000,
            coherency: Coherency::NonCoherent,
            ..DmaConstraints::UNLIMITED
        })?;
        let lines = alloc::vec![cx.irq(FAULT_LINES[0])?, cx.irq(FAULT_LINES[1])?];
        let core_line = cx.irq(CORE_LINE)?;
        let video_line = cx.irq(VIDEO_LINE).ok();
        let display_line = cx.irq(DISPLAY_LINE).ok();
        // The zap shader is signed for a maker's boards: a board without a name for it, or
        // without the memory, starts its core without one, and the core says how that went.
        let zap_window = cx.mmio_bytes(ZAP_WINDOW).ok().map(engine::Window);
        let zap_name = acpi::properties::string(cx, "firmware-name");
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
                video,
                display,
                pipeline: SpinLock::new(None),
                edid: SpinLock::new(None),
                side_channel_busy: AtomicBool::new(false),
                frames: [const { AtomicU64::new(0) }; 4],
                memory: SpinLock::new(None),
                running: SpinLock::new(None),
                sequencer_set: AtomicBool::new(false),
                status: SpinLock::new("not started".into()),
                engine: SpinLock::new(None),
                ring: SpinLock::new(ring::Ring::default()),
                core_state: SpinLock::new(gmu::Core::Untouched),
                core_status: SpinLock::new("not started".into()),
                core_interrupts: AtomicU32::new(0),
                fences: AtomicU64::new(0),
                zap_name,
                zap_window: SpinLock::new(zap_window),
                zap_asked: AtomicBool::new(false),
                gpu: Mutex::new(&RENDER_LOCK, render::Gpu::default()),
                pending: SpinLock::new(VecDeque::new()),
                done: WaitQueue::new(),
                wakers: SpinLock::new(Vec::new()),
                closed: SpinLock::new(VecDeque::new()),
                open_files: AtomicU32::new(0),
                ask: AtomicU32::new(ASK_NOTHING),
                queue: WaitQueue::new(),
                exit: AtomicBool::new(false),
            }),
            lines: SpinLock::new(lines),
            core_line: SpinLock::new(Some(core_line)),
            video_line: SpinLock::new(video_line),
            display_line: SpinLock::new(display_line),
            render: SpinLock::new(None),
            card: SpinLock::new(None),
            thread: SpinLock::new(None),
            decoder: SpinLock::new(None),
            encoder: SpinLock::new(None),
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        let lines: Vec<IrqLine> = core::mem::take(&mut *self.lines.lock());
        for (bank, line) in lines.into_iter().enumerate() {
            cx.interrupt(line, None, Some(fault_thread), bank)?;
        }
        let core_line = self.core_line.lock().take();
        if let Some(line) = core_line {
            cx.interrupt(line, None, Some(core_thread), 0)?;
        }
        let video_line = self.video_line.lock().take();
        if let (Some(line), true) = (video_line, self.dev.video.is_some()) {
            cx.interrupt(line, None, Some(video_thread), 0)?;
        }
        let d = Arc::clone(&self.dev);
        let thread = sched::Builder::new("msm")
            .priority(sched::Priority::KERNEL)
            .spawn(move |s| worker(&d, s))
            .map_err(|_| AttachError::NoMemory)?;
        *self.thread.lock() = Some(thread);
        // The decoder for programs. Nothing of the codec is touched until one opens it.
        if self.dev.video.is_some() {
            let decoder = Arc::new(video::program::Decoder(Arc::clone(&self.dev)));
            match v4l2::register(decoder) {
                Ok(unit) => {
                    self.dev
                        .log(format_args!("video decoder at /dev/{}", unit.name()));
                    *self.decoder.lock() = Some(unit);
                }
                Err(e) => self.dev.log(format_args!("no video decoder node: {e:?}")),
            }
            let encoder = Arc::new(video::encoder::Encoder(Arc::clone(&self.dev)));
            match v4l2::register(encoder) {
                Ok(unit) => {
                    self.dev
                        .log(format_args!("video encoder at /dev/{}", unit.name()));
                    *self.encoder.lock() = Some(unit);
                }
                Err(e) => self.dev.log(format_args!("no video encoder node: {e:?}")),
            }
        }
        // The card: a render node, and the display firmware left running, if the driver can
        // go on with it. Nothing of the graphics processor is touched until a program asks.
        let display = self.take_display(cx);
        let shows = display.is_some();
        let render = Arc::new(render::Render(Arc::clone(&self.dev), display));
        match drm::register(Arc::clone(&render) as Arc<dyn drm::DrmDriver>) {
            Ok(card) => {
                card.publish_bus_info(cx.sleepable(), "platform:msm", shows);
                *self.card.lock() = Some(card);
                *self.render.lock() = Some(render);
                // The screen is the one firmware's framebuffer card stands for: that card
                // goes (docs/graphics/overview.md §7.5).
                if shows && drm::retire_firmware_cards(cx.sleepable()) > 0 {
                    self.dev
                        .log(format_args!("took over from the firmware framebuffer card"));
                }
            }
            Err(e) => self.dev.log(format_args!("no card: {e:?}")),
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
                    0 if set.open_files.load(Ordering::Acquire) != 0 => Err(Errno::EBUSY),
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
                    0 if smmu_set.open_files.load(Ordering::Acquire) != 0 => Err(Errno::EBUSY),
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
                    0 if unit_set.open_files.load(Ordering::Acquire) != 0 => Err(Errno::EBUSY),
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
            let render_status = Arc::clone(&smmu_dev);
        let shows = Arc::clone(&smmu_dev);
        let identifies = Arc::clone(&smmu_dev);
            let (core_show, core_set, core_status) = (
                Arc::clone(&smmu_dev),
                Arc::clone(&smmu_dev),
                Arc::clone(&smmu_dev),
            );
            let _ = t.add_writable(
                node,
                sysctl::Number::Auto,
                "core",
                "Whether the 3D core runs (write 1 to start it, with the management unit if that \
                 does not run, and to have it run one empty submission; 0 to stop both); \
                 core_status says how it went",
                0,
                sysctl::Value::Int(Box::new(move || {
                    i32::from(*core_show.core_state.lock() == gmu::Core::Started)
                })),
                sysctl::int_writer(move |v| match v {
                    0 if core_set.open_files.load(Ordering::Acquire) != 0 => Err(Errno::EBUSY),
                    0 => {
                        if core_set.changing.swap(true, Ordering::Acquire) {
                            return Err(Errno::EBUSY);
                        }
                        core_set.stop_unit();
                        core_set.changing.store(false, Ordering::Release);
                        Ok(())
                    }
                    1 => {
                        *core_set.core_status.lock() = "starting".into();
                        core_set.ask.store(ASK_CORE, Ordering::Release);
                        core_set.queue.wake_all();
                        Ok(())
                    }
                    _ => Err(Errno::EINVAL),
                }),
            );
            let _ = t.add_value(
                node,
                sysctl::Number::Auto,
                "core_status",
                "How the 3D core's last start went",
                sysctl::Value::Str(Box::new(move |out| {
                    out.push_str(&core_status.core_status.lock())
                })),
            );
            let _ = t.add_value(
                node,
                sysctl::Number::Auto,
                "render",
                "The render node's open files, submissions in the ring, closes not yet done, and the last sequence number",
                sysctl::Value::Str(Box::new(move |out| {
                    let d = &render_status;
                    out.push_str(&format!(
                        "{} files, {} pending, {} closes, sequence {}",
                        d.open_files.load(Ordering::Acquire),
                        d.pending.lock().len(),
                        d.closed.lock().len(),
                        d.ring.lock().sequence,
                    ));
                })),
            );
            let _ = t.add_value(
                node,
                sysctl::Number::Auto,
                "display",
                "The display pipeline firmware left running, and its registers",
                sysctl::Value::Str(Box::new(move |out| match &shows.display {
                    Some(window) => out.push_str(&display::describe(&display::Regs(window))),
                    None => out.push_str("no registers"),
                })),
            );
            let _ = t.add_value(
                node,
                sysctl::Number::Auto,
                "edid",
                "Reads the monitor's identification over the DisplayPort side channel",
                sysctl::Value::Str(Box::new(move |out| {
                    out.push_str(&display::identify(&identifies));
                })),
            );
            let (video_show, video_set, video_status) = (
                Arc::clone(&smmu_dev),
                Arc::clone(&smmu_dev),
                Arc::clone(&smmu_dev),
            );
            let video_registers = Arc::clone(&smmu_dev);
            let _ = t.add_value(
                node,
                sysctl::Number::Auto,
                "video_registers",
                "The clocks and power domains of the video codec, once it was switched on",
                sysctl::Value::Str(Box::new(move |out| {
                    if let Some(v) = &video_registers.video {
                        v.registers(out);
                    }
                })),
            );
            let _ = t.add_writable(
                node,
                sysctl::Number::Auto,
                "video",
                "Whether the video codec has power (write 1 to raise its rails and switch it on, \
                 2 to raise the rails only, 3 to share memory with it through the main SMMU and \
                 touch nothing else, 4 to start its firmware with all of that, 0 to switch it \
                 off; the rails and the memory stay); video_status says how that went",
                0,
                sysctl::Value::Int(Box::new(move || {
                    i32::from(
                        video_show
                            .video
                            .as_ref()
                            .is_some_and(|v| {
                                matches!(*v.state.lock(), video::State::On | video::State::Running)
                            }),
                    )
                })),
                sysctl::int_writer(move |v| {
                    let Some(video) = &video_set.video else {
                        return Err(Errno::ENXIO);
                    };
                    let ask = match v {
                        0 => ASK_VIDEO_OFF,
                        1 => ASK_VIDEO_ON,
                        2 => ASK_VIDEO_RAILS,
                        3 => ASK_VIDEO_MEMORY,
                        4 => ASK_VIDEO_FIRMWARE,
                        5 => ASK_VIDEO_DECODE,
                        6 => ASK_VIDEO_DECODE + 1,
                        7 => ASK_VIDEO_DECODE_LAST,
                        _ => return Err(Errno::EINVAL),
                    };
                    // One thing is asked of the worker at a time.
                    video_set
                        .ask
                        .compare_exchange(ASK_NOTHING, ask, Ordering::AcqRel, Ordering::Acquire)
                        .map_err(|_| Errno::EBUSY)?;
                    *video.status.lock() = "changing".into();
                    video_set.queue.wake_all();
                    Ok(())
                }),
            );
            let _ = t.add_value(
                node,
                sysctl::Number::Auto,
                "video_status",
                "How the video codec's last change of power went",
                sysctl::Value::Str(Box::new(move |out| match &video_status.video {
                    Some(v) => out.push_str(&v.status.lock()),
                    None => out.push_str("no video codec: see the attach messages"),
                })),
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
        // No new requests, then the thread: a start under way finishes before what it uses
        // goes.
        let card = self.card.lock().take();
        if let Some(card) = card {
            card.unregister(cx.sleepable());
        }
        // The display goes on as firmware left it, reading firmware's framebuffer, with its
        // interrupts off.
        let render = self.render.lock().take();
        if let Some(display) = render.as_ref().and_then(|r| r.1.as_ref())
            && !display.release()
        {
            cx.still_running("the display did not let go of a program's buffer");
        }
        let pipeline = self.dev.pipeline.lock().take();
        if let (Some(p), Some(window)) = (pipeline, &self.dev.display) {
            p.quiet(&display::Regs(window));
        }
        drop(render);
        // The codec's files end here: their queues stop, and their sessions are closed
        // below, when the thread that would do it is gone.
        for node in [&self.decoder, &self.encoder] {
            let unit = node.lock().take();
            if let Some(unit) = unit {
                unit.unregister(cx.sleepable());
            }
        }
        self.dev.exit.store(true, Ordering::Release);
        self.dev.queue.wake_all();
        let thread = self.thread.lock().take();
        if let Some(t) = thread {
            t.join(cx.sleepable());
        }
        if let Some(video) = &self.dev.video {
            video.attend(cx.sleepable());
            video.stop();
        }
        // Nothing more runs: what is in the ring fails, and the files' tables go with the
        // device's state.
        self.dev.abandon();
        drm::gem::reclaim_runs(cx.sleepable());
        // As firmware left it, for whatever starts next: the unit, the SMMU and the power, in
        // that order.
        let _ = self.dev.set_power(false);
    }
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<Msm>();
