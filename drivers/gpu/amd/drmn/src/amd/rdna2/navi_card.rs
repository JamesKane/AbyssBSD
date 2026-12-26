// SPDX-License-Identifier: BSD-2-Clause
//! Navi 22 as a graphics card with a screen (docs/graphics/radeon.md §13): one
//! `DisplayPort` monitor on the first pipe, in the modes it has, showing the
//! buffers programs draw where they are. A thread watches the plugs and has
//! the hardware follow what is wanted ([`Modes`], as on the D700).
//!
//! With no monitor at the start the card is there too, its output
//! disconnected. The first monitor's mode is then what the firmware's is
//! otherwise: the console's.
//!
//! The display reads rows only, which is what the card's plane tells programs.

use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::sync::atomic::{self, AtomicBool, AtomicU32, Ordering};

use abi::errno::Errno;
use amd_kms::{AmdKms, Display, Geometry, Picture};
use amdgpu::navi::kept::Kept;
use amdgpu::navi::outputs::{Kind, Output};
use amdgpu::navi::pipe::{self, Found};
use amdgpu::rdna2::flip;
use amdgpu::si::outputs::Monitor;
use amdgpu::si::scanout::Layout;
use amdgpu::sound::Sink;
use displayport::dpcd::Caps;
use displayport::link::pick_link;
use drm::DrmDriver as _;
use kms_check::Mode;
use sched::Sleepable;
use sync::SpinLock;
use vgapci::Aperture;

use super::jobs::SURFACES_END;
use super::navi_display::{BITS, Failed, limits, sink};
use super::{Amd, Bar5, bus_id, video_memory};
use crate::amd::gate::{Gate, Pass};
use crate::amd::render::block_of;
use crate::amd::si::modes::{Modes, Surface, offered, same};

/// How often a mode is tried that does not come up, until a program sets one
/// or something is plugged in.
const TRIES: u32 = 4;

/// The biggest picture, where the firmware showed none that says so: with two
/// surfaces for copies as big, what lies before [`SURFACES_END`]. The mode is
/// the one [`Found::fresh`] is of.
const LARGEST: Mode = Mode {
    clock_khz: 241_500,
    hdisplay: 2560,
    hsync_start: 2608,
    hsync_end: 2640,
    htotal: 2720,
    vdisplay: 1440,
    vsync_start: 1443,
    vsync_end: 1448,
    vtotal: 1481,
    hskew: 0,
    vscan: 0,
    flags: 0,
    kind: 0,
};

/// Why the card has no screen.
#[derive(Debug)]
#[allow(dead_code, reason = "the data is shown through Debug in the log")]
pub(crate) enum Refused {
    /// A firmware file that the start needs.
    Firmware(String, Errno),
    /// The video BIOS has no power table.
    NoPowerTable,
    /// The firmware's picture is on an output that is not driven, or on none
    /// that is known.
    Undriven(Option<Output>),
    /// The engines.
    Engines(Errno),
    /// Another step has the display.
    Busy,
    Display(Failed),
    /// The console does not draw on the picture the pipe shows.
    NotTheConsole,
    /// The surfaces have no room.
    Size,
    Register(Errno),
}

/// The monitor that shows the picture.
struct Known {
    output: Output,
    caps: Caps,
    /// Those offered, the one to run first.
    modes: Vec<Mode>,
    size_mm: (u32, u32),
    identification: Vec<u8>,
    /// What it plays, if it does.
    sink: Option<Sink>,
}

impl Known {
    /// `fastest` is the pipe's highest pixel clock.
    fn new(output: Output, monitor: &Monitor, firmware: &Mode, fastest: u32) -> Option<Self> {
        let caps = monitor.receiver.ok()?;
        let edid = edid::parse(&monitor.identification).ok()?;
        Some(Self {
            output,
            caps,
            modes: offered(&edid.modes, firmware, Some(fastest), |m| {
                carries(output, &caps, m)
            }),
            size_mm: edid.size_mm,
            identification: monitor.identification.clone(),
            sink: sink(monitor),
        })
    }
}

/// The output, if its picture can be brought back: it is a `DisplayPort`.
fn driven(output: Option<Output>) -> Result<Output, Option<Output>> {
    output.filter(|o| o.kind == Kind::DisplayPort).ok_or(output)
}

/// Whether the console draws in the memory of another card than the one whose
/// memory is `len` bytes at `memory`, by where it draws.
fn is_elsewhere(console: Option<(u64, u64)>, memory: Option<u64>, len: u64) -> bool {
    match (console, memory) {
        (Some((at, _)), Some(memory)) => at < memory || at - memory >= len,
        (Some(_), None) => true,
        (None, _) => false,
    }
}

