// SPDX-License-Identifier: BSD-2-Clause
//! Southern Islands under `drmn` (docs/graphics/southern-islands.md). Attach only
//! reads: no register is written, bus mastering is off (in the function's PCI
//! command register, where firmware leaves it on) and the GPU is not told to
//! interrupt. The start then brings up the engines and power management and
//! makes the card ([`engines::SiEngines::start`]). With `hw.drmn.kms` 0 it does
//! not: the firmware's display (which `gop-kms` shows) is left as it is, a
//! survey of the registers is logged to compare with the reference's reads,
//! and each part is asked for by the sysctls of [`engines`], [`power`] and
//! [`display`]. The hardware knowledge is in `amdgpu::si`.

pub(crate) mod display;
pub(crate) mod engines;
pub(crate) mod modes;
pub(crate) mod power;
pub(crate) mod render;
mod reset;

use alloc::vec::Vec;

use core::fmt::Write;
use core::sync::atomic::{AtomicBool, Ordering};

use amdgpu::regs::Window;
use amdgpu::si::display as controllers;
use amdgpu::si::memory_hub::Map;
use amdgpu::si::powerplay::PowerPlay;
use amdgpu::si::{Chip, Presence, golden, modeset, scanout, survey};
use amdgpu::vbios::{self, Image};
use bus::AttachError;
use sched::{Sleepable, WaitQueue};
use vgapci::Aperture;

/// Whose turn it is at a GPU: a run of either kind, a look or a shutdown has
/// it alone.
#[derive(Debug, Default)]
pub(crate) struct Turn(AtomicBool);

impl Turn {
    /// How long [`Turn::wait`] waits, in waits of [`Turn::WAIT_NS`]: longer
    /// than a whole run with its pauses.
    const WAITS: u32 = 3_000;
    const WAIT_NS: u64 = 10_000_000;

    /// Takes the turn if no one has it.
    fn take(&self) -> bool {
        self.0
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
    }

    /// Takes it when whoever has it is done, or gives up after a bounded
    /// time.
    fn wait(&self, s: &Sleepable) -> bool {
        (0..Self::WAITS).any(|_| {
            self.take() || {
                sleep(s, Self::WAIT_NS);
                false
            }
        }) || self.take()
    }

    fn give(&self) {
        self.0.store(false, Ordering::Release);
    }

    fn taken(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

fn sleep(s: &Sleepable, ns: u64) {
    let queue = WaitQueue::new();
    bus::manager().wait_timeout(s, &queue, &mut || false, ns);
}

/// The register window, written as well as read: attach uses
/// [`Registers`], which drops writes.
struct Writing<'a>(&'a Aperture);

impl Window for Writing<'_> {
    fn read32(&self, offset: usize) -> u32 {
        self.0.read32(offset).unwrap_or(u32::MAX)
    }

    fn write32(&self, offset: usize, value: u32) {
        self.0.write32(offset, value);
    }
}

/// The register window. A read outside it answers all ones, as a read of
/// nothing does; nothing here writes.
struct Registers<'a>(&'a Aperture);

impl Window for Registers<'_> {
    fn read32(&self, offset: usize) -> u32 {
        self.0.read32(offset).unwrap_or(u32::MAX)
    }

    fn write32(&self, _: usize, _: u32) {}
}

/// The video BIOS the firmware's `VFCT` table holds for this function.
pub(crate) fn vbios_image(gpu: &Aperture) -> Option<Vec<u8>> {
    let vfct = bus::manager().acpi_table(*b"VFCT")?;
    let a = gpu.pci().function.addr;
    let ident = gpu.pci().function.header.ident;
    vbios::vfct_image(
        &vfct,
        vbios::Function {
            vendor: ident.vendor,
            device: ident.device,
            bus: u32::from(a.bus),
            dev: u32::from(a.slot),
            func: u32::from(a.function),
        },
    )
    .ok()
}

/// The time, for the video BIOS's tables.
fn now_us() -> u64 {
    sched::now_ns() / 1000
}

