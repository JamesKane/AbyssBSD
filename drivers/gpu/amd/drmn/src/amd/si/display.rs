// SPDX-License-Identifier: BSD-2-Clause
//! The display of a D700 with a monitor as a graphics card
//! (docs/graphics/southern-islands.md §12.1): the picture the firmware set up is taken
//! over in its mode, and frames copied to video memory are shown in its
//! place. The hardware's half is `amdgpu::si::scanout`.
//!
//! - `dev.drmn.N.si_card` (write): 1 makes the card, in place of the
//!   firmware framebuffer's; 0 shows the firmware's picture again and takes
//!   the card away. (`gop-kms`'s card does not come back before the next
//!   boot.) Nothing else has a turn at the GPU while there is one.
//! - `dev.drmn.N.si_monitors` (read-only): what is plugged in, as it was last
//!   looked at: at the start, and when `si_look` is written 1.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;

use core::fmt::Write;
use core::sync::atomic::{self, AtomicBool, AtomicU32, Ordering};

use abi::errno::Errno;
use amd_kms::{AmdKms, Display, Geometry, Picture};
use amdgpu::regs::Window;
use amdgpu::si::bandwidth;
use amdgpu::si::bring_up::bios_registers;
use amdgpu::si::display::{controllers, turn_off};
use amdgpu::si::dpm::{Heads, RegisterIo};
use amdgpu::si::firmware_info::BootDefaults;
use amdgpu::si::heads;
use amdgpu::si::memory_hub::{self, Map};
use amdgpu::si::modeset::{self, Path};
use amdgpu::si::outputs::{self, Monitor, Output, SideChannel};
use amdgpu::si::scanout::{Adopted, Layout, NotAdoptable, Scanout, Tiling, adopt};
use amdgpu::si::sound::Sound;
use amdgpu::sound::Sink;
use amdgpu::vbios::Image;
use displayport::aux::Error as AuxError;
use displayport::dpcd::Caps;
use drm::DrmDriver;
use kms_check::Mode;
use sched::{Sleepable, WaitQueue};
use sync::SpinLock;
use vgapci::Aperture;

use super::modes::{Modes, Surface, blank_ns, offered, same};
use super::power::SiPower;
use super::{Registers, Turn, Writing, sleep};
use crate::amd::gate::{Gate, Pass};
use crate::amd::render::block_of;

/// Past the firmware's picture and the two surfaces that frames of system
/// memory are copied to. Buffers in video memory start here.
pub(crate) const SURFACES_END: u64 = 64 << 20;

/// Whether the GPU shows one. Reads only.
pub(crate) fn has_picture(gpu: &Aperture) -> bool {
    controllers(&Registers(gpu)) != Ok(0)
}

/// How a buffer's pixels are laid out, from what the program that made it
/// said (`drm_amdgpu_gem_metadata`: flags, then the tiling word). `None` for
/// a layout the display cannot show.
fn layout(metadata: &[u8]) -> Option<Layout> {
    let Some(word) = metadata.get(8..16) else {
        // Nothing said.
        return Some(Layout::Rows);
    };
    let word = u64::from_le_bytes(word.try_into().ok()?);
    match Tiling::from_flags(word) {
        Ok(Some(tiling)) => Some(Layout::Tiles(tiling)),
        Ok(None) => Some(Layout::Rows),
        Err(_) => None,
    }
}

/// How often a mode is tried that does not come up, until a program sets one
/// or something is plugged in.
const TRIES: u32 = 4;

/// No clock the display engine is set to, and with the voltage of the highest.
const ENGINE_UNSURE: u32 = modeset::HIGHEST + 10;

/// The controller, as the card drives it. The card's offsets are from the
/// firmware's picture, which is not at the start of video memory.
pub(crate) struct Screen {
    gpu: Weak<Aperture>,
    scanout: Scanout,
    /// Where the firmware's picture is in the processor's window.
    console: usize,
    /// The monitor it is on, if that is known.
    monitor: SpinLock<Option<Arc<Known>>>,
    /// The mode and what is shown, if modes can be set.
    modes: Option<SpinLock<Modes>>,
    /// The display engine's clock in kHz, once a mode had it set; 0 as the
    /// firmware set it.
    engine_khz: AtomicU32,
    /// Who follows them, and whose turn it is at the side channels.
    display: Weak<SiDisplay>,
    /// Frames are told of.
    frames: AtomicBool,
    /// How often the link was tried in vain since the last plug; 0 if there is
    /// one.
    dark: AtomicU32,
    /// The engines' interrupt ring is there for the display's too.
    interrupts: bool,
    /// Closed while the GPU is reset: no one is at the display's registers or
    /// its memory then. What is wanted is still kept in `modes`.
    gate: Gate,
}

/// The monitor that shows the picture.
struct Known {
    output: Output,
    receiver: Option<Caps>,
    /// Its bits for each colour, if it says.
    depth: Option<u8>,
    /// Those offered, the one to run first.
    modes: Vec<Mode>,
    size_mm: (u32, u32),
    identification: Vec<u8>,
    /// What it plays, if it does.
    sink: Option<Sink>,
}

impl Known {
    /// Which of the monitors `found` the one picture there is goes to: the one
    /// whose link holds, if it is one alone. And the mode it runs, if it is one
    /// of its own.
    fn among(
        found: &[Found],
        registers: &dyn Window,
        adopted: &Adopted,
    ) -> Option<(Self, Option<Mode>)> {
        let mut holding = found
            .iter()
            .filter_map(|f| Some((f.output, f.answer.as_ref().ok()?)))
            .filter(|(_, monitor)| monitor.holds);
        let (output, monitor) = holding.next()?;
        if holding.next().is_some() {
            return None;
        }
        let edid = edid::parse(&monitor.identification).ok()?;
        let mode = heads::running(
            registers,
            u8::try_from(adopted.controller).ok()?,
            (adopted.width, adopted.height),
            &edid.modes,
        );
        let mut known = Self::new(output, monitor)?;
        known.modes = mode.into_iter().collect();
        Some((known, mode))
    }

    /// Without modes.
    fn new(output: Output, monitor: &Monitor) -> Option<Self> {
        let edid = edid::parse(&monitor.identification).ok()?;
        Some(Self {
            output,
            receiver: monitor.receiver.ok(),
            depth: edid.bpc,
            modes: Vec::new(),
            size_mm: edid.size_mm,
            identification: monitor.identification.clone(),
            sink: Sink::new(&edid),
        })
    }