/// [`is_elsewhere`], as it is now.
fn console_is_elsewhere(gpu: &Aperture) -> bool {
    let len = gpu.vram_len().unwrap_or(0) as u64;
    is_elsewhere(bus::manager().console_framebuffer(), gpu.vram_phys(), len)
}

/// Whether the link carries `mode`, and copies of its size can be shown.
fn carries(output: Output, caps: &Caps, mode: &Mode) -> bool {
    pick_link(mode.clock_khz, 2 * BITS, limits(output, caps)).is_some()
        && (4 * u32::from(mode.hdisplay)).is_multiple_of(pipe::ROW_BYTES)
}

/// The pipe and the monitor on it, as the card drives them.
pub(crate) struct Screen {
    amd: Weak<Amd>,
    gpu: Weak<Aperture>,
    /// The GPU address of the first byte of video memory, where the console's
    /// picture is.
    base: u64,
    found: Found,
    fastest: u32,
    /// `None` until the first monitor, if the firmware found none.
    known: SpinLock<Option<Arc<Known>>>,
    modes: SpinLock<Modes>,
    /// The pipe counts frames.
    counts: AtomicBool,
    /// How often the mode was tried in vain; 0 if it runs.
    dark: AtomicU32,
    /// Another mode is wanted than the one that runs.
    asked: AtomicBool,
    /// How often the pipe was found to have run out of pixels while shown.
    dry: AtomicU32,
    /// Everyone goes in through it to the display and to the pictures: closed
    /// while the chip is reset.
    gate: Gate,
    /// Between [`Screen::leave`] and [`Screen::come_back`], which stays so if
    /// the chip does not come back: a later reset may bring it.
    away: AtomicBool,
    /// What the firmware set up and no mode changes, for after a reset.
    kept: sync::Once<Kept>,
}

impl core::fmt::Debug for Screen {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Screen").finish_non_exhaustive()
    }
}

impl Screen {
    fn monitor(&self) -> Option<Arc<Known>> {
        self.known.lock().clone()
    }

    /// Goes in; `None` while the chip is reset, or if it is gone.
    fn enter(&self) -> Option<(Pass<'_>, Arc<Aperture>)> {
        Some((self.gate.enter()?, self.gpu.upgrade()?))
    }

    /// A screen on a pipe that was found, or set up, as `found`.
    fn new(
        amd: &Amd,
        gpu: &Arc<Aperture>,
        found: Found,
        fastest: u32,
        known: Option<Known>,
        modes: Modes,
    ) -> Arc<Self> {
        Arc::new(Self {
            amd: amd.me.clone(),
            gpu: Arc::downgrade(gpu),
            base: video_memory(gpu),
            found,
            fastest,
            known: SpinLock::new(known.map(Arc::new)),
            modes: SpinLock::new(modes),
            counts: AtomicBool::new(false),
            dark: AtomicU32::new(0),
            asked: AtomicBool::new(false),
            dry: AtomicU32::new(0),
            gate: Gate::default(),
            away: AtomicBool::new(false),
            kept: sync::Once::new(),
        })
    }

    /// Makes the console's picture black: nobody else does before the console
    /// draws there, or if it draws on another card.
    fn clear_console(&self, gpu: &Aperture) {
        let (width, height, ..) = self.found.size;
        let bytes = 4 * width as usize * height as usize;
        for at in (0..bytes).step_by(8) {
            gpu.vram_write64(at, 0);
        }
        // Out of the window and of the GPU, as in `flush`.
        atomic::fence(Ordering::SeqCst);
        let _ = gpu.vram_read32(0);
        flip::hdp_flush(&Bar5(gpu));
    }

    /// The first monitor of a card whose firmware found none: the console is
    /// shown in `mode`, and draws here unless another card has it.
    fn adopt(&self, s: &Sleepable, amd: &Amd, gpu: &Aperture, mode: Mode) {
        self.modes.lock().adopt(mode);
        self.clear_console(gpu);
        let (width, height) = (mode.hdisplay.into(), mode.vdisplay.into());
        let here = !console_is_elsewhere(gpu)
            && gpu.vram_phys().is_some_and(|at| {
                // The lines as far apart as `Found::pitch` says.
                bus::manager().console_retarget(s, at, width, height, self.found.size.0)
            });
        amd.log(format_args!(
            "display: the first monitor, {width}x{height}; the console is on it: {here}"
        ));
    }