/// The reads attach logs, which a run logs again when it is done: the
/// survey, the golden settings not yet made and the link. Reads only.
pub(crate) fn log_registers(gpu: &Aperture, log: &dyn Fn(core::fmt::Arguments<'_>)) {
    let bus = gpu.pci().function.addr.bus;
    let registers = Registers(gpu);
    log_survey(bus, &registers, log);
    log_golden(bus, &registers, log);
    log_link(gpu, log);
    log_scanout(gpu, log);
}

/// Logs the power level the controller runs and the GPU's temperature. Reads
/// only.
pub(crate) fn log_sensors(gpu: &Aperture, log: &dyn Fn(core::fmt::Arguments<'_>)) {
    let registers = Registers(gpu);
    let read = |r: u32| registers.read32(r as usize * 4);
    let level = read(survey::CURRENT_LEVEL);
    let temperature = read(survey::TEMPERATURE);
    log(format_args!(
        "power level {} ({level:#010x}), {} C ({temperature:#010x})",
        survey::current_level(level),
        survey::temperature_c(temperature),
    ));
}

/// The level the controller runs, counting from 0, and the temperature. Reads
/// only.
fn sensors(gpu: &Aperture) -> alloc::string::String {
    let registers = Registers(gpu);
    let read = |r: u32| registers.read32(r as usize * 4);
    alloc::format!(
        ", level {}, {} C",
        survey::current_level(read(survey::CURRENT_LEVEL)),
        survey::temperature_c(read(survey::TEMPERATURE)),
    )
}

/// Logs the registers power management starts from, and what it would make
/// of them.
fn log_survey(bus: u8, registers: &Registers<'_>, log: &dyn Fn(core::fmt::Arguments<'_>)) {
    let values = survey::read(registers);
    for line in survey::lines(bus, &values) {
        log(format_args!("{line}"));
    }
    let value = |register: u32| {
        values
            .iter()
            .find(|v| v.0 == register)
            .map_or(u32::MAX, |v| v.1)
    };
    log(format_args!(
        "revision {}, memory module {}, {}",
        survey::revision(value(survey::REVISION_STRAP)),
        survey::memory_module(value(survey::BIOS_SCRATCH_4)),
        if amdgpu::si::is_gddr5(value(0xa80)) {
            "GDDR5"
        } else {
            "memory that is not GDDR5"
        },
    ));
    let engines = survey::Engines::from_registers(
        value(survey::MEMORY_ENGINE),
        value(survey::MEMORY_TRAINING),
        value(survey::RUN_LIST_CONTROL),
        value(survey::INTERRUPT_RING_CONTROL),
    );
    match engines {
        Some(engines) => log(format_args!("{engines:?}")),
        None => log(format_args!("the engines' state was not read")),
    }
}

/// Logs which of the golden settings the firmware has not made, of those
/// that can be previewed. Reads only.
fn log_golden(bus: u8, registers: &Registers<'_>, log: &dyn Fn(core::fmt::Arguments<'_>)) {
    let (differences, checked) = golden::preview(registers, golden::tahiti());
    log(format_args!(
        "golden settings: {} of {checked} previewed not yet made",
        differences.len()
    ));
    for d in differences {
        log(format_args!("{}", golden::line(bus, &d)));
    }
}

