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

use alloc::string::String;
use alloc::sync::{Arc, Weak};

use core::sync::atomic::{self, AtomicBool, Ordering};

use abi::errno::Errno;
use amd_kms::{AmdKms, Display, Geometry};
use amdgpu::si::memory_hub::{self, Map};
use amdgpu::si::scanout::{Layout, NotAdoptable, Scanout, adopt};
use sched::Sleepable;
use sync::SpinLock;
use vgapci::Aperture;

use super::engines::VIDEO_AT;
use super::{Registers, Turn, Writing};

/// The controller, as the card drives it. The card's offsets are from the
/// firmware's picture, which is not at the start of video memory.
struct Screen {
    gpu: Weak<Aperture>,
    scanout: Scanout,
    /// Where the firmware's picture is in the processor's window.
    console: usize,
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
            .min(usize::try_from(VIDEO_AT).unwrap_or(0))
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
enum Refused {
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
        }
    }

    fn log(&self, args: core::fmt::Arguments<'_>) {
        bus::manager().log(format_args!("{}: display: {args}", self.name));
    }

    /// Takes the picture over, reading only, and makes the card's driver.
    fn take_over(&self, gpu: &Arc<Aperture>) -> Result<Arc<AmdKms>, Refused> {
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
        self.log(format_args!("taking over {adopted:x?}"));
        amd_kms::create(
            geometry,
            Arc::new(Screen {
                gpu: Arc::downgrade(gpu),
                scanout: Scanout::new(adopted, map),
                console: usize::try_from(adopted.offset).map_err(|_| Refused::Size)?,
            }),
        )
        .map_err(|_| Refused::Size)
    }

    fn make(&self, s: &Sleepable) -> Result<(), Refused> {
        let gpu = self.aperture.upgrade().ok_or(Refused::NoGpu)?;
        let kms = self.take_over(&gpu)?;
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

/// The sysctl for `display`, under `node`.
pub(crate) fn publish(t: &mut sysctl::Tree, node: sysctl::NodeId, display: &Arc<SiDisplay>) {
    if !crate::debug_enabled() {
        return;
    }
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