    /// Before a reset of the chip: has everyone keep off the display, the
    /// console too, and turns the picture off. The turn at the display is kept
    /// until [`Screen::come_back`]. `false`, and nothing is changed, if
    /// another step has it.
    pub(super) fn leave(&self, s: &Sleepable, amd: &Amd, gpu: &Arc<Aperture>) -> bool {
        if self.away.load(Ordering::Acquire) {
            return true;
        }
        // First, for whoever is inside may wait for the turn.
        self.gate.close(s);
        if !amd.take_turn(s) {
            self.gate.open();
            return false;
        }
        self.away.store(true, Ordering::Release);
        // Frames wait for the mode to be set again.
        self.modes.lock().begin();
        self.counts.store(false, Ordering::Release);
        bus::manager().console_hold(true);
        if let Some(monitor) = self.monitor() {
            let off = amd.turn_off(gpu, monitor.output);
            amd.log(format_args!("display: off for a reset: {off:x?}"));
        }
        true
    }

    /// After [`Screen::leave`] and the reset, with the security processor up:
    /// sets the display up as the firmware had it, and then the mode that is
    /// wanted, with what is to be shown.
    pub(super) fn come_back(&self, s: &Sleepable, amd: &Amd, gpu: &Arc<Aperture>) {
        /// How long a plug's sense may take, in milliseconds.
        const SENSE_MS: u32 = 300;
        // What is shown is by this address.
        let base = video_memory(gpu);
        let Some(kept) = self.kept.get().filter(|_| base == self.base) else {
            amd.log(format_args!(
                "display: stays off: video memory at {base:#x}, was at {:#x}",
                self.base
            ));
            return;
        };
        amd.dmcub_load(s);
        amd.display_again(gpu, kept);
        for output in amd.ports() {
            amd.irq.hpd_arm(output.pin.into());
        }
        // The side channel wants to know of the monitor.
        let plugged = self.monitor().is_some_and(|monitor| {
            (0..SENSE_MS).any(|_| {
                amd.plugs(gpu, &[monitor.output]) != 0 || {
                    bus::manager().sleep_ms(s, 1);
                    false
                }
            })
        });
        amd.log(format_args!(
            "display: plugged in after the reset: {plugged}"
        ));
        if console_is_elsewhere(gpu) {
            self.clear_console(gpu);
        }
        self.dark.store(0, Ordering::Release);
        self.gate.open();
        // The console draws all of its picture anew.
        bus::manager().console_hold(false);
        // Logged if it fails; whoever watches the plugs tries again.
        let _ = self.set(amd, gpu, true);
        self.away.store(false, Ordering::Release);
        amd.give_turn();
    }

    /// Has the pipe show `surface`.
    fn put(&self, gpu: &Aperture, surface: Surface) {
        let w = Bar5(gpu);
        match surface {
            Surface::Console => pipe::present_console(&w, &self.found, self.base),
            Surface::Frame { at, pitch, .. } => pipe::present(&w, self.base + at, pitch),
        }
    }

    /// Shows `surface` from the next frame, or when its mode is set.
    fn present(&self, gpu: &Aperture, surface: Surface) {
        {
            let mut modes = self.modes.lock();
            // Under the lock: a mode being set shows the last asked for, and
            // so does the one after a reset.
            let inside = self.gate.enter();
            if modes.show(surface) && inside.is_some() {
                self.put(gpu, surface);
            }
        }
        if surface == Surface::Console {
            // Whatever a program's mode came to.
            self.dark.store(0, Ordering::Release);
        }
        if self.due().is_some() {
            self.ask_to_follow();
        }
    }

    /// Has the thread that watches the plugs set the mode that is wanted.
    fn ask_to_follow(&self) {
        self.asked.store(true, Ordering::Release);
        if let Some(amd) = self.amd.upgrade() {
            amd.irq.hpd_queue().wake_all();
        }
    }

    /// The mode to set, if another runs than is wanted, and it was not tried
    /// too often.
    fn due(&self) -> Option<Mode> {
        if self.dark.load(Ordering::Acquire) >= TRIES {
            return None;
        }
        let monitor = self.monitor()?;
        self.modes.lock().due(&monitor.modes)
    }