    /// Runs `work` with the way from `controller` to it; `None` if that is not
    /// known.
    fn with_path<R>(
        &self,
        gpu: &Aperture,
        controller: u8,
        work: impl FnOnce(&Path<'_, RegisterIo<'_>>) -> R,
    ) -> Option<R> {
        let image = super::vbios_image(gpu).and_then(|rom| Image::parse(rom).ok())?;
        let registers = Writing(gpu);
        let delay = |us| bus::manager().delay_us(us);
        Some(work(&Path {
            image: &image,
            registers: &registers,
            bios: &bios_registers(&registers, &delay, &super::now_us),
            controller,
            output: self.output,
            receiver: self.receiver?,
            depth: self.depth,
            sink: self.sink.as_ref(),
        }))
    }

    /// Offers its modes, the fast ones too if `paced`: power management runs.
    fn offer(&mut self, gpu: &Aperture, controller: u8, firmware: &Mode, paced: bool) {
        let fastest = paced.then_some(modeset::HIGHEST);
        let modes = edid::parse(&self.identification).map_or_else(|_| Vec::new(), |e| e.modes);
        if let Some(all) = self.with_path(gpu, controller, |path| {
            offered(&modes, firmware, fastest, |m| path.carries(m))
        }) {
            self.modes = all;
        }
    }
}

impl Screen {
    /// Where a picture in video memory starts, its pitch in pixels and its
    /// layout, if it can be shown there.
    fn place(&self, picture: &Picture<'_>) -> Option<(u64, u32, Layout)> {
        let layout = layout(&picture.gem.metadata())?;
        let at = block_of(picture.gem)?.offset() + u64::from(picture.offset);
        let pitch = picture.pitch / 4;
        let whole = picture.pitch.is_multiple_of(4);
        (whole && self.scanout.check(at, pitch, picture.size).is_ok())
            .then_some((at, pitch, layout))
    }

    fn controller(&self) -> u8 {
        // One of six.
        u8::try_from(self.scanout.adopted().controller).unwrap_or(0)
    }

    fn monitor(&self) -> Option<Arc<Known>> {
        self.monitor.lock().clone()
    }

    /// The GPU, for as long as the pass is held; `None` while it is reset.
    fn reach(&self) -> Option<(Pass<'_>, Arc<Aperture>)> {
        Some((self.gate.enter()?, self.gpu.upgrade()?))
    }

    /// Whether the picture can be put back after a reset: its mode can be set.
    pub(crate) fn can_come_back(&self) -> bool {
        self.modes.is_some() && self.monitor().is_some()
    }

    /// Before a reset of the GPU: has everyone keep off the display, the
    /// console too, and turns the picture off. Whether it did; if so the turn
    /// at the side channels is kept, until [`Screen::come_back`] or
    /// [`Screen::stay_away`].
    ///
    /// No thread watches the plugs.
    pub(crate) fn leave(&self, s: &Sleepable) -> bool {
        let (Some(display), Some(gpu), Some(modes), Some(monitor)) = (
            self.display.upgrade(),
            self.gpu.upgrade(),
            &self.modes,
            self.monitor(),
        ) else {
            return false;
        };
        if !display.asking.wait(s) {
            return false;
        }
        let ran = {
            let mut modes = modes.lock();
            let ran = modes.running().or_else(|| modes.target(&monitor.modes));
            // Frames wait for the mode to be set again.
            modes.begin();
            ran
        };
        self.gate.close(s);
        bus::manager().console_hold(true);
        let stopped = ran
            .and_then(|mode| monitor.with_path(&gpu, self.controller(), |path| path.stop(&mode)));
        let delay = |us| bus::manager().delay_us(us);
        let off = turn_off(&Writing(&gpu), &delay);
        display.log(format_args!("off for a reset: {off}, {stopped:x?}"));
        true
    }

    /// The GPU was not reset, or did not come back: it is not touched any more,
    /// and the console is seen elsewhere.
    pub(crate) fn stay_away(&self) {
        if let Some(display) = self.display.upgrade() {
            display.asking.give();
        }
    }

    /// After [`Screen::leave`] and the reset, with the memory controller set
    /// up: does what the firmware did before it showed a picture, and sets the
    /// mode that is wanted, with what is to be shown.
    pub(crate) fn come_back(&self, s: &Sleepable) {
        /// How long a plug's sense may take, in milliseconds.
        const SENSE_MS: u32 = 300;
        let (Some(display), Some(gpu), Some(modes)) =
            (self.display.upgrade(), self.gpu.upgrade(), &self.modes)
        else {
            return self.stay_away();
        };
        // What is shown is by these addresses.
        let map = Map::read(&Registers(&gpu));
        if map != Some(*self.scanout.map()) {
            display.log(format_args!(
                "stays off: video memory is elsewhere: {map:x?}"
            ));
            return self.stay_away();
        }
        // The plugs' sense is on with their interrupt, and the side channels
        // may want it.
        display.tell_plugs(true);
        let plugged = self.monitor().is_none_or(|monitor| {
            (0..SENSE_MS).any(|_| {
                let there = monitor.output.plugged(&Registers(&gpu));
                if !there {
                    bus::manager().sleep_ms(s, 1);
                }
                there
            })
        });
        let image = super::vbios_image(&gpu).and_then(|rom| Image::parse(rom).ok());
        let started = image.map(|image| {
            let registers = Writing(&gpu);
            let delay = |us| bus::manager().delay_us(us);
            let bios = bios_registers(&registers, &delay, &super::now_us);
            modeset::start(&image, &bios, &outputs::outputs(&image), modeset::LOWER)
        });
        let engine_khz = match started {
            Some(Ok(())) => modeset::LOWER,
            _ => ENGINE_UNSURE,
        };
        display.log(format_args!(
            "after the reset: plugged in: {plugged}, {started:x?}"
        ));
        self.engine_khz.store(engine_khz, Ordering::Release);
        self.dark.store(0, Ordering::Release);
        // The console's picture is drawn while its mode is set, and all may
        // show frames, of which the mode's setting takes the last.
        bus::manager().console_hold(false);
        self.gate.open();
        // Logged if it fails; whoever watches the plugs tries again.
        let _ = self.set(s, &display, &gpu, modes, true);
        display.asking.give();
    }

