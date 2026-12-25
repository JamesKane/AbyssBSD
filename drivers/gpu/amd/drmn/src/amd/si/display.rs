// SPDX-License-Identifier: BSD-2-Clause
//! The display of a D700 with a monitor as a graphics card
//! (docs/GRAPHICS.md section 18.33): the picture the firmware set up is taken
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

use core::fmt::Write;
use core::sync::atomic::{self, AtomicBool, Ordering};

use abi::errno::Errno;
use amd_kms::{AmdKms, Display, Geometry, Picture};
use amdgpu::si::bring_up::bios_registers;
use amdgpu::si::display::controllers;
use amdgpu::si::memory_hub::{self, Map};
use amdgpu::si::outputs::{self, Monitor, SideChannel};
use amdgpu::si::scanout::{Layout, NotAdoptable, Scanout, Tiling, adopt};
use amdgpu::vbios::Image;
use sched::Sleepable;
use sync::SpinLock;
use vgapci::Aperture;

use super::{Registers, Turn, Writing};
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

/// The controller, as the card drives it. The card's offsets are from the
/// firmware's picture, which is not at the start of video memory.
struct Screen {
    gpu: Weak<Aperture>,
    scanout: Scanout,
    /// Where the firmware's picture is in the processor's window.
    console: usize,
}

impl Screen {
    /// Where a picture in video memory starts, its pitch in pixels and its
    /// layout, if it can be shown there.
    fn place(&self, picture: &Picture<'_>) -> Option<(u64, u32, Layout)> {
        let layout = layout(&picture.gem.metadata())?;
        let at = block_of(picture.gem)?.offset() + u64::from(picture.offset);
        let pitch = picture.pitch / 4;
        let whole = picture.pitch.is_multiple_of(4);
        (whole && self.scanout.check(at, pitch).is_ok()).then_some((at, pitch, layout))
    }
}

impl Display for Screen {
    fn write(&self, offset: usize, data: &[u8]) {
        let Some(gpu) = self.gpu.upgrade() else {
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
        if let Some(gpu) = self.gpu.upgrade() {
            // The window combines writes: they are out, then in the GPU, then
            // in its memory.
            atomic::fence(Ordering::SeqCst);
            let _ = gpu.vram_read32(self.console);
            memory_hub::flush_host_writes(&Writing(&gpu));
        }
    }

    fn show(&self, offset: usize) {
        let Some(gpu) = self.gpu.upgrade() else {
            return;
        };
        if offset == 0 {
            return self.scanout.restore(&Writing(&gpu));
        }
        // The card's surfaces have the picture's width as pitch. They fit
        // (`usable`), and one that did not would leave the last frame.
        let _ = self.scanout.show(
            &Writing(&gpu),
            (self.console + offset) as u64,
            self.scanout.adopted().width,
            Layout::Rows,
        );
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
        memory_hub::flush_host_writes(&Writing(&gpu));
        self.scanout.show(&Writing(&gpu), at, pitch, layout).is_ok()
    }

    fn show_console_at_once(&self) {
        self.show(0);
    }

    fn pending(&self) -> bool {
        self.gpu
            .upgrade()
            .is_some_and(|gpu| self.scanout.pending(&Registers(&gpu)))
    }

    fn delay_us(&self, us: u32) {
        bus::manager().delay_us(u64::from(us));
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
    /// The console's picture, as a card's driver.
    Screen(Arc<AmdKms>),
}

/// Takes the GPU's picture over, reading only, and makes the driver of a card
/// for it.
///
/// # Errors
///
/// [`Refused`]: there is one, and it is not the console's or not known.
pub(crate) fn take_over(gpu: &Arc<Aperture>) -> Result<Taken, Refused> {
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
    let screen = amd_kms::create(
        geometry,
        Arc::new(Screen {
            gpu: Arc::downgrade(gpu),
            scanout: Scanout::new(adopted, map),
            console: usize::try_from(adopted.offset).map_err(|_| Refused::Size)?,
        }),
    )
    .map_err(|_| Refused::Size)?;
    Ok(Taken::Screen(screen))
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
    /// The card, which has the turn.
    held: SpinLock<Option<Held>>,
    stopping: AtomicBool,
    /// Whoever asks the monitors: the side channels are used by one at a time.
    asking: Turn,
    /// What the last look found.
    monitors: SpinLock<Arc<str>>,
}

impl core::fmt::Debug for SiDisplay {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SiDisplay")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl SiDisplay {
    pub(crate) fn new(name: String, aperture: Weak<Aperture>, turn: Arc<Turn>) -> Self {
        Self {
            aperture,
            name,
            turn,
            held: SpinLock::new(None),
            stopping: AtomicBool::new(false),
            asking: Turn::default(),
            monitors: SpinLock::new("not looked at".into()),
        }
    }

    fn log(&self, args: core::fmt::Arguments<'_>) {
        bus::manager().log(format_args!("{}: display: {args}", self.name));
    }

    /// Looks what is plugged in and asks it what it is. The picture is not
    /// touched.
    pub(crate) fn look(&self) {
        let Some(gpu) = self.aperture.upgrade() else {
            return;
        };
        if !self.asking.take() {
            return;
        }
        let words = monitors(&gpu);
        for line in words.lines() {
            self.log(format_args!("{line}"));
        }
        *self.monitors.lock() = words.into();
        self.asking.give();
    }

    fn make(&self, s: &Sleepable) -> Result<(), Refused> {
        let gpu = self.aperture.upgrade().ok_or(Refused::NoGpu)?;
        let Taken::Screen(kms) = take_over(&gpu)? else {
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

/// What is plugged into the GPU's outputs, in words, a line each.
fn monitors(gpu: &Aperture) -> String {
    let Some(Ok(image)) = super::vbios_image(gpu).map(Image::parse) else {
        return "the video BIOS was not read".into();
    };
    let registers = Writing(gpu);
    let delay = |us| bus::manager().delay_us(us);
    let bios = bios_registers(&registers, &delay);
    let mut words = String::new();
    // Writing to a string does not fail.
    for (number, output) in (1..).zip(outputs::outputs(&image)) {
        if !output.plugged(&registers) {
            continue;
        }
        if !words.is_empty() {
            words.push('\n');
        }
        let _ = write!(words, "output {number}: ");
        let channel = SideChannel {
            image: &image,
            bios: &bios,
            output,
        };
        match outputs::ask(&channel) {
            Ok(monitor) => describe(&mut words, &monitor),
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
            sched::spawn("si-look", sched::Priority::KERNEL, move |_| me.look())
                .map(|_| ())
                .map_err(|_| Errno::EAGAIN)
        },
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
