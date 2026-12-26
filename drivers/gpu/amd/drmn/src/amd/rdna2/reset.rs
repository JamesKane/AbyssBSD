// SPDX-License-Identifier: BSD-2-Clause
//! The full chip reset (specification 10 sections 3, 5 and 8): for a chip
//! whose rings cannot be reset one by one. The power management firmware is
//! asked for a "mode 2" reset of the graphics block, or on a chip with memory
//! of its own for a "mode 1" reset of all of it; the configuration space
//! the reset clears is put back; the video BIOS's initialisation table runs;
//! then everything the driver built on the chip is built again in the
//! order the specification gives: the translation hubs and the interrupt
//! handler, the security processor, the engines' firmware, the graphics ring
//! and the DMA engine. The jobs that were in flight count as finished, the
//! contexts they were of end, and every context reads that a reset happened.
//! New jobs wait until the chip is built again.
//!
//! A chip with memory of its own loses what was in it. Clients' page tables
//! are written again from the driver's copies, every context there was ends
//! (its buffers' contents are gone), and the card's screen, which is turned off
//! before, is set up and shown again after.

use core::sync::atomic::Ordering;

use abi::errno::Errno;
use amdgpu::atom;
use amdgpu::rdna2::part::Part;
use amdgpu::rdna2::smu;
use amdgpu::regs::Window;
use amdgpu::vbios::Image;

use super::{Amd, Bar5, GFX_FAILED, GFX_STARTING, part};

/// `BIOS_SCRATCH_3` (BAR5 byte `0x13c`): bit 29 says the graphics engine is
/// hung while a reset runs (10 section 3.1).
const SCRATCH_3: usize = 0x13c;
const GUI_HUNG: u32 = 1 << 29;
/// `RCC_CONFIG_MEMSIZE` (dword `0xde3`): reads all ones while the chip is in
/// reset (10 section 3.2).
const CONFIG_MEMSIZE: usize = 0xde3 * 4;
/// How long the chip may take to answer again.
const RESET_WAIT_US: u32 = 5_000_000;
/// The register window's size in bytes: registers beyond it are reached
/// through the index/data pair.
const fn window_bytes(part: Part) -> u64 {
    match part {
        Part::Raphael => 0x8_0000,
        Part::Navi22 => amdgpu::navi::WINDOW_BYTES as u64,
    }
}

/// The register access the interpreter uses: direct inside the window,
/// through the pair beyond it.
struct AtomIo<'a>(&'a Bar5<'a>, u64);

impl atom::Io for AtomIo<'_> {
    fn read(&self, index: u32) -> u32 {
        let byte = u64::from(index) * 4;
        if byte < self.1 {
            self.0.read32(usize::try_from(byte).unwrap_or(0))
        } else {
            smu::read(self.0, u32::try_from(byte).unwrap_or(0))
        }
    }

    fn write(&self, index: u32, value: u32) {
        let byte = u64::from(index) * 4;
        if byte < self.1 {
            self.0.write32(usize::try_from(byte).unwrap_or(0), value);
        } else {
            smu::write(self.0, u32::try_from(byte).unwrap_or(0), value);
        }
    }

    fn delay_us(&self, us: u64) {
        bus::manager().delay_us(us);
    }

    fn now_us(&self) -> Option<u64> {
        Some(sched::now_ns() / 1000)
    }
}

impl Amd {
    /// Runs the video BIOS's ASIC-init table (12 section 7): the boot clocks
    /// of the firmware-info table as its parameters. Skipped (and `Ok`) if
    /// the clocks or the table are missing, as the reference does.
    ///
    /// # Errors
    ///
    /// `ENXIO` without an image; `EIO` if the table fails.
    pub(crate) fn asic_init(&self) -> Result<(), Errno> {
        let gpu = self.gpu()?;
        let image =
            Image::parse(self.vbios_image().ok_or(Errno::ENXIO)?).map_err(|_| Errno::ENXIO)?;
        let Some((engine, memory)) = image.boot_clocks() else {
            self.log(format_args!("ASIC init: no firmware-info table; skipped"));
            return Ok(());
        };
        if engine == 0 || memory == 0 || image.command_table(0).is_none() {
            self.log(format_args!(
                "ASIC init: skipped (clocks {engine}/{memory})"
            ));
            return Ok(());
        }
        let w = Bar5(&gpu);
        let io = AtomIo(&w, window_bytes(part(&gpu)));
        let mut ps = [0u32; 16];
        ps[0] = engine;
        ps[1] = memory;
        match atom::Interpreter::new(&image, &io).run(0, &mut ps) {
            Ok(()) => {
                self.log(format_args!(
                    "ASIC init: ran (clocks {engine}/{memory}); BIOS scratch 7 {:#x}",
                    w.read32(0x53 * 4)
                ));
                Ok(())
            }
            Err(e) => {
                self.log(format_args!("ASIC init: stopped: {e:?}"));
                Err(Errno::EIO)
            }
        }
    }

