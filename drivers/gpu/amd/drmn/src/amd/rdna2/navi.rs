// SPDX-License-Identifier: MIT
// Copyright 2016 Advanced Micro Devices, Inc.
// Copyright 2019 Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! What Navi 22 needs started that Raphael's platform starts before us: the
//! secure OS, the power firmware, and its management of the clocks. The
//! order is the reference's (`amdgpu_psp.c`, `amdgpu_smu.c`).

use alloc::sync::Arc;

use abi::errno::Errno;
use amdgpu::navi::{power, secure_os};
use amdgpu::rdna2::{gmc, smu};
use amdgpu::regs::Window;
use vgapci::Aperture;

use crate::amd::rdna2::psp::{self, Brought, Stopped};
use crate::amd::rdna2::{Amd, Bar5, video_memory};

/// The secure OS, with the table of contents, and the power firmware.
const SECURE_OS: &str = "amdgpu/navy_flounder_sos.bin";
const POWER: &str = "amdgpu/navy_flounder_smc.bin";
/// The buffer for the power firmware's tables: a video memory offset.
const TABLES_AT: u64 = 200 << 20;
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

/// Starts the secure OS unless it runs, then brings the security processor
/// up, with the power firmware loaded before the trusted memory zone.
pub(super) fn security_start(
    gpu: &Arc<Aperture>,
    s: &sched::Sleepable,
    log: &dyn Fn(core::fmt::Arguments<'_>),
) -> Result<Brought, Stopped> {
    let read = |path| drm::read_firmware(s, path).map_err(|_| Stopped::NotRead(path));
    let (os_file, power_file) = (read(SECURE_OS)?, read(POWER)?);
    let parts = secure_os::parts(&os_file).map_err(|_| Stopped::File(SECURE_OS))?;
    let firmware = power::firmware(&power_file).map_err(|_| Stopped::File(POWER))?;
    let base = video_memory(gpu);
    let mem = psp::vram_memory(gpu, base);
    let staging = base + psp::STAGING_AT as u64;
    let started = secure_os::start(&Bar5(gpu), &mem, &parts, staging, BOOT_WAIT, &pause)
        .map_err(Stopped::SecureOs)?;
    log(format_args!(
        "PSP: secure OS {}",
        if started { "started" } else { "runs already" }
    ));
    psp::bring_up(
        gpu,
        parts.contents,
        &mut |p, mem| {
            let image = ("power firmware", power::FIRMWARE_KIND, firmware);
            psp::load_firmware(gpu, p, mem, image, log)
        },
        log,
    )
}

/// The negotiated PCI Express link: its speed and lane numbers.
fn link(gpu: &Aperture) -> Option<power::Link> {
    let status = crate::amd::si::link_status(gpu)?;
    let speed = u8::try_from(status & 0xf).unwrap_or(1);
    let lanes = u8::try_from((status >> 4) & 0x3f).unwrap_or(1);
    Some(power::Link::new(speed, lanes))
}

impl Amd {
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
        let link = link(gpu).unwrap_or(power::Link::new(1, 1));
        self.log(format_args!(
            "SMU: firmware {}.{}, power table from the video BIOS, {link:?}",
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

    /// Logs where the graphics hub has video memory.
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
        Ok(())
    }
}