/// Logs what the display controllers that are on show, and whether it could
/// be taken over. Reads only.
fn log_scanout(gpu: &Aperture, log: &dyn Fn(core::fmt::Arguments<'_>)) {
    let registers = Registers(gpu);
    let on = match controllers::controllers(&registers) {
        Ok(0) => return,
        Ok(on) => on,
        Err(e) => return log(format_args!("display: {e:?}")),
    };
    for controller in (0..survey::DISPLAY_OFFSETS.len()).filter(|c| on & (1 << c) != 0) {
        let mut line = alloc::string::String::new();
        for (register, value) in scanout::describe(&registers, controller) {
            // Writing to a string does not fail.
            let _ = write!(line, " {register:x}={value:08x}");
        }
        log(format_args!("display {controller}:{line}"));
        line.clear();
        for (register, value) in scanout::competing(&registers, controller) {
            let _ = write!(line, " {register:x}={value:08x}");
        }
        log(format_args!(
            "display {controller}'s share of memory:{line}"
        ));
        line.clear();
        for (register, value) in modeset::clocking(&registers, controller) {
            let _ = write!(line, " {register:x}={value:08x}");
        }
        log(format_args!("display {controller}'s clocks:{line}"));
        line.clear();
        for (register, value) in modeset::colours(&registers, controller) {
            let _ = write!(line, " {register:x}={value:08x}");
        }
        log(format_args!("display {controller}'s colours:{line}"));
    }
    match Map::read(&registers) {
        Some(map) => log(format_args!(
            "display: {:x?}, video memory at {:#x}, aperture at {:x?}, console at {:x?}",
            scanout::adopt(&registers, &map),
            map.vram,
            gpu.vram_phys(),
            bus::manager().console_framebuffer(),
        )),
        None => log(format_args!("display: where video memory is was not read")),
    }
}

/// The PCI Express capability's ID, and its link status register's offset
/// in it.
const EXPRESS_CAPABILITY: u8 = 0x10;
const LINK_STATUS: u16 = 0x12;

/// The PCI Express capability's link status register.
pub(crate) fn link_status(gpu: &Aperture) -> Option<u16> {
    let pci = gpu.pci();
    pci.function
        .caps
        .iter()
        .find(|c| c.id == EXPRESS_CAPABILITY)
        .map(|c| pci.read16(u16::from(c.offset) + LINK_STATUS))
}

/// Logs the link's speed as the power tables number it.
fn log_link(gpu: &Aperture, log: &dyn Fn(core::fmt::Arguments<'_>)) {
    match link_status(gpu).and_then(amdgpu::si::pcie_speed_from_status) {
        Some(speed) => log(format_args!("PCI Express link speed {speed} (2 is 8 GT/s)")),
        None => log(format_args!("PCI Express link speed not read")),
    }
}

/// Identifies the GPU, and logs its registers if `survey` says so.
///
/// # Errors
///
/// [`AttachError::Decline`] for a GPU that does not answer.
pub(crate) fn identify(
    gpu: &Aperture,
    chip: Chip,
    survey: bool,
    log: &dyn Fn(core::fmt::Arguments<'_>),
) -> Result<(), AttachError> {
    let registers = Registers(gpu);
    let ident = gpu.pci().function.header.ident;
    let presence = amdgpu::si::presence(&registers);
    let powered = matches!(presence, Presence::Posted { .. });
    let posted = match presence {
        Presence::Silent => {
            log(format_args!("AMD GPU does not answer"));
            return Err(AttachError::Decline);
        }
        Presence::NotPosted => "not initialised by firmware".into(),
        Presence::Posted { vram_mib } => alloc::format!("{vram_mib} MiB of video memory"),
    };
    // The leakage value picks the voltages of the BIOS's virtual voltage IDs.
    let leakage = amdgpu::si::leakage_value(registers.read32(amdgpu::si::LEAKAGE));
    log(format_args!(
        "AMD {chip:?} 1002:{:04x} (revision {:02x}), {posted}, leakage value {leakage}",
        ident.device, ident.revision,
    ));
    if powered && survey {
        log_registers(gpu, log);
    } else if powered {
        // As the firmware left them: the first mode set changes them.
        log_scanout(gpu, log);
    }
    // The BIOS is only decoded: running its tables waits for the driver.
    match vbios_image(gpu).map(Image::parse) {
        Some(Ok(image)) => match PowerPlay::parse(&image) {
            Ok(table) => log(format_args!(
                "video BIOS from VFCT: {} power states{}",
                table.states.len(),
                match table.limits {
                    Some(l) => alloc::format!(", {} W limit", l.tdp),
                    None => alloc::string::String::new(),
                },
            )),
            Err(e) => log(format_args!("video BIOS: power states not read: {e:?}")),
        },
        Some(Err(e)) => log(format_args!("video BIOS refused: {e:?}")),
        None => log(format_args!("no video BIOS in VFCT for this function")),
    }
    Ok(())
}