    /// Resets the chip and builds everything on it again (see the module
    /// comment). Slow (seconds), and a hazard for the display: the card's
    /// picture may go while the chip is in reset.
    ///
    /// # Errors
    ///
    /// `EBUSY` if a reset is running, or the display is being set; `ENXIO`
    /// without the video BIOS or the power management firmware; `EIO` if the
    /// chip does not come back. That of a firmware file which is not there:
    /// nothing is touched then.
    pub(crate) fn chip_reset(&self, s: &sched::Sleepable) -> Result<(), Errno> {
        if self.reset_busy.swap(true, Ordering::AcqRel) {
            return Err(Errno::EBUSY);
        }
        let r = self.reset_with_screen(s);
        self.reset_busy.store(false, Ordering::Release);
        r
    }

    fn reset_with_screen(&self, s: &sched::Sleepable) -> Result<(), Errno> {
        let gpu = self.gpu()?;
        if part(&gpu) == Part::Navi22 {
            let image = self.vbios_image().and_then(|v| Image::parse(v).ok());
            if image.is_none() {
                self.log(format_args!("chip reset: no video BIOS; not resetting"));
                return Err(Errno::ENXIO);
            }
            for name in self.firmware_names(&gpu) {
                drm::read_firmware(s, &name).inspect_err(|e| {
                    self.log(format_args!("chip reset: {name} not read: {e:?}"));
                })?;
            }
        }
        let began = sched::now_ns();
        let screen = self.screen.lock().clone();
        if let Some(screen) = &screen {
            if !screen.leave(s, self, &gpu) {
                self.log(format_args!("chip reset: the display is busy"));
                return Err(Errno::EBUSY);
            }
            self.free_waiters(s);
        }
        let r = self.chip_reset_run(s);
        if let Some(screen) = screen {
            // It is what the microcontroller's firmware is loaded by.
            if self.psp.lock().is_some() {
                screen.come_back(s, self, &gpu);
            } else {
                self.log(format_args!("chip reset: the display stays off"));
            }
        }
        self.log(format_args!(
            "chip reset: took {} ms",
            sched::now_ns().saturating_sub(began) / 1_000_000
        ));
        r
    }

