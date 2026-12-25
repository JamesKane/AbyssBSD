// SPDX-License-Identifier: BSD-2-Clause
//! `drmn` for Intel graphics, as `drmn0` under `vgapci0`
//! (docs/graphics/intel-uhd630.md). It is loaded as `i915kms.ko`, FreeBSD's name for it.
//!
//! It takes the display over as firmware left it, makes it a graphics card
//! that shows buffers where they are, and sets the modes HDMI monitors take. A display it
//! does not understand stays firmware's. Programs draw with its engines, as on
//! `drm-kmod`'s `i915`. On request, under `dev.drmn.N`:
//!
//! - `display`: the display's state, read again;
//! - `registers`: the registers that state is in, as numbers;
//! - `ggtt`: what the global page table maps;
//! - `events`: what the pipes have told by interrupt;
//! - `monitors`: what they say they are, decoded and as sent;
//! - `checksum`: of the last frame each pipe composed, so that a program can
//!   tell what is on the screen with nobody looking;
//! - `engines`: what the engines did;
//! - `check_engines`: with a number written, has them copy and fill, and
//!   recovers from so many hangs.

#![no_std]
#![cfg_attr(not(test), forbid(unsafe_code))]
#![cfg_attr(test, deny(unsafe_code))]

extern crate alloc;
#[cfg(test)]
extern crate std;

mod card;
mod engines;
mod global;
mod head;
mod irq;
mod machine;
mod monitor;
mod render;
mod worker;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::fmt::Write;
use core::ops::Range;
use core::sync::atomic::Ordering;

use abi::errno::Errno;
use bus::{AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, StartCx, StopCx, StopReason};
use drm::DrmDriver;
use i915::gtt::{self, Target};
use i915::{Chip, Registers, display, plane, regs, vbt, watermark, workarounds};
use sched::Sleepable;
use sync::SpinLock;
use vgapci::Aperture;

use crate::card::Card;
use crate::engines::Gt;
use crate::global::Global;
use crate::irq::{Irq, Sink};
use crate::machine::Io;
use crate::monitor::Monitors;
use crate::render::Render;

/// `drmnN` on an Intel GPU.
#[derive(Debug)]
pub struct Drmn {
    gpu: Arc<Gpu>,
    /// Log lines start with it.
    name: String,
    stolen: Range<u64>,
    running: SpinLock<Option<Running>>,
}

/// The display while it is the driver's.
struct Running {
    card: Arc<Card>,
    node: Arc<drm::Card>,
    irq: Arc<Irq>,
    /// Firmware let the function master the bus.
    was_master: bool,
}

impl core::fmt::Debug for Running {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Running")
            .field("card", &self.card)
            .finish_non_exhaustive()
    }
}

/// What the sysctls read through.
#[derive(Debug)]
struct Gpu {
    /// `vgapci`'s, which may go.
    aperture: Weak<Aperture>,
    io: Io,
    /// Entries in the global page table.
    entries: u32,
    outputs: Vec<vbt::Output>,
    /// The monitor on each port that has one.
    monitors: Arc<Monitors>,
    irq: SpinLock<Option<Arc<Irq>>>,
}

impl Gpu {
    fn display(&self) -> Option<String> {
        Some(display::read(&self.io)?.describe())
    }

    /// The registers, `offset value` to a line.
    fn registers(&self) -> Option<String> {
        let r = &self.io;
        let on = display::read(r)?.power_well_2;
        let mut out = String::new();
        for offset in display::registers(on) {
            let _ = writeln!(out, "{offset:#07x} {:#010x}", r.read(offset)?);
        }
        Some(out)
    }

    /// The registers for sound, likewise.
    fn sound(&self) -> Option<String> {
        // They are in the same part.
        display::read(&self.io)?.power_well_2.then_some(())?;
        let mut out = String::new();
        for offset in i915::sound::registers() {
            let _ = writeln!(out, "{offset:#07x} {:#010x}", self.io.read(offset)?);
        }
        Some(out)
    }