    /// Has the controller show `surface`.
    fn put(&self, registers: &dyn Window, surface: Surface) -> bool {
        match surface {
            Surface::Console => {
                self.scanout.restore(registers);
                true
            }
            Surface::Frame {
                at,
                pitch,
                size,
                layout,
            } => (self.scanout.show(registers, at, pitch, size, layout)).is_ok(),
        }
    }

    /// Shows `surface` from the next vertical blank, or when its mode is set.
    fn present(&self, gpu: &Aperture, surface: Surface) -> bool {
        let Some(modes) = &self.modes else {
            return self.put(&Writing(gpu), surface);
        };
        let shown = {
            let mut modes = modes.lock();
            // Under the lock: a mode being set shows the last asked for, and
            // so does the one after a reset.
            let pass = self.gate.enter();
            !modes.show(surface) || pass.is_none() || self.put(&Writing(gpu), surface)
        };
        if surface == Surface::Console {
            // Whatever a program's mode came to.
            self.dark.store(0, Ordering::Release);
        }
        if self.due().is_some()
            && let Some(display) = self.display.upgrade()
        {
            display.ask_to_follow();
        }
        shown
    }

    /// The mode to set, if another runs than is wanted, and it was not tried
    /// too often.
    fn due(&self) -> Option<Mode> {
        if self.dark.load(Ordering::Acquire) >= TRIES {
            return None;
        }
        let monitor = self.monitor()?;
        self.modes.as_ref()?.lock().due(&monitor.modes)
    }

    /// Has the hardware run the mode that is wanted: if it does not, or, with
    /// `again`, whatever it does.
    pub(crate) fn follow(&self, s: &Sleepable, again: bool) -> Result<(), Errno> {
        let Some(modes) = &self.modes else {
            return Ok(());
        };
        if !again && self.due().is_none() {
            return Ok(());
        }
        let display = self.display.upgrade().ok_or(Errno::ENXIO)?;
        let gpu = self.gpu.upgrade().ok_or(Errno::ENXIO)?;
        // After a reset, if one is under way.
        if !display.asking.wait(s) {
            return Err(Errno::EBUSY);
        }
        // One that hung answers nothing, which its tables would wait for.
        let result = if self.gate.enter().is_some() && gpu.pci().is_bus_master() {
            self.set(s, &display, &gpu, modes, again)
        } else {
            Err(Errno::ENXIO)
        };
        display.asking.give();
        result
    }

    /// The display engine's clock for `mode`, if it is to be set.
    fn engine_clock(&self, mode: &Mode, firmware: &Mode) -> Option<u32> {
        let now = self.engine_khz.load(Ordering::Acquire);
        if now == 0 && mode.clock_khz <= firmware.clock_khz {
            // It ran one as fast with what it has.
            return None;
        }
        Some(modeset::display_clock(mode.clock_khz)).filter(|khz| *khz != now)
    }

    /// Tells power management what the one controller runs: the shortest blank
    /// of `modes`, and the display engine's clock. With `on` false it runs
    /// nothing yet: told otherwise, power management would wait for a blank
    /// that does not come.
    fn tell_power(
        &self,
        s: &Sleepable,
        power: &SiPower,
        on: bool,
        modes: [Option<&Mode>; 2],
        engine_khz: u32,
    ) -> bool {
        let blank_ns = modes.into_iter().flatten().map(blank_ns).min();
        power.displays(
            s,
            Heads {
                controllers: u32::from(on) << self.controller(),
                blank_us: u32::try_from(blank_ns.unwrap_or(0) / 1_000).unwrap_or(u32::MAX),
                clock: engine_khz / 10,
            },
        )
    }

    /// [`Screen::follow`], with the turn at the side channels.
    fn set(
        &self,
        s: &Sleepable,
        display: &SiDisplay,
        gpu: &Aperture,
        modes: &SpinLock<Modes>,
        again: bool,
    ) -> Result<(), Errno> {
        let monitor = self.monitor().ok_or(Errno::ENXIO)?;
        let (mode, before, firmware) = {
            let mut modes = modes.lock();
            let due = if again {
                modes.target(&monitor.modes)
            } else {
                modes.due(&monitor.modes)
            };
            // Whoever had the turn may have set it.
            let Some(mode) = due else {
                return Ok(());
            };
            let before = modes.running();
            modes.begin();
            (mode, before, *modes.firmware())
        };
        // What both modes can do with, before the change; and after it what
        // the new one needs.
        let engine_was = self.engine_khz.load(Ordering::Acquire);
        let engine_khz = self.engine_clock(&mode, &firmware);
        let engine_is = engine_khz.unwrap_or(engine_was);
        let both = [before.as_ref(), Some(&mode)];
        if !self.tell_power(
            s,
            &display.power,
            before.is_some(),
            both,
            engine_was.max(engine_is),
        ) {
            if let Some(before) = before {
                modes.lock().end(&before);
            }
            self.dark.fetch_add(1, Ordering::AcqRel);
            return Err(Errno::EIO);
        }
        let (high, low) = level_clocks(gpu, &display.power);
        let registers = Writing(gpu);
        let size = (u32::from(mode.hdisplay), u32::from(mode.vdisplay));
        let show = |modes: &Modes| {
            if modes.suits(&mode) {
                self.put(&registers, modes.surface());
            }
        };
        let began = sched::now_ns();
        let set = monitor.with_path(gpu, self.controller(), |path| {
            path.set(&mode, engine_khz, &|| {
                self.scanout.resize(&registers, size);
                let delay = |us| bus::manager().delay_us(us);
                bandwidth::give(&registers, &delay, self.controller(), &mode, high, low);
                show(&modes.lock());
            })
        });
        let runs = matches!(set, Some(Ok(_) | Err(modeset::Error::Link(_))));
        if runs {
            let mut modes = modes.lock();
            modes.end(&mode);
            // A frame that came meanwhile.
            show(&modes);
        } else if engine_khz.is_some() {
            // It may run at either: the next mode sets it, whichever it needs.
            self.engine_khz.store(ENGINE_UNSURE, Ordering::Release);
        }
        if runs {
            self.engine_khz.store(engine_is, Ordering::Release);
            // Logged if it fails: the GPU has then the clocks it was left with.
            let _ = self.tell_power(s, &display.power, true, [Some(&mode), None], engine_is);
        }
        if self.frames.load(Ordering::Acquire) {
            heads::tell_frames(&registers, self.controller(), true);
        }
        let took = sched::now_ns().saturating_sub(began) / 1_000_000;
        display.log(format_args!(
            "{}x{} at {} kHz on output {:#x}, display clock {engine_khz:?}, in {took} ms: {set:x?}",
            size.0, size.1, mode.clock_khz, monitor.output.connector
        ));
        if matches!(set, Some(Ok(_))) {
            self.dark.store(0, Ordering::Release);
            return Ok(());
        }
        self.dark.fetch_add(1, Ordering::AcqRel);
        Err(Errno::EIO)
    }

