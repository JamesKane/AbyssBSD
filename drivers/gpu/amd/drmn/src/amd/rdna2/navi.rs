// SPDX-License-Identifier: MIT
// Copyright 2016 Advanced Micro Devices, Inc.
// Copyright 2019 Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! What Navi 22 needs started that Raphael's platform starts before us: the
//! secure OS, the power firmware, and its management of the clocks. The
//! order is the reference's (`amdgpu_psp.c`, `amdgpu_smu.c`).

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use abi::errno::Errno;
use amdgpu::navi::{device, power, secure_os, training};
use amdgpu::rdna2::psp::C2PMSG_64;
use amdgpu::rdna2::{gmc, regs, smu};
use amdgpu::regs::Window;
use vgapci::Aperture;

use crate::amd::rdna2::psp::{self, Brought, Stopped};
use crate::amd::rdna2::{Amd, Bar5, video_memory};
use crate::amd::render::{Render, RenderCard};

/// The secure OS, with the table of contents, and the power firmware.
const SECURE_OS: &str = "amdgpu/navy_flounder_sos.bin";
const POWER: &str = "amdgpu/navy_flounder_smc.bin";
/// The buffer for the power firmware's tables: a video memory offset.
pub(super) const TABLES_AT: u64 = 200 << 20;
/// The power firmware's kind in what programs ask (`AMDGPU_INFO_FW_SMC`).
const FIRMWARE_POWER: u32 = 0x0a;
/// How long the bootloader gets for a step.
const BOOT_WAIT: amdgpu::rdna2::psp::Wait = amdgpu::rdna2::psp::Wait {
    polls: 10_000,
    pause_us: 100,
};

/// Why the clocks are not managed.
#[derive(Debug)]
#[allow(dead_code, reason = "the data is shown through Debug in the log")]
pub(super) enum Unmanaged {
    /// No video BIOS, which has the power table.
    NoVideoBios,
    /// The power firmware does not run.
    NotRunning,
    Power(power::Error),
}

fn pause(us: u32) {
    bus::manager().delay_us(u64::from(us));
}

/// Video memory by offset, for the training: through the window onto it, and
/// what the window does not reach, by the index registers.
struct Memory<'a>(&'a Amd, &'a Aperture);

impl training::VideoMemory for Memory<'_> {
    fn read(&self, at: u64) -> u32 {
        let near = usize::try_from(at).unwrap_or(usize::MAX);
        self.1.vram_read32(near).unwrap_or_else(|| {
            let _index = self.0.table();
            regs::read_vram(&Bar5(self.1), at)
        })
    }
    fn write(&self, at: u64, value: u32) {
        let near = usize::try_from(at).unwrap_or(usize::MAX);
        if !self.1.vram_write32(near, value) {
            let _index = self.0.table();
            regs::write_vram(&Bar5(self.1), at, value);
        }
    }
    fn flush(&self) {
        let _ = self.1.vram_read32(0);
        amdgpu::rdna2::flip::hdp_flush(&Bar5(self.1));
    }
}

/// The negotiated PCI Express link: its speed and lane numbers.
fn link(gpu: &Aperture) -> Option<power::Link> {
    let status = crate::amd::si::link_status(gpu)?;
    let speed = u8::try_from(status & 0xf).unwrap_or(1);
    let lanes = u8::try_from((status >> 4) & 0x3f).unwrap_or(1);
    Some(power::Link::new(speed, lanes))
}

impl Amd {
    /// Where the results of the memory's training are, if the board needs it.
    fn training_place(&self, gpu: &Aperture) -> Option<training::Place> {
        let bytes = u64::from(Bar5(gpu).read32(regs::RCC_CONFIG_MEMSIZE)) << 20;
        let image = amdgpu::vbios::Image::parse(self.vbios_image()?).ok()?;
        training::place(&image, &Memory(self, gpu), bytes)
    }

