// SPDX-License-Identifier: BSD-2-Clause
//! Booting the GPU's microcontroller (panthor specification 05 §5.5, §5.6): the L2 powered
//! (03 §3.4.1, with the Sky1's system-cache values first, 11 §11.8), the firmware image loaded
//! into its own address space on slot 0 (05 §5.3, 04), the MCU started, its interface found
//! (05 §5.4), the global configuration given, and a ping answered.
//!
//! It runs on the driver's own thread when `dev.panthor.N.mcu_boot` is set, never at attach, so
//! a boot that stops the machine cannot keep the installed kernel from booting. Each step is
//! logged before it runs.
//!
//! When the GPU loses its power the firmware is halted and stopped ([`Booted::stop`]), and loaded
//! again from its image when the power is back ([`Booted::restart`], 05 §5.7.3's full reload).
//! Its address space stays as it is in memory, with the host's own objects in it.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use panthor::csf::{self, Iface, Shared};
use panthor::fw::{self, Section};
use panthor::mmu::{self, Map, Tables};
use panthor::regs::{self as r, Regs};
use panthor::{control, sky1};
use sched::Sleepable;
use vm::dma::{DmaCoherent, DmaTag};

use crate::{Mmio, Spin};

/// The most sections an image may have.
const SECTIONS: usize = 16;
/// Doorbell 0: the global interface (02 §2.9).
const DOORBELL_GLOBAL: usize = 0x8_0000;
/// JOB interrupt bit 31: the global interface (02 §2.6), the firmware's boot signal.
pub(crate) const JOB_GLOBAL: u32 = 1 << 31;
/// Where the host's own MCU objects start: past the interface section, inside the window
/// (05 §5.3.1).
const MCU_HOST_VA: u64 = 0x0500_0000;
/// The window's end.
pub(crate) const MCU_HOST_END: u64 = 0x0800_0000;

/// The page tables, in device memory.
pub(crate) struct TableMem<'a> {
    pub(crate) tag: &'a DmaTag,
    pub(crate) pages: Vec<DmaCoherent<u64>>,
}

impl TableMem<'_> {
    fn page(&self, pa: u64) -> Option<&DmaCoherent<u64>> {
        self.pages.iter().find(|p| p.bus_addr() == pa)
    }
}

impl Tables for TableMem<'_> {
    fn alloc(&mut self) -> Option<u64> {
        let p = self.tag.coherent::<u64>(512).ok()?;
        let pa = p.bus_addr();
        self.pages.push(p);
        Some(pa)
    }
    // Every table address the walk meets is one `alloc` gave: a miss reads as empty.
    fn read(&self, table: u64, index: usize) -> u64 {
        self.page(table).map_or(0, |p| p.read(index))
    }
    fn write(&mut self, table: u64, index: usize, desc: u64) {
        if let Some(p) = self.page(table) {
            p.write(index, desc);
        }
    }
}

/// The shared section.
pub(crate) struct SharedMem<'a>(pub(crate) &'a DmaCoherent<u8>);

impl Shared for SharedMem<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn read32(&self, off: usize) -> u32 {
        self.0.read_at::<u32>(off)
    }
    fn write32(&self, off: usize, v: u32) {
        self.0.write_at::<u32>(off, v);
    }
}

/// What a boot leaves running: the MCU's memory, which must stay while it runs.
pub(crate) struct Booted {
    pub(crate) iface: Iface,
    // Kept for the MCU's life: it runs from them.
    pub(crate) tables: Vec<DmaCoherent<u64>>,
    pub(crate) sections: Vec<DmaCoherent<u8>>,
    /// The MCU address space's root table.
    pub(crate) root: u64,
    /// The image, and where in it each of `sections` comes from.
    file: Vec<u8>,
    layout: Vec<Section>,
    /// Which of `sections` is the interface section.
    pub(crate) shared: usize,
    /// The next free MCU address for the host's own objects (05 §5.3.1: from the window at
    /// `0x04000000`, after the interface section).
    pub(crate) next_va: u64,
    /// MCU ranges given back.
    pub(crate) free_va: Vec<(u64, u64)>,
    pub(crate) git_sha: String,
    /// Buffers that could not be unmapped: the firmware may still see them.
    pub(crate) stale: Vec<crate::mem::Kbo>,
}