    /// Has the monitor play sound beside the picture that is there, if it does
    /// not yet, or no more. The firmware's picture has none.
    fn sound_too(&self, s: &Sleepable, on: bool) {
        let (Some(display), Some(gpu), Some(modes), Some(monitor)) = (
            self.display.upgrade(),
            self.gpu.upgrade(),
            &self.modes,
            self.monitor(),
        ) else {
            return;
        };
        if !display.asking.wait(s) {
            return;
        }
        let running = modes.lock().running();
        let plays = monitor.with_path(&gpu, self.controller(), |path| {
            let before = path.is_sounding();
            match &running {
                Some(mode) if on && !before => drop(path.start_sound(mode)),
                _ if !on => path.stop_sound(),
                _ => {}
            }
            Some(path.is_sounding()).filter(|now| *now != before)
        });
        display.asking.give();
        if let Some(plays) = plays.flatten() {
            display.log(format_args!("sound beside the picture: {plays}"));
        }
    }

    /// Tries a link that did not come up again, a few times: a monitor may be
    /// slow to wake.
    fn retry(&self, s: &Sleepable) {
        if (1..TRIES).contains(&self.dark.load(Ordering::Acquire)) && self.connected() {
            let _ = self.follow(s, true);
        }
    }

    /// What is plugged in may have changed: has the picture on a monitor again
    /// if it is on none. Whether programs are to look too.
    fn plugs_changed(&self, s: &Sleepable, found: &[Found]) -> bool {
        let Some(modes) = &self.modes else {
            return true;
        };
        let Some(before) = self.monitor() else {
            return true;
        };
        let answered = || {
            found
                .iter()
                .filter_map(|f| Some((f.output, f.answer.as_ref().ok()?)))
        };
        // Where it was, or else anywhere.
        let Some((output, monitor)) = answered()
            .find(|(output, _)| *output == before.output)
            .or_else(|| answered().next())
        else {
            if !self.connected() {
                // The picture goes on, for whoever comes next.
                self.sound_too(s, false);
            }
            return true;
        };
        let known = output == before.output && monitor.identification == before.identification;
        if known && monitor.holds {
            // It only said something, or was back before its picture went.
            self.sound_too(s, true);
            return false;
        }
        let Some(gpu) = self.gpu.upgrade() else {
            return true;
        };
        let firmware = *modes.lock().firmware();
        let Some(mut now) = Known::new(output, monitor) else {
            return true;
        };
        let paced = (self.display.upgrade()).is_some_and(|d| d.power.clocks().is_some());
        now.offer(&gpu, self.controller(), &firmware, paced);
        if output != before.output
            && let Some(mode) = before.modes.first()
            && let Some(display) = self.display.upgrade()
            && display.asking.wait(s)
        {
            let _ = before.with_path(&gpu, self.controller(), |path| path.turn_off(mode));
            display.asking.give();
        }
        // What was there goes with the lock let go.
        let old = self.monitor.lock().replace(Arc::new(now));
        drop(old);
        self.dark.store(0, Ordering::Release);
        let _ = self.follow(s, true);
        true
    }
}

/// The highest and the lowest level's clocks; without power management both as
/// the GPU booted.
fn level_clocks(gpu: &Aperture, power: &SiPower) -> (bandwidth::Clocks, bandwidth::Clocks) {
    let khz = |engine: u32, memory: u32| bandwidth::Clocks {
        engine: engine * 10,
        memory: memory * 10,
    };
    if let Some([low, high]) = power.clocks() {
        return (khz(high.engine, high.memory), khz(low.engine, low.memory));
    }
    let boot = super::vbios_image(gpu)
        .and_then(|rom| Image::parse(rom).ok())
        .and_then(|image| BootDefaults::read(&image).ok());
    let boot = boot.map_or(khz(0, 0), |b| khz(b.engine, b.memory));
    (boot, boot)
}

impl Display for Screen {
    fn write(&self, offset: usize, data: &[u8]) {
        let Some((_pass, gpu)) = self.reach() else {
            return;
        };
        let at = self.console + offset;
        let (pairs, rest) = data.as_chunks::<8>();
        for (i, pair) in pairs.iter().enumerate() {
            gpu.vram_write64(at + 8 * i, u64::from_le_bytes(*pair));
        }
        let at = at + 8 * pairs.len();
        for (i, word) in rest.as_chunks::<4>().0.iter().enumerate() {
            gpu.vram_write32(at + 4 * i, u32::from_le_bytes(*word));
        }
    }

    fn flush(&self) {
        if let Some((_pass, gpu)) = self.reach() {
            // The window combines writes: they are out, then in the GPU, then
            // in its memory.
            atomic::fence(Ordering::SeqCst);
            let _ = gpu.vram_read32(self.console);
            memory_hub::flush_host_writes(&Writing(&gpu));
        }
    }

    fn show(&self, offset: usize, size: (u32, u32)) {
        let Some(gpu) = self.gpu.upgrade() else {
            return;
        };
        let surface = if offset == 0 {
            Surface::Console
        } else {
            // The card's surfaces have the picture's width as pitch. They fit
            // (`usable`), and one that did not would leave the last frame.
            Surface::Frame {
                at: (self.console + offset) as u64,
                pitch: size.0,
                size,
                layout: Layout::Rows,
            }
        };
        self.present(&gpu, surface);
    }

    /// A copy is of rows.
    fn accepts(&self, picture: &Picture<'_>) -> bool {
        if picture.gem.is_device() {
            self.place(picture).is_some()
        } else {
            layout(&picture.gem.metadata()) == Some(Layout::Rows)
        }
    }

    fn show_device(&self, picture: &Picture<'_>) -> bool {
        let (Some(gpu), Some((at, pitch, layout))) = (self.gpu.upgrade(), self.place(picture))
        else {
            return false;
        };
        // What the processor drew of it is in memory first.
        atomic::fence(Ordering::SeqCst);
        if let Some(_pass) = self.gate.enter() {
            memory_hub::flush_host_writes(&Writing(&gpu));
        }
        self.present(
            &gpu,
            Surface::Frame {
                at,
                pitch,
                size: picture.size,
                layout,
            },
        )
    }