    /// Has the memory trained if the board needs it.
    fn train_memory(&self, gpu: &Aperture) -> Result<(), Stopped> {
        let w = Bar5(gpu);
        let memory = Memory(self, gpu);
        let Some(place) = self.training_place(gpu) else {
            self.log(format_args!("memory: no training asked for"));
            return Ok(());
        };
        // Taken out: it is long, and nothing else has it.
        let mut kept = self.training.lock().take();
        let r = training::train(&w, &memory, place, &mut kept, &pause);
        *self.training.lock() = kept;
        self.log(format_args!("memory: training {r:?}, {place:x?}"));
        self.log_display(gpu, "after the training");
        r.map(|_| ()).map_err(Stopped::Training)
    }

    /// Logs whether pipe 0's timing generator runs, which the start of the
    /// chip may stop.
    fn log_display(&self, gpu: &Aperture, when: &str) {
        /// `OTG0_OTG_CONTROL`: bit 0 enables it, bit 16 says that it runs.
        const CONTROL: usize = 0x1_4004;
        self.log(format_args!(
            "display: pipe 0's control {:#010x} {when}",
            Bar5(gpu).read32(CONTROL)
        ));
    }

    /// Starts the secure OS unless it runs, then brings the security
    /// processor up, with the power firmware loaded before the trusted memory
    /// zone.
    pub(super) fn security_start(
        &self,
        gpu: &Arc<Aperture>,
        s: &sched::Sleepable,
    ) -> Result<Brought, Stopped> {
        let log = |args: core::fmt::Arguments<'_>| self.log(args);
        let read = |path| drm::read_firmware(s, path).map_err(|_| Stopped::NotRead(path));
        let (os_file, power_file) = (read(SECURE_OS)?, read(POWER)?);
        let parts = secure_os::parts(&os_file).map_err(|_| Stopped::File(SECURE_OS))?;
        let firmware = power::firmware(&power_file).map_err(|_| Stopped::File(POWER))?;
        // The training stops the display.
        self.remember_display(gpu);
        self.train_memory(gpu)?;
        let base = video_memory(gpu);
        let mem = psp::vram_memory(gpu, base);
        let staging = base + psp::STAGING_AT as u64;
        let started = secure_os::start(&Bar5(gpu), &mem, &parts, staging, BOOT_WAIT, &pause)
            .map_err(Stopped::SecureOs)?;
        self.log(format_args!(
            "PSP: secure OS {}",
            if started { "started" } else { "runs already" }
        ));
        self.log_display(gpu, "after the secure OS's start");
        psp::bring_up(
            gpu,
            parts.contents,
            &mut |p, mem| {
                let image = ("power firmware", power::FIRMWARE_KIND, firmware);
                psp::load_firmware(gpu, p, mem, image, &log)
            },
            &log,
        )
    }

    /// Resets the whole chip, its memory's contents included ("mode 1"): by
    /// the power firmware, or if that does not answer by the security
    /// processor. Whether one of them took it.
    pub(super) fn reset_all(&self, gpu: &Aperture) -> bool {
        /// The security processor's command for it.
        const RESET: u32 = 0x7_0000;
        let w = Bar5(gpu);
        let by_power = secure_os::running(&w)
            && power::send(&w, power::message::RESET_CHIP, 0, power::POLLS, &pause)
                .inspect_err(|e| self.log(format_args!("chip reset: by the SMU: {e:?}")))
                .is_ok();
        if !by_power {
            let state = w.read32(C2PMSG_64);
            if state & 0x8000_ffff != 1 << 31 {
                self.log(format_args!(
                    "chip reset: the security processor is not ready: {state:#010x}"
                ));
                return false;
            }
            w.write32(C2PMSG_64, RESET);
        }
        pause(500_000);
        true
    }

    /// Waits for the bootloader, which a reset by [`Self::reset_all`] starts.
    pub(super) fn is_bootloader_back(&self, gpu: &Aperture) -> bool {
        let w = Bar5(gpu);
        (0..BOOT_WAIT.polls).any(|_| {
            let back = w.read32(secure_os::C2PMSG_35) & 0x8000_ffff == 1 << 31;
            if !back {
                pause(BOOT_WAIT.pause_us);
            }
            back
        })
    }