/// The MCU's firmware image as read from the filesystem, not yet checked.
pub(crate) struct Image {
    path: String,
    file: Vec<u8>,
}

/// Reads the image for this GPU. Call it with no driver lock held: reading
/// takes the filesystem's locks, which come before the driver's.
pub(crate) fn read_image(
    s: &Sleepable,
    info: &panthor::id::Info,
    log: &dyn Fn(core::fmt::Arguments<'_>),
) -> Result<Image, &'static str> {
    let mut name = [0u8; 64];
    let n = fw::path(
        info.gpu_id.arch_major(),
        info.gpu_id.arch_minor(),
        &mut name,
    );
    // The image's name below the firmware store (FreeBSD's `/boot/firmware`, 05 §5.1's path).
    let path = String::from(core::str::from_utf8(&name[..n]).unwrap_or(""));
    let file = drm::read_firmware(s, &path).map_err(|e| {
        log(format_args!("reading {path}: {e:?}"));
        "firmware image missing"
    })?;
    Ok(Image { path, file })
}

/// Boots the MCU with `image`. `log` writes one line. A boot that failed gives back what a GPU
/// that then did not stop may still use.
pub(crate) fn boot(
    s: &Sleepable,
    gpu: &Mmio,
    tag: &DmaTag,
    info: &panthor::id::Info,
    core_hz: u64,
    image: Image,
    log: &dyn Fn(core::fmt::Arguments<'_>),
) -> Result<Booted, (&'static str, Option<Box<Booted>>)> {
    let mut b = load(tag, info, image, log).map_err(|why| (why, None))?;
    // From here the GPU may use the memory: a failure stops it before the memory goes.
    match b.bring_up(s, gpu, info, core_hz, log) {
        Ok(iface) => {
            log(format_args!(
                "CSF FW using interface v{}, Features {:#x} Instrumentation features {:#x}",
                iface.version, iface.features, iface.instr_features
            ));
            log(format_args!(
                "{} command-stream groups of {} streams, {} work registers",
                iface.groups,
                iface.streams,
                iface.work_registers()
            ));
            b.iface = iface;
            Ok(b)
        }
        Err(why) => {
            let stopped = b.stop(s, gpu, log);
            Err((why, (!stopped).then(|| Box::new(b))))
        }
    }
}

/// The image in memory and mapped, before the GPU is told of it.
fn load(
    tag: &DmaTag,
    info: &panthor::id::Info,
    image: Image,
    log: &dyn Fn(core::fmt::Arguments<'_>),
) -> Result<Booted, &'static str> {
    // 1. The image.
    let Image { path, file } = image;
    let img = fw::parse::<SECTIONS>(&file).map_err(|e| {
        log(format_args!("firmware image refused: {e:?}"));
        "firmware image refused"
    })?;
    let git_sha = img
        .git_sha
        .and_then(|(a, b)| core::str::from_utf8(&file[a..b]).ok())
        .unwrap_or("")
        .trim_end()
        .into();
    log(format_args!(
        "loaded firmware image '{path}': {} sections ({} protected skipped), git sha {git_sha}",
        img.count, img.skipped_protected
    ));

    // 2. The MCU's address space: every section at its address.
    let va_bits = info.va_bits();
    let mut t = TableMem {
        tag,
        pages: Vec::new(),
    };
    let root = t.alloc().ok_or("no memory for the page tables")?;
    let mut sections = Vec::new();
    let mut layout = Vec::new();
    let mut shared_index = None;
    for sec in img.sections.iter().flatten() {
        let mem = tag
            .coherent::<u8>(sec.size() as usize)
            .map_err(|_| "no memory for a firmware section")?;
        fill(&mem, &file, sec)?;
        let m = Map {
            read_only: !sec.writable(),
            no_exec: !sec.executable(),
            cacheable: sec.cacheable(),
        };
        mmu::map(
            &mut t,
            root,
            va_bits,
            u64::from(sec.va_start),
            mem.bus_addr(),
            u64::from(sec.size()),
            m,
        )
        .map_err(|e| {
            log(format_args!("mapping {:#x}: {e:?}", sec.va_start));
            "MCU mapping failed"
        })?;
        if sec.va_start == fw::SHARED_VA {
            shared_index = Some(sections.len());
        }
        sections.push(mem);
        layout.push(*sec);
    }
    let shared = shared_index.ok_or("no interface section")?;
    log(format_args!(
        "MCU address space: {} table pages, root {root:#x}",
        t.pages.len()
    ));
    Ok(Booted {
        iface: Iface::default(),
        tables: t.pages,
        root,
        file,
        layout,
        shared,
        next_va: MCU_HOST_VA,
        free_va: Vec::new(),
        sections,
        git_sha,
        stale: Vec::new(),
    })
}

/// Starts the MCU on the bound address space and brings its interface up (05 §5.5 steps 4 to 9).
fn start(
    s: &Sleepable,
    gpu: &Mmio,
    sections: &[DmaCoherent<u8>],
    shared_index: Option<usize>,
    info: &panthor::id::Info,
    core_hz: u64,
    log: &dyn Fn(core::fmt::Arguments<'_>),
) -> Result<Iface, &'static str> {
    let shared = &sections[shared_index.ok_or("no interface section")?];
    // Start it and wait for the global interface's signal, polled: the JOB block is masked.
    gpu.write32(r::JOB_INT + r::INT_CLEAR, u32::MAX);
    gpu.write32(r::MCU_CONTROL, 2);
    // Under a millisecond as a rule: watched closely at first, as a frame may be waiting.
    let booted = soon(s, 1000, || {
        gpu.read32(r::JOB_INT + r::INT_RAWSTAT) & JOB_GLOBAL != 0
    });
    let status = gpu.read32(r::MCU_STATUS);
    if !booted {
        log(format_args!(
            "the firmware did not signal: MCU_STATUS {status}, slot 0 fault {:#x} at {:#x}, GPU fault {:#x}",
            gpu.read32(mmu::as_reg(0, mmu::AS_FAULTSTATUS)),
            gpu.read64(mmu::as_reg(0, mmu::AS_FAULTADDRESS)),
            gpu.read32(r::GPU_FAULT_STATUS)
        ));
        return Err("the firmware did not boot");
    }
    gpu.write32(r::JOB_INT + r::INT_CLEAR, u32::MAX);

    // The interface, the configuration, a ping.
    let sh = SharedMem(shared);
    let iface = csf::discover(&sh).map_err(|e| {
        log(format_args!("interface: {e:?}"));
        "interface not found"
    })?;
    csf::configure(&sh, &iface, info.shader_present, core_hz);
    ring(gpu);
    let acked = |bits| soon(s, 100, || csf::acked(&sh, &iface, bits));
    if !acked(csf::CONFIG_BITS) {
        log(format_args!(
            "the global configuration was not acknowledged"
        ));
        return Err("configuration not acknowledged");
    }
    csf::ping(&sh, &iface);
    ring(gpu);
    if !acked(csf::REQ_PING) {
        log(format_args!("the ping was not answered"));
        return Err("ping not answered");
    }
    Ok(iface)
}

impl Booted {
    /// From powered and reset to answering: the L2, the address space on slot 0, the MCU.
    fn bring_up(
        &self,
        s: &Sleepable,
        gpu: &Mmio,
        info: &panthor::id::Info,
        core_hz: u64,
        log: &dyn Fn(core::fmt::Arguments<'_>),
    ) -> Result<Iface, &'static str> {
        // The L2, after the coherency protocol and the system-cache allocation.
        sky1::program_system_cache(gpu);
        control::l2_power_up(gpu, &mut Spin, sky1::coherency_protocol(info)).map_err(|e| {
            log(format_args!("L2 power-up: {e:?}"));
            "L2 power-up failed"
        })?;
        mmu::enable(
            gpu,
            &mut Spin,
            0,
            self.root,
            mmu::memattr(false),
            mmu::transcfg(info.va_bits(), false),
        )
        .map_err(|e| {
            log(format_args!("slot 0: {e:?}"));
            "binding the MCU's address space failed"
        })?;
        start(
            s,
            gpu,
            &self.sections,
            Some(self.shared),
            info,
            core_hz,
            log,
        )
    }

    /// Brings the firmware back on a GPU that has lost its power: every section as the image has
    /// it (05 §5.7.3, the full reload: right whether or not the halt before it succeeded), then as
    /// at the first boot.
    pub(crate) fn restart(
        &self,
        s: &Sleepable,
        gpu: &Mmio,
        info: &panthor::id::Info,
        core_hz: u64,
        log: &dyn Fn(core::fmt::Arguments<'_>),
    ) -> Result<(), &'static str> {
        for (mem, sec) in self.sections.iter().zip(&self.layout) {
            fill(mem, &self.file, sec)?;
        }
        if self.bring_up(s, gpu, info, core_hz, log)? == self.iface {
            Ok(())
        } else {
            Err("the firmware came back with another interface")
        }
    }

    /// Stops the MCU, in the order 05 §5.7.1, §5.7.2 and §5.7.4 give: halted at its own pace, the
    /// JOB block masked, disabled and seen disabled, the caches flushed and slot 0 unbound
    /// (04 §4.3.2), the L2 down. Then the GPU is reset in any case: only that ends what the
    /// shader cores do for a group still on the firmware, through the other address spaces
    /// (07 §7.12.1). Whether it was, and so has let go of all the memory it was given.
    pub(crate) fn stop(
        &self,
        s: &Sleepable,
        gpu: &Mmio,
        log: &dyn Fn(core::fmt::Arguments<'_>),
    ) -> bool {
        // An interface never found is one nothing answers at.
        if self.iface.groups != 0 {
            let sh = SharedMem(&self.sections[self.shared]);
            csf::request_halt(&sh, &self.iface);
            ring(gpu);
            if !soon(s, 1000, || {
                csf::halted(&sh, &self.iface, gpu.read32(r::MCU_STATUS))
            }) {
                log(format_args!(
                    "the firmware did not halt (MCU_STATUS {})",
                    gpu.read32(r::MCU_STATUS)
                ));
            }
        }
        gpu.write32(r::JOB_INT + r::INT_MASK, 0);
        gpu.write32(r::MCU_CONTROL, 0);
        let clean = soon(s, 100, || gpu.read32(r::MCU_STATUS) == 0)
            && control::flush(gpu, &mut Spin, control::Flush::PAGE_TABLES).is_ok()
            && mmu::disable(gpu, &mut Spin, 0).is_ok();
        if !clean {
            log(format_args!(
                "the MCU did not stop (MCU_STATUS {})",
                gpu.read32(r::MCU_STATUS)
            ));
        } else if let Err(e) = control::l2_power_down(gpu, &mut Spin) {
            log(format_args!("L2 power-down: {e:?}"));
        }
        control::soft_reset(gpu, &mut Spin).is_ok()
    }
}

/// Waits for `done`: 2 ms without letting the processor go, then `ms` more a millisecond at a
/// time.
fn soon(s: &Sleepable, ms: u32, mut done: impl FnMut() -> bool) -> bool {
    for _ in 0..200 {
        if done() {
            return true;
        }
        bus::manager().delay_us(10);
    }
    for _ in 0..ms {
        if done() {
            return true;
        }
        bus::manager().sleep_ms(s, 1);
    }
    done()
}

/// Rings doorbell 0, after the shared memory's writes (05 §5.6.3 step 4).
pub(crate) fn ring(gpu: &Mmio) {
    hal::dma::doorbell_barrier();
    gpu.write32(DOORBELL_GLOBAL, 1);
}

/// Puts a section's initial contents in `mem` (05 §5.3.4); the rest is zero.
fn fill(mem: &DmaCoherent<u8>, file: &[u8], sec: &Section) -> Result<(), &'static str> {
    const ZEROS: [u8; 4096] = [0; 4096];
    let data = file
        .get(sec.data_start as usize..sec.data_end as usize)
        .filter(|d| d.len() <= mem.len())
        .ok_or("section data outside the file")?;
    mem.copy_from_slice(0, data);
    let mut at = data.len();
    while at < mem.len() {
        let n = (mem.len() - at).min(ZEROS.len());
        mem.copy_from_slice(at, &ZEROS[..n]);
        at += n;
    }
    Ok(())
}
