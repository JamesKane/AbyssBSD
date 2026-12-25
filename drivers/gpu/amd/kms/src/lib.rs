// SPDX-License-Identifier: BSD-2-Clause
//! Kernel mode setting over a Radeon display the firmware left running
//! (stages R1 and R3.4 of docs/graphics/radeon.md ): one display controller, one
//! primary plane, one connector, the mode the firmware set and the others
//! the display itself can be set to.
//!
//! The display is adopted as it is: its format and watermarks are never
//! written here. What changes is the address of the surface it scans out;
//! a mode set goes through [`Display::set_mode`], which the driver for the
//! chip does, and which makes the surface's pitch the mode's width. The two
//! surfaces are as big as the biggest mode offered, whatever the firmware's
//! picture (a boot menu leaves 1024 by 768); a picture is laid out in them
//! at its own width. Clients' buffers are in system memory (the buffer
//! objects of `sys/drm` are cached system pages), which the display cannot
//! read before the memory stage, so a commit copies the pixels into the
//! back one of two surfaces in video memory through the PCI aperture and
//! flips to it at the next vertical update: nothing tears. When nothing is
//! shown, the display returns to the firmware's surface, the first bytes of
//! video memory, which is the console's.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(test)]
extern crate std;

use alloc::sync::Arc;
use alloc::vec::Vec;

use abi::drm::{
    DRM_MODE_CONNECTOR_UNKNOWN, DRM_MODE_ENCODER_TMDS, DRM_MODE_FLAG_NHSYNC, DRM_MODE_FLAG_NVSYNC,
    DRM_MODE_FLAG_PHSYNC, DRM_MODE_FLAG_PVSYNC, DRM_MODE_TYPE_DRIVER, DRM_MODE_TYPE_PREFERRED,
};
use abi::errno::Errno;
use drm::kms::{
    Connection, ConnectorHw, CrtcHw, CrtcUpdate, EncoderHw, Kms, KmsLimits, PlaneHw, PlaneKind,
    PlaneUpdate,
};
use drm::{DriverInfo, DrmDriver, DumbLimits, KmsBuilder};
use drm_fourcc::{Fourcc, format};
use gop_kms::{FrameMemory, GemPixels, Rect, copy_region};
use kms_check::Mode;
use sync::{Once, SpinLock};

/// The display and the video memory it reads, as the card needs them.
pub trait Display: Send + Sync {
    /// Writes `data` at byte `offset` of video memory, through the
    /// aperture; a write that does not fit is cut.
    fn write(&self, offset: usize, data: &[u8]);
    /// Makes what was written visible to the display.
    fn flush(&self);
    /// Starts showing the surface at byte `offset` of video memory, from
    /// the next vertical update. `size` is the picture's: until the mode of
    /// that size is set, which comes next if it is not the one running, a
    /// display may keep the surface for it. At 0 is the console's, whose size
    /// is the display's to know.
    fn show(&self, offset: usize, size: (u32, u32));
    /// Starts showing the console's surface after a panic, whatever the mode:
    /// register writes only, no lock and no wait. A display whose pitch
    /// follows the mode puts the console's back, so its lines are straight.
    fn show_console_at_once(&self) {
        self.show(0, (0, 0));
    }
    /// Whether a [`Display::show`] is still waiting for its update.
    fn pending(&self) -> bool;
    /// Waits `us` microseconds.
    fn delay_us(&self, us: u32);
    /// Whether the display raises a vertical blanking interrupt whose
    /// handler calls `Kms::vblank`; if not, the core times frames from the
    /// mode's refresh rate.
    fn vblank_interrupt(&self) -> bool {
        false
    }
    /// Turns that interrupt on while something waits for a frame, and off when
    /// nothing does.
    fn vblank_enable(&self, on: bool) {
        let _ = on;
    }
    /// How many bytes of video memory the card may use from the start: the
    /// aperture's size, less what the firmware's display microcontroller
    /// still holds at the top.
    fn usable(&self) -> usize;
    /// The modes the display can be set to, the firmware's first and
    /// preferred. Empty: only the firmware's mode.
    fn modes(&self) -> Vec<Mode> {
        Vec::new()
    }
    /// Starts showing the picture in `pages` (the physical addresses of 4 KiB
    /// pages, a whole surface of the firmware's pitch) in place, from the
    /// next vertical update: no copy. `slot` (0 or 1) says which of two
    /// places in the translation table to use, the one not being shown. The
    /// display reads memory the processor wrote, so the implementation
    /// writes the pages back first. An error leaves the display as it was
    /// and the caller copies instead.
    ///
    /// # Errors
    ///
    /// `ENOTSUP` (the default) when the display cannot, other errors when
    /// this time it could not.
    fn show_pages(&self, pages: &[u64], slot: u8) -> Result<(), Errno> {
        let _ = (pages, slot);
        Err(Errno::ENOTSUP)
    }
    /// Whether the display can show `picture`: directly, or, if it is in
    /// system memory, by a copy of its rows.
    fn accepts(&self, picture: &Picture<'_>) -> bool {
        !picture.gem.is_device()
    }
    /// Shows `picture`, which is in the device's own memory, where it is from
    /// the next vertical update. Whether it does.
    fn show_device(&self, picture: &Picture<'_>) -> bool {
        let _ = picture;
        false
    }
    /// The connector the display is on, `DRM_MODE_CONNECTOR_*`: the output's
    /// name in every program that lists it. The same for the card's life.
    fn connector(&self) -> u32 {
        DRM_MODE_CONNECTOR_UNKNOWN
    }
    /// The monitor's identification data (EDID), if it was read.
    fn identification(&self) -> Option<Vec<u8>> {
        None
    }
    /// The monitor's size in millimetres, 0 if unknown.
    fn size_mm(&self) -> (u32, u32) {
        (0, 0)
    }
    /// Whether a monitor is connected (the hot-plug line's sense). Asked on
    /// every connector probe.
    fn connected(&self) -> bool {
        true
    }
    /// Sets the mode: `Some(mode)` one of [`Display::modes`], `None` back to
    /// the firmware's. May sleep on `s` (the requesting thread) to load
    /// what the change needs. The picture is gone for a moment.
    ///
    /// # Errors
    ///
    /// An error number if the mode could not be set; the display is left
    /// as that step left it.
    fn set_mode(&self, s: Option<&sched::Sleepable>, mode: Option<&Mode>) -> Result<(), Errno> {
        let _ = (s, mode);
        Ok(())
    }
}