    /// The global page table's runs. It reads the whole table, uncached.
    fn ggtt(&self) -> Option<String> {
        /// Enough for firmware's table, and an end to a fragmented one.
        const RUNS: usize = 64;
        let entry = |n: u32| self.io.0.entry(n);
        let (runs, all) = gtt::runs((0..self.entries).map_while(entry), RUNS);
        let mut out = String::new();
        for r in runs {
            let start = u64::from(r.first) * gtt::PAGE;
            let end = start + u64::from(r.count) * gtt::PAGE;
            let _ = write!(out, "{start:#010x}-{end:#011x} ");
            let _ = match r.target {
                Target::Invalid => writeln!(out, "not valid"),
                Target::Range(pa) => writeln!(out, "memory from {pa:#x}"),
                Target::Page(pa) => writeln!(out, "one page, {pa:#x}"),
            };
        }
        if !all {
            out.push_str("and more\n");
        }
        Some(out)
    }

    /// Asks each monitor what it is.
    fn identify(&self, s: &Sleepable) {
        for o in self.outputs.iter().filter(|o| !o.internal) {
            self.monitors.read(&self.io, s, o);
        }
    }

    /// The monitors, by what they say of themselves.
    fn monitors(&self) -> Option<String> {
        Some(self.monitors.describe())
    }

    /// Each running pipe's frame count and that frame's checksum.
    fn checksum(&self) -> Option<String> {
        let mut out = String::new();
        for a in display::read(&self.io)?.active {
            let Some((frame, sum)) = plane::checksum(&self.io, a.pipe) else {
                continue;
            };
            let _ = write!(out, "{} {frame}", a.pipe.letter());
            for s in sum {
                let _ = write!(out, " {s:08x}");
            }
            out.push('\n');
        }
        Some(out)
    }

    fn gt(&self) -> Option<Arc<Gt>> {
        let irq = self.irq.lock().clone()?;
        irq.engines.lock().clone()
    }

    fn engines(&self) -> Option<String> {
        Some(self.gt()?.describe())
    }

    /// What each pipe has told.
    fn events(&self) -> Option<String> {
        let irq = self.irq.lock().clone()?;
        let mut out = String::new();
        for (p, c) in display::Pipe::ALL.into_iter().zip(&irq.counts) {
            let _ = writeln!(
                out,
                "pipe {}: {} frames, {} underruns, {} faults",
                p.letter(),
                c.frames.load(Ordering::Relaxed),
                c.underruns.load(Ordering::Relaxed),
                c.faults.load(Ordering::Relaxed),
            );
        }
        let _ = writeln!(
            out,
            "hot-plug lines moved {} times",
            irq.moves.load(Ordering::Relaxed)
        );
        Some(out)
    }
}

impl Drmn {
    fn log(&self, args: core::fmt::Arguments<'_>) {
        bus::manager().log(format_args!("{}: {args}", self.name));
    }