    /// In a smaller mode, its corner. Not in a reset: no picture is on.
    fn show_console_at_once(&self) {
        if let Some((_pass, gpu)) = self.reach() {
            self.scanout.restore(&Writing(&gpu));
        }
    }

    fn pending(&self) -> bool {
        self.reach()
            .is_some_and(|(_pass, gpu)| self.scanout.pending(&Registers(&gpu)))
    }

    fn delay_us(&self, us: u32) {
        bus::manager().delay_us(u64::from(us));
    }

    /// Not from a GPU that is off the bus, or reset: the frames are timed.
    fn vblank_interrupt(&self) -> bool {
        self.interrupts
            && self
                .reach()
                .is_some_and(|(_pass, gpu)| gpu.pci().is_bus_master())
    }

    fn vblank_enable(&self, on: bool) {
        // First: the mode set after a reset has frames told of by this.
        self.frames.store(on, Ordering::SeqCst);
        if let Some((_pass, gpu)) = self.reach() {
            heads::tell_frames(&Writing(&gpu), self.controller(), on);
        }
    }

    fn modes(&self) -> Vec<Mode> {
        self.monitor().map_or_else(Vec::new, |m| m.modes.clone())
    }

    fn set_mode(&self, s: Option<&Sleepable>, mode: Option<&Mode>) -> Result<(), Errno> {
        let Some(modes) = &self.modes else {
            return Ok(());
        };
        modes.lock().want(mode);
        self.dark.store(0, Ordering::Release);
        match s {
            Some(s) => self.follow(s, false),
            None => {
                if let Some(display) = self.display.upgrade() {
                    display.ask_to_follow();
                }
                Ok(())
            }
        }
    }

    fn identification(&self) -> Option<Vec<u8>> {
        self.monitor().map(|m| m.identification.clone())
    }

    fn size_mm(&self) -> (u32, u32) {
        self.monitor().map_or((0, 0), |m| m.size_mm)
    }

    fn connected(&self) -> bool {
        match (self.monitor(), self.reach()) {
            (Some(m), Some((_pass, gpu))) => m.output.plugged(&Registers(&gpu)),
            _ => true,
        }
    }

    fn usable(&self) -> usize {
        let window = self.gpu.upgrade().and_then(|g| g.vram_len()).unwrap_or(0);
        window
            .min(usize::try_from(SURFACES_END).unwrap_or(0))
            .saturating_sub(self.console)
    }

    /// Every output of a D700 is one (the video BIOS's table).
    fn connector(&self) -> u32 {
        abi::drm::DRM_MODE_CONNECTOR_DISPLAYPORT
    }
}

/// Why there is no card.
#[derive(Debug)]
#[allow(
    dead_code,
    reason = "the variants' data is shown through Debug in the log"
)]
pub(crate) enum Refused {
    NoGpu,
    /// Where video memory is was not read.
    NoMap,
    NotAdoptable(NotAdoptable),
    /// The console does not draw on the picture the controller shows: where
    /// it does, and where the picture is.
    NotTheConsole(Option<(u64, u64)>, u64),
    Size,
    Register(Errno),
}

/// What [`take_over`] found.
pub(crate) enum Taken {
    /// No controller is on.
    NoPicture,
    /// The console's picture, as a card's driver, and what is behind it.
    Screen(Arc<AmdKms>, Arc<Screen>),
}

/// Takes the GPU's picture over, reading only, and makes the driver of a card
/// for it. `monitors` are the display's and those plugged in, if the engines'
/// interrupts are on; without them no mode can be set.
///
/// # Errors
///
/// [`Refused`]: there is one, and it is not the console's or not known.
pub(crate) fn take_over(
    gpu: &Arc<Aperture>,
    monitors: Option<(&Arc<SiDisplay>, &[Found])>,
) -> Result<Taken, Refused> {
    if !has_picture(gpu) {
        return Ok(Taken::NoPicture);
    }
    let registers = Registers(gpu);
    let map = Map::read(&registers).ok_or(Refused::NoMap)?;
    let adopted = adopt(&registers, &map).map_err(Refused::NotAdoptable)?;
    let picture = gpu
        .vram_phys()
        .and_then(|base| base.checked_add(adopted.offset))
        .ok_or(Refused::NoGpu)?;
    let bytes = u64::from(adopted.pitch_pixels) * u64::from(adopted.height) * 4;
    let console = bus::manager().console_framebuffer();
    if !console.is_some_and(|(base, len)| base == picture && len >= bytes) {
        return Err(Refused::NotTheConsole(console, picture));
    }
    let geometry = Geometry {
        width: adopted.width,
        height: adopted.height,
    };
    let known = monitors.and_then(|(_, found)| Known::among(found, &registers, &adopted));
    let (mut monitor, firmware) = known.map_or((None, None), |(m, mode)| (Some(m), mode));
    let settable = monitors.zip(firmware).filter(|((display, _), _)| {
        let known = super::vbios_image(gpu)
            .and_then(|rom| Image::parse(rom).ok())
            .map(|image| modeset::known(&image));
        if known != Some(Ok(())) {
            display.log(format_args!("only the firmware's mode: {known:x?}"));
        }
        known == Some(Ok(()))
    });
    if let (Some(monitor), Some(((display, _), firmware))) = (&mut monitor, &settable) {
        let controller = u8::try_from(adopted.controller).unwrap_or(0);
        let paced = display.power.clocks().is_some();
        monitor.offer(gpu, controller, firmware, paced);
        // Which it runs, whatever this thinks of it.
        if !monitor.modes.iter().any(|m| same(m, firmware)) {
            monitor.modes.insert(0, *firmware);
        }
    }
    let screen = Arc::new(Screen {
        gpu: Arc::downgrade(gpu),
        scanout: Scanout::new(adopted, map),
        console: usize::try_from(adopted.offset).map_err(|_| Refused::Size)?,
        monitor: SpinLock::new(monitor.map(Arc::new)),
        modes: settable.map(|(_, firmware)| SpinLock::new(Modes::new(firmware))),
        engine_khz: AtomicU32::new(0),
        display: monitors.map_or_else(Weak::new, |(display, _)| Arc::downgrade(display)),
        frames: AtomicBool::new(false),
        dark: AtomicU32::new(0),
        interrupts: monitors.is_some(),
        gate: Gate::default(),
    });
    let card = amd_kms::create(geometry, Arc::clone(&screen) as _).map_err(|_| Refused::Size)?;
    Ok(Taken::Screen(card, screen))
}