/// A client's buffer as a picture.
#[derive(Clone, Copy, Debug)]
pub struct Picture<'a> {
    /// The buffer.
    pub gem: &'a Arc<drm::gem::Gem>,
    /// Where the picture starts in it, in bytes.
    pub offset: u32,
    /// From one line to the next, in bytes.
    pub pitch: u32,
    /// Its width and height: a mode's.
    pub size: (u32, u32),
}

/// The size of the firmware's picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    /// Width in pixels (also the pitch).
    pub width: u32,
    /// Height in lines.
    pub height: u32,
}

/// Why there is no card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// A size that cannot be shown.
    Size,
}

/// The unit the surfaces are laid out in: each starts a whole number of
/// these past the last, which keeps them clear of the firmware's surface
/// at 0 and of each other.
const STEP: usize = 16 << 20;

/// Video memory the card uses for the two surfaces it draws on, past the
/// firmware's surface at 0 and well below the top two mebibytes (which the
/// platform's display microcontroller still uses), for a picture of
/// `bytes`. The first starts after the firmware's, the second after the
/// first.
fn surfaces(bytes: usize) -> (usize, usize) {
    let step = bytes.div_ceil(STEP).max(1) * STEP;
    (step, 2 * step)
}

/// The longest a flip is waited for: several frames.
const SETTLE_US: u32 = 200_000;

/// Whether a client's buffer can be shown in place: the plane (a mode's
/// size, which the plane's check made sure of) at the corner, showing the
/// buffer from its start, the buffer's lines the picture's width (the
/// display's pitch in that mode), and the buffer big enough for it.
fn in_place_fits(pitch: u32, offset: u32, v: &kms_check::Visible, gem_bytes: u64) -> bool {
    (v.dst.x, v.dst.y) == (0, 0)
        && (v.src.x, v.src.y) == (0, 0)
        && u64::from(pitch) == u64::from(v.dst.w) * 4
        && offset == 0
        && gem_bytes >= u64::from(pitch) * u64::from(v.dst.h)
}

/// Which surface the display shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Front {
    /// The firmware's, the console's.
    Console,
    A,
    B,
    /// A client's buffer, shown in place from system memory, in the
    /// translation table's slot 0 or 1.
    Client(u8),
}

impl Front {
    /// Where it starts in video memory, for surfaces at `(a, b)`.
    fn offset(self, (a, b): (usize, usize)) -> usize {
        match self {
            Self::Console => 0,
            Self::A => a,
            Self::B => b,
            // Not in video memory: the copy path never asks.
            Self::Client(_) => 0,
        }
    }