    /// The names of all the firmware that a start reads.
    pub(super) fn firmware_names(&self, gpu: &Aperture) -> Vec<String> {
        use super::{dmcub, gcload};
        let part = super::part(gpu);
        let engines = gcload::files(part).map(|name| alloc::format!("{}{name}", gcload::DIR));
        [SECURE_OS, POWER, dmcub::unit(part).0]
            .map(String::from)
            .into_iter()
            .chain(engines)
            .collect()
    }

    /// Whether the video BIOS has the table that power management starts from.
    pub(super) fn has_power_table(&self) -> bool {
        self.vbios_image()
            .and_then(|rom| amdgpu::vbios::Image::parse(rom).ok())
            .is_some_and(|image| power::table(&image).is_ok())
    }

    /// Gives the power firmware its table and lets it manage the clocks.
    pub(super) fn start_power_management(&self, gpu: &Arc<Aperture>) -> Result<(), Unmanaged> {
        let w = Bar5(gpu);
        let running = (0..1000).any(|_| {
            let up = {
                let _index = self.table();
                smu::running(&w)
            };
            if !up {
                pause(1000);
            }
            up
        });
        if !running {
            return Err(Unmanaged::NotRunning);
        }
        let version = power::send(&w, power::message::GET_VERSION, 0, power::POLLS, &pause)
            .map_err(Unmanaged::Power)?;
        let image = self
            .vbios_image()
            .and_then(|rom| amdgpu::vbios::Image::parse(rom).ok())
            .ok_or(Unmanaged::NoVideoBios)?;
        let table = power::table(&image).map_err(Unmanaged::Power)?;
        if let Some(found) = self.found.lock().as_mut() {
            found.clocks = power::clocks(&table);
            found.firmware.push((FIRMWARE_POWER, 0, version, 0));
        }
        let link = link(gpu).unwrap_or(power::Link::new(1, 1));
        self.log(format_args!(
            "SMU: firmware {}.{}.{}, power table from the video BIOS, {link:?}",
            (version >> 16) & 0xff,
            (version >> 8) & 0xff,
            version & 0xff
        ));
        let base = video_memory(gpu);
        let setup = power::Setup {
            buffer: base + TABLES_AT,
            table: &table,
            features: power::FEATURES,
            link,
        };
        let mem = psp::vram_memory(gpu, base);
        let features =
            power::start(&w, &mem, &setup, power::POLLS, &pause).map_err(Unmanaged::Power)?;
        self.log(format_args!(
            "SMU: manages the clocks; features {features:#x}"
        ));
        self.log_display(gpu, "after the power management's start");
        Ok(())
    }

    /// Keeps what programs are told of the card, as far as it is known when
    /// the engines' firmware was handed over.
    pub(super) fn found_firmware(&self, gpu: &Aperture, files: &amdgpu::rdna2::gcfw::Files<'_>) {
        let ident = gpu.pci().function.header.ident;
        let status = crate::amd::si::link_status(gpu).unwrap_or(0x11);
        let kinds = [
            (4, 0, files.me),
            (5, 0, files.pfp),
            (6, 0, files.ce),
            (7, 0, files.rlc),
            (8, 0, files.mec),
            (8, 1, files.mec2),
            (11, 0, files.sdma),
        ];
        *self.found.lock() = Some(device::Found {
            device: ident.device,
            pci_revision: ident.revision,
            shape: device::Shape::default(),
            clocks: power::Clocks::default(),
            link: (u32::from(status & 0xf), u32::from(status >> 4 & 0x3f)),
            firmware: kinds
                .map(|(kind, index, file)| {
                    let (version, feature) = amdgpu::gcfw::versions(file);
                    (kind, index, version, feature)
                })
                .into(),
        });
    }

    /// Reads what the card has of each part, before the first job.
    pub(super) fn found_shape(&self, gpu: &Aperture) {
        let shape = device::shape(&Bar5(gpu));
        if let Some(found) = self.found.lock().as_mut() {
            found.shape = shape;
            self.log(format_args!("GC: {found:x?}"));
        }
    }