struct Held {
    kms: Arc<AmdKms>,
    card: Arc<drm::Card>,
}

/// One D700's display.
pub(crate) struct SiDisplay {
    aperture: Weak<Aperture>,
    name: String,
    turn: Arc<Turn>,
    /// Told of the modes set.
    power: Arc<SiPower>,
    /// The card, which has the turn.
    held: SpinLock<Option<Held>>,
    stopping: AtomicBool,
    /// Whoever asks the monitors: the side channels are used by one at a time.
    asking: Turn,
    /// What the last look found, and in words.
    found: SpinLock<Arc<[Found]>>,
    monitors: SpinLock<Arc<str>>,
    /// A plug's interrupt came.
    plugged: AtomicBool,
    /// Another mode is wanted than the one that runs.
    asked: AtomicBool,
    /// The watching is wanted, and there is a thread for it.
    watch: AtomicBool,
    watching: AtomicBool,
    wake: WaitQueue,
}

/// What is plugged into an output.
pub(crate) struct Found {
    /// The output's number, from 1.
    number: u32,
    output: Output,
    answer: Result<Monitor, AuxError>,
}

/// The card of the GPU's display, which is told of monitors and frames.
#[derive(Clone)]
pub(crate) struct Shown {
    pub(crate) kms: Arc<AmdKms>,
    pub(crate) screen: Arc<Screen>,
    pub(crate) unit: u32,
}

impl core::fmt::Debug for SiDisplay {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SiDisplay")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl SiDisplay {
    pub(crate) fn new(
        name: String,
        aperture: Weak<Aperture>,
        turn: Arc<Turn>,
        power: Arc<SiPower>,
    ) -> Self {
        Self {
            aperture,
            name,
            turn,
            power,
            held: SpinLock::new(None),
            stopping: AtomicBool::new(false),
            asking: Turn::default(),
            found: SpinLock::new(Arc::new([])),
            monitors: SpinLock::new("not looked at".into()),
            plugged: AtomicBool::new(false),
            asked: AtomicBool::new(false),
            watch: AtomicBool::new(false),
            watching: AtomicBool::new(false),
            wake: WaitQueue::new(),
        }
    }

    fn log(&self, args: core::fmt::Arguments<'_>) {
        bus::manager().log(format_args!("{}: display: {args}", self.name));
    }

    /// Looks what is plugged in and asks it what it is. The picture is not
    /// touched.
    pub(crate) fn look(&self, s: &Sleepable) -> Arc<[Found]> {
        let gpu = self.aperture.upgrade();
        if let Some(gpu) = gpu
            && self.asking.wait(s)
        {
            let found: Arc<[Found]> = monitors(&gpu).into();
            let words = in_words(&found);
            for line in words.lines() {
                self.log(format_args!("{line}"));
            }
            // What was there goes with the locks let go.
            let old = core::mem::replace(&mut *self.found.lock(), found);
            drop(old);
            let old = core::mem::replace(&mut *self.monitors.lock(), words.into());
            drop(old);
            self.asking.give();
        }
        Arc::clone(&self.found.lock())
    }

    /// Something was plugged in or pulled out: from the interrupt.
    pub(crate) fn plug(&self) {
        self.plugged.store(true, Ordering::Release);
        self.wake.wake_all();
    }

    /// Has the thread that watches the plugs set the mode that is wanted.
    fn ask_to_follow(&self) {
        self.asked.store(true, Ordering::Release);
        self.wake.wake_all();
    }

    /// Has the plugs tell of themselves, and a thread look at what they do,
    /// until [`SiDisplay::end_watch`]. `shown` is the card, if the GPU has a
    /// picture.
    pub(crate) fn begin_watch(self: &Arc<Self>, shown: Option<Shown>) {
        if self.watching.swap(true, Ordering::AcqRel) {
            return;
        }
        self.watch.store(true, Ordering::Release);
        self.tell_plugs(true);
        let me = Arc::clone(self);
        let thread = sched::spawn("si-plugs", sched::Priority::KERNEL, move |s| {
            me.watch_plugs(s, shown.as_ref());
            drop(shown);
            me.watching.store(false, Ordering::Release);
        });
        if thread.is_err() {
            self.tell_plugs(false);
            self.watching.store(false, Ordering::Release);
            self.log(format_args!("no thread: plugs are not watched"));
        }
    }

    /// Ends the watching, and waits for its thread, which has the card.
    pub(crate) fn end_watch(&self, s: &Sleepable) {
        const WAITS: u32 = 1_000;
        self.watch.store(false, Ordering::Release);
        self.wake.wake_all();
        for _ in 0..WAITS {
            if !self.watching.load(Ordering::Acquire) {
                return;
            }
            sleep(s, 10_000_000);
        }
        self.log(format_args!("still looking at the monitors"));
    }

    /// Logs each output's sound as it is; not while a mode is set, for the
    /// endpoints are read through an index. Changes nothing.
    fn sound_state(&self) -> Result<(), Errno> {
        let gpu = self.aperture.upgrade().ok_or(Errno::ENXIO)?;
        if !self.asking.take() {
            return Err(Errno::EBUSY);
        }
        let registers = Writing(&gpu);
        for output in Self::outputs(&gpu) {
            if let Some(block) = outputs::encoder_block(&output)
                && let Some(sound) = Sound::new(&registers, block)
            {
                crate::amd::log_sound(block, &sound.state(), &|l| self.log(l));
            }
        }
        self.asking.give();
        Ok(())
    }

    fn outputs(gpu: &Aperture) -> Vec<Output> {
        super::vbios_image(gpu)
            .and_then(|rom| Image::parse(rom).ok())
            .map(|image| outputs::outputs(&image))
            .unwrap_or_default()
    }

    fn tell_plugs(&self, on: bool) {
        if let Some(gpu) = self.aperture.upgrade() {
            for output in Self::outputs(&gpu) {
                heads::tell_plugs(&Writing(&gpu), output.pin, on);
            }
        }
    }