    /// Takes the display over, or says why it stays firmware's. Nothing is
    /// changed before everything that can refuse has agreed.
    fn take_over(&self, s: &Sleepable) -> Result<Running, String> {
        let aperture = self.gpu.aperture.upgrade().ok_or("the device is gone")?;
        let io = &self.gpu.io;
        let state = display::read(io).ok_or("the device is gone")?;
        let fw = card::firmware(&state).map_err(|e| alloc::format!("{e:?}"))?;
        // The console draws through the aperture (BAR 2), which is a window
        // on the global address space.
        let console = bus::manager().console_framebuffer();
        let window = aperture.pci().function.bars.iter().find(|b| b.index == 2);
        if !matches!((console, window), (Some((base, _)), Some(w)) if base == w.base + fw.surface())
        {
            return Err("its picture is not the console's".into());
        }
        let planes = state.active.iter().flat_map(|a| &a.planes);
        let plan = gtt::handover(planes, self.stolen.clone(), |n| io.0.entry(n))
            .map_err(|e| alloc::format!("the page table: {e:?}"))?;
        let modules = [regs::MAD_DIMM_CH0, regs::MAD_DIMM_CH1].map(|r| io.read(r).unwrap_or(0));
        let latency =
            watermark::latency(io, &|us| io.0.delay_us(us), watermark::large_dimms(modules))
                .map_err(|e| alloc::format!("memory's latencies: {e:?}"))?;
        self.log(format_args!("memory latencies {latency:?} microseconds"));

        workarounds::display(io);
        let irq = Arc::new(Irq::new(
            io.clone(),
            self.gpu.outputs.iter().map(|o| o.port).collect(),
            state.power_well_2,
        ));
        let global = Global::take_over(io.clone(), self.gpu.entries, &plan)
            .ok_or("the page table: no scratch page")?;
        let global = Arc::new(global);
        let card = card::create(
            io.clone(),
            Arc::clone(&global),
            Arc::clone(&irq),
            &fw,
            latency,
            &self.gpu.outputs,
            &self.gpu.monitors,
        )
        .map_err(|e| alloc::format!("{e:?}"))?;

        // The interrupt first: a client may ask for a frame at once.
        let pci = aperture.pci();
        let was_master = pci.read16(regs::COMMAND) & regs::COMMAND_MASTER != 0;
        if aperture.has_interrupt()
            && aperture.set_sink(Arc::new(Sink {
                irq: Arc::clone(&irq),
                card: Arc::downgrade(&card),
            }))
        {
            pci.set_bus_master(true);
            irq.start();
        }
        if let Some(gt) = self.start_engines(s, &aperture, &global, &irq) {
            let ident = pci.function.header.ident;
            let bytes = u64::from(self.gpu.entries) * gtt::PAGE;
            let _ = card
                .render
                .set(Render::new(gt, ident.device, ident.revision, bytes));
        }
        let node = match drm::register(card.clone()) {
            Ok(n) => n,
            Err(e) => {
                let gt = irq.engines.lock().take();
                if let Some(gt) = gt.filter(|gt| !gt.stop(s)) {
                    core::mem::forget(gt);
                }
                irq.stop(state.power_well_2);
                aperture.clear_sink();
                return Err(alloc::format!("not registered: {e:?}"));
            }
        };
        card.set_unit(node.unit());
        if card.start_sound(s) {
            self.log(format_args!("sound goes to the monitor"));
        }
        if !worker::start(&card) {
            self.log(format_args!(
                "no worker: monitors that come or go go unnoticed"
            ));
        }
        let at = pci.function.addr;
        let busid = alloc::format!(
            "pci:{:04x}:{:02x}:{:02x}.{}",
            at.domain,
            at.bus,
            at.slot,
            at.function
        );
        node.publish_bus_info(s, &busid, true);
        self.log(format_args!(
            "graphics card dri/card{} over firmware's display, frames {}",
            node.unit(),
            if irq.active() {
                "by interrupt"
            } else {
                "by timer"
            }
        ));
        drm::retire_firmware_cards(s);
        *self.gpu.irq.lock() = Some(Arc::clone(&irq));
        Ok(Running {
            card,
            node,
            irq,
            was_master,
        })
    }
}

impl Drmn {
    /// Without them there is a display still.
    fn start_engines(
        &self,
        s: &Sleepable,
        a: &Aperture,
        global: &Arc<Global>,
        irq: &Arc<Irq>,
    ) -> Option<Arc<Gt>> {
        let Some(tag) = a.dma_tag().filter(|_| irq.active()) else {
            self.log(format_args!("no interrupt, so no drawing"));
            return None;
        };
        let connect = |gt: &Arc<Gt>| *irq.engines.lock() = Some(Arc::clone(gt));
        match Gt::start(s, &self.gpu.io, tag, global, connect) {
            Ok(gt) => {
                self.log(format_args!(
                    "render, copy, video and video enhancement engines started; {} execution units",
                    gt.units()
                ));
                Some(gt)
            }
            Err(why) => {
                let gt = irq.engines.lock().take();
                drop(gt);
                self.log(format_args!("no drawing: {why}"));
                None
            }
        }
    }
}