    /// Has the hardware run the mode that is wanted: if it does not, or, with
    /// `again`, whatever it does. While the chip is reset it is kept for after.
    pub(super) fn follow(&self, s: &Sleepable, again: bool) -> Result<(), Errno> {
        let Some(_inside) = self.gate.enter() else {
            return Ok(());
        };
        if !again && self.due().is_none() {
            return Ok(());
        }
        let amd = self.amd.upgrade().ok_or(Errno::ENXIO)?;
        let gpu = self.gpu.upgrade().ok_or(Errno::ENXIO)?;
        if !amd.take_turn(s) {
            return Err(Errno::EBUSY);
        }
        let r = self.set(&amd, &gpu, again);
        amd.give_turn();
        r
    }

    /// [`Screen::follow`], with the turn at the display.
    fn set(&self, amd: &Amd, gpu: &Arc<Aperture>, again: bool) -> Result<(), Errno> {
        let monitor = self.monitor().ok_or(Errno::ENXIO)?;
        let mode = {
            let mut modes = self.modes.lock();
            let due = if again {
                modes.target(&monitor.modes)
            } else {
                modes.due(&monitor.modes)
            };
            // Whoever had the turn may have set it.
            let Some(mode) = due else {
                return Ok(());
            };
            modes.begin();
            mode
        };
        let show = |modes: &Modes| {
            if modes.suits(&mode) {
                self.put(gpu, modes.surface());
            }
        };
        // How the mode went that ends here.
        self.look_dry(gpu);
        let began = sched::now_ns();
        self.counts.store(false, Ordering::Release);
        let set = amd.ready_transmitters(gpu).and_then(|()| {
            let to = (monitor.output, &monitor.caps, monitor.sink.as_ref());
            amd.show_mode(gpu, &self.found, to, &mode, &|| show(&self.modes.lock()))
        });
        // Without a link too the frames go on.
        let runs = matches!(set, Ok(_) | Err(Failed::Link(_) | Failed::NoStream));
        if runs {
            let mut modes = self.modes.lock();
            modes.end(&mode);
            // A frame that came meanwhile.
            show(&modes);
            // A blank pipe says so of itself.
            pipe::clear_dry(&Bar5(gpu));
        }
        self.counts.store(runs, Ordering::Release);
        if runs {
            // Always on: the handler writes the register back as it reads it,
            // and would undo a change that came between.
            amd.irq.tell_frames();
        }
        let took = sched::now_ns().saturating_sub(began) / 1_000_000;
        amd.log(format_args!(
            "display: {}x{} at {} kHz on output {}, in {took} ms: {set:x?}",
            mode.hdisplay, mode.vdisplay, mode.clock_khz, monitor.output.block
        ));
        if set.is_ok() {
            self.dark.store(0, Ordering::Release);
            return Ok(());
        }
        self.dark.fetch_add(1, Ordering::AcqRel);
        Err(Errno::EIO)
    }

    /// What is plugged in may have changed: has the picture on a monitor again
    /// if it is on none. Whether programs are to look too.
    fn plugs_changed(&self, s: &Sleepable, amd: &Amd, gpu: &Arc<Aperture>) -> bool {
        if !amd.take_turn(s) {
            return true;
        }
        let found = amd.monitors(gpu);
        amd.give_turn();
        let before = self.monitor();
        let was = before.as_ref().map(|before| before.output);
        // Where it was, or else anywhere.
        let Some((output, monitor)) = found
            .iter()
            .find(|(output, _)| Some(*output) == was)
            .or_else(|| found.first())
        else {
            if let Some(was) = was
                && amd.plugs(gpu, &[was]) == 0
                && amd.take_turn(s)
            {
                // The picture goes on, for whoever comes next.
                amd.sound_too(gpu, was, None);
                amd.give_turn();
            }
            return true;
        };
        let known = before.as_ref().is_some_and(|before| {
            *output == before.output && monitor.identification == before.identification
        });
        if known && monitor.holds {
            // It only said something, or was back before its picture went.
            if let Some(sink) = before.as_ref().and_then(|before| before.sink.as_ref())
                && amd.take_turn(s)
            {
                amd.sound_too(gpu, *output, Some(sink));
                amd.give_turn();
            }
            return false;
        }
        let firmware = *self.modes.lock().firmware();
        let Some(now) = Known::new(*output, monitor, &firmware, self.fastest) else {
            return true;
        };
        match (was, now.modes.first()) {
            (Some(was), _) => {
                if *output != was && amd.take_turn(s) {
                    amd.output_off(gpu, was);
                    amd.give_turn();
                }
            }
            (None, Some(first)) => self.adopt(s, amd, gpu, *first),
            (None, None) => {
                amd.log(format_args!("display: none of the monitor's modes will do"));
                return true;
            }
        }
        // What was there goes with the lock let go.
        let old = self.known.lock().replace(Arc::new(now));
        drop(old);
        self.dark.store(0, Ordering::Release);
        let _ = self.follow(s, true);
        true
    }