    /// The surface to draw the next picture on.
    fn back(self) -> Self {
        if self == Self::A { Self::B } else { Self::A }
    }
}

/// Writes pixels at one surface, forcing the unused byte of each to
/// opaque: the display's format has an alpha channel, which a client's
/// `XRGB` buffer leaves unspecified.
struct Opaque<'a> {
    display: &'a dyn Display,
    base: usize,
}

impl FrameMemory for Opaque<'_> {
    fn write(&self, offset: usize, data: &[u8]) {
        let mut buf = [0u8; 1024];
        let mut at = offset;
        for part in data.chunks(buf.len()) {
            let out = &mut buf[..part.len()];
            out.copy_from_slice(part);
            // Little-endian words: alpha is the fourth byte of each pixel.
            for px in out.as_chunks_mut::<4>().0 {
                px[3] = 0xff;
            }
            self.display.write(self.base + at, out);
            at += part.len();
        }
    }
}

/// The card's shared parts.
struct Screen {
    /// The biggest picture (of the firmware's and the modes'): what each
    /// surface holds.
    capacity: Geometry,
    /// The modes the connector offers when the display names none, the
    /// firmware's.
    modes: Vec<Mode>,
    /// Where the two surfaces to draw on start.
    at: (usize, usize),
    display: Arc<dyn Display>,
    front: SpinLock<Front>,
    /// The buffer being shown in place, kept alive (and its pages with it)
    /// until the display has moved on to another surface.
    held: SpinLock<Option<Arc<drm::gem::Gem>>>,
}

impl Screen {
    /// The modes the connector offers now: what the display says the monitor
    /// accepts (it changes when a monitor is plugged in), else the firmware's.
    fn current_modes(&self) -> Vec<Mode> {
        let m = self.display.modes();
        if m.is_empty() { self.modes.clone() } else { m }
    }

    /// Waits for a pending flip, so the surface about to be drawn on is no
    /// longer scanned out.
    fn settle(&self) {
        let mut waited = 0;
        while self.display.pending() && waited < SETTLE_US {
            self.display.delay_us(100);
            waited += 100;
        }
    }

    /// Shows the firmware's surface again.
    fn restore(&self) {
        let mut front = self.front.lock();
        if *front != Front::Console {
            self.settle();
            self.display.show(0, (0, 0));
            *front = Front::Console;
            // The display has moved off the client's pages.
            self.held.lock().take();
        }
    }

    /// Shows `gem` in place if it is laid out as the display reads it: the
    /// plane at the corner, the picture's width as pitch, the buffer at its
    /// start. Returns whether it did (otherwise the caller copies).
    fn show_in_place(
        &self,
        front: &mut Front,
        fb: &drm::kms::Fb,
        gem: &Arc<drm::gem::Gem>,
        v: &kms_check::Visible,
    ) -> bool {
        if gem.is_device() {
            let picture = Picture {
                gem,
                offset: fb.offsets[0],
                pitch: fb.pitches[0],
                size: (v.dst.w, v.dst.h),
            };
            if (v.src.x, v.src.y) != (0, 0) || !self.display.show_device(&picture) {
                return false;
            }
            *self.held.lock() = Some(Arc::clone(gem));
            *front = Front::Client(0);
            return true;
        }
        let pitch = u64::from(v.dst.w) * 4;
        if !in_place_fits(fb.pitches[0], fb.offsets[0], v, gem.size()) {
            return false;
        }
        let h = v.dst.h;
        let Ok(pages) = gem.phys_pages() else {
            return false;
        };
        let need = usize::try_from((pitch * u64::from(h)).div_ceil(4096)).unwrap_or(usize::MAX);
        if pages.len() < need {
            return false;
        }
        let slot = match *front {
            Front::Client(s) => s ^ 1,
            _ => 0,
        };
        if self.display.show_pages(&pages[..need], slot).is_err() {
            return false;
        }
        // The previous buffer is let go after this flip latches (the next
        // commit settles first); this one is held while it is shown.
        *self.held.lock() = Some(Arc::clone(gem));
        *front = Front::Client(slot);
        true
    }
}