    fn watch_plugs(&self, s: &Sleepable, shown: Option<&Shown>) {
        /// How long a plug may bounce, and how often to look without an
        /// interrupt: a GPU that hung tells nothing any more.
        const SETTLE_NS: u64 = 300_000_000;
        const LOOK_EVERY_NS: u64 = 1_000_000_000;
        let Some(outputs) = self.aperture.upgrade().map(|gpu| Self::outputs(&gpu)) else {
            return;
        };
        let there = || {
            self.aperture.upgrade().map(|gpu| {
                let plugged = |o: &&Output| o.plugged(&Registers(&gpu));
                (outputs.iter().filter(plugged)).fold(0u8, |all, o| all | 1 << o.pin)
            })
        };
        let mut before = there();
        if let Some(shown) = shown {
            shown.screen.sound_too(s, true);
        }
        while self.watch.load(Ordering::Acquire) {
            bus::manager().wait_timeout(
                s,
                &self.wake,
                &mut || {
                    self.plugged.load(Ordering::Acquire)
                        || self.asked.load(Ordering::Acquire)
                        || !self.watch.load(Ordering::Acquire)
                },
                LOOK_EVERY_NS,
            );
            if let Some(shown) = shown {
                shown.free_waiters(s);
                self.asked.store(false, Ordering::Release);
                // Logged if it fails; the retry is next.
                let _ = shown.screen.follow(s, false);
                shown.screen.retry(s);
            }
            let told = self.plugged.swap(false, Ordering::AcqRel);
            if !told && there() == before || !self.watch.load(Ordering::Acquire) {
                continue;
            }
            sleep(s, SETTLE_NS);
            before = there();
            let found = self.look(s);
            if let Some(shown) = shown
                && shown.screen.plugs_changed(s, &found)
            {
                shown.tell_programs();
            }
        }
        self.tell_plugs(false);
    }

    fn make(&self, s: &Sleepable) -> Result<(), Refused> {
        let gpu = self.aperture.upgrade().ok_or(Refused::NoGpu)?;
        let Taken::Screen(kms, _) = take_over(&gpu, None)? else {
            return Err(Refused::NotAdoptable(NotAdoptable::Controllers(0)));
        };
        let driver: Arc<dyn drm::DrmDriver> = Arc::clone(&kms) as _;
        let card = drm::register(driver).map_err(Refused::Register)?;
        let at = gpu.pci().function.addr;
        let busid = alloc::format!(
            "pci:{:04x}:{:02x}:{:02x}.{}",
            at.domain,
            at.bus,
            at.slot,
            at.function
        );
        card.publish_bus_info(s, &busid, true);
        let gone = drm::retire_firmware_cards(s);
        self.log(format_args!(
            "graphics card dri/card{}, in place of {gone} of the firmware's",
            card.unit()
        ));
        *self.held.lock() = Some(Held { kms, card });
        Ok(())
    }

    /// Makes the card, on a thread of its own.
    fn begin(self: &Arc<Self>) -> Result<(), Errno> {
        if !self.turn.take() {
            return Err(Errno::EBUSY);
        }
        if self.stopping.load(Ordering::Acquire) {
            self.turn.give();
            return Err(Errno::ENXIO);
        }
        let me = Arc::clone(self);
        sched::spawn("si-card", sched::Priority::KERNEL, move |s| {
            if let Err(why) = me.make(s) {
                me.log(format_args!("no graphics card: {why:x?}"));
                me.turn.give();
            } else if me.stopping.load(Ordering::Acquire) {
                // The stop came before there was anything to end.
                me.end(s, true);
            }
        })
        .map(|_| ())
        .map_err(|_| {
            self.turn.give();
            Errno::EAGAIN
        })
    }

    /// Takes the card away, if there is one, and gives the turn it had.
    fn end(&self, s: &Sleepable, restore: bool) {
        let Some(held) = self.held.lock().take() else {
            return;
        };
        if restore {
            held.kms.restore();
        }
        held.card.unregister(s);
        if restore {
            // A frame shown while it went.
            held.kms.restore();
        }
        self.log(format_args!("graphics card gone"));
        self.turn.give();
    }

    /// The driver's stop, before the GPU's others, which want the turn.
    /// `restore`: the console is wanted again (not at shutdown, which keeps
    /// the last frame).
    pub(crate) fn stop(&self, s: &Sleepable, restore: bool) {
        self.stopping.store(true, Ordering::Release);
        self.end(s, restore);
    }
}

impl Shown {
    /// The monitor came or went: as FreeBSD's `drm-kmod` says it
    /// (`drm_sysfs_connector_hotplug_event`), for the programs that wait for
    /// it to ask again.
    fn tell_programs(&self) {
        let Some(kms) = self.kms.kms() else {
            return;
        };
        let id = kms.connector_ids().first().copied().unwrap_or(0);
        let data = alloc::format!("cdev=dri/card{} connector={id}", self.unit);
        bus::manager().notify("DRM", "CONNECTOR", "HOTPLUG", Some(&data));
    }

    /// A frame for whoever waits for an interrupt that will not come, the GPU
    /// having hung.
    pub(crate) fn free_waiters(&self, s: &Sleepable) {
        if !self.kms.frames_are_told() {
            self.frame(s, sched::now_ns());
        }
    }

    /// The controller took the last commit.
    pub(crate) fn flipped(&self, s: &Sleepable, now_ns: u64) {
        if let Some(kms) = self.kms.kms() {
            kms.flip_done(s, 0, now_ns);
        }
    }

    /// A frame began.
    pub(crate) fn frame(&self, s: &Sleepable, now_ns: u64) {
        if let Some(kms) = self.kms.kms() {
            kms.vblank(s, 0, now_ns);
        }
    }
}

/// Asks what is plugged into the GPU's outputs.
fn monitors(gpu: &Aperture) -> Vec<Found> {
    let Some(Ok(image)) = super::vbios_image(gpu).map(Image::parse) else {
        return Vec::new();
    };
    let registers = Writing(gpu);
    let delay = |us| bus::manager().delay_us(us);
    let bios = bios_registers(&registers, &delay, &super::now_us);
    (1..)
        .zip(outputs::outputs(&image))
        .filter(|(_, output)| output.plugged(&registers))
        .map(|(number, output)| Found {
            number,
            output,
            answer: outputs::ask(&SideChannel {
                image: &image,
                bios: &bios,
                output,
            }),
        })
        .collect()
}

/// A line for each.
fn in_words(found: &[Found]) -> String {
    let mut words = String::new();
    for f in found {
        if !words.is_empty() {
            words.push('\n');
        }
        // Writing to a string does not fail.
        let _ = write!(words, "output {}: ", f.number);
        match &f.answer {
            Ok(monitor) => describe(&mut words, monitor),
            Err(e) => {
                let _ = write!(words, "plugged in, but gave no answer: {e:?}");
            }
        }
    }
    if words.is_empty() {
        words.push_str("nothing plugged in");
    }
    words
}