    /// Counts it if the pipe ran out of pixels since the last look.
    fn look_dry(&self, gpu: &Aperture) {
        let Some(_inside) = self.gate.enter() else {
            return;
        };
        let w = Bar5(gpu);
        if self.counts.load(Ordering::Acquire) && pipe::ran_dry(&w) {
            self.dry.fetch_add(1, Ordering::AcqRel);
            pipe::clear_dry(&w);
        }
    }

    fn place(&self, picture: &Picture<'_>) -> Option<(u64, u32)> {
        let at = block_of(picture.gem)?.offset() + u64::from(picture.offset);
        (pipe::is_rows(&picture.gem.metadata()) && pipe::fits(at, picture.pitch, picture.size.0))
            .then_some((at, picture.pitch / 4))
    }
}

impl Display for Screen {
    fn write(&self, offset: usize, data: &[u8]) {
        // What is written to it now would be lost.
        let Some((_inside, gpu)) = self.enter() else {
            return;
        };
        let (pairs, rest) = data.as_chunks::<8>();
        for (i, pair) in pairs.iter().enumerate() {
            gpu.vram_write64(offset + 8 * i, u64::from_le_bytes(*pair));
        }
        let at = offset + 8 * pairs.len();
        for (i, word) in rest.as_chunks::<4>().0.iter().enumerate() {
            gpu.vram_write32(at + 4 * i, u32::from_le_bytes(*word));
        }
    }

    fn flush(&self) {
        if let Some((_inside, gpu)) = self.enter() {
            // The window combines writes: they are out, then in the GPU, then
            // in its memory.
            atomic::fence(Ordering::SeqCst);
            let _ = gpu.vram_read32(0);
            flip::hdp_flush(&Bar5(&gpu));
        }
    }

    fn show(&self, offset: usize, size: (u32, u32)) {
        let Some(gpu) = self.gpu.upgrade() else {
            return;
        };
        let surface = if offset == 0 {
            Surface::Console
        } else {
            Surface::Frame {
                at: offset as u64,
                pitch: size.0,
                size,
                layout: Layout::Rows,
            }
        };
        self.present(&gpu, surface);
    }

    fn accepts(&self, picture: &Picture<'_>) -> bool {
        if picture.gem.is_device() {
            self.place(picture).is_some()
        } else {
            pipe::is_rows(&picture.gem.metadata())
        }
    }

    fn show_device(&self, picture: &Picture<'_>) -> bool {
        let (Some(gpu), Some((at, pitch))) = (self.gpu.upgrade(), self.place(picture)) else {
            return false;
        };
        // What the processor drew of it is in memory first.
        self.flush();
        self.present(
            &gpu,
            Surface::Frame {
                at,
                pitch,
                size: picture.size,
                layout: Layout::Rows,
            },
        );
        true
    }

    /// In a smaller mode, its corner.
    fn show_console_at_once(&self) {
        if let Some((_inside, gpu)) = self.enter() {
            self.put(&gpu, Surface::Console);
        }
    }

    fn pending(&self) -> bool {
        // A pipe that stands takes no surface.
        self.counts.load(Ordering::Acquire)
            && (self.enter()).is_some_and(|(_inside, gpu)| flip::pending(&Bar5(&gpu)))
    }

    fn delay_us(&self, us: u32) {
        bus::manager().delay_us(u64::from(us));
    }

    fn vblank_interrupt(&self) -> bool {
        self.counts.load(Ordering::Acquire) && self.amd.upgrade().is_some_and(|a| a.irq.active())
    }

    fn modes(&self) -> Vec<Mode> {
        self.monitor().map_or_else(Vec::new, |m| m.modes.clone())
    }

