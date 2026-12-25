// SPDX-License-Identifier: BSD-2-Clause
//! Navi 22 (Radeon RX 6700 XT) behind `drmn`: what it is, read at attach
//! from its discovery table, and its registers as the firmware left them, a
//! group at a time by sysctl. Nothing is started: the display stays the
//! firmware framebuffer's.
//!
//! The only registers written are index registers: video memory's, for the
//! discovery table, which are put back, and the system management network's,
//! for the power firmware's flags. Both are used under one lock.

use alloc::string::String;
use alloc::sync::{Arc, Weak};

use abi::errno::Errno;
use amdgpu::navi::{self, Group};
use amdgpu::rdna2::discovery::Discovery;
use amdgpu::rdna2::{regs, smu};
use sync::SpinLock;
use vgapci::Aperture;

use crate::amd::gate::Gate;
use crate::amd::rdna2::Bar5;

/// A Navi 22.
pub(crate) struct Navi {
    name: String,
    gpu: Weak<Aperture>,
    gate: Gate,
    /// The discovery table once read; held across every index and data
    /// register sequence.
    table: SpinLock<Option<Discovery>>,
}

impl core::fmt::Debug for Navi {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Navi").finish_non_exhaustive()
    }
}

impl Navi {
    pub(crate) fn new(name: String, gpu: Weak<Aperture>) -> Self {
        Self {
            name,
            gpu,
            gate: Gate::default(),
            table: SpinLock::new(None),
        }
    }

    fn log(&self, args: core::fmt::Arguments<'_>) {
        bus::manager().log(format_args!("{}: {args}", self.name));
    }

    /// Reads the discovery table and logs the blocks it lists.
    pub(crate) fn discover(&self) -> Result<(), Errno> {
        let gpu = self.gpu.upgrade().ok_or(Errno::ENXIO)?;
        let read = {
            let mut table = self.table.lock();
            let read = regs::read_discovery(&Bar5(&gpu));
            *table = read.as_ref().ok().cloned();
            read
        };
        let d = read.map_err(|e| {
            self.log(format_args!("discovery table not read: {e:?}"));
            Errno::EIO
        })?;
        self.log(format_args!(
            "discovery table {}.{}: {} die(s), fused off: {:?}",
            d.version.0,
            d.version.1,
            d.dies.len(),
            d.harvest
        ));
        for ip in d.dies.iter().flat_map(|die| &die.ips) {
            self.log(format_args!(
                "  block {} instance {}: {}.{}.{} at {:x?}",
                ip.hw_id, ip.instance, ip.major, ip.minor, ip.revision, ip.bases
            ));
        }
        self.log(format_args!("  graphics: {:?}", d.gc));
        Ok(())
    }

    /// Logs the registers of `group`, each as it is read.
    fn survey(&self, group: Group) -> Result<(), Errno> {
        let gpu = self.gpu.upgrade().ok_or(Errno::ENXIO)?;
        let table = self.table.lock().clone();
        let d = table.ok_or(Errno::ENXIO)?;
        let w = Bar5(&gpu);
        navi::read(&w, &d, group, &mut |r| {
            self.log(format_args!(
                "{}: {} @{:#07x} = {:#010x}",
                group.name(),
                r.name,
                r.offset,
                r.value
            ));
        })
        .map_err(|e| {
            self.log(format_args!("{}: not read: {e:?}", group.name()));
            Errno::ENXIO
        })?;
        if group == Group::Power {
            let flags = {
                let _held = self.table.lock();
                smu::read(&w, smu::FIRMWARE_FLAGS)
            };
            self.log(format_args!("power: firmware flags {flags:#010x}"));
        }
        Ok(())
    }

    /// Waits for the triggers at work; no other goes in after.
    pub(crate) fn stop(&self, s: &sched::Sleepable) {
        self.gate.close(s);
    }
}

/// A sysctl for each group of registers.
pub(crate) fn publish(t: &mut sysctl::Tree, node: sysctl::NodeId, navi: &Arc<Navi>) {
    if !crate::debug_enabled() {
        return;
    }
    for group in Group::ALL {
        let n = Arc::clone(navi);
        sysctl::add_trigger(
            t,
            node,
            group.name(),
            "Write 1 to log these registers as they are (reads only)",
            move || {
                let _pass = n.gate.enter().ok_or(Errno::ENXIO)?;
                n.survey(group)
            },
        );
    }
    let n = Arc::clone(navi);
    sysctl::add_trigger(
        t,
        node,
        "vbios_dump",
        "Write 1 to log the video BIOS in hex",
        move || {
            let _pass = n.gate.enter().ok_or(Errno::ENXIO)?;
            let gpu = n.gpu.upgrade().ok_or(Errno::ENXIO)?;
            let image = crate::amd::video_bios(&gpu).ok_or(Errno::ENOENT)?;
            crate::amd::log_video_bios(&image, &|a| n.log(a));
            Ok(())
        },
    );
}