/// The mode the firmware set. A 1920x1080 picture at 60 hertz has the
/// standard timing (the registers' totals are 2200 by 1125); any other
/// size has no blanking, as a framebuffer card's mode does.
fn mode_of(g: &Geometry) -> Mode {
    let (w, h) = (
        u16::try_from(g.width).unwrap_or(u16::MAX),
        u16::try_from(g.height).unwrap_or(u16::MAX),
    );
    let kind = DRM_MODE_TYPE_PREFERRED | DRM_MODE_TYPE_DRIVER;
    if (g.width, g.height) == (1920, 1080) {
        return Mode {
            clock_khz: 148_500,
            hdisplay: 1920,
            hsync_start: 2008,
            hsync_end: 2052,
            htotal: 2200,
            vdisplay: 1080,
            vsync_start: 1084,
            vsync_end: 1089,
            vtotal: 1125,
            flags: DRM_MODE_FLAG_PHSYNC | DRM_MODE_FLAG_PVSYNC,
            kind,
            ..Mode::default()
        };
    }
    let khz = u64::from(g.width) * u64::from(g.height) * 60 / 1000;
    Mode {
        clock_khz: u32::try_from(khz).unwrap_or(u32::MAX),
        hdisplay: w,
        hsync_start: w,
        hsync_end: w,
        htotal: w,
        vdisplay: h,
        vsync_start: h,
        vsync_end: h,
        vtotal: h,
        flags: DRM_MODE_FLAG_NHSYNC | DRM_MODE_FLAG_NVSYNC,
        kind,
        ..Mode::default()
    }
}

struct Crtc(Arc<Screen>);

impl CrtcHw for Crtc {
    fn vblank_interrupt(&self) -> bool {
        self.0.display.vblank_interrupt()
    }

    fn vblank_enable(&self, on: bool) {
        self.0.display.vblank_enable(on);
    }

    /// A flip programmed just after the frame's update is taken at the next
    /// one: till then the display reads the old buffer.
    fn taken(&self) -> bool {
        !self.0.display.pending()
    }

    /// Only the modes the connector offers.
    fn check(&self, u: &CrtcUpdate<'_>) -> Result<(), Errno> {
        let Some(m) = u.new.mode.as_ref().filter(|_| u.new.active) else {
            return Ok(());
        };
        if self.0.current_modes().iter().any(|w| same_timing(w, m)) {
            Ok(())
        } else {
            Err(Errno::EINVAL)
        }
    }

    /// A mode set: the display is set to the mode, or back to the
    /// firmware's if the controller is turned off. Called after the
    /// plane's commit, which has put the picture on the surface.
    fn commit(&self, u: &CrtcUpdate<'_>) {
        if !u.modeset {
            return;
        }
        let mode = u.new.mode.as_ref().filter(|_| u.new.active);
        let _ = self.0.display.set_mode(u.s, mode);
        // Turned off: nobody has a picture to show, so the display shows the
        // console's surface again, not the last picture drawn.
        if mode.is_none() {
            self.0.restore();
        }
    }
}

/// Whether two modes are the same timing (name, kind and the clock's
/// rounding aside).
fn same_timing(a: &Mode, b: &Mode) -> bool {
    (a.hdisplay, a.vdisplay, a.htotal, a.vtotal, a.clock_khz)
        == (b.hdisplay, b.vdisplay, b.htotal, b.vtotal, b.clock_khz)
}

struct Encoder;
impl EncoderHw for Encoder {
    fn kind(&self) -> u32 {
        DRM_MODE_ENCODER_TMDS
    }
}

struct Connector(Arc<Screen>);

impl ConnectorHw for Connector {
    fn kind(&self) -> u32 {
        self.0.display.connector()
    }

    fn detect(&self) -> Connection {
        if self.0.display.connected() {
            Connection::Connected
        } else {
            Connection::Disconnected
        }
    }

    fn modes(&self) -> Vec<Mode> {
        self.0.current_modes()
    }

    fn edid(&self) -> Option<Vec<u8>> {
        self.0.display.identification()
    }

    fn size_mm(&self) -> (u32, u32) {
        self.0.display.size_mm()
    }
}

struct Plane(Arc<Screen>);

const FORMATS: &[Fourcc] = &[format::XRGB8888, format::ARGB8888];

impl PlaneHw for Plane {
    fn formats(&self) -> &[Fourcc] {
        FORMATS
    }