    fn set_mode(&self, s: Option<&Sleepable>, mode: Option<&Mode>) -> Result<(), Errno> {
        self.modes.lock().want(mode);
        self.dark.store(0, Ordering::Release);
        match s {
            Some(s) => self.follow(s, false),
            None => {
                self.ask_to_follow();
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
        let Some(m) = self.monitor() else {
            return false;
        };
        match (self.amd.upgrade(), self.enter()) {
            (Some(amd), Some((_inside, gpu))) => amd.plugs(&gpu, &[m.output]) != 0,
            _ => true,
        }
    }

    fn usable(&self) -> usize {
        let window = self.gpu.upgrade().and_then(|g| g.vram_len()).unwrap_or(0);
        window.min(usize::try_from(SURFACES_END).unwrap_or(0))
    }

    fn connector(&self) -> u32 {
        abi::drm::DRM_MODE_CONNECTOR_DISPLAYPORT
    }
}

impl Amd {
    /// The frames told of, and how often the pipe ran out of pixels: once at
    /// the most between two looks.
    pub(crate) fn screen_events(&self) -> String {
        let Some(screen) = self.screen.lock().clone() else {
            return "no screen".into();
        };
        if let Ok(gpu) = self.gpu() {
            screen.look_dry(&gpu);
        }
        alloc::format!(
            "{} frames, {} underruns",
            self.irq.frames(),
            screen.dry.load(Ordering::Acquire)
        )
    }

    /// The driver's own start, and the trigger's: the card for programs, or a
    /// line in the log that says why not.
    pub(crate) fn start_card(&self, s: &Sleepable) {
        let began = sched::now_ns();
        let made = self.graphics_card(s);
        let took = sched::now_ns().saturating_sub(began) / 1_000_000;
        match made {
            Ok(()) => self.log(format_args!("started after {took} ms")),
            Err(e) => self.log(format_args!(
                "NOT started, or in part, after {took} ms: {e:x?}"
            )),
        }
    }

    /// Whether all is there that a start needs. The start turns the firmware's
    /// picture off, so this comes before it, and changes nothing that shows.
    fn can_start(&self, s: &Sleepable, gpu: &Arc<Aperture>) -> Result<(), Refused> {
        for name in self.firmware_names(gpu) {
            drm::read_firmware(s, &name).map_err(|e| Refused::Firmware(name, e))?;
        }
        if !self.has_power_table() {
            return Err(Refused::NoPowerTable);
        }
        self.remember_display(gpu);
        let (found, output) = self.display_as_found();
        // With no picture there is none to lose.
        let Some(found) = found.filter(|_| pipe::is_running(&Bar5(gpu))) else {
            return Ok(());
        };
        if output.is_none() && !self.is_anything_plugged(gpu) {
            // Nor is there one that nobody could see.
            return Ok(());
        }
        let output = driven(output).map_err(Refused::Undriven)?;
        let (monitor, firmware) = self
            .display_mode(gpu, &found, output)
            .map_err(Refused::Display)?;
        // Its clock is no more than the pipe's highest: it runs.
        Known::new(output, &monitor, &firmware, firmware.clock_khz)
            .map(|_| ())
            .ok_or(Refused::Display(Failed::Receiver))
    }

    /// Starts the engines and the display and makes them one graphics card, in
    /// place of the firmware framebuffer's. If only the display fails, there
    /// is a render node without it; if only the engines do, a card that shows
    /// and does not draw.
    fn graphics_card(&self, s: &Sleepable) -> Result<(), Refused> {
        let gpu = self.gpu().map_err(Refused::Engines)?;
        if self.node.lock().is_some() || self.kms.lock().is_some() {
            return Err(Refused::Engines(Errno::EBUSY));
        }
        let showed = pipe::is_running(&Bar5(&gpu));
        self.can_start(s, &gpu)?;
        let render = match self.start_render(s) {
            Ok((_, render)) => render,
            Err(e) => {
                // A picture that is still there is left alone.
                if showed && !pipe::is_running(&Bar5(&gpu)) {
                    self.log(format_args!("no engines: {e:?}; the display alone"));
                    let (kms, screen) = self.make_screen(s, &gpu)?;
                    self.register_card(s, &gpu, kms, screen)?;
                }
                return Err(Refused::Engines(e));
            }
        };
        match self.make_screen(s, &gpu) {
            Ok((kms, screen)) => {
                kms.set_render(render);
                self.register_card(s, &gpu, kms, screen)
            }
            Err(e) => {
                let node = self.register_node(s, &gpu, render);
                self.log(format_args!("a render node alone: {node:?}"));
                Err(e)
            }
        }
    }

    /// Before a reset: a frame for whoever waits for an interrupt that will
    /// not come.
    pub(super) fn free_waiters(&self, s: &Sleepable) {
        let card = self.kms.lock().as_ref().map(|(card, _)| Arc::clone(card));
        if let Some(kms) = card.as_ref().and_then(|card| card.kms()) {
            kms.vblank(s, 0, sched::now_ns());
        }
    }

    /// Starts the display in the firmware's mode, with the console on it, or
    /// has it ready for a monitor.
    fn make_screen(
        &self,
        s: &Sleepable,
        gpu: &Arc<Aperture>,
    ) -> Result<(Arc<AmdKms>, Arc<Screen>), Refused> {
        if !self.dmcub_up.load(Ordering::Acquire) {
            self.dmcub_load(s);
        }
        if !self.take_turn(s) {
            return Err(Refused::Busy);
        }
        let made = self.start_screen(gpu);
        self.give_turn();
        let screen = made?;
        let (width, height, ..) = screen.found.size;
        let geometry = Geometry { width, height };
        let kms = amd_kms::create(geometry, Arc::clone(&screen) as _).map_err(|_| Refused::Size)?;
        Ok((kms, screen))
    }

    fn start_screen(&self, gpu: &Arc<Aperture>) -> Result<Arc<Screen>, Refused> {
        self.remember_display(gpu);
        let Ok((found, output)) = self.display_found() else {
            return self.start_unplugged(gpu);
        };
        let (width, height, ..) = found.size;
        let bytes = u64::from(width) * u64::from(height) * 4;
        let console = bus::manager().console_framebuffer();
        if !console.is_some_and(|(at, len)| Some(at) == gpu.vram_phys() && len >= bytes) {
            return Err(Refused::NotTheConsole);
        }
        let clocks = self.display_clocks(gpu).map_err(Refused::Display)?;
        let fastest = clocks.pixel_khz();
        let (monitor, firmware) = self
            .display_mode(gpu, &found, output)
            .map_err(Refused::Display)?;
        let mut known = Known::new(output, &monitor, &firmware, fastest)
            .ok_or(Refused::Display(Failed::Receiver))?;
        // Which it ran, whatever this thinks of it.
        if !known.modes.iter().any(|m| same(m, &firmware)) {
            known.modes.insert(0, firmware);
        }
        let modes = Modes::new(firmware);
        let screen = Screen::new(self, gpu, found, fastest, Some(known), modes);
        // Whatever runs: a link that does not come up is tried again later.
        let _ = screen.set(self, gpu, true);
        let _ = screen.kept.set(Kept::read(&Bar5(gpu)));
        Ok(screen)
    }

    /// [`Self::start_screen`] where the firmware showed nothing: no monitor is
    /// known, no mode set and no clock held until one is plugged in.
    fn start_unplugged(&self, gpu: &Arc<Aperture>) -> Result<Arc<Screen>, Refused> {
        let clocks = self.display_clocks(gpu).map_err(Refused::Display)?;
        let kept = self.display_fresh(gpu).map_err(Refused::Display)?;
        let mut modes = Modes::new(LARGEST);
        // Not even that one runs.
        modes.begin();
        let fastest = clocks.pixel_khz();
        let screen = Screen::new(self, gpu, Found::fresh(), fastest, None, modes);
        let _ = screen.kept.set(kept);
        self.log(format_args!("display: no monitor yet"));
        Ok(screen)
    }

    fn register_card(
        &self,
        s: &Sleepable,
        gpu: &Arc<Aperture>,
        kms: Arc<AmdKms>,
        screen: Arc<Screen>,
    ) -> Result<(), Refused> {
        // Before programs share buffers: they stay in video memory.
        *self.screen.lock() = Some(Arc::clone(&screen));
        let card = match drm::register(Arc::clone(&kms) as _) {
            Ok(card) => card,
            Err(e) => {
                let screen = self.screen.lock().take();
                drop(screen);
                return Err(Refused::Register(e));
            }
        };
        let unit = card.unit();
        self.dri_unit
            .store(i32::try_from(unit).unwrap_or(-1), Ordering::Release);
        card.publish_bus_info(s, &bus_id(gpu), true);
        // Another card's screen stays as it is.
        let gone = if console_is_elsewhere(gpu) {
            0
        } else {
            drm::retire_firmware_cards(s)
        };
        self.log(format_args!(
            "graphics card dri/card{unit}, in place of {gone} of the firmware's"
        ));
        self.give_frames(&kms);
        *self.kms.lock() = Some((kms, card));
        self.watch_plugs(&screen);
        Ok(())
    }

    /// Has the plugs tell of themselves, and a thread look at what they do and
    /// set the modes that are wanted, for as long as there is the screen.
    fn watch_plugs(&self, screen: &Arc<Screen>) {
        /// How long a plug may bounce, and how often to look without an
        /// interrupt.
        const SETTLE_MS: u64 = 300;
        const LOOK_EVERY_NS: u64 = 1_000_000_000;
        /// How long to wait while the chip is reset.
        const AWAY_MS: u64 = 100;
        let ports = self.ports();
        for output in &ports {
            self.irq.hpd_arm(output.pin.into());
        }
        // Without a monitor whatever is there is news.
        let mut before = screen.monitor().is_none().then_some(0);
        let mut asks = 0;
        let (me, screen) = (self.me.clone(), Arc::downgrade(screen));
        let (irq, queue) = (Arc::clone(&self.irq), self.irq.hpd_queue());
        let thread = sched::spawn("amd-plugs", sched::Priority::KERNEL, move |s| {
            loop {
                let asked = || {
                    screen
                        .upgrade()
                        .is_none_or(|screen| screen.asked.load(Ordering::Acquire))
                };
                let _ = bus::manager().wait_timeout(
                    s,
                    &queue,
                    &mut || irq.hpd_pending() || asked(),
                    LOOK_EVERY_NS,
                );
                let (Some(amd), Some(screen)) = (me.upgrade(), screen.upgrade()) else {
                    return;
                };
                // The driver's stop ends the watch.
                let (Some(_pass), Ok(gpu)) = (amd.gate.enter(), amd.gpu()) else {
                    return;
                };
                let Some(_inside) = screen.gate.enter() else {
                    // The reset sets the mode that is wanted.
                    bus::manager().sleep_ms(s, AWAY_MS);
                    continue;
                };
                screen.asked.store(false, Ordering::Release);
                // Logged if it fails; the next round tries again, a few times.
                let _ = screen.follow(s, false);
                if (1..TRIES).contains(&screen.dark.load(Ordering::Acquire)) && screen.connected() {
                    let _ = screen.follow(s, true);
                }
                let there = amd.plugs(&gpu, &ports);
                let told = irq.take_hpd_events() != 0;
                let was = before.replace(there);
                let changed = told || was != Some(there);
                // One that is there and has not answered yet is asked again.
                let silent = there != 0 && screen.monitor().is_none();
                asks = if silent && !changed { asks + 1 } else { 0 };
                if was.is_none() || !changed && !(silent && asks < TRIES) {
                    continue;
                }
                bus::manager().sleep_ms(s, SETTLE_MS);
                before = Some(amd.plugs(&gpu, &ports));
                amd.log(format_args!("display: plugs {there:#x}, told: {told}"));
                if screen.plugs_changed(s, &amd, &gpu) {
                    amd.tell_programs();
                }
            }
        });
        if thread.is_err() {
            self.log(format_args!("no thread: plugs are not watched"));
        }
    }

    /// The monitor came or went: as FreeBSD's `drm-kmod` says it
    /// (`drm_sysfs_connector_hotplug_event`), for the programs that wait for
    /// it to ask again.
    fn tell_programs(&self) {
        let unit = self.dri_unit.load(Ordering::Acquire);
        let id = (self.kms.lock().as_ref())
            .and_then(|(card, _)| card.kms()?.connector_ids().first().copied());
        if let Some(id) = id {
            let data = alloc::format!("cdev=dri/card{unit} connector={id}");
            bus::manager().notify("DRM", "CONNECTOR", "HOTPLUG", Some(&data));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use displayport::dpcd::Rate;

    #[test]
    fn only_a_picture_on_a_displayport_is_given_up() {
        let on = |kind| Output {
            kind,
            connector: 0,
            block: 4,
            pin: 5,
            channel: 5,
            rate: Rate::Hbr2,
        };
        assert_eq!(driven(None), Err(None));
        let hdmi = on(Kind::Hdmi);
        assert_eq!(driven(Some(hdmi)), Err(Some(hdmi)));
        let port = on(Kind::DisplayPort);
        assert_eq!(driven(Some(port)), Ok(port));
    }

    #[test]
    fn a_console_on_another_card_stays_there() {
        let (memory, len) = (Some(0x40_0000_0000), 256 << 20);
        assert!(!is_elsewhere(None, memory, len));
        assert!(!is_elsewhere(Some((0x40_0000_0000, 1)), memory, len));
        assert!(is_elsewhere(Some((0x40_1000_0000, 1)), memory, len));
        assert!(is_elsewhere(Some((0x9000_0000, 1)), memory, len));
        assert!(is_elsewhere(Some((0x9000_0000, 1)), None, 0));
    }

    #[test]
    fn the_largest_mode_is_the_one_a_fresh_pipe_starts_from() {
        assert!(Found::fresh().is(&LARGEST));
        // The console's picture and two copies, each from 16 MiB on.
        let bytes = u64::from(LARGEST.hdisplay) * u64::from(LARGEST.vdisplay) * 4;
        assert!((32 << 20) + bytes <= SURFACES_END);
    }
}