    /// Starts the engines and registers a render node, without a display.
    pub(crate) fn render_node(&self, s: &sched::Sleepable) -> Result<(), Errno> {
        let (gpu, render) = self.start_render(s)?;
        self.register_node(s, &gpu, render)
    }

    /// Starts the engines, and all that they need. `EBUSY` if programs can
    /// use them already.
    pub(super) fn start_render(
        &self,
        s: &sched::Sleepable,
    ) -> Result<(Arc<Aperture>, Arc<Render<Self>>), Errno> {
        if self.node.lock().is_some() || self.kms.lock().is_some() {
            return Err(Errno::EBUSY);
        }
        let gpu = self.gpu()?;
        self.hubs_up()?;
        let render = self.make_render(&gpu);
        if !self.irq.active() {
            self.irq.start()?;
        }
        self.ensure_gfx(s)?;
        Ok((gpu, render))
    }

    /// The card without a display.
    pub(super) fn register_node(
        &self,
        s: &sched::Sleepable,
        gpu: &Arc<Aperture>,
        render: Arc<Render<Self>>,
    ) -> Result<(), Errno> {
        let card = drm::register(Arc::new(RenderCard(render)))?;
        self.dri_unit.store(
            i32::try_from(card.unit()).unwrap_or(-1),
            core::sync::atomic::Ordering::Release,
        );
        card.publish_bus_info(s, &super::bus_id(gpu), false);
        self.log(format_args!("render node dri/renderD{}", 128 + card.unit()));
        *self.node.lock() = Some(card);
        Ok(())
    }

    /// Logs what the power firmware measures.
    pub(crate) fn power_metrics(&self) -> Result<(), Errno> {
        use amdgpu::rdna2::psp::Memory as _;
        // Only once it was given the buffer's address.
        if self.psp.lock().is_none() {
            return Err(Errno::ENXIO);
        }
        let gpu = self.gpu()?;
        let w = Bar5(&gpu);
        power::send(
            &w,
            power::message::TABLE_FROM_FIRMWARE,
            power::METRICS_TABLE,
            power::POLLS,
            &pause,
        )
        .map_err(|e| {
            self.log(format_args!("SMU: no metrics: {e:?}"));
            Errno::EIO
        })?;
        let base = video_memory(&gpu);
        let mem = psp::vram_memory(&gpu, base);
        mem.invalidate();
        let mut bytes = [0; power::METRICS_BYTES];
        for (i, b) in bytes.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            *b = mem.read32(base + TABLES_AT + 4 * i as u64).to_le_bytes();
        }
        self.log(format_args!("SMU: {:?}", power::Metrics::decode(&bytes)));
        Ok(())
    }

    /// Logs where the graphics hub has video memory, how much of it the
    /// window reaches, and what its training would use.
    pub(crate) fn memory_place(&self) -> Result<(), Errno> {
        let gpu = self.gpu()?;
        let w = Bar5(&gpu);
        let hub = |r| w.read32(gmc::Hub::Gfx.reg(r));
        self.log(format_args!(
            "video memory at {:#x} by the display, {:#x} by the graphics hub, offset {:#x}",
            video_memory(&gpu),
            u64::from(hub(gmc::Reg::FbLocationBase) & 0xffff) << 24,
            u64::from(hub(gmc::Reg::FbOffset)) << 24
        ));
        let place = self.training_place(&gpu);
        self.log(format_args!(
            "window {:#x} bytes; training {place:x?}",
            gpu.vram_len().unwrap_or(0)
        ));
        if let Some(place) = place {
            use training::VideoMemory as _;
            let word = |at| Memory(self, &gpu).read(at);
            let end = place.from_chip + training::RESULT;
            self.log(format_args!(
                "the chip's result begins {:#010x}, the database {:#010x}",
                word(place.from_chip),
                word(end - training::DATABASE)
            ));
        }
        Ok(())
    }
}