    /// The whole screen only: the picture is drawn into a surface the
    /// display then shows entire, so the plane starts at the corner and is
    /// the size of the mode it is shown in, one of those offered (what a
    /// smaller plane leaves out would have to come from the picture on show).
    fn check(&self, u: &PlaneUpdate<'_>) -> Result<(), Errno> {
        if u.fb.is_some() && u.visible.shown {
            let d = u.visible.dst;
            let sized = self
                .0
                .current_modes()
                .iter()
                .any(|m| (u32::from(m.hdisplay), u32::from(m.vdisplay)) == (d.w, d.h));
            let fills = u.mode.is_none_or(|mode| mode == (d.w, d.h));
            if (d.x, d.y) != (0, 0) || !sized || !fills {
                return Err(Errno::EINVAL);
            }
            // One the display would show as something else, or not at all.
            if let Some(fb) = u.fb
                && let Some(gem) = fb.gems[0].as_ref()
            {
                let picture = Picture {
                    gem,
                    offset: fb.offsets[0],
                    pitch: fb.pitches[0],
                    size: (d.w, d.h),
                };
                let corner = (u.visible.src.x, u.visible.src.y) == (0, 0);
                if gem.is_device() && !corner || !self.0.display.accepts(&picture) {
                    return Err(Errno::EINVAL);
                }
            }
        }
        Ok(())
    }

    fn commit(&self, u: &PlaneUpdate<'_>) {
        let s = &self.0;
        let (Some(fb), true) = (u.fb, u.visible.shown) else {
            // Nothing to show: the console's surface.
            s.restore();
            return;
        };
        let Some(gem) = fb.gems[0].as_ref() else {
            return;
        };
        let g = s.capacity;
        let v = u.visible;
        // The picture is the plane's size (a mode's), laid out at its width:
        // the display's pitch in that mode.
        let (w, h) = (v.dst.w.min(g.width), v.dst.h.min(g.height));
        let mut front = s.front.lock();
        s.settle();
        // A client buffer shown before is let go once the display has moved
        // off it (this commit waited for the last flip to latch).
        if !matches!(*front, Front::Client(_)) {
            s.held.lock().take();
        }
        // In place, when the buffer is the firmware's surface exactly.
        if s.show_in_place(&mut front, fb, gem, &v) {
            return;
        }
        let back = front.back();
        let mem = Opaque {
            display: &*s.display,
            base: back.offset(s.at),
        };
        let copied = copy_region(
            &GemPixels(gem),
            u64::from(fb.offsets[0]),
            u64::from(fb.pitches[0]),
            Rect {
                x: v.src.x >> 16,
                y: v.src.y >> 16,
                w,
                h,
            },
            (0, 0),
            usize::try_from(w).unwrap_or(0) * 4,
            &mem,
        );
        if !copied {
            // Part of the buffer could not be read: keep what is shown.
            return;
        }
        s.display.flush();
        s.display.show(back.offset(s.at), (w, h));
        *front = back;
    }
}

/// The card: a display over the surface the firmware left.
pub struct AmdKms {
    kms: Kms,
    screen: Arc<Screen>,
    /// The render side (the driver's own requests), once it is ready.
    render: Once<Arc<dyn Render>>,
}

/// What a card with a render side calls itself.
pub const RENDER_DRIVER: DriverInfo = DriverInfo {
    name: "amdgpu",
    desc: "AMD GPU",
    date: "20261124",
    major: 3,
    minor: 64,
    patch: 0,
};

/// The render side of the card: the driver's own requests (`amdgpu`'s
/// command range), which the render node takes.
pub trait Render: Send + Sync {
    /// Runs request `nr` (the absolute number, from 0x40) for file `cx`.
    ///
    /// # Errors
    ///
    /// `ENOTTY` for a request it lacks, others as the request says.
    fn ioctl(
        &self,
        cx: &drm::IoctlCx<'_>,
        nr: u8,
        arg: &mut [u8],
    ) -> Result<usize, abi::errno::Errno>;

    /// A file closed: free what it kept.
    fn file_closed(&self, file: u64);

    /// [`DrmDriver::shares_in_place`].
    fn shares_in_place(&self) -> bool {
        false
    }
}

impl core::fmt::Debug for AmdKms {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "AmdKms")
    }
}

impl AmdKms {
    /// Shows the firmware's surface again (the card is going away, or the
    /// kernel has panicked and the console must be seen).
    pub fn restore(&self) {
        self.screen.restore();
    }

    /// Has the display tell of no more frames: the card is gone.
    pub fn end_frames(&self) {
        self.screen.display.vblank_enable(false);
    }

    /// Whether frames are told of by interrupt now.
    pub fn frames_are_told(&self) -> bool {
        self.screen.display.vblank_interrupt()
    }

