// SPDX-License-Identifier: BSD-2-Clause
//! `drmn` for Intel graphics, as `drmn0` under `vgapci0`
//! (docs/INTEL-GPU.md). It is loaded as `i915kms.ko`, FreeBSD's name for it.
//!
//! So far it looks and changes nothing: attaching reads the firmware's Video
//! BIOS Table and what the display engine is doing, and logs both. The
//! engines that draw are asleep, and waking them takes a write, so their
//! registers are left alone. On request, under `dev.drmn.N`:
//!
//! - `display`: the display's state, read again;
//! - `registers`: the registers that state is in, as numbers;
//! - `ggtt`: what the global page table maps.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::{Arc, Weak};
use core::fmt::Write;

use bus::{AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, StartCx, StopCx, StopReason};
use i915::gtt::{self, Target};
use i915::{Chip, Registers, display, regs, vbt};
use vgapci::Aperture;

/// `drmnN` on an Intel GPU.
#[derive(Debug)]
pub struct Drmn {
    gpu: Arc<Gpu>,
}

/// The register half of BAR 0.
struct Window<'a>(&'a Aperture);

impl Registers for Window<'_> {
    fn read(&self, offset: u32) -> Option<u32> {
        (offset < gtt::TABLE)
            .then(|| self.0.read32(usize::try_from(offset).ok()?))
            .flatten()
    }
}

/// What the sysctls read through. The aperture is `vgapci`'s, which may go.
#[derive(Debug)]
struct Gpu {
    aperture: Weak<Aperture>,
    /// Entries in the global page table.
    entries: u32,
}

impl Gpu {
    fn display(&self) -> Option<String> {
        let a = self.aperture.upgrade()?;
        Some(display::read(&Window(&a))?.describe())
    }

    /// The registers, `offset value` to a line.
    fn registers(&self) -> Option<String> {
        let a = self.aperture.upgrade()?;
        let r = Window(&a);
        let on = display::read(&r)?.power_well_2;
        let mut out = String::new();
        for offset in display::registers(on) {
            let _ = writeln!(out, "{offset:#07x} {:#010x}", r.read(offset)?);
        }
        Some(out)
    }

    /// The global page table's runs. It reads the whole table, uncached.
    fn ggtt(&self) -> Option<String> {
        /// Enough for firmware's table, and an end to a fragmented one.
        const RUNS: usize = 64;
        let a = self.aperture.upgrade()?;
        let entry = |n: u32| {
            let at = usize::try_from(gtt::TABLE + n * 8).ok()?;
            Some(u64::from(a.read32(at)?) | u64::from(a.read32(at + 4)?) << 32)
        };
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
}

/// Logs the ports the board's maker wired, from the OpRegion at `address`.
fn report_ports(address: u32, log: &dyn Fn(core::fmt::Arguments<'_>)) {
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
            return;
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
             {} MiB of global address space; reading only",
            chip.name(),
            ident.vendor,
            ident.device,
            ident.revision,
            gtt::stolen_bytes(gmch) >> 20,
            pci.read32(regs::BSM) & 0xfff0_0000,
            (u64::from(entries) * gtt::PAGE) >> 20,
        ));
        report_ports(pci.read32(regs::ASLS), &log);
        let gpu = Gpu {
            aperture: registers.0.clone(),
            entries,
        };
        for line in gpu.display().iter().flat_map(|s| s.lines()) {
            log(format_args!("{line}"));
        }
        Ok(Self { gpu: Arc::new(gpu) })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        type Report = fn(&Gpu) -> Option<String>;
        const REPORTS: [(&str, &str, Report); 3] = [
            ("display", "What the display engine shows", Gpu::display),
            (
                "registers",
                "The display engine's registers",
                Gpu::registers,
            ),
            ("ggtt", "What the global page table maps", Gpu::ggtt),
        ];
        let unit = cx.unit();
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
        });
        Ok(())
    }

    fn stop(&self, _: &mut StopCx<'_>, _: StopReason) {}
}

/// The declaration for the module's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<Drmn>();