/// The ports the board's maker wired, from the OpRegion at `address`, logged.
fn wired_ports(address: u32, log: &dyn Fn(core::fmt::Arguments<'_>)) -> Vec<vbt::Output> {
    let table = bus::manager()
        .firmware_memory(u64::from(address), vbt::OPREGION_LEN)
        .ok_or("its memory is not the firmware's")
        .and_then(|b| {
            vbt::from_opregion(&b).map_err(|e| match e {
                vbt::Error::NotOpRegion => "no OpRegion there",
                vbt::Error::NoTable => "the OpRegion has none",
                vbt::Error::Truncated => "it is cut short",
                vbt::Error::NoPorts => "it lists no ports",
            })
        });
    let table = match table {
        Ok(t) => t,
        Err(why) => {
            log(format_args!("no Video BIOS Table at {address:#x}: {why}"));
            return Vec::new();
        }
    };
    let mut ports = String::new();
    for o in &table.outputs {
        let kind = match (o.hdmi, o.display_port, o.internal) {
            (_, _, true) => "internal panel",
            (true, true, _) => "DisplayPort or HDMI",
            (true, false, _) => "HDMI",
            (false, true, _) => "DisplayPort",
            (false, false, _) => "other",
        };
        let sep = if ports.is_empty() { "" } else { ", " };
        let _ = write!(ports, "{sep}{} {kind}", o.port.letter());
    }
    log(format_args!(
        "Video BIOS Table version {}: ports {ports}",
        table.version
    ));
    table.outputs
}

impl Driver for Drmn {
    const NAME: &'static str = "drmn";
    const IDS: Ids = Ids::Nexus(&[bus::VGA_CHILD_INTEL.0]);

    fn describe(_: &Ident) -> String {
        "Intel GPU".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let registers = cx
            .bus_data_arc::<vgapci::Registers>()
            .ok_or(AttachError::Decline)?;
        let aperture = registers.0.upgrade().ok_or(AttachError::Decline)?;
        let name = alloc::format!("{}{}", Self::NAME, cx.unit());
        let log = |args: core::fmt::Arguments<'_>| {
            bus::manager().log(format_args!("{name}: {args}"));
        };
        let pci = aperture.pci();
        let ident = pci.function.header.ident;
        let chip = Chip::from_device_id(ident.device).ok_or(AttachError::Decline)?;
        // A function that does not answer reads as all ones.
        if aperture
            .read32(regs::SKL_FUSE_STATUS as usize)
            .is_none_or(|fuses| fuses == u32::MAX)
        {
            log(format_args!("{} does not answer", chip.name()));
            return Err(AttachError::Decline);
        }
        let gmch = pci.read16(regs::GMCH_CTRL);
        let entries = gtt::entries(gmch);
        log(format_args!(
            "{} ({:04x}:{:04x} revision {:02x}); {} MiB of stolen memory at {:#x}, \
             {} MiB of global address space",
            chip.name(),
            ident.vendor,
            ident.device,
            ident.revision,
            gtt::stolen_bytes(gmch) >> 20,
            pci.read32(regs::BSM) & 0xfff0_0000,
            (u64::from(entries) * gtt::PAGE) >> 20,
        ));
        let outputs = wired_ports(pci.read32(regs::ASLS), &log);
        let gpu = Gpu {
            aperture: registers.0.clone(),
            io: Io(Arc::new(machine::Gpu(registers.0.clone()))),
            entries,
            outputs,
            monitors: Arc::default(),
            irq: SpinLock::new(None),
        };
        let base = u64::from(pci.read32(regs::BSM) & 0xfff0_0000);
        for line in gpu.display().iter().flat_map(|s| s.lines()) {
            log(format_args!("{line}"));
        }
        Ok(Self {
            gpu: Arc::new(gpu),
            name,
            stolen: base..base + gtt::stolen_bytes(gmch),
            running: SpinLock::new(None),
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        type Report = fn(&Gpu) -> Option<String>;
        const REPORTS: [(&str, &str, Report); 8] = [
            ("display", "What the display engine shows", Gpu::display),
            (
                "registers",
                "The display engine's registers",
                Gpu::registers,
            ),
            ("ggtt", "What the global page table maps", Gpu::ggtt),
            (
                "events",
                "What the pipes have told by interrupt",
                Gpu::events,
            ),
            ("monitors", "What the monitors say they are", Gpu::monitors),
            ("checksum", "Of the last frame on each pipe", Gpu::checksum),
            ("engines", "What the engines did", Gpu::engines),
            ("sound", "The registers for sound", Gpu::sound),
        ];
        let unit = cx.unit();
        self.gpu.identify(cx.sleepable());
        bus::manager().sysctl(cx.sleepable(), &mut |t| {
            let Some(node) = bus::device_node(t, Self::NAME, unit) else {
                return;
            };
            for (name, help, report) in REPORTS {
                let gpu = Arc::clone(&self.gpu);
                let value = Box::new(move |out: &mut String| {
                    out.push_str(&report(&gpu).unwrap_or_default());
                });
                let _ = t.add_value(
                    node,
                    sysctl::Number::Auto,
                    name,
                    help,
                    sysctl::Value::Str(value),
                );
            }
            let gpu = Arc::clone(&self.gpu);
            let help = "Write a number to check the engines, with so many hangs";
            sysctl::add_trigger_with(t, node, "check_engines", help, move |n| {
                let hangs = u32::try_from(n).map_err(|_| Errno::EINVAL)?;
                gpu.gt().ok_or(Errno::ENXIO)?.check(hangs)
            });
            let gpu = Arc::clone(&self.gpu);
            let help = "Write 1 to end all jobs that do not end by themselves in 200 ms";
            sysctl::add_trigger_with(t, node, "drop_jobs", help, move |n| {
                if n != 1 {
                    return Err(Errno::EINVAL);
                }
                gpu.gt().ok_or(Errno::ENXIO)?.drop_jobs()
            });
        });
        match self.take_over(cx.sleepable()) {
            Ok(r) => *self.running.lock() = Some(r),
            Err(why) => self.log(format_args!("the display stays firmware's: {why}")),
        }
        Ok(())
    }

    fn stop(&self, cx: &mut StopCx<'_>, _: StopReason) {
        let Some(r) = self.running.lock().take() else {
            return;
        };
        let s = cx.sleepable();
        r.card.bell().dismiss(s);
        r.node.unregister(s);
        let gt = r.irq.engines.lock().clone();
        let quiet = gt.as_ref().is_none_or(|gt| gt.stop(s));
        let gt = r.irq.engines.lock().take().and(gt);
        // The console's picture, which is firmware's memory, stays on the
        // screen for whoever comes next.
        let left = r.card.release_display(s);
        *self.gpu.irq.lock() = None;
        r.irq.stop(true);
        r.card.let_go();
        if let Some(a) = self.gpu.aperture.upgrade() {
            a.clear_sink();
            if !r.was_master {
                a.pci().set_bus_master(false);
            }
        }
        if !quiet {
            cx.still_running("an engine may still use its memory");
            core::mem::forget(gt);
        }
        if !left {
            cx.still_running("the display may still read a program's picture");
            // With the buffers it may read, and their addresses.
            core::mem::forget(r);
        }
    }
}

/// The declaration for the module's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<Drmn>();