    /// Gives the card its render side; the card then has a render node.
    /// Only the first call has an effect.
    pub fn set_render(&self, r: Arc<dyn Render>) {
        let _ = self.render.set(r);
    }
}

/// The biggest picture of the firmware's `g` and the display's modes: the
/// widest and the tallest.
fn capacity_for(g: Geometry, modes: &[Mode]) -> Geometry {
    modes.iter().fold(g, |c, m| Geometry {
        width: c.width.max(u32::from(m.hdisplay)),
        height: c.height.max(u32::from(m.vdisplay)),
    })
}

/// Makes the card for the display `display`, showing a picture of size `g`
/// (the firmware's); its surfaces hold the biggest of the display's modes.
///
/// # Errors
///
/// [`Error::Size`] for a size with no area, or one whose surfaces do not
/// fit in the video memory the card may use.
pub fn create(g: Geometry, display: Arc<dyn Display>) -> Result<Arc<AmdKms>, Error> {
    let mut modes = display.modes();
    if modes.is_empty() {
        modes.push(mode_of(&g));
    }
    let cap = capacity_for(g, &modes);
    let bytes = usize::try_from(u64::from(cap.width) * u64::from(cap.height) * 4)
        .map_err(|_| Error::Size)?;
    // The firmware's surface is no bigger (the capacity includes its size).
    let at = surfaces(bytes);
    // Both surfaces must be in the aperture, below the top two mebibytes.
    if g.width == 0
        || g.height == 0
        || at
            .1
            .checked_add(bytes)
            .is_none_or(|end| end > display.usable())
    {
        return Err(Error::Size);
    }
    let screen = Arc::new(Screen {
        capacity: cap,
        modes,
        at,
        display,
        front: SpinLock::new(Front::Console),
        held: SpinLock::new(None),
    });
    let mut b = KmsBuilder::new(KmsLimits {
        min_width: 1,
        max_width: cap.width,
        min_height: 1,
        max_height: cap.height,
    });
    let c = b.crtc(Arc::new(Crtc(screen.clone())));
    b.plane(Arc::new(Plane(screen.clone())), PlaneKind::Primary, 1 << c);
    let e = b.encoder(Arc::new(Encoder), 1 << c, 0);
    b.connector(Arc::new(Connector(screen.clone())), &[e]);
    let kms = b.build().map_err(|_| Error::Size)?;
    Ok(Arc::new(AmdKms {
        kms,
        screen,
        render: Once::new(),
    }))
}

impl DrmDriver for AmdKms {
    fn info(&self) -> DriverInfo {
        // "amdgpu" 3.x is what the rendering libraries look for; without a
        // render side the card is only a display (docs/graphics/radeon.md §2).
        if self.render.get().is_some() {
            return RENDER_DRIVER;
        }
        DriverInfo {
            name: "amd-display",
            desc: "AMD display",
            date: "20261124",
            major: 0,
            minor: 1,
            patch: 0,
        }
    }

    fn render(&self) -> bool {
        self.render.get().is_some()
    }

    fn ioctl_cx(
        &self,
        cx: &drm::IoctlCx<'_>,
        nr: u8,
        arg: &mut [u8],
    ) -> Result<usize, abi::errno::Errno> {
        match self.render.get() {
            Some(r) => r.ioctl(cx, nr, arg),
            None => Err(abi::errno::Errno::ENOTTY),
        }
    }

    fn last_close(&self) {
        // Nobody is driving the display: the console's surface is shown
        // again, not the last picture of the program that quit.
        self.screen.restore();
    }

    fn release_display(&self, _: &sched::Sleepable) -> bool {
        // The console's surface, and the client's buffer on show let go of.
        self.screen.restore();
        true
    }

    fn file_closed(&self, file: u64) {
        if let Some(r) = self.render.get() {
            r.file_closed(file);
        }
    }

    fn shares_in_place(&self) -> bool {
        self.render.get().is_some_and(|r| r.shares_in_place())
    }

    fn kms(&self) -> Option<&Kms> {
        Some(&self.kms)
    }

    fn dumb(&self) -> Option<DumbLimits> {
        Some(DumbLimits::default())
    }

    /// The display goes back to the console's surface at once: no lock
    /// (the one that guards which surface is on show may be held by a
    /// stopped processor), no wait for a flip, no flush. A few register
    /// writes, which the display takes at its next update.
    fn panic_restore(&self) {
        self.screen.display.show_console_at_once();
    }
}

#[cfg(test)]
mod tests;