fn describe(words: &mut String, monitor: &Monitor) {
    let (rate, lanes) = monitor.link;
    match edid::parse(&monitor.identification) {
        Ok(edid) => {
            let _ = write!(
                words,
                "{}, {}x{} mm, {} modes:",
                edid.name.as_deref().unwrap_or("unnamed"),
                edid.size_mm.0,
                edid.size_mm.1,
                edid.modes.len(),
            );
            for m in &edid.modes {
                let _ = write!(
                    words,
                    " {}x{} at {} kHz ({}x{})",
                    m.hdisplay, m.vdisplay, m.clock_khz, m.htotal, m.vtotal
                );
            }
        }
        Err(e) => {
            let _ = write!(words, "identification refused: {e:?}");
        }
    }
    let _ = write!(
        words,
        "; link rate {rate:#x} on {lanes} lanes, {}; {:?}",
        if monitor.holds {
            "holds"
        } else {
            "does NOT hold"
        },
        monitor.receiver,
    );
}

/// The sysctls for `display`, under `node`.
pub(crate) fn publish(t: &mut sysctl::Tree, node: sysctl::NodeId, display: &Arc<SiDisplay>) {
    let d = Arc::clone(display);
    let _ = t.add_value(
        node,
        sysctl::Number::Auto,
        "si_monitors",
        "What is plugged into this GPU, as last looked at",
        sysctl::Value::Str(Box::new(move |out| {
            let words = Arc::clone(&d.monitors.lock());
            out.push_str(&words);
        })),
    );
    if !crate::debug_enabled() {
        return;
    }
    let d = Arc::clone(display);
    sysctl::add_trigger(
        t,
        node,
        "si_look",
        "Write 1 to look again what is plugged into this GPU",
        move || {
            let me = Arc::clone(&d);
            sched::spawn("si-look", sched::Priority::KERNEL, move |s| {
                drop(me.look(s))
            })
            .map(|_| ())
            .map_err(|_| Errno::EAGAIN)
        },
    );
    let d = Arc::clone(display);
    sysctl::add_trigger(
        t,
        node,
        "si_sound",
        "Write 1 to log the state of each output's sound (changes nothing)",
        move || d.sound_state(),
    );
    let d = Arc::clone(display);
    sysctl::add_trigger_with(
        t,
        node,
        "si_card",
        "Write 1 to make this GPU's display a graphics card, 0 to give the console its picture back",
        move |n| match n {
            0 => {
                let me = Arc::clone(&d);
                sched::spawn("si-card", sched::Priority::KERNEL, move |s| me.end(s, true))
                    .map(|_| ())
                    .map_err(|_| Errno::EAGAIN)
            }
            1 => d.begin(),
            _ => Err(Errno::EINVAL),
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A monitor of 2560 by 1440 with totals of 2720 by 1481.
    fn identification() -> Vec<u8> {
        const TIMING: [u8; 18] = [
            0x56, 0x5e, 0, 0xa0, 0xa0, 0xa0, 0x29, 0x50, 0x30, 0x20, 0x35, 0, 0x55, 0x50, 0x21, 0,
            0, 0x1a,
        ];
        let mut all = alloc::vec![0u8; 128];
        all[1..7].fill(0xff);
        all[18..23].copy_from_slice(&[1, 4, 0x80, 60, 34]);
        all[54..72].copy_from_slice(&TIMING);
        all[127] = all.iter().fold(0u8, |sum, b| sum.wrapping_sub(*b));
        all
    }

    fn found(pin: u8, holds: bool) -> Found {
        Found {
            number: u32::from(pin) + 1,
            output: Output {
                connector: 0x3113,
                encoder: 0x2120,
                pin,
                channel: 0x92,
            },
            answer: Ok(Monitor {
                receiver: Err(displayport::dpcd::CapsError::Rate(0)),
                link: (0x14, 4),
                holds,
                identification: identification(),
            }),
        }
    }

    /// The Mac's sixth controller as the firmware left it.
    struct Mac;

    impl Window for Mac {
        fn read32(&self, offset: usize) -> u32 {
            const SIXTH: u32 = amdgpu::si::survey::DISPLAY_OFFSETS[5];
            const PICTURE: [(u32, u32); 11] = [
                (0x1b9c, 0x1021_3001),
                (0x1a00, 1),
                (0x1a01, 0x0a10_800a),
                (0x1a04, 0x0018_0000),
                (0x1a07, 0xf4),
                (0x1a06, 2560),
                (0x1a0d, 2560),
                (0x1a0e, 1440),
                (0x1b5d, 2560 << 16 | 1440),
                (0x1b80, 2719),
                (0x1b87, 1480),
            ];
            let register = u32::try_from(offset / 4).unwrap();
            PICTURE
                .iter()
                .find(|(r, _)| r + SIXTH == register)
                .map_or(0, |r| r.1)
        }
        fn write32(&self, _: usize, _: u32) {
            panic!("it only reads");
        }
    }

    #[test]
    fn the_picture_is_on_the_one_monitor_whose_link_holds() {
        let map = Map::new(0xf4_0000_0000, 6 << 30).unwrap();
        let adopted = adopt(&Mac, &map).unwrap();
        let known = |all: &[Found]| Known::among(all, &Mac, &adopted);
        let one = known(&[found(0, false), found(3, true)]).unwrap();
        assert_eq!(one.0.output.pin, 3);
        assert_eq!(one.0.size_mm, (600, 340));
        let mode = one.1.unwrap();
        assert_eq!((mode.clock_khz, mode.htotal), (241_500, 2720));
        // None, or either of two.
        assert!(known(&[found(0, false)]).is_none());
        assert!(known(&[found(0, true), found(3, true)]).is_none());
    }

    #[test]
    fn a_buffers_layout_is_what_its_program_said() {
        assert_eq!(layout(&[]), Some(Layout::Rows));
        let said = |word: u64| {
            let mut m = [0u8; 280];
            m[..8].fill(0xff);
            m[8..16].copy_from_slice(&word.to_le_bytes());
            layout(&m)
        };
        assert_eq!(said(0), Some(Layout::Rows));
        let tiles = Tiling::from_flags(4 | 12 << 4).unwrap().unwrap();
        assert_eq!(said(4 | 12 << 4), Some(Layout::Tiles(tiles)));
        assert_eq!(said(7), None);
    }
}