    fn chip_reset_run(&self, s: &sched::Sleepable) -> Result<(), Errno> {
        let gpu = self.gpu()?;
        let w = Bar5(&gpu);
        let pause = |us: u32| bus::manager().delay_us(u64::from(us));
        // Before anything is touched: the pieces the reset needs are there.
        if self
            .vbios_image()
            .and_then(|v| Image::parse(v).ok())
            .is_none()
        {
            self.log(format_args!("chip reset: no video BIOS; not resetting"));
            return Err(Errno::ENXIO);
        }
        // The security processor can reset the other one without it.
        if part(&gpu) == Part::Raphael && !smu::running(&w) {
            self.log(format_args!(
                "chip reset: the power firmware is not running"
            ));
            return Err(Errno::ENXIO);
        }
        self.log(format_args!("chip reset: starting"));
        let part = part(&gpu);
        let interrupts = self.irq.active();
        // What the system firmware told the graphics hub about the machine's
        // memory goes with the reset and nothing else sets it: kept from the
        // first reset on, since a failed one leaves it cleared.
        let layout = *self
            .memory_layout
            .lock()
            .get_or_insert_with(|| amdgpu::rdna2::gmc::memory_layout(&w));
        // New work waits until the graphics block is built again.
        self.gfx_state.store(GFX_STARTING, Ordering::Release);
        if part == Part::Navi22 {
            // No one is at its memory after this.
            self.window.close(s);
        }
        // 1. The engines' state goes: nothing the driver holds of them is
        //    valid after the reset (the rings' memory is, but the queues are
        //    not mapped). The contexts whose jobs go with it are told first of
        //    all: a job of theirs that waits for the chip is then refused.
        let (rings, finished) = self.take_rings(&gpu);
        let interface = self
            .render
            .lock()
            .as_ref()
            .and_then(alloc::sync::Weak::upgrade);
        if let Some(r) = &interface {
            let cut = r.stopped(self, finished);
            self.log(format_args!(
                "chip reset: {cut} contexts had unfinished work"
            ));
        }
        // The security processor's ring and zone given back first, so it can
        // be built again afterwards (03 section 9).
        if let Some(b) = self.psp.lock().take() {
            crate::amd::rdna2::psp::tear_down(&gpu, b, &|a| self.log(a));
        }
        // 2. The flag, bus mastering off, the configuration space saved with
        //    it off: it stays off until the translation hubs are set up. Only
        //    now do the engines' fences go, which they could still write.
        w.write32(SCRATCH_3, w.read32(SCRATCH_3) | GUI_HUNG);
        self.hubs_down(&gpu);
        drop(rings);
        let saved = gpu.pci().save_state();
        // 3. The reset: message 10, mode 2. The answer may not come (the
        //    chip is going); the wait afterwards is for the chip.
        let taken = match part {
            Part::Raphael => {
                let sent = smu::send(&w, smu::message::GFX_DEVICE_RESET, 2, 2_000_000, &pause);
                self.log(format_args!("chip reset: the reset message: {sent:?}"));
                true
            }
            Part::Navi22 => self.reset_all(&gpu),
        };
        // 4. The configuration space put back, and the wait for the chip.
        gpu.pci().restore_state(&saved);
        if !taken || (part == Part::Navi22 && !self.is_bootloader_back(&gpu)) {
            self.log(format_args!("chip reset: it did not happen"));
            self.gfx_state.store(GFX_FAILED, Ordering::Release);
            return Err(Errno::EIO);
        }
        if part == Part::Navi22 {
            self.forget_display();
        }
        let mut back = false;
        for _ in 0..RESET_WAIT_US / 100 {
            let v = w.read32(CONFIG_MEMSIZE);
            if v != 0xffff_ffff && v != 0 {
                back = true;
                break;
            }
            pause(100);
        }
        w.write32(SCRATCH_3, w.read32(SCRATCH_3) & !GUI_HUNG);
        self.log(format_args!(
            "chip reset: the chip {} (memory size register {:#x})",
            if back {
                "answers again"
            } else {
                "does NOT answer"
            },
            w.read32(CONFIG_MEMSIZE)
        ));
        if !back {
            self.gfx_state.store(GFX_FAILED, Ordering::Release);
            return Err(Errno::EIO);
        }
        amdgpu::rdna2::gmc::set_memory_layout(&w, &layout);
        // 5. The video BIOS's initialisation.
        if self.skip_asic_init.load(Ordering::Acquire) {
            self.log(format_args!("chip reset: ASIC init left out"));
        } else if let Err(e) = self.asic_init()
            && part == Part::Navi22
        {
            // Its memory does not work without.
            self.gfx_state.store(GFX_FAILED, Ordering::Release);
            return Err(e);
        }
        if part == Part::Navi22 {
            // The table sets these too: the last word is what was there.
            amdgpu::rdna2::gmc::set_memory_layout(&w, &layout);
        }
        // 6. The translation hubs, the host data path and the interrupt
        //    handler, in the order of 10 section 8.
        self.hdp_ready
            .store(false, core::sync::atomic::Ordering::Release);
        if part == Part::Navi22 {
            // The memory holds anything, the table there too.
            super::clear_gart(&gpu);
        }
        if self.hubs_up().is_err() {
            self.log(format_args!(
                "chip reset: the translation hubs did not come up"
            ));
            self.gfx_state.store(GFX_FAILED, Ordering::Release);
            return Err(Errno::EIO);
        }
        if !self
            .hdp_ready
            .swap(true, core::sync::atomic::Ordering::AcqRel)
        {
            amdgpu::rdna2::flip::hdp_init(&w);
        }
        // On the Radeon 610M always; the other one may run without.
        if interrupts || part == Part::Raphael {
            match self.irq.restart() {
                Ok(()) => self.log(format_args!("chip reset: interrupts on again")),
                Err(e) => self.log(format_args!("chip reset: interrupts: {e:?}")),
            }
        }
        // 7. The security processor, then every engine's firmware.
        *self.psp.lock() = None;
        self.psp_bring_up(s);
        if self.psp.lock().is_none() {
            self.log(format_args!(
                "chip reset: the security processor did not come up"
            ));
            self.gfx_state.store(GFX_FAILED, Ordering::Release);
            return Err(Errno::EIO);
        }
        self.gc_load(s);
        // The memory is trained: whoever changes a page table writes it there
        // again, and then all that were are written.
        let lost = part == Part::Navi22;
        if lost {
            self.window.open();
            if let Some(r) = &interface {
                let mut clients = 0;
                r.each_space(|space| {
                    space.rewrite();
                    clients += 1;
                });
                self.log(format_args!(
                    "chip reset: page tables of {clients} clients written again; every context \
                     ends"
                ));
            }
            super::gcring::tables_written(&gpu);
        }
        // 8. The graphics ring, the compute queues and the DMA engine.
        let up = self.start_gfx(s);
        if let Some(r) = &interface {
            r.rebuilt(lost);
        }
        self.gfx_state
            .store(if up { 2 } else { GFX_FAILED }, Ordering::Release);
        self.log(format_args!(
            "chip reset: the graphics block is {}",
            if up { "up" } else { "NOT up" }
        ));
        if part == Part::Navi22 {
            return if up { Ok(()) } else { Err(Errno::EIO) };
        }
        // 9. The display, last: do the frames still arrive?
        let before = self.irq.frames();
        pause(200_000);
        let after = self.irq.frames();
        self.log(format_args!(
            "chip reset: display frames {} in 200 ms ({})",
            after.wrapping_sub(before),
            if after != before {
                "the display runs"
            } else {
                "the display is STOPPED"
            }
        ));
        if up { Ok(()) } else { Err(Errno::EIO) }
    }
}
